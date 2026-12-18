'use strict';
// Pruebas de modelo.js y estilo.js con la respuesta de ejemplo congelada (formas 7.1 y 7.2).
// Ejecutar: node --test extension/vscode/test/grafoModelo.test.js

const test = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');
const vista = path.join(__dirname, '..', 'src', 'grafo', 'vista');
const { crearModelo, aColumnas } = require(path.join(vista, 'modelo'));
const estilo = require(path.join(vista, 'estilo'));
const { PLENA, MEDIA, TENUE } = require(path.join(vista, 'luces'));
const ejemplo = require('./datos/grafo-ejemplo.json');

test('el ejemplo congelado respeta la forma de 7.1 y 7.2', () => {
  const g = ejemplo.grafo;
  assert.equal(g.textos.length, g.nodos.length);
  assert.ok(g.nodos.every((f, k) => f.length === 5 && (k === 0 || g.nodos[k - 1][0] < f[0])));
  for (const clave of ['parecido', 'hermanas', 'juntas']) {
    assert.ok(g.relaciones[clave].every(([i, j]) => i < j && j < g.nodos.length), clave);
  }
  assert.ok(ejemplo.entidad.entidad.every(([i, j]) => i < j && j < g.nodos.length));
});

test('cargar enciende solo los proyectos que dice el motor y calcula las luces', () => {
  const m = crearModelo();
  m.cargar(ejemplo.grafo);
  assert.equal(m.n, 40);
  assert.deepEqual(m.encendido.proyectos, [true, false, false]);
  for (let i = 0; i < m.n; i++) {
    if (m.proyectoDe[i] === 0) assert.equal(m.niveles[i], PLENA);
    else assert.notEqual(m.niveles[i], PLENA);
  }
  assert.ok(Array.from(m.niveles).includes(MEDIA));
});

test('alternar un proyecto recalcula las luces sin volver a cargar (criterio 27)', () => {
  const m = crearModelo();
  m.cargar(ejemplo.grafo);
  const antes = Array.from(m.niveles);
  m.alternarProyecto(0); // apaga el único encendido: todo pasa a media luz
  assert.ok(Array.from(m.niveles).every((n) => n === MEDIA));
  m.alternarProyecto(1);
  for (let i = 0; i < m.n; i++) if (m.proyectoDe[i] === 1) assert.equal(m.niveles[i], PLENA);
  m.alternarProyecto(1);
  m.alternarProyecto(0);
  assert.deepEqual(Array.from(m.niveles), antes);
});

test('«Sin proyecto» se puede encender', () => {
  const m = crearModelo();
  m.cargar(ejemplo.grafo);
  m.alternarProyecto(-1);
  for (let i = 0; i < m.n; i++) if (m.proyectoDe[i] < 0) assert.equal(m.niveles[i], PLENA);
});

test('la relación por entidad no sube a nivel 2: solo cuentan las tres fuertes', () => {
  const m = crearModelo();
  m.cargar({ ...ejemplo.grafo, relaciones: { parecido: [], hermanas: [], juntas: [] } });
  assert.ok(m.ponerEntidad(ejemplo.grafo.revision, ejemplo.entidad.entidad));
  // Apagar y encender el proyecto fuerza el recálculo con la entidad ya cargada.
  m.alternarProyecto(0);
  m.alternarProyecto(0);
  assert.ok(Array.from(m.niveles).every((n, i) => (m.proyectoDe[i] === 0 ? n === PLENA : n === TENUE)));
});

test('una entidad de otra revisión se ignora', () => {
  const m = crearModelo();
  m.cargar(ejemplo.grafo);
  assert.equal(m.ponerEntidad('otra', [[0, 1, 0.1]]), false);
  assert.equal(m.numLineas('entidad'), null);
  assert.equal(m.ponerEntidad(ejemplo.grafo.revision, ejemplo.entidad.entidad), true);
  assert.equal(m.numLineas('entidad'), ejemplo.entidad.entidad.length);
});

test('cargar de nuevo descarta la entidad de la revisión anterior', () => {
  const m = crearModelo();
  m.cargar(ejemplo.grafo);
  m.ponerEntidad(ejemplo.grafo.revision, ejemplo.entidad.entidad);
  m.cargar(ejemplo.grafo);
  assert.equal(m.numLineas('entidad'), null);
});

