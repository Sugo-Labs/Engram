'use strict';
// Dueño ÚNICO de leer y escribir los ajustes que acaban en una ruta, un proceso o un temporizador
// (`sugoEngram.projectRoot`, `dbPath` y `pollIntervalMs`). Sin `vscode`: recibe la configuración ya
// resuelta, así se prueba sin ventana.
//
// Solo cuenta lo que decide el usuario (`globalValue`) o el valor de fábrica: un proyecto abierto no
// puede elegir qué ejecutable se lanza ni contra qué base, traiga lo que traiga su
// `.vscode/settings.json`.

/** Intervalo de sondeo de fábrica y sus límites; por encima del máximo, `setInterval` cae a 1 ms. */
const INTERVALO_DEFECTO_MS = 15000;
const INTERVALO_MIN_MS = 1000;
const INTERVALO_MAX_MS = 2147483647;

/** Ajustes de ruta, los que se avisan si vienen definidos en el proyecto. */
const CLAVES_DE_RUTA = ['projectRoot', 'dbPath'];

/** Ámbitos de `inspect()` que pertenecen al proyecto abierto. */
const AMBITOS_DEL_PROYECTO = ['workspaceValue', 'workspaceFolderValue', 'workspaceLanguageValue', 'workspaceFolderLanguageValue'];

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
 * Claves de ruta que algún proyecto abierto intenta fijar (y que se ignoran).
 * @param {Array<{inspect: Function}>} configuraciones La general y la de cada carpeta abierta.
 * @returns {string[]} Nombres completos (`sugoEngram.…`), sin repetir.
 */
function clavesDelProyecto(configuraciones) {
  return CLAVES_DE_RUTA.filter((clave) => configuraciones.some((cfg) => {
    const i = cfg.inspect(clave) || {};
    return AMBITOS_DEL_PROYECTO.some((a) => i[a] !== undefined && i[a] !== '');
  })).map((clave) => 'sugoEngram.' + clave);
}

/**
 * Texto del aviso de ajustes del proyecto ignorados. Nombra las claves, nunca sus valores.
 * @param {string[]} claves
 * @returns {string}
 */
function textoAvisoProyecto(claves) {
  return 'SUGO Engram: por seguridad se ignora ' + claves.join(' y ') + ' de los ajustes de este proyecto. '
    + 'Si lo necesitas, ponlo en tus ajustes de usuario.';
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

module.exports = { esRutaLocal, leerAjustes, guardarRaiz, clavesDelProyecto, textoAvisoProyecto, textoAvisoRechazadas };
