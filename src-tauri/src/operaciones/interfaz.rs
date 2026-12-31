//! Ficheros de `Interface` fuera de `AddOns` que añade una importación (#137): sonidos, texturas, fuentes… Solo se
//! añade lo que no existe: nada que copiar antes. El diario guarda cada fichero con su hash y las carpetas que hubo que
//! crear; con eso se quita lo añadido sin tocar lo que alguien cambió después ni las carpetas del jugador.
//!
//! Los ficheros se extraen antes en una carpeta temporal de `Interface` y se mueven al final: un corte a mitad de una
//! escritura no deja un fichero incompleto en su sitio.

use super::carpetas::{
    FicheroInstalado, PREFIJO_TEMPORAL, Recorrer, escribir_nuevo, quitar_ficheros, ruta_de_fichero,
    sha256_de_fichero, sin_enlaces,
};
use super::sha256_de;
use crate::addon_zip::ruta_de_interfaz_valida;
use crate::deteccion::CARPETA_INTERFACE;
use crate::disco::es_enlace;
use crate::error::ErrorNucleo;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Lo que dice el diario de los ficheros añadidos a `Interface`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct InterfazInstalada {
    /// El id de la entrada del paquete de la que salen.
    pub entrada: String,
    /// Rutas relativas a `Interface`, con `/`.
    pub ficheros: Vec<FicheroInstalado>,
    /// Las carpetas que no existían, de fuera adentro, relativas a `Interface`.
    pub carpetas: Vec<String>,
}

/// Los ficheros que añadir, sacados del plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalarInterfaz {
    /// El id de la entrada del paquete.
    pub entrada: String,
    /// Los que el destino no tenía al planificar. Los demás de la pieza no se tocan.
    pub ficheros: Vec<String>,
}

/// El diario de los ficheros: cada uno tiene que caer en `Interface`, fuera de `AddOns`, sin enlaces en el camino, y no
/// existir. Si alguno ya existe o la pieza no lo trae, el plan caducó.
pub(super) fn preparar(
    raiz: &Path,
    pedido: InstalarInterfaz,
    recorrer: &Recorrer,
) -> Result<InterfazInstalada, ErrorNucleo> {
    let base = carpeta_interface(raiz)?;
    let pedidos: HashSet<&str> = pedido.ficheros.iter().map(String::as_str).collect();
    let mut ficheros = Vec::with_capacity(pedidos.len());
    recorrer(&pedido.entrada, &mut |ruta, contenido| {
        if !pedidos.contains(ruta) {
            return Ok(());
        }
        let destino = en_disco(&base, ruta)?;
        if std::fs::symlink_metadata(&destino).is_ok() {
            return Err(ErrorNucleo::PlanCaducado {});
        }
        let sha256 = sha256_de(contenido).map_err(|e| ErrorNucleo::lectura(&destino, &e))?;
        ficheros.push(FicheroInstalado {
            ruta: ruta.to_owned(),
            sha256,
        });
        Ok(())
    })?;
    if ficheros.len() != pedidos.len() {
        return Err(ErrorNucleo::PlanCaducado {});
    }
    Ok(InterfazInstalada {
        carpetas: carpetas_nuevas(&base, &ficheros),
        entrada: pedido.entrada,
        ficheros,
    })
}

/// Las carpetas de `ficheros` que aún no existen, cada una detrás de la que la contiene.
fn carpetas_nuevas(base: &Path, ficheros: &[FicheroInstalado]) -> Vec<String> {
    let mut vistas = HashSet::new();
    let mut nuevas = Vec::new();
    for fichero in ficheros {
        for (fin, _) in fichero.ruta.match_indices('/') {
            let carpeta = &fichero.ruta[..fin];
            let falta = ruta_de_fichero(base, carpeta).is_some_and(|c| !c.exists());
            if falta && vistas.insert(carpeta.to_lowercase()) {
                nuevas.push(carpeta.to_owned());
            }
        }
    }
    nuevas
}

/// Extrae los ficheros del diario en una temporal y los mueve a su sitio, si siguen sin existir. Para en el primer
/// fallo; quien llama restaura (`quitar`).
pub(super) fn instalar(
    raiz: &Path,
    operacion: &str,
    interfaz: &InterfazInstalada,
    recorrer: &Recorrer,
) -> Result<(), ErrorNucleo> {
    let base = carpeta_interface(raiz)?;
    std::fs::create_dir_all(&base).map_err(|e| ErrorNucleo::escritura(&base, &e))?;
    let temporal = temporal(&base, operacion);
    std::fs::create_dir(&temporal).map_err(|e| ErrorNucleo::escritura(&temporal, &e))?;
    let esperados: HashMap<&str, &FicheroInstalado> = interfaz
        .ficheros
        .iter()
        .map(|f| (f.ruta.as_str(), f))
        .collect();
    let mut extraidos = 0;
    recorrer(&interfaz.entrada, &mut |ruta, contenido| {
        let Some(esperado) = esperados.get(ruta) else {
            return Ok(());
        };
        extraidos += 1;
        escribir_nuevo(&temporal, esperado, contenido)
    })?;
    if extraidos != interfaz.ficheros.len() {
        return Err(ErrorNucleo::PlanCaducado {});
    }
    for fichero in &interfaz.ficheros {
        mover(&base, &temporal, &fichero.ruta)?;
    }
    quitar_temporal(&temporal);
    Ok(())
}

