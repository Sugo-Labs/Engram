'use strict';
// Pruebas de geometria.js: coordenadas, encaje, ampliación sobre el cursor y nodo bajo el cursor.
// Ejecutar: node --test extension/vscode/test/grafoGeometria.test.js

const test = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');
const geo = require(path.join(__dirname, '..', 'src', 'grafo', 'vista', 'geometria'));

const cerca = (a, b, eps = 1e-9) => assert.ok(Math.abs(a - b) < eps, `${a} != ${b}`);
/** Radio visible como lo da el pintor activo (`pintor.radios`): `de(i)` y su cota `max`. */
const visibles = (radios) => ({ de: (i) => radios[i], max: Math.max(0, ...radios) });

test('ida y vuelta de coordenadas', () => {
  const v = { escala: 2.5, ox: 13, oy: -7 };
  const p = geo.aPantalla(v, 4.2, -3.1);
  const m = geo.aMapa(v, p.x, p.y);
  cerca(m.x, 4.2);
  cerca(m.y, -3.1);
});

test('encajar centra la caja y deja margen', () => {
  const v = geo.encajar([0, 0, 100, 50], 224, 124, 12);
  // Escala limitada por el ancho: 200 / 100.
  cerca(v.escala, 2);
  const a = geo.aPantalla(v, 0, 0);
  const b = geo.aPantalla(v, 100, 50);
  cerca(a.x, 12);
  cerca(b.x, 212);
  cerca((a.y + b.y) / 2, 62);
});

test('encajar con caja degenerada no da escala infinita', () => {
  assert.equal(geo.encajar([5, 5, 5, 5], 300, 200).escala, 1);
  assert.ok(Number.isFinite(geo.encajar([0, 3, 10, 3], 300, 200).escala));
});

test('ampliar deja fijo el punto del mapa bajo el cursor', () => {
  const v = { escala: 1.5, ox: 20, oy: 30 };
  const antes = geo.aMapa(v, 140, 90);
  const w = geo.ampliar(v, 1.8, 140, 90, { min: 0.01, max: 1000 });
  const despues = geo.aMapa(w, 140, 90);
  cerca(despues.x, antes.x);
  cerca(despues.y, antes.y);
  cerca(w.escala, 2.7);
});

test('ampliar respeta los límites y sigue dejando fijo el punto', () => {
  const v = { escala: 1, ox: 0, oy: 0 };
  const w = geo.ampliar(v, 1000, 50, 50, { min: 0.5, max: 4 });
  assert.equal(w.escala, 4);
  const m = geo.aMapa(w, 50, 50);
  cerca(m.x, 50);
});

test('desplazar mueve el origen sin tocar la escala', () => {
  assert.deepEqual(geo.desplazar({ escala: 2, ox: 1, oy: 2 }, 5, -3), { escala: 2, ox: 6, oy: -1 });
});

test('nodoBajo encuentra el nodo señalado y -1 donde no hay ninguno', () => {
  const xs = [0, 10, 10.2, 50];
  const ys = [0, 10, 10, 40];
  const radios = visibles([3, 3, 3, 3]);
  const rej = geo.crearRejilla(xs, ys);
  const v = { escala: 4, ox: 100, oy: 100 };
  const sobre = (i) => geo.aPantalla(v, xs[i], ys[i]);
  assert.equal(geo.nodoBajo(rej, xs, ys, radios, v, sobre(0).x + 1, sobre(0).y), 0);
  assert.equal(geo.nodoBajo(rej, xs, ys, radios, v, sobre(3).x, sobre(3).y - 2), 3);
  assert.equal(geo.nodoBajo(rej, xs, ys, radios, v, 5, 5), -1);
});

test('nodoBajo elige el más cercano cuando dos se solapan', () => {
  const xs = [10, 10.2];
  const ys = [10, 10];
  const radios = visibles([3, 3]);
  const rej = geo.crearRejilla(xs, ys);
  const v = { escala: 4, ox: 0, oy: 0 };
  assert.equal(geo.nodoBajo(rej, xs, ys, radios, v, 40.9, 40), 1);
  assert.equal(geo.nodoBajo(rej, xs, ys, radios, v, 40.1, 40), 0);
});

test('la rejilla coincide con la búsqueda exhaustiva en un grafo aleatorio determinista', () => {
  let s = 7;
  const r = () => { s = (s * 1103515245 + 12345) % 2147483648; return s / 2147483648; };
  const n = 500;
  const xs = Array.from({ length: n }, () => r() * 200);
  const ys = Array.from({ length: n }, () => r() * 100);
  const crudos = Array.from({ length: n }, () => 2 + r() * 4);
  const radios = visibles(crudos);
  const rej = geo.crearRejilla(xs, ys);
  const v = { escala: 3, ox: 10, oy: 5 };
  for (let k = 0; k < 200; k++) {
    const px = r() * 620;
    const py = r() * 310;
    let mejor = -1, mejorD = Infinity;
    for (let i = 0; i < n; i++) {
      const dx = xs[i] * v.escala + v.ox - px, dy = ys[i] * v.escala + v.oy - py;
      const d2 = dx * dx + dy * dy;
      if (d2 <= (crudos[i] + 3) ** 2 && d2 < mejorD) { mejorD = d2; mejor = i; }
    }
    assert.equal(geo.nodoBajo(rej, xs, ys, radios, v, px, py), mejor);
  }
});

test('rejilla con cero y con un nodo no falla', () => {
  const vacia = geo.crearRejilla([], []);
  assert.equal(geo.nodoBajo(vacia, [], [], visibles([]), { escala: 1, ox: 0, oy: 0 }, 5, 5), -1);
  const una = geo.crearRejilla([3], [4]);
  assert.equal(geo.nodoBajo(una, [3], [4], visibles([2]), { escala: 1, ox: 0, oy: 0 }, 3, 4), 0);
});

// Causa raíz del criterio 38 (los dos pintores se comportan igual): el cuerpo de GPU y el círculo del
// 2D miden distinto, así que lo que se puede tocar lo manda el radio VISIBLE del pintor activo, no uno
// fijo del modelo. Con un cuerpo grande se toca lejos del centro; con uno pequeño, no.
test('nodoBajo usa el radio visible que le da el pintor: el mismo toque acierta con uno y falla con otro', () => {
  const xs = [10];
  const ys = [10];
  const rej = geo.crearRejilla(xs, ys);
  const v = { escala: 1, ox: 0, oy: 0 };
  assert.equal(geo.nodoBajo(rej, xs, ys, visibles([2]), v, 10 + 9, 10), -1);
  assert.equal(geo.nodoBajo(rej, xs, ys, visibles([8]), v, 10 + 9, 10), 0);
});

test('nodoBajo busca lejos cuando la cota del radio es grande (cuerpos ampliados)', () => {
  const xs = [0, 200];
  const ys = [0, 0];
  const rej = geo.crearRejilla(xs, ys);
  const v = { escala: 1, ox: 0, oy: 0 };
  // El nodo 1 está a 50 del cursor y su celda a más de una celda de distancia del nodo 0: solo se
  // visita si la cota del radio (60) amplía la búsqueda.
  assert.equal(geo.nodoBajo(rej, xs, ys, { de: () => 60, max: 60 }, v, 150, 0), 1);
});
