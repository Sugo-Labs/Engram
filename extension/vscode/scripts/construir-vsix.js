'use strict';
// Construye UNA VSIX, la del objetivo de esta máquina (cada una de las cinco máquinas de
// compilación ejecuta esto con su ejecutable). Versión: la del ejecutable. Destino y nombre: los de
// Rust (ver lib/motor.js). Qué entra: lo decide preparar-vsix.js, salvo el módulo del pintor con
// GPU, que compila construir-pintor.js justo antes. Al final se verifica.
// Uso: node scripts/construir-vsix.js --exe <ejecutable> [--salida <carpeta>]
// Resultado: <salida>/sugo-engram-<destino>-<X.Y.Z>.vsix (salida por defecto: extension/vscode/).
const fs = require('fs');
const path = require('path');
const { spawnSync } = require('child_process');
const { prepararVsix, limpiarPreparacion } = require('./preparar-vsix');
const { versionDelEjecutable, nombresDeRust } = require('./lib/motor');
const { verificarVsix } = require('./verificar-vsix');
const { construirPintor } = require('./construir-pintor');

const VSCODE_DIR = path.join(__dirname, '..');

/**
 * Busca `@vscode/vsce` ya instalado, subiendo desde `desde`. Jamás `npx`: un `npx` que no lo
 * encuentra lo DESCARGA, y el pipeline debe usar la versión fijada que instaló antes.
 * @param {string} desde Carpeta de partida.
 * @returns {string|null} Ruta del script de `vsce`, o null.
 */
function localizarVsce(desde) {
  for (let d = path.resolve(desde); ; d = path.dirname(d)) {
    const pkg = path.join(d, 'node_modules', '@vscode', 'vsce', 'package.json');
    if (fs.existsSync(pkg)) {
      const bin = JSON.parse(fs.readFileSync(pkg, 'utf8')).bin;
      return path.join(path.dirname(pkg), typeof bin === 'string' ? bin : bin.vsce);
    }
    if (path.dirname(d) === d) return null;
  }
}

/**
 * Estampa `version` en un package.json y devuelve la función que lo restaura. Porqué estampar y
 * restaurar: la versión de la VSIX es la del ejecutable de la release, y el package.json del repo
 * no se toca (sería una versión escrita a mano que desfasaría). Se restaura el TEXTO original
 * byte a byte para no dejar ni un cambio de formato en git.
 * @param {string} rutaPackage Ruta del package.json.
 * @param {string} version `X.Y.Z`.
 * @returns {() => void} Restaurador (idempotente).
 */
function estamparVersion(rutaPackage, version) {
  const original = fs.readFileSync(rutaPackage);
  const pkg = JSON.parse(original.toString('utf8'));
  pkg.version = version;
  fs.writeFileSync(rutaPackage, JSON.stringify(pkg, null, 2) + '\n');
  return () => fs.writeFileSync(rutaPackage, original);
}

/** Construye y verifica la VSIX; devuelve su ruta. @throws {Error} Ante cualquier fallo. */
function construir({ exe, salida }) {
  if (!exe) throw new Error('falta --exe <ejecutable>');
  const version = versionDelEjecutable(exe);
  const nombres = nombresDeRust(version);
  // `ENGRAM_VSCE_DESDE`: carpeta desde la que buscar `@vscode/vsce` ya instalado, para un árbol de trabajo
  // (worktree) que no tiene su propio node_modules de la extensión y no debe instalar nada por su cuenta.
  const vsce = localizarVsce(process.env.ENGRAM_VSCE_DESDE || VSCODE_DIR);
  if (!vsce) {
    throw new Error('no hay @vscode/vsce instalado (se negó a descargarlo). El pipeline lo instala con '
      + 'versión fija antes: npm install --no-save @vscode/vsce@<versión>');
  }
  // El pintor con GPU se compila SIEMPRE antes de empaquetar: el módulo no se versiona y la VSIX sin
  // él pintaría el mapa solo con el lienzo 2D. Va tras comprobar vsce para no compilar en balde.
  const pintor = construirPintor();
  console.log('[construir-vsix] pintor: ' + pintor.bytes + ' bytes (' + pintor.bytesGzip + ' con gzip)');
  fs.mkdirSync(salida, { recursive: true });
  const destino = path.join(path.resolve(salida), nombres.vsix);
  const rutaPackage = path.join(VSCODE_DIR, 'package.json');
  let restaurar = () => {};
  try {
    prepararVsix({ exe });
    restaurar = estamparVersion(rutaPackage, version);
    const r = spawnSync(process.execPath, [vsce, 'package', '--target', nombres.destino, '--out', destino],
      { cwd: VSCODE_DIR, stdio: 'inherit' });
    if (r.error || r.status !== 0) throw new Error('vsce package falló (código ' + r.status + ')');
  } finally {
    restaurar();
    limpiarPreparacion();
  }
  const fallos = verificarVsix({
    zip: fs.readFileSync(destino), nombreFichero: nombres.vsix,
    ejecutable: fs.readFileSync(exe), version, nombres,
  });
  if (fallos.length) throw new Error('la VSIX no pasa la verificación:\n - ' + fallos.join('\n - '));
  return destino;
}

module.exports = { construir, localizarVsce, estamparVersion };

if (require.main === module) {
  const arg = (k) => { const i = process.argv.indexOf(k); return i >= 0 ? process.argv[i + 1] : undefined; };
  try {
    console.log('[construir-vsix] ' + construir({ exe: arg('--exe'), salida: arg('--salida') || VSCODE_DIR }));
  } catch (e) {
    console.error('[construir-vsix] ' + e.message);
    process.exit(1);
  }
}
