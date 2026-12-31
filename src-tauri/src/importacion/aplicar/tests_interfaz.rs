//! Importar un paquete con ficheros de `Interface` fuera de `AddOns` (#137), de punta a punta: abrir, vista previa,
//! aplicar y deshacer.

use super::super::{PaquetesAbiertos, Pedido};
use super::*;
use crate::deteccion::{PersonajeUbicado, Producto};
use crate::operaciones::Operaciones;
use crate::paquetes::{CarpetaInterfaz, Origen, Paquete, Perfil};
use std::fs::{create_dir_all, read_to_string, write};
use std::path::{Path, PathBuf};

const PIEZA: &str = "ficheros-interfaz";

struct Mundo {
    tmp: tempfile::TempDir,
    raiz: PathBuf,
    abiertos: PaquetesAbiertos,
    operaciones: Operaciones,
    sha256: String,
}

fn escribir(ruta: &Path, texto: &str) {
    create_dir_all(ruta.parent().unwrap()).unwrap();
    write(ruta, texto).unwrap();
}

/// Forever con dos personajes y `Sonidos/aviso.ogg` propio, y abierto un paquete que trae ese y otros dos ficheros.
fn mundo() -> Mundo {
    let tmp = tempfile::tempdir().unwrap();
    let raiz = tmp.path().join("_forever_");
    escribir(
        &raiz.join(".flavor.info"),
        "Product Flavor!STRING:0\r\nwowf\r\n",
    );
    for pj in ["Goldberg", "Joestar"] {
        create_dir_all(raiz.join("WTF/Account/1#1/93").join(pj)).unwrap();
    }
    escribir(&raiz.join("Interface/Sonidos/aviso.ogg"), "del destino");
    let origen = tmp.path().join("origen");
    for fichero in ["Sonidos/aviso.ogg", "Sonidos/Banda/uno.ogg", "logo.tga"] {
        escribir(&origen.join(fichero), "del paquete");
    }
    let fichero = tmp.path().join("p.wowprofile");
    let perfil = Perfil {
        nombre: "Druida".into(),
        descripcion: None,
        creado: "2026-12-31T10:00:00Z".into(),
    };
    let origen_paquete = Origen {
        producto: "wowf",
        build: "1.60.1.70938".into(),
        interfaz: 16001,
    };
    Paquete::nuevo(perfil, origen_paquete, Vec::new(), Vec::new())
        .unwrap()
        .con_interfaz(Some(CarpetaInterfaz {
            id: PIEZA.into(),
            origen,
            bytes: 0,
            ficheros: 0,
        }))
        .unwrap()
        .guardar(&fichero)
        .unwrap();
    let abiertos = PaquetesAbiertos::default();
    let sha256 = abiertos.abrir(&fichero).unwrap().sha256;
    Mundo {
        operaciones: Operaciones::en(tmp.path().join("operaciones")),
        tmp,
        raiz,
        abiertos,
        sha256,
    }
}

impl Mundo {
    fn personajes(&self) -> Vec<PersonajeUbicado> {
        ["Goldberg", "Joestar"]
            .iter()
            .map(|carpeta| PersonajeUbicado {
                raiz_version: self.raiz.clone(),
                producto: Producto::Forever,
                cuenta: "1#1".into(),
                reino: "93".into(),
                personaje: (*carpeta).into(),
                nombre_en_datos: None,
            })
            .collect()
    }

    fn vista_previa(&self) -> super::super::VistaPrevia {
        self.abiertos
            .vista_previa(&self.sha256, self.personajes(), &pedido(), false)
            .unwrap()
    }

    fn aplicar(&self, huella: &str) -> Result<Vec<ResultadoPersonaje>, ErrorNucleo> {
        self.abiertos.aplicar(
            &self.sha256,
            huella,
            self.personajes(),
            &pedido(),
            &self.operaciones,
            || false,
        )
    }

    fn interfaz(&self, fichero: &str) -> PathBuf {
        self.raiz.join("Interface").join(fichero)
    }
}

fn pedido() -> Pedido {
    Pedido {
        seleccion: vec![PIEZA.into()],
        ..Pedido::default()
    }
}

#[test]
fn anade_lo_que_falta_no_pisa_lo_que_hay_y_deshacer_lo_quita() {
    let m = mundo();
    let entrada = &m
        .abiertos
        .abrir(&m.tmp.path().join("p.wowprofile"))
        .unwrap()
        .entradas[0];
    assert!(entrada.marcada && entrada.incompatible.is_none());

    let vista = m.vista_previa();
    let plan = vista.plan.personajes[0].interfaz.as_ref().unwrap();
    assert_eq!(plan.nuevos, ["Sonidos/Banda/uno.ogg", "logo.tga"]);
    assert_eq!(plan.existentes, ["Sonidos/aviso.ogg"]);
    assert!(vista.plan.personajes[1].interfaz.is_none());

    let resultados = m.aplicar(&vista.huella).unwrap();

    let Resultado::Completa {
        operacion,
        ficheros: 2,
        addons: 0,
    } = &resultados[0].resultado
    else {
        panic!("{resultados:?}");
    };
    assert_eq!(resultados[1].resultado, Resultado::SinCambios);
    assert_eq!(
        read_to_string(m.interfaz("Sonidos/Banda/uno.ogg")).unwrap(),
        "del paquete"
    );
    let propio = || read_to_string(m.interfaz("Sonidos/aviso.ogg")).unwrap();
    assert_eq!(propio(), "del destino");

    let plan = m.operaciones.plan_deshacer(operacion).unwrap();
    assert_eq!((plan.interfaz, plan.addons_cambiados.len()), (2, 0));
    escribir(&m.interfaz("logo.tga"), "cambiado");
    let con_cambios = m.operaciones.plan_deshacer(operacion).unwrap();
    assert_eq!(
        (con_cambios.interfaz, con_cambios.addons_cambiados.len()),
        (1, 1)
    );
    escribir(&m.interfaz("logo.tga"), "del paquete");
    m.operaciones
        .deshacer(operacion, &plan.huella, || false)
        .unwrap();
    assert!(!m.interfaz("Sonidos/Banda").exists());
    assert!(!m.interfaz("logo.tga").exists());
    assert_eq!(propio(), "del destino");
}

#[test]
fn si_un_fichero_aparece_despues_de_la_vista_previa_no_se_aplica_nada() {
    let m = mundo();
    let vista = m.vista_previa();
    escribir(&m.interfaz("logo.tga"), "del jugador");

    assert_eq!(m.aplicar(&vista.huella), Err(ErrorNucleo::PlanCaducado {}));

    assert!(!m.interfaz("Sonidos/Banda").exists());
    assert_eq!(
        read_to_string(m.interfaz("logo.tga")).unwrap(),
        "del jugador"
    );
}

#[test]
fn un_fichero_donde_haria_falta_una_carpeta_cuenta_como_ocupado() {
    let m = mundo();
    escribir(&m.interfaz("Sonidos/Banda"), "un fichero");

    let vista = m.vista_previa();

    let plan = vista.plan.personajes[0].interfaz.as_ref().unwrap();
    assert_eq!(plan.nuevos, ["logo.tga"]);
}
