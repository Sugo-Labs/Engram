'use strict';
// Compila el pintor con GPU (crate `extension/vscode/pintor`, spec 5.1.0 apartado 17) a WebAssembly
// y deja el módulo en la carpeta de recursos de la vista (`src/grafo/vista/pintor/`, no versionada).
// Necesita el objetivo `wasm32-unknown-unknown` de Rust y `wasm-bindgen-cli` en la versión EXACTA que
// fija el Cargo.lock del pintor: el JS que genera la herramienta y el código que compila la
// biblioteca tienen que ser de la misma versión, o el módulo falla al cargar en la vista.
// Uso: node scripts/construir-pintor.js
const fs = require('fs');
const path = require('path');
const zlib = require('zlib');
const { spawnSync } = require('child_process');

const VSCODE_DIR = path.join(__dirname, '..');
const CRATE_DIR = path.join(VSCODE_DIR, 'pintor');
/** Carpeta de recursos de la vista donde queda el módulo (en .gitignore: es un artefacto). */
const SALIDA_DIR = path.join(VSCODE_DIR, 'src', 'grafo', 'vista', 'pintor');
const OBJETIVO = 'wasm32-unknown-unknown';
/** Nombre base de los ficheros que genera wasm-bindgen (`<base>.js` y `<base>_bg.wasm`). */
const NOMBRE = 'engram_pintor';

/**
 * Versión de un paquete según un Cargo.lock.
 * @param {string} lock Texto del Cargo.lock.
 * @param {string} paquete Nombre del paquete.
 * @returns {string|null} `X.Y.Z`, o null si no está.
 */
function versionEnLock(lock, paquete) {
  const m = new RegExp('\\[\\[package\\]\\]\\r?\\nname = "' + paquete + '"\\r?\\nversion = "([^"]+)"').exec(lock);
  return m ? m[1] : null;
}

/**
 * Versión de `wasm-bindgen-cli` instalada.
 * @returns {string|null} `X.Y.Z`, o null si no está instalada o no responde.
 */
function versionDeLaHerramienta() {
  const r = spawnSync('wasm-bindgen', ['--version'], { encoding: 'utf8', timeout: 30000 });
  if (r.error || r.status !== 0) return null;
  const m = /^wasm-bindgen (\d+\.\d+\.\d+)/.exec(r.stdout.trim());
  return m ? m[1] : null;
}

/**
 * Comprueba que la herramienta casa con la biblioteca fijada en el Cargo.lock del pintor.
 * @returns {string} La versión común.
 * @throws {Error} Si falta el Cargo.lock, la herramienta o no coinciden, con la orden que lo arregla.
 */
function comprobarWasmBindgen() {
  const rutaLock = path.join(CRATE_DIR, 'Cargo.lock');
  if (!fs.existsSync(rutaLock)) throw new Error('falta ' + rutaLock + ' (el pintor fija sus versiones ahí)');
  const fijada = versionEnLock(fs.readFileSync(rutaLock, 'utf8'), 'wasm-bindgen');
  if (!fijada) throw new Error('el Cargo.lock del pintor no trae wasm-bindgen');
  const instalada = versionDeLaHerramienta();
  if (instalada !== fijada) {
    throw new Error('wasm-bindgen-cli ' + (instalada ? 'instalado es ' + instalada : 'no está instalado')
      + ' y el Cargo.lock del pintor fija ' + fijada + '. Instálalo con: cargo install wasm-bindgen-cli --version '
      + fijada + ' --locked');
  }
  return fijada;
}

/**
 * Ejecuta una orden heredando la salida; falla si no acaba bien.
 * @param {string} orden
 * @param {string[]} args
 * @param {object} [opciones] Opciones de `spawnSync`.
 * @throws {Error} Si la orden no arranca o no devuelve 0.
 */
function ejecutar(orden, args, opciones) {
  const r = spawnSync(orden, args, Object.assign({ stdio: 'inherit' }, opciones));
  if (r.error || r.status !== 0) {
    throw new Error(orden + ' ' + args.join(' ') + ' falló: ' + (r.error ? r.error.message : 'código ' + r.status));
  }
}

/**
 * Compila el pintor y deja `<NOMBRE>.js` y `<NOMBRE>_bg.wasm` en la carpeta de la vista.
 * @returns {{js: string, wasm: string, bytes: number, bytesGzip: number, wasmBindgen: string}}
 * @throws {Error} Ante cualquier fallo (herramienta, compilación o generación).
 */
function construirPintor() {
  const wasmBindgen = comprobarWasmBindgen();
  ejecutar('cargo', ['build', '--release', '--locked', '--target', OBJETIVO], { cwd: CRATE_DIR });
  const destinoCargo = process.env.CARGO_TARGET_DIR || path.join(CRATE_DIR, 'target');
  const crudo = path.join(destinoCargo, OBJETIVO, 'release', NOMBRE + '.wasm');
  // Carpeta limpia: un fichero de una versión anterior no debe colarse en la VSIX.
  fs.rmSync(SALIDA_DIR, { recursive: true, force: true });
  fs.mkdirSync(SALIDA_DIR, { recursive: true });
  ejecutar('wasm-bindgen', ['--target', 'web', '--no-typescript', '--remove-name-section', '--remove-producers-section', '--out-dir', SALIDA_DIR, '--out-name', NOMBRE, crudo]);
  const wasm = path.join(SALIDA_DIR, NOMBRE + '_bg.wasm');
  const js = path.join(SALIDA_DIR, NOMBRE + '.js');
  for (const f of [wasm, js]) {
    if (!fs.existsSync(f)) throw new Error('wasm-bindgen no generó ' + f);
  }
  const bytes = fs.readFileSync(wasm);
  return { js, wasm, bytes: bytes.length, bytesGzip: zlib.gzipSync(bytes, { level: 9 }).length, wasmBindgen };
}

if (require.main === module) {
  try {
    const r = construirPintor();
    console.log('pintor: ' + r.wasm + ' (' + r.bytes + ' bytes, ' + r.bytesGzip + ' con gzip; wasm-bindgen '
      + r.wasmBindgen + ')');
  } catch (e) {
    console.error('construir-pintor: ' + e.message);
    process.exit(1);
  }
}

module.exports = { construirPintor, comprobarWasmBindgen, versionEnLock, SALIDA_DIR, NOMBRE };
