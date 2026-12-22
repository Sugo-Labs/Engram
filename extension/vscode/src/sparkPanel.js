'use strict';
const vscode = require('vscode');
const { escapeHtml, fmtDate } = require('./util');
const { politicaWebview } = require('./politicaWebview');

// Webview de detalle de un Spark. Responsabilidad única: renderizar (trigger, lesson,
// evidence, topic, badges, fechas) en HTML tematizado con vars --vscode-*. TODO el
// contenido se escapa (viene del corpus del usuario). Única acción opcional cableada por
// la extensión: compartir/retirar de la Colmena (onShare).
//
// NOTA (0.8.0): se retiró el disparador manual de mark_useful (botones «👍 Útil / 👎 No
// útil»). El termómetro mark_useful debe nacer del USO REAL del agente (señal N2 del lazo
// de auto-regulación): un click de navegación humana contamina la métrica que gobierna ese
// lazo. La tool MCP mark_useful sigue intacta — solo desaparece el disparador de la UI.
class SparkPanel {
  // Reutiliza un único panel para no acumular pestañas.
  static _current = null;

  static show(spark, { onShare } = {}) {
    const col = vscode.ViewColumn.Beside;
    if (SparkPanel._current) {
      SparkPanel._current._update(spark, { onShare });
      SparkPanel._current._panel.reveal(col);
      return SparkPanel._current;
    }
    const panel = vscode.window.createWebviewPanel(
      'engramSparkDetalle',
      'Spark',
      col,
      { enableScripts: true, retainContextWhenHidden: true }
    );
    SparkPanel._current = new SparkPanel(panel);
    SparkPanel._current._update(spark, { onShare });
    return SparkPanel._current;
  }

  constructor(panel) {
    this._panel = panel;
    this._onShare = null;
    this._spark = null;
    this._panel.onDidDispose(() => { SparkPanel._current = null; });
    this._panel.webview.onDidReceiveMessage((msg) => {
      if (!msg || !this._spark) return;
      if (msg.type === 'share' && this._onShare) {
        // Delegamos el cambio de visibilidad; la extensión refresca y re-renderiza.
        Promise.resolve(this._onShare(this._spark, msg.visibility))
          .catch((e) => vscode.window.showErrorMessage(`compartir falló: ${e.message || e}`));
      }
    });
  }

  _update(spark, { onShare } = {}) {
    this._spark = spark || {};
    this._onShare = onShare || null;
    this._panel.title = `Spark #${spark && spark.id != null ? spark.id : '?'}`;
    this._panel.webview.html = this._html(this._spark, { showShare: !!onShare });
  }

  _row(label, value) {
    if (value == null || value === '') return '';
    return `<div class="row"><div class="k">${escapeHtml(label)}</div>` +
           `<div class="v">${escapeHtml(value)}</div></div>`;
  }

  _seccion(titulo, valor) {
    if (valor == null || valor === '') return '';
    return `<section><h2>${escapeHtml(titulo)}</h2><div class="block">${escapeHtml(valor)}</div></section>`;
  }

  // Sección «Consultas»: recall_count locales (+ último recall) y, si el Spark ha servido a
  // la colmena, la lista de entregas federadas (a quién y cuándo, vía core.serves → s._serves).
  // Si nunca se sirvió, lo dice explícitamente. NADA inventado: solo lo que trae el Spark.
  _consultasSeccion(s) {
    const locales = s.recall_count != null ? Number(s.recall_count) : null;
    const lastRec = s.last_recalled_at_iso ? fmtDate(Date.parse(s.last_recalled_at_iso))
      : (s.last_recalled_at ? fmtDate(s.last_recalled_at) : '');
    const serves = Array.isArray(s._serves) ? s._serves : [];
    const nHive = serves.length || Number(s.hive_serves || 0);

    const filas = [];
    filas.push(`<div class="row"><div class="k">Recall local</div><div class="v">`
      + `${locales != null ? escapeHtml(locales) : '—'}`
      + `${lastRec ? ' · último ' + escapeHtml(lastRec) : ''}</div></div>`);

    if (serves.length) {
      const items = serves.map((e) => {
        const owner = e.to_owner || 'peer anónimo';
        const fecha = e.served_at ? fmtDate(e.served_at) : '';
        return `<li>${escapeHtml(owner)}${fecha ? ' · ' + escapeHtml(fecha) : ''}</li>`;
      }).join('');
      filas.push(`<div class="row"><div class="k">Colmena</div><div class="v">`
        + `${escapeHtml(nHive)} entrega(s) federada(s):<ul class="serves">${items}</ul></div></div>`);
    } else if (nHive > 0) {
      filas.push(`<div class="row"><div class="k">Colmena</div><div class="v">`
        + `${escapeHtml(nHive)} entrega(s) federada(s)</div></div>`);
    } else {
      filas.push(`<div class="row"><div class="k">Colmena</div><div class="v">nunca servido a la colmena</div></div>`);
    }
    return `<section><h2>Consultas</h2><div class="meta">${filas.join('')}</div></section>`;
  }

