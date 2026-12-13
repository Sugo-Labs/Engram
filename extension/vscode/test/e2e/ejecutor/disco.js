'use strict';
// Lo que queda EN DISCO, mirado desde fuera de la extensión (los casos dicen «qué quedó en disco»).
const fs = require('fs');
const path = require('path');
const crypto = require('crypto');

/**
 * Lista una carpeta hasta cierta profundidad, una línea por entrada (`carpeta/` o `fichero (bytes)`).
 * @param {string} dir Carpeta.
 * @param {number} [prof=2] Niveles que se bajan.
 * @param {string[]} [saltar] Nombres que no se listan (p. ej. `node_modules`).
 * @returns {string[]}
 */
function listar(dir, prof = 2, saltar = []) {
  const salida = [];
  const ir = (d, nivel, sangria) => {
    let nombres;
    try { nombres = fs.readdirSync(d).sort(); } catch { return; }
    for (const n of nombres) {
      if (saltar.includes(n)) continue;
      const p = path.join(d, n);
      let st;
      try { st = fs.statSync(p); } catch { continue; }
      salida.push(sangria + n + (st.isDirectory() ? '/' : ' (' + st.size + ' B)'));
      if (st.isDirectory() && nivel < prof) ir(p, nivel + 1, sangria + '  ');
    }
  };
  ir(dir, 1, '');
  return salida;
}

/** SHA-256 en hexadecimal de un fichero (lo que anota el diario del actualizador). */
function sha256(ruta) {
  return crypto.createHash('sha256').update(fs.readFileSync(ruta)).digest('hex');
}

/** Todos los ficheros bajo `dir` (rutas completas), recursivo. */
function ficheros(dir) {
  const salida = [];
  const ir = (d) => {
    let nombres;
    try { nombres = fs.readdirSync(d); } catch { return; }
    for (const n of nombres) {
      const p = path.join(d, n);
      if (fs.statSync(p).isDirectory()) ir(p); else salida.push(p);
    }
  };
  ir(dir);
  return salida;
}

module.exports = { listar, sha256, ficheros };
