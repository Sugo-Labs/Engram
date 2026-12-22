'use strict';
const vscode = require('vscode');
const fs = require('fs');
const path = require('path');
const { politicaWebview } = require('./politicaWebview');

// Editor de «Ajustes del motor» sobre el `.env` real.
// ─────────────────────────────────────────────────────────────────────────────
// DECISIÓN ARQUITECTÓNICA (spec 2026-07-17): las variables del motor NO se
// duplican como settings de VS Code. El `.env` del proyecto es la ÚNICA fuente de
// verdad — el daemon lo lee al arrancar; tener también settings de VS Code crearía
// DOS fuentes que derivan (drift) y habría que decidir cuál gana. En su lugar, la
// extensión ofrece un EDITOR sobre el `.env` real.
//
// DE DÓNDE SALE EL CATÁLOGO (cambio de 0.9.0, causa raíz del pendiente #1279): hasta
// 0.8.2 esta vista se fabricaba su propio catálogo parseando `.env.example` — un
// SEGUNDO catálogo, escrito a mano, que envejecía solo y que no sabía nada de niveles
// de edición, secretos ni validación. El motor tiene desde 4.12.0 un catálogo REAL
// (`src/env-catalog.js`: 127 variables con tipo, default leído del código, descripción,
// recomendación y nivel de edición) y ahora se consume por IPC (`admin.env` /
// `admin.envSet`) en vez de reinventarlo. El `.env.example` quedó como plantilla mínima
// con un puntero: ya no es catálogo de nadie.
//
// POR QUÉ IPC Y NO EL REST DEL PANEL: el REST es opt-in (ENGRAM_HTTP, apagado por
// defecto), así que una instalación normal no lo tiene levantado. El canal IPC del
// daemon sí está siempre ahí, y es el que ya usa el resto de la extensión.
//
// DI estricto (patrón de prefsEditor.js): esta vista NO importa el core. Recibe los
// datos ya proyectados + callbacks inyectados (onGuardar/onReiniciar/onAvanzadas).
// La presentación vive en `media/envEditor.css` y `media/envEditor.webview.js`, que se
// inyectan tal cual en la página (ver el porqué en la cabecera de ese script).

/** Recursos de la vista, relativos a la raíz de la extensión. */
const MEDIA = path.join(__dirname, '..', 'media');

/**
 * Lee un recurso de `media/`. Si faltase (empaquetado incompleto), se devuelve cadena vacía y la
 * página se degrada en vez de reventar la extensión entera al abrir el editor.
 * @param {string} nombre Fichero dentro de media/.
 * @returns {string}
 */
function leerMedia(nombre) {
    try { return fs.readFileSync(path.join(MEDIA, nombre), 'utf8'); }
    catch { return ''; }
}

class EnvEditorPanel {
    static _current = null;

    /**
     * Abre (o reenfoca) el editor con el catálogo proyectado del motor.
     *
     * @param {{vars: Array<Object>, grupos: Array<string>, envPath: string, avanzadas: boolean,
     *          error: (string|undefined)}} datos Respuesta de `admin.env` + el estado recordado
     *        del interruptor de avanzadas. Con `error` la vista lo enseña y pinta lista vacía.
     * @param {Object} [opts] Callbacks inyectados (la vista no toca el core).
     * @param {(cambios: Array<{key: string, value: *}>) => Promise<Array<Object>>} [opts.onGuardar]
     *        Aplica los cambios y devuelve las filas FRESCAS que responde el motor. Si lanza, su
     *        mensaje se enseña en la vista y las filas afectadas vuelven a su estado anterior.
     * @param {() => Promise<Object|undefined>} [opts.onReiniciar] Reinicia el daemon (es lo que
     *        APLICA los ajustes) y devuelve, si puede, los datos frescos para repintar.
     * @param {(valor: boolean) => void} [opts.onAvanzadas] Recuerda el interruptor entre sesiones.
     * @returns {EnvEditorPanel}
     */
    static show(datos, opts = {}) {
        const col = vscode.ViewColumn.Active || vscode.ViewColumn.One;
        if (EnvEditorPanel._current) {
            EnvEditorPanel._current._update(datos, opts);
            EnvEditorPanel._current._panel.reveal(col);
            return EnvEditorPanel._current;
        }
        const panel = vscode.window.createWebviewPanel(
            'engramEnvEditor',
            'Ajustes del motor — Engram',
            col,
            { enableScripts: true, retainContextWhenHidden: true }
        );
        EnvEditorPanel._current = new EnvEditorPanel(panel);
        EnvEditorPanel._current._update(datos, opts);
        return EnvEditorPanel._current;
    }

    constructor(panel) {
        this._panel = panel;
        this._datos = { vars: [], grupos: [], envPath: '', avanzadas: false };
        this._cb = {};
        this._panel.onDidDispose(() => { EnvEditorPanel._current = null; });
        this._panel.webview.onDidReceiveMessage((msg) => this._onMsg(msg));
    }

