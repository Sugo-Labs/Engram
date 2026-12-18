'use strict';
/*
 * Dueño ÚNICO de la geometría del mapa: paso de coordenadas del mapa a pantalla y vuelta, encaje a
 * la caja, ampliación sobre el cursor y «¿qué nodo hay bajo el cursor?» con rejilla espacial. Puro.
 *
 * La vista es un objeto plano `{escala, ox, oy}` e INMUTABLE por convención: pantalla = mapa *
 * escala + (ox, oy). Las funciones devuelven vistas nuevas; quien las guarda decide cuándo repintar.
 */
(function (g) {
    'use strict';

    /** Escala mínima/máxima admitidas: evitan perder el mapa por una rueda demasiado entusiasta. */
    var ESCALA_RELATIVA_MIN = 0.25;
    var ESCALA_RELATIVA_MAX = 64;

    /**
     * @param {{escala: number, ox: number, oy: number}} v
     * @param {number} x Coordenada del mapa.
     * @param {number} y
     * @returns {{x: number, y: number}} Posición en píxeles del lienzo.
     */
    function aPantalla(v, x, y) {
        return { x: x * v.escala + v.ox, y: y * v.escala + v.oy };
    }

    /**
     * @param {{escala: number, ox: number, oy: number}} v
     * @param {number} px Píxel del lienzo.
     * @param {number} py
     * @returns {{x: number, y: number}} Coordenada del mapa.
     */
    function aMapa(v, px, py) {
        return { x: (px - v.ox) / v.escala, y: (py - v.oy) / v.escala };
    }

    /**
     * Vista que encaja la caja del mapa en el lienzo, centrada y con margen.
     *
     * Una caja degenerada (un nodo, o todos en línea) no puede dar una escala infinita: se usa solo
     * el eje con extensión y, si no hay ninguno, escala 1.
     *
     * @param {number[]} caja [minX, minY, maxX, maxY] en coordenadas del mapa.
     * @param {number} ancho Ancho útil del lienzo (px).
     * @param {number} alto Alto útil del lienzo (px).
     * @param {number} [margen=24] Margen interior (px).
     * @returns {{escala: number, ox: number, oy: number}}
     */
    function encajar(caja, ancho, alto, margen) {
        var m = margen === undefined ? 24 : margen;
        var w = caja[2] - caja[0];
        var h = caja[3] - caja[1];
        var libreW = Math.max(ancho - 2 * m, 1);
        var libreH = Math.max(alto - 2 * m, 1);
        var escala = 1;
        if (w > 0 && h > 0) escala = Math.min(libreW / w, libreH / h);
        else if (w > 0) escala = libreW / w;
        else if (h > 0) escala = libreH / h;
        var cx = (caja[0] + caja[2]) / 2;
        var cy = (caja[1] + caja[3]) / 2;
        return { escala: escala, ox: ancho / 2 - cx * escala, oy: alto / 2 - cy * escala };
    }

    /**
     * Amplía (factor > 1) o reduce dejando FIJO el punto del mapa que está bajo (px, py): es lo que
     * hace que la rueda «vaya donde apuntas».
     *
     * @param {{escala: number, ox: number, oy: number}} v
     * @param {number} factor
     * @param {number} px Píxel del cursor.
     * @param {number} py
     * @param {{min: number, max: number}} limites Escalas mínima y máxima absolutas.
     * @returns {{escala: number, ox: number, oy: number}}
     */
    function ampliar(v, factor, px, py, limites) {
        var nueva = Math.min(Math.max(v.escala * factor, limites.min), limites.max);
        var f = nueva / v.escala;
        return { escala: nueva, ox: px - (px - v.ox) * f, oy: py - (py - v.oy) * f };
    }

    /**
     * Límites de escala derivados del encaje: de un cuarto del encaje a 64 veces.
     * @param {{escala: number}} vistaEncajada
     * @returns {{min: number, max: number}}
     */
    function limitesDeEscala(vistaEncajada) {
        return {
            min: vistaEncajada.escala * ESCALA_RELATIVA_MIN,
            max: vistaEncajada.escala * ESCALA_RELATIVA_MAX
        };
    }

    /**
     * Desplaza la vista (arrastre).
     * @param {{escala: number, ox: number, oy: number}} v
     * @param {number} dx Píxeles.
     * @param {number} dy
     * @returns {{escala: number, ox: number, oy: number}}
     */
    function desplazar(v, dx, dy) {
        return { escala: v.escala, ox: v.ox + dx, oy: v.oy + dy };
    }

    /**
     * Rejilla espacial en coordenadas del mapa (se construye al cargar datos, no por fotograma:
     * las posiciones no cambian al mover o ampliar). Orden por celdas con ordenación por cuenta,
     * para no crear miles de arrays pequeños.
     *
     * La rejilla solo depende de las POSICIONES: el radio con el que se toca un nodo cambia con el
     * pintor activo (y con la ampliación), así que no se guarda aquí sino que llega en cada consulta.
     *
     * @param {ArrayLike<number>} xs
     * @param {ArrayLike<number>} ys
     * @returns {{minX: number, minY: number, tam: number, cols: number, filas: number,
     *            inicio: Int32Array, nodos: Int32Array}}
     */
    function crearRejilla(xs, ys) {
        var n = xs.length;
        var minX = Infinity, minY = Infinity, maxX = -Infinity, maxY = -Infinity;
        for (var i = 0; i < n; i++) {
            if (xs[i] < minX) minX = xs[i];
            if (xs[i] > maxX) maxX = xs[i];
            if (ys[i] < minY) minY = ys[i];
            if (ys[i] > maxY) maxY = ys[i];
        }
        if (n === 0) { minX = minY = 0; maxX = maxY = 0; }
        var w = maxX - minX;
        var h = maxY - minY;
        // Celda con unos 2 nodos de media si están repartidos; con caja degenerada se cae al lado
        // mayor para no dividir entre cero.
        var tam = w > 0 && h > 0 ? Math.sqrt((w * h) / Math.max(n, 1)) * 1.5 : Math.max(w, h) / Math.max(Math.ceil(Math.sqrt(n)), 1);
        if (!(tam > 0)) tam = 1;
        var cols = Math.floor(w / tam) + 1;
        var filas = Math.floor(h / tam) + 1;
        var inicio = new Int32Array(cols * filas + 1);
        var celda = new Int32Array(n);
        for (var k = 0; k < n; k++) {
            celda[k] = Math.floor((ys[k] - minY) / tam) * cols + Math.floor((xs[k] - minX) / tam);
            inicio[celda[k] + 1]++;
        }
        for (var c = 0; c < cols * filas; c++) inicio[c + 1] += inicio[c];
        var cursor = inicio.slice(0, cols * filas);
        var nodos = new Int32Array(n);
        for (var m = 0; m < n; m++) nodos[cursor[celda[m]]++] = m;
        return { minX: minX, minY: minY, tam: tam, cols: cols, filas: filas, inicio: inicio, nodos: nodos };
    }

    /**
     * Nodo bajo el cursor, o -1. Gana el más cercano al cursor entre los que lo contienen (radio
     * VISIBLE del punto más una holgura para que los puntos pequeños sean fáciles de señalar).
     *
     * El radio visible lo dice el pintor activo (`pintor.radios`): un cuerpo de GPU y un círculo
     * del 2D no miden lo mismo, y tocar donde no se ve (o no poder tocar lo que se ve) rompería el
     * criterio de que los dos pintores se comportan igual. Por eso llega como objeto con `de(i)`
     * (calculado solo para los nodos de las celdas visitadas) y `max` (cota para acotar la búsqueda).
     *
     * @param {Object} rejilla Resultado de {@link crearRejilla}.
     * @param {ArrayLike<number>} xs
     * @param {ArrayLike<number>} ys
     * @param {{de: function(number): number, max: number}} radios Radio visible en píxeles por nodo y su cota.
     * @param {{escala: number, ox: number, oy: number}} v
     * @param {number} px Píxel del cursor.
     * @param {number} py
     * @param {number} [holgura=3] Píxeles extra de tolerancia.
     * @returns {number} Índice del nodo, o -1.
     */
    function nodoBajo(rejilla, xs, ys, radios, v, px, py, holgura) {
        var h = holgura === undefined ? 3 : holgura;
        var m = aMapa(v, px, py);
        var alcance = (radios.max + h) / v.escala;
        var c0 = Math.max(Math.floor((m.x - alcance - rejilla.minX) / rejilla.tam), 0);
        var c1 = Math.min(Math.floor((m.x + alcance - rejilla.minX) / rejilla.tam), rejilla.cols - 1);
        var f0 = Math.max(Math.floor((m.y - alcance - rejilla.minY) / rejilla.tam), 0);
        var f1 = Math.min(Math.floor((m.y + alcance - rejilla.minY) / rejilla.tam), rejilla.filas - 1);
        var mejor = -1;
        var mejorD = Infinity;
        for (var f = f0; f <= f1; f++) {
            for (var c = c0; c <= c1; c++) {
                var celda = f * rejilla.cols + c;
                for (var q = rejilla.inicio[celda]; q < rejilla.inicio[celda + 1]; q++) {
                    var i = rejilla.nodos[q];
                    var dx = xs[i] * v.escala + v.ox - px;
                    var dy = ys[i] * v.escala + v.oy - py;
                    var d2 = dx * dx + dy * dy;
                    var r = radios.de(i) + h;
                    if (d2 <= r * r && d2 < mejorD) { mejorD = d2; mejor = i; }
                }
            }
        }
        return mejor;
    }

    var api = {
        aPantalla: aPantalla, aMapa: aMapa, encajar: encajar, ampliar: ampliar, desplazar: desplazar,
        limitesDeEscala: limitesDeEscala, crearRejilla: crearRejilla, nodoBajo: nodoBajo
    };
    if (typeof module === 'object' && module.exports) module.exports = api;
    else (g.GrafoVista = g.GrafoVista || {}).geometria = api;
})(typeof self !== 'undefined' ? self : this);
