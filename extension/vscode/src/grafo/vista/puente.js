'use strict';
/*
 * ÚNICO punto de la vista que toca algo de VS Code: `acquireVsCodeApi` (que solo puede llamarse una
 * vez por página, de ahí que viva aquí y no en cada módulo). Fuera de VS Code (banco de pruebas,
 * futuro panel web) la función no existe: el puente degrada a «enviar no hace nada» y la página
 * anfitriona puede definir su propio `acquireVsCodeApi` de doble antes de cargar este script.
 *
 * Protocolo de mensajes (vista <-> panel), formas exactas:
 *   panel -> vista: {type:'cargando'}
 *                   {type:'ajustes', animacion:boolean}   ajustes del usuario que cambian la vista (se manda antes de los datos y al cambiar el ajuste)
 *                   {type:'datos', datos:<respuesta de admin.grafo>, clases:{parecido,hermanas,juntas,entidad: boolean}}
 *                   {type:'entidad', revision:string, entidad:[[i,j,peso],...]}
 *                   {type:'error', mensaje:string}
 *   vista -> panel: {type:'listo'}                      la vista está montada: pide los datos
 *                   {type:'recargar'}                   botón Recargar o Reintentar
 *                   {type:'clases', clases:{...}}       la leyenda cambió: el panel la recuerda
 *                   {type:'abrirDetalle', id:number}    pulsar un punto: id del Spark
 */
(function (g) {
    'use strict';

    var api = typeof g.acquireVsCodeApi === 'function' ? g.acquireVsCodeApi() : null;

    /**
     * @param {Object} mensaje Mensaje vista -> panel.
     */
    function enviar(mensaje) {
        if (api) api.postMessage(mensaje);
    }

    /**
     * @param {function(Object): void} manejador Recibe cada mensaje panel -> vista.
     */
    function escuchar(manejador) {
        g.addEventListener('message', function (e) { manejador(e.data); });
    }

    (g.GrafoVista = g.GrafoVista || {}).puente = { enviar: enviar, escuchar: escuchar };
})(typeof self !== 'undefined' ? self : this);
