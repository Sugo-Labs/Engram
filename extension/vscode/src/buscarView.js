'use strict';
const vscode = require('vscode');
const { escapeHtml } = require('./util');
const { politicaWebview } = require('./politicaWebview');

// WebviewViewProvider de la vista "Buscar" (B4): buscador UNIFICADO en la parte
// superior del contenedor. Un input + resultados agrupados: Sparks (recall
// semántico), Topics (substring), Preferencias (substring) y Checks de health
// (substring). El provider NO conoce el core: recibe `buscar(query)` (async → grupos)
// y `onAbrir(kind, item)` (navegación al hacer click). Tolera daemon caído: `buscar`
// devuelve los grupos que pueda (2-4 con datos cacheados).
class BuscarViewProvider {
  /**
   * @param {vscode.Uri} extensionUri
   * @param {Object} deps
   * @param {(query: string) => Promise<{sparks:Array,topics:Array,prefs:Array,checks:Array}>} deps.buscar
   * @param {(kind: string, item: Object) => void} deps.onAbrir
   * @param {(visible: boolean) => void} [deps.onVisibilidad] Aviso opcional de que la vista se
   *   muestra u oculta. Va inyectado (y es opcional) para que el buscador no dependa de quien lo use.
   */
  constructor(extensionUri, { buscar, onAbrir, onVisibilidad } = {}) {
    this._extensionUri = extensionUri;
    this._buscar = typeof buscar === 'function' ? buscar : async () => ({ sparks: [], topics: [], prefs: [], checks: [] });
    this._onAbrir = typeof onAbrir === 'function' ? onAbrir : () => {};
    this._onVisibilidad = typeof onVisibilidad === 'function' ? onVisibilidad : () => {};
    this._view = null;
  }

  // VS Code invoca esto al mostrar la vista por primera vez.
  resolveWebviewView(webviewView) {
    this._view = webviewView;
    // VS Code llama a resolveWebviewView la PRIMERA vez que la vista se hace visible y desde
    // entonces solo avisa con onDidChangeVisibility: sin anunciar también aquel primer hecho,
    // quien escucha se perdería justo la primera aparición del contenedor.
    this._onVisibilidad(true);
    webviewView.onDidChangeVisibility(() => this._onVisibilidad(webviewView.visible));
    webviewView.webview.options = { enableScripts: true, localResourceRoots: [this._extensionUri] };
    webviewView.webview.html = this._html(webviewView.webview);
    webviewView.webview.onDidReceiveMessage(async (msg) => {
      if (!msg) return;
      if (msg.type === 'buscar') {
        const query = String(msg.query || '');
        let grupos = { sparks: [], topics: [], prefs: [], checks: [] };
        try { grupos = await this._buscar(query); } catch { /* daemon caído: grupos vacíos/parciales */ }
        this._post({ type: 'resultados', query, grupos });
      } else if (msg.type === 'abrir') {
        try { this._onAbrir(msg.kind, msg.item); } catch (e) { vscode.window.showErrorMessage(`abrir falló: ${e.message || e}`); }
      } else if (msg.type === 'abrirPanel') {
        // Botonera destacada de la cabecera: abre el panel completo embebido. Se invoca el
        // comando (no un callback) para reutilizar TODO su flujo (daemon, sondeo, webview).
        vscode.commands.executeCommand('sugoEngram.abrirPanel');
      }
    });
  }

  _post(obj) { if (this._view) this._view.webview.postMessage(obj); }

