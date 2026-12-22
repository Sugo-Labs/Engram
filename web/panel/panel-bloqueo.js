/*
 * SUGO Engram — Panel local · bloqueo por inactividad.
 * ─────────────────────────────────────────────────────────────────────────────
 * Dueño ÚNICO del plazo de inactividad, de qué cuenta como actividad y de la pantalla de bloqueo.
 *
 * PORQUÉ: la clave de la sesión vive en la pestaña mientras esta siga abierta. Una pestaña olvidada
 * (el usuario cierra el editor y el navegador se queda con el panel abierto) seguiría dando acceso
 * a leer y editar el corpus y la configuración a quien se siente delante. Tras PLAZO_INACTIVIDAD_MS
 * sin actividad del usuario la pestaña OLVIDA sus credenciales y descarta lo que tenía pintado.
 *
 * La sesión y las carpetas NO se manejan aquí: tienen su dueño en panel-sesion.js y panel-mapa.js.
 * Este módulo solo pide que se olviden (dependencia olvidar) y no duplica ese manejo. La única vía de
 * vuelta es abrir el panel de nuevo con una dirección nueva, que panel.js convierte en una recarga.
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
     * calma el mapa sin tocar nada; más largo deja la sesión viva casi una hora en una pestaña
     * abandonada. El demonio la caduca con este plazo más el intervalo del latido (accesos.rs).
     */
    var PLAZO_INACTIVIDAD_MS = 30 * 60 * 1000;

    /**
     * Eventos que cuentan como interacción real. pointermove incluye arrastrar el mapa; solo
     * anota la hora, así que su frecuencia no cuesta nada.
     */
    var EVENTOS_ACTIVIDAD = ['pointerdown', 'pointermove', 'keydown', 'wheel', 'touchstart'];

    /**
     * Clave de sessionStorage con la hora (ms epoch) de la última actividad. Misma vida que la sesión
     * (la pestaña): PORQUÉ, el navegador restaura la sesión con el sessionStorage entero, así que
     * una pestaña abandonada horas antes recuperaba su sesión y, con el reloj en memoria a cero,
     * volvía desbloqueada. Con la marca, la página recién cargada sabe cuánto lleva realmente quieta.
     */
    var CLAVE_ULTIMA_ACTIVIDAD = 'engram-ultima-actividad';

    /**
     * Cada cuánto como máximo se reescribe la marca. pointermove dispara decenas de veces por
     * segundo al arrastrar el mapa: escribir en cada evento sería trabajo síncrono inútil. El
     * desfase (la marca guardada va hasta este intervalo por detrás) solo hace el bloqueo al
     * restaurar algo más estricto, nunca más laxo.
     */
    var INTERVALO_GUARDADO_MS = 10 * 1000;

    /**
     * Hora de la última actividad que dejó escrita la pestaña, o null si el plazo ya venció o no se puede
     * demostrar que no.
     *
     * Decisión de seguridad: una marca ausente, ilegible o en el futuro cuenta como vencida. Con la sesión
     * viva en la pestaña y sin poder probar cuánto lleva quieta, perdonar dejaría el panel abierto
     * indefinidamente (justo el hueco que esto cierra); bloquear solo cuesta reabrirlo con «engram
     * panel». Number() y no parseInt: «12abc» debe contar como ilegible. Sin almacén no hay nada
     * restaurado, así que arranca limpia.
     *
     * @param {Window} ventana De donde sale la hora.
     * @param {Storage|null} almacen sessionStorage de la pestaña, o null si el navegador lo bloquea.
     * @returns {number|null}
     */
    function actividadVigente(ventana, almacen) {
        var ahora = ventana.Date.now();
        if (!almacen) return ahora;
        var texto = null;
        try { texto = almacen.getItem(CLAVE_ULTIMA_ACTIVIDAD); } catch (e) { return null; }
        if (texto === null || texto === '') return null;
        var marca = Number(texto);
        if (!isFinite(marca) || marca > ahora || ahora - marca >= PLAZO_INACTIVIDAD_MS) return null;
        return marca;
    }

    /**
     * Arma el bloqueo en la página.
     *
     * @param {Object} deps
     * @param {Window} deps.ventana La ventana del panel (reloj, temporizadores, eventos, dirección).
     * @param {Document} deps.documento Su documento (cuerpo que se vacía y evento de visibilidad).
     * @param {() => void} deps.olvidar Pide al dueño de las credenciales que las olvide (memoria y
     *        sessionStorage, sesión y carpetas) y descarte el marco del mapa.
     * @param {() => void} deps.alActuar Aviso de cada interacción real del usuario (lo usa el latido
     *        de la sesión).
     * @param {() => (Storage|null)} deps.almacen sessionStorage de la pestaña, o null si el
     *        navegador lo bloquea (entonces la sesión solo vive en memoria: no hay nada que restaurar
     *        y el plazo arranca al cargar).
     * @param {boolean} deps.aperturaNueva true si esta carga trae un vale en la dirección (la
     *        abrió engram panel o la extensión ahora mismo): es actividad nueva y se ignora toda
     *        marca anterior. false = recarga o sesión restaurada, donde manda la marca guardada.
     * @returns {{vigilar: (ventana: Window) => void, bloqueado: () => boolean}}
     *          vigilar engancha otra ventana del mismo origen (el marco del mapa).
     */
    function iniciar(deps) {
        var ventana = deps.ventana;
        var documento = deps.documento;
        var ultimaActividad = ventana.Date.now();
        var ultimoGuardado = null;
        var temporizador = null;
        var estaBloqueado = false;

        /** sessionStorage de la pestaña o null; acceder a él ya puede lanzar (iframe de terceros). */
        function almacenSeguro() {
            try { return deps.almacen(); } catch (e) { return null; }
        }

        /**
         * Guarda la marca de actividad. Con force siempre; sin él, como mucho una vez por
         * INTERVALO_GUARDADO_MS. Si la hora retrocedió respecto a la última escritura también se
         * escribe, o la marca se quedaría en el futuro y el siguiente arranque la rechazaría.
         */
        function guardar(ahora, force) {
            if (!force && ultimoGuardado !== null && ahora >= ultimoGuardado
                && ahora - ultimoGuardado < INTERVALO_GUARDADO_MS) return;
            var almacen = almacenSeguro();
            if (!almacen) return;
            try {
                almacen.setItem(CLAVE_ULTIMA_ACTIVIDAD, String(ahora));
                ultimoGuardado = ahora;
            } catch (e) { /* cuota o almacén cerrado: queda el reloj en memoria */ }
        }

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
            guardar(ahora, false);
            deps.alActuar();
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
                guardar(ahora, true);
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
         * panel de nuevo, que recarga la página.
         */
        function bloquear() {
            estaBloqueado = true;
            if (temporizador !== null) ventana.clearTimeout(temporizador);
            temporizador = null;
            deps.olvidar();
            // La marca es de este módulo: sin sesión que proteger no debe quedar rastro suyo.
            var almacen = almacenSeguro();
            if (almacen) {
                try { almacen.removeItem(CLAVE_ULTIMA_ACTIVIDAD); } catch (e) { /* nada guardado */ }
            }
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
        // Decisión inicial ANTES de que el llamador pinte datos.
        var inicio = deps.aperturaNueva ? ultimaActividad : actividadVigente(ventana, almacenSeguro());
        if (inicio === null) {
            bloquear();
        } else {
            ultimaActividad = inicio;
            if (deps.aperturaNueva) guardar(inicio, true);
            comprobar();
        }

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
            + ' minutos sin actividad: ha cerrado su sesión y ha descartado lo que mostraba.';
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
        actividadVigente: actividadVigente,
        iniciar: iniciar
    };
    raiz.EngramPanelBloqueo = api;
    if (typeof module === 'object' && module.exports) module.exports = api;
})(typeof globalThis !== 'undefined' ? globalThis : this);
