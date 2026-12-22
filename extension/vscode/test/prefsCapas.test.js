'use strict';
// Preferencias por capas en la lista lateral y en el editor. Lo que llega del demonio es el mismo
// fichero que las pruebas del motor comparan con su respuesta (nombres de campo fijados en los dos
// lados).
// Ejecutar: node --test extension/vscode/test/*.test.js

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const Module = require('node:module');
const path = require('node:path');
const { montarPagina, uriDoble, comoRecurso } = require('./webviewDoble');
const { capaDe, agruparPorCapa } = require('../src/prefsCapas');

const CAPAS = JSON.parse(fs.readFileSync(
  path.join(__dirname, '..', '..', '..', 'motor', 'tests', 'datos', 'capas_para_interfaces.json'), 'utf8'));

const pref = (id, capa) => ({ id, capa, trigger: 'cuándo ' + id, lesson: 'regla ' + id });
const PREFS = [pref(1, 'base'), pref(2, 'base'), pref(3, 'rust')];

class TreeItem {
  constructor(label, collapsibleState) { this.label = label; this.collapsibleState = collapsibleState; }
}
const paneles = [];
const vscode = {
  TreeItem,
  TreeItemCollapsibleState: { None: 0, Collapsed: 1, Expanded: 2 },
  ThemeIcon: class { constructor(id) { this.id = id; } },
  MarkdownString: class { constructor(v) { this.value = v; } },
  EventEmitter: class { fire() {} },
  Uri: uriDoble,
  ViewColumn: { Active: -1, One: 1 },
  window: {
    createWebviewPanel: () => {
      const panel = {
        webview: {
          html: '', asWebviewUri: comoRecurso,
          onDidReceiveMessage(f) { panel.recibir = f; },
          postMessage: () => Promise.resolve(true)
        },
        reveal() {},
        onDidDispose(f) { panel.cerrar = f; }
      };
      paneles.push(panel);
      return panel;
    }
  }
};
const original = Module._load;
Module._load = (id, ...resto) => (id === 'vscode' ? vscode : original(id, ...resto));
const { PrefsTreeProvider } = require('../src/prefsTree');
const { PrefsEditorPanel } = require('../src/prefsEditor');
Module._load = original;

const C = vscode.TreeItemCollapsibleState;

async function arbol(datos) {
  const provider = new PrefsTreeProvider(async () => datos);
  const raiz = await provider.getChildren();
  const hijos = await Promise.all(raiz.map((n) => provider.getChildren(n)));
  return { provider, raiz, hijos };
}

/** Editor abierto sobre `datos`; se cierra al acabar la prueba. */
function editor(t, datos, opciones) {
  const p = PrefsEditorPanel.show(datos, { extensionUri: 'ext', ...opciones });
  const panel = paneles[paneles.length - 1];
  t.after(() => panel.cerrar());
  return { p, panel };
}

/** `[nombre, abierto, cabecera]` de cada bloque del editor. */
function bloquesDe(html) {
  return [...html.matchAll(/<details class="capa" data-capa="([^"]*)"( open)?>\s*<summary>([\s\S]*?)<\/summary>/g)]
    .map((m) => [m[1], !!m[2], m[3].replace(/<[^>]+>/g, '')]);
}

test('capaDe: la capa del snapshot, o base si no viene', () => {
  assert.equal(capaDe(PREFS[2]), 'rust');
  assert.equal(capaDe({ id: 3 }), 'base');
  assert.equal(capaDe(null), 'base');
});

test('agrupar: base primero, orden del motor, capa vacía y capa desconocida sin perderse', () => {
  const g = agruparPorCapa([...PREFS, pref(4, 'nueva')], CAPAS);
  assert.deepEqual(g.map((x) => [x.nombre, x.preferencias.map((p) => p.id)]),
    [['base', [1, 2]], ['php', []], ['rust', [3]], ['nueva', [4]]]);
});

test('agrupar con un motor anterior, sin lista de capas: igual, sin el cuándo', () => {
  const g = agruparPorCapa([pref(3, 'rust'), pref(1, 'base')], undefined);
  assert.deepEqual(g.map((x) => [x.nombre, x.cuando]), [['base', null], ['rust', null]]);
});

test('propiedad: agrupar no pierde ni duplica ninguna, y los recuentos suman el total', () => {
  let semilla = 11;
  const azar = (n) => { semilla = (semilla * 48271) % 2147483647; return semilla % n; };
  const nombres = ['base', 'php', 'rust', 'js', 'otra', undefined, ''];
  for (let vuelta = 0; vuelta < 300; vuelta++) {
    const prefs = Array.from({ length: azar(30) }, (_, i) => pref(i + 1, nombres[azar(nombres.length)]));
    const capas = azar(3) === 0 ? undefined : CAPAS.slice(0, azar(CAPAS.length + 1));
    const g = agruparPorCapa(prefs, capas);
    assert.deepEqual(g.flatMap((x) => x.preferencias.map((p) => p.id)).sort((a, b) => a - b),
      prefs.map((p) => p.id));
    assert.equal(g[0].nombre, 'base');
    assert.equal(new Set(g.map((x) => x.nombre)).size, g.length);
  }
});

