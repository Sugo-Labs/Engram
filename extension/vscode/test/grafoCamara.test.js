'use strict';
// Pruebas de camara.js: el único dueño de la perspectiva en JS (órbita, encaje, giro automático,
// proyección con profundidad y las reglas de profundidad que el 2D y el toque comparten con la GPU).
// Ejecutar: node --test extension/vscode/test/grafoCamara.test.js

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const camara = require(path.join(__dirname, '..', 'src', 'grafo', 'vista', 'camara'));

const cerca = (a, b, eps = 1e-6) => assert.ok(Math.abs(a - b) < eps, `${a} != ${b}`);

/** Cámara de frente (acimut e inclinación 0) sobre una escena de radio 100 centrada en el origen. */
function deFrente() {
  const c = camara.crear([0, 100, -100], [0, 0, 0], [0, 0, 0], null);
  return Object.assign({}, c, { az: 0, el: 0 });
}

/** Ajuste del crate (`pintor/src/ajustes.rs`) por nombre: la regla de profundidad tiene dos copias a propósito. */
function ajusteDelCrate(nombre) {
  const fuente = fs.readFileSync(path.join(__dirname, '..', 'pintor', 'src', 'ajustes.rs'), 'utf8');
  const m = new RegExp(nombre + ': f32 = ([0-9.]+);').exec(fuente);
  assert.ok(m, 'ajuste ' + nombre + ' no encontrado en ajustes.rs');
  return Number(m[1]);
}

test('crear: centro en la media y radio del percentil 97, sin que un lejano lo estire', () => {
  const n = 200;
  const xs = Array.from({ length: n }, (_, i) => (i % 20) - 10);
  const ys = Array.from({ length: n }, (_, i) => Math.floor(i / 20) - 5);
  const zs = new Array(n).fill(0);
  xs[0] = 5000; // un nodo lejanísimo
  const c = camara.crear(xs, ys, zs, null);
  assert.ok(c.radio < 40, 'el radio no sigue al lejano: ' + c.radio);
  assert.ok(c.radio > 8);
  assert.equal(c.meta, null);
  assert.deepEqual(c.objetivo, c.centro);
});

test('crear: sin nodos usa la caja y con un solo nodo no da radio nulo', () => {
  const vacia = camara.crear([], [], [], [0, 0, 0, 200, 40, 40]);
  assert.deepEqual(vacia.centro, [100, 20, 20]);
  cerca(vacia.radio, Math.hypot(200, 40, 40) / 2);
  const uno = camara.crear([3], [4], [5], null);
  assert.ok(uno.radio > 0 && Number.isFinite(uno.dist));
  assert.deepEqual(uno.centro, [3, 4, 5]);
  const sinNada = camara.crear([], [], [], null);
  assert.ok(sinNada.radio > 0 && Number.isFinite(sinNada.dist));
});

test('el objetivo se proyecta al centro del lienzo, a la distancia de la órbita', () => {
  const c = deFrente();
  const p = camara.proyeccion(c, 800, 600);
  const [x, y, w] = camara.proyectar(p, c.objetivo[0], c.objetivo[1], c.objetivo[2]);
  cerca(x, 400, 1e-3);
  cerca(y, 300, 1e-3);
  cerca(w, c.dist, 1e-3);
});

test('la derecha del mapa sale a la derecha y arriba (Y) sale arriba; lo cercano se aleja del centro', () => {
  const c = deFrente();
  const p = camara.proyeccion(c, 800, 600);
  const der = camara.proyectar(p, 10, 0, 0);
  const arr = camara.proyectar(p, 0, 10, 0);
  assert.ok(der[0] > 400 && Math.abs(der[1] - 300) < 1e-3);
  assert.ok(arr[1] < 300 && Math.abs(arr[0] - 400) < 1e-3);
  // Perspectiva: el mismo desplazamiento lateral, más cerca de la cámara, se ve más lejos del centro.
  const delante = camara.proyectar(p, 10, 0, 50);
  const detras = camara.proyectar(p, 10, 0, -50);
  assert.ok(delante[0] - 400 > der[0] - 400 && der[0] - 400 > detras[0] - 400);
  assert.ok(delante[2] < der[2] && der[2] < detras[2]);
});

test('un punto detrás de la cámara no se proyecta (w por debajo del mínimo)', () => {
  const c = deFrente();
  const p = camara.proyeccion(c, 800, 600);
  const [, , w] = camara.proyectar(p, 0, 0, c.dist + 10);
  assert.ok(w < camara.PROF_W_MIN);
});

test('proyectar reutiliza el arreglo de salida', () => {
  const p = camara.proyeccion(deFrente(), 800, 600);
  const s = [9, 9, 9];
  assert.equal(camara.proyectar(p, 1, 2, 3, s), s);
});

test('girar: el acimut sigue al arrastre, la inclinación se acota y un encaje en curso se interrumpe', () => {
  let c = camara.encajar(deFrente(), 1);
  assert.ok(camara.enMovimiento(c));
  c = camara.girar(c, 100, 0);
  assert.ok(c.az < 0 && !camara.enMovimiento(c));
  c = camara.girar(c, 0, 1e6);
  cerca(c.el, camara.EL_MAX);
  c = camara.girar(c, 0, -1e7);
  cerca(c.el, -camara.EL_MAX);
});

