'use strict';
/*
 * Dueño ÚNICO de «¿a qué nivel de luz va este nodo?» (spec del mapa, apartado 9) y de «qué luz toma
 * una línea». Puro: sin DOM ni VS Code; sirve igual en el webview y en `node --test`.
 *
 * Formato de módulo: script clásico con envoltura mínima (cuelga de `GrafoVista` en el navegador y
 * hace `module.exports` en Node). Es lo más simple que sirve a la vez para `<script src>` bajo una
 * política de contenido estricta (sin `import` ni empaquetador) y para `require` en las pruebas.
 */
(function (g) {
    'use strict';

    /** Niveles de luz. Los consume estilo.js (opacidad), dibujo.js (orden de pintado) y el pintor GPU. */
    var TENUE = 1;
    var MEDIA = 2;
    var PLENA = 3;

    /**
     * Calcula el nivel de luz de todos los nodos.
     *
     * Reglas: nivel 3 si el nodo es de un proyecto encendido; nivel 2 si tiene una relación FUERTE
     * directa con un nodo de nivel 3 (vale aunque esa clase esté quitada en la leyenda: la luz
     * describe el conocimiento que rodea al proyecto, no lo que hoy se pinta); nivel 1 el resto.
     * Sin ningún proyecto encendido, todos a nivel 2 (no hay a quién destacar y el corpus entero
     * debe verse).
     *
     * Una sola pasada sobre las relaciones basta: solo los nodos de nivel 3 propagan y ninguno de
     * ellos se modifica durante la pasada, así que no hay encadenamiento accidental a dos saltos.
     *
     * @param {ArrayLike<number>} proyectoDeNodo Índice de proyecto por nodo, -1 si no tiene.
     * @param {{proyectos: boolean[], sinProyecto: boolean}} encendido Qué proyectos están encendidos
     *        (por índice) y si lo está «Sin proyecto».
     * @param {Array<{a: ArrayLike<number>, b: ArrayLike<number>}>} fuertes Relaciones fuertes en
     *        columnas (extremo a, extremo b); índices dentro de `proyectoDeNodo`.
     * @returns {Uint8Array} Nivel (1, 2 o 3) por nodo.
     */
    function calcularNiveles(proyectoDeNodo, encendido, fuertes) {
        var n = proyectoDeNodo.length;
        var niveles = new Uint8Array(n);
        var hayEncendido = encendido.sinProyecto === true;
        for (var k = 0; k < encendido.proyectos.length && !hayEncendido; k++) {
            if (encendido.proyectos[k] === true) hayEncendido = true;
        }
        if (!hayEncendido) {
            niveles.fill(MEDIA);
            return niveles;
        }
        for (var i = 0; i < n; i++) {
            var p = proyectoDeNodo[i];
            var encendidoI = p < 0 ? encendido.sinProyecto === true : encendido.proyectos[p] === true;
            niveles[i] = encendidoI ? PLENA : TENUE;
        }
        for (var c = 0; c < fuertes.length; c++) {
            var a = fuertes[c].a;
            var b = fuertes[c].b;
            for (var e = 0; e < a.length; e++) {
                var x = a[e];
                var y = b[e];
                if (niveles[x] === PLENA && niveles[y] === TENUE) niveles[y] = MEDIA;
                else if (niveles[y] === PLENA && niveles[x] === TENUE) niveles[x] = MEDIA;
            }
        }
        return niveles;
    }

    /**
     * Luz de una línea: la de su extremo MÁS encendido. Es lo que hace que la fibra que sale de un
     * proyecto encendido se vea hasta el otro lado y que el mapa se lea como el tejido de lo que
     * está activo (con el extremo más apagado, toda línea que une un proyecto encendido con el
     * resto quedaba tenue y el proyecto parecía aislado). Cambió respecto a la spec original
     * (apartado 10, «el más apagado») al aprobar Javi el pintor GPU sobre capturas: el pintor
     * GPU ya se comporta así y el 2D de respaldo debe verse igual.
     *
     * Regla con dos copias a propósito: esta (JS, pintor 2D) y la de los sombreadores del crate
     * `engram-pintor` (Rust/WGSL), que calcula la luz de cada fibra desde las luces de sus nodos.
     * Si se cambia una hay que cambiar la otra.
     * @param {number} nivelA
     * @param {number} nivelB
     * @returns {number}
     */
    function nivelDeLinea(nivelA, nivelB) {
        return nivelA > nivelB ? nivelA : nivelB;
    }

    var api = { TENUE: TENUE, MEDIA: MEDIA, PLENA: PLENA, calcularNiveles: calcularNiveles, nivelDeLinea: nivelDeLinea };
    if (typeof module === 'object' && module.exports) module.exports = api;
    else (g.GrafoVista = g.GrafoVista || {}).luces = api;
})(typeof self !== 'undefined' ? self : this);
