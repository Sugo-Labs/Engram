'use strict';
// Prepara extension/vscode para empaquetar: es el ÚNICO que decide qué entra en la VSIX además de
// package.json, src/ y media/ (lo que no entra lo dice .vscodeignore):
//  - dist-core/: copia de extension/core (la VSIX solo empaqueta lo que cuelga de su carpeta; el
//    fallback de require en extension.js busca ./dist-core/index.js cuando ../core no existe);
//  - motor/engram[.exe]: el ejecutable del objetivo, la SEMILLA que la extensión coloca con
//    `engram instalar`. Sin ejecutable no hay preparación: una VSIX sin motor dejaría al usuario sin
//    camino de instalación y sin aviso hasta que la instalara.
// Uso: node scripts/preparar-vsix.js --exe <ruta del ejecutable>
const fs = require('fs');
const path = require('path');

const VSCODE_DIR = path.join(__dirname, '..');
// Carpetas del core que no viajan: dependencias y pruebas pesan y no se ejecutan en la VSIX.
const SKIP = new Set(['node_modules', '.git', 'dist-core', 'test', 'tests']);

/** Copia recursiva mínima que respeta {@link SKIP}. */
function copiar(src, dst) {
  if (fs.statSync(src).isDirectory()) {
    if (SKIP.has(path.basename(src))) return;
    fs.mkdirSync(dst, { recursive: true });
    for (const nombre of fs.readdirSync(src)) copiar(path.join(src, nombre), path.join(dst, nombre));
  } else {
    fs.copyFileSync(src, dst);
  }
}

/**
 * Deja listos `dist-core/` y `motor/` dentro de `vscodeDir`.
 * @param {{exe?: string, vscodeDir?: string}} opciones `exe` es obligatorio y debe existir.
 * @returns {{distCore:string, ejecutable:string}} Rutas colocadas.
 * @throws {Error} Sin `exe`, con un `exe` inexistente o sin core.
 */
function prepararVsix({ exe, vscodeDir = VSCODE_DIR } = {}) {
  if (!exe) throw new Error('falta --exe <ruta del ejecutable>: nunca se prepara una VSIX sin motor');
  if (!fs.existsSync(exe) || !fs.statSync(exe).isFile()) throw new Error('el ejecutable no existe: ' + exe);
  const coreDir = path.join(vscodeDir, '..', 'core');
  if (!fs.existsSync(coreDir)) throw new Error('no existe el core en ' + coreDir);

  const distCore = path.join(vscodeDir, 'dist-core');
  fs.rmSync(distCore, { recursive: true, force: true });
  copiar(coreDir, distCore);

  // El nombre dentro de la VSIX es fijo (lo busca core/ejecutable.js: rutaSemilla); el sufijo .exe
  // lo da el propio fichero origen, que ya es del objetivo correcto.
  const sufijo = path.extname(exe).toLowerCase() === '.exe' ? '.exe' : '';
  const motorDir = path.join(vscodeDir, 'motor');
  fs.rmSync(motorDir, { recursive: true, force: true });
  fs.mkdirSync(motorDir, { recursive: true });
  const ejecutable = path.join(motorDir, 'engram' + sufijo);
  fs.copyFileSync(exe, ejecutable);
  // El bit de ejecución se fija aquí y no se confía en el origen: un binario traído de un
  // artefacto de CI puede haber perdido el modo. En Windows chmod es inocuo.
  fs.chmodSync(ejecutable, 0o755);
  return { distCore, ejecutable };
}

/** Borra lo que `prepararVsix` colocó, para no dejar un motor viejo en un árbol de desarrollo. */
function limpiarPreparacion(vscodeDir = VSCODE_DIR) {
  fs.rmSync(path.join(vscodeDir, 'dist-core'), { recursive: true, force: true });
  fs.rmSync(path.join(vscodeDir, 'motor'), { recursive: true, force: true });
}

module.exports = { prepararVsix, limpiarPreparacion };

if (require.main === module) {
  const i = process.argv.indexOf('--exe');
  try {
    const r = prepararVsix({ exe: i >= 0 ? process.argv[i + 1] : undefined });
    console.log('[preparar-vsix] core en ' + r.distCore + ', motor en ' + r.ejecutable);
  } catch (e) {
    console.error('[preparar-vsix] ' + e.message);
    process.exit(1);
  }
}
