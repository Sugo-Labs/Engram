'use strict';
const vscode = require('vscode');
const http = require('node:http');
const { escapeHtml } = require('./util');
const { politicaWebview } = require('./politicaWebview');

// Ancla de la sección del README que explica el panel embebido (estado «desactivado»).
const DOC_URL = 'https://github.com/Sugo-Labs/Engram/blob/master/extension/vscode/README.md#panel-local-dentro-del-ide';

// Webview que embebe el PANEL LOCAL de Engram (web/panel, servido por el daemon vía REST)
// DENTRO del IDE, en un iframe. Responsabilidad única: pintar la máquina de estados
// (cargando → embebido | desactivado | error) y hablar con el HOST por postMessage.
//
// DI estricto: este módulo NO conoce el core. La extensión le inyecta callbacks async
// (obtenerHttp/activarHttp/pedirUrl/abrirExterno/log); aquí solo se orquestan y se renderiza.
//
// PORQUÉ el sondeo va en el HOST y NUNCA con fetch() desde el webview: un fetch() lanzado
// desde el documento del webview viaja con Origin `vscode-webview://…`, que la guarda
// de mismo origen del REST responde con 403. En cambio (verificado):
//   (a) la navegación GET del iframe NO lleva cabecera Origin → pasa la guarda;
//   (b) los fetch() de panel.js DENTRO del iframe son same-origin (http://127.0.0.1:puerto).
// Por eso quien comprueba que el REST responde 200 es el proceso Node de la extensión
// (módulo node:http), no el JS del webview.
//
// La DIRECCIÓN: lleva un vale que abre el panel UNA vez (la compone el motor con `engram panel
// --json`), así que no se guarda ni se reutiliza. Se pide una nueva cada vez que el documento del marco
// se monta (también cuando el editor lo recarga al llevar la pestaña a otra ventana, ver panelMarco.js) y
// cada vez que se abre en el navegador. No debe ir al log. El sondeo pide `/`, que es estático y no la necesita.
class PanelWebEngram {
  // Un único panel reutilizado (como SparkPanel): reabrir el comando lo reenfoca y refresca.
  static _current = null;

  /**
   * Abre (o reenfoca) el panel embebido y arranca su máquina de estados.
   *
   * @param {Object} cbs Callbacks inyectados por la extensión (todos async salvo abrirExterno).
   * @param {import('vscode').Uri} cbs.extensionUri Raíz de la extensión, de donde salen los scripts
   *   del documento del marco.
   * @param {() => Promise<{enabled: boolean, port?: number}>} cbs.obtenerHttp Resuelve el estado HTTP
   *   del daemon (arrancándolo si hace falta). `{enabled:true, port}` = REST vivo.
   * @param {() => Promise<string>} cbs.pedirUrl Pide al motor una dirección nueva, que abre el panel
   *   una sola vez. Rechaza con el motivo si no la hay.
   * @param {() => Promise<{enabled: boolean, port?: number}|null>} cbs.activarHttp Escribe
   *   ENGRAM_HTTP=1 y reinicia el daemon; devuelve el estado HTTP resultante, o `null` si el
   *   usuario canceló la confirmación (el panel se queda en su pantalla).
   * @param {(url: string) => any} cbs.abrirExterno Abre una URL en el navegador del sistema.
   * @param {(msg: string) => void} [cbs.log] Log opcional al canal de salida de la extensión.
   * @returns {PanelWebEngram}
   */
  static show(cbs = {}) {
    const col = vscode.ViewColumn.Active;
    if (PanelWebEngram._current) {
      PanelWebEngram._current._cbs = cbs;
      PanelWebEngram._current._panel.reveal(col);
      PanelWebEngram._current._flujo();
      return PanelWebEngram._current;
    }
    const panel = vscode.window.createWebviewPanel(
      'engramPanelWeb',
      'Panel Engram',
      col,
      {
        enableScripts: true,
        retainContextWhenHidden: true,
        localResourceRoots: [vscode.Uri.joinPath(cbs.extensionUri, 'src')],
      },
    );
    PanelWebEngram._current = new PanelWebEngram(panel, cbs);
    PanelWebEngram._current._flujo();
    return PanelWebEngram._current;
  }

