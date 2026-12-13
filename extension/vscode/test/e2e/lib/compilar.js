'use strict';
// Todo lo que la batería FABRICA antes de abrir VS Code: los ejecutables de pruebas (versión N y
// N+1), las VSIX construidas de verdad con los scripts de la propia extensión, la extracción de la
// VSIX N (la carpeta de la extensión que se prueba) y una release local emitida y FIRMADA con la
// clave de pruebas. Nada de esto reimplementa reglas de Rust: nombres, emisión y firma las hacen
// `emitir_manifiesto` y `firmar_release_pruebas`; aquí solo se encadenan.
const fs = require('fs');
const path = require('path');
const { spawnSync } = require('child_process');
const { listar, leer } = require('../../../scripts/lib/zip');
const { versionDelEjecutable, nombresDeRust, RAIZ_REPO } = require('../../../scripts/lib/motor');

const VSCODE_DIR = path.join(__dirname, '..', '..', '..');

/** Ejecuta un proceso y falla con su salida si no sale con 0. */
function ejecutar(programa, args, opciones) {
  const r = spawnSync(programa, args, { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'], ...opciones });
  if (r.error || r.status !== 0) {
    throw new Error(programa + ' ' + args.join(' ') + ' falló (' + (r.error ? r.error.message : 'código ' + r.status)
      + '):\n' + (r.stdout || '') + (r.stderr || ''));
  }
  return r.stdout;
}

/**
 * Compila el ejecutable CON la característica `canal-de-pruebas` y los ejemplos que firman y emiten
 * la release de pruebas. PORQUÉ en una carpeta de destino propia (`targetDir`): el destino por
 * defecto del repositorio puede estar en uso por otras compilaciones y relinkear ahí un
 * `engram.exe` que alguien está ejecutando falla en Windows; y el ejecutable de pruebas y el de
 * producto no deben pisarse (la característica la activa solo la dev-dependency de `engram`, y solo
 * al compilar bins y ejemplos juntos).
 * @param {string} targetDir Carpeta de destino de Cargo.
 * @returns {{exe: string, firmar: string, emitir: string}} Rutas de los binarios.
 */
function compilarRust(targetDir) {
  const entorno = { ...process.env, CARGO_TARGET_DIR: targetDir };
  ejecutar('cargo', ['build', '-p', 'engram', '--bins', '--examples'], { cwd: RAIZ_REPO, env: entorno });
  ejecutar('cargo', ['build', '-p', 'engram-motor', '--example', 'emitir_manifiesto'], { cwd: RAIZ_REPO, env: entorno });
  const sufijo = process.platform === 'win32' ? '.exe' : '';
  const r = {
    exe: path.join(targetDir, 'debug', 'engram' + sufijo),
    firmar: path.join(targetDir, 'debug', 'examples', 'firmar_release_pruebas' + sufijo),
    emitir: path.join(targetDir, 'debug', 'examples', 'emitir_manifiesto' + sufijo),
  };
  for (const f of Object.values(r)) if (!fs.existsSync(f)) throw new Error('no se compiló ' + f);
  return r;
}

/**
 * Los bytes de `origen` con CADA aparición de `vieja` cambiada por `nueva` (de igual longitud): el
 * mismo ejecutable «de otra versión», como el de las pruebas de proceso de Rust
 * (`motor/tests/comun/version.rs`; allí es código de prueba de Rust y no se puede importar).
 * Arranca igual y `--version`, el saludo del demonio y todo lo que lee la versión dicen la nueva.
 * @param {string} origen Ejecutable.
 * @param {string} destino Dónde escribir el parcheado.
 * @param {string} vieja Versión actual.
 * @param {string} nueva Versión nueva.
 */
function ejecutableConVersion(origen, destino, vieja, nueva) {
  if (vieja.length !== nueva.length) throw new Error('el parcheo exige versiones de la misma longitud');
  const bytes = fs.readFileSync(origen);
  const patron = Buffer.from(vieja);
  const sustituto = Buffer.from(nueva);
  let cambios = 0;
  for (let i = bytes.indexOf(patron); i >= 0; i = bytes.indexOf(patron, i + patron.length)) {
    sustituto.copy(bytes, i);
    cambios++;
  }
  if (!cambios) throw new Error('el ejecutable no contiene su versión en texto');
  fs.writeFileSync(destino, bytes);
  fs.chmodSync(destino, 0o755);
}

/** Versión vecina de la misma longitud (último dígito 9, o 1 si ya acaba en 9). */
function versionVecina(v) {
  return v.slice(0, -1) + (v.endsWith('9') ? '1' : '9');
}

/**
 * Construye una VSIX de verdad con `construir-vsix.js` (la misma orden del pipeline de release).
 * @param {string} exe Ejecutable que viaja dentro.
 * @param {string} salida Carpeta de salida.
 * @param {string} targetDir Destino de Cargo (para que `nombresDeRust` no use el del repo).
 * @returns {string} Ruta de la VSIX.
 */
function construirVsix(exe, salida, targetDir) {
  const out = ejecutar(process.execPath,
    [path.join(VSCODE_DIR, 'scripts', 'construir-vsix.js'), '--exe', exe, '--salida', salida],
    { cwd: VSCODE_DIR, env: { ...process.env, CARGO_TARGET_DIR: targetDir } });
  const m = /\[construir-vsix\] (.+\.vsix)\s*$/m.exec(out);
  if (!m) throw new Error('construir-vsix no dijo dónde dejó la VSIX:\n' + out);
  return m[1].trim();
}

/**
 * Extrae el contenido de `extension/` de una VSIX (lo que VS Code carga como carpeta de la
 * extensión). Se prueba lo EMPAQUETADO, con su `motor/engram.exe` dentro, y no el árbol de fuentes.
 * @param {string} vsix Ruta de la VSIX.
 * @param {string} destino Carpeta destino (se crea).
 */
function extraerVsix(vsix, destino) {
  const zip = fs.readFileSync(vsix);
  let n = 0;
  for (const e of listar(zip)) {
    if (!e.nombre.startsWith('extension/') || e.nombre.endsWith('/')) continue;
    const dst = path.join(destino, e.nombre.slice('extension/'.length));
    fs.mkdirSync(path.dirname(dst), { recursive: true });
    fs.writeFileSync(dst, leer(zip, e));
    n++;
  }
  if (!n) throw new Error('la VSIX no trae nada bajo extension/');
}

/**
 * Prepara en `carpeta` una release LOCAL firmada: el ejecutable y la VSIX con sus nombres
 * canónicos (los dicta Rust), el manifiesto emitido por `emitir_manifiesto`, su firma de pruebas y
 * la disposición de URL que sirve el canal (`/latest/download/…` y `/download/v<versión>/…`).
 * @param {object} p
 * @param {string} p.carpeta Carpeta donde dejar la release (raíz del canal).
 * @param {string} p.exe Ejecutable de la versión nueva.
 * @param {string} p.vsix VSIX de la versión nueva.
 * @param {string} p.version Versión nueva.
 * @param {{firmar: string, emitir: string}} p.herramientas Ejemplos de Rust.
 */
function prepararRelease({ carpeta, exe, vsix, version, herramientas }) {
  const nombres = nombresDeRust(version);
  const plano = path.join(carpeta, 'download', 'v' + version);
  fs.mkdirSync(plano, { recursive: true });
  fs.copyFileSync(exe, path.join(plano, nombres.ejecutable));
  fs.copyFileSync(vsix, path.join(plano, nombres.vsix));
  ejecutar(herramientas.emitir, [plano, '--version', version]);
  ejecutar(herramientas.firmar, ['firmar', path.join(plano, 'manifiesto.json')]);
  const ultima = path.join(carpeta, 'latest', 'download');
  fs.mkdirSync(ultima, { recursive: true });
  for (const f of ['manifiesto.json', 'manifiesto.sig']) fs.copyFileSync(path.join(plano, f), path.join(ultima, f));
  return nombres;
}

module.exports = { compilarRust, ejecutableConVersion, versionVecina, construirVsix, extraerVsix, prepararRelease, versionDelEjecutable, ejecutar };
