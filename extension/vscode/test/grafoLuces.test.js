'use strict';
// Pruebas de luces.js: el único dueño de «¿a qué nivel de luz va este nodo?» (criterio 26).
// Ejecutar: node --test extension/vscode/test/grafoLuces.test.js

const test = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');
const { calcularNiveles, nivelDeLinea, TENUE, MEDIA, PLENA } = require(path.join(__dirname, '..', 'src', 'grafo', 'vista', 'luces'));

/** Relación en columnas a partir de pares. */
const col = (pares) => ({ a: pares.map((p) => p[0]), b: pares.map((p) => p[1]) });

// Nodos: 0 del proyecto 0 (encendido), 1 sin proyecto relacionado con 0, 2 sin relación,
// 3 del proyecto 1 (apagado) relacionado con 1 (que está a nivel 2, no 3).
const proyectoDeNodo = [0, -1, -1, 1];
const encendido = { proyectos: [true, false], sinProyecto: false };

test('nivel 3 en un proyecto encendido, 2 con relación fuerte directa, 1 sin relación', () => {
  const n = calcularNiveles(proyectoDeNodo, encendido, [col([[0, 1]])]);
  assert.deepEqual(Array.from(n), [PLENA, MEDIA, TENUE, TENUE]);
});

test('la relación puede ir en cualquiera de las dos direcciones', () => {
  const n = calcularNiveles(proyectoDeNodo, encendido, [col([[1, 0]])]);
  assert.equal(n[1], MEDIA);
});

test('no hay encadenamiento: el vecino de un vecino de nivel 2 se queda en nivel 1', () => {
  const n = calcularNiveles(proyectoDeNodo, encendido, [col([[0, 1], [1, 3]])]);
  assert.equal(n[3], TENUE);
});

test('cualquiera de las clases fuertes recibidas sube a nivel 2 (la leyenda no interviene)', () => {
  // Quitar una clase en la leyenda no cambia lo que se le pasa a luces: sigue dando 2.
  const n = calcularNiveles(proyectoDeNodo, encendido, [col([]), col([]), col([[0, 2]])]);
  assert.equal(n[2], MEDIA);
});

test('sin ningún proyecto encendido, todos a nivel 2', () => {
  const n = calcularNiveles(proyectoDeNodo, { proyectos: [false, false], sinProyecto: false }, [col([[0, 1]])]);
  assert.deepEqual(Array.from(n), [MEDIA, MEDIA, MEDIA, MEDIA]);
});

test('«Sin proyecto» encendido enciende a los nodos sin proyecto', () => {
  const n = calcularNiveles(proyectoDeNodo, { proyectos: [false, false], sinProyecto: true }, []);
  assert.deepEqual(Array.from(n), [TENUE, PLENA, PLENA, TENUE]);
});

test('sin nodos no falla', () => {
  assert.equal(calcularNiveles([], { proyectos: [], sinProyecto: false }, []).length, 0);
});

// Cambia la spec original (apartado 10, «el más apagado»): aprobado por Javi sobre capturas del pintor
// GPU, que ya hace esto, y el 2D de respaldo debe verse igual.
test('una línea toma la luz de su extremo MÁS encendido', () => {
  assert.equal(nivelDeLinea(PLENA, TENUE), PLENA);
  assert.equal(nivelDeLinea(MEDIA, PLENA), PLENA);
  assert.equal(nivelDeLinea(TENUE, MEDIA), MEDIA);
  assert.equal(nivelDeLinea(TENUE, TENUE), TENUE);
});
