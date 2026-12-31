//! La carpeta de un addon como pieza del paquete (#73): un ZIP con sus ficheros, con rutas relativas a la
//! carpeta. Empaquetar no sigue enlaces; recorrer comprueba cada nombre y que cada fichero no dé más de lo que declara,
//! porque lo que sale de aquí se escribe en `Interface/AddOns` del que importa. El tamaño no decide nada (#126): todo
//! va por partes, sin tener un addon entero en memoria.

use crate::deteccion::CARPETA_ADDONS;
use crate::operaciones::{PREFIJO_TEMPORAL, segmento_literal};
use serde::Serialize;
use std::fmt;
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

/// Profundidad de carpetas dentro del addon. Ninguno real pasa de 5 (medido, 96 addons); corta recorridos absurdos.
const MAX_PROFUNDIDAD: usize = 32;

/// Por qué una carpeta no se empaqueta o un ZIP de addon no se acepta. Va a la interfaz como `{ codigo, detalle }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "codigo", content = "detalle", rename_all = "camelCase")]
pub enum ErrorAddon {
    /// Un fichero del ZIP descomprime más de lo que declara: el ZIP miente sobre su tamaño.
    MasDeLoDeclarado(String),
    /// Un nombre que no se puede escribir de forma segura en Windows (o que sale de la carpeta).
    RutaNoValida(String),
    /// Un enlace o una unión: no se sigue al empaquetar ni se acepta al leer.
    Enlace(String),
    /// No es un ZIP, o una entrada no se puede leer.
    NoSeLee(String),
}

impl fmt::Display for ErrorAddon {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MasDeLoDeclarado(ruta) => write!(f, "da más de lo que declara: {ruta}"),
            Self::RutaNoValida(ruta) => write!(f, "ruta no válida: {ruta}"),
            Self::Enlace(ruta) => write!(f, "enlace: {ruta}"),
            Self::NoSeLee(detalle) => write!(f, "no se lee: {detalle}"),
        }
    }
}

/// Un fichero del addon: su ruta relativa (`/` como separador) y su contenido. Solo para los tests: la app nunca tiene
/// un addon entero en memoria.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FicheroAddon {
    pub ruta: String,
    pub contenido: Vec<u8>,
}

/// Lo que ocupa la carpeta de un addon, sin comprimir.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Medida {
    pub bytes: u64,
    pub ficheros: usize,
}

/// Un fichero encontrado al recorrer la carpeta: su ruta en el ZIP y en disco.
struct Encontrado {
    ruta: String,
    origen: PathBuf,
}

/// Recorre `carpeta` con las mismas comprobaciones que `empaquetar`, sin leer los ficheros: sirve para ofrecer el
/// addon (o decir por qué no viaja) sin comprimir nada.
pub fn medir(carpeta: &Path) -> Result<Medida, ErrorAddon> {
    medida_de(carpeta, Recorrido::default())
}

/// Como `medir`, para la carpeta `Interface` sin lo que no es suyo (`AddOns` y las temporales de la app, #137).
pub fn medir_interfaz(carpeta: &Path) -> Result<Medida, ErrorAddon> {
    medida_de(carpeta, Recorrido::de_interfaz())
}

fn medida_de(carpeta: &Path, mut recorrido: Recorrido) -> Result<Medida, ErrorAddon> {
    recorrido.recorrer(carpeta, "", 0)?;
    Ok(Medida {
        bytes: recorrido.bytes,
        ficheros: recorrido.ficheros.len(),
    })
}

/// Empaqueta `carpeta` en un ZIP que se escribe en `salida` según se comprime, sin tenerlo en memoria; devuelve
/// `salida`. Los enlaces y uniones no se siguen: hacen fallar, porque podrían sacar ficheros de fuera del addon.
pub fn empaquetar<W: Write>(carpeta: &Path, salida: W) -> Result<W, ErrorAddon> {
    empaquetar_recorrido(carpeta, Recorrido::default(), salida)
}

/// Como `empaquetar`, para la carpeta `Interface` sin `AddOns` (#137).
pub fn empaquetar_interfaz<W: Write>(carpeta: &Path, salida: W) -> Result<W, ErrorAddon> {
    empaquetar_recorrido(carpeta, Recorrido::de_interfaz(), salida)
}

