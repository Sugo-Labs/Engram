'use strict';
/*
 * Anfitrión WEB de la vista del mapa: hace en el navegador lo que GrafoPanel (extensión de VS Code)
 * hace allí, con el MISMO protocolo de mensajes (documentado en vista/puente.js, su dueño):
 *   vista -> anfitrión: listo, recargar, clases, abrirDetalle
 *   anfitrión -> vista: ajustes, cargando, datos, entidad, sinEntidad, error
 * La vista no se toca: este fichero define acquireVsCodeApi ANTES de que puente.js se cargue, y
 * puente.js envía sus mensajes aquí y recoge aquí los del anfitrión, por llamada directa: en esta
 * página nadie atiende eventos message, así que otra ventana no puede hacerse pasar por el anfitrión.
 *
 * Es la segunda implementación del mismo guion de carga que grafoPanel.js. No se comparte código
 * con él a propósito (esta carga cuelga de fetch y aquella de la inyección de VS Code), pero NO
 * puede divergir en silencio: web/panel/test/anfitrionWeb.test.js pasa los mismos escenarios por
 * los dos y compara lo que cada uno manda a la vista y pide al motor, y cruza los tipos de mensaje
 * que atienden. Cambiar el protocolo exige cambiar los dos.
 *
 * Dependencias por inyección (como GrafoPanel) para probarlo sin navegador. Solo instalar toca
 * el navegador, y solo se ejecuta cuando este fichero se carga como script de página.
 */