    /**
     * Fija datos y callbacks y (re)pinta la página. Los datos NO se mandan aquí: el script de la
     * página todavía no existe cuando se asigna el HTML, así que es él quien los pide con un
     * mensaje `listo` en cuanto arranca (evita la carrera clásica del webview vacío).
     */
    _update(datos, { onGuardar, onReiniciar, onAvanzadas } = {}) {
        this._datos = this._normalizar(datos);
        this._cb = { onGuardar, onReiniciar, onAvanzadas };
        this._panel.webview.html = this._html();
    }

    /** Rellena los huecos de una respuesta incompleta (daemon caído): la vista nunca recibe undefined. */
    _normalizar(datos) {
        const d = datos && typeof datos === 'object' ? datos : {};
        return {
            vars: Array.isArray(d.vars) ? d.vars : [],
            grupos: Array.isArray(d.grupos) ? d.grupos : [],
            envPath: typeof d.envPath === 'string' ? d.envPath : '',
            avanzadas: d.avanzadas === true,
            error: typeof d.error === 'string' ? d.error : undefined,
        };
    }

    async _onMsg(msg) {
        if (!msg || !msg.type) return;
        const enviar = (m) => this._panel.webview.postMessage(m);

        if (msg.type === 'listo') {
            enviar(Object.assign({ type: 'datos' }, this._datos));
            return;
        }

        if (msg.type === 'guardar') {
            const cambios = Array.isArray(msg.cambios) ? msg.cambios : [];
            if (!cambios.length || !this._cb.onGuardar) { enviar({ type: 'filas', vars: [] }); return; }
            try {
                const frescas = await this._cb.onGuardar(cambios);
                const lista = Array.isArray(frescas) ? frescas : [];
                // El modelo del host se queda con la última verdad del motor: si la pestaña se
                // re-pinta (reveal, cambio de callbacks) no debe volver al valor viejo.
                for (const fresca of lista) {
                    const i = this._datos.vars.findIndex((v) => v.key === fresca.key);
                    if (i !== -1) this._datos.vars[i] = fresca;
                }
                enviar({ type: 'filas', vars: lista });
            } catch (e) {
                // Un rechazo del motor (secreto, nivel motor, valor inválido) o un daemon caído:
                // se enseña SU mensaje y las filas afectadas se liberan para no dejarlas colgadas.
                enviar({ type: 'error', message: (e && e.message) || String(e), keys: cambios.map((c) => c.key) });
            }
            return;
        }

        if (msg.type === 'reiniciar' && this._cb.onReiniciar) {
            try {
                const frescos = await this._cb.onReiniciar();
                // Tras el reinicio el daemon YA ha leído el fichero: los avisos de «pendiente de
                // reinicio» solo se apagan con datos nuevos, así que se re-listan si se puede.
                if (frescos) this._datos = this._normalizar(Object.assign(
                    { avanzadas: this._datos.avanzadas }, frescos,
                ));
                enviar(Object.assign({ type: 'datos' }, this._datos));
            } catch (e) {
                enviar({ type: 'error', message: (e && e.message) || String(e), keys: [] });
            }
            return;
        }

        if (msg.type === 'avanzadas') {
            this._datos.avanzadas = msg.valor === true;
            if (this._cb.onAvanzadas) this._cb.onAvanzadas(this._datos.avanzadas);
        }
    }

    /**
     * Esqueleto de la página. Solo el armazón: la lista la construye el script con el DOM a partir
     * de los datos que pide al arrancar, así que aquí no se interpola NADA del catálogo (ni hace
     * falta escapar nada).
     * @returns {string}
     */
    _html() {
        const politica = politicaWebview(this._panel.webview.cspSource);
        return [
            '<!DOCTYPE html><html lang="es"><head><meta charset="UTF-8">',
            '<meta name="viewport" content="width=device-width, initial-scale=1.0">',
            politica.meta,
            '<title>Ajustes del motor</title>',
            '<style>', leerMedia('envEditor.css'), '</style>',
            '</head><body>',
            '  <h1>Ajustes del motor</h1>',
            '  <div class="sub">Editas el <code>.env</code> real del motor, su <strong>única fuente de verdad</strong>',
            '    (no hay settings duplicados en VS Code). El catálogo, los valores por defecto y las validaciones',
            '    los sirve el propio motor: <code id="ruta"></code></div>',
            '  <div id="err" hidden></div>',
            '  <div id="reinicio" hidden></div>',
            '  <div class="barra">',
            '    <input type="search" id="busqueda" placeholder="Buscar variable, descripción u opción…" aria-label="Buscar">',
            '    <label><input type="checkbox" id="avanzadas"> Mostrar avanzadas y del motor</label>',
            '    <span id="contador"></span>',
            '  </div>',
            '  <div id="listado"></div>',
            `<script nonce="${politica.nonce}">`, leerMedia('envEditor.webview.js'), '</script>',
            '</body></html>',
        ].join('\n');
    }
}

module.exports = { EnvEditorPanel };
