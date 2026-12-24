'use strict';
// Pruebas de mapa.js sin navegador: qué enseña la vista según lo que le manda el anfitrión. La
// leyenda y el modelo son los de verdad; pintor, cámara e interacción, dobles.
// Ejecutar: node --test extension/vscode/test/*.test.js

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const VISTA = path.join(__dirname, '..', 'src', 'grafo', 'vista');
const ejemplo = require('./datos/grafo-ejemplo.json');

function elemento() {
  return {
    children: [], style: {}, hidden: false, className: '', oyentes: {}, _texto: '',
    get textContent() { return this._texto + this.children.map((h) => h.textContent).join(' '); },
    set textContent(v) { this._texto = String(v); this.children = []; },
    appendChild(h) { this.children.push(h); return h; },
    addEventListener(tipo, f) { this.oyentes[tipo] = f; },
    pulsar() { this.oyentes.click(); },
    setAttribute() {},
    getBoundingClientRect: () => ({ width: 0, height: 0 })
  };
}

/** Monta el mapa; devuelve el panel lateral y por dónde le habla el anfitrión. */
function montar() {
  const contenedor = elemento();
  const nada = () => {};
  class Observador { observe() {} }
  const g = {
    document: { createElement: elemento, documentElement: elemento(), body: elemento() },
    getComputedStyle: () => ({ getPropertyValue: () => '' }),
    MutationObserver: Observador,
    ResizeObserver: Observador,
    GrafoVista: {
      camara: { crear: () => ({}) },
      geometria: {},
      etiqueta: {},
      interaccion: { conectar: nada },
      pintor: { crear: () => ({ tamano: nada, datos: nada, luces: nada, pedirRepintado: nada }) }
    }
  };
  g.self = g;
  vm.createContext(g);
  for (const f of ['estilo.js', 'paleta.js', 'luces.js', 'modelo.js', 'leyenda.js', 'mapa.js']) {
    vm.runInContext(fs.readFileSync(path.join(VISTA, f), 'utf8'), g, { filename: f });
  }
  let llega;
  g.GrafoVista.mapa.crear(contenedor, { enviar: nada, escuchar: (f) => { llega = f; } });
  const lateral = contenedor.children[0].children[1].children[1];
  assert.equal(lateral.className, 'gv-lateral');
  return { lateral, llega };
}

const ERROR = { type: 'error', mensaje: 'Este enlace ya se ha usado o ha caducado.' };

test('un error sin datos esconde la leyenda, que si no diría «cargando…» para siempre', () => {
  const t = montar();
  assert.match(t.lateral.textContent, /cargando…/);
  t.llega({ type: 'cargando' });
  t.llega(ERROR);
  assert.equal(t.lateral.hidden, true);
  // El reintento que sí trae datos la devuelve.
  t.llega({ type: 'datos', datos: ejemplo.grafo });
  assert.equal(t.lateral.hidden, false);
});

test('si las relaciones por entidad no van a llegar, la leyenda deja de decir «cargando…»', () => {
  const t = montar();
  t.llega({ type: 'datos', datos: ejemplo.grafo });
  assert.match(t.lateral.textContent, /cargando…/);
  t.llega({ type: 'sinEntidad', revision: 'otra' });
  assert.match(t.lateral.textContent, /cargando…/);
  t.llega({ type: 'sinEntidad', revision: ejemplo.grafo.revision });
  assert.doesNotMatch(t.lateral.textContent, /cargando…/);
  assert.match(t.lateral.textContent, /no disponible/);
  // Una recarga vuelve a esperarlas.
  t.llega({ type: 'datos', datos: ejemplo.grafo });
  assert.match(t.lateral.textContent, /cargando…/);
});

test('un error con datos ya cargados deja la leyenda', () => {
  const t = montar();
  t.llega({ type: 'datos', datos: ejemplo.grafo });
  t.llega(ERROR);
  assert.equal(t.lateral.hidden, false);
});

/** Datos con `n` proyectos, de mayor a menor, y los `encendidos` dados. */
function conProyectos(n, encendidos) {
  const proyectos = Array.from({ length: n }, (_, i) => ({ nombre: 'P' + (i + 1), n: n - i, encendido: encendidos.includes(i + 1) }));
  return { type: 'datos', datos: Object.assign({}, ejemplo.grafo, { proyectos }) };
}

/** La lista de proyectos tal como se ve: sus filas (sin «Sin proyecto», que sale siempre) y su botón. */
function lista(t) {
  const [, , cabecera, proyectos] = t.lateral.children;
  const filas = proyectos.children.map((f) => ({ nombre: f.children[1].textContent, pulsar: () => f.pulsar() }));
  assert.equal(filas.pop().nombre, 'Sin proyecto');
  return { nombres: filas.map((f) => f.nombre).join(' '), fila: (n) => filas.find((f) => f.nombre === n), boton: cabecera.children[1] };
}

test('la lista de proyectos empieza resumida: los encendidos y, hasta seis, los más grandes', () => {
  const t = montar();
  t.llega(conProyectos(64, [2, 40]));
  assert.equal(lista(t).nombres, 'P1 P2 P3 P4 P5 P40');
  assert.equal(lista(t).boton.hidden, false);
  assert.equal(lista(t).boton.textContent, 'Ver los 64');

  lista(t).boton.pulsar();
  assert.equal(lista(t).nombres.split(' ').length, 64);
  assert.equal(lista(t).boton.textContent, 'Ver menos');

  // Lo que se enciende en la lista entera sigue a la vista al resumirla.
  lista(t).fila('P50').pulsar();
  lista(t).boton.pulsar();
  assert.equal(lista(t).nombres, 'P1 P2 P3 P4 P40 P50');
});

test('todos los encendidos salen en el resumen, aunque sean más de seis', () => {
  const t = montar();
  t.llega(conProyectos(64, [1, 3, 5, 7, 9, 11, 13, 15]));
  assert.equal(lista(t).nombres, 'P1 P3 P5 P7 P9 P11 P13 P15');
});

test('apagar un proyecto no lo quita del resumen; unos datos nuevos lo rehacen', () => {
  const t = montar();
  t.llega(conProyectos(64, [40]));
  lista(t).fila('P40').pulsar();
  assert.equal(lista(t).nombres, 'P1 P2 P3 P4 P5 P40');
  t.llega(conProyectos(64, []));
  assert.equal(lista(t).nombres, 'P1 P2 P3 P4 P5 P6');
});

test('con pocos proyectos salen todos y no hay botón', () => {
  for (const n of [0, 6, 7]) {
    const t = montar();
    t.llega(conProyectos(n, []));
    assert.equal(lista(t).nombres.split(' ').filter(Boolean).length, n);
    assert.equal(lista(t).boton.hidden, true, String(n));
  }
  const t = montar();
  t.llega(conProyectos(8, []));
  assert.equal(lista(t).boton.hidden, false);
});
