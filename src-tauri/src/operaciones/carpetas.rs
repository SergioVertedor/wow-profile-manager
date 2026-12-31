//! Carpetas de addons que instala una importación (#73). Van aparte de los `cambios` del diario: una carpeta son
//! muchos ficheros que no existían, así que no hay nada que copiar antes. El diario guarda la lista de ficheros con su
//! hash; con ella se quita lo instalado (al fallar, al recuperar o al deshacer) sin tocar lo que alguien cambió después.
//!
//! - **Instalar** extrae la pieza en una carpeta temporal dentro de `Interface/AddOns` y la renombra al final: el juego
//!   nunca ve un addon a medias. Justo antes de renombrar se vuelve a mirar que no exista. Medido en Windows: renombrar
//!   encima de una carpeta con contenido falla, pero encima de una vacía la sustituye.
//! - **Quitar** borra los ficheros que siguen como se instalaron y las carpetas que quedan vacías. Devuelve lo que se
//!   queda.

use super::{EscrituraConHash, segmento_literal, sha256_de};
use crate::addon_zip::ruta_relativa_valida;
use crate::deteccion::{CARPETA_ADDONS, CARPETA_INTERFACE};
use crate::disco::es_enlace;
use crate::error::ErrorNucleo;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};

/// La temporal no tiene un `.toc` con su nombre: el juego no la carga (`addons.rs`, `nombres_de_toc`).
pub(crate) const PREFIJO_TEMPORAL: &str = ".wowprofile-";
/// Lo que lleva detrás la carpeta que se aparta al sustituir.
pub(crate) const SUFIJO_APARTADA: &str = "-anterior";

/// Lo que dice el diario de una carpeta instalada.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CarpetaInstalada {
    /// Relativa a `destino.raiz_version`: `Interface/AddOns/<carpeta>`.
    pub ruta: String,
    /// El id de la entrada del paquete de la que sale.
    pub entrada: String,
    pub ficheros: Vec<FicheroInstalado>,
    /// Sustituye a una carpeta que ya había (#126): esa se aparta en `apartada()` y vuelve al deshacer.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sustituye: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct FicheroInstalado {
    /// Relativa a la carpeta del addon, con `/`.
    pub ruta: String,
    pub sha256: String,
}

/// Un addon que instalar, sacado del plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalarCarpeta {
    /// Nombre de la carpeta en `Interface/AddOns`.
    pub carpeta: String,
    /// El id de la entrada del paquete.
    pub entrada: String,
    /// Ya hay una carpeta con ese nombre y se sustituye: se aparta y se instala la del paquete.
    pub sustituir: bool,
}

/// Un fichero de un addon: su ruta relativa (con `/`) y un lector de su contenido.
pub type Visita<'v> = dyn FnMut(&str, &mut dyn Read) -> Result<(), ErrorNucleo> + 'v;

/// Recorre del paquete los ficheros de una entrada de addon, en orden y ya comprobados, sin tenerlos en memoria
/// (#126). Se llama al preparar y otra vez al instalar.
pub type Recorrer<'a> = dyn Fn(&str, &mut Visita) -> Result<(), ErrorNucleo> + 'a;

