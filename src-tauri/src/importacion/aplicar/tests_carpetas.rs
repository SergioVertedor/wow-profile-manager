//! Importar un paquete con carpetas de addons (#73, E2), de punta a punta: abrir, vista previa, aplicar y deshacer.

use super::super::{PaquetesAbiertos, Pedido};
use super::*;
use crate::deteccion::{self, PersonajeUbicado, Producto};
use crate::operaciones::Operaciones;
use crate::operaciones::SUFIJO_APARTADA;
use crate::paquetes::{Ambito, CarpetaAddon, Categoria, Origen, Paquete, Perfil, Pieza, Tipo};
use std::fs::{create_dir_all, read_to_string, write};
use std::path::PathBuf;

const CUENTA: &str = "1#1";
const MACROS: &[u8] = b"VER 3 0100000000000001 \"Foco\" \"1\"\r\n/focus\r\nEND\r\n";

struct Mundo {
    _tmp: tempfile::TempDir,
    raiz: PathBuf,
    abiertos: PaquetesAbiertos,
    operaciones: Operaciones,
    sha256: String,
}

/// Forever con dos personajes, `Details` ya instalado en el destino, y abierto un paquete con macros y las carpetas de
/// `Dominos` y `Details`.
fn mundo() -> Mundo {
    let tmp = tempfile::tempdir().unwrap();
    let raiz = tmp.path().join("_forever_");
    write_all(
        &raiz.join(".flavor.info"),
        "Product Flavor!STRING:0\r\nwowf\r\n",
    );
    for pj in ["Goldberg", "Joestar"] {
        create_dir_all(raiz.join("WTF/Account").join(CUENTA).join("93").join(pj)).unwrap();
    }
    write_all(
        &deteccion::carpeta_addons(&raiz).join("Details/Details.toc"),
        "## Title: Details del destino",
    );
    let origen = tmp.path().join("origen");
    for addon in ["Dominos", "Details"] {
        write_all(
            &origen.join(addon).join(format!("{addon}.toc")),
            &format!("## Title: {addon}"),
        );
        write_all(&origen.join(addon).join("Libs/lib.lua"), "local x = 1");
    }
    let fichero = tmp.path().join("p.wowprofile");
    let macros = Pieza {
        id: "macros".into(),
        categoria: Categoria::Macros,
        tipo: Tipo::Fichero,
        ambito: Ambito::Personaje,
        destino: "personaje/macros-cache.txt".into(),
        contenido: MACROS.to_vec(),
        quitadas: Vec::new(),
        addon: None,
    };
    let carpeta = |addon: &str| CarpetaAddon {
        id: format!("carpeta-{}", addon.to_lowercase()),
        carpeta: addon.into(),
        origen: origen.join(addon),
        bytes: 0,
        ficheros: 0,
    };
    Paquete::nuevo(perfil(), origen_paquete(), Vec::new(), vec![macros])
        .unwrap()
        .con_carpetas(vec![carpeta("Dominos"), carpeta("Details")])
        .unwrap()
        .guardar(&fichero)
        .unwrap();
    let abiertos = PaquetesAbiertos::default();
    let sha256 = abiertos.abrir(&fichero).unwrap().sha256;
    Mundo {
        operaciones: Operaciones::en(tmp.path().join("operaciones")),
        _tmp: tmp,
        raiz,
        abiertos,
        sha256,
    }
}

fn write_all(ruta: &std::path::Path, texto: &str) {
    create_dir_all(ruta.parent().unwrap()).unwrap();
    write(ruta, texto).unwrap();
}

fn perfil() -> Perfil {
    Perfil {
        nombre: "Druida".into(),
        descripcion: None,
        creado: "2026-11-19T10:00:00Z".into(),
    }
}

fn origen_paquete() -> Origen {
    Origen {
        producto: "wowf",
        build: "1.60.1.70938".into(),
        interfaz: 16001,
    }
}

fn pjs(m: &Mundo) -> Vec<PersonajeUbicado> {
    ["Goldberg", "Joestar"]
        .iter()
        .map(|carpeta| PersonajeUbicado {
            raiz_version: m.raiz.clone(),
            producto: Producto::Forever,
            cuenta: CUENTA.into(),
            reino: "93".into(),
            personaje: (*carpeta).into(),
            nombre_en_datos: None,
        })
        .collect()
}

fn pedido() -> Pedido {
    Pedido {
        seleccion: vec![
            "macros".into(),
            "carpeta-dominos".into(),
            "carpeta-details".into(),
        ],
        cuentas: Vec::new(),
        perfiles: Vec::new(),
        sustituir: Vec::new(),
    }
}

fn addons(m: &Mundo) -> PathBuf {
    deteccion::carpeta_addons(&m.raiz)
}

