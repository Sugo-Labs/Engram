'use strict';
// Parte PURA de la actualización de Engram (sin `vscode`, sin disco, sin procesos): qué dice cada
// desenlace de Rust y qué hay que hacer con él, y si motor y extensión van a la par. Vive aparte de
// actualizar.js (que habla con la ventana) para poder probarla sin stub: la tabla desenlace → qué
// mostrar es de la especificación de la puerta (sección 2.3) y aquí está una fila por desenlace.
//
// Lo que NO está aquí a propósito, porque lo decide Rust y la extensión solo lo lee de su salida:
// qué desenlace hubo (y con qué código), la orden de recuperación literal, si cambia el protocolo del
// demonio, y la verificación de firma y huella de la VSIX. La versión del motor la dice el motor
// (`instalada` de su JSON) y la de la extensión su `package.json`; aquí solo se comparan.
const { compararSemver } = require('./util');

/** Formato de versión que aceptamos comparar: `X.Y.Z` (lo que escribe el ejecutable y `package.json`). */
const RE_VERSION = /^\d+\.\d+\.\d+/;

/**
 * Orden de recuperación que compone Rust: `"<ejecutable>" actualizar --recuperar`. La ruta va entre
 * comillas dobles y sin saltos de línea. Es la ÚNICA forma que la extensión está dispuesta a ejecutar
 * (D-531): cualquier otra cosa se enseña como texto y no se lanza.
 */
const RE_ORDEN_RECUPERACION = /^"([^"\r\n]+)" actualizar --recuperar$/;

/**
 * ¿Van a la par el motor y la extensión? Es la regla de coherencia de la «sola versión» (la VSIX de
 * la release `X.Y.Z` lleva el ejecutable `X.Y.Z`): una comparación, no una matriz. Dueño único, para
 * que la comprobación silenciosa y el botón de actualizar no discrepen. Ignora pre-lanzamientos
 * (como {@link compararSemver}).
 *
 *  - extensión < motor: el usuario actualizó el motor por otra vía → hay que bajar la extensión.
 *  - extensión > motor: instaló una VSIX nueva a mano → hay que actualizar el motor (jamás se pisa
 *    con la semilla de la VSIX: `engram actualizar` es el único dueño de actualizar el motor).
 *  - Si alguna de las dos no es `X.Y.Z` legible NO se afirma nada: `desconocida` (no se ofrece nada
 *    por una versión que no se sabe leer, ni se pinta como «coinciden»).
 * @param {?string} versionMotor Versión que dice el motor (`instalada` de su JSON).
 * @param {?string} versionExtension Versión de la extensión (su `package.json`).
 * @returns {'igual'|'actualizar_extension'|'actualizar_motor'|'desconocida'}
 */
function decidirCoherencia(versionMotor, versionExtension) {
  if (!RE_VERSION.test(String(versionMotor == null ? '' : versionMotor))
    || !RE_VERSION.test(String(versionExtension == null ? '' : versionExtension))) {
    return 'desconocida';
  }
  const c = compararSemver(versionExtension, versionMotor);
  if (c < 0) return 'actualizar_extension';
  return c > 0 ? 'actualizar_motor' : 'igual';
}

/**
 * Convierte la orden de recuperación de Rust en un proceso lanzable SIN shell.
 * PORQUÉ no se teclea el texto en una terminal: es un texto que llega del ejecutable y, tecleado en
 * un intérprete, cualquier cosa añadida después se ejecutaría. Con la forma exacta se extrae la ruta
 * del ejecutable y los argumentos fijos, y se lanza como proceso (el patrón de `terminal.js`). La
 * ruta puede ser `bin/engram` o un `engram-anterior-*` si el primero no arranca: por eso se usa la
 * que dice Rust y no la de la instalación.
 * @param {?string} orden Orden literal del desenlace `manual`.
 * @returns {?{ejecutable: string, args: string[]}} `null` si no casa exactamente con la forma esperada.
 */
function parsearOrdenRecuperacion(orden) {
  const m = RE_ORDEN_RECUPERACION.exec(typeof orden === 'string' ? orden : '');
  return m ? { ejecutable: m[1], args: ['actualizar', '--recuperar'] } : null;
}

/** Líneas de `avisos` de Rust, una por línea, listas para añadir a un mensaje. */
function lineasAvisos(avisos) {
  return Array.isArray(avisos) && avisos.length ? '\n' + avisos.join('\n') : '';
}

/** Última cola de stderr, acotada, para explicar un «sin informe». */
function colaCorta(cola) {
  const t = String(cola == null ? '' : cola).trim();
  return t.length > 300 ? '…' + t.slice(-300) : t;
}

