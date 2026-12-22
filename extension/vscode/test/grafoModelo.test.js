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
  assert.ok(g.nodos.every((f, k) => f.length === 6 && (k === 0 || g.nodos[k - 1][0] < f[0])));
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
  m.cargar({ nodos: [[1, 0, 0, 0, 0.5, 7]], textos: [['a', 'b']], proyectos: [], relaciones: {}, caja: [0, 0, 0, 1, 1, 1], revision: 'x' });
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

// Causa raíz: con tres proyectos encendidos coincidían el naranja y el amarillo (el amarillo del tema
// oscuro es un ámbar casi igual). Orden nuevo: el amarillo va el último y sale de una variable propia
// del mapa (mapa.css, por tipo de tema), no de --vscode-charts-yellow.
test('estilo: orden de la paleta (naranja, verde, rojo, magenta, amarillo) y amarillo propio del mapa', () => {
  const pedidas = [];
  const t = estilo.leerTema({ getPropertyValue: (v) => { pedidas.push(v); return ''; } });
  assert.deepEqual(t.paleta, ['#d18616', '#89d185', '#f14c4c', '#bc3fbc', '#f2e05a']);
  assert.ok(pedidas.includes('--engram-amarillo-mapa'));
  assert.ok(!pedidas.includes('--vscode-charts-yellow'), 'ya no depende del amarillo del tema de VS Code');
  const orden = pedidas.filter((v) => /charts-(orange|green|red)|ansiMagenta|amarillo-mapa/.test(v));
  assert.deepEqual(orden, ['--vscode-charts-orange', '--vscode-charts-green', '--vscode-charts-red',
    '--vscode-terminal-ansiMagenta', '--engram-amarillo-mapa']);
});

