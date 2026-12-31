//! Descubrimiento de addons (ver `docs/architecture.md`): los addons instalados de una versión del juego, según
//! `docs/data-model.md` («Installed addon»). Solo lee. Las carpetas sin `.toc` cargable no se listan, pero se
//! cuentan, para que un error de regla se note.

use crate::deteccion::Producto;
use crate::disco::{Subcarpeta, leer_texto, subcarpetas};
use crate::error::ErrorNucleo;
use crate::toc::{self, Toc};
use serde::Serialize;
use std::path::Path;

/// Los addons de `Interface/AddOns` de una versión.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Addons {
    pub addons: Vec<Addon>,
    /// Carpetas sin un `.toc` que el juego cargue (`…-bak` con el `.toc` de otro nombre, carpetas vacías…).
    pub ignoradas: u32,
}

/// La identidad de un addon es su carpeta, junto con la versión del juego.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Addon {
    pub carpeta: String,
    /// El `.toc` que se ha leído (`APR_Camelot.toc`, `Details.toc`…).
    pub toc: String,
    #[serde(flatten)]
    pub datos: Toc,
}

/// Los tipos de `AllowLoadGameType` del otro juego. En Forever, un addon `standard` no se carga [V]; el resto es [I].
const TIPOS_DE_RETAIL: [&str; 2] = ["standard", "mainline"];
const TIPOS_DE_FOREVER: [&str; 1] = ["camelot"];

impl Addon {
    /// Si el juego lo carga según `AllowLoadGameType`. Solo dice que no cuando todos sus tipos son del otro juego: un
    /// tipo que no se conoce no lo descarta.
    pub fn admite_juego(&self, producto: Producto) -> bool {
        let ajenos: &[&str] = match producto {
            Producto::Forever => &TIPOS_DE_RETAIL,
            Producto::Retail => &TIPOS_DE_FOREVER,
        };
        let tipos = &self.datos.tipos_de_juego;
        tipos.is_empty()
            || tipos
                .iter()
                .any(|t| !ajenos.iter().any(|a| t.eq_ignore_ascii_case(a)))
    }
}

/// Descubre los addons de `carpeta_addons` (`<versión>/Interface/AddOns`). Si no existe, no hay addons.
pub fn descubrir_addons(carpeta_addons: &Path, producto: Producto) -> Result<Addons, ErrorNucleo> {
    let mut addons = Vec::new();
    let mut ignoradas = 0;
    for carpeta in subcarpetas(carpeta_addons)? {
        match leer_toc_cargable(&carpeta, producto)? {
            Some((toc, texto)) => addons.push(Addon {
                datos: toc::leer(&texto),
                carpeta: carpeta.nombre,
                toc,
            }),
            None => {
                log::info!(
                    "{}: saltada, sin ningún .toc que el juego cargue ({})",
                    carpeta.ruta.display(),
                    nombres_de_toc(&carpeta.nombre, producto).join(", ")
                );
                ignoradas += 1;
            }
        }
    }
    Ok(Addons { addons, ignoradas })
}

/// El primer `.toc` de `nombres_de_toc` que exista, con su texto.
fn leer_toc_cargable(
    carpeta: &Subcarpeta,
    producto: Producto,
) -> Result<Option<(String, String)>, ErrorNucleo> {
    for nombre in nombres_de_toc(&carpeta.nombre, producto) {
        if let Some(texto) = leer_texto(&carpeta.ruta.join(&nombre))? {
            return Ok(Some((nombre, texto)));
        }
    }
    Ok(None)
}

/// Sufijos de `.toc` de Forever en orden de prioridad, de mayor a menor [V: lista de addons del juego con carpetas
/// de prueba que traían varios, #124]. La grafía no cuenta: el sistema de ficheros de Windows no distingue
/// mayúsculas [V].
const SUFIJOS_FOREVER: [&str; 4] = ["-Camelot", "_Camelot", "-Forever", "_Forever"];
/// Retail: `mainline` [I: regla de Blizzard, sin `_Mainline.toc` medido].
const SUFIJOS_RETAIL: [&str; 1] = ["_Mainline"];
/// El `.toc` general, `<carpeta>.toc`, va detrás de los del tipo de juego.
const SUFIJO_GENERAL: &str = "";

