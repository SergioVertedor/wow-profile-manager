// Lo que va bajo la casilla de addons en el modo simple de Exportar (#136): el aviso de riesgos, cuántos addons van
// marcados y, aparte, una casilla para llevarse también los que el personaje no usa.
import { useTranslation } from "react-i18next";
import { TriangleAlert } from "lucide-react";
import type { PiezaPropuesta } from "../nucleo";
import { tamanoLegible } from "../textos/formato";
import estiloDialogo from "../estilo/Dialogo.module.css";
import css from "./ExportarPersonaje.module.css";

type Props = Readonly<{
  /** Todas las carpetas de addon que se pueden llevar. */
  carpetas: readonly PiezaPropuesta[];
  marcadas: ReadonlySet<string>;
  marcar: (ids: readonly string[]) => void;
  desmarcar: (ids: readonly string[]) => void;
}>;

const bytesDe = (piezas: readonly PiezaPropuesta[]) => piezas.reduce((total, p) => total + p.bytes, 0);

export default function CarpetasSimple({ carpetas, marcadas, marcar, desmarcar }: Props) {
  const { t, i18n } = useTranslation();
  const elegidas = carpetas.filter((p) => marcadas.has(p.id));
  const noUsadas = carpetas.filter((p) => !p.marcada);
  // Si el personaje no usa ninguno, la casilla del grupo ya los lleva todos.
  const ofrecerNoUsadas = noUsadas.length > 0 && noUsadas.length < carpetas.length;
  const ids = noUsadas.map((p) => p.id);
  const todas = ids.every((id) => marcadas.has(id));
  return (
    <>
      {ofrecerNoUsadas && (
        <label className={css.pieza}>
          <input type="checkbox" checked={todas} onChange={() => (todas ? desmarcar(ids) : marcar(ids))} />
          <span className={css.categoria}>{t("exportar.carpetas.noUsados", { count: noUsadas.length })}</span>
          <span className={css.tamano}>{tamanoLegible(bytesDe(noUsadas), i18n.language)}</span>
        </label>
      )}
      <p aria-live="polite">
        {t("exportar.carpetas.marcados", {
          count: elegidas.length,
          tamano: tamanoLegible(bytesDe(elegidas), i18n.language),
        })}
      </p>
      <p className={estiloDialogo.aviso}>
        <TriangleAlert aria-hidden size={16} strokeWidth={1.75} />
        {t("exportar.carpetas.aviso")} {t("exportar.carpetas.porDefectoSimple")}
      </p>
    </>
  );
}
