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
    children: [], style: {}, hidden: false, className: '', _texto: '',
    get textContent() { return this._texto + this.children.map((h) => h.textContent).join(' '); },
    set textContent(v) { this._texto = String(v); this.children = []; },
    appendChild(h) { this.children.push(h); return h; },
    addEventListener() {},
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
      pintor: { crear: () => ({ tamano: nada, datos: nada, pedirRepintado: nada }) }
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