/// Mueve un fichero de la temporal a su sitio. `rename` pisaría uno que ya existiera: se mira justo antes.
fn mover(base: &Path, temporal: &Path, relativa: &str) -> Result<(), ErrorNucleo> {
    let origen = ruta_de_fichero(temporal, relativa).ok_or_else(|| fuera(relativa))?;
    let destino = en_disco(base, relativa)?;
    if let Some(padre) = destino.parent() {
        std::fs::create_dir_all(padre).map_err(|e| ErrorNucleo::escritura(padre, &e))?;
    }
    if std::fs::symlink_metadata(&destino).is_ok() {
        return Err(ErrorNucleo::PlanCaducado {});
    }
    std::fs::rename(&origen, &destino).map_err(|e| ErrorNucleo::escritura(&destino, &e))
}

/// Quita los ficheros que siguen como se añadieron y las carpetas que se crearon, si quedan vacías. Devuelve, con su
/// ruta en disco, lo que se queda.
pub(super) fn quitar(raiz: &Path, operacion: &str, interfaz: &InterfazInstalada) -> Vec<String> {
    let Ok(base) = carpeta_interface(raiz) else {
        return vec![CARPETA_INTERFACE.to_owned()];
    };
    // Un fichero que sigue en la temporal no llegó a moverse: si en su destino hay uno igual, es del jugador.
    let temporal = temporal(&base, operacion);
    let movidos = interfaz
        .ficheros
        .iter()
        .filter(|f| !ruta_de_fichero(&temporal, &f.ruta).is_some_and(|r| r.exists()));
    // El diario está en disco y podría haberse tocado a mano: una ruta en `AddOns` no se borra.
    let (validos, ajenos): (Vec<_>, Vec<_>) = movidos
        .cloned()
        .partition(|f| ruta_de_interfaz_valida(&f.ruta));
    quitar_temporal(&temporal);
    let (mut quedan, _) = quitar_ficheros(&base, &validos);
    quedan.extend(ajenos.into_iter().map(|f| f.ruta));
    for carpeta in interfaz.carpetas.iter().rev() {
        if let Ok(ruta) = en_disco(&base, carpeta) {
            // Solo quita carpetas vacías: si hay algo dentro, se queda.
            std::fs::remove_dir(ruta).ok();
        }
    }
    quedan
}

/// Los ficheros añadidos que ya no están como se añadieron: al deshacer se quedan. Los que ya no existen no cuentan.
pub(super) fn cambiados(raiz: &Path, interfaz: &InterfazInstalada) -> Vec<String> {
    let Ok(base) = carpeta_interface(raiz) else {
        return vec![CARPETA_INTERFACE.to_owned()];
    };
    interfaz
        .ficheros
        .iter()
        .filter_map(|fichero| {
            let Ok(ruta) = en_disco(&base, &fichero.ruta) else {
                return Some(fichero.ruta.clone());
            };
            let intacto = match sha256_de_fichero(&ruta) {
                Ok(actual) => actual == fichero.sha256,
                Err(e) => e.kind() == std::io::ErrorKind::NotFound,
            };
            (!intacto).then(|| ruta.display().to_string())
        })
        .collect()
}

/// La temporal es de la operación por su nombre: se quita entera, con lo que quedara a medias.
fn quitar_temporal(temporal: &Path) {
    if !temporal.exists() || es_enlace(temporal) {
        return;
    }
    if let Err(e) = std::fs::remove_dir_all(temporal) {
        log::warn!("{}: no se pudo borrar la temporal: {e}", temporal.display());
    }
}

fn temporal(base: &Path, operacion: &str) -> PathBuf {
    base.join(format!("{PREFIJO_TEMPORAL}{operacion}-interfaz"))
}

/// `Interface` de la versión, que no puede ser un enlace ni una unión.
fn carpeta_interface(raiz: &Path) -> Result<PathBuf, ErrorNucleo> {
    let base = raiz.join(CARPETA_INTERFACE);
    if es_enlace(&base) {
        return Err(super::enlace(&base));
    }
    Ok(base)
}

/// Una ruta del diario o del paquete en disco, si es de `Interface` fuera de `AddOns` y sin enlaces en el camino.
fn en_disco(base: &Path, relativa: &str) -> Result<PathBuf, ErrorNucleo> {
    let ruta = ruta_de_fichero(base, relativa)
        .filter(|_| ruta_de_interfaz_valida(relativa))
        .ok_or_else(|| fuera(relativa))?;
    if !sin_enlaces(base, &ruta) {
        return Err(super::enlace(&ruta));
    }
    Ok(ruta)
}

fn fuera(ruta: &str) -> ErrorNucleo {
    ErrorNucleo::escritura(
        Path::new(ruta),
        &"ruta fuera de Interface o dentro de AddOns",
    )
}

#[cfg(test)]
mod tests;