fn empaquetar_recorrido<W: Write>(
    carpeta: &Path,
    mut recorrido: Recorrido,
    salida: W,
) -> Result<W, ErrorAddon> {
    let no_se_lee = |e: &dyn fmt::Display| ErrorAddon::NoSeLee(e.to_string());
    recorrido.recorrer(carpeta, "", 0)?;
    let opciones = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    // Sin `Seek`: cada fichero lleva su tamaño detrás de los datos. ZIP64 solo si un fichero pasa de 4 GiB.
    let mut zip = ZipWriter::new_stream(salida).set_auto_large_file();
    for fichero in &recorrido.ficheros {
        let mut origen = std::fs::File::open(&fichero.origen).map_err(|e| no_se_lee(&e))?;
        zip.start_file(fichero.ruta.as_str(), opciones)
            .map_err(|e| no_se_lee(&e))?;
        std::io::copy(&mut origen, &mut zip).map_err(|e| no_se_lee(&e))?;
    }
    zip.finish()
        .map(zip::write::StreamWriter::into_inner)
        .map_err(|e| no_se_lee(&e))
}

/// Lo encontrado al recorrer una carpeta, con los límites ya comprobados.
#[derive(Default)]
struct Recorrido {
    ficheros: Vec<Encontrado>,
    bytes: u64,
    /// La carpeta es `Interface`: en su primer nivel se salta lo que no es de ella.
    interfaz: bool,
}

impl Recorrido {
    fn de_interfaz() -> Self {
        Self {
            interfaz: true,
            ..Self::default()
        }
    }

    fn recorrer(
        &mut self,
        carpeta: &Path,
        prefijo: &str,
        profundidad: usize,
    ) -> Result<(), ErrorAddon> {
        if profundidad > MAX_PROFUNDIDAD {
            return Err(ErrorAddon::RutaNoValida(prefijo.to_owned()));
        }
        let mut entradas: Vec<_> = std::fs::read_dir(carpeta)
            .and_then(|d| d.collect::<Result<Vec<_>, _>>())
            .map_err(|e| ErrorAddon::NoSeLee(e.to_string()))?;
        // Mismo orden en cualquier equipo: el paquete sale igual.
        entradas.sort_by_key(std::fs::DirEntry::file_name);
        for entrada in entradas {
            let nombre = entrada.file_name().into_string().map_err(|nombre| {
                ErrorAddon::RutaNoValida(format!("{prefijo}{}", nombre.to_string_lossy()))
            })?;
            if self.interfaz && prefijo.is_empty() && ajeno_a_interfaz(&nombre) {
                continue;
            }
            let ruta = format!("{prefijo}{nombre}");
            if !segmento_literal(&nombre) {
                return Err(ErrorAddon::RutaNoValida(ruta));
            }
            let tipo = entrada
                .file_type()
                .map_err(|e| ErrorAddon::NoSeLee(e.to_string()))?;
            if tipo.is_symlink() {
                return Err(ErrorAddon::Enlace(ruta));
            }
            if tipo.is_dir() {
                self.recorrer(&entrada.path(), &format!("{ruta}/"), profundidad + 1)?;
            } else {
                let bytes = entrada
                    .metadata()
                    .map_err(|e| ErrorAddon::NoSeLee(e.to_string()))?
                    .len();
                self.anadir(ruta, entrada.path(), bytes)?;
            }
        }
        Ok(())
    }

    fn anadir(&mut self, ruta: String, origen: PathBuf, bytes: u64) -> Result<(), ErrorAddon> {
        self.bytes += bytes;
        self.ficheros.push(Encontrado { ruta, origen });
        Ok(())
    }
}