  _html(s, { showShare }) {
    const created = s.created_at_iso ? fmtDate(Date.parse(s.created_at_iso)) : (s.created_at ? fmtDate(s.created_at) : '');
    const updated = s.updated_at_iso ? fmtDate(Date.parse(s.updated_at_iso)) : (s.updated_at ? fmtDate(s.updated_at) : '');
    const esTeam = s.visibility === 'team';

    // Badges de cabecera: visibilidad + importancia (si viene).
    const badges = [];
    badges.push(`<span class="badge ${esTeam ? 'team' : 'priv'}">${esTeam ? '🐝 Colmena' : '🔒 Privado'}</span>`);
    if (s.importance != null) badges.push(`<span class="badge">imp ${escapeHtml(s.importance)}</span>`);
    if (s.topic) badges.push(`<span class="badge topic">${escapeHtml(s.topic)}</span>`);

    // Botón de compartición coherente con la visibilidad actual (compartir si privado, retirar si team).
    const shareBtn = showShare
      ? `<button data-share="${esTeam ? 'private' : 'team'}">${esTeam ? '🔒 Retirar de la Colmena' : '🐝 Compartir con la Colmena'}</button>`
      : '';
    const acciones = shareBtn ? `<div class="actions">${shareBtn}</div>` : '';

    const politica = politicaWebview(this._panel.webview.cspSource);

    return `<!DOCTYPE html><html lang="es"><head><meta charset="UTF-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
${politica.meta}
<style>
  :root { --gap: 1rem; }
  body { font-family: var(--vscode-font-family); color: var(--vscode-foreground);
         background: var(--vscode-editor-background); padding: 1.1rem 1.3rem; line-height: 1.55;
         font-size: var(--vscode-font-size, 13px); }
  header { border-bottom: 1px solid var(--vscode-panel-border); padding-bottom: .8rem; margin-bottom: var(--gap); }
  h1 { font-size: 1.15rem; margin: 0 0 .5rem; font-weight: 600; }
  .id { color: var(--vscode-descriptionForeground); font-size: .82rem; margin-bottom: .5rem; }
  .badges { display: flex; flex-wrap: wrap; gap: .4rem; }
  .badge { font-size: .72rem; padding: .12rem .5rem; border-radius: 10px; letter-spacing: .02em;
           background: var(--vscode-badge-background); color: var(--vscode-badge-foreground); }
  .badge.team { background: var(--vscode-testing-iconPassed, #2ea043); color: #fff; }
  .badge.priv { background: var(--vscode-input-background); color: var(--vscode-descriptionForeground);
                border: 1px solid var(--vscode-panel-border); }
  .badge.topic { background: transparent; color: var(--vscode-textLink-foreground);
                 border: 1px solid var(--vscode-textLink-foreground); }
  section { margin-bottom: var(--gap); }
  section h2 { font-size: .74rem; text-transform: uppercase; letter-spacing: .06em;
               color: var(--vscode-descriptionForeground); margin: 0 0 .35rem; font-weight: 600; }
  .block { white-space: pre-wrap; padding: .7rem .8rem; border-radius: 6px;
           background: var(--vscode-textCodeBlock-background);
           border: 1px solid var(--vscode-panel-border); }
  .meta { display: grid; gap: .1rem; }
  .row { display: flex; gap: .6rem; font-size: .84rem; padding: .18rem 0; }
  .row .k { color: var(--vscode-descriptionForeground); min-width: 6.5rem; }
  ul.serves { margin: .25rem 0 0; padding-left: 1.1rem; }
  ul.serves li { font-size: .82rem; }
  .actions { margin-top: 1.2rem; display: flex; flex-wrap: wrap; gap: .5rem;
             border-top: 1px solid var(--vscode-panel-border); padding-top: 1rem; }
  button { font-family: inherit; font-size: .84rem; cursor: pointer; padding: .4rem .9rem; border-radius: 5px;
           border: 1px solid var(--vscode-button-border, transparent);
           background: var(--vscode-button-background); color: var(--vscode-button-foreground); }
  button:hover { background: var(--vscode-button-hoverBackground); }
</style></head><body>
  <header>
    <h1>${escapeHtml(s.trigger || '(sin trigger)')}</h1>
    <div class="id">#${escapeHtml(s.id != null ? s.id : '?')}${s.sector ? ' · ' + escapeHtml(s.sector) : ''}</div>
    <div class="badges">${badges.join('')}</div>
  </header>
  ${this._seccion('Lesson', s.lesson)}
  ${this._seccion('Evidence', s.evidence)}
  ${this._consultasSeccion(s)}
  <section><h2>Metadatos</h2><div class="meta">
    ${this._row('Topic', s.topic)}
    ${this._row('Sector', s.sector)}
    ${this._row('Proyecto', s.project_scope)}
    ${this._row('Useful sum', s.useful_sum)}
    ${this._row('Creado', created)}
    ${this._row('Actualizado', updated)}
  </div></section>
  ${acciones}
  <script nonce="${politica.nonce}">
    const vscode = acquireVsCodeApi();
    for (const b of document.querySelectorAll('button[data-share]')) {
      b.addEventListener('click', () => vscode.postMessage({ type: 'share', visibility: b.dataset.share }));
    }
  </script>
</body></html>`;
  }
}

module.exports = { SparkPanel };
