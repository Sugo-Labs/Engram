'use strict';
/*
 * ÚNICO punto de la vista que toca algo de VS Code: `acquireVsCodeApi` (que solo puede llamarse una
 * vez por página, de ahí que viva aquí y no en cada módulo). Fuera de VS Code (panel web, banco de
 * pruebas) la página define su propio `acquireVsCodeApi` antes de cargar este script; sin él, «enviar
 * no hace nada».
 *
 * A QUIÉN SE ESCUCHA: solo al anfitrión. Cualquier ventana que tenga una referencia a esta puede
 * mandarle un evento `message`, y con él un mapa falso o un marco con la dirección que quiera.
 *   - Si el objeto de `acquireVsCodeApi` trae `escuchar` (panel web y banco), el anfitrión está en la
 *     propia página y entrega por llamada directa: no se atiende ningún evento `message`.
 *   - En VS Code se atienden los de la ventana que contiene a esta, comprobando a la vez quién manda
 *     (`source`) y desde qué origen (`origin`, único de cada webview).
 *
 * Protocolo de mensajes (vista <-> panel), formas exactas:
 *   panel -> vista: {type:'cargando'}
 *                   {type:'ajustes', animacion:boolean}   ajustes del usuario que cambian la vista (se manda antes de los datos y al cambiar el ajuste)
 *                   {type:'datos', datos:<respuesta de admin.grafo>, clases:{parecido,hermanas,juntas,entidad: boolean}}
 *                   {type:'entidad', revision:string, entidad:[[i,j,peso],...]}
 *                   {type:'sinEntidad', revision:string}  las relaciones por entidad no van a llegar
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
     * ¿Manda el evento la ventana que contiene a esta? VS Code redefine `window.parent` dentro del
     * webview, así que se mira al revés: que esta sea uno de los marcos del que manda.
     * @param {MessageEvent} e
     * @returns {boolean}
     */
    function esDelAnfitrion(e) {
        var emisor = e.source;
        if (!emisor || e.origin !== g.origin) return false;
        for (var i = 0; i < emisor.length; i++) if (emisor[i] === g) return true;
        return false;
    }

    /**
     * @param {function(Object): void} manejador Recibe cada mensaje panel -> vista.
     */
    function escuchar(manejador) {
        if (api && typeof api.escuchar === 'function') api.escuchar(manejador);
        else g.addEventListener('message', function (e) { if (esDelAnfitrion(e)) manejador(e.data); });
    }

    (g.GrafoVista = g.GrafoVista || {}).puente = { enviar: enviar, escuchar: escuchar };
})(typeof self !== 'undefined' ? self : this);
