// Traduce lo que rechaza un comando del núcleo. Un `ErrorNucleo` tiene su texto en `errores.<codigo>`; cualquier
// otra cosa (un fallo del propio canal con Rust, o un código que esta interfaz aún no conoce) se enseña como error
// inesperado, sin ocultarla y nunca como una clave en crudo.
import type { TFunction } from "i18next";
import { esErrorNucleo } from "../nucleo";

const MIB = 1024 * 1024;

export function mensajeDeError(t: TFunction, error: unknown): string {
  if (esErrorNucleo(error)) {
    // Si la operación dejó el WTF como estaba, se dice: es lo primero que necesita saber el usuario.
    if (error.codigo === "operacionFallida" && error.datos.restaurada) {
      return t("errores.operacionFallidaRestaurada", error.datos);
    }
    // El motivo es un código: se traduce y va dentro de la frase. El `detalle` es para diagnóstico, no se enseña.
    if (error.codigo === "paqueteInvalido") {
      return t("errores.paqueteInvalido", { motivo: t(`motivosPaquete.${error.datos.motivo}`) });
    }
    // Las cifras, en MiB y con el formato de número del idioma.
    if (error.codigo === "sinEspacio") {
      return t("errores.sinEspacio", {
        necesario: Math.ceil(error.datos.necesario / MIB),
        libre: Math.floor(error.datos.libre / MIB),
      });
    }
    const desconocido = t("errores.desconocido", { mensaje: error.codigo });
    return t(`errores.${error.codigo}`, { ...error.datos, defaultValue: desconocido });
  }
  return t("errores.desconocido", { mensaje: String(error) });
}
