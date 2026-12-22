'use strict';
const vscode = require('vscode');
const { escapeHtml, fmtDate } = require('./util');
const { capaDe, agruparPorCapa, titulo, resumen, freno, abiertaDeEntrada } = require('./prefsCapas');
const { politicaWebview, jsonParaScript } = require('./politicaWebview');

// Webview PANEL editor de preferencias. Responsabilidad única: mostrar CADA preferencia
// (en un bloque plegable por capa) con su trigger y su lesson COMPLETOS (textarea, nada truncado — ese es el punto: en el
// árbol son ilegibles) y permitir crear/guardar/borrar. Patrón singleton (una sola
// pestaña) tomado de sparkPanel.js: vars --vscode-*, TODO el contenido escapado.
//
// No toca el core: recibe callbacks inyectados por la extensión (onSave/onDelete/onCreate),
// cada uno devuelve los datos FRESCOS ({ preferencias, capas }) para re-renderizar las tarjetas. Un
// callback que lanza (daemon caído) se traduce en un banner de error dentro del panel.
class PrefsEditorPanel {
  static _current = null;

  static show(datos, opts = {}) {
    const col = vscode.ViewColumn.Active || vscode.ViewColumn.One;
    if (PrefsEditorPanel._current) {
      PrefsEditorPanel._current._update(datos, opts);
      PrefsEditorPanel._current._panel.reveal(col);
      return PrefsEditorPanel._current;
    }
    const panel = vscode.window.createWebviewPanel(
      'engramPrefsEditor',
      'Preferencias — Engram',
      col,
      {
        enableScripts: true,
        retainContextWhenHidden: true,
        localResourceRoots: [vscode.Uri.joinPath(opts.extensionUri, 'src')],
      }
    );
    PrefsEditorPanel._current = new PrefsEditorPanel(panel);
    PrefsEditorPanel._current._update(datos, opts);
    return PrefsEditorPanel._current;
  }

  constructor(panel) {
    this._panel = panel;
    this._prefs = [];
    this._capas = undefined;
    // Lo que el usuario abrió o cerró, por nombre de capa: cada repintado rehace el documento.
    this._abiertas = new Map();
    this._focusId = null;
    this._cb = {};
    this._panel.onDidDispose(() => { PrefsEditorPanel._current = null; });
    this._panel.webview.onDidReceiveMessage((msg) => this._onMsg(msg));
  }

  _update(datos, { extensionUri, focusId, onSave, onDelete, onCreate } = {}) {
    this._extensionUri = extensionUri;
    this._cargar(datos);
    this._focusId = focusId != null ? focusId : null;
    const enfocada = this._prefs.find((p) => p && p.id === this._focusId);
    if (enfocada) this._abiertas.set(capaDe(enfocada), true);
    this._cb = { onSave, onDelete, onCreate };
    this._panel.webview.html = this._html();
  }

  _cargar(datos) {
    this._prefs = datos && Array.isArray(datos.preferencias) ? datos.preferencias : [];
    this._capas = datos ? datos.capas : undefined;
  }

  // Re-renderiza las tarjetas con datos frescos (tras una mutación). No cambia
  // los callbacks: reusa los que ya tiene el panel.
  refresh(datos) {
    this._cargar(datos);
    this._focusId = null; // tras refrescar no forzamos scroll a ninguna tarjeta.
    this._panel.webview.html = this._html();
  }

  async _onMsg(msg) {
    if (!msg || !msg.type) return;
    if (msg.type === 'capa') {
      this._abiertas.set(msg.nombre, msg.abierta === true);
      return;
    }
    try {
      let fresh = null;
      if (msg.type === 'save' && this._cb.onSave) {
        fresh = await this._cb.onSave({ id: msg.id, trigger: msg.trigger, lesson: msg.lesson });
      } else if (msg.type === 'delete' && this._cb.onDelete) {
        fresh = await this._cb.onDelete({ id: msg.id });
      } else if (msg.type === 'create' && this._cb.onCreate) {
        fresh = await this._cb.onCreate({ trigger: msg.trigger, lesson: msg.lesson });
      } else {
        return;
      }
      // Datos frescos → re-render. null = acción cancelada (p. ej. borrado sin confirmar):
      // solo desbloqueamos los botones sin recargar.
      if (fresh) this.refresh(fresh);
      else this._panel.webview.postMessage({ type: 'done' });
    } catch (e) {
      this._panel.webview.postMessage({ type: 'error', message: (e && e.message) || String(e) });
    }
  }

