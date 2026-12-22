'use strict';
// Dueño ÚNICO de leer y escribir los ajustes que acaban en una ruta, un proceso o un temporizador
// (`sugoEngram.projectRoot`, `dbPath` y `pollIntervalMs`). Sin `vscode`: recibe la configuración ya
// resuelta, así se prueba sin ventana.
//
// Solo cuenta lo que decide el usuario (`globalValue`) o el valor de fábrica: un proyecto abierto no
// puede elegir qué ejecutable se lanza ni contra qué base, traiga lo que traiga su
// `.vscode/settings.json`. VS Code ya descarta en un proyecto los ajustes de ámbito `machine`; aquí se
// vuelve a cerrar para los editores derivados que no lo hagan.

/** Intervalo de sondeo de fábrica y sus límites; por encima del máximo, `setInterval` cae a 1 ms. */
const INTERVALO_DEFECTO_MS = 15000;
const INTERVALO_MIN_MS = 1000;
const INTERVALO_MAX_MS = 2147483647;

/** Ajustes de ruta. */
const CLAVES_DE_RUTA = ['projectRoot', 'dbPath'];

/**
 * ¿Es una ruta absoluta de este equipo? Fuera quedan las relativas (dependen de dónde se mire), las
 * de red (`\\servidor\…`, `//servidor/…`) y las de dispositivo (`\\?\`, `\\.\`): todas empiezan por
 * dos barras. En Windows se exige letra de unidad.
 * @param {*} ruta
 * @param {string} [plataforma] `process.platform`; inyectable en pruebas.
 * @returns {boolean}
 */
function esRutaLocal(ruta, plataforma = process.platform) {
  if (typeof ruta !== 'string' || /^[\\/]{2}/.test(ruta)) return false;
  return plataforma === 'win32' ? /^[A-Za-z]:[\\/]/.test(ruta) : ruta.startsWith('/');
}

/** @internal */
function valorDeUsuario(cfg, clave) {
  const i = cfg.inspect(clave) || {};
  return i.globalValue !== undefined ? i.globalValue : i.defaultValue;
}

/**
 * Ajustes ya validados.
 * @param {{inspect: (clave: string) => Object}} cfg `getConfiguration('sugoEngram')`.
 * @param {string} [plataforma]
 * @returns {{projectRoot: string, dbPath: (string|undefined), pollIntervalMs: number, rechazadas: string[]}}
 *   Una ruta que no vale queda vacía y su clave sale en `rechazadas`.
 */
function leerAjustes(cfg, plataforma) {
  const rutas = {};
  const rechazadas = [];
  for (const clave of CLAVES_DE_RUTA) {
    const valor = valorDeUsuario(cfg, clave);
    const vale = esRutaLocal(valor, plataforma);
    if (!vale && valor !== undefined && valor !== '') rechazadas.push(clave);
    rutas[clave] = vale ? valor : '';
  }
  const ms = valorDeUsuario(cfg, 'pollIntervalMs');
  const msVale = Number.isFinite(ms) && ms >= INTERVALO_MIN_MS && ms <= INTERVALO_MAX_MS;
  return {
    projectRoot: rutas.projectRoot,
    dbPath: rutas.dbPath || undefined,
    pollIntervalMs: msVale ? ms : INTERVALO_DEFECTO_MS,
    rechazadas,
  };
}

/**
 * Guarda la raíz de la instalación en los ajustes de usuario, el único ámbito que se lee.
 * @param {{update: Function}} cfg `getConfiguration('sugoEngram')`.
 * @param {string} carpeta
 * @returns {PromiseLike<void>}
 */
function guardarRaiz(cfg, carpeta) {
  return cfg.update('projectRoot', carpeta, true); // true: ajustes de usuario (Global).
}

/**
 * Texto del aviso de rutas del usuario que no se admiten. Nombra las claves, nunca sus valores.
 * @param {string[]} rechazadas Las de {@link leerAjustes}.
 * @returns {string}
 */
function textoAvisoRechazadas(rechazadas) {
  return 'SUGO Engram: no se usa ' + rechazadas.map((c) => 'sugoEngram.' + c).join(' ni ') + ' de tus ajustes: '
    + 'solo valen rutas completas de este equipo, no de red. Mientras tanto se usa la de la instalación.';
}

module.exports = { esRutaLocal, leerAjustes, guardarRaiz, textoAvisoRechazadas };