#[test]
fn instala_solo_los_addons_que_no_estan_y_una_vez_para_toda_la_instalacion() {
    let m = mundo();
    let resumen = m
        .abiertos
        .abrir(&m._tmp.path().join("p.wowprofile"))
        .unwrap();
    let carpeta = resumen
        .entradas
        .iter()
        .find(|e| e.id == "carpeta-dominos")
        .unwrap();
    assert!(carpeta.marcada && carpeta.incompatible.is_none());

    let vista = m
        .abiertos
        .vista_previa(&m.sha256, pjs(&m), &pedido(), false)
        .unwrap();

    let plan = &vista.plan.personajes;
    let estados: Vec<_> = plan[0]
        .addons
        .iter()
        .map(|a| (a.addon.as_str(), a.ya_instalado))
        .collect();
    assert_eq!(estados, [("Dominos", false), ("Details", true)]);
    assert!(plan[1].addons.is_empty(), "solo en el primer personaje");

    let resultados = m
        .abiertos
        .aplicar(
            &m.sha256,
            &vista.huella,
            pjs(&m),
            &pedido(),
            &m.operaciones,
            || false,
        )
        .unwrap();

    assert!(matches!(
        resultados[0].resultado,
        Resultado::Completa { addons: 1, .. }
    ));
    assert!(matches!(
        resultados[1].resultado,
        Resultado::Completa { addons: 0, .. }
    ));
    assert_eq!(
        read_to_string(addons(&m).join("Dominos/Libs/lib.lua")).unwrap(),
        "local x = 1"
    );
    assert_eq!(
        read_to_string(addons(&m).join("Details/Details.toc")).unwrap(),
        "## Title: Details del destino",
        "el instalado no se toca"
    );

    let Resultado::Completa { operacion, .. } = &resultados[0].resultado else {
        unreachable!()
    };
    let deshacer = m.operaciones.plan_deshacer(operacion).unwrap();
    m.operaciones
        .deshacer(operacion, &deshacer.huella, || false)
        .unwrap();
    assert!(!addons(&m).join("Dominos").exists());
    assert!(addons(&m).join("Details/Details.toc").exists());
}

#[test]
fn si_el_addon_aparece_entre_la_vista_previa_y_aplicar_no_se_aplica_nada() {
    let m = mundo();
    let vista = m
        .abiertos
        .vista_previa(&m.sha256, pjs(&m), &pedido(), false)
        .unwrap();
    write_all(&addons(&m).join("dominos/otro.toc"), "otro");

    let resultado = m.abiertos.aplicar(
        &m.sha256,
        &vista.huella,
        pjs(&m),
        &pedido(),
        &m.operaciones,
        || false,
    );

    assert_eq!(resultado, Err(ErrorNucleo::PlanCaducado {}));
    assert_eq!(
        read_to_string(addons(&m).join("dominos/otro.toc")).unwrap(),
        "otro"
    );
}

/// El destino tiene `Details` sin versión: se ofrece sustituir (#126). Pedido, aparta el suyo y pone el del paquete;
/// deshacer lo devuelve; borrar la operación borra lo apartado.
#[test]
fn sustituir_aparta_el_addon_del_destino_y_deshacer_lo_devuelve() {
    let m = mundo();
    let pedido = Pedido {
        sustituir: vec!["carpeta-details".into()],
        ..pedido()
    };
    let vista = m
        .abiertos
        .vista_previa(&m.sha256, pjs(&m), &pedido, false)
        .unwrap();
    let details = &vista.plan.personajes[0].addons[1];
    assert_eq!(
        (details.ya_instalado, details.sustituible, details.sustituir),
        (true, true, true)
    );
    let sin_pedir = m
        .abiertos
        .vista_previa(&m.sha256, pjs(&m), &self::pedido(), false)
        .unwrap();
    assert_ne!(
        sin_pedir.huella, vista.huella,
        "sustituir entra en la huella"
    );

    let resultados = m
        .abiertos
        .aplicar(
            &m.sha256,
            &vista.huella,
            pjs(&m),
            &pedido,
            &m.operaciones,
            || false,
        )
        .unwrap();

    let Resultado::Completa {
        operacion,
        addons: instalados,
        ..
    } = &resultados[0].resultado
    else {
        panic!("{:?}", resultados[0].resultado);
    };
    assert_eq!(*instalados, 2);
    let toc = addons(&m).join("Details/Details.toc");
    assert_eq!(read_to_string(&toc).unwrap(), "## Title: Details");
    let apartadas: Vec<_> = std::fs::read_dir(addons(&m))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(SUFIJO_APARTADA))
        .collect();
    assert_eq!(apartadas.len(), 1, "la del destino, apartada");

    let plan = m.operaciones.plan_deshacer(operacion).unwrap();
    m.operaciones
        .deshacer(operacion, &plan.huella, || false)
        .unwrap();

    assert_eq!(
        read_to_string(&toc).unwrap(),
        "## Title: Details del destino"
    );
    assert!(!addons(&m).join(&apartadas[0]).exists());
    assert!(!addons(&m).join("Dominos").exists());
}

#[test]
fn borrar_la_operacion_borra_la_carpeta_apartada() {
    let m = mundo();
    let pedido = Pedido {
        sustituir: vec!["carpeta-details".into()],
        ..pedido()
    };
    let vista = m
        .abiertos
        .vista_previa(&m.sha256, pjs(&m), &pedido, false)
        .unwrap();
    let resultados = m
        .abiertos
        .aplicar(
            &m.sha256,
            &vista.huella,
            pjs(&m),
            &pedido,
            &m.operaciones,
            || false,
        )
        .unwrap();
    let Resultado::Completa { operacion, .. } = &resultados[0].resultado else {
        panic!("{:?}", resultados[0].resultado);
    };

    let apartadas = || {
        std::fs::read_dir(addons(&m))
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .ends_with(SUFIJO_APARTADA)
            })
            .count()
    };
    assert_eq!(
        apartadas(),
        1,
        "antes de borrar, la del destino está apartada"
    );

    m.operaciones.borrar(operacion, false).unwrap();

    let quedan: Vec<_> = std::fs::read_dir(addons(&m))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        quedan.iter().all(|n| !n.ends_with(SUFIJO_APARTADA)),
        "{quedan:?}"
    );
    assert_eq!(
        read_to_string(addons(&m).join("Details/Details.toc")).unwrap(),
        "## Title: Details"
    );
}
