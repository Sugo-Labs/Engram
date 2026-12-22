'use strict';
// Pruebas del Panel local embebido (panelWeb.js y el documento que lo aloja, panelMarco.js): la
// dirección abre el panel una sola vez, así que cada montaje y cada apertura externa piden la suya.
// Ejecutar: node --test extension/vscode/test/*.test.js

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const http = require('node:http');
const Module = require('node:module');
const path = require('node:path');
const vm = require('node:vm');

const SRC = path.join(__dirname, '..', 'src');

/** Carga panelWeb.js con un doble de `vscode` y abre el panel contra un servidor que contesta 200. */
async function abrir(t, cbs = {}) {
  const alCerrar = [];
  const webview = {
    html: '',
    enviados: [],
    cspSource: 'https://recursos.del.editor',
    asWebviewUri: (u) => 'https://recursos.del.editor/' + u,
    onDidReceiveMessage: (f) => { webview.recibir = f; },
    postMessage: (m) => { webview.enviados.push(m); return Promise.resolve(true); }
  };
  const vscode = {
    ViewColumn: { Active: -1 },
    Uri: { joinPath: (base, ...tramos) => [base, ...tramos].join('/') },
    window: {
      createWebviewPanel: (_tipo, _titulo, _col, opciones) => {
        webview.opciones = opciones;
        return { webview, reveal() {}, onDidDispose: (f) => alCerrar.push(f) };
      }
    }
  };
  const cargar = Module._load;
  Module._load = (id, ...resto) => (id === 'vscode' ? vscode : cargar(id, ...resto));
  const ruta = require.resolve('../src/panelWeb');
  delete require.cache[ruta];
  let PanelWebEngram;
  try { ({ PanelWebEngram } = require(ruta)); } finally { Module._load = cargar; }

  const servidor = http.createServer((_q, r) => r.end('ok'));
  await new Promise((r) => servidor.listen(0, '127.0.0.1', r));
  const port = servidor.address().port;
  const dadas = [];
  const externas = [];
  PanelWebEngram.show({
    extensionUri: 'ext',
    obtenerHttp: async () => ({ enabled: true, port }),
    activarHttp: async () => null,
    pedirUrl: async () => { dadas.push('http://127.0.0.1:' + port + '/#vale=v' + (dadas.length + 1)); return dadas[dadas.length - 1]; },
    abrirExterno: async (url) => { externas.push(url); },
    ...cbs
  });
  t.after(() => { alCerrar.forEach((f) => f()); servidor.close(); });
  const hasta = async (condicion) => {
    const limite = Date.now() + 5000;
    while (!condicion() && Date.now() < limite) await new Promise((r) => setTimeout(r, 5));
    assert.ok(condicion(), 'no llegó: ' + condicion);
  };
  const recibir = async (msg) => { webview.recibir(msg); await new Promise((r) => setImmediate(r)); };
  return { webview, dadas, externas, hasta, recibir };
}

const enMarco = (p) => /panelMarco\.js/.test(p.webview.html);

