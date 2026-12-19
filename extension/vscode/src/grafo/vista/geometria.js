'use strict';
/*
 * Dueño ÚNICO de «¿qué nodo hay bajo el cursor?». Puro.
 *
 * Trabaja sobre las posiciones PROYECTADAS por la cámara (camara.js, el único sitio que sabe de
 * perspectiva: aquí no se recalcula ninguna proyección). Con el mapa en 3D no hay rejilla que valga:
 * el orden de las profundidades cambia con cada giro, y recorrer todos los nodos una vez por
 * movimiento del ratón (unos miles, con una multiplicación de matriz cada uno) cuesta una fracción de
 * milisegundo.
 */
(function (g) {
    'use strict';

    var camara = typeof require === 'function' ? require('./camara') : g.GrafoVista.camara;

    /**
     * Nodo bajo el cursor, o -1.
     *
     * Candidatos: los nodos delante de la cámara cuyo cuerpo VISIBLE (radio del pintor activo, ya
     * escalado por la distancia, más una holgura para que los puntos pequeños sean fáciles de señalar)
     * contiene el cursor. Entre varios, gana el MÁS CERCANO A LA CÁMARA (el que se ve encima de los
     * demás); a igual profundidad, el más cercano al cursor.
     *
     * El radio visible lo dice el pintor activo (`pintor.radios`): un cuerpo de GPU y un círculo del
     * 2D no miden lo mismo, y tocar donde no se ve (o no poder tocar lo que se ve) rompería el
     * criterio de que los dos pintores se comportan igual.
     *
     * @param {{m: Float32Array, ancho: number, alto: number, dist: number, radio: number}} proy Proyección vigente (camara.proyeccion).
     * @param {ArrayLike<number>} xs Posiciones de los nodos en el mapa.
     * @param {ArrayLike<number>} ys
     * @param {ArrayLike<number>} zs
     * @param {{de: function(number, number): number}} radios `de(i, esc)`: radio visible en píxeles del
     *        nodo `i` con la escala de tamaño por distancia `esc` (camara.escalaDeProfundidad).
     * @param {number} px Píxel del cursor.
     * @param {number} py
     * @param {number} [holgura=3] Píxeles extra de tolerancia.
     * @returns {number} Índice del nodo, o -1.
     */
    function nodoBajo(proy, xs, ys, zs, radios, px, py, holgura) {
        var h = holgura === undefined ? 3 : holgura;
        var s = [0, 0, 0];
        var mejor = -1;
        var mejorW = Infinity;
        var mejorD2 = Infinity;
        for (var i = 0; i < xs.length; i++) {
            camara.proyectar(proy, xs[i], ys[i], zs[i], s);
            var w = s[2];
            if (w < camara.PROF_W_MIN) continue;
            var dx = s[0] - px;
            var dy = s[1] - py;
            var d2 = dx * dx + dy * dy;
            var r = radios.de(i, camara.escalaDeProfundidad(proy, w)) + h;
            if (d2 > r * r) continue;
            if (w < mejorW || (w === mejorW && d2 < mejorD2)) { mejorW = w; mejorD2 = d2; mejor = i; }
        }
        return mejor;
    }

    var api = { nodoBajo: nodoBajo };
    if (typeof module === 'object' && module.exports) module.exports = api;
    else (g.GrafoVista = g.GrafoVista || {}).geometria = api;
})(typeof self !== 'undefined' ? self : this);
