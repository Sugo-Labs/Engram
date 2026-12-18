'use strict';
/*
 * Traduce los eventos de puntero y rueda del lienzo a acciones del mapa. No conoce el modelo ni la
 * geometría: solo distingue arrastre, pulsación y rueda y entrega coordenadas relativas al lienzo.
 */
(function (g) {
    'use strict';

    /** Píxeles de movimiento a partir de los cuales un gesto deja de ser «pulsar» y pasa a «arrastrar». */
    var UMBRAL_ARRASTRE = 4;
    /** Sensibilidad de la rueda: factor = exp(-deltaY * esto). */
    var SENSIBILIDAD_RUEDA = 0.0015;

    /**
     * @param {HTMLCanvasElement} lienzo
     * @param {{mover: function(number, number), ampliar: function(number, number, number),
     *          apuntar: function(number, number), salir: function(), pulsar: function(number, number)}} acciones
     *        `mover(dx, dy)` arrastre; `ampliar(factor, px, py)` rueda; `apuntar(px, py)` cursor
     *        sin botón; `salir()` el cursor abandona el lienzo; `pulsar(px, py)` clic sin arrastre.
     */
    function conectar(lienzo, acciones) {
        var origen = null; // {x, y, ultimoX, ultimoY, arrastrando}

        function relativo(e) {
            var r = lienzo.getBoundingClientRect();
            return { x: e.clientX - r.left, y: e.clientY - r.top };
        }

        lienzo.addEventListener('pointerdown', function (e) {
            if (e.button !== 0) return;
            var p = relativo(e);
            origen = { x: p.x, y: p.y, ultimoX: p.x, ultimoY: p.y, arrastrando: false };
            lienzo.setPointerCapture(e.pointerId);
        });

        lienzo.addEventListener('pointermove', function (e) {
            var p = relativo(e);
            if (!origen) { acciones.apuntar(p.x, p.y); return; }
            if (!origen.arrastrando && Math.hypot(p.x - origen.x, p.y - origen.y) >= UMBRAL_ARRASTRE) origen.arrastrando = true;
            if (origen.arrastrando) {
                acciones.mover(p.x - origen.ultimoX, p.y - origen.ultimoY);
                origen.ultimoX = p.x;
                origen.ultimoY = p.y;
            }
        });

        lienzo.addEventListener('pointerup', function (e) {
            var p = relativo(e);
            var fueArrastre = origen && origen.arrastrando;
            origen = null;
            if (!fueArrastre) acciones.pulsar(p.x, p.y);
        });

        lienzo.addEventListener('pointercancel', function () { origen = null; });
        lienzo.addEventListener('pointerleave', function () { if (!origen) acciones.salir(); });

        // `passive: false` es imprescindible: sin él no se puede impedir que la rueda desplace la página.
        lienzo.addEventListener('wheel', function (e) {
            e.preventDefault();
            var p = relativo(e);
            acciones.ampliar(Math.exp(-e.deltaY * SENSIBILIDAD_RUEDA), p.x, p.y);
        }, { passive: false });
    }

    (g.GrafoVista = g.GrafoVista || {}).interaccion = { conectar: conectar };
})(typeof self !== 'undefined' ? self : this);
