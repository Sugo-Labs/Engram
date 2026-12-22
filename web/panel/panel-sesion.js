/*
 * SUGO Engram — Panel local · sesión con el demonio.
 * ─────────────────────────────────────────────────────────────────────────────
 * Dueño ÚNICO de la clave de la sesión: cómo se consigue, dónde se guarda, cómo viaja en cada
 * petición, cómo se renueva cuando el usuario no pide datos y cómo se cierra.
 *
 * PORQUÉ: la API exige la clave en Authorization: Bearer (sin ella cualquier proceso de la máquina, u
 * otro usuario de una máquina compartida, leería y escribiría el corpus por 127.0.0.1). La dirección
 * con la que se abre el panel no la trae: trae un VALE de un solo uso (panel-mapa.js lo lee del
 * fragmento), que aquí se cambia por la clave nada más cargar. Así lo que queda en la línea de órdenes
 * del navegador o en un historial ya no abre nada.
 *
 * El vale se presenta UNA sola vez, también si la petición falla: el demonio toma un segundo canje por
 * un robo y revoca la sesión que abrió el primero.
 *
 * Una apertura nueva en una pestaña que ya tenía sesión la sustituye, pero solo cuando el vale ha abierto
 * otra: con un enlace gastado se sigue con la que había.
 *
 * La clave vive en sessionStorage: sobrevive a F5 en esta pestaña y muere al cerrarla. Si el almacén
 * está bloqueado (marco de terceros en el editor) se queda solo en memoria. No se cierra la sesión al
 * salir de la página porque el navegador no distingue ahí una recarga: de eso se ocupa la caducidad del
 * demonio.
 *
 * Vanilla JS, sin plantillas de texto. Mismo doble hogar que paginacion.js: script plano en el
 * navegador (global EngramPanelSesion) y require en las pruebas.
 */

'use strict';

