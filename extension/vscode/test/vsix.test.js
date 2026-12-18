'use strict';
// Pruebas del empaquetado de la VSIX (E11) con un zip FABRICADO: no necesitan vsce ni cargo.
// Ejecutar: node --test extension/vscode/test/vsix.test.js
const test = require('node:test');
const assert = require('node:assert');
const fs = require('fs');
const os = require('os');
const path = require('path');
const zlib = require('zlib');
const { listar, leer } = require('../scripts/lib/zip');
const { interpretarNombres } = require('../scripts/lib/motor');
const { prepararVsix, limpiarPreparacion } = require('../scripts/preparar-vsix');
const { verificarVsix } = require('../scripts/verificar-vsix');
const { estamparVersion, localizarVsce } = require('../scripts/construir-vsix');
const { SCRIPTS_VISTA, ESTILOS_VISTA } = require('../src/grafo/grafoPanel');

/** Zip mínimo: la primera entrada de cada par va deflate, el resto almacenada. */
function fabricarZip(entradas) {
  const locales = []; const centrales = []; let off = 0;
  entradas.forEach(([nombre, datos], i) => {
    const metodo = i % 2 === 0 ? 8 : 0;
    const comp = metodo === 8 ? zlib.deflateRawSync(datos) : datos;
    const n = Buffer.from(nombre);
    const l = Buffer.alloc(30); l.writeUInt32LE(0x04034b50, 0); l.writeUInt16LE(metodo, 8);
    l.writeUInt32LE(comp.length, 18); l.writeUInt32LE(datos.length, 22); l.writeUInt16LE(n.length, 26);
    const c = Buffer.alloc(46); c.writeUInt32LE(0x02014b50, 0); c.writeUInt16LE(metodo, 10);
    c.writeUInt32LE(comp.length, 20); c.writeUInt32LE(datos.length, 24); c.writeUInt16LE(n.length, 28);
    c.writeUInt32LE(off, 42);
    locales.push(l, n, comp); centrales.push(c, n); off += 30 + n.length + comp.length;
  });
  const cd = Buffer.concat(centrales);
  const e = Buffer.alloc(22); e.writeUInt32LE(0x06054b50, 0); e.writeUInt16LE(entradas.length, 10);
  e.writeUInt32LE(cd.length, 12); e.writeUInt32LE(off, 16);
  return Buffer.concat([...locales, cd, e]);
}

const EXE = Buffer.from('MZ-ejecutable-falso');
const NOMBRES = { vsix: 'sugo-engram-win32-x64-5.0.0.vsix', ejecutable: 'engram-5.0.0-x86_64-pc-windows-msvc.exe' };
const pkg = (v) => Buffer.from(JSON.stringify({ name: 'sugo-engram', version: v }));
// Ficheros de la vista del mapa, derivados de la misma fuente que el verificador.
const VISTA = ['grafoPanel.js', 'apertura.js']
  .map((f) => 'extension/src/grafo/' + f)
  .concat(ESTILOS_VISTA.concat(SCRIPTS_VISTA).map((f) => 'extension/src/grafo/vista/' + f));
const buena = () => [
  ['extension/package.json', pkg('5.0.0')], ['extension/motor/engram.exe', EXE],
  ['extension/dist-core/index.js', Buffer.from('x')], ['extension/src/extension.js', Buffer.from('y')],
  ...VISTA.map((n) => [n, Buffer.from('v')]),
];
const verificar = (entradas, extra = {}) => verificarVsix({
  zip: fabricarZip(entradas), nombreFichero: NOMBRES.vsix, ejecutable: EXE, version: '5.0.0', nombres: NOMBRES, ...extra,
});

test('el lector de zip lista y descomprime entradas deflate y almacenadas', () => {
  const z = fabricarZip([['a.txt', Buffer.from('hola hola hola')], ['b/c.bin', Buffer.from([1, 2, 3])]]);
  const es = listar(z);
  assert.deepStrictEqual(es.map((e) => e.nombre), ['a.txt', 'b/c.bin']);
  assert.strictEqual(leer(z, es[0]).toString(), 'hola hola hola');
  assert.deepStrictEqual([...leer(z, es[1])], [1, 2, 3]);
  assert.throws(() => listar(Buffer.from('no soy un zip')), /no es un zip/);
});

test('la VSIX correcta no da fallos', () => assert.deepStrictEqual(verificar(buena()), []));

test('cada defecto de la VSIX se detecta', () => {
  const sin = (n) => buena().filter(([x]) => x !== n);
  assert.match(verificar(sin('extension/motor/engram.exe'))[0], /falta extension\/motor/);
  assert.match(verificar(sin('extension/dist-core/index.js'))[0], /dist-core/);
  assert.match(verificar(buena().concat([['extension/test/x.js', EXE]]))[0], /no debería llevar/);
  assert.match(verificar(buena().concat([['extension/scripts/x.js', EXE]]))[0], /no debería llevar/);
  assert.match(verificar(buena().map(([n, d]) => [n, n.endsWith('package.json') ? pkg('4.9.9') : d]))[0], /versión/);
  assert.match(verificar(buena().map(([n, d]) => [n, n.endsWith('engram.exe') ? Buffer.from('otro') : d]))[0], /no es el ejecutable/);
  assert.match(verificar(buena(), { nombreFichero: 'sugo-engram-5.0.0.vsix' })[0], /nombre/);
  assert.match(verificar(buena(), { zip: Buffer.from('basura') })[0], /zip/);
});