/// Recorre un ZIP de addon con todas las comprobaciones y da a `visitar` cada fichero, en orden, con su ruta y un
/// lector de su contenido: cada nombre es una ruta relativa de segmentos válidos en Windows, sin enlaces y sin
/// repetidos (sin distinguir mayúsculas), y ningún fichero da más de lo que declara. Devuelve lo que ocupan los
/// ficheros sin comprimir, tal como los declara el ZIP (y ya comprobado).
///
/// Lo que `visitar` no lea se lee igual, para comprobarlo. Si un fichero da de más, `visitar` ya pudo recibir sus
/// primeros bytes (como mucho, lo declarado más uno): quien escribe borra lo escrito al recibir el error.
pub fn recorrer<R, E>(
    zip: R,
    mut visitar: impl FnMut(&str, &mut dyn Read) -> Result<(), E>,
) -> Result<u64, E>
where
    R: Read + Seek,
    E: From<ErrorAddon>,
{
    let no_se_lee = |e: &dyn fmt::Display| E::from(ErrorAddon::NoSeLee(e.to_string()));
    let mut archivo = ZipArchive::new(zip).map_err(|e| no_se_lee(&e))?;
    let mut vistas = std::collections::HashSet::new();
    let mut total: u64 = 0;
    for i in 0..archivo.len() {
        let entrada = archivo.by_index(i).map_err(|e| no_se_lee(&e))?;
        let ruta = entrada.name().map_err(|e| no_se_lee(&e))?.into_owned();
        if entrada.is_symlink() {
            return Err(ErrorAddon::Enlace(ruta).into());
        }
        if entrada.is_dir() {
            // Una carpeta no se escribe (salen de las rutas de sus ficheros), pero su nombre tampoco puede salirse.
            let carpeta = ruta.strip_suffix('/').unwrap_or(&ruta);
            if !ruta_relativa_valida(carpeta) {
                return Err(ErrorAddon::RutaNoValida(ruta).into());
            }
            continue;
        }
        if !ruta_relativa_valida(&ruta) || !vistas.insert(ruta.to_lowercase()) {
            return Err(ErrorAddon::RutaNoValida(ruta).into());
        }
        let declarado = entrada.size();
        let mut contenido = entrada.take(declarado.saturating_add(1));
        visitar(&ruta, &mut contenido)?;
        std::io::copy(&mut contenido, &mut std::io::sink()).map_err(|e| no_se_lee(&e))?;
        if contenido.limit() == 0 {
            return Err(ErrorAddon::MasDeLoDeclarado(ruta).into());
        }
        total = total.saturating_add(declarado);
    }
    Ok(total)
}

/// Comprueba un ZIP de addon entero sin escribir nada. Devuelve lo que ocupa sin comprimir. Solo para los tests: la
/// lectura del paquete lo hace con `recorrer` al comprobar cada pieza.
#[cfg(test)]
pub fn validar<R: Read + Seek>(zip: R) -> Result<u64, ErrorAddon> {
    recorrer(zip, |_, _| Ok::<(), ErrorAddon>(()))
}

/// Lee un ZIP de addon entero en memoria. Solo para los tests.
#[cfg(test)]
pub fn leer(zip: &[u8]) -> Result<Vec<FicheroAddon>, ErrorAddon> {
    let mut ficheros = Vec::new();
    recorrer(std::io::Cursor::new(zip), |ruta, lector| {
        let mut contenido = Vec::new();
        lector
            .read_to_end(&mut contenido)
            .map_err(|e| ErrorAddon::NoSeLee(e.to_string()))?;
        ficheros.push(FicheroAddon {
            ruta: ruta.to_owned(),
            contenido,
        });
        Ok::<(), ErrorAddon>(())
    })?;
    Ok(ficheros)
}

/// `a/b/c.lua`: segmentos literales de Windows separados por `/`, sin `..` ni `.`, sin raíz ni unidad.
pub(crate) fn ruta_relativa_valida(ruta: &str) -> bool {
    let segmentos: Vec<&str> = ruta.split('/').collect();
    segmentos.len() <= MAX_PROFUNDIDAD + 1
        && segmentos
            .iter()
            .all(|s| *s != "." && *s != ".." && segmento_literal(s))
}

/// Una ruta de la pieza de `Interface` (#137): relativa y segura como la de un addon, y fuera de `AddOns`.
pub(crate) fn ruta_de_interfaz_valida(ruta: &str) -> bool {
    ruta_relativa_valida(ruta) && !ruta.split('/').next().is_some_and(ajeno_a_interfaz)
}

/// Lo que hay en `Interface` y no viaja en su pieza: los addons, que tienen la suya, y las temporales de la app.
fn ajeno_a_interfaz(nombre: &str) -> bool {
    nombre.eq_ignore_ascii_case(CARPETA_ADDONS)
        || nombre.to_ascii_lowercase().starts_with(PREFIJO_TEMPORAL)
}

#[cfg(test)]
mod tests;
