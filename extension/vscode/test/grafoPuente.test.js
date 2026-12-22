'use strict';
// Pruebas de a quién escucha el puente de la vista (puente.js): solo al anfitrión. En VS Code, la
// ventana que contiene a la del webview y desde su mismo origen; con un anfitrión en la propia página,
// por llamada directa y sin atender ningún evento `message`.
// Ejecutar: node --test extension/vscode/test/*.test.js

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const PUENTE = fs.readFileSync(path.join(__dirname, '..', 'src', 'grafo', 'vista', 'puente.js'), 'utf8');
const ORIGEN = 'vscode-webview://pagina';

/** Una ventana doble con puente.js dentro; `recibidos` es lo que el puente deja pasar. */
function montar(api) {
  const oyentes = [];
  const g = {
    origin: ORIGEN,
    addEventListener: (tipo, f) => { if (tipo === 'message') oyentes.push(f); },
    acquireVsCodeApi: () => api
  };
  // VS Code redefine `parent` dentro del webview: no sirve para reconocer al anfitrión.
  g.self = g.parent = g;
  vm.createContext(g);
  vm.runInContext(PUENTE, g, { filename: 'puente.js' });
  const recibidos = [];
  g.GrafoVista.puente.escuchar((m) => recibidos.push(m));
  // La ventana tal como la ven sus propios scripts, que es lo que guarda el marco que la contiene.
  const ventana = vm.runInContext('self', g);
  return { oyentes, recibidos, ventana, llega: (evento) => oyentes.forEach((f) => f(evento)) };
}

/** Una ventana que contiene los marcos dados. */
const contenedora = (...marcos) => Object.assign({ length: marcos.length }, marcos);
const DATO = { type: 'error', mensaje: 'x' };

test('en VS Code se atiende al marco que contiene a la vista, desde su mismo origen', () => {
  const p = montar({ postMessage() {} });
  p.llega({ data: DATO, origin: ORIGEN, source: contenedora({}, p.ventana) });
  assert.deepEqual(p.recibidos, [DATO]);
});

test('en VS Code no se atiende a nadie más: hacen falta a la vez la ventana y el origen', () => {
  const p = montar({ postMessage() {} });
  const anfitriona = contenedora(p.ventana);
  for (const [quien, evento] of [
    ['el contenedor, con otro origen', { origin: 'https://otra.example', source: anfitriona }],
    ['otra ventana del mismo origen', { origin: ORIGEN, source: contenedora({}) }],
    ['la que contiene al contenedor', { origin: ORIGEN, source: contenedora(anfitriona) }],
    ['la propia ventana', { origin: ORIGEN, source: p.ventana }],
    ['un marco de dentro', { origin: 'http://127.0.0.1:3001', source: contenedora() }],
    ['un evento fabricado, sin emisor', { origin: ORIGEN, source: null }],
    ['un origen opaco', { origin: 'null', source: anfitriona }]
  ]) {
    p.llega({ data: DATO, ...evento });
    assert.deepEqual(p.recibidos, [], quien);
  }
});

test('con el anfitrión en la propia página se escucha por llamada directa y no se atiende ningún mensaje', () => {
  let entregar;
  const p = montar({ postMessage() {}, escuchar: (f) => { entregar = f; } });
  assert.equal(p.oyentes.length, 0);
  entregar(DATO);
  assert.deepEqual(p.recibidos, [DATO]);
});
