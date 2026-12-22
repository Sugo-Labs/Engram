'use strict';
// Política de contenido de las cinco ventanas con script incrustado, renderizadas por sus dueños.
// Ejecutar: node --test extension/vscode/test/politicaWebview.test.js

const test = require('node:test');
const assert = require('node:assert/strict');
const Module = require('node:module');
const vm = require('node:vm');
const { uriDoble, comoRecurso } = require('./webviewDoble');
const { jsonParaScript } = require('../src/politicaWebview');

/** Panel de prueba: guarda cada HTML que se le asigna. */
function panelDoble() {
  const webview = {
    html: '', options: {}, cspSource: 'csp-de-prueba', asWebviewUri: comoRecurso,
    onDidReceiveMessage() {}, postMessage: () => Promise.resolve(true),
  };
  return { webview, title: '', reveal() {}, onDidDispose() {} };
}

/** Carga un módulo de la extensión con `vscode` doblado. */
function cargar(modulo, panel) {
  const vscode = { Uri: uriDoble, ViewColumn: { Active: -1, One: 1, Beside: -2 }, window: { createWebviewPanel: () => panel } };
  const original = Module._load;
  Module._load = (id, ...resto) => (id === 'vscode' ? vscode : original(id, ...resto));
  const ruta = require.resolve(modulo);
  delete require.cache[ruta];
  try { return require(ruta); } finally { Module._load = original; }
}

/** Cada ventana devuelve una función que la pinta de nuevo y da su HTML. */
const VENTANAS = {
  'detalle de Spark'() {
    const panel = panelDoble();
    const { SparkPanel } = cargar('../src/sparkPanel', panel);
    return () => { SparkPanel.show({ id: 1, trigger: 'a </script> onclick=' }, { onShare() {} }); return panel.webview.html; };
  },
  'ajustes del motor'() {
    const panel = panelDoble();
    const { EnvEditorPanel } = cargar('../src/envEditor', panel);
    return () => { EnvEditorPanel.show({}); return panel.webview.html; };
  },
  buscador() {
    const panel = panelDoble();
    const { BuscarViewProvider } = cargar('../src/buscarView', panel);
    const vista = new BuscarViewProvider('ext', {});
    return () => { vista.resolveWebviewView({ webview: panel.webview, onDidChangeVisibility() {} }); return panel.webview.html; };
  },
  'editor de preferencias'() {
    const panel = panelDoble();
    const { PrefsEditorPanel } = cargar('../src/prefsEditor', panel);
    return () => {
      PrefsEditorPanel.show({ preferencias: [{ id: 1, trigger: 't', lesson: 'l' }] }, { extensionUri: 'ext', focusId: 1 });
      return panel.webview.html;
    };
  },
  'pantallas del panel local'() {
    const panel = panelDoble();
    const { PanelWebEngram } = cargar('../src/panelWeb', panel);
    const pantalla = new PanelWebEngram(panel, {});
    return () => pantalla._htmlError('motivo');
  },
};

/** Etiquetas de apertura del marcado, sin el contenido de scripts ni estilos. */
function etiquetas(html) {
  const marcado = html.replace(/(<(script|style)\b[^>]*>)[\s\S]*?<\/\2>/g, '$1');
  return marcado.match(/<[a-zA-Z](?:"[^"]*"|'[^']*'|[^'">])*>/g) || [];
}

for (const [nombre, montar] of Object.entries(VENTANAS)) {
  test(`${nombre}: política cerrada, nonce por render y sin manejadores en línea`, () => {
    const pintar = montar();
    const nonces = [pintar(), pintar()].map((html) => {
      const csp = /<meta http-equiv="Content-Security-Policy" content="([^"]*)">/.exec(html);
      assert.ok(csp, 'sin política de contenido');
      const nonce = /script-src 'nonce-([A-Za-z0-9+/]{22,}={0,2})';/.exec(csp[1]);
      assert.ok(nonce, 'script-src sin nonce');
      assert.equal(csp[1], "default-src 'none'; base-uri 'none'; form-action 'none'; "
        + `script-src 'nonce-${nonce[1]}'; style-src csp-de-prueba 'unsafe-inline';`);
      assert.ok(html.indexOf(csp[0]) < html.indexOf('<script'), 'la política va antes de los scripts');
      const scripts = etiquetas(html).filter((e) => e.startsWith('<script'));
      assert.ok(scripts.length, 'sin scripts');
      for (const s of scripts) assert.ok(s.includes(`nonce="${nonce[1]}"`), s);
      for (const e of etiquetas(html)) {
        assert.doesNotMatch(e.replace(/="[^"]*"|='[^']*'/g, '=""'), /\son\w+\s*=/i, e);
      }
      return nonce[1];
    });
    assert.notEqual(nonces[0], nonces[1]);
  });
}

test('un dato con </script> no cierra el script que lo lleva', () => {
  const dato = '</script><script>alert(1)</script>\u2028\u2029';
  const literal = jsonParaScript(dato);
  assert.doesNotMatch(literal, /[<\u2028\u2029]/);
  assert.equal(vm.runInNewContext(literal), dato);
});

test('el foco del editor de preferencias viaja escapado', () => {
  const panel = panelDoble();
  const { PrefsEditorPanel } = cargar('../src/prefsEditor', panel);
  PrefsEditorPanel.show({ preferencias: [] }, { extensionUri: 'ext', focusId: '</script><i>' });
  assert.ok(panel.webview.html.includes('const focusId = "\\u003c/script>\\u003ci>";'));
});
