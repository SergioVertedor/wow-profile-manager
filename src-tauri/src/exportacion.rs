//! Exportación (`docs/architecture.md`): arma las piezas de un personaje para un `.wowprofile`: los ficheros que se
//! copian sin leer Lua y la configuración de addons (#56), y las carpetas de los addons (#73). Solo
//! lee; el paquete lo escribe Paquetes.

use crate::addon_zip::{self, ErrorAddon, Medida};
use crate::addons::Addon;
use crate::claves_personaje::claves_de_personaje;
use crate::config_addons::{self, ConfigAddons, NoExportable, Pista, Regla, id_unico};
use crate::descubrimiento::{CARPETA_SAVED_VARIABLES as CARPETA_SV, nombres_de_carpetas};
use crate::deteccion::{self, CARPETA_INTERFACE, PersonajeUbicado, Producto};
use crate::error::ErrorNucleo;
use crate::modo_edicion;
use crate::operaciones::{ahora_rfc3339, segmento_literal};
use crate::paquetes::{
    AddonPaquete, Ambito, AmbitoEntrada, CarpetaAddon, CarpetaInterfaz, Categoria, DeAddon,
    MARCADOR, Origen, Paquete, Perfil, Pieza, RefAdaptador, Tipo, id_de_addon_valido,
};
use crate::piezas::{
    ACTIVADO, DESACTIVADO, FUENTES, Filtro, Fuente, Quitadas, filtrar_addons, filtrar_opciones,
    lineas_addons,
};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

const MAX_NOMBRE: usize = 80;
const MAX_DESCRIPCION: usize = 500;
pub const EXTENSION: &str = "wowprofile";
/// Caracteres que Windows no admite en un nombre de fichero.
const NO_ADMITIDOS_EN_FICHERO: &[char] = &['<', '>', ':', '"', '/', '\\', '|', '?', '*'];
/// Las piezas de carpeta de addon: `carpeta-<addon>`. Ninguna otra pieza empieza así.
const PREFIJO_ID_CARPETA: &str = "carpeta-";
/// La pieza con lo que hay en `Interface` fuera de `AddOns` (#137).
const ID_INTERFAZ: &str = "ficheros-interfaz";