  _tarjeta(p) {
    const id = p && p.id != null ? p.id : null;
    if (id == null) return '';
    const fecha = p.updated_at ? fmtDate(p.updated_at) : (p.created_at ? fmtDate(p.created_at) : '');
    return `
    <div class="card" id="pref-${escapeHtml(id)}" data-id="${escapeHtml(id)}">
      <div class="head"><span class="hid">#${escapeHtml(id)}</span>${fecha ? `<span class="fecha">${escapeHtml(fecha)}</span>` : ''}</div>
      <label>Disparador</label>
      <textarea class="trigger" rows="2" data-orig="${escapeHtml(p.trigger || '')}">${escapeHtml(p.trigger || '')}</textarea>
      <label>Regla</label>
      <textarea class="lesson" rows="4" data-orig="${escapeHtml(p.lesson || '')}">${escapeHtml(p.lesson || '')}</textarea>
      <div class="actions">
        <button class="save" disabled>Guardar</button>
        <button class="del ghost">Borrar</button>
      </div>
    </div>`;
  }

  _bloque(grupo) {
    const guardado = this._abiertas.get(grupo.nombre);
    const abierta = guardado === undefined ? abiertaDeEntrada(grupo) : guardado;
    const aviso = freno(grupo);
    return `
    <details class="capa" data-capa="${escapeHtml(grupo.nombre)}"${abierta ? ' open' : ''}>
      <summary><span class="hid">${escapeHtml(titulo(grupo))}</span><span class="fecha"> · ${escapeHtml(resumen(grupo))}</span></summary>
      ${aviso ? `<p class="freno">${escapeHtml(aviso)}</p>` : ''}
      ${grupo.preferencias.map((p) => this._tarjeta(p)).join('')}
    </details>`;
  }

