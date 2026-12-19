'use strict';
/*
 * Dueño ÚNICO de QUÉ dice la etiqueta que sale al señalar un Spark: número, disparador, tema,
 * proyecto, importancia y cuántas relaciones tiene de cada clase. Puro: devuelve líneas de texto y
 * mapa.js las pinta en el DOM (dónde y cómo se coloca es suyo; qué dice, de este módulo).
 *
 * Todo sale de datos que la vista ya tiene (el modelo); no se toca ninguna puerta del motor.
 */
(function (g) {
    'use strict';

    var estilo = typeof require === 'function' ? require('./estilo') : g.GrafoVista.estilo;

    /** Máximo de caracteres del disparador en la etiqueta. */
    var MAX_TEXTO = 220;

    /**
     * Relaciones del nodo por clase, en el orden de la leyenda. La clase de entidad viaja aparte y
     * puede no haber llegado: se escribe «…» en vez de un cero que mentiría.
     * @param {Object} modelo Modelo (modelo.js).
     * @param {number} i Índice del nodo.
     * @returns {string} p. ej. «Parecido 12 · Hermanas 3 · Recordados juntos 1 · Entidad compartida …».
     */
    function textoDeRelaciones(modelo, i) {
        var n = modelo.relacionesDe(i);
        return estilo.CLASES.map(function (c) {
            return c.etiqueta + ' ' + (n[c.clave] === undefined ? '…' : n[c.clave]);
        }).join(' · ');
    }

    /**
     * Líneas de la etiqueta de un nodo.
     * @param {Object} modelo Modelo (modelo.js) con los datos cargados.
     * @param {number} i Índice del nodo.
     * @returns {Array<{clase: string, texto: string}>} Líneas en orden; `clase` es la clase CSS de la línea.
     */
    function lineas(modelo, i) {
        var t = modelo.textos[i] || ['', ''];
        var p = modelo.proyectoDe[i];
        var disparador = String(t[0] || '');
        return [
            { clase: 'gv-info-id', texto: 'Spark #' + modelo.ids[i] },
            { clase: 'gv-info-trigger', texto: disparador.length > MAX_TEXTO ? disparador.slice(0, MAX_TEXTO) + '…' : disparador },
            { clase: 'gv-info-dato', texto: 'Tema: ' + (t[1] || '—') },
            { clase: 'gv-info-dato', texto: 'Proyecto: ' + (p >= 0 ? modelo.proyectos[p].nombre : 'Sin proyecto') },
            { clase: 'gv-info-dato', texto: 'Importancia: ' + modelo.importancias[i].toFixed(2).replace('.', ',') },
            { clase: 'gv-info-dato', texto: 'Relaciones: ' + textoDeRelaciones(modelo, i) }
        ];
    }

    var api = { lineas: lineas, textoDeRelaciones: textoDeRelaciones, MAX_TEXTO: MAX_TEXTO };
    if (typeof module === 'object' && module.exports) module.exports = api;
    else (g.GrafoVista = g.GrafoVista || {}).etiqueta = api;
})(typeof self !== 'undefined' ? self : this);