test('mapa.css define el amarillo del mapa en los cuatro tipos de tema y el oscuro coincide con el respaldo', () => {
  const css = require('node:fs').readFileSync(path.join(vista, 'mapa.css'), 'utf8');
  const t = estilo.leerTema({ getPropertyValue: () => '' });
  const valores = {};
  for (const tipo of ['vscode-dark', 'vscode-light', 'vscode-high-contrast', 'vscode-high-contrast-light']) {
    const bloque = new RegExp('body\\.' + tipo + '(?:, body\\.engram-oscuro)? \\{([^}]*)\\}').exec(css);
    assert.ok(bloque, tipo);
    const m = /--engram-amarillo-mapa: (#[0-9a-f]{6});/.exec(bloque[1]);
    assert.ok(m, tipo + ' define el amarillo');
    valores[tipo] = m[1];
  }
  assert.equal(valores['vscode-dark'], t.paleta[4], 'el oscuro es el respaldo de estilo.js');
  // En los temas claros tampoco puede parecerse al naranja: distinto matiz (más verdoso) que #d18616 (~37 grados).
  for (const tipo of ['vscode-light', 'vscode-high-contrast-light']) {
    const [r, g, b] = estilo.aRgb(valores[tipo]);
    const max = Math.max(r, g, b), min = Math.min(r, g, b);
    const matiz = 60 * ((g - b) / (max - min)) + (r === max ? 0 : 0);
    assert.ok(matiz >= 50 && matiz <= 70, tipo + ' amarillo limón (matiz ' + matiz.toFixed(0) + ')');
    assert.ok(0.2126 * r + 0.7152 * g + 0.0722 * b < 0.7, tipo + ' se lee sobre fondo claro');
  }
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
  // Las --engram-fondo-gpu y --engram-tejido-gpu son del pintor GPU (ni líneas ni proyectos).
  // El amarillo del mapa (--engram-amarillo-mapa) SÍ es de la paleta aunque sea una variable propia.
  const delGpu = ['--engram-fondo-gpu', '--engram-tejido-gpu', '--engram-luz-sumada'];
  vistas.forEach((v) => { if (!delasClases.has(v) && v !== '--vscode-descriptionForeground' && !delGpu.includes(v)) paleta.add(v); });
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

// El pintor GPU normaliza el peso dentro de su clase y rechaza los no finitos; el motor manda las
// hermanas SIN peso. La regla «sin peso vale 1» vive en el modelo (una sola vez).
test('aColumnas conserva el peso y vale 1 cuando falta o no es un número finito', () => {
  const c = aColumnas([[0, 1, 0.25], [1, 2], [0, 2, NaN], [0, 1, Infinity], [0, 1, 0]], 3);
  assert.deepEqual(Array.from(c.p), [0.25, 1, 1, 1, 0]);
  assert.ok(c.p instanceof Float32Array);
  assert.equal(c.p.length, c.n);
});

test('las hermanas del motor (sin peso) llegan al modelo con peso 1 y la entidad conserva el suyo', () => {
  const m = crearModelo();
  m.cargar(ejemplo.grafo);
  assert.ok(m.relaciones.hermanas.n > 0 && Array.from(m.relaciones.hermanas.p).every((p) => p === 1));
  assert.ok(m.ponerEntidad(ejemplo.entidad.revision, ejemplo.entidad.entidad));
  assert.equal(m.relaciones.entidad.p.length, m.relaciones.entidad.n);
});

test('el modelo guarda la importancia en 0..1 para el pintor GPU, además del radio del 2D', () => {
  const m = crearModelo();
  m.cargar({ nodos: [[1, 0, 0, 0, 0.5, -1], [2, 1, 1, 1, 7, -1], [3, 2, 2, 2, -3, -1]], textos: [[], [], []], proyectos: [], relaciones: {}, caja: [0, 0, 0, 2, 2, 2], revision: 'r' });
  assert.deepEqual(Array.from(m.importancias), [0.5, 1, 0]);
  assert.deepEqual(Array.from(m.radios), [4, 6, 2]);
});

test('estilo.aRgb entiende hex corto y largo, con alfa, y rgb()/rgba(); lo demás es null', () => {
  const cerca = (a, b) => a.every((v, i) => Math.abs(v - b[i]) < 1e-9);
  assert.ok(cerca(estilo.aRgb('#667094'), [0x66 / 255, 0x70 / 255, 0x94 / 255]));
  assert.ok(cerca(estilo.aRgb('#FFF'), [1, 1, 1]));
  assert.ok(cerca(estilo.aRgb('#00000080'), [0, 0, 0]));
  assert.ok(cerca(estilo.aRgb('rgba(204, 204, 204, 0.7)'), [0.8, 0.8, 0.8]));
  assert.ok(cerca(estilo.aRgb('rgb(0 51 255)'), [0, 0.2, 1]));
  assert.equal(estilo.aRgb('red'), null);
  assert.equal(estilo.aRgb('rgb(300, 0, 0)'), null);
  assert.equal(estilo.aRgb(''), null);
});

test('un valor del tema que no es un color se sustituye por el respaldo (no llega ilegible a la GPU)', () => {
  const t = estilo.leerTema({ getPropertyValue: (v) => (v === '--vscode-descriptionForeground' ? 'var(--x)' : '') });
  assert.equal(t.neutro, '#9d9d9d');
});

test('coloresGpu: 4 colores de clase en el orden de CLASES, fondo, neutro y nodo = tejido + paleta (0..1)', () => {
  const t = estilo.leerTema({ getPropertyValue: () => '' });
  const g = estilo.coloresGpu(t);
  assert.equal(g.clases.length, 12);
  assert.equal(g.fondo.length, 3);
  assert.equal(g.neutro.length, 3);
  assert.equal(g.nodo.length, 3 * (1 + estilo.NUM_COLORES_PROYECTO));
  assert.deepEqual(g.clases.slice(0, 3), estilo.aRgb(t.clases.parecido));
  assert.deepEqual(g.nodo.slice(0, 3), estilo.aRgb(t.tejidoGpu), 'el índice 0 es el neutro del tejido');
  assert.deepEqual(g.nodo.slice(3, 6), estilo.aRgb(t.paleta[0]), 'el 1 es el primer color de la paleta');
  assert.ok(g.clases.concat(g.fondo, g.neutro, g.nodo).every((x) => x >= 0 && x <= 1));
});

// Dueño único de los colores para los dos pintores: los del GPU que no salen de VS Code (fondo y
// tejido) viven en mapa.css, por tipo de tema, con el mismo valor que el respaldo de estilo.js.
test('mapa.css define fondo y tejido del pintor GPU en los cuatro tipos de tema, con los valores aprobados', () => {
  const css = require('node:fs').readFileSync(path.join(vista, 'mapa.css'), 'utf8');
  const t = estilo.leerTema({ getPropertyValue: () => '' });
  // La regla oscura comparte selector con la clase neutra del Panel local (engram-oscuro): una sola regla.
  for (const tipo of ['vscode-dark', 'vscode-light', 'vscode-high-contrast', 'vscode-high-contrast-light']) {
    const bloque = new RegExp('body\\.' + tipo + '(?:, body\\.engram-oscuro)? \\{([^}]*)\\}').exec(css);
    assert.ok(bloque, tipo);
    assert.ok(bloque[1].includes('--engram-fondo-gpu: ' + t.fondoGpu), tipo + ' fondo');
    assert.ok(bloque[1].includes('--engram-tejido-gpu: ' + t.tejidoGpu), tipo + ' tejido');
  }
  assert.equal(t.fondoGpu, '#090a11');
  const tejido = estilo.aRgb(t.tejidoGpu);
  [0.40, 0.44, 0.58].forEach((v, i) => assert.ok(Math.abs(tejido[i] - v) < 0.005, 'tejido ' + i));
});
