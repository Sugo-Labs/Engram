'use strict';
// Pruebas del aviso de visibilidad de buscarView.js sin VS Code: se sustituye el módulo `vscode`
// por un doble con lo justo para montar la página (el aviso no lo usa) y se simula la vista.
// Ejecutar: node --test test/buscarVisibilidad.test.js

const test = require('node:test');
const assert = require('node:assert/strict');
const Module = require('node:module');
const path = require('node:path');

const cargarOriginal = Module._load;
Module._load = function (peticion, ...resto) {
  return peticion === 'vscode' ? { Uri: { joinPath: () => '' } } : cargarOriginal.call(this, peticion, ...resto);
};
const { BuscarViewProvider } = require(path.join(__dirname, '..', 'src', 'buscarView'));
Module._load = cargarOriginal;

/** Vista doble: permite cambiar `visible` y disparar su evento. */
function vistaDoble() {
  let alCambiar = () => {};
  const v = {
    visible: true,
    webview: { options: null, html: '', asWebviewUri: () => '', onDidReceiveMessage: () => {}, postMessage: () => {} },
    onDidChangeVisibility: (f) => { alCambiar = f; },
    cambiar(visible) { v.visible = visible; alCambiar(); },
  };
  return v;
}

test('avisa de la primera aparición al resolverse y de cada cambio posterior', () => {
  const avisos = [];
  const p = new BuscarViewProvider({}, { onVisibilidad: (v) => avisos.push(v) });
  const vista = vistaDoble();
  p.resolveWebviewView(vista);
  assert.deepEqual(avisos, [true]);
  vista.cambiar(false);
  vista.cambiar(true);
  assert.deepEqual(avisos, [true, false, true]);
});

test('sin aviso inyectado no falla', () => {
  const p = new BuscarViewProvider({}, {});
  const vista = vistaDoble();
  assert.doesNotThrow(() => { p.resolveWebviewView(vista); vista.cambiar(false); });
});