/// El diario de cada carpeta: tiene que caer en `Interface/AddOns`, sin enlaces en el camino y no repetirse. Tiene que
/// no existir (sin distinguir mayúsculas), o existir si se sustituye: si no, el plan caducó.
pub(super) fn preparar(
    raiz: &Path,
    carpetas: Vec<InstalarCarpeta>,
    recorrer: &Recorrer,
) -> Result<Vec<CarpetaInstalada>, ErrorNucleo> {
    let addons = carpeta_addons(raiz)?;
    let mut vistas = HashSet::new();
    let mut preparadas = Vec::with_capacity(carpetas.len());
    for carpeta in carpetas {
        if !segmento_literal(&carpeta.carpeta) || !vistas.insert(carpeta.carpeta.to_lowercase()) {
            return Err(fuera(&carpeta.carpeta));
        }
        if existe_sin_mayusculas(&addons, &carpeta.carpeta)? != carpeta.sustituir {
            return Err(ErrorNucleo::PlanCaducado {});
        }
        let mut ficheros = Vec::new();
        recorrer(&carpeta.entrada, &mut |ruta, contenido| {
            let sha256 =
                sha256_de(contenido).map_err(|e| ErrorNucleo::lectura(Path::new(ruta), &e))?;
            ficheros.push(FicheroInstalado {
                ruta: ruta.to_owned(),
                sha256,
            });
            Ok(())
        })?;
        preparadas.push(CarpetaInstalada {
            ruta: format!("{CARPETA_INTERFACE}/{CARPETA_ADDONS}/{}", carpeta.carpeta),
            entrada: carpeta.entrada,
            ficheros,
            sustituye: carpeta.sustituir,
        });
    }
    Ok(preparadas)
}

/// Instala cada carpeta: la extrae en una temporal y la renombra. Los ficheros tienen que ser los del diario. Si
/// sustituye a otra, esa se aparta antes con un nombre que el juego no carga. Para en el primer fallo; quien llama
/// restaura (`quitar`).
pub(super) fn instalar(
    raiz: &Path,
    operacion: &str,
    carpetas: &[CarpetaInstalada],
    recorrer: &Recorrer,
) -> Result<(), ErrorNucleo> {
    for (n, carpeta) in carpetas.iter().enumerate() {
        let destino = en_disco(raiz, &carpeta.ruta)?;
        let temporal = temporal(&destino, operacion, n);
        // `Interface/AddOns` puede no existir aún (una instalación sin addons); la temporal, en cambio, es nueva.
        if let Some(addons) = temporal.parent() {
            std::fs::create_dir_all(addons).map_err(|e| ErrorNucleo::escritura(addons, &e))?;
        }
        std::fs::create_dir(&temporal).map_err(|e| ErrorNucleo::escritura(&temporal, &e))?;
        // Cada fichero tiene que ser el del diario, en el mismo orden: si no, el paquete cambió.
        let mut esperados = carpeta.ficheros.iter();
        recorrer(&carpeta.entrada, &mut |ruta, contenido| {
            let esperado = esperados
                .next()
                .filter(|f| f.ruta == ruta)
                .ok_or(ErrorNucleo::PlanCaducado {})?;
            escribir_nuevo(&temporal, esperado, contenido)
        })?;
        if esperados.next().is_some() {
            return Err(ErrorNucleo::PlanCaducado {});
        }
        // Si la carpeta apareció (o desapareció, al sustituir) entre medias, no se toca: el plan caducó.
        let addons = carpeta_addons(raiz)?;
        let nombre = destino.file_name().unwrap_or_default().to_string_lossy();
        if existe_sin_mayusculas(&addons, &nombre)? != carpeta.sustituye {
            return Err(ErrorNucleo::PlanCaducado {});
        }
        if carpeta.sustituye {
            sustituir(&temporal, &destino, &apartada(&destino, operacion, n))?;
        } else {
            std::fs::rename(&temporal, &destino)
                .map_err(|e| ErrorNucleo::escritura(&destino, &e))?;
        }
    }
    Ok(())
}

/// Aparta la carpeta de `destino` en `anterior` y pone `nueva` en su sitio. Si lo segundo falla, la anterior vuelve.
fn sustituir(nueva: &Path, destino: &Path, anterior: &Path) -> Result<(), ErrorNucleo> {
    if !sin_enlaces(destino.parent().unwrap_or(destino), destino) {
        return Err(super::enlace(destino));
    }
    std::fs::rename(destino, anterior).map_err(|e| ErrorNucleo::escritura(destino, &e))?;
    if let Err(e) = std::fs::rename(nueva, destino) {
        if let Err(vuelta) = std::fs::rename(anterior, destino) {
            log::warn!(
                "{}: no se pudo devolver a su sitio: {vuelta}",
                anterior.display()
            );
        }
        return Err(ErrorNucleo::escritura(destino, &e));
    }
    Ok(())
}