  constructor(panel, cbs) {
    this._panel = panel;
    this._cbs = cbs || {};
    this._port = null;
    this._disposed = false;
    // Token de sondeo: cada re-ejecución del flujo lo incrementa para que los sondeos en
    // curso (setTimeout recursivo) se auto-invaliden y no pisen el render de otro estado.
    this._sondeoToken = 0;
    this._panel.onDidDispose(() => { this._disposed = true; this._sondeoToken++; PanelWebEngram._current = null; });
    this._panel.webview.onDidReceiveMessage((msg) => this._onMensaje(msg));
  }

  _log(m) { if (typeof this._cbs.log === 'function') this._cbs.log(`[panelWeb] ${m}`); }

  // Sólo escribe el HTML si el panel sigue vivo (un await puede resolver tras cerrarlo).
  _render(html) { if (!this._disposed) this._panel.webview.html = html; }

  // Pide una dirección nueva y se la da a `usar`; si el motor no la da, lo cuenta en pantalla.
  async _conDireccionNueva(usar) {
    let url;
    try {
      url = await this._cbs.pedirUrl();
    } catch (e) {
      this._log(`pedirUrl falló: ${e.message || e}`);
      this._render(this._htmlError(`No se pudo abrir el panel: ${e.message || e}`));
      return;
    }
    if (!this._disposed) usar(url);
  }

  // Mensajes del webview → acciones del host. Los botones postean {type}.
  _onMensaje(msg) {
    if (!msg || !msg.type) return;
    if (msg.type === 'activar') {
      this._activar();
    } else if (msg.type === 'reintentar') {
      this._flujo();
    } else if (msg.type === 'montado') {
      this._conDireccionNueva((url) => this._panel.webview.postMessage({ type: 'direccion', url }));
    } else if (msg.type === 'abrirExterno') {
      this._conDireccionNueva((url) => {
        Promise.resolve(this._cbs.abrirExterno(url)).catch((e) => this._log(`abrirExterno falló: ${e.message || e}`));
      });
    }
  }

  // Estado (a): resolver obtenerHttp() → bifurcar a embebido (b) o desactivado (c).
  async _flujo() {
    this._sondeoToken++; // corta cualquier sondeo anterior en marcha
    this._render(this._htmlCargando('Resolviendo el estado del daemon…'));
    let info;
    try {
      info = await this._cbs.obtenerHttp();
    } catch (e) {
      this._log(`obtenerHttp falló: ${e.message || e}`);
      this._render(this._htmlError(`No se pudo consultar el estado del daemon: ${e.message || e}`));
      return;
    }
    if (this._disposed) return;
    info = info || { enabled: false };
    if (info.enabled) {
      this._port = info.port;
      this._sondearYMostrar(info.port);
    } else {
      this._render(this._htmlDesactivado());
    }
  }

  // Estado (c → b): activar el REST y, si queda vivo, sondear y embeber.
  async _activar() {
    this._render(this._htmlCargando('Activando el panel REST y reiniciando el daemon…'));
    let res;
    try {
      res = await this._cbs.activarHttp();
    } catch (e) {
      this._log(`activarHttp falló: ${e.message || e}`);
      this._render(this._htmlError(`No se pudo activar el panel: ${e.message || e}`));
      return;
    }
    if (this._disposed) return;
    if (!res) { this._render(this._htmlDesactivado()); return; } // usuario canceló el modal
    if (res.enabled) {
      this._port = res.port;
      this._sondearYMostrar(res.port);
    } else {
      this._render(this._htmlError('El daemon se reinició, pero su panel REST sigue desactivado.'));
    }
  }