  _html() {
    const puente = this._panel.webview.asWebviewUri(
      vscode.Uri.joinPath(this._extensionUri, 'src', 'grafo', 'vista', 'puente.js'));
    const bloques = agruparPorCapa(this._prefs, this._capas).map((g) => this._bloque(g)).join('');
    const vacio = this._prefs.length ? '' : '<p class="empty">Aún no hay preferencias. Crea la primera abajo.</p>';
    const politica = politicaWebview(this._panel.webview.cspSource);
    return `<!DOCTYPE html><html lang="es"><head><meta charset="UTF-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
${politica.meta}
<style>
  body { font-family: var(--vscode-font-family); color: var(--vscode-foreground);
         background: var(--vscode-editor-background); padding: 1rem 1.2rem; line-height: 1.5;
         font-size: var(--vscode-font-size, 13px); }
  h1 { font-size: 1.15rem; margin: 0 0 .3rem; font-weight: 600; }
  .sub { color: var(--vscode-descriptionForeground); font-size: .82rem; margin-bottom: 1rem; }
  #err { display: none; margin: 0 0 1rem; padding: .6rem .8rem; border-radius: 6px;
         background: var(--vscode-inputValidation-errorBackground, #5a1d1d);
         border: 1px solid var(--vscode-inputValidation-errorBorder, #be1100);
         color: var(--vscode-foreground); }
  .card { border: 1px solid var(--vscode-panel-border); border-radius: 8px;
          padding: .8rem .9rem; margin-bottom: 1rem; background: var(--vscode-editorWidget-background, transparent); }
  .card.nueva { border-style: dashed; }
  .capa { margin-bottom: 1rem; }
  .capa summary { cursor: pointer; padding: .3rem 0; margin-bottom: .5rem; }
  .freno { color: var(--vscode-descriptionForeground); font-size: .78rem; margin: 0 0 .6rem; }
  .head { display: flex; justify-content: space-between; align-items: baseline; margin-bottom: .5rem; }
  .hid { font-weight: 600; }
  .fecha { color: var(--vscode-descriptionForeground); font-size: .78rem; }
  label { display: block; font-size: .72rem; text-transform: uppercase; letter-spacing: .05em;
          color: var(--vscode-descriptionForeground); margin: .5rem 0 .2rem; }
  textarea { width: 100%; box-sizing: border-box; resize: vertical; overflow: hidden;
             font-family: var(--vscode-font-family); font-size: var(--vscode-font-size, 13px);
             color: var(--vscode-input-foreground); background: var(--vscode-input-background);
             border: 1px solid var(--vscode-input-border, var(--vscode-panel-border));
             border-radius: 5px; padding: .45rem .55rem; line-height: 1.5; }
  textarea:focus { outline: 1px solid var(--vscode-focusBorder); border-color: var(--vscode-focusBorder); }
  .actions { margin-top: .6rem; display: flex; gap: .5rem; }
  button { font-family: inherit; font-size: .84rem; cursor: pointer; padding: .35rem .9rem; border-radius: 5px;
           border: 1px solid var(--vscode-button-border, transparent);
           background: var(--vscode-button-background); color: var(--vscode-button-foreground); }
  button:hover:not(:disabled) { background: var(--vscode-button-hoverBackground); }
  button:disabled { opacity: .5; cursor: default; }
  button.ghost { background: var(--vscode-button-secondaryBackground, transparent);
                 color: var(--vscode-button-secondaryForeground, var(--vscode-foreground));
                 border: 1px solid var(--vscode-panel-border); }
  button.ghost:hover:not(:disabled) { background: var(--vscode-button-secondaryHoverBackground, var(--vscode-list-hoverBackground)); }
  .empty { color: var(--vscode-descriptionForeground); }
  hr { border: none; border-top: 1px solid var(--vscode-panel-border); margin: 1.4rem 0 1rem; }
</style></head><body>
  <h1>Preferencias del usuario</h1>
  <div class="sub">El texto completo, editable. Guarda por tarjeta; los cambios van al corpus vía Engram.</div>
  <div id="err"></div>
  ${vacio}
  <div id="lista">${bloques}</div>
  <hr>
  <div class="card nueva" id="pref-nueva">
    <div class="head"><span class="hid">＋ Nueva preferencia</span></div>
    <div class="fecha">Se crea en las generales, que se cargan siempre.</div>
    <label>Disparador</label>
    <textarea class="trigger" rows="2" placeholder="Situación que dispara la preferencia…"></textarea>
    <label>Regla</label>
    <textarea class="lesson" rows="4" placeholder="La regla / preferencia concreta…"></textarea>
    <div class="actions"><button class="create" disabled>Crear preferencia</button></div>
  </div>
  <script nonce="${politica.nonce}" src="${escapeHtml(puente.toString())}"></script>
  <script nonce="${politica.nonce}">
    const puente = GrafoVista.puente;
    const errBox = document.getElementById('err');
    function mostrarError(m) { errBox.textContent = '⚠️ ' + m; errBox.style.display = 'block'; }
    function limpiarError() { errBox.style.display = 'none'; }

    // Autosize razonable: crece con el contenido (sin scroll interno).
    function autosize(ta) { ta.style.height = 'auto'; ta.style.height = (ta.scrollHeight + 2) + 'px'; }

    // Habilita Guardar solo si trigger o lesson cambiaron respecto a data-orig.
    function cambiada(card) {
      const t = card.querySelector('.trigger');
      const l = card.querySelector('.lesson');
      return t.value !== (t.dataset.orig || '') || l.value !== (l.dataset.orig || '');
    }

    for (const ta of document.querySelectorAll('textarea')) {
      autosize(ta);
      ta.addEventListener('input', () => {
        autosize(ta);
        const card = ta.closest('.card');
        const save = card.querySelector('.save');
        if (save) save.disabled = !cambiada(card);
        const create = card.querySelector('.create');
        if (create) {
          const t = card.querySelector('.trigger').value.trim();
          const l = card.querySelector('.lesson').value.trim();
          create.disabled = !(t && l);
        }
      });
    }

    // Una tarjeta dentro de un bloque cerrado no tiene alto: se ajusta al abrirlo. Y lo abierto se
    // avisa a la extensión, que rehace el documento tras cada cambio. toggle no burbujea: en captura.
    document.addEventListener('toggle', (ev) => {
      const bloque = ev.target;
      if (!bloque.dataset || !bloque.dataset.capa) return;
      if (bloque.open) for (const ta of bloque.querySelectorAll('textarea')) autosize(ta);
      puente.enviar({ type: 'capa', nombre: bloque.dataset.capa, abierta: bloque.open });
    }, true);

    document.getElementById('lista').addEventListener('click', (ev) => {
      const card = ev.target.closest('.card');
      if (!card) return;
      const id = Number(card.dataset.id);
      if (ev.target.classList.contains('save')) {
        limpiarError();
        card.querySelector('.save').disabled = true;
        puente.enviar({ type: 'save', id,
          trigger: card.querySelector('.trigger').value,
          lesson: card.querySelector('.lesson').value });
      } else if (ev.target.classList.contains('del')) {
        limpiarError();
        puente.enviar({ type: 'delete', id });
      }
    });

    document.querySelector('#pref-nueva .create').addEventListener('click', () => {
      limpiarError();
      const card = document.getElementById('pref-nueva');
      const btn = card.querySelector('.create');
      btn.disabled = true;
      puente.enviar({ type: 'create',
        trigger: card.querySelector('.trigger').value,
        lesson: card.querySelector('.lesson').value });
    });

    puente.escuchar((msg) => {
      const m = msg || {};
      if (m.type === 'error') {
        mostrarError(m.message || 'error desconocido');
        // Re-habilita los botones para reintentar.
        for (const b of document.querySelectorAll('button')) b.disabled = false;
      }
      // 'done' (acción cancelada): re-habilita sin recargar.
      if (m.type === 'done') {
        for (const c of document.querySelectorAll('.card')) {
          const save = c.querySelector('.save');
          if (save) save.disabled = !cambiada(c);
        }
      }
    });

    // Scroll a la tarjeta enfocada (si la extensión pasó un focusId).
    const focusId = ${jsonParaScript(this._focusId != null ? String(this._focusId) : null)};
    if (focusId) {
      const el = document.getElementById('pref-' + focusId);
      if (el) { el.scrollIntoView({ behavior: 'smooth', block: 'center' });
                el.querySelector('.lesson')?.focus(); }
    }
  </script>
</body></html>`;
  }
}

module.exports = { PrefsEditorPanel };
