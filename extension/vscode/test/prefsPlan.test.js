'use strict';
// Prueba de la parte pura de la escritura de preferencias (prefsPlan.js).
// Ejecutar: node --test extension/vscode/test/prefsPlan.test.js

const test = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');
const { ORIGEN, planCrear, planRetocar, planBorrar, capaDe } = require(path.join(__dirname, '..', 'src', 'prefsPlan'));

const PREFS = [
  { id: 1, capa: 'base', trigger: 'al escribir', lesson: 'en español' },
  { id: 2, capa: 'rust', trigger: 'al escribir Rust', lesson: 'sin unwrap' },
];

test('crear: una operación en la base y con origen de la extensión, sin revisión', () => {
  assert.deepEqual(planCrear('t', 'l'), {
    origen: ORIGEN,
    plan: [{ op: 'crear', capa: 'base', trigger: 't', lesson: 'l' }],
  });
  assert.equal(ORIGEN, 'extension');
});

test('retocar: manda solo el campo que cambia y lleva motivo', () => {
  const p = planRetocar(PREFS, 2, 'al escribir Rust', 'sin unwrap ni expect');
  assert.deepEqual(p.plan, [
    { op: 'retocar', id: 2, motivo: 'retoque hecho a mano desde la extensión', lesson: 'sin unwrap ni expect' },
  ]);
  const t = planRetocar(PREFS, 1, 'otro cuándo', 'en español');
  assert.equal(t.plan[0].trigger, 'otro cuándo');
  assert.equal('lesson' in t.plan[0], false);
});

test('retocar: sin cambios reales o con una preferencia que ya no está no hay plan', () => {
  assert.equal(planRetocar(PREFS, 1, 'al escribir', 'en español'), null);
  assert.equal(planRetocar(PREFS, 99, 'x', 'y'), null);
  assert.equal(planRetocar(null, 1, 'x', 'y'), null);
  assert.equal(planRetocar(PREFS, 1, undefined, undefined), null);
});

test('borrar: retira por id con su motivo', () => {
  assert.deepEqual(planBorrar(7).plan, [
    { op: 'retirar', id: 7, motivo: 'borrado a mano desde la extensión' },
  ]);
});

test('capaDe: la capa del snapshot, o base si no viene', () => {
  assert.equal(capaDe(PREFS[1]), 'rust');
  assert.equal(capaDe({ id: 3 }), 'base');
  assert.equal(capaDe(null), 'base');
});
