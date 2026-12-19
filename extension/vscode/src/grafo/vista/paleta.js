'use strict';
/*
 * Dueño ÚNICO de «qué color de la paleta lleva cada proyecto encendido» (spec del mapa, apartado 17,
 * «Colores»). Puro: sin DOM ni VS Code; sirve igual en el webview y en `node --test`.
 *
 * REGLA: cada proyecto toma el primer color libre al encenderse y lo CONSERVA mientras siga
 * encendido; al apagarse lo suelta. Si al encenderse no queda ninguno libre, se reparte por turno
 * (un contador que da la vuelta), de modo que los colores repetidos se reparten por igual.
 *
 * POR QUÉ NO `proyecto % colores`: la posición en la lista entera no tiene nada que ver con lo
 * encendido, así que dos proyectos encendidos podían caer en el mismo color por pura casualidad
 * aunque quedasen colores libres (criterio 41). Y por qué se conserva mientras siga encendido:
 * encender o apagar OTRO proyecto no debe recolorear los demás.
 *
 * Lo comparten los dos pintores y la leyenda (a través del modelo): ninguno de ellos reparte colores
 * por su cuenta.
 */
(function (g) {
    'use strict';

    /**
     * Crea un reparto vacío.
     *
     * @param {number} numColores Colores de la paleta de proyectos (>= 1).
     * @returns {{
     *   encender: function(number): number, apagar: function(number), de: function(number): number,
     *   numColores: number
     * }} `encender(p)` asigna (o devuelve el que ya tiene) el color del proyecto `p`; `apagar(p)` lo
     *   libera; `de(p)` da su color o -1 si no está encendido.
     */
    function crearReparto(numColores) {
        var n = Math.max(1, Math.floor(numColores));
        var colorDe = new Map();
        var turno = 0;

        function libre() {
            var usados = new Array(n);
            colorDe.forEach(function (c) { usados[c] = true; });
            for (var c = 0; c < n; c++) if (!usados[c]) return c;
            return -1;
        }

        return {
            numColores: n,
            encender: function (proyecto) {
                if (colorDe.has(proyecto)) return colorDe.get(proyecto);
                var c = libre();
                if (c < 0) { c = turno % n; turno++; }
                colorDe.set(proyecto, c);
                return c;
            },
            apagar: function (proyecto) { colorDe.delete(proyecto); },
            de: function (proyecto) { return colorDe.has(proyecto) ? colorDe.get(proyecto) : -1; }
        };
    }

    var api = { crearReparto: crearReparto };
    if (typeof module === 'object' && module.exports) module.exports = api;
    else (g.GrafoVista = g.GrafoVista || {}).paleta = api;
})(typeof self !== 'undefined' ? self : this);
