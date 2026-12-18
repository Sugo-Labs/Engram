'use strict';
// Verificación previa a publicar (spec 2.6): abre la VSIX como lo que es, un zip, y comprueba que
// lo que va a bajar un usuario es coherente. No confía en el empaquetador: lee el resultado.
//  1. el nombre del fichero es el canónico que fija Rust (`Objetivo::vsix`);
//  2. lleva el motor (`extension/motor/engram[.exe]`) y es BYTE A BYTE el ejecutable dado;
//  3. lleva dist-core/ y NO lleva test/ ni scripts/;
//  3b. lleva la vista del mapa (grafoPanel, apertura, mapa.css y todos los scripts de la vista);
//  4. la versión del package.json empaquetado == la del ejecutable == la del nombre.
// Uso: node scripts/verificar-vsix.js <vsix> --exe <ejecutable>
const fs = require('fs');
const path = require('path');
const { listar, leer } = require('./lib/zip');
const { versionDelEjecutable, nombresDeRust } = require('./lib/motor');
// Carga sin VS Code: grafoPanel solo pide `vscode` dentro de `show`.
const { SCRIPTS_VISTA, ESTILOS_VISTA } = require('../src/grafo/grafoPanel');

/**
 * Comprueba una VSIX ya leída. Pura: no toca disco ni lanza procesos (así se prueba con un zip
 * fabricado). Devuelve TODOS los fallos, no el primero, para arreglar de una vez.
 * @param {{zip:Buffer, nombreFichero:string, ejecutable:Buffer, version:string, nombres:{vsix:string, ejecutable:string}}} d
 *   `version` es la del ejecutable; `nombres` sale de Rust.
 * @returns {string[]} Fallos; vacío = correcta.
 */
function verificarVsix({ zip, nombreFichero, ejecutable, version, nombres }) {
  const fallos = [];
  if (nombreFichero !== nombres.vsix) {
    fallos.push('nombre «' + nombreFichero + '» distinto del canónico «' + nombres.vsix + '»');
  }
  let entradas;
  try { entradas = listar(zip); } catch (e) { return fallos.concat('no se puede leer como zip: ' + e.message); }
  const porNombre = new Map(entradas.map((e) => [e.nombre, e]));

  const motor = 'extension/motor/' + (nombres.ejecutable.endsWith('.exe') ? 'engram.exe' : 'engram');
  const eMotor = porNombre.get(motor);
  if (!eMotor) fallos.push('falta ' + motor);
  else if (!leer(zip, eMotor).equals(ejecutable)) fallos.push(motor + ' no es el ejecutable indicado');

  if (!porNombre.has('extension/dist-core/index.js')) fallos.push('falta extension/dist-core/index.js');
  for (const n of porNombre.keys()) {
    if (n.startsWith('extension/test/') || n.startsWith('extension/scripts/')) fallos.push('no debería llevar ' + n);
  }

  // Causa: si un cambio de .vscodeignore o del empaquetado deja fuera la vista del mapa, la VSIX
  // pasaría el resto de comprobaciones y la pestaña saldría en blanco. La lista sale de la fuente
  // única (SCRIPTS_VISTA/ESTILOS_VISTA) para que no se desincronice con la del panel.
  const vista = ['grafoPanel.js', 'apertura.js']
    .map((f) => 'extension/src/grafo/' + f)
    .concat(ESTILOS_VISTA.concat(SCRIPTS_VISTA).map((f) => 'extension/src/grafo/vista/' + f));
  for (const f of vista) if (!porNombre.has(f)) fallos.push('falta ' + f + ' (vista del mapa)');

  const ePkg = porNombre.get('extension/package.json');
  if (!ePkg) fallos.push('falta extension/package.json');
  else {
    const v = JSON.parse(leer(zip, ePkg).toString('utf8')).version;
    if (v !== version) fallos.push('versión del package.json empaquetado ' + v + ' != versión del ejecutable ' + version);
  }
  return fallos;
}

module.exports = { verificarVsix };

if (require.main === module) {
  const [vsix] = process.argv.slice(2);
  const i = process.argv.indexOf('--exe');
  if (!vsix || i < 0 || !process.argv[i + 1]) {
    console.error('uso: verificar-vsix.js <vsix> --exe <ejecutable>');
    process.exit(2);
  }
  try {
    const exe = process.argv[i + 1];
    const version = versionDelEjecutable(exe);
    const fallos = verificarVsix({
      zip: fs.readFileSync(vsix), nombreFichero: path.basename(vsix),
      ejecutable: fs.readFileSync(exe), version, nombres: nombresDeRust(version),
    });
    if (fallos.length) {
      for (const f of fallos) console.error('[verificar-vsix] ' + f);
      process.exit(1);
    }
    console.log('[verificar-vsix] correcta: ' + path.basename(vsix) + ' (versión ' + version + ')');
  } catch (e) {
    console.error('[verificar-vsix] ' + e.message);
    process.exit(1);
  }
}