test('el documento del marco no lleva la dirección ni scripts en línea, y solo admite los de la extensión', async (t) => {
  const p = await abrir(t);
  await p.hasta(() => enMarco(p));
  assert.deepEqual(p.dadas, [], 'no se pide nada hasta que el documento avisa');
  assert.doesNotMatch(p.webview.html, /#vale=|<iframe/);
  assert.doesNotMatch(p.webview.html, /<script(?![^>]*\bsrc=)/);
  assert.match(p.webview.html, /script-src https:\/\/recursos\.del\.editor;/);
  const scripts = [...p.webview.html.matchAll(/<script src="([^"]+)"/g)].map((m) => m[1]);
  assert.deepEqual(scripts, ['grafo/vista/puente.js', 'panelMarco.js'].map((s) => 'https://recursos.del.editor/ext/src/' + s));
  for (const s of scripts) assert.ok(fs.existsSync(path.join(SRC, s.split('/ext/src/')[1])), s);
  assert.deepEqual(p.webview.opciones.localResourceRoots, ['ext/src']);
});

test('cada montaje recibe una dirección recién pedida: recargar el webview no reutiliza la anterior', async (t) => {
  const p = await abrir(t);
  await p.hasta(() => enMarco(p));
  await p.recibir({ type: 'montado' });
  await p.recibir({ type: 'montado' });
  assert.equal(p.dadas.length, 2);
  assert.deepEqual(p.webview.enviados, p.dadas.map((url) => ({ type: 'direccion', url })));
});

test('abrir en el navegador pide su propia dirección cada vez, y no la enseña', async (t) => {
  let falla = false;
  const p = await abrir(t, {
    obtenerHttp: async () => { if (falla) throw new Error('caído'); return { enabled: true, port: 1 }; }
  });
  // Un puerto que no contesta no llega a embeber: se fuerza la pantalla de error reabriendo.
  falla = true;
  await p.recibir({ type: 'reintentar' });
  await p.hasta(() => /data-accion="abrirExterno"/.test(p.webview.html));
  assert.doesNotMatch(p.webview.html, /#vale=/);
  await p.recibir({ type: 'abrirExterno' });
  await p.recibir({ type: 'abrirExterno' });
  assert.deepEqual(p.externas, p.dadas);
  assert.equal(new Set(p.externas).size, 2);
});

test('si el motor no da la dirección se dice su motivo', async (t) => {
  const p = await abrir(t, { pedirUrl: async () => { throw new Error('reinicia el <demonio>'); } });
  await p.hasta(() => enMarco(p));
  await p.recibir({ type: 'montado' });
  assert.match(p.webview.html, /reinicia el &lt;demonio&gt;/);
  assert.deepEqual(p.webview.enviados, []);
});

/** El documento del marco con sus dos scripts de verdad y una ventana doble. */
function documento() {
  const enviados = [];
  const oyentes = [];
  const cuerpo = { hijos: [], replaceChildren: (...h) => { cuerpo.hijos = h; } };
  const g = {
    origin: 'vscode-webview://pagina',
    document: { body: cuerpo, createElement: (etiqueta) => ({ etiqueta }) },
    addEventListener: (tipo, f) => { if (tipo === 'message') oyentes.push(f); },
    acquireVsCodeApi: () => ({ postMessage: (m) => enviados.push(m) })
  };
  g.self = g;
  vm.createContext(g);
  for (const f of [path.join('grafo', 'vista', 'puente.js'), 'panelMarco.js']) {
    vm.runInContext(fs.readFileSync(path.join(SRC, f), 'utf8'), g, { filename: f });
  }
  // El marco exterior del webview, que es quien entrega lo que manda la extensión.
  const exterior = { length: 1, 0: vm.runInContext('self', g) };
  const entregar = (data, evento) => oyentes.forEach((f) => f({ data, origin: g.origin, source: exterior, ...evento }));
  return { enviados, cuerpo, entregar };
}

test('el documento avisa al montarse y pone el marco con la dirección que le dan', () => {
  const d = documento();
  assert.deepEqual(JSON.parse(JSON.stringify(d.enviados)), [{ type: 'montado' }]);
  assert.deepEqual(d.cuerpo.hijos, []);
  d.entregar({ type: 'otra', url: 'http://127.0.0.1:1/#vale=x' });
  assert.deepEqual(d.cuerpo.hijos, []);
  // El panel de dentro no puede cambiar la dirección de su marco.
  d.entregar({ type: 'direccion', url: 'https://otra.example/' }, { origin: 'http://127.0.0.1:1', source: { length: 0 } });
  assert.deepEqual(d.cuerpo.hijos, []);
  d.entregar({ type: 'direccion', url: 'http://127.0.0.1:1/#vale=a' });
  assert.deepEqual(d.cuerpo.hijos.map((h) => [h.etiqueta, h.src]), [['iframe', 'http://127.0.0.1:1/#vale=a']]);
});
