'use strict';
// Las páginas del buscador y del editor de preferencias solo atienden los mensajes de su anfitrión
// (lo decide grafo/vista/puente.js, que ambas cargan).
// Ejecutar: node --test extension/vscode/test/*.test.js

const test = require('node:test');
const assert = require('node:assert/strict');
const Module = require('node:module');
const { montarPagina, uriDoble, comoRecurso } = require('./webviewDoble');

/** `require` de un módulo de la extensión con `vscode` doblado. */
function cargar(modulo, vscode) {
  const original = Module._load;
  Module._load = (id, ...resto) => (id === 'vscode' ? vscode : original(id, ...resto));
  const ruta = require.resolve(modulo);
  delete require.cache[ruta];
  try { return require(ruta); } finally { Module._load = original; }
}

function webviewDoble() {
  return {
    html: '', options: {}, asWebviewUri: comoRecurso, cspSource: 'csp',
    onDidReceiveMessage() {}, postMessage: () => Promise.resolve(true)
  };
}

test('buscador: llegan los resultados del anfitrión y no los de otra ventana', () => {
  const { BuscarViewProvider } = cargar('../src/buscarView', { Uri: uriDoble });
  const webview = webviewDoble();
  new BuscarViewProvider('ext', {}).resolveWebviewView({ webview, onDidChangeVisibility() {} });
  const p = montarPagina(webview.html);
  const vacio = { type: 'resultados', grupos: {} };
  p.llegaDeOtraVentana(vacio);
  assert.equal(p.elemento('status').textContent, '');
  p.llegaDelAnfitrion(vacio);
  assert.equal(p.elemento('status').textContent, 'sin resultados');
});

test('editor de preferencias: llega el error del anfitrión y no el de otra ventana', () => {
  const webview = webviewDoble();
  const vscode = {
    Uri: uriDoble,
    ViewColumn: { Active: -1, One: 1 },
    window: { createWebviewPanel: () => ({ webview, reveal() {}, onDidDispose() {} }) }
  };
  const { PrefsEditorPanel } = cargar('../src/prefsEditor', vscode);
  PrefsEditorPanel.show([], { extensionUri: 'ext' });
  const p = montarPagina(webview.html);
  p.llegaDeOtraVentana({ type: 'error', message: 'ajeno' });
  assert.equal(p.elemento('err').textContent, '');
  p.llegaDelAnfitrion({ type: 'error', message: 'propio' });
  assert.match(p.elemento('err').textContent, /propio/);
});
