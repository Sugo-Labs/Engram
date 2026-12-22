/*
 * SUGO Engram — Panel local: las preferencias agrupadas por capas (lógica pura, sin DOM).
 *
 * Define el global EngramPanelCapas, que consume panel.js. El demonio manda las capas en su orden
 * canónico, como { nombre, cuando, ficheros }; aquí no se reordena nada.
 */
(function (g) {
    'use strict';

    var BASE = 'base';

    /**
     * Reparte las preferencias en un grupo por capa. La base va siempre la primera, una capa sin
     * preferencias sale vacía y una preferencia cuya capa no venga en la lista no se pierde: abre
     * su propio grupo al final.
     *
     * @param {Array<{capa: string}>} preferencias
     * @param {Array<{nombre: string, cuando: ?string, ficheros: string[]}>} [capas]
     * @returns {Array<{nombre: string, cuando: ?string, ficheros: string[], preferencias: Object[]}>}
     */
    function agruparPorCapa(preferencias, capas) {
        var grupos = [];
        var porNombre = new Map();
        function grupo(capa) {
            var nombre = capa.nombre || BASE;
            var hallado = porNombre.get(nombre);
            if (!hallado) {
                hallado = { nombre: nombre, cuando: capa.cuando || null, ficheros: capa.ficheros || [], preferencias: [] };
                porNombre.set(nombre, hallado);
                grupos.push(hallado);
            }
            return hallado;
        }
        var lista = capas || [];
        if (!lista.some(function (c) { return c.nombre === BASE; })) grupo({ nombre: BASE });
        lista.forEach(grupo);
        preferencias.forEach(function (p) { grupo({ nombre: p.capa }).preferencias.push(p); });
        return grupos;
    }

    /** @returns {string} Nombre con que se enseña la capa. */
    function titulo(grupo) {
        return grupo.nombre === BASE ? 'Generales' : grupo.nombre;
    }

    /** @returns {string} Lo que sigue al nombre en la cabecera: recuento y cuándo se carga. */
    function resumen(grupo) {
        var n = grupo.preferencias.length;
        var cuando = grupo.nombre === BASE ? 'se cargan siempre' : grupo.cuando;
        return n + (n === 1 ? ' preferencia' : ' preferencias') + (cuando ? ' · ' + cuando : '');
    }

    /** @returns {string} Aviso del freno por ficheros de la capa, o vacío si no tiene. */
    function freno(grupo) {
        if (!grupo.ficheros.length) return '';
        return 'Tiene freno: escribir un fichero que case con ' + grupo.ficheros.join(', ') +
            ' sin haberla cargado se deniega.';
    }

    /** @returns {boolean} Cómo se ve el bloque mientras el usuario no lo toque. */
    function abiertaDeEntrada(grupo) {
        return grupo.nombre === BASE;
    }

    g.EngramPanelCapas = {
        agruparPorCapa: agruparPorCapa,
        titulo: titulo,
        resumen: resumen,
        freno: freno,
        abiertaDeEntrada: abiertaDeEntrada
    };
})(window);