/// Quita lo que instaló cada carpeta (y lo que quedara en su temporal) si sigue como se instaló, y las carpetas que
/// quedan vacías. Devuelve, con su ruta en disco, lo que se queda: cambió desde entonces o no se pudo quitar.
pub(super) fn quitar(raiz: &Path, operacion: &str, carpetas: &[CarpetaInstalada]) -> Vec<String> {
    let mut quedan = Vec::new();
    for (n, carpeta) in carpetas.iter().enumerate() {
        let Ok(destino) = en_disco(raiz, &carpeta.ruta) else {
            quedan.push(carpeta.ruta.clone());
            continue;
        };
        // La temporal es de la operación por su nombre; la carpeta del addon, solo si tiene algo que se instaló.
        quedan.extend(quitar_de(
            &temporal(&destino, operacion, n),
            &carpeta.ficheros,
            true,
        ));
        let anterior = apartada(&destino, operacion, n);
        // Al sustituir, `destino` solo es lo instalado si la anterior está apartada: si no se llegó a apartar (o ya
        // volvió), `destino` es la carpeta del jugador y no se toca.
        if carpeta.sustituye && !anterior.exists() {
            continue;
        }
        quedan.extend(quitar_de(&destino, &carpeta.ficheros, false));
        if carpeta.sustituye {
            quedan.extend(devolver_anterior(&destino, &anterior));
        }
    }
    quedan
}

/// Devuelve a su sitio la carpeta que se apartó al sustituir, si se apartó. Solo si lo instalado se quitó entero: si
/// queda algo cambiado después, la anterior se queda apartada y se dice.
fn devolver_anterior(destino: &Path, anterior: &Path) -> Option<String> {
    if !anterior.exists() {
        return None;
    }
    if destino.exists() {
        return Some(anterior.display().to_string());
    }
    std::fs::rename(anterior, destino)
        .err()
        .map(|_| anterior.display().to_string())
}

/// Borra la carpeta apartada de cada sustitución: se llama al borrar la operación del historial, cuando ya no se va a
/// deshacer. Devuelve lo que no se pudo borrar.
pub(super) fn borrar_apartadas(
    raiz: &Path,
    operacion: &str,
    carpetas: &[CarpetaInstalada],
) -> Vec<String> {
    carpetas
        .iter()
        .enumerate()
        .filter(|(_, c)| c.sustituye)
        .filter_map(|(n, carpeta)| {
            let anterior = apartada(&en_disco(raiz, &carpeta.ruta).ok()?, operacion, n);
            let borrar = anterior.exists() && !es_enlace(&anterior);
            (borrar && std::fs::remove_dir_all(&anterior).is_err())
                .then(|| anterior.display().to_string())
        })
        .collect()
}

/// Lo que se quedará al deshacer, con su ruta en disco, para avisar antes: ficheros que ya no están como se instalaron,
/// los que se añadieron después y, si la carpeta no se puede recorrer (un enlace dentro, por ejemplo), la carpeta. Si
/// la carpeta sustituyó a otra y algo se queda, la anterior no puede volver: también se dice.
pub(super) fn cambiados(
    raiz: &Path,
    operacion: &str,
    carpetas: &[CarpetaInstalada],
) -> Vec<String> {
    let mut quedan = Vec::new();
    for (n, carpeta) in carpetas.iter().enumerate() {
        let antes = quedan.len();
        let Ok(destino) = en_disco(raiz, &carpeta.ruta) else {
            quedan.push(carpeta.ruta.clone());
            continue;
        };
        if !destino.exists() {
            continue;
        }
        let Ok(actuales) = super::ficheros_de(&destino) else {
            quedan.push(destino.display().to_string());
            continue;
        };
        let instalados: std::collections::HashMap<PathBuf, &str> = carpeta
            .ficheros
            .iter()
            .filter_map(|f| Some((ruta_de_fichero(&destino, &f.ruta)?, f.sha256.as_str())))
            .collect();
        for actual in actuales {
            let intacto = instalados
                .get(&actual)
                .is_some_and(|sha| sha256_de_fichero(&actual).is_ok_and(|actual| actual == *sha));
            if !intacto {
                quedan.push(actual.display().to_string());
            }
        }
        let anterior = apartada(&destino, operacion, n);
        if carpeta.sustituye && quedan.len() > antes && anterior.exists() {
            quedan.push(anterior.display().to_string());
        }
    }
    quedan
}