  // HTML autocontenido (sin libs): input + grupos. El render de resultados usa
  // textContent (nunca innerHTML con datos del corpus) → sin riesgo de XSS.
  _html(webview) {
    const puente = webview.asWebviewUri(vscode.Uri.joinPath(this._extensionUri, 'src', 'grafo', 'vista', 'puente.js'));
    const politica = politicaWebview(webview.cspSource);
    return `<!DOCTYPE html><html lang="es"><head><meta charset="UTF-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
${politica.meta}
<style>
  body { font-family: var(--vscode-font-family); color: var(--vscode-foreground);
         font-size: var(--vscode-font-size, 13px); padding: .5rem .3rem; }
  .search { display: flex; gap: .3rem; margin-bottom: .5rem; }
  input { flex: 1; font-family: inherit; font-size: .86rem; padding: .35rem .5rem; border-radius: 4px;
          color: var(--vscode-input-foreground); background: var(--vscode-input-background);
          border: 1px solid var(--vscode-input-border, var(--vscode-panel-border)); outline: none; }
  input:focus { border-color: var(--vscode-focusBorder); }
  .status { color: var(--vscode-descriptionForeground); font-size: .76rem; margin: .2rem .1rem .5rem; min-height: 1em; }
  .grupo h3 { font-size: .72rem; text-transform: uppercase; letter-spacing: .05em; margin: .7rem .1rem .25rem;
              color: var(--vscode-descriptionForeground); }
  .item { padding: .3rem .45rem; border-radius: 4px; cursor: pointer; font-size: .84rem;
          display: flex; gap: .4rem; align-items: baseline; }
  .item:hover { background: var(--vscode-list-hoverBackground); }
  .item .sub { color: var(--vscode-descriptionForeground); font-size: .74rem; }
  .empty { color: var(--vscode-descriptionForeground); font-size: .8rem; padding: .4rem .1rem; }
  /* Lanzadera DESTACADA al panel completo (petición 2026-07-17: «arriba y lo más
     llamativo posible»). Vive aquí porque esta webview es la PRIMERA vista del contenedor:
     es lo primero que se ve al abrir el sidebar. Colores del tema (button.*) para respetar
     claro/oscuro, con peso visual extra: ancho completo, degradado y sombra. */
  .lanzadera { display: block; width: 100%; margin: 0 0 .6rem; padding: .6rem .8rem; cursor: pointer;
               border: 1px solid var(--vscode-button-border, transparent); border-radius: 6px;
               background: linear-gradient(135deg, var(--vscode-button-background),
                           var(--vscode-progressBar-background, var(--vscode-button-hoverBackground)));
               color: var(--vscode-button-foreground); text-align: left;
               box-shadow: 0 2px 8px rgba(0,0,0,.25); font-family: inherit; }
  .lanzadera:hover { filter: brightness(1.12); box-shadow: 0 3px 10px rgba(0,0,0,.35); }
  .lanzadera .titulo { display: block; font-size: .95rem; font-weight: 700; letter-spacing: .01em; }
  .lanzadera .sub { display: block; font-size: .74rem; opacity: .85; margin-top: .15rem; }
</style></head><body>
  <button class="lanzadera" id="lanzadera" title="Abre el panel local de Engram dentro del IDE">
    <span class="titulo">🧠 Panel completo</span>
    <span class="sub">Sparks · preferencias · estado — tabla, filtros y colmena</span>
  </button>
  <div class="search"><input id="q" type="text" placeholder="Buscar Sparks, topics, preferencias…" autofocus></div>
  <div class="status" id="status"></div>
  <div id="out"></div>
  <script nonce="${politica.nonce}" src="${escapeHtml(puente.toString())}"></script>
  <script nonce="${politica.nonce}">
    const puente = GrafoVista.puente;
    document.getElementById('lanzadera').addEventListener('click', () => puente.enviar({ type: 'abrirPanel' }));
    const q = document.getElementById('q');
    const out = document.getElementById('out');
    const status = document.getElementById('status');
    let t = null;
    function lanzar() {
      const query = q.value.trim();
      if (!query) { out.innerHTML = ''; status.textContent = ''; return; }
      status.textContent = 'buscando…';
      puente.enviar({ type: 'buscar', query });
    }
    q.addEventListener('input', () => { clearTimeout(t); t = setTimeout(lanzar, 300); });
    q.addEventListener('keydown', (e) => { if (e.key === 'Enter') { clearTimeout(t); lanzar(); } });

    function item(texto, sub, kind, payload) {
      const el = document.createElement('div');
      el.className = 'item';
      const m = document.createElement('span'); m.textContent = texto; el.appendChild(m);
      if (sub) { const s = document.createElement('span'); s.className = 'sub'; s.textContent = sub; el.appendChild(s); }
      el.addEventListener('click', () => puente.enviar({ type: 'abrir', kind, item: payload }));
      return el;
    }
    function grupo(titulo, filas) {
      if (!filas || !filas.length) return null;
      const g = document.createElement('div'); g.className = 'grupo';
      const h = document.createElement('h3'); h.textContent = titulo + ' (' + filas.length + ')'; g.appendChild(h);
      for (const f of filas) g.appendChild(item(f.texto, f.sub, f.kind, f.payload));
      return g;
    }
    puente.escuchar((m) => {
      if (!m || m.type !== 'resultados') return;
      out.innerHTML = '';
      const gr = m.grupos || {};
      const bloques = [
        grupo('Sparks', (gr.sparks || []).map((s) => ({ texto: s.trigger || '(sin trigger)', sub: s.topic || '', kind: 'spark', payload: s }))),
        grupo('Topics', (gr.topics || []).map((t) => ({ texto: t.topic, sub: String(t.n ?? ''), kind: 'topic', payload: t }))),
        grupo('Preferencias', (gr.prefs || []).map((p) => ({ texto: p.trigger || p.lesson || ('#' + p.id), sub: '#' + (p.id ?? '?'), kind: 'pref', payload: p }))),
        grupo('Health', (gr.checks || []).map((c) => ({ texto: c.label || c.id, sub: c.status || '', kind: 'check', payload: c }))),
      ].filter(Boolean);
      if (!bloques.length) { status.textContent = 'sin resultados'; return; }
      status.textContent = '';
      for (const b of bloques) out.appendChild(b);
    });
  </script>
</body></html>`;
  }
}

module.exports = { BuscarViewProvider };