(function (g) {
    'use strict';

    /** Clave de localStorage donde se recuerda la leyenda (qué clases de relación se pintan). */
    var CLAVE_CLASES_WEB = 'engram.mapa.clases';
    /** Mensajes de la vista que se atienden; la prueba los cruza con los de GrafoPanel. */
    var TIPOS_ATENDIDOS = ['listo', 'recargar', 'clases', 'abrirDetalle'];
    /**
     * Veces que se recarga seguidas porque la revisión caducó entre las dos peticiones. Con el corpus
     * cambiando sin parar el ciclo no tendría fin; pasado el tope se avisa en la vista (mismo valor
     * que en grafoPanel.js).
     */
    var MAX_RECARGAS_POR_CADUCIDAD = 2;
    var RUTA_MAPA = '/api/mapa';
    var RUTA_ENTIDAD = '/api/mapa/entidad';
    var SIN_PANEL = 'El mapa solo funciona dentro del Panel local. Ábrelo con engram panel.';

    /**
     * Crea el anfitrión.
     *
     * @param {Object} deps
     * @param {(ruta: string, cuerpo: Object) => Promise<*>} deps.pedir POST JSON a la API del panel
     *        (lleva la sesión). null si la página se abrió suelta, sin el panel: la vista lo dirá. Su
     *        error lleva sinRespuesta: true cuando no hubo respuesta.
     * @param {() => string[]} deps.carpetas Carpetas de trabajo con las que se abrió el panel.
     * @param {(msg: Object) => void} deps.emitir Entrega un mensaje a la vista.
     * @param {(id: number) => void} deps.abrirSpark Lleva al Spark id en la pestaña Sparks.
     * @param {() => (Object|undefined)} deps.leerClases Leyenda recordada (cruda).
     * @param {(clases: Object) => void} deps.guardarClases Recuerda la leyenda.
     * @param {(crudo: *) => Object} deps.normalizarClases La de vista/estilo.js (su dueño).
     * @param {(texto: string) => void} [deps.log] Registro opcional.
     * @returns {{alMensaje: (msg: Object) => Promise<void>}}
     */
    function crearAnfitrion(deps) {
        // Generación de la carga vigente: descarta respuestas de una carga que otra ya sustituyó.
        var gen = 0;

        function log(texto) {
            if (typeof deps.log === 'function') deps.log(texto);
        }

        function mensajeDe(e) {
            return (e && e.message) || e;
        }

        /** El porqué de una carga fallida: con respuesta, su mensaje ya lo dice todo. */
        function avisoDeFallo(e) {
            return (e && e.sinRespuesta ? 'El motor no ha respondido: ' : '') + mensajeDe(e);
        }

        /**
         * Carga el mapa: /api/mapa y primer dibujo; DESPUÉS /api/mapa/entidad (pesa tanto como todo
         * lo demás junto y no hace falta para el primer dibujo). Si la API falla la vista lo dice y
         * ofrece reintentar: nunca queda en blanco.
         * @param {number} recargas Recargas seguidas por revisión caducada hasta ahora.
         * @returns {Promise<void>}
         */
        async function cargar(recargas) {
            var mia = ++gen;
            deps.emitir({ type: 'cargando' });
            if (typeof deps.pedir !== 'function') {
                deps.emitir({ type: 'error', mensaje: SIN_PANEL });
                return;
            }
            var datos;
            try {
                datos = await deps.pedir(RUTA_MAPA, { carpetas: deps.carpetas() });
            } catch (e) {
                if (mia === gen) deps.emitir({ type: 'error', mensaje: avisoDeFallo(e) });
                return;
            }
            if (mia !== gen) return;
            if (!datos || !Array.isArray(datos.nodos) || typeof datos.revision !== 'string') {
                deps.emitir({ type: 'error', mensaje: 'El motor ha devuelto una respuesta que el mapa no entiende.' });
                return;
            }
            deps.emitir({ type: 'datos', datos: datos, clases: deps.normalizarClases(deps.leerClases()) });
            await cargarEntidad(datos.revision, mia, recargas);
        }

        /**
         * Segunda petición, en segundo plano respecto al primer dibujo.
         * @param {string} revision Revisión a la que pertenecen los índices ya enviados a la vista.
         * @param {number} mia Generación de la carga que la pide.
         * @param {number} recargas Recargas seguidas por caducidad hasta ahora.
         * @returns {Promise<void>}
         */
        async function cargarEntidad(revision, mia, recargas) {
            var r;
            try {
                r = await deps.pedir(RUTA_ENTIDAD, { revision: revision });
            } catch (e) {
                // No es fatal: el mapa ya está dibujado con las tres clases fuertes.
                log('mapa: las relaciones por entidad no han llegado: ' + mensajeDe(e));
                if (mia === gen) deps.emitir({ type: 'sinEntidad', revision: revision });
                return;
            }
            if (mia !== gen) return;
            if (r && r.caducado === true) {
                // La revisión cambió entre las dos peticiones: los índices ya no valen, se recarga entera.
                if (recargas >= MAX_RECARGAS_POR_CADUCIDAD) {
                    deps.emitir({ type: 'error', mensaje: 'El corpus está cambiando mientras se lee el mapa. Pulsa Reintentar.' });
                    return;
                }
                await cargar(recargas + 1);
                return;
            }
            if (r && Array.isArray(r.entidad)) deps.emitir({ type: 'entidad', revision: r.revision, entidad: r.entidad });
            else deps.emitir({ type: 'sinEntidad', revision: revision });
        }

        /**
         * Atiende un mensaje de la vista.
         * @param {{type: string}} msg
         * @returns {Promise<void>}
         */
        async function alMensaje(msg) {
            if (!msg) return;
            if (msg.type === 'listo' || msg.type === 'recargar') {
                // La animación del pintor con GPU va siempre activada en el panel: no hay ajuste de
                // usuario que la pare (el ajuste de la extensión vive en la configuración de VS Code).
                deps.emitir({ type: 'ajustes', animacion: true });
                await cargar(0);
            } else if (msg.type === 'clases') {
                deps.guardarClases(deps.normalizarClases(msg.clases));
            } else if (msg.type === 'abrirDetalle' && Number.isInteger(msg.id)) {
                try { deps.abrirSpark(msg.id); } catch (e) { log('abrir el Spark ' + msg.id + ' falló: ' + mensajeDe(e)); }
            }
        }

        return { alMensaje: alMensaje };
    }

    /**
     * Almacén de la leyenda sobre un Storage (localStorage). Si el almacén está bloqueado (marco de
     * terceros en un editor) o su contenido no es JSON, la leyenda vive en memoria mientras dure la
     * página: perder la preferencia es leve, que el mapa no arranque no lo es.
     *
     * @param {{getItem: Function, setItem: Function}|null} almacen
     * @returns {{leer: () => (Object|undefined), guardar: (clases: Object) => void}}
     */
    function almacenDeClases(almacen) {
        var memoria;
        return {
            leer: function () {
                try {
                    var crudo = almacen ? almacen.getItem(CLAVE_CLASES_WEB) : null;
                    if (crudo === null || crudo === undefined) return memoria;
                    return JSON.parse(crudo);
                } catch (e) { return memoria; }
            },
            guardar: function (clases) {
                memoria = clases;
                try { if (almacen) almacen.setItem(CLAVE_CLASES_WEB, JSON.stringify(clases)); } catch (e) { /* solo en memoria */ }
            }
        };
    }

    /**
     * La API que panel.js expone a esta página (window.EngramPanelApi), o null si no hay panel
     * encima (página abierta suelta) o es de otro origen (el acceso lanza).
     * @param {Window} ventana
     * @returns {Object|null}
     */
    function apiDelPanel(ventana) {
        try {
            if (ventana.parent && ventana.parent !== ventana) return ventana.parent.EngramPanelApi || null;
        } catch (e) { /* otro origen */ }
        return null;
    }

    /**
     * Cablea el anfitrión en la página: define acquireVsCodeApi (que puente.js llamará), con el
     * añadido de escuchar, por donde la vista (una por página) recibe lo que el anfitrión emite. Un
     * fallo de la vista al recibir un mensaje va a la consola y no corta la carga. Los mensajes de la
     * vista se atienden en el turno siguiente (como el postMessage real de VS Code): la vista envía
     * listo antes de terminar de montarse.
     *
     * @param {Window} ventana
     */
    function instalar(ventana) {
        var panel = apiDelPanel(ventana);
        var alRecibir = null;
        var almacen = null;
        try { almacen = ventana.localStorage; } catch (e) { /* bloqueado */ }
        var clases = almacenDeClases(almacen);
        // Contrato marco-página: los eventos de este marco no suben a la página, así que se le
        // entrega la ventana para que el bloqueo por inactividad cuente aquí la actividad del
        // usuario (un panel sin la función, o una página suelta, simplemente no la vigila).
        if (panel && typeof panel.vigilarActividad === 'function') panel.vigilarActividad(ventana);
        var anfitrion = crearAnfitrion({
            pedir: panel ? function (ruta, cuerpo) {
                return panel.fetchJSON(ruta, {
                    method: 'POST',
                    headers: { 'Content-Type': 'application/json' },
                    body: JSON.stringify(cuerpo)
                });
            } : null,
            carpetas: function () { return panel ? panel.carpetas() : []; },
            emitir: function (msg) {
                if (!alRecibir) return;
                try { alRecibir(msg); } catch (e) { ventana.console.error(e); }
            },
            abrirSpark: function (id) { if (panel) panel.abrirSpark(id); },
            leerClases: clases.leer,
            guardarClases: clases.guardar,
            // Se resuelve al llamar: estilo.js se carga DESPUÉS de este fichero y es su dueño.
            normalizarClases: function (crudo) { return ventana.GrafoVista.estilo.normalizarClases(crudo); }
        });
        ventana.acquireVsCodeApi = function () {
            return {
                postMessage: function (msg) { Promise.resolve().then(function () { return anfitrion.alMensaje(msg); }); },
                escuchar: function (manejador) { alRecibir = manejador; }
            };
        };
    }

    var api = {
        crearAnfitrion: crearAnfitrion,
        almacenDeClases: almacenDeClases,
        instalar: instalar,
        TIPOS_ATENDIDOS: TIPOS_ATENDIDOS,
        CLAVE_CLASES_WEB: CLAVE_CLASES_WEB
    };
    if (typeof module === 'object' && module.exports) module.exports = api;
    else instalar(g);
})(typeof self !== 'undefined' ? self : this);
