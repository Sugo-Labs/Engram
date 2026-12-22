'use strict';
// Doble de la página de un webview, sin navegador: ejecuta los scripts del HTML que genera la
// extensión (los propios por `src` y los de la propia página) en un contexto aislado, con un DOM
// mínimo. Solo simula lo que esos scripts tocan.

const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const RAIZ = path.join(__dirname, '..');
const ORIGEN = 'vscode-webview://pagina';

/** `vscode.Uri.joinPath` y `asWebviewUri` de prueba: la ruta relativa a la extensión, con prefijo. */
const PREFIJO = 'recurso:/';
const uriDoble = { joinPath: (base, ...tramos) => [base, ...tramos].join('/') };
const comoRecurso = (uri) => PREFIJO + uri;

/** Elemento inerte que recuerda hijos, texto y oyentes. */
function elemento() {
  const e = {
    children: [], oyentes: {}, style: {}, dataset: {}, value: '', disabled: false, _texto: '',
    get textContent() { return this._texto; },
    set textContent(v) { this._texto = String(v); this.children = []; },
    set innerHTML(v) { this._texto = String(v); this.children = []; },
    appendChild(h) { this.children.push(h); return h; },
    addEventListener(t, f) { (this.oyentes[t] = this.oyentes[t] || []).push(f); },
    querySelector() { return elemento(); },
    querySelectorAll() { return []; },
    scrollIntoView() {},
    focus() {}
  };
  return e;
}

/**
 * Monta la página.
 * @param {string} html Documento generado; sus `src` deben ser de `comoRecurso` sobre `ext`.
 * @returns {{enviados: Object[], elemento: function(string): Object, documento: Object,
 *   llegaDelAnfitrion: function(Object): void, llegaDeOtraVentana: function(Object): void}}
 */
function montarPagina(html) {
  const elementos = new Map();
  const porId = (id) => {
    if (!elementos.has(id)) elementos.set(id, elemento());
    return elementos.get(id);
  };
  const enviados = [];
  const oyentesVentana = [];
  const oyentesDocumento = {};
  const documento = {
    getElementById: porId,
    querySelector: (s) => porId(s),
    querySelectorAll: () => [],
    createElement: elemento,
    addEventListener: (t, f) => { (oyentesDocumento[t] = oyentesDocumento[t] || []).push(f); },
    disparar: (t, ev) => (oyentesDocumento[t] || []).forEach((f) => f(ev))
  };
  const g = {
    origin: ORIGEN,
    document: documento,
    addEventListener: (t, f) => { if (t === 'message') oyentesVentana.push(f); },
    acquireVsCodeApi: () => ({ postMessage: (m) => { enviados.push(JSON.parse(JSON.stringify(m))); } }),
    setTimeout, clearTimeout
  };
  g.self = g.window = g;
  vm.createContext(g);
  for (const m of html.matchAll(/<script\b([^>]*)>([\s\S]*?)<\/script>/g)) {
    const src = /\ssrc="([^"]*)"/.exec(m[1]);
    const codigo = src ? fs.readFileSync(path.join(RAIZ, src[1].replace(PREFIJO + 'ext/', '')), 'utf8') : m[2];
    vm.runInContext(codigo, g);
  }
  const ventana = vm.runInContext('self', g);
  const llega = (data, source) => oyentesVentana.forEach((f) => f({ data, origin: ORIGEN, source }));
  return {
    enviados,
    elemento: porId,
    documento,
    llegaDelAnfitrion: (data) => llega(data, { length: 1, 0: ventana }),
    llegaDeOtraVentana: (data) => llega(data, { length: 1, 0: {} })
  };
}

module.exports = { montarPagina, uriDoble, comoRecurso };