/// Quita de `base` los ficheros que siguen como se instalaron. Las carpetas vacías se quitan si `base` es de la
/// operación o si se quitó algo de ella: una carpeta vacía del jugador que apareció entre medias no se toca.
fn quitar_de(base: &Path, ficheros: &[FicheroInstalado], propia: bool) -> Vec<String> {
    if !base.exists() || es_enlace(base) {
        return Vec::new();
    }
    let (quedan, quitados) = quitar_ficheros(base, ficheros);
    if propia || quitados > 0 {
        super::quitar_carpetas_vacias(base);
    }
    quedan
}

/// Quita de `base` los ficheros que siguen como se instalaron, sin tocar las carpetas. Devuelve los que se quedan y
/// cuántos se quitaron.
pub(super) fn quitar_ficheros(base: &Path, ficheros: &[FicheroInstalado]) -> (Vec<String>, usize) {
    let mut quedan = Vec::new();
    let mut quitados = 0;
    for fichero in ficheros {
        let Some(ruta) = ruta_de_fichero(base, &fichero.ruta).filter(|r| sin_enlaces(base, r))
        else {
            quedan.push(format!("{}/{}", base.display(), fichero.ruta));
            continue;
        };
        match sha256_de_fichero(&ruta) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Ok(actual) if actual == fichero.sha256 => match std::fs::remove_file(&ruta) {
                Ok(()) => quitados += 1,
                Err(_) => quedan.push(ruta.display().to_string()),
            },
            _ => quedan.push(ruta.display().to_string()),
        }
    }
    (quedan, quitados)
}

/// `Interface/AddOns` de la versión, comprobando que ningún tramo es un enlace o una unión.
fn carpeta_addons(raiz: &Path) -> Result<PathBuf, ErrorNucleo> {
    let mut tramo = raiz.to_path_buf();
    for parte in [CARPETA_INTERFACE, CARPETA_ADDONS] {
        tramo.push(parte);
        if es_enlace(&tramo) {
            return Err(super::enlace(&tramo));
        }
    }
    Ok(tramo)
}

/// La carpeta de un addon en disco, si la ruta del diario es `Interface/AddOns/<nombre>` con un nombre que Windows usa
/// tal cual, y sin enlaces en el camino. El diario está en disco y podría haberse tocado a mano.
fn en_disco(raiz: &Path, ruta: &str) -> Result<PathBuf, ErrorNucleo> {
    let prefijo = format!("{CARPETA_INTERFACE}/{CARPETA_ADDONS}/");
    let nombre = ruta
        .strip_prefix(&prefijo)
        .filter(|n| segmento_literal(n))
        .ok_or_else(|| fuera(ruta))?;
    let carpeta = carpeta_addons(raiz)?.join(nombre);
    if es_enlace(&carpeta) {
        return Err(super::enlace(&carpeta));
    }
    Ok(carpeta)
}

/// Un fichero de la lista, dentro de `base`, si su ruta relativa es segura (como en el ZIP del addon).
pub(super) fn ruta_de_fichero(base: &Path, relativa: &str) -> Option<PathBuf> {
    ruta_relativa_valida(relativa).then(|| {
        let mut ruta = base.to_path_buf();
        ruta.extend(relativa.split('/'));
        ruta
    })
}

/// Ningún tramo de `ruta` por debajo de `base` es un enlace o una unión: seguirlo leería o borraría fuera del addon.
pub(super) fn sin_enlaces(base: &Path, ruta: &Path) -> bool {
    let Ok(relativa) = ruta.strip_prefix(base) else {
        return false;
    };
    let mut tramo = base.to_path_buf();
    relativa.components().all(|parte| {
        tramo.push(parte);
        !es_enlace(&tramo)
    })
}

