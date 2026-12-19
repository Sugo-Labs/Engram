'use strict';
// Pruebas de paleta.js (reparto de colores de proyecto, criterio 41) y de cómo el modelo lo aplica.
// Ejecutar: node --test extension/vscode/test/grafoPaleta.test.js

const test = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');
const vista = path.join(__dirname, '..', 'src', 'grafo', 'vista');
const { crearReparto } = require(path.join(vista, 'paleta'));
const { crearModelo } = require(path.join(vista, 'modelo'));
const estilo = require(path.join(vista, 'estilo'));

test('cada proyecto toma el primer color libre al encenderse y no se repiten mientras haya libres', () => {
  const r = crearReparto(5);
  assert.deepEqual([10, 3, 7, 1, 8].map((p) => r.encender(p)), [0, 1, 2, 3, 4]);
});

test('un proyecto conserva su color mientras siga encendido, aunque otros se enciendan o apaguen', () => {
  const r = crearReparto(5);
  r.encender(1); r.encender(2); r.encender(3);
  const suyo = r.de(2);
  r.apagar(1);
  r.encender(9);
  assert.equal(r.de(2), suyo);
  assert.equal(r.encender(2), suyo, 'encender uno ya encendido no cambia su color');
});

test('el color que se suelta queda libre para el siguiente que se encienda', () => {
  const r = crearReparto(3);
  r.encender(1); r.encender(2); r.encender(3);
  r.apagar(2);
  assert.equal(r.de(2), -1);
  assert.equal(r.encender(4), 1, 'toma el hueco, no el siguiente por turno');
});

test('sin colores libres se reparte por turno y los repetidos se reparten por igual', () => {
  const r = crearReparto(3);
  const colores = [1, 2, 3, 4, 5, 6, 7].map((p) => r.encender(p));
  assert.deepEqual(colores, [0, 1, 2, 0, 1, 2, 0]);
});

test('numColores no válido cae a 1 en lugar de romper', () => {
  assert.equal(crearReparto(0).encender(1), 0);
  assert.equal(crearReparto(0).numColores, 1);
});

/** Respuesta mínima de admin.grafo con `n` proyectos y el orden de encendido dado. */
function datos(n, encendidos) {
  return {
    nodos: Array.from({ length: n }, (_, i) => [i + 1, i, 0, 0, 0.5, i]),
    textos: Array.from({ length: n }, () => ['t', 'x']),
    proyectos: Array.from({ length: n }, (_, i) => ({ nombre: 'P' + i, n: 1, encendido: encendidos.includes(i) })),
    relaciones: {}, caja: [0, 0, n, 1], revision: 'r'
  };
}

// Causa raíz (criterio 41): `proyecto % paleta.length` daba el mismo color a los proyectos 0 y 5 por
// pura posición en la lista, aunque quedasen colores libres.
test('el modelo no repite color entre proyectos encendidos mientras queden libres (el 0 y el 5, por ejemplo)', () => {
  const m = crearModelo();
  m.cargar(datos(8, [0, 5, 6]));
  const colores = [0, 5, 6].map((p) => m.paletaDe(p));
  assert.deepEqual(colores, [0, 1, 2]);
  assert.equal(new Set(colores).size, 3);
});

test('colorDeNodo: neutro (0) para lo apagado y el color de paleta + 1 para lo encendido', () => {
  const m = crearModelo();
  m.cargar(datos(3, [1]));
  assert.deepEqual(Array.from(m.colorDeNodo), [0, 1, 0]);
  m.alternarProyecto(2);
  assert.deepEqual(Array.from(m.colorDeNodo), [0, 1, 2]);
  m.alternarProyecto(1);
  assert.deepEqual(Array.from(m.colorDeNodo), [0, 0, 2], 'apagar uno no recolorea al otro');
  assert.equal(m.paletaDe(1), -1);
  m.alternarProyecto(1);
  assert.deepEqual(Array.from(m.colorDeNodo), [0, 1, 2], 'al reencenderse toma el primer libre');
});

test('«Sin proyecto» encendido no tiene color propio: sus nodos siguen en el neutro', () => {
  const m = crearModelo();
  m.cargar({ nodos: [[1, 0, 0, 0, 0.5, -1]], textos: [['a', 'b']], proyectos: [], relaciones: {}, caja: [0, 0, 0, 1, 1, 1], revision: 'r' });
  m.alternarProyecto(-1);
  assert.deepEqual(Array.from(m.colorDeNodo), [0]);
});

test('con más proyectos encendidos que colores, todos tienen uno válido de la paleta', () => {
  const m = crearModelo();
  m.cargar(datos(9, [0, 1, 2, 3, 4, 5, 6, 7, 8]));
  for (let p = 0; p < 9; p++) {
    assert.ok(m.paletaDe(p) >= 0 && m.paletaDe(p) < estilo.NUM_COLORES_PROYECTO);
  }
  assert.equal(new Set([0, 1, 2, 3, 4].map((p) => m.paletaDe(p))).size, 5);
});

test('ningún color de línea coincide con el de un proyecto, ni como CSS ni como números para la GPU', () => {
  const t = estilo.leerTema({ getPropertyValue: () => '' });
  const lineas = Object.values(t.clases).concat([t.neutro, t.tejidoGpu, t.fondoGpu]);
  assert.equal(lineas.filter((c) => t.paleta.includes(c)).length, 0);
  const g = estilo.coloresGpu(t);
  const trio = (a, k) => a.slice(3 * k, 3 * k + 3).join(',');
  const deLinea = new Set([0, 1, 2, 3].map((k) => trio(g.clases, k)));
  for (let k = 1; k <= t.paleta.length; k++) assert.ok(!deLinea.has(trio(g.nodo, k)), 'color ' + k);
});
