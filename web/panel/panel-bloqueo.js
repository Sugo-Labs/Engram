/*
 * SUGO Engram — Panel local · bloqueo por inactividad.
 * ─────────────────────────────────────────────────────────────────────────────
 * Dueño ÚNICO del plazo de inactividad, de qué cuenta como actividad y de la pantalla de bloqueo.
 *
 * PORQUÉ: la llave del demonio vive en la pestaña mientras viva el demonio. Una pestaña olvidada
 * (el usuario cierra el editor y el navegador se queda con el panel abierto) seguiría dando acceso
 * a leer y editar el corpus y la configuración a quien se siente delante. Tras PLAZO_INACTIVIDAD_MS
 * sin actividad del usuario la pestaña OLVIDA sus credenciales y descarta lo que tenía pintado.
 *
 * La llave y las carpetas NO se manejan aquí: tienen su dueño en panel.js (llave) y panel-mapa.js
 * (carpetas). Este módulo solo pide a panel.js que las olvide (dependencia olvidar) y no duplica
 * ese manejo. La única vía de vuelta es abrir el panel de nuevo con una dirección con llave.
 *
 * Qué cuenta como actividad: interacción real del usuario (puntero, teclado, rueda, táctil) en la
 * página o en el marco del mapa (cuyos eventos NO suben a la página: el anfitrión del mapa llama a
 * vigilar con la ventana del marco, ver mapa/anfitrion-web.js). Las peticiones automáticas
 * (sondeos, refrescos) NO cuentan: nadie las toca esa vez, y reiniciarían el plazo para siempre.
 *
 * El plazo se compara SIEMPRE con la hora real (Date.now), no con lo que cuente el temporizador:
 * una pestaña en segundo plano frena sus temporizadores y un equipo suspendido no los corre. Al
 * volver (visibilitychange, foco, pageshow) se comprueba al instante.
 *
 * Vanilla JS, sin plantillas de texto ni innerHTML. Mismo doble hogar que paginacion.js: script
 * plano en el navegador (global EngramPanelBloqueo) y require en las pruebas.
 */

'use strict';

