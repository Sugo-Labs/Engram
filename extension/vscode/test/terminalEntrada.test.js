'use strict';
// Prueba de la edición de línea y del formato de salida de la terminal propia (terminalEntrada.js):
// parte pura, sin `vscode`. Ejecutar: node --test extension/vscode/test/terminalEntrada.test.js

const test = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');
const { procesarTecleo, paraTerminal, textoOrden } = require(path.join(__dirname, '..', 'src', 'terminalEntrada'));

test('procesarTecleo: el texto se acumula con eco y no se envía hasta el salto de línea', () => {
  let r = procesarTecleo('', 's');
  assert.deepEqual(r, { linea: 's', eco: 's', enviar: [], interrumpir: false });
  r = procesarTecleo(r.linea, 'i');
  assert.equal(r.linea, 'si');
  r = procesarTecleo(r.linea, '\r');
  assert.deepEqual(r, { linea: '', eco: '\r\n', enviar: ['si\n'], interrumpir: false });
});

test('procesarTecleo: la tecla de borrar quita la última letra (y su eco), no pasa de la línea vacía', () => {
  const r = procesarTecleo('ab', '\u007f');
  assert.deepEqual([r.linea, r.eco], ['a', '\b \b']);
  const vacio = procesarTecleo('', '\u007f');
  assert.deepEqual([vacio.linea, vacio.eco], ['', '']);
});

test('procesarTecleo: un pegado con varias líneas envía cada una; «\\r\\n» cuenta como UN salto', () => {
  const r = procesarTecleo('', 'y\r\nn\rz');
  assert.deepEqual(r.enviar, ['y\n', 'n\n']);
  assert.equal(r.linea, 'z');
});

test('procesarTecleo: Ctrl+C interrumpe y descarta la línea; flechas y otros controles se ignoran', () => {
  const r = procesarTecleo('abc', '\u0003');
  assert.deepEqual([r.interrumpir, r.linea, r.eco], [true, '', '^C\r\n']);
  const flechas = procesarTecleo('a', '\u001b[A\u001b[1;5Cb\u0001');
  assert.deepEqual([flechas.linea, flechas.eco], ['ab', 'b']);
});

test('procesarTecleo: borrar respeta los caracteres de más de una unidad (acentos compuestos, emojis)', () => {
  assert.equal(procesarTecleo('a😀', '\u007f').linea, 'a');
});

test('paraTerminal: «\\n» sale como «\\r\\n» sin duplicar el CR y respeta el «\\r» suelto de las barras de progreso', () => {
  assert.equal(paraTerminal('a\nb\r\nc'), 'a\r\nb\r\nc');
  assert.equal(paraTerminal('10%\r20%'), '10%\r20%');
});

test('textoOrden: ejecutable y argumentos en una línea, con comillas solo en lo que lleva blancos', () => {
  assert.equal(textoOrden('/r/bin/engram', ['preparar']), '/r/bin/engram preparar');
  assert.equal(textoOrden('C:\\Mi carpeta\\engram.exe', ['instalar', '--en', 'D:\\otra carpeta', '--apply']),
    '"C:\\Mi carpeta\\engram.exe" instalar --en "D:\\otra carpeta" --apply');
});