  // Estado (b): sondear el REST DESDE EL HOST (ver cabecera de la clase) y, al responder
  // 200, pintar el documento del marco, que pedirá su dirección al montarse. Reintentos cada 500 ms,
  // timeout 1500 ms por intento, tope 20 s. Los textos visibles usan la dirección sin vale.
  _sondearYMostrar(port) {
    const token = ++this._sondeoToken;
    const url = 'http://127.0.0.1:' + Number(port) + '/';
    this._render(this._htmlCargando(`Conectando con el panel local (${url})…`));
    const inicio = Date.now();
    const MAX_MS = 20000;
    const INTERVALO_MS = 500;
    const intentar = () => {
      if (this._disposed || token !== this._sondeoToken) return; // sondeo obsoleto
      this._sondearUnaVez(port).then((ok) => {
        if (this._disposed || token !== this._sondeoToken) return;
        if (ok) { this._render(this._htmlMarco()); return; }
        if (Date.now() - inicio >= MAX_MS) {
          this._render(this._htmlError(
            `El panel local no respondió en ${MAX_MS / 1000} s (${url}). ¿Arrancó el daemon el REST?`,
          ));
          return;
        }
        setTimeout(intentar, INTERVALO_MS);
      });
    };
    intentar();
  }

  // Un GET al REST con timeout de 1500 ms. Resuelve true sólo si responde 200. Nunca lanza:
  // los fallos de conexión durante el arranque son esperados (por eso reintentamos).
  _sondearUnaVez(port) {
    return new Promise((resolve) => {
      const req = http.get({ host: '127.0.0.1', port: Number(port), path: '/', timeout: 1500 }, (res) => {
        const ok = res.statusCode === 200;
        res.resume(); // drena el cuerpo para liberar el socket
        resolve(ok);
      });
      req.on('timeout', () => { req.destroy(); resolve(false); });
      req.on('error', () => resolve(false));
    });
  }

  // ── HTML ────────────────────────────────────────────────────────────────────

  // Chrome común de las pantallas informativas (cargando/desactivado/error). El script
  // cablea cualquier botón [data-accion] a un postMessage {type} (webview → host).
  _shell(inner) {
    const politica = politicaWebview(this._panel.webview.cspSource);
    return `<!DOCTYPE html><html lang="es"><head><meta charset="UTF-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
${politica.meta}
<style>
  body { font-family: var(--vscode-font-family); color: var(--vscode-foreground);
         background: var(--vscode-editor-background); font-size: var(--vscode-font-size, 13px);
         line-height: 1.55; margin: 0; }
  main { max-width: 34rem; margin: 0 auto; padding: 2.8rem 1.6rem; }
  h1 { font-size: 1.15rem; font-weight: 600; margin: 0 0 .8rem; }
  p { color: var(--vscode-descriptionForeground); margin: 0 0 1rem; }
  code { font-family: var(--vscode-editor-font-family, monospace); font-size: .85em;
         background: var(--vscode-textCodeBlock-background); padding: .05rem .35rem; border-radius: 3px; }
  a { color: var(--vscode-textLink-foreground); }
  .cargando { display: flex; flex-direction: column; align-items: center; gap: 1.1rem;
              padding-top: 1.5rem; text-align: center; }
  .spinner { width: 2.2rem; height: 2.2rem; border: 3px solid var(--vscode-panel-border);
             border-top-color: var(--vscode-progressBar-background, var(--vscode-textLink-foreground));
             border-radius: 50%; animation: girar .9s linear infinite; }
  @keyframes girar { to { transform: rotate(360deg); } }
  .aviso { color: var(--vscode-foreground); padding: .7rem .9rem; border-radius: 6px;
           background: var(--vscode-textCodeBlock-background); border: 1px solid var(--vscode-panel-border); }
  .acciones { display: flex; flex-wrap: wrap; gap: .6rem; margin-top: 1.4rem; }
  button { font-family: inherit; font-size: .88rem; cursor: pointer; padding: .5rem 1rem; border-radius: 5px;
           border: 1px solid var(--vscode-button-border, transparent);
           background: var(--vscode-button-background); color: var(--vscode-button-foreground); }
  button:hover { background: var(--vscode-button-hoverBackground); }
  button.ghost { background: var(--vscode-button-secondaryBackground, transparent);
                 color: var(--vscode-button-secondaryForeground, var(--vscode-foreground));
                 border: 1px solid var(--vscode-panel-border); }
  button.ghost:hover { background: var(--vscode-button-secondaryHoverBackground, var(--vscode-list-hoverBackground)); }
</style></head><body>
  <main>${inner}</main>
  <script nonce="${politica.nonce}">
    const vscode = acquireVsCodeApi();
    for (const b of document.querySelectorAll('button[data-accion]')) {
      b.addEventListener('click', () => vscode.postMessage({ type: b.dataset.accion }));
    }
  </script>
</body></html>`;
  }

