use super::*;
use crate::operaciones::{Visita, sha256};
use std::fs::{create_dir_all, read_to_string, write};

const OPERACION: &str = "op";
const PIEZA: &[(&str, &str)] = &[
    ("aviso.ogg", "aviso"),
    ("Sonidos/Banda/uno.ogg", "uno"),
    ("Sonidos/dos.ogg", "dos"),
];

fn recorrer_pieza(_: &str, visitar: &mut Visita) -> Result<(), ErrorNucleo> {
    PIEZA
        .iter()
        .try_for_each(|(ruta, texto)| visitar(ruta, &mut texto.as_bytes()))
}

fn pedir(ficheros: &[&str]) -> InstalarInterfaz {
    InstalarInterfaz {
        entrada: "interfaz".into(),
        ficheros: ficheros.iter().map(|f| (*f).to_owned()).collect(),
    }
}

fn todos() -> InstalarInterfaz {
    pedir(&PIEZA.iter().map(|(ruta, _)| *ruta).collect::<Vec<_>>())
}

fn instalada(raiz: &Path) -> InterfazInstalada {
    let interfaz = preparar(raiz, todos(), &recorrer_pieza).unwrap();
    instalar(raiz, OPERACION, &interfaz, &recorrer_pieza).unwrap();
    interfaz
}

#[test]
fn anade_los_ficheros_y_quitar_los_deja_como_estaba() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().join("Interface");
    // Una carpeta vacía del jugador, en `AddOns` o fuera, no es de la operación.
    create_dir_all(base.join("AddOns/Vacio")).unwrap();
    create_dir_all(base.join("Sonidos")).unwrap();

    let interfaz = instalada(tmp.path());

    assert_eq!(interfaz.carpetas, ["Sonidos/Banda"]);
    assert_eq!(
        read_to_string(base.join("Sonidos/Banda/uno.ogg")).unwrap(),
        "uno"
    );
    assert!(!temporal(&base, OPERACION).exists());
    assert!(cambiados(tmp.path(), &interfaz).is_empty());

    assert!(quitar(tmp.path(), OPERACION, &interfaz).is_empty());

    assert!(!base.join("aviso.ogg").exists());
    assert!(!base.join("Sonidos/Banda").exists());
    assert!(base.join("Sonidos").is_dir());
    assert!(base.join("AddOns/Vacio").is_dir());
}

#[test]
fn quitar_respeta_lo_que_cambio_despues() {
    let tmp = tempfile::tempdir().unwrap();
    let interfaz = instalada(tmp.path());
    let cambiado = tmp.path().join("Interface/Sonidos/Banda/uno.ogg");
    write(&cambiado, "otro").unwrap();

    assert_eq!(cambiados(tmp.path(), &interfaz).len(), 1);
    assert_eq!(quitar(tmp.path(), OPERACION, &interfaz).len(), 1);

    assert_eq!(read_to_string(&cambiado).unwrap(), "otro");
    assert!(!tmp.path().join("Interface/Sonidos/dos.ogg").exists());
}

#[test]
fn un_fichero_que_aparece_despues_de_planificar_no_se_pisa() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().join("Interface");
    let interfaz = preparar(tmp.path(), todos(), &recorrer_pieza).unwrap();
    create_dir_all(base.join("Sonidos")).unwrap();
    // Aunque sea igual que el del paquete, es del jugador.
    write(base.join("Sonidos/dos.ogg"), "dos").unwrap();

    // Al preparar otra vez ya se ve; y si apareció después de preparar, al mover.
    assert_eq!(
        preparar(tmp.path(), todos(), &recorrer_pieza),
        Err(ErrorNucleo::PlanCaducado {})
    );
    assert_eq!(
        instalar(tmp.path(), OPERACION, &interfaz, &recorrer_pieza),
        Err(ErrorNucleo::PlanCaducado {})
    );
    quitar(tmp.path(), OPERACION, &interfaz);

    assert_eq!(read_to_string(base.join("Sonidos/dos.ogg")).unwrap(), "dos");
    assert!(!base.join("aviso.ogg").exists());
    assert!(!temporal(&base, OPERACION).exists());
}

#[test]
fn solo_se_preparan_los_pedidos_y_tienen_que_venir_en_la_pieza() {
    let tmp = tempfile::tempdir().unwrap();
    let interfaz = preparar(tmp.path(), pedir(&["aviso.ogg"]), &recorrer_pieza).unwrap();
    assert_eq!(interfaz.ficheros.len(), 1);
    assert_eq!(interfaz.ficheros[0].sha256, sha256(b"aviso"));
    assert_eq!(
        preparar(tmp.path(), pedir(&["falta.ogg"]), &recorrer_pieza),
        Err(ErrorNucleo::PlanCaducado {})
    );
}

#[test]
fn nada_toca_addons_aunque_lo_pida_la_pieza_o_el_diario() {
    let tmp = tempfile::tempdir().unwrap();
    let dentro = tmp.path().join("Interface/AddOns/Dominos/Dominos.lua");
    create_dir_all(dentro.parent().unwrap()).unwrap();
    write(&dentro, "x").unwrap();
    let malo = "addons/Dominos/Dominos.lua";

    let pieza_mala = |_: &str, visitar: &mut Visita| visitar("AddOns/Nuevo/a.lua", &mut &b"x"[..]);
    assert!(preparar(tmp.path(), pedir(&["AddOns/Nuevo/a.lua"]), &pieza_mala).is_err());

    let diario = InterfazInstalada {
        entrada: "interfaz".into(),
        ficheros: vec![FicheroInstalado {
            ruta: malo.into(),
            sha256: sha256(b"x"),
        }],
        carpetas: vec!["AddOns/Dominos".into()],
    };
    assert_eq!(quitar(tmp.path(), OPERACION, &diario), [malo]);
    assert!(dentro.exists());
}
