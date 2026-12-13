'use strict';
// Preguntas al MOTOR para construir una VSIX. Dos datos, dos dueños, ninguno aquí:
//  - la VERSIÓN es la del ejecutable (`<exe> --version`): nunca un número escrito a mano ni la del
//    package.json, que es la de desarrollo;
//  - destino de VS Code y nombres canónicos de VSIX y ejecutable son de `actualizador::objetivo`
//    (Rust). Se le preguntan al ejemplo `emitir_manifiesto --nombres`, que solo da formato a esa
//    tabla. Copiarla aquí la dejaría doblada en JavaScript.
const { spawnSync } = require('child_process');
const path = require('path');

/** Raíz del repositorio de Rust (donde vive el espacio de trabajo de Cargo). */
const RAIZ_REPO = path.join(__dirname, '..', '..', '..', '..');

/**
 * Versión que declara un ejecutable.
 * @param {string} exe Ruta del ejecutable.
 * @returns {string} `X.Y.Z`.
 * @throws {Error} Si no arranca o su salida no es `engram X.Y.Z`.
 */
function versionDelEjecutable(exe) {
  const r = spawnSync(exe, ['--version'], { encoding: 'utf8', timeout: 30000 });
  if (r.error || r.status !== 0) {
    throw new Error('no se pudo ejecutar «' + exe + ' --version»: ' + (r.error ? r.error.message : 'código ' + r.status));
  }
  const m = /^engram (\d+\.\d+\.\d+)\s*$/.exec(r.stdout);
  if (!m) throw new Error('salida inesperada de --version: «' + r.stdout.trim() + '»');
  return m[1];
}

/**
 * Interpreta las líneas `clave=valor` del modo `--nombres` de Rust.
 * @param {string} texto Salida estándar.
 * @returns {{objetivo:string, destino:string, vsix:string, ejecutable:string}}
 * @throws {Error} Si falta alguna clave: una tabla a medias nunca se completa a mano.
 */
function interpretarNombres(texto) {
  const campos = {};
  for (const linea of texto.split(/\r?\n/)) {
    const i = linea.indexOf('=');
    if (i > 0) campos[linea.slice(0, i)] = linea.slice(i + 1);
  }
  for (const k of ['objetivo', 'destino', 'vsix', 'ejecutable']) {
    if (!campos[k]) throw new Error('la respuesta de Rust no trae «' + k + '»');
  }
  return campos;
}

/**
 * Pregunta a Rust destino y nombres canónicos del objetivo de esta máquina para una versión.
 * @param {string} version `X.Y.Z`.
 * @returns {{objetivo:string, destino:string, vsix:string, ejecutable:string}}
 * @throws {Error} Si Rust no responde (p. ej. máquina fuera de los cinco objetivos).
 */
function nombresDeRust(version) {
  const r = spawnSync('cargo',
    ['run', '-q', '-p', 'engram-motor', '--example', 'emitir_manifiesto', '--', '--nombres', '--version', version],
    { cwd: RAIZ_REPO, encoding: 'utf8' });
  if (r.error || r.status !== 0) {
    throw new Error('Rust no contestó los nombres: ' + (r.error ? r.error.message : (r.stderr || '').trim()));
  }
  return interpretarNombres(r.stdout);
}

module.exports = { versionDelEjecutable, interpretarNombres, nombresDeRust, RAIZ_REPO };