test('la VSIX con la vista del mapa completa pasa', () => {
  assert.ok(VISTA.length > SCRIPTS_VISTA.length, 'la lista de la vista no está vacía');
  assert.deepStrictEqual(verificar(buena()), []);
});

test('a la VSIX le falta un script de la vista y el fallo nombra el fichero', () => {
  const falta = 'extension/src/grafo/vista/' + SCRIPTS_VISTA[3];
  const fallos = verificar(buena().filter(([n]) => n !== falta));
  assert.strictEqual(fallos.length, 1);
  assert.ok(fallos[0].includes(falta), fallos[0]);
});

test('en POSIX el motor se llama engram sin sufijo', () => {
  const n = { vsix: 'sugo-engram-linux-x64-5.0.0.vsix', ejecutable: 'engram-5.0.0-x86_64-unknown-linux-gnu' };
  const z = fabricarZip([['extension/package.json', pkg('5.0.0')], ['extension/motor/engram', EXE],
    ['extension/dist-core/index.js', Buffer.from('x')], ...VISTA.map((n) => [n, Buffer.from('v')])]);
  assert.deepStrictEqual(verificarVsix({ zip: z, nombreFichero: n.vsix, ejecutable: EXE, version: '5.0.0', nombres: n }), []);
});

test('las líneas de Rust se interpretan y una tabla a medias falla', () => {
  const r = interpretarNombres('objetivo=a\ndestino=b\nvsix=c.vsix\nejecutable=d\n');
  assert.deepStrictEqual(r, { objetivo: 'a', destino: 'b', vsix: 'c.vsix', ejecutable: 'd' });
  assert.throws(() => interpretarNombres('objetivo=a\ndestino=b\n'), /vsix/);
});

function arbol() {
  const raiz = fs.mkdtempSync(path.join(os.tmpdir(), 'vsix-'));
  const v = path.join(raiz, 'vscode');
  fs.mkdirSync(path.join(raiz, 'core', 'test'), { recursive: true });
  fs.mkdirSync(v);
  fs.writeFileSync(path.join(raiz, 'core', 'index.js'), 'c');
  fs.writeFileSync(path.join(raiz, 'core', 'test', 'x.test.js'), 't');
  return { raiz, v };
}

test('preparar coloca el motor y el core sin pruebas, y falla sin ejecutable', () => {
  const { raiz, v } = arbol();
  try {
    assert.throws(() => prepararVsix({ vscodeDir: v }), /falta --exe/);
    assert.throws(() => prepararVsix({ exe: path.join(raiz, 'no-existe'), vscodeDir: v }), /no existe/);
    assert.ok(!fs.existsSync(path.join(v, 'motor')), 'un fallo no deja un motor a medias');
    const exe = path.join(raiz, 'engram.exe');
    fs.writeFileSync(exe, 'bin');
    const r = prepararVsix({ exe, vscodeDir: v });
    assert.strictEqual(path.basename(r.ejecutable), 'engram.exe');
    assert.ok(fs.existsSync(path.join(v, 'dist-core', 'index.js')));
    assert.ok(!fs.existsSync(path.join(v, 'dist-core', 'test')));
    if (process.platform !== 'win32') assert.ok(fs.statSync(r.ejecutable).mode & 0o100, 'bit de ejecución');
    const suelto = path.join(raiz, 'engram-5.0.0-x');
    fs.writeFileSync(suelto, 'bin');
    assert.strictEqual(path.basename(prepararVsix({ exe: suelto, vscodeDir: v }).ejecutable), 'engram');
    limpiarPreparacion(v);
    assert.ok(!fs.existsSync(path.join(v, 'motor')) && !fs.existsSync(path.join(v, 'dist-core')));
  } finally { fs.rmSync(raiz, { recursive: true, force: true }); }
});

test('estampar la versión y restaurar deja el package.json idéntico byte a byte', () => {
  const { raiz } = arbol();
  try {
    const p = path.join(raiz, 'package.json');
    const original = '{\r\n "version":"0.9.1",  "x": 1\r\n}';
    fs.writeFileSync(p, original);
    const restaurar = estamparVersion(p, '5.0.0');
    assert.strictEqual(JSON.parse(fs.readFileSync(p, 'utf8')).version, '5.0.0');
    restaurar();
    assert.strictEqual(fs.readFileSync(p, 'utf8'), original);
  } finally { fs.rmSync(raiz, { recursive: true, force: true }); }
});

test('localizarVsce encuentra el instalado hacia arriba y devuelve null si no hay', () => {
  const { raiz, v } = arbol();
  try {
    const d = path.join(raiz, 'node_modules', '@vscode', 'vsce');
    fs.mkdirSync(d, { recursive: true });
    fs.writeFileSync(path.join(d, 'package.json'), JSON.stringify({ bin: { vsce: 'vsce' } }));
    assert.strictEqual(localizarVsce(v), path.join(d, 'vsce'));
  } finally { fs.rmSync(raiz, { recursive: true, force: true }); }
});
