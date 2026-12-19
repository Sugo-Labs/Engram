'use strict';
// Pruebas de apertura.js: «¿se abre sola la pestaña del mapa ahora?» (criterio 24, parte pura).
// Ejecutar: node --test extension/vscode/test/grafoApertura.test.js

const test = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');
const { Apertura, GRACIA_MS } = require(path.join(__dirname, '..', 'src', 'grafo', 'apertura'));

const T0 = 1_000_000;

test('ya visible al arrancar (aviso dentro de la gracia): no abre', () => {
  const a = new Apertura();
  a.registrada(T0);
  assert.equal(a.visibilidad('engramStatus', true, T0 + 50, true), false);
});

test('oculto y luego visible, pasada la gracia: abre una vez', () => {
  const a = new Apertura();
  a.registrada(T0);
  a.visibilidad('engramStatus', true, T0 + 50, true); // «ya estaba»
  a.visibilidad('engramStatus', false, T0 + 5000, true); // el usuario oculta el contenedor
  assert.equal(a.visibilidad('engramBuscar', true, T0 + 9000, true), true);
});

test('arranque oculto: el primer visible tras la gracia abre', () => {
  const a = new Apertura();
  a.registrada(T0);
  assert.equal(a.visibilidad('engramBuscar', true, T0 + GRACIA_MS + 1, true), true);
});

test('el límite de la gracia cuenta como «ya estaba»', () => {
  const a = new Apertura();
  a.registrada(T0);
  assert.equal(a.visibilidad('engramBuscar', true, T0 + GRACIA_MS, true), false);
});

test('ajuste desactivado: no abre y no gasta la oportunidad', () => {
  const a = new Apertura();
  a.registrada(T0);
  assert.equal(a.visibilidad('engramBuscar', true, T0 + 5000, false), false);
  a.visibilidad('engramBuscar', false, T0 + 6000, false);
  assert.equal(a.visibilidad('engramBuscar', true, T0 + 7000, true), true);
});

test('la segunda vez no abre', () => {
  const a = new Apertura();
  a.registrada(T0);
  assert.equal(a.visibilidad('engramBuscar', true, T0 + 5000, true), true);
  a.visibilidad('engramBuscar', false, T0 + 6000, true);
  assert.equal(a.visibilidad('engramBuscar', true, T0 + 7000, true), false);
});

test('con otra vista ya visible, que una segunda aparezca no es una apertura', () => {
  const a = new Apertura();
  a.registrada(T0);
  a.visibilidad('engramBuscar', true, T0 + 10, true);
  a.visibilidad('engramBuscar', false, T0 + 4000, true);
  a.visibilidad('engramStatus', true, T0 + 4001, true); // abre (contenedor oculto -> visible)
  assert.equal(a.visibilidad('engramPrefs', true, T0 + 4002, true), false);
});

test('un visible antes del registro no abre', () => {
  const a = new Apertura();
  assert.equal(a.visibilidad('engramBuscar', true, T0, true), false);
});
