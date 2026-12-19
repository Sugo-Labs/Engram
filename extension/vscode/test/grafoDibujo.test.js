'use strict';
// Pruebas del pintor 2D de respaldo con la cámara en 3D (dibujo.js): pinta la proyección que le da
// camara.js, con tamaño y opacidad por distancia, y no pinta lo que queda detrás de la cámara.
// Ejecutar: node --test extension/vscode/test/grafoDibujo.test.js

const test = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');
const vista = path.join(__dirname, '..', 'src', 'grafo', 'vista');

/** Path2D que anota los círculos (x, y, r) y los segmentos que se le añaden. */
global.Path2D = class {
  constructor() { this.arcos = []; this.segmentos = []; this.ultimo = null; }
  moveTo(x, y) { this.ultimo = [x, y]; }
  lineTo(x, y) { this.segmentos.push([this.ultimo[0], this.ultimo[1], x, y]); }
  arc(x, y, r) { this.arcos.push({ x, y, r }); }
};
global.document = { createElement: () => ({ width: 0, height: 0, getContext: () => ({ createRadialGradient: () => ({ addColorStop() {} }), fillRect() {}, set fillStyle(v) {}, set globalCompositeOperation(v) {} }) }) };

const dibujo = require(path.join(vista, 'dibujo'));
const camara = require(path.join(vista, 'camara'));
const estilo = require(path.join(vista, 'estilo'));
const { crearModelo } = require(path.join(vista, 'modelo'));

const TEMA = estilo.leerTema({ getPropertyValue: (v) => (v === '--engram-luz-sumada' ? '0' : '') });

/** Contexto falso: anota los rellenos y trazos con la opacidad que llevaban. */
function ctxFalso() {
  const reg = [];
  const ctx = {
    globalAlpha: 1, globalCompositeOperation: 'source-over', strokeStyle: '', fillStyle: '', lineWidth: 1, reg,
    setTransform() {}, clearRect() {}, beginPath() {}, arc() {}, drawImage() {}, moveTo() {}, lineTo() {},
    stroke(p) { if (p) reg.push({ tipo: 'linea', alfa: ctx.globalAlpha, trazo: p }); },
    fill(p) { reg.push({ tipo: 'punto', alfa: ctx.globalAlpha, trazo: p }); }
  };
  return ctx;
}

/** Tres nodos en fila hacia la cámara (la de frente mira a -Z): delante, en el centro y detrás. */
function modeloEnFila(zs) {
  const m = crearModelo();
  m.cargar({
    nodos: zs.map((z, i) => [i + 1, 0, 0, z, 0.5, -1]), textos: zs.map(() => ['t', 'x']), proyectos: [],
    relaciones: { parecido: zs.length > 1 ? [[0, 1, 0.9]] : [] }, caja: [0, 0, 0, 1, 1, 1], revision: 'r'
  });
  return m;
}

function fotograma(m, extra) {
  const c = Object.assign(camara.crear([0, 0, 0], [0, 0, 0], [-100, 0, 100], null), { az: 0, el: 0 });
  return Object.assign({
    ancho: 800, alto: 600, dpr: 1, modelo: m, proy: camara.proyeccion(c, 800, 600), camara: c,
    clases: estilo.clasesPorDefecto(), hover: -1, tema: TEMA
  }, extra);
}

const arcos = (ctx) => ctx.reg.filter((r) => r.tipo === 'punto').flatMap((r) => r.trazo.arcos.map((a) => Object.assign({ alfa: r.alfa }, a)));

test('lo cercano se pinta más grande que lo lejano', () => {
  const m = modeloEnFila([60]);
  const m2 = modeloEnFila([-60]);
  const a = ctxFalso();
  const b = ctxFalso();
  dibujo.dibujar(a, fotograma(m));
  dibujo.dibujar(b, fotograma(m2));
  assert.ok(arcos(a)[0].r > arcos(b)[0].r, 'delante ' + arcos(a)[0].r + ' > detrás ' + arcos(b)[0].r);
  assert.ok(arcos(a)[0].r > 0);
});

test('lo lejano sale más tenue que lo cercano', () => {
  const ctx = ctxFalso();
  dibujo.dibujar(ctx, fotograma(modeloEnFila([100, -100])));
  const [cerca, lejos] = arcos(ctx).sort((x, y) => y.r - x.r);
  assert.ok(cerca.alfa > lejos.alfa, `${cerca.alfa} > ${lejos.alfa}`);
  assert.ok(cerca.alfa <= 1 && lejos.alfa > 0);
});

test('lo que queda detrás de la cámara no se pinta, ni sus líneas', () => {
  const m = modeloEnFila([0, 5000]); // el segundo está tras la cámara (la órbita llega a unos cientos)
  const ctx = ctxFalso();
  dibujo.dibujar(ctx, fotograma(m));
  assert.equal(arcos(ctx).length, 1, 'solo el nodo visible');
  assert.equal(ctx.reg.filter((r) => r.tipo === 'linea').length, 0, 'la línea con un extremo detrás no se pinta');
});

test('las líneas de dos nodos visibles se pintan con la posición proyectada de sus extremos', () => {
  const m = modeloEnFila([0, 0]);
  const f = fotograma(m);
  const ctx = ctxFalso();
  dibujo.dibujar(ctx, f);
  const lineas = ctx.reg.filter((r) => r.tipo === 'linea').flatMap((r) => r.trazo.segmentos);
  assert.equal(lineas.length, 1);
  const [x, y] = camara.proyectar(f.proy, 0, 0, 0);
  assert.ok(Math.abs(lineas[0][0] - x) < 1e-3 && Math.abs(lineas[0][1] - y) < 1e-3);
});

test('mismo mapa y misma cámara, mismo dibujo (criterio 39)', () => {
  const m = modeloEnFila([40, -20, 10]);
  const f = fotograma(m);
  const a = ctxFalso();
  const b = ctxFalso();
  dibujo.dibujar(a, f);
  dibujo.dibujar(b, f);
  assert.deepEqual(arcos(a), arcos(b));
});

test('el mapa vacío no falla', () => {
  assert.doesNotThrow(() => dibujo.dibujar(ctxFalso(), fotograma(crearModelo())));
});