/// El juego solo carga un `.toc` con el nombre de su carpeta [V]: primero los de su tipo de juego, en su orden, y
/// después el general.
fn nombres_de_toc(carpeta: &str, producto: Producto) -> Vec<String> {
    let sufijos: &[&str] = match producto {
        Producto::Forever => &SUFIJOS_FOREVER,
        Producto::Retail => &SUFIJOS_RETAIL,
    };
    sufijos
        .iter()
        .chain(std::iter::once(&SUFIJO_GENERAL))
        .map(|sufijo| format!("{carpeta}{sufijo}.toc"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{create_dir_all, write};

    fn addon(raiz: &Path, carpeta: &str, tocs: &[(&str, &str)]) {
        let ruta = raiz.join(carpeta);
        create_dir_all(&ruta).unwrap();
        for (nombre, texto) in tocs {
            write(ruta.join(nombre), texto).unwrap();
        }
    }

    #[test]
    fn solo_se_descarta_un_addon_si_todos_sus_tipos_son_del_otro_juego() {
        let admite = |tipos: &str, producto| {
            let texto = format!("## AllowLoadGameType: {tipos}");
            Addon {
                carpeta: "A".into(),
                toc: "A.toc".into(),
                datos: toc::leer(&texto),
            }
            .admite_juego(producto)
        };
        for (tipos, forever, retail) in [
            ("", true, true),
            ("standard", false, true),
            ("Mainline", false, true),
            ("camelot", true, false),
            ("standard, camelot", true, true),
            ("desconocido", true, true),
        ] {
            assert_eq!(admite(tipos, Producto::Forever), forever, "{tipos}");
            assert_eq!(admite(tipos, Producto::Retail), retail, "{tipos}");
        }
    }

    fn resumen(addons: &Addons) -> Vec<(&str, &str, Option<&str>)> {
        addons
            .addons
            .iter()
            .map(|a| {
                (
                    a.carpeta.as_str(),
                    a.toc.as_str(),
                    a.datos.titulo.as_deref(),
                )
            })
            .collect()
    }

    /// Árbol con las formas medidas en una instalación real (#36).
    fn addons_medidos(raiz: &Path) {
        addon(
            raiz,
            "APR",
            &[
                ("APR.toc", "## Title: General"),
                ("APR_Camelot.toc", "## Title: Camelot"),
                ("APR_Mainline.toc", "## Title: Mainline"),
            ],
        );
        addon(
            raiz,
            "EllesmereUIForeverEssentials",
            &[(
                "EllesmereUIForeverEssentials_Camelot.toc",
                "## Title: Essentials",
            )],
        );
        addon(raiz, "Details", &[("Details.toc", "## Title: Details!")]);
        addon(
            raiz,
            "SpokenQuests_esES-bak",
            &[("SpokenQuests_esES.toc", "## Title: Copia")],
        );
        create_dir_all(raiz.join("Vacia")).unwrap();
        write(raiz.join("suelto.toc"), "## Title: Suelto").unwrap();
    }

    #[test]
    fn forever_prefiere_camelot_y_cuenta_las_carpetas_sin_toc_cargable() {
        let tmp = tempfile::tempdir().unwrap();
        addons_medidos(tmp.path());

        let addons = descubrir_addons(tmp.path(), Producto::Forever).unwrap();

        assert_eq!(
            resumen(&addons),
            [
                ("APR", "APR_Camelot.toc", Some("Camelot")),
                ("Details", "Details.toc", Some("Details!")),
                (
                    "EllesmereUIForeverEssentials",
                    "EllesmereUIForeverEssentials_Camelot.toc",
                    Some("Essentials")
                ),
            ]
        );
        assert_eq!(addons.ignoradas, 2);
    }

    /// El `.toc` que carga Forever en una carpeta `Prueba` con esos `.toc`.
    fn toc_que_gana_en_forever(tocs: &[&str]) -> String {
        let tmp = tempfile::tempdir().unwrap();
        let ruta = tmp.path().join("Prueba");
        create_dir_all(&ruta).unwrap();
        for toc in tocs {
            write(ruta.join(toc), "## Title: Prueba").unwrap();
        }
        let addons = descubrir_addons(tmp.path(), Producto::Forever).unwrap();
        addons.addons[0].toc.clone()
    }

    /// El orden medido en el juego (#124): `-Camelot` > `_Camelot` > `-Forever` > `_Forever` > general. Se quita
    /// cada vez el que gana y tiene que ganar el siguiente.
    #[test]
    fn forever_carga_los_toc_en_el_orden_medido() {
        let orden = [
            "Prueba-Camelot.toc",
            "Prueba_Camelot.toc",
            "Prueba-Forever.toc",
            "Prueba_Forever.toc",
            "Prueba.toc",
        ];
        for desde in 0..orden.len() {
            assert_eq!(
                toc_que_gana_en_forever(&orden[desde..]),
                orden[desde],
                "con {:?}",
                &orden[desde..]
            );
        }
    }

    #[test]
    fn forever_respeta_el_orden_aunque_falten_los_intermedios() {
        assert_eq!(
            toc_que_gana_en_forever(&["Prueba_Forever.toc", "Prueba-Camelot.toc"]),
            "Prueba-Camelot.toc"
        );
        assert_eq!(
            toc_que_gana_en_forever(&["Prueba.toc", "Prueba_Camelot.toc"]),
            "Prueba_Camelot.toc"
        );
        assert_eq!(
            toc_que_gana_en_forever(&["Prueba.toc", "Prueba_Forever.toc"]),
            "Prueba_Forever.toc"
        );
    }

    /// Las formas de Questie, QuestieDB y QuestieTrace (#124): con los `.toc` de otros clientes Classic, el de
    /// Forever gana, y el general de Questie (el de cliente no soportado) no se lee.
    #[test]
    fn forever_lee_los_toc_forever_de_questie() {
        let tmp = tempfile::tempdir().unwrap();
        addon(
            tmp.path(),
            "Questie",
            &[
                ("Questie.toc", "## Title: no soportado"),
                ("Questie_Forever.toc", "## Title: Questie"),
                ("Questie_Vanilla.toc", "## Title: Vanilla"),
            ],
        );
        addon(
            tmp.path(),
            "QuestieDB",
            &[
                ("QuestieDB_Forever.toc", "## Title: QuestieDB"),
                ("QuestieDB_Mists.toc", "## Title: Mists"),
            ],
        );
        addon(
            tmp.path(),
            "QuestieTrace",
            &[
                ("QuestieTrace-Classic.toc", "## Title: Classic"),
                ("QuestieTrace-Forever.toc", "## Title: QuestieTrace"),
            ],
        );

        let addons = descubrir_addons(tmp.path(), Producto::Forever).unwrap();

        assert_eq!(
            resumen(&addons),
            [
                ("Questie", "Questie_Forever.toc", Some("Questie")),
                ("QuestieDB", "QuestieDB_Forever.toc", Some("QuestieDB")),
                (
                    "QuestieTrace",
                    "QuestieTrace-Forever.toc",
                    Some("QuestieTrace")
                ),
            ]
        );
        assert_eq!(addons.ignoradas, 0);
    }

    #[test]
    fn retail_no_carga_los_toc_de_forever() {
        let tmp = tempfile::tempdir().unwrap();
        addon(
            tmp.path(),
            "Prueba",
            &[
                ("Prueba-Camelot.toc", "## Title: Camelot"),
                ("Prueba_Forever.toc", "## Title: Forever"),
                ("Prueba.toc", "## Title: General"),
            ],
        );

        let addons = descubrir_addons(tmp.path(), Producto::Retail).unwrap();

        assert_eq!(
            resumen(&addons),
            [("Prueba", "Prueba.toc", Some("General"))]
        );
    }

    #[test]
    fn retail_prefiere_mainline_y_no_carga_camelot() {
        let tmp = tempfile::tempdir().unwrap();
        addons_medidos(tmp.path());

        let addons = descubrir_addons(tmp.path(), Producto::Retail).unwrap();

        assert_eq!(
            resumen(&addons),
            [
                ("APR", "APR_Mainline.toc", Some("Mainline")),
                ("Details", "Details.toc", Some("Details!")),
            ]
        );
        assert_eq!(addons.ignoradas, 3);
    }

    #[test]
    fn sin_carpeta_addons_no_hay_addons() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(
            descubrir_addons(&tmp.path().join("no"), Producto::Forever).unwrap(),
            Addons {
                addons: vec![],
                ignoradas: 0
            }
        );
    }

    #[test]
    fn se_serializa_plano_y_en_camel_case() {
        let tmp = tempfile::tempdir().unwrap();
        addon(
            tmp.path(),
            "Pawn",
            &[(
                "Pawn.toc",
                "## Title: Pawn\n## SavedVariablesPerCharacter: PawnOptions",
            )],
        );

        let json =
            serde_json::to_value(descubrir_addons(tmp.path(), Producto::Retail).unwrap()).unwrap();

        let pawn = &json["addons"][0];
        assert_eq!(pawn["carpeta"], "Pawn");
        assert_eq!(pawn["titulo"], "Pawn");
        assert_eq!(pawn["svPersonaje"][0], "PawnOptions");
        assert!(pawn["version"].is_null());
    }
}