fn temporal(destino: &Path, operacion: &str, n: usize) -> PathBuf {
    destino.with_file_name(format!("{PREFIJO_TEMPORAL}{operacion}-{n}"))
}

/// Dónde se aparta la carpeta que se sustituye: junto a ella, con un nombre que el juego no carga.
fn apartada(destino: &Path, operacion: &str, n: usize) -> PathBuf {
    destino.with_file_name(format!(
        "{PREFIJO_TEMPORAL}{operacion}-{n}{SUFIJO_APARTADA}"
    ))
}

/// Si en `addons` hay algo que se llame `nombre`, sin distinguir mayúsculas (Windows no las distingue).
fn existe_sin_mayusculas(addons: &Path, nombre: &str) -> Result<bool, ErrorNucleo> {
    let entradas = match std::fs::read_dir(addons) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(ErrorNucleo::lectura(addons, &e)),
        Ok(entradas) => entradas,
    };
    let buscado = nombre.to_lowercase();
    for entrada in entradas {
        let entrada = entrada.map_err(|e| ErrorNucleo::lectura(addons, &e))?;
        if entrada.file_name().to_string_lossy().to_lowercase() == buscado {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(super) fn sha256_de_fichero(ruta: &Path) -> std::io::Result<String> {
    std::fs::File::open(ruta).and_then(|f| sha256_de(std::io::BufReader::new(f)))
}

/// Escribe un fichero que no puede existir todavía (`create_new`), con sus carpetas, copiando `contenido` por partes.
/// Lo escrito tiene que tener el hash del diario: si no, se borra y el plan caducó.
pub(super) fn escribir_nuevo(
    base: &Path,
    esperado: &FicheroInstalado,
    contenido: &mut dyn Read,
) -> Result<(), ErrorNucleo> {
    let ruta = ruta_de_fichero(base, &esperado.ruta).ok_or_else(|| fuera(&esperado.ruta))?;
    if let Some(padre) = ruta.parent() {
        std::fs::create_dir_all(padre).map_err(|e| ErrorNucleo::escritura(padre, &e))?;
    }
    // Otro programa pudo poner una unión dentro de la temporal entre medias.
    if !sin_enlaces(base, &ruta) {
        return Err(super::enlace(&ruta));
    }
    let fichero =
        std::fs::File::create_new(&ruta).map_err(|e| ErrorNucleo::escritura(&ruta, &e))?;
    let resultado = copiar_con_hash(fichero, contenido)
        .map_err(|e| ErrorNucleo::escritura(&ruta, &e))
        .and_then(|sha256| {
            (sha256 == esperado.sha256)
                .then_some(())
                .ok_or(ErrorNucleo::PlanCaducado {})
        });
    if resultado.is_err() {
        // Ni a medias ni distinto del diario: lo que no se pudo escribir entero, o no es lo esperado, no se queda.
        if let Err(e) = std::fs::remove_file(&ruta) {
            log::warn!("{}: no se pudo borrar a medias: {e}", ruta.display());
        }
    }
    resultado
}

/// Copia `contenido` en `fichero`, lo lleva al disco y devuelve el SHA-256 de lo escrito.
fn copiar_con_hash(fichero: std::fs::File, contenido: &mut dyn Read) -> std::io::Result<String> {
    let mut con_hash = EscrituraConHash::new(std::io::BufWriter::new(fichero));
    std::io::copy(contenido, &mut con_hash)?;
    let (salida, _, sha256) = con_hash.terminar();
    salida
        .into_inner()
        .map_err(|e| e.into_error())?
        .sync_all()?;
    Ok(sha256)
}

fn fuera(ruta: &str) -> ErrorNucleo {
    ErrorNucleo::escritura(Path::new(ruta), &"ruta fuera de Interface/AddOns")
}

#[cfg(test)]
mod tests;