test('incidentes devuelve los vecinos de todas las clases cargadas, entidad incluida', () => {
  const m = crearModelo();
  m.cargar(ejemplo.grafo);
  m.ponerEntidad(ejemplo.grafo.revision, ejemplo.entidad.entidad);
  const [i, j] = ejemplo.entidad.entidad[0];
  assert.ok(m.incidentes(i).entidad.includes(j));
  assert.ok(m.incidentes(j).entidad.includes(i));
});

test('aColumnas descarta pares con índices fuera de rango o no enteros', () => {
  const c = aColumnas([[0, 1], [0, 9], [-1, 2], [1.5, 2], [2, 2], [1, 2]], 3);
  assert.equal(c.n, 2);
  assert.deepEqual(Array.from(c.a), [0, 1]);
  assert.deepEqual(Array.from(c.b), [1, 2]);
});

test('un proyecto fuera de rango cuenta como sin proyecto', () => {
  const m = crearModelo();
  m.cargar({ nodos: [[1, 0, 0, 0.5, 7]], textos: [['a', 'b']], proyectos: [], relaciones: {}, caja: [0, 0, 1, 1], revision: 'x' });
  assert.equal(m.proyectoDe[0], -1);
});

test('estilo: radios en el rango, opacidades 1 / 0,6 / 0,25 y leyenda normalizada', () => {
  assert.equal(estilo.radioDeImportancia(0), 2);
  assert.equal(estilo.radioDeImportancia(1), 6);
  assert.equal(estilo.radioDeImportancia(7), 6);
  assert.equal(estilo.radioDeImportancia(-1), 2);
  assert.deepEqual([1, 2, 3].map(estilo.opacidadDeNivel), [0.25, 0.6, 1]);
  assert.deepEqual(estilo.clasesPorDefecto(), { parecido: true, hermanas: true, juntas: true, entidad: false });
  assert.deepEqual(estilo.normalizarClases({ entidad: true, juntas: 'sí', otra: true }),
    { parecido: true, hermanas: true, juntas: true, entidad: true });
  assert.deepEqual(estilo.normalizarClases(undefined), estilo.clasesPorDefecto());
});

test('estilo: el tema manda y, si no define la variable, se usa el respaldo', () => {
  const t = estilo.leerTema({ getPropertyValue: (v) => (v === '--vscode-descriptionForeground' ? ' #123456 ' : '') });
  assert.equal(t.neutro, '#123456');
  assert.equal(t.clases.parecido, '#2fd3ff');
  assert.equal(t.paleta.length, 5);
  assert.equal(estilo.colorDeProyecto(t, 7), t.paleta[2]);
});

// Causa raíz del ajuste visual: líneas y proyectos compartían variables del tema (Hermanas y un
// proyecto verde salían iguales). Las líneas llevan su gama propia y ningún proyecto puede usarla.
test('estilo: ninguna variable de las clases de línea aparece en la paleta de proyectos', () => {
  const vistas = new Set();
  const t = estilo.leerTema({ getPropertyValue: (v) => { vistas.add(v); return ''; } });
  const delasClases = new Set(estilo.CLASES.map((c) => c.variable));
  assert.equal(delasClases.size, estilo.CLASES.length);
  const colores = Object.values(t.clases).concat(t.paleta, [t.neutro]);
  assert.equal(new Set(colores).size, colores.length, 'ningún color de respaldo se repite entre líneas y proyectos');
  const paleta = new Set(); // variables de PALETA = las leídas que no son de clase ni el neutro
  vistas.forEach((v) => { if (!delasClases.has(v) && v !== '--vscode-descriptionForeground' && v !== '--engram-luz-sumada') paleta.add(v); });
  assert.equal(paleta.size, t.paleta.length);
  delasClases.forEach((v) => assert.ok(!paleta.has(v), v + ' está en la paleta'));
});

// La luz que se suma la decide el tema (mapa.css): solo el valor «1» la enciende.
test('estilo: luzSumada sale de --engram-luz-sumada (1 activa; 0 o ausente, no)', () => {
  const con = (valor) => estilo.leerTema({ getPropertyValue: (v) => (v === '--engram-luz-sumada' ? valor : '') }).luzSumada;
  assert.equal(con(' 1 '), true);
  assert.equal(con('0'), false);
  assert.equal(con(''), false);
});