(function (raiz) {
    /** Canje del vale. Las rutas y los campos los fija el demonio (rest/rutas/sesion.rs). */
    var RUTA_CANJE = '/api/sesion';
    var RUTA_LATIDO = '/api/sesion/latido';
    var RUTA_CIERRE = '/api/sesion/cerrar';
    /** Clave de sessionStorage con la de la sesión. */
    var CLAVE_SESION = 'engram-sesion';
    /**
     * Cada cuánto como máximo se avisa al demonio de que hay un usuario. Sumado al plazo de
     * inactividad del panel no puede pasar de lo que el demonio espera sin peticiones (35 minutos), o
     * echaría a quien está moviendo el mapa; lo vigila una prueba.
     */
    var INTERVALO_LATIDO_MS = 5 * 60 * 1000;
    /** Lo que se deja pasar tras un latido fallido: mover el puntero mandaría uno detrás de otro. */
    var PAUSA_TRAS_FALLO_MS = 10 * 1000;
    var COMO_VOLVER = ' Vuelve a abrir el panel con engram panel o desde la extensión.';
    var SIN_SESION = 'El panel no tiene una sesión abierta o ha caducado.' + COMO_VOLVER;

    /**
     * Abre la sesión de esta pestaña: canjea el vale de la dirección o, sin él, recupera la clave que
     * la pestaña ya tenía.
     *
     * @param {Object} deps
     * @param {Window} deps.ventana De donde salen fetch y el reloj.
     * @param {() => (Storage|null)} deps.almacen sessionStorage de la pestaña, o null si el navegador
     *        lo bloquea.
     * @param {string|null} deps.vale El vale que trae la dirección, si es una apertura nueva.
     * @param {boolean} deps.anteriorVigente Si el plazo de inactividad (panel-bloqueo.js) dejaría seguir
     *        con la sesión que ya tuviera la pestaña. Solo cuenta cuando viene un vale.
     * @returns {{abierta: Promise<void>, hay: () => boolean, pedir: Function, actividad: () => void,
     *          cerrar: () => void}} abierta se resuelve con la sesión lista, o se rechaza con lo que hay
     *          que decirle al usuario si no la hay o se ha cerrado antes de estarlo.
     */
    function crear(deps) {
        var ventana = deps.ventana;
        var clave = leerGuardada();
        /** Hora a la que SALIÓ la última petición que el demonio atendió con esta sesión; null si no consta. */
        var ultimoContacto = null;
        var latiendo = false;
        var cerrada = false;
        var canjeando = Boolean(deps.vale);

        // Una sesión que el bloqueo no dejaría recuperar tampoco vuelve por presentar un vale que no sirve.
        if (canjeando && clave && !deps.anteriorVigente) {
            cerrarEnElDemonio(clave);
            guardar('');
        }
        var abierta;
        if (canjeando) abierta = canjear(deps.vale);
        else abierta = clave ? Promise.resolve() : Promise.reject(new Error(SIN_SESION));
        // Quien quiera el motivo lo recoge de abierta o de su petición: sin esto, además, saldría en la
        // consola como un rechazo que nadie atiende.
        abierta.catch(function () { /* ya contado */ });

        function leerGuardada() {
            try {
                var almacen = deps.almacen();
                return (almacen && almacen.getItem(CLAVE_SESION)) || '';
            } catch (e) { return ''; }
        }

        /** Cambia la clave en memoria y en el almacén; con '' la olvida en los dos. */
        function guardar(nueva) {
            clave = nueva;
            try {
                var almacen = deps.almacen();
                if (!almacen) return;
                if (nueva) almacen.setItem(CLAVE_SESION, nueva);
                else almacen.removeItem(CLAVE_SESION);
            } catch (e) { /* solo en memoria */ }
        }

        /**
         * Olvida una clave que el demonio ya no admite, y solo esa: otra más reciente puede haber ocupado
         * su sitio en el almacén mientras llegaba la respuesta.
         */
        function olvidar(rechazada) {
            if (clave === rechazada) clave = '';
            try {
                var almacen = deps.almacen();
                if (almacen && almacen.getItem(CLAVE_SESION) === rechazada) almacen.removeItem(CLAVE_SESION);
            } catch (e) { /* solo en memoria */ }
        }

        function canjear(vale) {
            var anterior = clave;
            var enviadoEn = ventana.Date.now();
            return ventana.fetch(RUTA_CANJE, {
                method: 'POST',
                headers: { 'Content-Type': 'application/json' },
                body: JSON.stringify({ vale: vale })
            }).then(leerRespuesta, function (e) {
                throw sinRespuesta(new Error('No se ha podido abrir la sesión (' + e.message + ').' + COMO_VOLVER));
            }).then(function (r) {
                canjeando = false;
                if (!r || !r.sesion) throw new Error(SIN_SESION);
                if (cerrada) {
                    // El panel se bloqueó mientras tanto: la sesión recién abierta no debe quedar viva. Por
                    // esto no se aborta el canje al cerrar: sin la respuesta nadie sabría qué cerrar.
                    cerrarEnElDemonio(r.sesion);
                    throw new Error(SIN_SESION);
                }
                guardar(r.sesion);
                ultimoContacto = enviadoEn;
                if (anterior) cerrarEnElDemonio(anterior);
            }).catch(function (e) {
                canjeando = false;
                if (!clave) throw e; // con clave, la pestaña sigue con la sesión que ya tenía
            });
        }

        /** El JSON de la respuesta; lanza con el mensaje del servidor si no es un acierto. */
        function leerRespuesta(res) {
            return res.json().catch(function () { return null; }).then(function (json) {
                if (!res.ok || (json && json.isError)) {
                    throw new Error((json && json.error) ? json.error : ('HTTP ' + res.status));
                }
                return json;
            });
        }

        /**
         * fetch JSON a la API con la clave de la sesión. Espera al canje si está en marcha. Rechaza si
         * la respuesta no es OK o trae {isError:true}, y sin tocar la red si no hay sesión; ante un 401
         * olvida la que mandó, para no insistir con una que ya no vale. El error de una petición que no
         * ha llegado a tener respuesta lleva sinRespuesta: true.
         * @param {string} url
         * @param {Object} [opts] Las de fetch.
         * @returns {Promise<*>}
         */
        function pedir(url, opts) {
            var enviada, enviadaEn;
            return abierta.then(function () {
                if (!clave) throw new Error(SIN_SESION);
                var base = opts || {};
                enviada = clave;
                enviadaEn = ventana.Date.now();
                var cabeceras = Object.assign({}, base.headers || {}, autorizacion(enviada));
                return ventana.fetch(url, Object.assign({}, base, { headers: cabeceras }))
                    .catch(function (e) { throw sinRespuesta(e); });
            }).then(function (res) {
                if (res.status === 401) {
                    olvidar(enviada);
                    throw new Error(SIN_SESION);
                }
                // Cuenta desde que salió: el demonio renueva la sesión al recibirla, no al responder. Un
                // error no demuestra que la petición llegara a la sesión.
                if (res.ok) ultimoContacto = enviadaEn;
                return leerRespuesta(res);
            });
        }

        /**
         * El usuario ha tocado algo. Si hace rato que no se pide nada (mover el mapa no pide datos), se
         * le dice al demonio que la sesión sigue en uso, con un solo latido en marcha a la vez.
         */
        function actividad() {
            if (!clave || latiendo || contactoReciente()) return;
            latiendo = true;
            pedir(RUTA_LATIDO, { method: 'POST' }).then(dejarDeLatir, function () {
                ventana.setTimeout(dejarDeLatir, PAUSA_TRAS_FALLO_MS);
            });
        }

        function dejarDeLatir() { latiendo = false; }

        /** Un contacto en el futuro es un reloj que ha retrocedido: no dice cuánto hace, así que no vale. */
        function contactoReciente() {
            if (ultimoContacto === null) return false;
            var hace = ventana.Date.now() - ultimoContacto;
            return hace >= 0 && hace < INTERVALO_LATIDO_MS;
        }

        /** Olvida la sesión aquí y le pide al demonio que la olvide. Que falle la red no lo impide. */
        function cerrar() {
            var vieja = clave;
            cerrada = true;
            guardar('');
            if (vieja) cerrarEnElDemonio(vieja);
        }

        function cerrarEnElDemonio(cual) {
            // keepalive: que salga aunque la página se vaya justo después.
            ventana.fetch(RUTA_CIERRE, { method: 'POST', keepalive: true, headers: autorizacion(cual) })
                .catch(function () { /* sin red: caduca sola */ });
        }

        return {
            abierta: abierta,
            hay: function () { return !cerrada && (canjeando || Boolean(clave)); },
            pedir: pedir,
            actividad: actividad,
            cerrar: cerrar
        };
    }

    /** Marca un fallo de red: quien enseña el error no puede atribuirlo a una respuesta del motor. */
    function sinRespuesta(error) {
        error.sinRespuesta = true;
        return error;
    }

    function autorizacion(clave) { return { Authorization: 'Bearer ' + clave }; }

    var api = { crear: crear, CLAVE_SESION: CLAVE_SESION, INTERVALO_LATIDO_MS: INTERVALO_LATIDO_MS };
    raiz.EngramPanelSesion = api;
    if (typeof module === 'object' && module.exports) module.exports = api;
})(typeof globalThis !== 'undefined' ? globalThis : this);