test('acercar: la rueda cambia la distancia de forma exponencial y entre los límites', () => {
  const c = deFrente();
  const lejos = camara.acercar(c, 100);
  const cerca2 = camara.acercar(c, -100);
  assert.ok(lejos.dist > c.dist && cerca2.dist < c.dist);
  cerca(lejos.dist / c.dist, c.dist / cerca2.dist, 1e-9);
  assert.equal(camara.acercar(c, 1e9).dist, c.radio * 8);
  assert.equal(camara.acercar(c, -1e9).dist, c.radio * 0.12);
});

test('desplazar: la escena sigue al arrastre píxel a píxel en el plano de la pantalla', () => {
  const c = deFrente();
  const antes = camara.proyectar(camara.proyeccion(c, 800, 600), 0, 0, 0);
  const d = camara.desplazar(c, 30, -20, 600);
  const despues = camara.proyectar(camara.proyeccion(d, 800, 600), 0, 0, 0);
  cerca(despues[0] - antes[0], 30, 1e-3);
  cerca(despues[1] - antes[1], -20, 1e-3);
  assert.equal(d.dist, c.dist, 'no cambia la distancia');
});

// El radio ya lleva un margen sobre el percentil 97 de los nodos (1,08), así que los nodos caen hacia el 93 % del radio.
test('encuadrarYa: los nodos (hasta el 90 % del radio) caben en lienzos anchos, cuadrados y altos', () => {
  for (const [ancho, alto] of [[1600, 600], [800, 800], [400, 900]]) {
    const c = camara.encuadrarYa(deFrente(), ancho / alto);
    const p = camara.proyeccion(c, ancho, alto);
    for (const [x, y, z] of [[90, 0, 0], [-90, 0, 0], [0, 90, 0], [0, -90, 0]]) {
      const [px, py] = camara.proyectar(p, x, y, z);
      assert.ok(px >= 0 && px <= ancho && py >= 0 && py <= alto, `${ancho}x${alto}: ${px},${py}`);
    }
  }
});

test('encajar anima hasta llegar y da lo mismo que encuadrarYa, sin depender de los fotogramas por segundo', () => {
  const base = Object.assign(deFrente(), { dist: 5000, objetivo: [300, -200, 50] });
  const meta = camara.encuadrarYa(base, 1.5);
  for (const dt of [1 / 60, 1 / 15]) {
    let c = camara.encajar(base, 1.5);
    let t = 0;
    while (camara.enMovimiento(c) && t < 10) { c = camara.paso(c, dt); t += dt; }
    assert.ok(!camara.enMovimiento(c), 'llega');
    assert.ok(Math.abs(c.dist - meta.dist) < meta.dist * 0.01);
    assert.ok(t < 3, 'en un par de segundos: ' + t);
  }
  assert.equal(camara.paso(base, 0.1), base, 'sin encaje en curso no hay cambio');
});

test('el giro automático espera al retardo y después gira despacio', () => {
  const c = deFrente();
  assert.equal(camara.girarAuto(c, 0.1, camara.RETARDO_GIRO_AUTO_MS - 1), c);
  const g = camara.girarAuto(c, 1, camara.RETARDO_GIRO_AUTO_MS);
  assert.ok(g.az > c.az && g.az - c.az < 0.5, 'lento: ' + (g.az - c.az) + ' rad por segundo');
  assert.equal(g.el, c.el);
});

test('mismo estado, misma proyección (criterio 39)', () => {
  const a = camara.proyeccion(Object.assign(deFrente(), { az: 1.1, el: 0.4 }), 640, 480);
  const b = camara.proyeccion(Object.assign(deFrente(), { az: 1.1, el: 0.4 }), 640, 480);
  assert.deepEqual(Array.from(a.m), Array.from(b.m));
});

test('las reglas de profundidad son las del crate (dos copias a propósito) y se comportan', () => {
  assert.equal(camara.PROF_W_MIN, ajusteDelCrate('PROF_W_MIN'));
  assert.equal(camara.PROF_ESC_MIN, ajusteDelCrate('PROF_ESC_MIN'));
  assert.equal(camara.PROF_ESC_MAX, ajusteDelCrate('PROF_ESC_MAX'));
  assert.equal(camara.ATENUACION_MAX, ajusteDelCrate('PROF_ATEN_CERCA'));
  assert.equal(camara.PROF_ATEN_LEJOS, ajusteDelCrate('PROF_ATEN_LEJOS'));
  const p = { dist: 1000, radio: 100 };
  cerca(camara.escalaDeProfundidad(p, 1000), 1);
  assert.ok(camara.escalaDeProfundidad(p, 800) > 1 && camara.escalaDeProfundidad(p, 1200) < 1);
  assert.equal(camara.escalaDeProfundidad(p, 1), camara.PROF_ESC_MAX);
  assert.equal(camara.escalaDeProfundidad(p, 1e9), camara.PROF_ESC_MIN);
  cerca(camara.atenuacion(p, 900), camara.ATENUACION_MAX);
  cerca(camara.atenuacion(p, 1100), camara.PROF_ATEN_LEJOS);
  assert.ok(camara.atenuacion(p, 1000) < camara.atenuacion(p, 950) && camara.atenuacion(p, 1000) > camara.atenuacion(p, 1050));
  assert.equal(camara.profundidad(p, 0), 0);
  assert.equal(camara.profundidad(p, 5000), 1);
});