test('lista lateral: un nodo plegable por capa, con las generales abiertas y el freno dentro', async () => {
  const { raiz, hijos } = await arbol({ preferencias: PREFS, capas: CAPAS });
  assert.deepEqual(raiz.map((n) => [n.label, n.description, n.collapsibleState]), [
    ['Generales', '2 preferencias · se cargan siempre', C.Expanded],
    ['php', '0 preferencias · vas a escribir PHP', C.None],
    ['rust', '1 preferencia · vas a escribir Rust', C.Collapsed]
  ]);
  assert.deepEqual(hijos[2].map((n) => n.label), ['Freno: *.rs, Cargo.toml', 'cuándo 3']);
  assert.equal(hijos[2][1].description, '#3');
  assert.doesNotMatch(hijos[2][1].tooltip.value, /Capa/);
  assert.equal(hijos[2][1].contextValue, 'engramPref');
});

test('lista lateral: cada capa conserva su identidad al refrescar, que es lo que guarda su estado', async () => {
  const antes = await arbol({ preferencias: PREFS, capas: CAPAS });
  const despues = await arbol({ preferencias: PREFS.slice(0, 2), capas: CAPAS });
  assert.deepEqual(despues.raiz.map((n) => n.id), antes.raiz.map((n) => n.id));
  assert.equal(new Set(antes.raiz.map((n) => n.id)).size, 3);
});

test('lista lateral filtrada: solo las capas con coincidencias, abiertas y sin tocar su estado', async () => {
  const datos = { preferencias: PREFS, capas: CAPAS };
  const { provider, raiz: sinFiltro } = await arbol(datos);
  provider.setFiltro('regla 3');
  const raiz = await provider.getChildren();
  assert.deepEqual(raiz.map((n) => [n.label, n.collapsibleState]), [['rust', C.Expanded]]);
  assert.notEqual(raiz[0].id, sinFiltro[2].id);
  provider.setFiltro('nada de esto');
  assert.deepEqual((await provider.getChildren()).map((n) => n.label), ['Sin preferencias para «nada de esto»']);
});

test('lista lateral sin motor instalado: solo el aviso de que no hay preferencias', async () => {
  const { raiz } = await arbol(null);
  assert.deepEqual(raiz.map((n) => n.label), ['Sin preferencias']);
});

test('editor: bloques en orden, sin etiqueta de capa en las tarjetas, y el alta dice dónde nace', (t) => {
  const { panel } = editor(t, { preferencias: PREFS, capas: CAPAS });
  const html = panel.webview.html;
  assert.deepEqual(bloquesDe(html), [
    ['base', true, 'Generales · 2 preferencias · se cargan siempre'],
    ['php', false, 'php · 0 preferencias · vas a escribir PHP'],
    ['rust', false, 'rust · 1 preferencia · vas a escribir Rust']
  ]);
  assert.match(html, /Tiene freno: escribir un fichero que case con \*\.rs, Cargo\.toml sin haberla cargado se deniega\./);
  assert.doesNotMatch(html, /capa «/);
  assert.match(html, /Se crea en las generales, que se cargan siempre\./);
});

test('editor: lo que el usuario abre o cierra en la página se conserva al guardar o borrar', (t) => {
  const datos = { preferencias: PREFS, capas: CAPAS };
  const { p, panel } = editor(t, datos);
  const pagina = montarPagina(panel.webview.html);
  for (const [capa, open] of [['base', false], ['rust', true]]) {
    pagina.documento.disparar('toggle', { target: { dataset: { capa }, open, querySelectorAll: () => [] } });
  }
  assert.deepEqual(pagina.enviados, [
    { type: 'capa', nombre: 'base', abierta: false },
    { type: 'capa', nombre: 'rust', abierta: true }
  ]);
  pagina.enviados.forEach((m) => panel.recibir(m));
  p.refresh(datos);
  assert.deepEqual(bloquesDe(panel.webview.html).map((b) => b[1]), [false, false, true]);
});

test('editor: llegar a una preferencia concreta abre su bloque', (t) => {
  const { panel } = editor(t, { preferencias: PREFS, capas: CAPAS }, { focusId: 3 });
  assert.deepEqual(bloquesDe(panel.webview.html).map((b) => b[1]), [true, false, true]);
});

test('editor con un motor anterior: agrupa sin el cuándo y escapa los nombres', (t) => {
  const { panel } = editor(t, { preferencias: [pref(1, '<i>')] });
  assert.deepEqual(bloquesDe(panel.webview.html).map((b) => b[2]), [
    'Generales · 0 preferencias · se cargan siempre',
    '&lt;i&gt; · 1 preferencia'
  ]);
});

test('editor: los campos se rotulan como en el Panel, en las tarjetas y en el alta', (t) => {
  const { panel } = editor(t, { preferencias: [PREFS[0]], capas: CAPAS });
  const rotulos = [...panel.webview.html.matchAll(/<label>([^<]*)<\/label>/g)].map((m) => m[1]);
  assert.deepEqual(rotulos, ['Disparador', 'Regla', 'Disparador', 'Regla']);
});
