'use strict';
// Prueba de la parte pura del informe de salud (saludPlan.js): buscar una comprobación y decidir qué
// contar tras un remedio. Ejecutar: node --test extension/vscode/test/saludPlan.test.js

const test = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');
const { buscarCheck, modeloFalta, textoRemedioSinEfecto } = require(path.join(__dirname, '..', 'src', 'saludPlan'));

const informe = (...checks) => ({ ok: true, summary: 's', checks });

test('buscarCheck: localiza por id y tolera informes ausentes o sin lista', () => {
  assert.equal(buscarCheck(informe({ id: 'a' }, { id: 'b' }), 'b').id, 'b');
  assert.equal(buscarCheck(informe({ id: 'a' }), 'z'), null);
  assert.equal(buscarCheck(null, 'a'), null);
  assert.equal(buscarCheck({}, 'a'), null);
});

test('modeloFalta: solo si el motor dice que la comprobación del modelo no está bien', () => {
  assert.equal(modeloFalta(informe({ id: 'modelo', status: 'warn', detail: 'sin GGUF' })), true);
  assert.equal(modeloFalta(informe({ id: 'modelo', status: 'fail' })), true);
  assert.equal(modeloFalta(informe({ id: 'modelo', status: 'ok' })), false);
  // Lo que no se sabe no se afirma: sin la comprobación o sin informe, no se avisa.
  assert.equal(modeloFalta(informe({ id: 'otra', status: 'warn' })), false);
  assert.equal(modeloFalta(null), false);
});

test('textoRemedioSinEfecto: calla si está bien; si no, enseña el detalle del motor con la severidad del estado', () => {
  assert.equal(textoRemedioSinEfecto({ id: 'h', status: 'ok' }, 'x'), null);
  assert.equal(textoRemedioSinEfecto(null, 'x'), null);
  const aviso = textoRemedioSinEfecto({ id: 'h', label: 'Hooks', status: 'warn', detail: 'ningún cliente instalado' }, 'engram instalar --apply');
  assert.equal(aviso.nivel, 'aviso');
  assert.equal(aviso.mensaje, 'Se ejecutó «engram instalar --apply», pero «Hooks» sigue sin estar bien: ningún cliente instalado');
  const error = textoRemedioSinEfecto({ id: 'h', status: 'fail' }, 'r');
  assert.equal(error.nivel, 'error');
  assert.equal(error.mensaje, 'Se ejecutó «r», pero «h» sigue sin estar bien.');
});
