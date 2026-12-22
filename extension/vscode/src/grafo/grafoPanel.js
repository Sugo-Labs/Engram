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
/** Ajuste del usuario que activa o para la animación del pintor con GPU (activada de fábrica). */
const AJUSTE_ANIMACION = 'grafo.animacion';
/**
 * Scripts de la vista, EN ORDEN de carga (cada uno cuelga de `GrafoVista`). camara.js va antes de
 * geometria.js, dibujo.js y pintor.js (que le piden la perspectiva); pintorGpu.js va antes
 * que pintor.js (que lo usa) y su módulo wasm cuelga de la carpeta `pintor/` a su lado, que no es un
 * script de la lista: lo importa él mismo y lo construye scripts/construir-pintor.js.
 */
const SCRIPTS_VISTA = [
  'puente.js', 'estilo.js', 'paleta.js', 'luces.js', 'camara.js', 'geometria.js', 'modelo.js',
  'dibujo.js', 'pintorGpu.js', 'pintor.js', 'leyenda.js', 'etiqueta.js', 'interaccion.js', 'mapa.js', 'arranque.js'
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
 * Para el pintor con GPU se abre lo justo y nada más: `'wasm-unsafe-eval'` en `script-src` (sin él el
 * navegador no compila el módulo; no habilita `eval` de JavaScript) y `connect-src` solo del propio
 * origen de la vista, que es desde donde se descarga el `.wasm`. El módulo no hace red ni toca disco.
 *
 * @param {{cspSource: string, scripts: string[], estilos: string[]}} p URIs ya resueltas con
 *        `asWebviewUri`, en orden de carga.
 * @returns {string}
 */
function construirHtml({ cspSource, scripts, estilos }) {
  const csp = `default-src 'none'; style-src ${cspSource}; script-src ${cspSource} 'wasm-unsafe-eval'; connect-src ${cspSource};`;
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
   * @param {() => boolean} [deps.animacion] Valor del ajuste `sugoEngram.grafo.animacion`; por defecto
   *        se lee de la configuración de VS Code.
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
    // El ajuste de animación se lee de la configuración salvo que lo inyecte quien abre (pruebas).
    const conAjustes = {
      animacion: () => vscode.workspace.getConfiguration('sugoEngram').get(AJUSTE_ANIMACION, true),
      ...deps
    };
    GrafoPanel._current = new GrafoPanel(panel, conAjustes);
    // Un cambio del ajuste llega a la vista abierta sin recargar nada. Se suelta con la pestaña.
    const cambio = vscode.workspace.onDidChangeConfiguration((e) => {
      if (e.affectsConfiguration(`sugoEngram.${AJUSTE_ANIMACION}`) && GrafoPanel._current) GrafoPanel._current._enviarAjustes();
    });
    panel.onDidDispose(() => cambio.dispose());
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
   * Manda a la vista los ajustes del usuario que la afectan (hoy, solo la animación). Se envía
   * antes de los datos y cada vez que el ajuste cambia: la vista no lee la configuración de VS Code.
   * @returns {Thenable<boolean>|Promise<boolean>}
   */
  _enviarAjustes() {
    const animacion = typeof this._deps.animacion === 'function' ? this._deps.animacion() !== false : true;
    return this._post({ type: 'ajustes', animacion });
  }

  /**
   * Mensajes de la vista (protocolo en vista/puente.js).
   * @param {{type: string}} msg
   * @returns {Promise<void>}
   */
  async _onMsg(msg) {
    if (!msg) return;
    if (msg.type === 'listo' || msg.type === 'recargar') {
      this._enviarAjustes();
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
      const prefijo = e && e.sinRespuesta ? 'El motor no ha respondido: ' : '';
      if (gen === this._gen) this._post({ type: 'error', mensaje: `${prefijo}${(e && e.message) || e}` });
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
      if (gen === this._gen) this._post({ type: 'sinEntidad', revision });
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
    else this._post({ type: 'sinEntidad', revision });
  }
}

module.exports = {
  GrafoPanel, construirHtml, VIEW_TYPE, TITULO, CLAVE_CLASES, SCRIPTS_VISTA, ESTILOS_VISTA
};