/**
 * Qué hacer con el desenlace de `engram actualizar --si|--recuperar --json` (la tabla de la
 * especificación, una fila por desenlace). Nada que no se entienda se trata como éxito: solo
 * `actualizada` y `al_dia` (y `recuperada`/`vuelta_manual`) son logros, y solo si el normalizador del
 * núcleo ya los dio por buenos (`exito`).
 * @param {Object} d Desenlace normalizado (`normalizarDesenlace`, en core/formas.js).
 * @returns {{
 *   nivel: 'info'|'aviso'|'error', mensaje: string, modal: boolean,
 *   orden: ?string, terminal: ?{ejecutable: string, args: string[]},
 *   encadenar: boolean, registrar: ?string
 * }} `nivel` es la severidad con la que se enseña; `modal` pide un diálogo (hay que intervenir);
 *   `orden` es la orden literal que se enseña copiable y `terminal` su forma lanzable (solo si casa
 *   exactamente); `encadenar` dice que, tras este resultado, toca revisar la coherencia con la
 *   extensión; `registrar` es un texto para el canal de salida (no para el usuario como fallo).
 */
function planDesenlaceMotor(d) {
  const plan = { nivel: 'info', mensaje: '', modal: false, orden: null, terminal: null, encadenar: false, registrar: null };
  switch (d.desenlace) {
    case 'actualizada': {
      const de = d.anterior ? ' de v' + d.anterior : '';
      const reinicio = d.protoCambia
        ? 'IMPRESCINDIBLE reiniciar el cliente MCP (Claude Code, VS Code…): el protocolo del demonio ha cambiado y el cliente actual ya no se entiende con el motor nuevo.'
        : 'Reinicia tu cliente MCP (Claude Code, VS Code…) para que use la versión nueva.';
      return { ...plan, encadenar: true, mensaje: 'Engram actualizado' + de + ' a v' + d.quedo + '. ' + reinicio + lineasAvisos(d.avisos) };
    }
    case 'al_dia':
      return { ...plan, encadenar: true, mensaje: 'Engram ya está en la última versión (v' + d.quedo + ').' + lineasAvisos(d.avisos) };
    case 'recuperada':
      return { ...plan, mensaje: 'La actualización interrumpida se ha recuperado: Engram está en orden (v' + d.quedo + ').' + lineasAvisos(d.avisos) };
    case 'vuelta_manual':
      return { ...plan, mensaje: 'Engram quedó en la versión anterior (v' + d.quedo + ').' + (d.motivo ? ' ' + d.motivo : '') + lineasAvisos(d.avisos) };
    case 'vuelta':
      return { ...plan, nivel: 'aviso', mensaje: 'La actualización falló y Engram volvió a la versión anterior' + (d.motivo ? ': ' + d.motivo : '.') + lineasAvisos(d.avisos) };
    case 'manual':
    case 'cortada':
      return {
        ...plan,
        nivel: 'error',
        modal: true,
        mensaje: (d.desenlace === 'cortada' ? 'La actualización se cortó a medias' : 'La actualización necesita que intervengas')
          + (d.motivo ? ': ' + d.motivo : '.'),
        orden: d.orden,
        terminal: parsearOrdenRecuperacion(d.orden),
      };
    case 'sin_tocar':
      return { ...plan, nivel: 'aviso', mensaje: 'No se ha tocado nada' + (d.motivo ? ': ' + d.motivo : '.') };
    case 'sin_informe': {
      // Código 4 = uso: el ejecutable no entendió los argumentos. Es una incompatibilidad entre
      // extensión y motor, no un fallo de la actualización: va al canal y al usuario se le dice en
      // suave, sin presentarlo como que Engram haya fallado.
      if (d.codigo === 4) {
        return {
          ...plan,
          nivel: 'aviso',
          mensaje: 'Este motor no entiende la orden de actualizar que le envía la extensión (versiones incompatibles). El detalle está en el canal «SUGO Engram».',
          registrar: '«engram actualizar» terminó con código de uso 4: ' + colaCorta(d.cola),
        };
      }
      const cola = colaCorta(d.cola);
      return { ...plan, nivel: 'error', mensaje: '«engram actualizar» terminó con código ' + d.codigo + ' sin informe.' + (cola ? '\n' + cola : ''), registrar: cola || null };
    }
    default:
      // `desconocido` (y cualquier cosa que el normalizador pudiera añadir mañana): jamás éxito.
      return { ...plan, nivel: 'error', mensaje: 'Respuesta no reconocida de «engram actualizar»' + (d.motivo ? ': ' + d.motivo : '.') };
  }
}

