'use strict';
// El CAJÓN: la carpeta desechable donde vive TODO lo que toca la batería (perfil de VS Code,
// extensiones, hogar, datos de aplicación, instalación de Engram, release local) y el entorno con el
// que se lanza VS Code para que nada de lo que haga la extensión o el `engram` que lance salga de
// ella. Dueño único del aislamiento: el resto de la batería pide el entorno aquí, no lo arma.
//
// PORQUÉ el aislamiento es la parte más importante de la batería: la máquina de desarrollo tiene una
// instalación real de Engram en uso y un VS Code abierto. La extensión detecta la instalación por
// `~/.claude/settings.json`, `ENGRAM_HOME` y los hooks, y `engram instalar --apply` cablea clientes en
// el hogar del usuario: con el entorno heredado esta batería habría hablado con el demonio real y
// reescrito configuración real. Por eso el hijo se lanza desde un entorno VACÍO con hogar, datos de
// aplicación y temporales dentro del cajón.
const fs = require('fs');
const os = require('os');
const path = require('path');

/** Fichero marcador: `limpiarCajon` solo borra carpetas que lo lleven (nunca una ruta ajena). */
const MARCA = '.cajon-e2e-vscode';

/** Carpetas del cajón (únicas rutas que usa el resto de la batería). */
function rutasDelCajon(cajon) {
  return {
    raiz: cajon,
    hogar: path.join(cajon, 'hogar'),
    local: path.join(cajon, 'local'),
    roaming: path.join(cajon, 'roaming'),
    tmp: path.join(cajon, 'tmp'),
    perfil: path.join(cajon, 'perfil-vscode'),
    extensiones: path.join(cajon, 'extensiones-vscode'),
    extDev: path.join(cajon, 'extension-desarrollo'),
    canal: path.join(cajon, 'canal'),
    release: path.join(cajon, 'release-siguiente'),
    releaseActual: path.join(cajon, 'release-actual'),
    construccion: path.join(cajon, 'construccion'),
    resultados: path.join(cajon, 'resultados.json'),
    config: path.join(cajon, 'config-e2e.json'),
    registro: path.join(cajon, 'ejecutor.log'),
  };
}

/**
 * Crea el cajón. Se niega a reutilizar una carpeta con contenido: restos de una ejecución anterior
 * (un demonio vivo, una instalación a medias) falsearían los casos.
 * @param {string} cajon Ruta absoluta del cajón.
 * @returns {object} Rutas del cajón ({@link rutasDelCajon}).
 */
function prepararCajon(cajon) {
  if (!path.isAbsolute(cajon)) throw new Error('el cajón debe ser una ruta absoluta: ' + cajon);
  if (fs.existsSync(cajon) && fs.readdirSync(cajon).length) {
    throw new Error('el cajón ya existe y no está vacío (' + cajon + '): bórralo con --limpiar-solo o elige otro');
  }
  const r = rutasDelCajon(cajon);
  for (const d of [r.hogar, r.local, r.roaming, r.tmp, r.perfil, r.extensiones, r.canal, r.construccion]) {
    fs.mkdirSync(d, { recursive: true });
  }
  fs.writeFileSync(path.join(cajon, MARCA), 'cajon de la bateria e2e de la extension de VS Code\n');
  return r;
}

/**
 * Borra el cajón (con reintentos: en Windows un fichero recién cerrado por un proceso que acaba de
 * salir tarda un instante en soltarse). Solo si lleva la marca.
 * @param {string} cajon Ruta del cajón.
 * @returns {boolean} `true` si ya no existe.
 */
function limpiarCajon(cajon) {
  if (!fs.existsSync(cajon)) return true;
  if (!fs.existsSync(path.join(cajon, MARCA))) {
    throw new Error('no se borra «' + cajon + '»: no lleva la marca del cajón');
  }
  for (let i = 0; i < 10; i++) {
    try {
      fs.rmSync(cajon, { recursive: true, force: true });
      return !fs.existsSync(cajon);
    } catch (e) {
      Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 1000);
    }
  }
  return !fs.existsSync(cajon);
}

/**
 * Entorno COMPLETO del VS Code aislado: desde vacío, solo lo imprescindible del sistema, hogar y
 * temporales del cajón y los interruptores de Engram que la batería pone a propósito. Ningún
 * `ENGRAM_*`, `MCP_*` ni `CLAUDE_*` heredado: cambiaría de base, de tubería o de cableado sin que el
 * caso lo pidiera.
 * @param {object} r Rutas del cajón.
 * @param {object} extra Variables propias de la batería (canal local, llavero de pruebas…).
 * @returns {Object<string,string>}
 */
function entornoAislado(r, extra) {
  const sistema = process.env.SystemRoot || process.env.SYSTEMROOT || 'C:\\Windows';
  const env = {
    SystemRoot: sistema,
    windir: sistema,
    ComSpec: process.env.ComSpec || path.join(sistema, 'System32', 'cmd.exe'),
    PATHEXT: process.env.PATHEXT || '.COM;.EXE;.BAT;.CMD',
    // PATH solo del sistema: ningún `claude`, `node` ni `git` del usuario a la vista, así que el
    // cableado de `instalar --apply` no puede encontrar (ni tocar) un cliente real.
    PATH: path.join(sistema, 'System32') + ';' + sistema,
    USERPROFILE: r.hogar,
    HOME: r.hogar,
    LOCALAPPDATA: r.local,
    APPDATA: r.roaming,
    TEMP: r.tmp,
    TMP: r.tmp,
    // Sin red: los modelos se piden a un puerto cerrado y fallan al instante (instalar sigue).
    HF_ENDPOINT: 'http://127.0.0.1:1',
    ENGRAM_HIVE: '0',
    ENGRAM_HTTP: '0',
    ENGRAM_WARMUP: '0',
    ENGRAM_RERANKER: '0',
    ENGRAM_UNLOAD_IDLE: '0',
    ENGRAM_DEMONIO_PRUEBAS: 'rust',
    ...extra,
  };
  for (const k of Object.keys(env)) {
    if (/^(MCP_|CLAUDE_)/i.test(k)) delete env[k];
  }
  return env;
}

/**
 * Fechas de modificación de ficheros o carpetas que la batería NO debe tocar. Solo se miran las
 * fechas (nada de contenido).
 * @param {string[]} rutas Rutas a vigilar.
 * @returns {Object<string, ?number>} ruta -> mtime en ms (`null` si no existe).
 */
function fechasDe(rutas) {
  const salida = {};
  for (const p of rutas) {
    try { salida[p] = fs.statSync(p).mtimeMs; } catch { salida[p] = null; }
  }
  return salida;
}

/**
 * Rutas reales protegidas por defecto: el cableado de Claude Code del usuario y la instalación
 * real de Engram 4.x (solo la carpeta, jamás su `data/`).
 * @param {string} raizRepo Raíz del repositorio de Rust.
 * @returns {string[]}
 */
function rutasProtegidas(raizRepo) {
  return [
    path.join(os.homedir(), '.claude', 'settings.json'),
    path.join(raizRepo, '..', '..', 'Engram'),
  ].map((p) => path.resolve(p));
}

module.exports = { MARCA, rutasDelCajon, prepararCajon, limpiarCajon, entornoAislado, fechasDe, rutasProtegidas };
