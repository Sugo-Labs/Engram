'use strict';
/*
 * Traduce los eventos de puntero, rueda y doble clic de la caja del mapa a acciones de la cámara y del
 * detalle. No conoce el modelo ni la cámara: solo distingue qué gesto es (girar, desplazar, acercar,
 * encajar, apuntar, pulsar) y entrega coordenadas relativas a la caja.
 *
 * Gestos (apartado 22 de la spec):
 *   - arrastrar con el botón izquierdo: GIRA;
 *   - botón derecho, rueda pulsada o Mayús+arrastrar: DESPLAZA;
 *   - rueda: acerca o aleja;
 *   - doble clic: encaja;
 *   - pulsar SIN arrastrar: abre el detalle del Spark señalado.
 *
 * POR QUÉ `pulsar` ESPERA: un doble clic son dos pulsaciones, y la primera abriría el detalle (y le
 * quitaría el foco al mapa) justo antes de que llegue el «doble clic» que quería encajar. Se retiene
 * la pulsación DOBLE_CLIC_MS y, si llega el doble clic, se descarta. Pulsar en vacío no hace nada
 * en mapa.js, así que la espera solo se nota al abrir el detalle de un Spark.
 */
(function (g) {
    'use strict';

    /** Píxeles de movimiento a partir de los cuales un gesto deja de ser «pulsar» y pasa a «arrastrar». */
    var UMBRAL_ARRASTRE = 4;
    /** Sensibilidad de la rueda de ratones antiguos que da `deltaMode` de líneas (se convierte a píxeles). */
    var PIXELES_POR_LINEA = 16;
    /** Ventana (ms) en que una segunda pulsación se toma por doble clic. */
    var DOBLE_CLIC_MS = 250;
    /** Botones del puntero. */
    var BOTON_IZQUIERDO = 0;
    var BOTON_CENTRAL = 1;
    var BOTON_DERECHO = 2;

    /**
     * @param {HTMLElement} lienzo Elemento que recibe los eventos (la caja de los lienzos).
     * @param {{girar: function(number, number), desplazar: function(number, number),
     *          acercar: function(number), encajar: function(), apuntar: function(number, number),
     *          salir: function(), pulsar: function(number, number), tocar: function()}} acciones
     *        `girar(dx, dy)` y `desplazar(dx, dy)` arrastre en píxeles; `acercar(deltaY)` rueda
     *        (positivo aleja); `encajar()` doble clic; `apuntar(px, py)` cursor sin botón; `salir()` el
     *        cursor abandona la caja; `pulsar(px, py)` clic sin arrastre; `tocar()` el usuario ha hecho
     *        algo (reinicia la espera del giro automático).
     * @param {{esperar?: function(function(), number): *, cancelar?: function(*)}} [entorno] Temporizador;
     *        solo lo sustituyen las pruebas.
     */
    function conectar(lienzo, acciones, entorno) {
        var esperar = (entorno && entorno.esperar) || function (fn, ms) { return g.setTimeout(fn, ms); };
        var cancelar = (entorno && entorno.cancelar) || function (id) { g.clearTimeout(id); };
        var origen = null; // {x, y, ultimoX, ultimoY, arrastrando, modo}
        var pulsacion = null; // temporizador de la pulsación retenida

        function relativo(e) {
            var r = lienzo.getBoundingClientRect();
            return { x: e.clientX - r.left, y: e.clientY - r.top };
        }

        // Sin menú contextual: el botón derecho es para desplazar.
        lienzo.addEventListener('contextmenu', function (e) { e.preventDefault(); });

        lienzo.addEventListener('pointerdown', function (e) {
            var desplaza = e.button === BOTON_DERECHO || e.button === BOTON_CENTRAL || (e.button === BOTON_IZQUIERDO && e.shiftKey);
            if (!desplaza && e.button !== BOTON_IZQUIERDO) return;
            var p = relativo(e);
            origen = { x: p.x, y: p.y, ultimoX: p.x, ultimoY: p.y, arrastrando: false, modo: desplaza ? 'desplazar' : 'girar', clic: e.button === BOTON_IZQUIERDO && !e.shiftKey };
            lienzo.setPointerCapture(e.pointerId);
            acciones.tocar();
        });

        lienzo.addEventListener('pointermove', function (e) {
            var p = relativo(e);
            acciones.tocar();
            if (!origen) { acciones.apuntar(p.x, p.y); return; }
            if (!origen.arrastrando && Math.hypot(p.x - origen.x, p.y - origen.y) >= UMBRAL_ARRASTRE) origen.arrastrando = true;
            if (origen.arrastrando) {
                acciones[origen.modo](p.x - origen.ultimoX, p.y - origen.ultimoY);
                origen.ultimoX = p.x;
                origen.ultimoY = p.y;
            }
        });

        lienzo.addEventListener('pointerup', function (e) {
            var p = relativo(e);
            var o = origen;
            origen = null;
            if (!o || o.arrastrando || !o.clic) return;
            if (pulsacion !== null) cancelar(pulsacion);
            pulsacion = esperar(function () { pulsacion = null; acciones.pulsar(p.x, p.y); }, DOBLE_CLIC_MS);
        });

        lienzo.addEventListener('dblclick', function () {
            if (pulsacion !== null) { cancelar(pulsacion); pulsacion = null; }
            acciones.tocar();
            acciones.encajar();
        });

        lienzo.addEventListener('pointercancel', function () { origen = null; });
        lienzo.addEventListener('pointerleave', function () { if (!origen) acciones.salir(); });

        // `passive: false` es imprescindible: sin él no se puede impedir que la rueda desplace la página.
        lienzo.addEventListener('wheel', function (e) {
            e.preventDefault();
            acciones.tocar();
            acciones.acercar(e.deltaMode === 1 ? e.deltaY * PIXELES_POR_LINEA : e.deltaY);
        }, { passive: false });
    }

    var api = { conectar: conectar, DOBLE_CLIC_MS: DOBLE_CLIC_MS };
    if (typeof module === 'object' && module.exports) module.exports = api;
    else (g.GrafoVista = g.GrafoVista || {}).interaccion = api;
})(typeof self !== 'undefined' ? self : this);
