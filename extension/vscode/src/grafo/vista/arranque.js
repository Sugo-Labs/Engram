'use strict';
/*
 * Arranque en el webview de VS Code: monta el mapa en el contenedor de la página con el puente real.
 * Va en un script aparte (y no dentro de mapa.js) porque la política de contenido prohíbe scripts en
 * línea y porque el banco de pruebas monta el mapa por su cuenta, con su propio puente.
 */
(function (g) {
    'use strict';
    g.GrafoVista.mapa.crear(document.getElementById('grafo'), g.GrafoVista.puente);
})(self);