  // (a) Pantalla de carga con spinner y texto.
  _htmlCargando(texto) {
    return this._shell(`<div class="cargando"><div class="spinner"></div><p>${escapeHtml(texto)}</p></div>`);
  }

  // (c) REST desactivado: sólo el botón primario (activar) + enlace a la doc. No ofrecemos
  // «Abrir en el navegador» aquí porque todavía no hay servidor que abrir.
  _htmlDesactivado() {
    return this._shell(
      '<h1>El panel local está desactivado</h1>'
      + '<p>El daemon <code>engramd</code> está vivo, pero su panel REST no lo está, así que aún '
      + 'no hay nada que embeber.</p>'
      + '<p>Puedes activarlo con un clic: se escribirá <code>ENGRAM_HTTP=1</code> en el '
      + '<code>.env</code> del proyecto y se reiniciará el daemon para que sirva el panel en '
      + 'loopback (127.0.0.1), sin exponerlo a la red.</p>'
      + '<div class="acciones"><button data-accion="activar">Activar y reiniciar daemon</button></div>'
      + `<p style="margin-top:1.4rem"><a href="${DOC_URL}">Más información sobre el panel local (README)</a></p>`,
    );
  }

  // (d) Error/timeout: motivo + reintentar + (si el REST llegó a estar en marcha) abrir en el
  // navegador.
  _htmlError(motivo) {
    const externo = this._port
      ? '<button class="ghost" data-accion="abrirExterno">Abrir en el navegador</button>'
      : '';
    return this._shell(
      '<h1>No se pudo cargar el panel</h1>'
      + `<p class="aviso">${escapeHtml(motivo)}</p>`
      + `<div class="acciones"><button data-accion="reintentar">Reintentar</button>${externo}</div>`,
    );
  }

  // (b) Panel embebido a sangre completa. CSP restrictiva que sólo permite los scripts propios y el
  // iframe al loopback (frame-src http://127.0.0.1:*); el resto de fuentes, denegadas. La dirección del
  // iframe no va aquí: la pide panelMarco.js al montarse.
  _htmlMarco() {
    const webview = this._panel.webview;
    const script = (...tramos) => {
      const uri = webview.asWebviewUri(vscode.Uri.joinPath(this._cbs.extensionUri, 'src', ...tramos));
      return `<script src="${escapeHtml(uri.toString())}"></script>`;
    };
    return `<!DOCTYPE html><html lang="es"><head><meta charset="UTF-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; frame-src http://127.0.0.1:*; style-src 'unsafe-inline'; script-src ${webview.cspSource};">
<style>
  html, body { margin: 0; padding: 0; height: 100%; width: 100%; overflow: hidden;
               background: var(--vscode-editor-background); }
  iframe { border: 0; margin: 0; padding: 0; height: 100%; width: 100%; display: block; }
</style></head><body>
${script('grafo', 'vista', 'puente.js')}
${script('panelMarco.js')}
</body></html>`;
  }
}

module.exports = { PanelWebEngram };
