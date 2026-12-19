'use strict';
// Pruebas de etiqueta.js (qué dice la etiqueta al señalar un Spark, criterio 50) y de las dos cosas
// del modelo en las que se apoya: la tercera coordenada y el recuento de relaciones por clase.
// Ejecutar: node --test extension/vscode/test/grafoEtiqueta.test.js

const test = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');
const vista = path.join(__dirname, '..', 'src', 'grafo', 'vista');
const etiqueta = require(path.join(vista, 'etiqueta'));
const { crearModelo } = require(path.join(vista, 'modelo'));
const ejemplo = require('./datos/grafo-ejemplo.json');

function modeloCargado(conEntidad = true) {
  const m = crearModelo();
  m.cargar(ejemplo.grafo);
  if (conEntidad) m.ponerEntidad(ejemplo.entidad.revision, ejemplo.entidad.entidad);
  return m;
}

test('el modelo guarda las tres coordenadas y una caja de seis números', () => {
  const m = modeloCargado();
  const f = ejemplo.grafo.nodos[3];
  assert.deepEqual([m.xs[3], m.ys[3], m.zs[3]], [f[1], f[2], f[3]]);
  assert.equal(m.importancias[3], Math.fround(f[4]), 'en 0..1, como Float32');
  assert.equal(m.proyectoDe[3], f[5]);
  assert.equal(m.caja.length, 6);
  for (let i = 0; i < m.n; i++) {
    assert.ok(m.xs[i] >= m.caja[0] && m.xs[i] <= m.caja[3] && m.ys[i] >= m.caja[1] && m.ys[i] <= m.caja[4] && m.zs[i] >= m.caja[2] && m.zs[i] <= m.caja[5]);
  }
  const vacio = crearModelo();
  vacio.cargar({ nodos: [], caja: [0, 0, 1, 1] }); // caja de la forma antigua: se descarta
  assert.deepEqual(vacio.caja, [0, 0, 0, 1, 1, 1]);
});

test('relacionesDe cuenta las relaciones del nodo por clase y solo las clases que han llegado', () => {
  const m = modeloCargado(false);
  const sinEntidad = m.relacionesDe(0);
  assert.deepEqual(Object.keys(sinEntidad).sort(), ['hermanas', 'juntas', 'parecido']);
  const contar = (clave, i) => Array.from(m.relaciones[clave].a).filter((x) => x === i).length + Array.from(m.relaciones[clave].b).filter((x) => x === i).length;
  for (const clave of ['parecido', 'hermanas', 'juntas']) assert.equal(sinEntidad[clave], contar(clave, 0), clave);
  m.ponerEntidad(ejemplo.entidad.revision, ejemplo.entidad.entidad);
  assert.equal(m.relacionesDe(0).entidad, contar('entidad', 0));
});

test('la etiqueta lleva número, disparador, tema, proyecto, importancia y relaciones por clase', () => {
  const m = modeloCargado();
  const i = 3;
  const l = etiqueta.lineas(m, i);
  const textos = l.map((x) => x.texto);
  assert.equal(textos[0], 'Spark #' + m.ids[i]);
  assert.equal(textos[1], m.textos[i][0]);
  assert.equal(textos[2], 'Tema: ' + m.textos[i][1]);
  assert.equal(textos[3], 'Proyecto: ' + m.proyectos[m.proyectoDe[i]].nombre);
  assert.equal(textos[4], 'Importancia: ' + m.importancias[i].toFixed(2).replace('.', ','));
  const n = m.relacionesDe(i);
  assert.equal(textos[5], 'Relaciones: Parecido ' + n.parecido + ' · Hermanas ' + n.hermanas + ' · Recordados juntos ' + n.juntas + ' · Entidad compartida ' + n.entidad);
  assert.equal(l.length, 6);
});

test('la etiqueta no enseña un cero de entidad que no ha llegado, dice «…»', () => {
  const m = modeloCargado(false);
  assert.match(etiqueta.textoDeRelaciones(m, 0), /Entidad compartida …$/);
});

test('un Spark sin proyecto, sin tema y con un disparador larguísimo se escribe entero y acotado', () => {
  const m = crearModelo();
  m.cargar({
    nodos: [[7, 0, 0, 0, 0.5, -1]], textos: [['x'.repeat(500), '']], proyectos: [], relaciones: {},
    caja: [0, 0, 0, 1, 1, 1], revision: 'r'
  });
  const t = etiqueta.lineas(m, 0).map((x) => x.texto);
  assert.equal(t[1].length, etiqueta.MAX_TEXTO + 1);
  assert.ok(t[1].endsWith('…'));
  assert.equal(t[2], 'Tema: —');
  assert.equal(t[3], 'Proyecto: Sin proyecto');
  assert.equal(t[4], 'Importancia: 0,50');
});
