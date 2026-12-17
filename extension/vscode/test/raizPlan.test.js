'use strict';
// Prueba de la parte pura de la elección de raíz (raizPlan.js).
// Ejecutar: node --test extension/vscode/test/raizPlan.test.js

const test = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');
const { decidirRaiz, textoAviso, ambitoDelAjuste } = require(path.join(__dirname, '..', 'src', 'raizPlan'));

test('decidirRaiz: un ajuste válido manda sobre la detección y no avisa', () => {
  assert.deepEqual(
    decidirRaiz({ configurada: 'C:/a', configuradaValida: true, detectada: 'C:/b' }),
    { raiz: 'C:/a', origen: 'configurada', avisar: false });
});

test('decidirRaiz: un ajuste inválido con una detectada usa la detectada y avisa', () => {
  assert.deepEqual(
    decidirRaiz({ configurada: 'C:/4x', configuradaValida: false, detectada: 'C:/5x' }),
    { raiz: 'C:/5x', origen: 'detectada', avisar: true });
});

test('decidirRaiz: un ajuste inválido sin ninguna detectada conserva el comportamiento actual', () => {
  assert.deepEqual(
    decidirRaiz({ configurada: 'C:/4x', configuradaValida: false, detectada: null }),
    { raiz: 'C:/4x', origen: 'configurada', avisar: false });
});

test('decidirRaiz: sin ajuste, la detectada (sin aviso) o nada', () => {
  assert.deepEqual(
    decidirRaiz({ configurada: '', configuradaValida: false, detectada: 'C:/5x' }),
    { raiz: 'C:/5x', origen: 'detectada', avisar: false });
  assert.deepEqual(
    decidirRaiz({ configurada: '', configuradaValida: false, detectada: null }),
    { raiz: null, origen: null, avisar: false });
});

test('textoAviso: nombra la carpeta configurada y la detectada', () => {
  assert.equal(textoAviso('C:/4x', 'C:/5x'),
    'La carpeta configurada (C:/4x) no es una instalación de Engram 5; se usa la detectada en C:/5x.');
});

test('ambitoDelAjuste: el más específico donde esté definido; global por defecto', () => {
  assert.equal(ambitoDelAjuste({ workspaceFolderValue: 'x', workspaceValue: 'y', globalValue: 'z' }), 'workspaceFolder');
  assert.equal(ambitoDelAjuste({ workspaceValue: 'y', globalValue: 'z' }), 'workspace');
  assert.equal(ambitoDelAjuste({ globalValue: 'z' }), 'global');
  assert.equal(ambitoDelAjuste({ workspaceFolderValue: '', workspaceValue: undefined, globalValue: 'z' }), 'global');
  assert.equal(ambitoDelAjuste(undefined), 'global');
});