/// Lo que ve el diálogo de exportar: sin el contenido.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Propuesta {
    pub piezas: Vec<PiezaPropuesta>,
    /// Ids de las piezas que ya traen `@@WOWPROFILE:` y no viajan.
    pub apartadas: Vec<String>,
    /// Lo que no se puede exportar de cada addon, con su motivo.
    pub no_exportables: Vec<NoExportable>,
    /// Addons cuya carpeta no viaja (solo su enlace, en la lista de addons del paquete), con su motivo.
    pub carpetas_no_exportables: Vec<CarpetaNoExportable>,
    /// Por qué no viajan los ficheros de `Interface` fuera de `AddOns`, si los hay y no pueden.
    pub interfaz_no_exportable: Option<ErrorAddon>,
    pub juego_abierto: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CarpetaNoExportable {
    pub addon: String,
    pub motivo: ErrorAddon,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PiezaPropuesta {
    pub id: String,
    pub categoria: Categoria,
    pub tipo: Tipo,
    pub ambito: AmbitoEntrada,
    /// En una carpeta de addon, lo que ocupa sin comprimir.
    pub bytes: u64,
    /// Líneas que se quitan al filtrar, por motivo.
    pub quitadas: Vec<Quitadas>,
    /// Si sale marcada en el diálogo (`docs/flows.md`, «Export», paso 3).
    pub marcada: bool,
    /// Solo en `config-addon`.
    pub addon: Option<String>,
    pub variable: Option<String>,
    /// Nombre del perfil AceDB tal como lo ve quien exporta.
    pub perfil: Option<String>,
    pub regla: Option<Regla>,
    pub version_no_medida: bool,
    pub pistas: Vec<Pista>,
}

/// Todo lo que se puede llevar del personaje ahora mismo.
struct Disponible {
    /// Ficheros del personaje y de la cuenta (no la configuración de addons), sin las apartadas.
    ficheros: Vec<Pieza>,
    apartadas: Vec<String>,
    config: ConfigAddons,
    carpetas: Vec<CarpetaDisponible>,
    interfaz: Option<InterfazDisponible>,
}

/// Lo que hay en `Interface` fuera de `AddOns`, y lo que ocupa o por qué no puede viajar.
struct InterfazDisponible {
    origen: PathBuf,
    medida: Result<Medida, ErrorAddon>,
}

/// La carpeta de un addon instalado y lo que ocupa, o por qué no puede viajar.
struct CarpetaDisponible {
    id: String,
    carpeta: String,
    origen: PathBuf,
    medida: Result<Medida, ErrorAddon>,
    /// Sale marcada: el personaje la usa o es dependencia de una que usa.
    marcada: bool,
}

/// Lo que el jugador pide exportar.
pub struct Pedido {
    pub seleccion: Vec<String>,
    pub nombre: String,
    pub descripcion: String,
}

/// Qué se puede exportar del personaje ahora mismo, para el diálogo.
pub fn propuesta_de(
    personaje: &PersonajeUbicado,
    juego_abierto: bool,
) -> Result<Propuesta, ErrorNucleo> {
    let addons = deteccion::addons_de(&personaje.raiz_version, personaje.producto)?;
    Ok(propuesta(
        disponible(personaje, &addons.addons)?,
        juego_abierto,
    ))
}

/// El paquete con lo pedido, leído del disco en este momento (lo que se guarda es lo que hay al guardar).
pub fn paquete(personaje: &PersonajeUbicado, pedido: &Pedido) -> Result<Paquete, ErrorNucleo> {
    let (Some(build), Some(interfaz)) =
        deteccion::origen_de(&personaje.raiz_version, personaje.producto)?
    else {
        return Err(ErrorNucleo::ExportacionSinVersion {});
    };
    let addons = deteccion::addons_de(&personaje.raiz_version, personaje.producto)?;
    let disponible = disponible(personaje, &addons.addons)?;
    let carpetas = elegir_carpetas(&disponible.carpetas, &pedido.seleccion)?;
    let de_interfaz = elegir_interfaz(disponible.interfaz, &pedido.seleccion)?;
    let todas = disponible
        .ficheros
        .into_iter()
        .chain(disponible.config.piezas.into_iter().map(|p| p.pieza))
        .collect();
    let (elegidas, perfil) = elegir(
        todas,
        !carpetas.is_empty() || de_interfaz.is_some(),
        pedido,
        ahora_rfc3339(),
    )?;
    let origen = Origen {
        producto: personaje.producto.codigo(),
        build,
        interfaz,
    };
    let addons = addons_del_paquete(&elegidas, &carpetas, &addons.addons, personaje.producto);
    Paquete::nuevo(perfil, origen, addons, elegidas)?
        .con_carpetas(carpetas)?
        .con_interfaz(de_interfaz)
}

/// Los ficheros de `Interface`, si se pidieron y pueden viajar.
fn elegir_interfaz(
    interfaz: Option<InterfazDisponible>,
    seleccion: &[String],
) -> Result<Option<CarpetaInterfaz>, ErrorNucleo> {
    if !seleccion.iter().any(|id| id == ID_INTERFAZ) {
        return Ok(None);
    }
    interfaz
        .map(|InterfazDisponible { origen, medida }| match medida {
            Ok(medida) => Ok(CarpetaInterfaz {
                id: ID_INTERFAZ.to_owned(),
                origen,
                bytes: medida.bytes,
                ficheros: medida.ficheros,
            }),
            Err(motivo) => Err(ErrorNucleo::InterfazNoEmpaquetada {
                detalle: motivo.to_string(),
            }),
        })
        .transpose()
}

/// Las carpetas pedidas que pueden viajar. Juntas, sin comprimir, no pueden pasar del límite de addons del formato.
fn elegir_carpetas(
    carpetas: &[CarpetaDisponible],
    seleccion: &[String],
) -> Result<Vec<CarpetaAddon>, ErrorNucleo> {
    let elegidas = carpetas
        .iter()
        .filter(|c| seleccion.contains(&c.id))
        .map(|c| match &c.medida {
            Ok(medida) => Ok((c, medida)),
            Err(motivo) => Err(ErrorNucleo::AddonNoEmpaquetado {
                addon: c.carpeta.clone(),
                detalle: motivo.to_string(),
            }),
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(elegidas
        .into_iter()
        .map(|(c, m)| CarpetaAddon {
            id: c.id.clone(),
            carpeta: c.carpeta.clone(),
            origen: c.origen.clone(),
            bytes: m.bytes,
            ficheros: m.ficheros,
        })
        .collect())
}

/// El nombre que propone el diálogo de guardar (#129): `<personaje>-<AAAA-MM-DD>.wowprofile`, con el nombre del
/// personaje en los datos (o el de su carpeta si no se sabe) y la fecha del día.
pub fn nombre_propuesto(personaje: &PersonajeUbicado, fecha: time::Date) -> String {
    let nombre = personaje.clave().unwrap_or(&personaje.personaje);
    nombre_de_fichero(&format!(
        "{nombre}-{:04}-{:02}-{:02}",
        fecha.year(),
        u8::from(fecha.month()),
        fecha.day()
    ))
}

/// `<nombre>.wowprofile` sin los caracteres que Windows no admite. El nombre ya viene validado (no vacío).
pub fn nombre_de_fichero(nombre: &str) -> String {
    let limpio: String = nombre
        .trim()
        .chars()
        .map(|c| {
            if c.is_control() || NO_ADMITIDOS_EN_FICHERO.contains(&c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let limpio = limpio.trim_end_matches(['.', ' ']);
    let limpio = if limpio.is_empty() { "perfil" } else { limpio };
    // `CON.wowprofile` también es el dispositivo `CON` para Windows.
    let sufijo = if segmento_literal(limpio) { "" } else { "_" };
    format!("{limpio}{sufijo}.{EXTENSION}")
}

/// La ruta elegida, con la extensión del formato si el usuario la quitó.
pub fn con_extension(ruta: PathBuf) -> PathBuf {
    let tiene = ruta
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION));
    if tiene {
        return ruta;
    }
    let mut texto = ruta.into_os_string();
    texto.push(format!(".{EXTENSION}"));
    PathBuf::from(texto)
}

fn disponible(personaje: &PersonajeUbicado, addons: &[Addon]) -> Result<Disponible, ErrorNucleo> {
    let (ficheros, apartadas) = piezas(personaje, addons)?;
    let config = config_addons::de_personaje(personaje, addons, &claves_de_cuenta(personaje)?);
    let mut en_uso = addons_en_uso(
        ficheros
            .iter()
            .chain(config.piezas.iter().map(|p| &p.pieza)),
    );
    en_uso.extend(cargados_sin_linea(&ficheros, addons, personaje.producto));
    let desactivados = addons_con_valor(&ficheros, DESACTIVADO);
    let marcadas = con_dependencias(&en_uso, &desactivados, addons);
    let carpetas = carpetas_instaladas(personaje, addons, &marcadas);
    Ok(Disponible {
        ficheros,
        apartadas,
        config,
        carpetas,
        interfaz: interfaz_disponible(personaje),
    })
}

/// Lo que hay en `Interface` fuera de `AddOns`, medido sin leerlo. `None` si no hay nada.
fn interfaz_disponible(personaje: &PersonajeUbicado) -> Option<InterfazDisponible> {
    let origen = personaje.raiz_version.join(CARPETA_INTERFACE);
    if !origen.is_dir() {
        return None;
    }
    let medida = addon_zip::medir_interfaz(&origen);
    let vacia = medida.as_ref().is_ok_and(|m| m.ficheros == 0);
    (!vacia).then_some(InterfazDisponible { origen, medida })
}

/// Las carpetas de todos los addons instalados, medidas sin leerlas (#126). Salen marcadas las de `marcadas` (en
/// minúsculas).
fn carpetas_instaladas(
    personaje: &PersonajeUbicado,
    addons: &[Addon],
    marcadas: &HashSet<String>,
) -> Vec<CarpetaDisponible> {
    let raiz = deteccion::carpeta_addons(&personaje.raiz_version);
    let mut ids = HashSet::new();
    addons
        .iter()
        .map(|a| {
            let origen = raiz.join(&a.carpeta);
            // El formato solo admite carpetas que son un `id` de addon.
            let medida = if id_de_addon_valido(&a.carpeta) {
                addon_zip::medir(&origen)
            } else {
                Err(ErrorAddon::RutaNoValida(a.carpeta.clone()))
            };
            CarpetaDisponible {
                id: id_unico(&mut ids, PREFIJO_ID_CARPETA, &a.carpeta, ""),
                carpeta: a.carpeta.clone(),
                origen,
                medida,
                marcada: marcadas.contains(&a.carpeta.to_lowercase()),
            }
        })
        .collect()
}

/// `en_uso` (carpetas en minúsculas) más las dependencias instaladas de esos addons, también las indirectas: las
/// obligatorias y las opcionales del `.toc`. Una opcional que el addon trae dentro (`Ace3`, `LibStub`…) no está
/// instalada como carpeta y no cuenta, y una que el personaje tiene desactivada en `AddOns.txt` (`desactivados`, en
/// minúsculas) tampoco: la desactivó a propósito.
fn con_dependencias(
    en_uso: &HashSet<String>,
    desactivados: &HashSet<String>,
    addons: &[Addon],
) -> HashSet<String> {
    let por_carpeta: HashMap<String, &Addon> = addons
        .iter()
        .map(|a| (a.carpeta.to_lowercase(), a))
        .collect();
    let mut marcadas: HashSet<String> = en_uso.clone();
    let mut pendientes: Vec<String> = en_uso.iter().cloned().collect();
    while let Some(carpeta) = pendientes.pop() {
        let Some(addon) = por_carpeta.get(&carpeta) else {
            continue;
        };
        for dependencia in addon
            .datos
            .dependencias
            .iter()
            .chain(&addon.datos.dependencias_opcionales)
        {
            let dependencia = dependencia.to_lowercase();
            let cuenta =
                por_carpeta.contains_key(&dependencia) && !desactivados.contains(&dependencia);
            if cuenta && marcadas.insert(dependencia.clone()) {
                pendientes.push(dependencia);
            }
        }
    }
    marcadas
}

/// Cómo se llaman en los datos los personajes de su cuenta: los de `profileKeys` y los de las carpetas.
fn claves_de_cuenta(personaje: &PersonajeUbicado) -> Result<HashSet<String>, ErrorNucleo> {
    let cuenta = personaje.carpeta_cuenta();
    let mut claves = claves_de_personaje(&cuenta.join(CARPETA_SV))?;
    claves.extend(nombres_de_carpetas(&cuenta, personaje.producto)?);
    Ok(claves)
}

/// Las piezas que tiene ahora en disco el personaje, sin las apartadas por el marcador (que van aparte).
fn piezas(
    personaje: &PersonajeUbicado,
    addons: &[Addon],
) -> Result<(Vec<Pieza>, Vec<String>), ErrorNucleo> {
    let instalados: HashSet<String> = addons.iter().map(|a| a.carpeta.to_lowercase()).collect();
    let mut piezas = Vec::new();
    let mut apartadas = Vec::new();
    for fuente in &FUENTES {
        let Some(pieza) = leer_pieza(personaje, fuente, &instalados)? else {
            continue;
        };
        if contiene(&pieza.contenido, MARCADOR) {
            apartadas.push(pieza.id.clone());
        } else {
            piezas.push(pieza);
        }
    }
    Ok((piezas, apartadas))
}

fn propuesta(disponible: Disponible, juego_abierto: bool) -> Propuesta {
    let ficheros = disponible.ficheros.iter().map(|p| PiezaPropuesta {
        marcada: true,
        ..propuesta_de_pieza(p)
    });
    let config = disponible.config.piezas.iter().map(|p| {
        let de_addon = p.pieza.addon.as_ref();
        PiezaPropuesta {
            marcada: p.marcada,
            addon: de_addon.map(|d| d.addon.clone()),
            variable: de_addon.and_then(|d| d.variable.clone()),
            perfil: p.perfil.clone(),
            regla: Some(p.regla),
            version_no_medida: p.version_no_medida,
            pistas: p.pistas.clone(),
            ..propuesta_de_pieza(&p.pieza)
        }
    });
    let carpetas = disponible.carpetas.iter().filter_map(|c| {
        let medida = c.medida.as_ref().ok()?;
        Some(PiezaPropuesta {
            // Se ofrecen todas; marcadas las que usa el personaje y sus dependencias (#126). Quien exporta decide, y la
            // interfaz avisa de los riesgos y la licencia.
            marcada: c.marcada,
            addon: Some(c.carpeta.clone()),
            ..propuesta_de_carpeta(&c.id, Categoria::Addon, medida)
        })
    });
    let medida_interfaz = disponible.interfaz.as_ref().map(|i| &i.medida);
    let interfaz = medida_interfaz
        .and_then(|medida| medida.as_ref().ok())
        .map(|medida| PiezaPropuesta {
            marcada: true,
            ..propuesta_de_carpeta(ID_INTERFAZ, Categoria::FicherosInterfaz, medida)
        });
    let interfaz_no_exportable = medida_interfaz.and_then(|medida| medida.as_ref().err());
    let carpetas_no_exportables = disponible
        .carpetas
        .iter()
        // Solo las que habrían salido marcadas: de un addon que el personaje no usa, a quien importe no le falta nada.
        .filter(|c| c.marcada)
        .filter_map(|c| {
            let motivo = c.medida.as_ref().err()?;
            Some(CarpetaNoExportable {
                addon: c.carpeta.clone(),
                motivo: motivo.clone(),
            })
        })
        .collect();
    Propuesta {
        interfaz_no_exportable: interfaz_no_exportable.cloned(),
        piezas: ficheros
            .chain(config)
            .chain(carpetas)
            .chain(interfaz)
            .collect(),
        apartadas: disponible.apartadas,
        no_exportables: disponible.config.no_exportables,
        carpetas_no_exportables,
        juego_abierto,
    }
}

fn propuesta_de_carpeta(id: &str, categoria: Categoria, medida: &Medida) -> PiezaPropuesta {
    PiezaPropuesta {
        id: id.to_owned(),
        categoria,
        tipo: Tipo::Carpeta,
        ambito: AmbitoEntrada::Instalacion,
        bytes: medida.bytes,
        quitadas: Vec::new(),
        marcada: false,
        addon: None,
        variable: None,
        perfil: None,
        regla: None,
        version_no_medida: false,
        pistas: Vec::new(),
    }
}

fn propuesta_de_pieza(pieza: &Pieza) -> PiezaPropuesta {
    PiezaPropuesta {
        id: pieza.id.clone(),
        categoria: pieza.categoria,
        tipo: pieza.tipo,
        ambito: pieza.ambito.into(),
        bytes: pieza.contenido.len() as u64,
        quitadas: pieza.quitadas.clone(),
        marcada: false,
        addon: None,
        variable: None,
        // El Modo Edición lleva aquí el nombre del diseño.
        perfil: pieza.addon.as_ref().and_then(|d| d.perfil.clone()),
        regla: None,
        version_no_medida: false,
        pistas: Vec::new(),
    }
}

/// Se queda con las piezas pedidas y valida nombre y descripción. Sin piezas solo vale si viaja alguna carpeta.
fn elegir(
    piezas: Vec<Pieza>,
    con_carpetas: bool,
    pedido: &Pedido,
    creado: String,
) -> Result<(Vec<Pieza>, Perfil), ErrorNucleo> {
    let nombre = pedido.nombre.trim();
    let descripcion = pedido.descripcion.trim();
    let largo = |t: &str| t.chars().count();
    if nombre.is_empty() || largo(nombre) > MAX_NOMBRE || largo(descripcion) > MAX_DESCRIPCION {
        return Err(ErrorNucleo::PerfilNoValido {});
    }
    let elegidas: Vec<_> = piezas
        .into_iter()
        .filter(|p| pedido.seleccion.contains(&p.id))
        .collect();
    if elegidas.is_empty() && !con_carpetas {
        return Err(ErrorNucleo::SeleccionVacia {});
    }
    let perfil = Perfil {
        nombre: nombre.to_owned(),
        descripcion: (!descripcion.is_empty()).then(|| descripcion.to_owned()),
        creado,
    };
    Ok((elegidas, perfil))
}

/// Los addons instalados que cargan con el `AddOns.txt` del paquete, si viaja (sin los del cliente), los de las piezas
/// `config-addon` y los que viajan con su carpeta: quien importa ve qué le falta y dónde conseguirlo.
fn addons_del_paquete(
    piezas: &[Pieza],
    carpetas: &[CarpetaAddon],
    addons: &[Addon],
    producto: Producto,
) -> Vec<AddonPaquete> {
    let mut activos = addons_en_uso(piezas);
    if piezas
        .iter()
        .any(|p| p.categoria == Categoria::AddonsActivos)
    {
        activos.extend(cargados_sin_linea(piezas, addons, producto));
    }
    activos.extend(carpetas.iter().map(|c| c.carpeta.to_lowercase()));
    addons
        .iter()
        .filter(|a| activos.contains(&a.carpeta.to_lowercase()))
        .filter_map(|a| {
            AddonPaquete::nuevo(
                &a.carpeta,
                a.datos.titulo.as_deref(),
                a.datos.version.as_deref(),
                a.datos.enlace.as_deref(),
                &a.datos.dependencias,
            )
        })
        .collect()
}

/// Las carpetas (en minúsculas) de los addons que activa un `AddOns.txt` de `piezas` o que tienen configuración en
/// ellas.
fn addons_en_uso<'a>(piezas: impl IntoIterator<Item = &'a Pieza>) -> HashSet<String> {
    let piezas: Vec<&Pieza> = piezas.into_iter().collect();
    let mut activos = addons_con_valor(piezas.iter().copied(), ACTIVADO);
    activos.extend(
        piezas
            .iter()
            .filter_map(|p| p.addon.as_ref())
            .filter(|d| !d.addon.is_empty())
            .map(|d| d.addon.to_lowercase()),
    );
    activos
}

/// Las carpetas (en minúsculas) de los addons instalados que el `AddOns.txt` de `piezas` no menciona y el juego carga
/// igualmente [V, #135]: el fichero solo lista lo que había la última vez que se guardó. Si no hay `AddOns.txt`, ninguno
/// tiene línea.
fn cargados_sin_linea(piezas: &[Pieza], addons: &[Addon], producto: Producto) -> HashSet<String> {
    let activados = addons_con_valor(piezas, ACTIVADO);
    let desactivados = addons_con_valor(piezas, DESACTIVADO);
    let mut no_cargan: HashSet<String> = desactivados.clone();
    no_cargan.extend(
        addons
            .iter()
            .filter(|a| !a.admite_juego(producto) || a.datos.desactivado_por_defecto)
            .map(|a| a.carpeta.to_lowercase())
            .filter(|carpeta| !activados.contains(carpeta)),
    );
    arrastrar_dependientes(&mut no_cargan, addons);
    addons
        .iter()
        .map(|a| a.carpeta.to_lowercase())
        .filter(|carpeta| !activados.contains(carpeta) && !no_cargan.contains(carpeta))
        .collect()
}

/// Añade a `no_cargan` los addons que necesitan uno de ellos, también indirectamente: un addon no carga si no carga una
/// dependencia obligatoria.
fn arrastrar_dependientes(no_cargan: &mut HashSet<String>, addons: &[Addon]) {
    loop {
        let arrastrados: Vec<String> = addons
            .iter()
            .filter(|a| {
                a.datos
                    .dependencias
                    .iter()
                    .any(|d| no_cargan.contains(&d.to_lowercase()))
            })
            .map(|a| a.carpeta.to_lowercase())
            .filter(|carpeta| !no_cargan.contains(carpeta))
            .collect();
        if arrastrados.is_empty() {
            break;
        }
        no_cargan.extend(arrastrados);
    }
}

/// Las carpetas (en minúsculas) que un `AddOns.txt` de `piezas` deja con `valor` (`enabled` o `disabled`).
fn addons_con_valor<'a>(
    piezas: impl IntoIterator<Item = &'a Pieza>,
    valor: &str,
) -> HashSet<String> {
    piezas
        .into_iter()
        .filter(|p| p.categoria == Categoria::AddonsActivos)
        .flat_map(|lista| {
            lineas_addons(&lista.contenido)
                .filter(|(_, v)| v.eq_ignore_ascii_case(valor))
                .map(|(carpeta, _)| carpeta.to_lowercase())
                .collect::<Vec<_>>()
        })
        .collect()
}

fn leer_pieza(
    personaje: &PersonajeUbicado,
    fuente: &Fuente,
    instalados: &HashSet<String>,
) -> Result<Option<Pieza>, ErrorNucleo> {
    for &ambito in fuente.origenes {
        let ruta = carpeta_de(personaje, ambito).join(fuente.fichero);
        if !ruta.is_file() {
            continue;
        }
        let bytes = std::fs::read(&ruta).map_err(|e| ErrorNucleo::lectura(&ruta, &e))?;
        let (contenido, quitadas, tipo) = match fuente.filtro {
            Filtro::Ninguno => (bytes, Vec::new(), Tipo::Fichero),
            Filtro::Opciones => con_tipo(filtrar_opciones(&bytes)),
            Filtro::Addons => con_tipo(filtrar_addons(&bytes, instalados)),
            Filtro::ModoEdicion => return pieza_modo_edicion(personaje, fuente, ambito, &bytes),
        };
        return Ok(Some(Pieza {
            id: fuente.id.to_owned(),
            categoria: fuente.categoria,
            tipo,
            ambito,
            destino: fuente.destino.to_owned(),
            contenido,
            quitadas,
            addon: None,
        }));
    }
    Ok(None)
}

/// El diseño del Modo Edición que usa el personaje, si es uno propio. Si los ficheros no se entienden no se exporta
/// (queda en el registro de diagnóstico): mejor no llevarlo que llevar algo roto.
fn pieza_modo_edicion(
    personaje: &PersonajeUbicado,
    fuente: &Fuente,
    ambito: Ambito,
    cuenta: &[u8],
) -> Result<Option<Pieza>, ErrorNucleo> {
    let ruta = personaje.carpeta().join(modo_edicion::FICHERO_PERSONAJE);
    if !ruta.is_file() {
        return Ok(None);
    }
    let del_personaje = std::fs::read(&ruta).map_err(|e| ErrorNucleo::lectura(&ruta, &e))?;
    let (nombre, contenido) = match modo_edicion::exportar(cuenta, &del_personaje) {
        Ok(Some(diseno)) => diseno,
        Ok(None) => return Ok(None),
        Err(motivo) => {
            log::warn!("Modo Edición de {} no exportado: {motivo}", ruta.display());
            return Ok(None);
        }
    };
    Ok(Some(Pieza {
        id: fuente.id.to_owned(),
        categoria: fuente.categoria,
        tipo: Tipo::Adaptador,
        ambito,
        destino: fuente.destino.to_owned(),
        contenido,
        quitadas: Vec::new(),
        addon: Some(DeAddon {
            perfil: Some(nombre),
            adaptador: Some(RefAdaptador {
                id: modo_edicion::ADAPTADOR.to_owned(),
                version: modo_edicion::VERSION_ADAPTADOR,
            }),
            ..DeAddon::default()
        }),
    }))
}

fn con_tipo((contenido, quitadas): (Vec<u8>, Vec<Quitadas>)) -> (Vec<u8>, Vec<Quitadas>, Tipo) {
    (contenido, quitadas, Tipo::FicheroFiltrado)
}

fn carpeta_de(personaje: &PersonajeUbicado, ambito: Ambito) -> PathBuf {
    match ambito {
        Ambito::Personaje => personaje.carpeta(),
        Ambito::Cuenta => personaje.carpeta_cuenta(),
    }
}

fn contiene(bytes: &[u8], buscado: &[u8]) -> bool {
    bytes.windows(buscado.len()).any(|v| v == buscado)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::piezas::Motivo;
    use crate::toc::Toc;
    use std::fs::{create_dir_all, write};
    use std::path::Path;

    const CUENTA_PRUEBA: &str = "123#1";

    fn personaje(raiz: &Path) -> PersonajeUbicado {
        let ubicado = PersonajeUbicado {
            raiz_version: raiz.join("_forever_"),
            producto: Producto::Forever,
            cuenta: CUENTA_PRUEBA.into(),
            reino: "93".into(),
            personaje: "Goldberg-Joestar".into(),
            nombre_en_datos: None,
        };
        create_dir_all(ubicado.carpeta()).unwrap();
        ubicado
    }

    fn addon(carpeta: &str) -> Addon {
        Addon {
            carpeta: carpeta.into(),
            toc: format!("{carpeta}.toc"),
            datos: Toc {
                titulo: Some(format!("{carpeta} título")),
                enlace: Some("http://inseguro".into()),
                ..Toc::default()
            },
        }
    }

    fn ids(piezas: &[Pieza]) -> Vec<&str> {
        piezas.iter().map(|p| p.id.as_str()).collect()
    }

    #[test]
    fn exporta_lo_que_hay_del_personaje_y_de_la_cuenta() {
        let tmp = tempfile::tempdir().unwrap();
        let pj = personaje(tmp.path());
        let cuenta = pj.carpeta_cuenta();
        write(pj.carpeta().join("macros-cache.txt"), "VER 3\r\n").unwrap();
        write(
            pj.carpeta().join("config-cache.wtf"),
            "SET a \"1\"\r\nSET trackedX \"2\"\r\n",
        )
        .unwrap();
        write(
            pj.carpeta().join("AddOns.txt"),
            "Dominos: enabled\r\nViejo: enabled\r\n",
        )
        .unwrap();
        write(pj.carpeta().join("flagged-cache-character.txt"), "x").unwrap();
        write(cuenta.join("macros-cache.txt"), "VER 3\r\ngeneral\r\n").unwrap();
        write(cuenta.join("bindings-cache.wtf"), "bind Q X\r\n").unwrap();

        let (piezas, apartadas) = piezas(&pj, &[addon("Dominos")]).unwrap();

        assert_eq!(
            ids(&piezas),
            [
                "macros",
                "macros-cuenta",
                "teclas",
                "opciones",
                "addons-activos"
            ]
        );
        assert!(apartadas.is_empty());
        let teclas = &piezas[2];
        assert_eq!(
            (teclas.ambito, teclas.destino.as_str()),
            (Ambito::Cuenta, "personaje/bindings-cache.wtf")
        );
        assert_eq!(piezas[3].contenido, b"SET a \"1\"\r\n");
        assert_eq!(piezas[3].tipo, Tipo::FicheroFiltrado);
        assert_eq!(
            piezas[4].quitadas,
            [Quitadas {
                motivo: Motivo::AddonNoInstalado,
                claves: vec!["Viejo".to_owned()],
            }]
        );
        assert_eq!(piezas[0].tipo, Tipo::Fichero);
    }

    /// Cuenta con dos diseños del Modo Edición (`default` y `Sanador`), con la forma medida.
    const DISENOS: &str = "5 1 0 7 default 0 1 0 0 1 7 7 UIParent 0.0 -4.0 -1 ## 7 Sanador 0 1 0 0 1 7 7 UIParent 1.0 2.0 -1 #$\0";

    #[test]
    fn del_modo_edicion_viaja_solo_el_diseno_que_usa_el_personaje() {
        let tmp = tempfile::tempdir().unwrap();
        let pj = personaje(tmp.path());
        write(
            pj.carpeta_cuenta().join("edit-mode-cache-account.txt"),
            DISENOS,
        )
        .unwrap();
        write(
            pj.carpeta().join("edit-mode-cache-character.txt"),
            "5 4 3 3 3 3 -1 -1 -1 -1 -1\0",
        )
        .unwrap();

        let (piezas, _) = piezas(&pj, &[]).unwrap();

        let pieza = piezas.iter().find(|p| p.id == "modo-edicion").unwrap();
        assert_eq!(
            (pieza.tipo, pieza.ambito, pieza.destino.as_str()),
            (
                Tipo::Adaptador,
                Ambito::Cuenta,
                "cuenta/edit-mode-cache-account.txt"
            )
        );
        assert_eq!(
            pieza.contenido,
            b"5 1 0 7 Sanador 0 1 0 0 1 7 7 UIParent 1.0 2.0 -1 #$\0"
        );
        let de_addon = pieza.addon.as_ref().unwrap();
        assert_eq!(de_addon.perfil.as_deref(), Some("Sanador"));
        assert_eq!(de_addon.adaptador.as_ref().unwrap().id, "modo-edicion");
        assert_eq!(propuesta_de_pieza(pieza).perfil.as_deref(), Some("Sanador"));
    }

    #[test]
    fn con_un_diseno_de_blizzard_o_ficheros_raros_no_hay_modo_edicion() {
        for del_personaje in ["5 0 3 3 3 3 -1 -1 -1 -1 -1\0", "roto"] {
            let tmp = tempfile::tempdir().unwrap();
            let pj = personaje(tmp.path());
            write(
                pj.carpeta_cuenta().join("edit-mode-cache-account.txt"),
                DISENOS,
            )
            .unwrap();
            write(
                pj.carpeta().join("edit-mode-cache-character.txt"),
                del_personaje,
            )
            .unwrap();

            let (piezas, _) = piezas(&pj, &[]).unwrap();

            assert!(!ids(&piezas).contains(&"modo-edicion"), "{del_personaje}");
        }
    }

    #[test]
    fn las_teclas_propias_ganan_a_las_de_la_cuenta() {
        let tmp = tempfile::tempdir().unwrap();
        let pj = personaje(tmp.path());
        write(pj.carpeta().join("bindings-cache.wtf"), "propias").unwrap();
        write(pj.carpeta_cuenta().join("bindings-cache.wtf"), "cuenta").unwrap();
        let (piezas, _) = piezas(&pj, &[]).unwrap();
        assert_eq!(
            (piezas[0].ambito, piezas[0].contenido.as_slice()),
            (Ambito::Personaje, b"propias".as_slice())
        );
    }

    #[test]
    fn una_pieza_con_el_marcador_se_aparta() {
        let tmp = tempfile::tempdir().unwrap();
        let pj = personaje(tmp.path());
        write(
            pj.carpeta().join("macros-cache.txt"),
            "/say @@WOWPROFILE:PERSONAJE@@",
        )
        .unwrap();
        write(pj.carpeta().join("chat-cache.txt"), "WINDOW 1").unwrap();
        let (piezas, apartadas) = piezas(&pj, &[]).unwrap();
        assert_eq!(ids(&piezas), ["chat"]);
        assert_eq!(apartadas, ["macros"]);
    }

    #[test]
    fn elegir_se_queda_con_lo_pedido_y_valida_el_perfil() {
        let piezas = || {
            vec![
                crate::paquetes::tests::pieza("macros", b"a"),
                crate::paquetes::tests::pieza("chat", b"b"),
            ]
        };
        let pedido = |seleccion: &[&str], nombre: &str, descripcion: &str| Pedido {
            seleccion: seleccion.iter().map(|s| (*s).to_owned()).collect(),
            nombre: nombre.into(),
            descripcion: descripcion.into(),
        };
        let creado = || "2026-11-18T10:00:00Z".to_owned();

        let (elegidas, perfil) = elegir(
            piezas(),
            false,
            &pedido(&["chat"], "  Druida ", " "),
            creado(),
        )
        .unwrap();
        assert_eq!(ids(&elegidas), ["chat"]);
        assert_eq!(
            (perfil.nombre.as_str(), perfil.descripcion),
            ("Druida", None)
        );

        let largo = "x".repeat(MAX_NOMBRE + 1);
        for (seleccion, nombre, error) in [
            (&["chat"][..], "  ", ErrorNucleo::PerfilNoValido {}),
            (
                &["chat"][..],
                largo.as_str(),
                ErrorNucleo::PerfilNoValido {},
            ),
            (&[][..], "Druida", ErrorNucleo::SeleccionVacia {}),
            (&["otra"][..], "Druida", ErrorNucleo::SeleccionVacia {}),
        ] {
            assert_eq!(
                elegir(piezas(), false, &pedido(seleccion, nombre, ""), creado()).unwrap_err(),
                error
            );
        }
        let justo = "ñ".repeat(MAX_NOMBRE);
        assert!(elegir(piezas(), false, &pedido(&["chat"], &justo, ""), creado()).is_ok());
    }

    #[test]
    fn el_paquete_describe_los_addons_instalados_que_deja_activados() {
        let lista = Pieza {
            id: "addons-activos".into(),
            categoria: Categoria::AddonsActivos,
            tipo: Tipo::FicheroFiltrado,
            ambito: Ambito::Personaje,
            destino: "personaje/AddOns.txt".into(),
            contenido: b"Dominos: enabled\r\nDetails: disabled\r\nBlizzard_CombatText: enabled\r\n"
                .to_vec(),
            quitadas: Vec::new(),
            addon: None,
        };
        let addons = addons_del_paquete(
            &[lista],
            &[],
            &[addon("Dominos"), addon("Details")],
            Producto::Forever,
        );
        assert_eq!(addons.len(), 1);
        assert_eq!(
            (addons[0].id.as_str(), addons[0].titulo.as_str()),
            ("Dominos", "Dominos título")
        );
        assert_eq!(addons[0].enlace, None, "solo https");
    }

    #[test]
    fn el_paquete_no_lleva_ni_cuenta_ni_reino_ni_personaje_ni_rutas() {
        let tmp = tempfile::tempdir().unwrap();
        let pj = personaje(tmp.path());
        write(
            tmp.path().join(".build.info"),
            "Version!STRING:0|Product!STRING:0\n1.60.1.70938|wowf\n",
        )
        .unwrap();
        write(
            pj.raiz_version.join("WTF").join("Config.wtf"),
            "SET engineSurveyPatch \"16001\"\r\n",
        )
        .unwrap();
        write(pj.carpeta().join("chat-cache.txt"), "WINDOW 1\r\n").unwrap();
        let pedido = Pedido {
            seleccion: vec!["chat".into()],
            nombre: "Druida".into(),
            descripcion: String::new(),
        };

        let paquete = paquete(&pj, &pedido).unwrap();

        let json = serde_json::to_string(&paquete.manifiesto).unwrap();
        // En el JSON, `\` va escapado.
        let ruta = tmp.path().to_string_lossy().replace('\\', "\\\\");
        for privado in [
            CUENTA_PRUEBA,
            "\"93\"",
            "Goldberg",
            "Joestar",
            ruta.as_str(),
        ] {
            assert!(!json.contains(privado), "{privado} en {json}");
        }
        assert_eq!(paquete.manifiesto.origen.interfaz, 16001);
        assert_eq!(paquete.manifiesto.entradas.len(), 1);
    }

    /// Un addon instalado en la versión del personaje, con su `.toc` y un fichero más.
    fn instalar(pj: &PersonajeUbicado, carpeta: &str) {
        let raiz = deteccion::carpeta_addons(&pj.raiz_version).join(carpeta);
        create_dir_all(&raiz).unwrap();
        write(
            raiz.join(format!("{carpeta}.toc")),
            format!("## Title: {carpeta}"),
        )
        .unwrap();
        write(raiz.join("nucleo.lua"), "local x = 1").unwrap();
    }

    fn con_version(raiz: &Path, pj: &PersonajeUbicado) {
        write(
            raiz.join(".build.info"),
            "Version!STRING:0|Product!STRING:0\n1.60.1.70938|wowf\n",
        )
        .unwrap();
        write(
            pj.raiz_version.join("WTF").join("Config.wtf"),
            "SET engineSurveyPatch \"16001\"\r\n",
        )
        .unwrap();
    }

    fn addon_con_dependencias(carpeta: &str, obligatorias: &[&str], opcionales: &[&str]) -> Addon {
        let mut a = addon(carpeta);
        a.datos.dependencias = obligatorias.iter().map(|d| (*d).to_owned()).collect();
        a.datos.dependencias_opcionales = opcionales.iter().map(|d| (*d).to_owned()).collect();
        a
    }

    #[test]
    fn se_marcan_las_dependencias_instaladas_tambien_indirectas_y_opcionales() {
        let addons = [
            addon_con_dependencias("Questie", &[], &["QuestieDB", "QuestieTrace", "Ace3"]),
            addon_con_dependencias("QuestieDB", &["LibBase"], &[]),
            addon_con_dependencias("LibBase", &["Questie"], &[]),
            addon("QuestieTrace"),
            addon("Ajeno"),
        ];
        let en_uso = HashSet::from(["questie".to_owned()]);

        let mut marcadas: Vec<String> = con_dependencias(&en_uso, &HashSet::new(), &addons)
            .into_iter()
            .collect();
        marcadas.sort();

        // `Ace3` no está instalado como carpeta; el bucle LibBase → Questie no se repite; `Ajeno` no se marca.
        assert_eq!(
            marcadas,
            ["libbase", "questie", "questiedb", "questietrace"]
        );
    }

    #[test]
    fn las_dependencias_se_buscan_sin_mayusculas() {
        let addons = [
            addon_con_dependencias("Dominos_Config", &["DOMINOS"], &[]),
            addon("Dominos"),
        ];
        let en_uso = HashSet::from(["dominos_config".to_owned()]);

        assert!(con_dependencias(&en_uso, &HashSet::new(), &addons).contains("dominos"));
    }

    /// Un `AddOns.txt` como pieza, para mirar solo la regla de los addons sin línea.
    fn lista_de_addons(texto: &str) -> Pieza {
        Pieza {
            categoria: Categoria::AddonsActivos,
            ..crate::paquetes::tests::pieza("addons-activos", texto.as_bytes())
        }
    }

    fn ordenadas(carpetas: HashSet<String>) -> Vec<String> {
        let mut carpetas: Vec<_> = carpetas.into_iter().collect();
        carpetas.sort();
        carpetas
    }

    #[test]
    fn un_addon_sin_linea_carga_salvo_que_su_toc_lo_impida() {
        let mut apagado = addon("Apagado");
        apagado.datos.desactivado_por_defecto = true;
        let mut de_retail = addon("DeRetail");
        de_retail.datos.tipos_de_juego = vec!["standard".into()];
        let mut de_ambos = addon("DeAmbos");
        de_ambos.datos.tipos_de_juego = vec!["standard".into(), "Camelot".into()];
        let addons = [
            addon("ConLinea"),
            addon("Desactivado"),
            addon("Nuevo"),
            apagado,
            de_retail,
            de_ambos,
        ];
        let lista = [lista_de_addons(
            "conlinea: enabled\r\nDesactivado: disabled\r\n",
        )];

        assert_eq!(
            ordenadas(cargados_sin_linea(&lista, &addons, Producto::Forever)),
            ["deambos", "nuevo"]
        );
        // Una línea `enabled` manda sobre el `.toc`: lo que depende de `Apagado` carga.
        let activado = [lista_de_addons("Apagado: enabled\r\n")];
        let mut apagado = addon("Apagado");
        apagado.datos.desactivado_por_defecto = true;
        let con_modulo = [apagado, addon_con_dependencias("Modulo", &["Apagado"], &[])];
        assert_eq!(
            ordenadas(cargados_sin_linea(
                &activado,
                &con_modulo,
                Producto::Forever
            )),
            ["modulo"]
        );
        assert!(cargados_sin_linea(&[], &con_modulo, Producto::Forever).is_empty());
        // Sin `AddOns.txt` nadie tiene línea.
        assert_eq!(
            ordenadas(cargados_sin_linea(&[], &addons, Producto::Retail)),
            ["conlinea", "deambos", "deretail", "desactivado", "nuevo"]
        );
    }

    #[test]
    fn un_addon_sin_linea_no_carga_si_no_carga_una_dependencia_obligatoria() {
        let addons = [
            addon("Base"),
            addon_con_dependencias("Modulo", &["base"], &[]),
            addon_con_dependencias("SubModulo", &["Modulo"], &[]),
            addon_con_dependencias("Opcional", &[], &["Base"]),
        ];
        let lista = [lista_de_addons("Base: disabled\r\n")];

        assert_eq!(
            ordenadas(cargados_sin_linea(&lista, &addons, Producto::Forever)),
            ["opcional"]
        );
    }

    #[test]
    fn un_addon_sin_linea_sale_marcado_y_el_paquete_lo_nombra_si_viaja_la_lista() {
        let tmp = tempfile::tempdir().unwrap();
        let pj = personaje(tmp.path());
        instalar(&pj, "Dominos");
        instalar(&pj, "Nuevo");
        write(pj.carpeta().join("AddOns.txt"), "Dominos: enabled\r\n").unwrap();
        let addons = [addon("Dominos"), addon("Nuevo")];

        let disponible = disponible(&pj, &addons).unwrap();

        assert!(disponible.carpetas.iter().all(|c| c.marcada));
        let nombrados = |piezas: &[Pieza]| {
            addons_del_paquete(piezas, &[], &addons, Producto::Forever)
                .into_iter()
                .map(|a| a.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(nombrados(&disponible.ficheros), ["Dominos", "Nuevo"]);
        assert!(nombrados(&[]).is_empty());
    }

    #[test]
    fn una_dependencia_desactivada_por_el_personaje_no_se_marca() {
        let addons = [
            addon_con_dependencias("EllesmereUI", &[], &["EllesmereUIChat", "EllesmereUIBags"]),
            addon("EllesmereUIChat"),
            addon("EllesmereUIBags"),
        ];
        let en_uso = HashSet::from(["ellesmereui".to_owned()]);
        let desactivados = HashSet::from(["ellesmereuichat".to_owned()]);

        let marcadas = con_dependencias(&en_uso, &desactivados, &addons);

        assert!(marcadas.contains("ellesmereuibags"));
        assert!(!marcadas.contains("ellesmereuichat"));
    }

    #[test]
    fn lo_de_interface_fuera_de_addons_sale_en_una_pieza_marcada_y_viaja() {
        let tmp = tempfile::tempdir().unwrap();
        let pj = personaje(tmp.path());
        con_version(tmp.path(), &pj);
        instalar(&pj, "Dominos");
        let interfaz = pj.raiz_version.join(CARPETA_INTERFACE);
        let de_interfaz = |p: &Propuesta| {
            let pieza = p.piezas.iter().find(|p| p.id == ID_INTERFAZ);
            pieza.map(|p| (p.marcada, p.bytes))
        };
        let proponer = || propuesta(disponible(&pj, &[addon("Dominos")]).unwrap(), false);
        assert_eq!(de_interfaz(&proponer()), None, "sin nada, no se ofrece");

        create_dir_all(interfaz.join("Sonidos")).unwrap();
        write(interfaz.join("Sonidos/aviso.ogg"), "1234").unwrap();
        assert_eq!(de_interfaz(&proponer()), Some((true, 4)));

        let pedido = Pedido {
            seleccion: vec![ID_INTERFAZ.into()],
            nombre: "Druida".into(),
            descripcion: String::new(),
        };
        let paquete = paquete(&pj, &pedido).unwrap();
        assert_eq!(paquete.manifiesto.formato.version, "1.3");

        write(interfaz.join("AUX.ogg"), "x").unwrap();
        let rota = proponer();
        assert_eq!(de_interfaz(&rota), None);
        assert_eq!(
            rota.interfaz_no_exportable,
            Some(ErrorAddon::RutaNoValida("AUX.ogg".into()))
        );
    }

    #[test]
    fn se_ofrecen_todas_las_carpetas_y_salen_marcadas_las_que_usa_el_personaje() {
        let tmp = tempfile::tempdir().unwrap();
        let pj = personaje(tmp.path());
        for carpeta in ["Dominos", "Details", "Roto", "RotoSinUso"] {
            instalar(&pj, carpeta);
        }
        for carpeta in ["Roto", "RotoSinUso"] {
            let roto = deteccion::carpeta_addons(&pj.raiz_version).join(carpeta);
            write(roto.join("AUX.lua"), "x").unwrap();
        }
        write(
            pj.carpeta().join("AddOns.txt"),
            "Dominos: enabled\r\nDetails: disabled\r\nRoto: enabled\r\nRotoSinUso: disabled\r\n",
        )
        .unwrap();
        let addons = [
            addon("Dominos"),
            addon("Details"),
            addon("Roto"),
            addon("RotoSinUso"),
        ];

        let propuesta = propuesta(disponible(&pj, &addons).unwrap(), false);

        let carpetas: Vec<_> = propuesta
            .piezas
            .iter()
            .filter(|p| p.categoria == Categoria::Addon)
            .collect();
        assert_eq!(carpetas.len(), 2);
        let dominos = carpetas[0];
        let details = carpetas[1];
        assert_eq!(
            (details.addon.as_deref(), details.marcada),
            (Some("Details"), false)
        );
        assert_eq!(
            (
                dominos.id.as_str(),
                dominos.tipo,
                dominos.ambito,
                dominos.marcada,
                dominos.addon.as_deref()
            ),
            (
                "carpeta-dominos",
                Tipo::Carpeta,
                AmbitoEntrada::Instalacion,
                true,
                Some("Dominos")
            )
        );
        assert_eq!(dominos.bytes, "## Title: Dominos".len() as u64 + 11);
        assert_eq!(
            propuesta.carpetas_no_exportables,
            [CarpetaNoExportable {
                addon: "Roto".into(),
                motivo: ErrorAddon::RutaNoValida("AUX.lua".into()),
            }]
        );
    }

    #[test]
    fn una_carpeta_que_el_personaje_no_usa_viaja_si_se_elige() {
        let tmp = tempfile::tempdir().unwrap();
        let pj = personaje(tmp.path());
        con_version(tmp.path(), &pj);
        instalar(&pj, "Dominos");
        instalar(&pj, "OpenMap");
        write(
            pj.carpeta().join("AddOns.txt"),
            "Dominos: enabled
",
        )
        .unwrap();
        let pedido = Pedido {
            seleccion: vec!["carpeta-openmap".into()],
            nombre: "Druida".into(),
            descripcion: String::new(),
        };
        let ruta = tmp.path().join("p.wowprofile");

        paquete(&pj, &pedido).unwrap().guardar(&ruta).unwrap();

        let leido = crate::paquetes::leer_fichero(&ruta).unwrap();
        let ids: Vec<_> = leido
            .manifiesto
            .entradas
            .iter()
            .map(|e| e.id.as_str())
            .collect();
        assert_eq!(ids, ["carpeta-openmap"]);
        let addons: Vec<_> = leido
            .manifiesto
            .addons
            .iter()
            .map(|a| a.id.as_str())
            .collect();
        assert_eq!(addons, ["OpenMap"]);
    }

    #[test]
    fn solo_con_una_carpeta_el_paquete_es_1_2_y_describe_el_addon() {
        let tmp = tempfile::tempdir().unwrap();
        let pj = personaje(tmp.path());
        con_version(tmp.path(), &pj);
        instalar(&pj, "Dominos");
        write(pj.carpeta().join("AddOns.txt"), "Dominos: enabled\r\n").unwrap();
        let pedido = Pedido {
            seleccion: vec!["carpeta-dominos".into()],
            nombre: "Druida".into(),
            descripcion: String::new(),
        };
        let ruta = tmp.path().join("p.wowprofile");

        paquete(&pj, &pedido).unwrap().guardar(&ruta).unwrap();

        let leido = crate::paquetes::leer_fichero(&ruta).unwrap();
        assert_eq!(leido.manifiesto.formato.version, "1.2");
        let ids: Vec<_> = leido
            .manifiesto
            .entradas
            .iter()
            .map(|e| e.id.as_str())
            .collect();
        assert_eq!(ids, ["carpeta-dominos"]);
        let addons: Vec<_> = leido
            .manifiesto
            .addons
            .iter()
            .map(|a| a.id.as_str())
            .collect();
        assert_eq!(addons, ["Dominos"]);
    }

    #[test]
    fn el_tamano_no_limita_las_carpetas_y_una_rota_no_se_elige() {
        // Sin topes de tamaño (#126): tres carpetas de 4 GiB se eligen igual.
        let grande = |n: usize| CarpetaDisponible {
            id: format!("carpeta-{n}"),
            carpeta: format!("A{n}"),
            origen: PathBuf::from("no-se-lee"),
            medida: Ok(Medida {
                bytes: 4 * 1024 * 1024 * 1024,
                ficheros: 1,
            }),
            marcada: true,
        };
        let carpetas = [grande(1), grande(2), grande(3)];
        let pedir = |ids: &[&str]| ids.iter().map(|i| (*i).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            elegir_carpetas(&carpetas, &pedir(&["carpeta-1", "carpeta-2", "carpeta-3"]))
                .unwrap()
                .len(),
            3
        );
        let rota = CarpetaDisponible {
            medida: Err(ErrorAddon::NoSeLee("x".into())),
            ..grande(4)
        };
        assert!(matches!(
            elegir_carpetas(&[rota], &pedir(&["carpeta-4"])),
            Err(ErrorNucleo::AddonNoEmpaquetado { addon, .. }) if addon == "A4"
        ));
    }

    #[test]
    fn sin_interfaz_no_se_arma_el_paquete() {
        let tmp = tempfile::tempdir().unwrap();
        let pj = personaje(tmp.path());
        let pedido = Pedido {
            seleccion: vec!["chat".into()],
            nombre: "Druida".into(),
            descripcion: String::new(),
        };
        assert_eq!(
            paquete(&pj, &pedido).unwrap_err(),
            ErrorNucleo::ExportacionSinVersion {}
        );
    }

    #[test]
    fn el_nombre_propuesto_es_el_personaje_y_la_fecha() {
        let tmp = tempfile::tempdir().unwrap();
        let mut pj = personaje(tmp.path());
        use crate::descubrimiento::NombreResuelto;
        let fecha = time::Date::from_calendar_date(2026, time::Month::December, 7).unwrap();

        pj.nombre_en_datos = Some(NombreResuelto::de_los_datos("Goldberg Sp"));
        assert_eq!(
            nombre_propuesto(&pj, fecha),
            "Goldberg Sp-2026-12-07.wowprofile"
        );

        pj.nombre_en_datos = None;
        pj.personaje = "Goldberg-Sp".into();
        assert_eq!(
            nombre_propuesto(&pj, fecha),
            "Goldberg-Sp-2026-12-07.wowprofile"
        );

        pj.nombre_en_datos = Some(NombreResuelto::de_los_datos("Raro: a/b"));
        assert_eq!(
            nombre_propuesto(&pj, fecha),
            "Raro_ a_b-2026-12-07.wowprofile"
        );
    }

    #[test]
    fn el_nombre_de_fichero_no_lleva_lo_que_windows_no_admite() {
        assert_eq!(
            nombre_de_fichero(" Druida: feral/1 "),
            "Druida_ feral_1.wowprofile"
        );
        assert_eq!(nombre_de_fichero("Raid..."), "Raid.wowprofile");
        assert_eq!(nombre_de_fichero("con"), "con_.wowprofile");
        assert_eq!(nombre_de_fichero("COM1"), "COM1_.wowprofile");
        assert_eq!(nombre_de_fichero("Consola"), "Consola.wowprofile");
        assert_eq!(nombre_de_fichero("..."), "perfil.wowprofile");
    }

    #[test]
    fn la_extension_se_pone_si_falta() {
        assert_eq!(
            con_extension(PathBuf::from("a/b")),
            PathBuf::from("a/b.wowprofile")
        );
        assert_eq!(
            con_extension(PathBuf::from("a/b.WowProfile")),
            PathBuf::from("a/b.WowProfile")
        );
        assert_eq!(
            con_extension(PathBuf::from("a/b.txt")),
            PathBuf::from("a/b.txt.wowprofile")
        );
    }
}
