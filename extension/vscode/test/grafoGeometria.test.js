'use strict';
// Pruebas de geometria.js: «qué nodo hay bajo el cursor» sobre las posiciones proyectadas por la
// cámara (criterio 49). La perspectiva en sí se prueba en grafoCamara.test.js.
// Ejecutar: node --test extension/vscode/test/grafoGeometria.test.js

const test = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');
const vista = path.join(__dirname, '..', 'src', 'grafo', 'vista');
const geo = require(path.join(vista, 'geometria'));
const camara = require(path.join(vista, 'camara'));

/** Radio visible como lo da el pintor activo: el mismo para todos, por la escala de tamaño por distancia. */
const visibles = (radios) => ({ de: (i, esc) => radios[i] * esc });

/** Cámara de frente sobre una escena de radio 100; devuelve proyección y estado. */
function escena(az = 0, el = 0, ancho = 800, alto = 600) {
  const c = Object.assign(camara.crear([0, 100, -100], [0, 0, 0], [0, 0, 0], null), { az, el });
  return { c, p: camara.proyeccion(c, ancho, alto) };
}

test('nodoBajo encuentra el nodo señalado y -1 donde no hay ninguno', () => {
  const { p } = escena();
  const xs = [0, 40], ys = [0, 0], zs = [0, 0];
  const [x0, y0] = camara.proyectar(p, 0, 0, 0);
  const [x1, y1] = camara.proyectar(p, 40, 0, 0);
  const radios = visibles([5, 5]);
  assert.equal(geo.nodoBajo(p, xs, ys, zs, radios, x0, y0), 0);
  assert.equal(geo.nodoBajo(p, xs, ys, zs, radios, x1 + 2, y1 - 2), 1);
  assert.equal(geo.nodoBajo(p, xs, ys, zs, radios, 5, 5), -1);
  assert.equal(geo.nodoBajo(p, [], [], [], radios, 10, 10), -1, 'sin nodos');
});

test('con dos superpuestos gana el más cercano a la cámara, también si va después en la lista', () => {
  const { p } = escena();
  // Los dos caen en el mismo píxel; la cámara de frente mira hacia -Z desde +Z: z mayor = más cerca.
  const [px, py] = camara.proyectar(p, 0, 0, 0);
  const radios = visibles([5, 5, 5]);
  assert.equal(geo.nodoBajo(p, [0, 0], [0, 0], [-30, 30], radios, px, py), 1);
  assert.equal(geo.nodoBajo(p, [0, 0], [0, 0], [30, -30], radios, px, py), 0);
  // Visto desde el otro lado (acimut media vuelta) el orden se invierte.
  const atras = escena(Math.PI);
  const [qx, qy] = camara.proyectar(atras.p, 0, 0, 0);
  assert.equal(geo.nodoBajo(atras.p, [0, 0], [0, 0], [-30, 30], radios, qx, qy), 0);
});

test('un nodo lejano mide menos en pantalla: el mismo toque acierta al cercano y no al lejano', () => {
  const { p } = escena();
  const radios = visibles([10, 10]);
  // Dos nodos a la misma altura y a ambos lados, uno delante (z 80) y otro detrás (z -80).
  const xs = [-60, 60], ys = [0, 0], zs = [80, -80];
  const delante = camara.proyectar(p, xs[0], ys[0], zs[0]);
  const detras = camara.proyectar(p, xs[1], ys[1], zs[1]);
  const rDelante = 10 * camara.escalaDeProfundidad(p, delante[2]);
  const rDetras = 10 * camara.escalaDeProfundidad(p, detras[2]);
  assert.ok(rDelante > rDetras, 'el cercano se ve más grande');
  const entre = (rDelante + rDetras) / 2;
  assert.equal(geo.nodoBajo(p, xs, ys, zs, radios, delante[0] + entre, delante[1], 0), 0, 'el cercano sí');
  assert.equal(geo.nodoBajo(p, xs, ys, zs, radios, detras[0] + entre, detras[1], 0), -1, 'el lejano no llega');
});

test('lo que queda detrás de la cámara no se puede señalar', () => {
  const { c, p } = escena();
  const radios = visibles([1000]);
  assert.equal(geo.nodoBajo(p, [0], [0], [c.dist + 50], radios, 400, 300), -1);
});

test('nodoBajo usa el radio visible que le da el pintor: el mismo toque acierta con uno y falla con otro', () => {
  const { p } = escena();
  const [x, y] = camara.proyectar(p, 0, 0, 0);
  assert.equal(geo.nodoBajo(p, [0], [0], [0], visibles([4]), x + 8, y, 0), -1);
  assert.equal(geo.nodoBajo(p, [0], [0], [0], visibles([12]), x + 8, y, 0), 0);
});

test('la holgura da tolerancia a los puntos pequeños y por defecto vale 3 px', () => {
  const { p } = escena();
  const [x, y] = camara.proyectar(p, 0, 0, 0);
  const r = visibles([2]);
  const esc = camara.escalaDeProfundidad(p, camara.proyectar(p, 0, 0, 0)[2]);
  assert.equal(geo.nodoBajo(p, [0], [0], [0], r, x + 2 * esc + 2.5, y), 0);
  assert.equal(geo.nodoBajo(p, [0], [0], [0], r, x + 2 * esc + 3.5, y), -1);
});

// Criterio 49: desde cualquier ángulo, señalar el centro de un nodo da ese nodo o uno que se ve
// ENCIMA (más cercano a la cámara y con el cursor dentro de su cuerpo); nunca uno de detrás ni uno
// que no contiene el cursor.
test('desde cualquier ángulo acierta con lo que se ve bajo el cursor (criterio 49)', () => {
  let a = 12345;
  const azar = () => { a = (Math.imul(a, 1664525) + 1013904223) >>> 0; return a / 4294967296; };
  const n = 150;
  const xs = [], ys = [], zs = [];
  for (let i = 0; i < n; i++) { xs.push((azar() - 0.5) * 200); ys.push((azar() - 0.5) * 200); zs.push((azar() - 0.5) * 200); }
  const radios = visibles(new Array(n).fill(6));
  const holgura = 3;
  const s = [0, 0, 0];
  for (const [az, el] of [[0, 0], [0.6, 0.35], [2.3, -0.15], [4, 1.2], [5.5, -1.1]]) {
    const { p } = escena(az, el);
    for (let i = 0; i < n; i++) {
      camara.proyectar(p, xs[i], ys[i], zs[i], s);
      if (s[2] < camara.PROF_W_MIN) continue;
      const [px, py, wi] = s.slice();
      const j = geo.nodoBajo(p, xs, ys, zs, radios, px, py, holgura);
      assert.ok(j >= 0, `ángulo ${az},${el}: el centro del nodo ${i} no señala nada`);
      const [qx, qy, wj] = camara.proyectar(p, xs[j], ys[j], zs[j]);
      assert.ok(wj <= wi + 1e-9, 'el elegido está al menos tan cerca como el señalado');
      const rj = 6 * camara.escalaDeProfundidad(p, wj) + holgura;
      assert.ok(Math.hypot(qx - px, qy - py) <= rj + 1e-9, 'el cursor está dentro del cuerpo elegido');
    }
  }
});
