'use strict';
const { escapeHtml } = require('../util');
const { normalizarClases } = require('./vista/estilo');

// Pestaña única «Mapa del corpus». Responsabilidad: pedir los datos al motor, repartirlos a la
// vista y recordar la leyenda. NO dibuja (eso es vista/), NO importa extension.js y NO conoce el
// core ni el contexto de la extensión: todo entra por inyección (`deps`), igual que en
// prefsEditor.js, para que el flujo se pruebe con dobles sin VS Code.
//
// `require('vscode')` solo ocurre dentro de `show` (único sitio que crea la pestaña): así el
// resto del fichero carga bajo `node --test`.

/** Tipo de webview (identifica la pestaña ante VS Code). */
const VIEW_TYPE = 'engramMapa';
const TITULO = 'Mapa del corpus';
/** Clave de `globalState` donde se recuerda la leyenda (qué clases de relación se pintan). */
const CLAVE_CLASES = 'sugoEngram.grafo.clases';
/** Scripts de la vista, EN ORDEN de carga (cada uno cuelga de `GrafoVista`). */
const SCRIPTS_VISTA = [
  'puente.js', 'estilo.js', 'luces.js', 'geometria.js', 'modelo.js',
  'dibujo.js', 'leyenda.js', 'interaccion.js', 'mapa.js', 'arranque.js'
];
const ESTILOS_VISTA = ['mapa.css'];
/**
 * Veces que se recarga seguidas porque la revisión caducó entre las dos peticiones. Con el corpus
 * cambiando sin parar el ciclo no tendría fin; pasado el tope se avisa en la vista en lugar de girar.
 */
const MAX_RECARGAS_POR_CADUCIDAD = 2;

/**
 * HTML de la página de la vista. Política de contenido: solo scripts y estilos servidos por el
 * propio paquete (`cspSource`); ningún script, estilo ni manejador en línea.
 *
 * @param {{cspSource: string, scripts: string[], estilos: string[]}} p URIs ya resueltas con
 *        `asWebviewUri`, en orden de carga.
 * @returns {string}
 */
function construirHtml({ cspSource, scripts, estilos }) {
  const csp = `default-src 'none'; style-src ${cspSource}; script-src ${cspSource};`;
  const enlaces = estilos.map((u) => `<link rel="stylesheet" href="${escapeHtml(u)}">`).join('\n');
  const etiquetas = scripts.map((u) => `<script src="${escapeHtml(u)}"></script>`).join('\n');
  return `<!DOCTYPE html>
<html lang="es">
<head>
<meta charset="UTF-8">
<meta http-equiv="Content-Security-Policy" content="${csp}">
<title>${TITULO}</title>
${enlaces}
</head>
<body>
<div id="grafo"></div>
${etiquetas}
</body>
</html>`;
}

class GrafoPanel {
  static _current = null;

  /**
   * Abre (o trae al frente) la pestaña única del mapa.
   *
   * @param {Object} deps Dependencias inyectadas.
   * @param {import('vscode').ExtensionContext} deps.context Para `globalState` y `extensionUri`.
   * @param {(metodo: string, params: Object) => Promise<*>} deps.admin Es `core.admin`.
   * @param {() => string[]} deps.carpetas Rutas absolutas de las carpetas de trabajo abiertas
   *        (función, no lista: pueden cambiar entre una carga y otra).
   * @param {(id: number) => (Promise<void>|void)} deps.abrirDetalle Abre el detalle del Spark por su id.
   * @param {(texto: string) => void} [deps.log] Canal de registro de la extensión.
   * @returns {GrafoPanel}
   */
  static show(deps) {
    const vscode = require('vscode');
    if (GrafoPanel._current) {
      GrafoPanel._current._panel.reveal();
      return GrafoPanel._current;
    }
    const raiz = vscode.Uri.joinPath(deps.context.extensionUri, 'src', 'grafo', 'vista');
    const panel = vscode.window.createWebviewPanel(
      VIEW_TYPE,
      TITULO,
      vscode.ViewColumn.Active || vscode.ViewColumn.One,
      // retainContextWhenHidden: un mapa de miles de puntos no debe repintarse ni recargarse al
      // cambiar de pestaña.
      { enableScripts: true, retainContextWhenHidden: true, localResourceRoots: [raiz] }
    );
    const uri = (nombre) => panel.webview.asWebviewUri(vscode.Uri.joinPath(raiz, nombre)).toString();
    panel.webview.html = construirHtml({
      cspSource: panel.webview.cspSource,
      scripts: SCRIPTS_VISTA.map(uri),
      estilos: ESTILOS_VISTA.map(uri)
    });
    GrafoPanel._current = new GrafoPanel(panel, deps);
    return GrafoPanel._current;
  }