/**
 * Qué hacer con el resultado de la descarga de la VSIX (`engram actualizar --extension --json`).
 * Solo `descargada` ofrece algo que instalar, y es la ruta que devolvió Rust, ya verificada.
 * @param {Object} e Resultado normalizado (`normalizarExtension`, en core/formas.js).
 * @returns {{nivel: 'info'|'aviso'|'error', mensaje: string, instalar: ?string, version: ?string}}
 *   `instalar` es la ruta de la VSIX a instalar, o `null` si no hay nada que instalar.
 */
function planExtension(e) {
  switch (e.estado) {
    case 'descargada':
      return { nivel: 'info', mensaje: '', instalar: e.ruta, version: e.version };
    case 'sin_tocar':
      return { nivel: 'aviso', mensaje: 'No hay extensión nueva que instalar: ' + e.motivo, instalar: null, version: null };
    case 'no_se_pudo':
      return { nivel: 'aviso', mensaje: 'No se pudo bajar la extensión: ' + e.motivo, instalar: null, version: null };
    case 'sin_informe': {
      const cola = colaCorta(e.cola);
      return { nivel: 'error', mensaje: 'La descarga de la extensión terminó con código ' + e.codigo + ' sin informe.' + (cola ? '\n' + cola : ''), instalar: null, version: null };
    }
    default:
      return { nivel: 'error', mensaje: 'Respuesta no reconocida de la descarga de la extensión' + (e.motivo ? ': ' + e.motivo : '.'), instalar: null, version: null };
  }
}

/**
 * Aviso de que la extensión no puede alcanzar al motor porque la release aún no existe: la extensión
 * es más nueva que el motor y ya no hay motor más nuevo que bajar.
 * @param {string} versionMotor Versión del motor.
 * @param {string} versionExtension Versión de la extensión.
 * @returns {string}
 */
function textoExtensionAdelantada(versionMotor, versionExtension) {
  return 'La extensión (v' + versionExtension + ') es más nueva que el motor (v' + versionMotor
    + ') y todavía no hay un motor más nuevo publicado.';
}

/**
 * Texto de la VSIX instalada: recarga pendiente.
 * @param {?string} version Versión instalada.
 * @returns {string}
 */
function textoExtensionInstalada(version) {
  return 'La extensión se ha actualizado a v' + version + '. Recarga la ventana para activarla.';
}

/**
 * Texto cuando la ventana no pudo instalar la VSIX: se deja el fichero ya verificado y se dice cómo
 * instalarlo a mano (los forks de VS Code no tienen todos el mismo comando de instalación).
 * @param {string} ruta Ruta de la VSIX verificada.
 * @returns {string}
 */
function textoFalloInstalacion(ruta) {
  return 'No se pudo instalar la extensión desde la propia ventana. La VSIX ya verificada está en «' + ruta
    + '»: instálala con «Extensiones: Instalar desde VSIX…».';
}

/**
 * Compone el resumen FINAL (una sola notificación) del motor y, si lo hubo, de la extensión. La
 * severidad es la más alta de las dos; el botón de recargar solo se ofrece cuando la VSIX quedó
 * instalada, y siempre después de que `actualizar` haya terminado.
 * @param {Object} motor Plan de {@link planDesenlaceMotor}.
 * @param {?{nivel: string, mensaje: string, recargar: boolean}} extension Resultado del paso de la
 *        extensión (`null` si no hubo paso).
 * @returns {{nivel: 'info'|'aviso'|'error', mensaje: string, modal: boolean, recargar: boolean,
 *   orden: ?string, terminal: ?{ejecutable: string, args: string[]}}}
 */
function componerResumen(motor, extension) {
  const orden = ['info', 'aviso', 'error'];
  const partes = [motor.mensaje];
  let nivel = motor.nivel;
  if (extension && extension.mensaje) {
    partes.push(extension.mensaje);
    if (orden.indexOf(extension.nivel) > orden.indexOf(nivel)) nivel = extension.nivel;
  }
  return {
    nivel,
    mensaje: partes.filter(Boolean).join('\n'),
    modal: motor.modal,
    recargar: !!(extension && extension.recargar),
    orden: motor.orden,
    terminal: motor.terminal,
  };
}

module.exports = {
  decidirCoherencia, parsearOrdenRecuperacion, planDesenlaceMotor, planExtension,
  textoExtensionAdelantada, textoExtensionInstalada, textoFalloInstalacion, componerResumen,
};