(function (raiz) {
    /**
     * Inactividad tras la que se bloquea el panel: 30 minutos. Único sitio donde vive este valor
     * (el texto del aviso lo deriva de él). Es un compromiso: más corto molesta a quien lee con
     * calma el mapa sin tocar nada; más largo deja la llave viva casi una hora en una pestaña
     * abandonada.
     */
    var PLAZO_INACTIVIDAD_MS = 30 * 60 * 1000;

    /**
     * Eventos que cuentan como interacción real. pointermove incluye arrastrar el mapa; solo
     * anota la hora, así que su frecuencia no cuesta nada.
     */
    var EVENTOS_ACTIVIDAD = ['pointerdown', 'pointermove', 'keydown', 'wheel', 'touchstart'];

    /** Prefijo del fragmento con el que engram panel y la extensión abren el panel con llave. */
    var PREFIJO_APERTURA = '#llave=';

    /**
     * Arma el bloqueo en la página.
     *
     * @param {Object} deps
     * @param {Window} deps.ventana La ventana del panel (reloj, temporizadores, eventos, dirección).
     * @param {Document} deps.documento Su documento (cuerpo que se vacía y evento de visibilidad).
     * @param {() => void} deps.olvidar Pide al dueño de las credenciales que las olvide (memoria y
     *        sessionStorage, llave y carpetas) y descarte el marco del mapa.
     * @returns {{vigilar: (ventana: Window) => void, bloqueado: () => boolean}}
     *          vigilar engancha otra ventana del mismo origen (el marco del mapa).
     */
    function iniciar(deps) {
        var ventana = deps.ventana;
        var documento = deps.documento;
        var ultimaActividad = ventana.Date.now();
        var temporizador = null;
        var estaBloqueado = false;

        /**
         * Anota la actividad. Solo guarda la hora: el temporizador ya vigila el plazo. Si el plazo
         * ya estaba cumplido (primer toque al volver de una suspensión, antes de que corra el
         * temporizador o el evento de visibilidad) NO se perdona: se bloquea en vez de reiniciar.
         */
        function actividad() {
            if (estaBloqueado) return;
            var ahora = ventana.Date.now();
            if (ahora - ultimaActividad >= PLAZO_INACTIVIDAD_MS) {
                bloquear();
                return;
            }
            ultimaActividad = ahora;
        }

        /**
         * Bloquea si el plazo (por la hora real) está cumplido; si no, reprograma el temporizador
         * para lo que falta. Es lo único que decide el bloqueo.
         */
        function comprobar() {
            if (estaBloqueado) return;
            var ahora = ventana.Date.now();
            var transcurrido = ahora - ultimaActividad;
            if (transcurrido < 0) {
                // Reloj retrocedido: mejor empezar de cero que no bloquear nunca.
                ultimaActividad = ahora;
                transcurrido = 0;
            }
            if (transcurrido >= PLAZO_INACTIVIDAD_MS) {
                bloquear();
                return;
            }
            programar(PLAZO_INACTIVIDAD_MS - transcurrido);
        }

        function programar(ms) {
            if (temporizador !== null) ventana.clearTimeout(temporizador);
            temporizador = ventana.setTimeout(comprobar, ms);
        }

        /**
         * Olvida las credenciales y sustituye TODO el contenido de la página por el aviso. Se
         * descarta el DOM entero (no se oculta): lo pintado del corpus no debe quedar bajo el aviso
         * ni al alcance de las herramientas del navegador. Desde aquí solo se vuelve abriendo el
         * panel de nuevo, que recarga la página con llave.
         */
        function bloquear() {
            estaBloqueado = true;
            if (temporizador !== null) ventana.clearTimeout(temporizador);
            temporizador = null;
            deps.olvidar();
            var cuerpo = documento.body;
            cuerpo.textContent = '';
            cuerpo.appendChild(construirAviso(documento));
        }

        /** Engancha los eventos de interacción de una ventana (la del panel o la del marco). */
        function vigilar(otra) {
            for (var i = 0; i < EVENTOS_ACTIVIDAD.length; i++) {
                // Captura y pasivo: se ve el evento aunque la vista lo detenga y no se frena el
                // desplazamiento táctil.
                otra.addEventListener(EVENTOS_ACTIVIDAD[i], actividad, { capture: true, passive: true });
            }
        }

        vigilar(ventana);
        documento.addEventListener('visibilitychange', comprobar);
        ventana.addEventListener('focus', comprobar);
        ventana.addEventListener('pageshow', comprobar);
        // Pestaña ya bloqueada y el usuario pega una dirección con llave en ella: el cambio de
        // fragmento no recarga la página, y el DOM descartado no se puede reconstruir; se recarga
        // (el fragmento sobrevive a la recarga y panel.js lo recoge como en una apertura nueva).
        ventana.addEventListener('hashchange', function () {
            if (estaBloqueado && String(ventana.location.hash).indexOf(PREFIJO_APERTURA) === 0) {
                ventana.location.reload();
            }
        });
        programar(PLAZO_INACTIVIDAD_MS);

        return { vigilar: vigilar, bloqueado: function () { return estaBloqueado; } };
    }

    /**
     * El aviso que sustituye al panel. Todo con createElement/textContent (nada de innerHTML).
     * @param {Document} documento
     * @returns {HTMLElement}
     */
    function construirAviso(documento) {
        var minutos = Math.round(PLAZO_INACTIVIDAD_MS / 60000);
        var aviso = documento.createElement('section');
        aviso.className = 'bloqueo';
        aviso.setAttribute('role', 'alert');
        var titulo = documento.createElement('h1');
        titulo.textContent = 'Panel bloqueado por inactividad';
        var motivo = documento.createElement('p');
        motivo.textContent = 'Por seguridad, el panel se bloquea tras ' + minutos
            + ' minutos sin actividad: ha olvidado su llave de acceso y ha descartado lo que mostraba.';
        var vuelta = documento.createElement('p');
        vuelta.textContent = 'Para volver a abrirlo, usa la extensión de Engram o ejecuta «engram panel» en una terminal.';
        aviso.appendChild(titulo);
        aviso.appendChild(motivo);
        aviso.appendChild(vuelta);
        return aviso;
    }

    var api = {
        PLAZO_INACTIVIDAD_MS: PLAZO_INACTIVIDAD_MS,
        EVENTOS_ACTIVIDAD: EVENTOS_ACTIVIDAD,
        iniciar: iniciar
    };
    raiz.EngramPanelBloqueo = api;
    if (typeof module === 'object' && module.exports) module.exports = api;
})(typeof globalThis !== 'undefined' ? globalThis : this);