  /**
   * @param {{webview: {postMessage: Function, onDidReceiveMessage: Function}, onDidDispose: Function}} panel
   *        Panel de VS Code (o un doble con esa forma).
   * @param {Object} deps Ver {@link GrafoPanel.show}.
   */
  constructor(panel, deps) {
    this._panel = panel;
    this._deps = deps;
    // Generación de la carga vigente: descarta respuestas de una carga que otra ya sustituyó.
    this._gen = 0;
    this._panel.onDidDispose(() => { GrafoPanel._current = null; });
    this._panel.webview.onDidReceiveMessage((msg) => this._onMsg(msg));
  }

  _post(msg) {
    return this._panel.webview.postMessage(msg);
  }

  _log(texto) {
    if (typeof this._deps.log === 'function') this._deps.log(texto);
  }

  /**
   * Mensajes de la vista (protocolo en vista/puente.js).
   * @param {{type: string}} msg
   * @returns {Promise<void>}
   */
  async _onMsg(msg) {
    if (!msg) return;
    if (msg.type === 'listo' || msg.type === 'recargar') {
      await this.cargar();
    } else if (msg.type === 'clases') {
      await this._deps.context.globalState.update(CLAVE_CLASES, normalizarClases(msg.clases));
    } else if (msg.type === 'abrirDetalle' && Number.isInteger(msg.id)) {
      try { await this._deps.abrirDetalle(msg.id); }
      catch (e) { this._log(`abrir detalle del Spark ${msg.id} falló: ${(e && e.message) || e}`); }
    }
  }

  /**
   * Carga el mapa: `admin.grafo` y primer dibujo; DESPUÉS `admin.grafoEntidad` (pesa tanto como
   * todo lo demás junto y no hace falta para el primer dibujo). Si el motor falla la vista lo dice
   * y ofrece reintentar: nunca queda en blanco.
   *
   * @param {number} [recargasPorCaducidad=0] Uso interno: recargas seguidas por revisión caducada.
   * @returns {Promise<void>}
   */
  async cargar(recargasPorCaducidad = 0) {
    const gen = ++this._gen;
    this._post({ type: 'cargando' });
    let datos;
    try {
      datos = await this._deps.admin('grafo', { carpetas: this._deps.carpetas() });
    } catch (e) {
      if (gen === this._gen) this._post({ type: 'error', mensaje: `El motor no ha respondido: ${(e && e.message) || e}` });
      return;
    }
    if (gen !== this._gen) return;
    if (!datos || !Array.isArray(datos.nodos) || typeof datos.revision !== 'string') {
      this._post({ type: 'error', mensaje: 'El motor ha devuelto una respuesta que el mapa no entiende.' });
      return;
    }
    this._post({
      type: 'datos',
      datos,
      clases: normalizarClases(this._deps.context.globalState.get(CLAVE_CLASES))
    });
    await this._cargarEntidad(datos.revision, gen, recargasPorCaducidad);
  }

  /**
   * Segunda petición, en segundo plano respecto al primer dibujo.
   * @param {string} revision Revisión a la que pertenecen los índices ya enviados a la vista.
   * @param {number} gen Generación de la carga que la pide.
   * @param {number} recargas Recargas seguidas por caducidad hasta ahora.
   * @returns {Promise<void>}
   */
  async _cargarEntidad(revision, gen, recargas) {
    let r;
    try {
      r = await this._deps.admin('grafoEntidad', { revision });
    } catch (e) {
      // No es fatal: el mapa ya está dibujado con las tres clases fuertes.
      this._log(`mapa: las relaciones por entidad no han llegado: ${(e && e.message) || e}`);
      return;
    }
    if (gen !== this._gen) return;
    if (r && r.caducado === true) {
      // La revisión cambió entre las dos peticiones: los índices ya no valen, se recarga entera.
      if (recargas >= MAX_RECARGAS_POR_CADUCIDAD) {
        this._post({ type: 'error', mensaje: 'El corpus está cambiando mientras se lee el mapa. Pulsa Reintentar.' });
        return;
      }
      await this.cargar(recargas + 1);
      return;
    }
    if (r && Array.isArray(r.entidad)) this._post({ type: 'entidad', revision: r.revision, entidad: r.entidad });
  }
}

module.exports = {
  GrafoPanel, construirHtml, VIEW_TYPE, TITULO, CLAVE_CLASES, SCRIPTS_VISTA, ESTILOS_VISTA
};
