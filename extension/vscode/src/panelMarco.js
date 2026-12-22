'use strict';
/*
 * Documento del webview que embebe el Panel local: pone el marco con la dirección que le da el
 * anfitrión (panelWeb.js). Corre en el navegador del editor, después de grafo/vista/puente.js, que es
 * el dueño de cómo se habla con el anfitrión y de a quién se escucha.
 *
 * PORQUÉ no viene la dirección ya escrita en el documento: vale para UNA sola apertura, y el editor
 * vuelve a cargar el documento tal cual al llevar la pestaña a otra ventana o al recargar los webviews.
 * Al montarse avisa y el anfitrión pide una nueva al motor.
 *
 *   documento -> anfitrión: {type:'montado'}
 *   anfitrión -> documento: {type:'direccion', url:string}
 */
(function (g) {
    var puente = g.GrafoVista.puente;

    puente.escuchar(function (msg) {
        if (!msg || msg.type !== 'direccion' || typeof msg.url !== 'string') return;
        var marco = g.document.createElement('iframe');
        marco.title = 'Panel Engram';
        marco.src = msg.url;
        g.document.body.replaceChildren(marco);
    });
    puente.enviar({ type: 'montado' });
})(self);
