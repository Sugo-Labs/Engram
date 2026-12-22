'use strict';
// Dueño ÚNICO de la política de contenido de los webviews con script incrustado, y de cómo se mete un
// dato dentro de un <script>. Sin `vscode`.
const crypto = require('node:crypto');

/**
 * Política de UN render: todo cerrado salvo los scripts marcados con su `nonce` y los estilos (en
 * línea y de la propia extensión). `default-src 'none'` cierra además red, imágenes, fuentes y marcos.
 * @param {string} cspSource `webview.cspSource`.
 * @returns {{nonce: string, meta: string}} `meta` va en el `<head>`; cada `<script>` lleva `nonce`.
 */
function politicaWebview(cspSource) {
  const nonce = crypto.randomBytes(16).toString('base64');
  const csp = "default-src 'none'; base-uri 'none'; form-action 'none'; "
    + `script-src 'nonce-${nonce}'; style-src ${cspSource} 'unsafe-inline';`;
  return { nonce, meta: `<meta http-equiv="Content-Security-Policy" content="${csp}">` };
}

/**
 * Valor como literal de JavaScript que no puede cerrar el `<script>` que lo contiene.
 * @param {*} valor Serializable a JSON.
 * @returns {string}
 */
function jsonParaScript(valor) {
  return JSON.stringify(valor ?? null)
    .replace(/</g, '\\u003c')
    .replace(/\u2028/g, '\\u2028')
    .replace(/\u2029/g, '\\u2029');
}

module.exports = { politicaWebview, jsonParaScript };
