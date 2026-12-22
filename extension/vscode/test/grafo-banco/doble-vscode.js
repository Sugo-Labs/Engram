'use strict';
/*
 * Doble de `acquireVsCodeApi` para el banco: el puente de la vista lo toma al cargar. Cada mensaje
 * de la vista pasa por `window.bancoRecibe` (lo define banco.js, que hace de «anfitrión»), y lo que el
 * banco manda a la vista, por `window.bancoEntrega` (lo pone el puente al empezar a escuchar).
 */
(function (g) {
    'use strict';
    g.acquireVsCodeApi = function () {
        return {
            postMessage: function (m) { if (g.bancoRecibe) g.bancoRecibe(m); },
            escuchar: function (manejador) { g.bancoEntrega = manejador; }
        };
    };
})(self);
