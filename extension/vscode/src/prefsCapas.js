'use strict';
// Las preferencias agrupadas por capas (puro, sin `vscode`): lo comparten la lista lateral y el
// editor. El Panel local lleva su propia copia (web/panel/panel-capas.js): son programas distintos.

const BASE = 'base';

/** Nombre de la capa de una preferencia tal como la manda el snapshot (`base` si no trae). */
function capaDe(pref) {
  return pref && typeof pref.capa === 'string' && pref.capa ? pref.capa : BASE;
}

/**
 * Reparte las preferencias en un grupo por capa, en el orden en que las manda el demonio. La base
 * va siempre la primera, una capa sin preferencias sale vacía y una preferencia cuya capa no venga
 * en la lista no se pierde: abre su propio grupo al final.
 *
 * @param {Object[]} preferencias
 * @param {Array<{nombre: string, cuando: ?string, ficheros: string[]}>} [capas] Ausente con un
 *   motor anterior.
 * @returns {Array<{nombre: string, cuando: ?string, ficheros: string[], preferencias: Object[]}>}
 */
function agruparPorCapa(preferencias, capas) {
  const grupos = new Map();
  const grupo = (nombre, capa = {}) => {
    if (!grupos.has(nombre)) {
      grupos.set(nombre, { nombre, cuando: capa.cuando || null, ficheros: capa.ficheros || [], preferencias: [] });
    }
    return grupos.get(nombre);
  };
  const lista = capas || [];
  if (!lista.some((c) => c.nombre === BASE)) grupo(BASE);
  for (const capa of lista) grupo(capa.nombre, capa);
  for (const p of preferencias) grupo(capaDe(p)).preferencias.push(p);
  return [...grupos.values()];
}

/** Nombre con que se enseña la capa. */
function titulo(grupo) {
  return grupo.nombre === BASE ? 'Generales' : grupo.nombre;
}

/** Lo que sigue al nombre en la cabecera: recuento y cuándo se carga. */
function resumen(grupo) {
  const n = grupo.preferencias.length;
  const cuando = grupo.nombre === BASE ? 'se cargan siempre' : grupo.cuando;
  return `${n} ${n === 1 ? 'preferencia' : 'preferencias'}${cuando ? ` · ${cuando}` : ''}`;
}

/** Aviso del freno por ficheros de la capa, o vacío si no tiene. */
function freno(grupo) {
  if (!grupo.ficheros.length) return '';
  return `Tiene freno: escribir un fichero que case con ${grupo.ficheros.join(', ')} sin haberla cargado se deniega.`;
}

/** Cómo se ve el bloque mientras el usuario no lo toque. */
function abiertaDeEntrada(grupo) {
  return grupo.nombre === BASE;
}

module.exports = { capaDe, agruparPorCapa, titulo, resumen, freno, abiertaDeEntrada };
