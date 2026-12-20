/*
 * SUGO Engram — Panel local · lado del panel de la pestaña «Mapa».
 * ─────────────────────────────────────────────────────────────────────────────
 * Dueño de DOS cosas, ninguna de las cuales vive en panel.js (que ya es muy grande):
 *   1. el FRAGMENTO de la dirección que trae engram panel o la extensión: la llave y las
 *      carpetas de trabajo (#llave=<llave>&carpetas=<ruta>&carpetas=<ruta>), y dónde se guardan;
 *   2. el MARCO que enseña la página del mapa (/panel/mapa/), creado una sola vez.
 *
 * La vista del mapa NO se toca ni se copia aquí: la página del marco la sirve el demonio y su único
 * dueño es la carpeta de la vista de la extensión. El anfitrión de esa página es
 * mapa/anfitrion-web.js; habla con panel.js por window.EngramPanelApi (misma procedencia, sin
 * mensajes entre ventanas), de modo que la llave, la API y el enrutado siguen teniendo un solo dueño.
 *
 * Vanilla JS, sin plantillas de texto. Mismo doble hogar que paginacion.js: script plano en el
 * navegador (global EngramPanelMapa) y require en las pruebas.
 */

'use strict';

(function (raiz) {
    /** Dirección de la página del mapa. Termina en /: el demonio sirve ahí su index.html. */
    var URL_MARCO = '/panel/mapa/';
    /** Clave de sessionStorage con las carpetas (JSON). Muere al cerrar la pestaña, como la llave. */
    var CLAVE_CARPETAS = 'engram-carpetas';
    var PREFIJO_LLAVE = 'llave=';
    var PREFIJO_CARPETA = 'carpetas=';

    // Respaldo si sessionStorage está bloqueado (panel dentro de un marco de terceros en el editor):
    // las carpetas viven mientras viva la página, como la llave en memoria.
    var enMemoria = [];
    var marco = null;
    var contenedorDelMarco = null;

    /**
     * Parte el fragmento de la dirección en llave y carpetas.
     *
     * Formato: llave=<llave> seguido, opcionalmente, de &carpetas=<ruta codificada> repetido.
     * Una ruta por parámetro (y no una lista en un solo valor) porque ninguna separación sobrevive a
     * todos los nombres de carpeta posibles, mientras que la codificación porcentual sí. La llave
     * llega SIN decodificar, exactamente como antes de existir las carpetas (el formato
     * #llave=<llave> sigue valiendo). Una carpeta mal codificada o vacía se ignora: el mapa solo
     * enciende proyectos con las que quedan y nunca se cae por una dirección mal compuesta.
     *
     * @param {string} hash Fragmento con o sin # inicial.
     * @returns {{llave: (string|null), carpetas: string[]}} llave es null si el fragmento no
     *          empieza por llave= (entonces no es una apertura nueva y no trae carpetas).
     */
    function leerFragmento(hash) {
        var h = String(hash || '').replace(/^#/, '');
        if (h.indexOf(PREFIJO_LLAVE) !== 0) return { llave: null, carpetas: [] };
        var partes = h.split('&');
        var carpetas = [];
        for (var i = 1; i < partes.length; i++) {
            if (partes[i].indexOf(PREFIJO_CARPETA) !== 0) continue;
            var ruta = decodificar(partes[i].slice(PREFIJO_CARPETA.length));
            if (ruta) carpetas.push(ruta);
        }
        return { llave: partes[0].slice(PREFIJO_LLAVE.length), carpetas: carpetas };
    }

    /** Decodifica un componente; '' si la codificación es inválida (nunca lanza). */
    function decodificar(texto) {
        try { return decodeURIComponent(texto); } catch (e) { return ''; }
    }

    /**
     * Fija las carpetas de esta pestaña (sustituye a las anteriores: una apertura nueva con
     * fragmento es la fuente de verdad, y sin carpetas deja todos los proyectos apagados).
     * @param {Storage|null} almacen sessionStorage (o null si no hay).
     * @param {string[]} carpetas Rutas absolutas.
     */
    function fijarCarpetas(almacen, carpetas) {
        enMemoria = carpetas.slice();
        if (!almacen) return;
        try { almacen.setItem(CLAVE_CARPETAS, JSON.stringify(carpetas)); } catch (e) { /* solo en memoria */ }
    }

    /**
     * Las carpetas de esta pestaña: las guardadas (sobreviven a F5) o, si el almacén falla, las de
     * memoria. Solo devuelve cadenas no vacías: lo guardado es entrada no fiable.
     * @param {Storage|null} almacen sessionStorage (o null si no hay).
     * @returns {string[]}
     */
    function carpetas(almacen) {
        var crudo = null;
        try { crudo = almacen ? almacen.getItem(CLAVE_CARPETAS) : null; } catch (e) { crudo = null; }
        if (crudo === null) return enMemoria.slice();
        try {
            var lista = JSON.parse(crudo);
            return Array.isArray(lista) ? lista.filter(function (c) { return typeof c === 'string' && c; }) : [];
        } catch (e) { return []; }
    }

    /**
     * Crea el marco de la página del mapa la primera vez que se entra en la pestaña y lo conserva
     * después: al cambiar de pestaña solo se oculta su sección, así volver del listado no recarga el
     * mapa (ni vuelve a pedir sus ~1 MB de datos). No se crea al arrancar: quien abre el panel
     * directamente en otra pestaña no paga el mapa.
     *
     * @param {HTMLElement} contenedor Elemento que aloja el marco.
     * @param {Document} documento Para crear el elemento.
     * @returns {HTMLIFrameElement} El marco (el mismo en todas las llamadas).
     */
    function asegurarMarco(contenedor, documento) {
        if (marco) return marco;
        marco = documento.createElement('iframe');
        marco.className = 'mapa-marco';
        marco.title = 'Mapa del corpus';
        marco.src = URL_MARCO;
        contenedor.appendChild(marco);
        contenedorDelMarco = contenedor;
        return marco;
    }

    /**
     * Olvida TODO lo que esta pestaña sabe del mapa: las carpetas (memoria y almacén) y el marco.
     * Lo llama el bloqueo por inactividad (a través de panel.js, dueño de la sesión): las carpetas
     * son rutas del equipo del usuario y el marco tiene el corpus pintado y la llave a mano en su
     * anfitrión. Tras esto asegurarMarco crearía uno nuevo, no reutilizaría el descartado.
     * @param {Storage|null} almacen sessionStorage (o null si no hay).
     */
    function olvidarCarpetas(almacen) {
        enMemoria = [];
        if (almacen) {
            try { almacen.removeItem(CLAVE_CARPETAS); } catch (e) { /* nada guardado */ }
        }
        if (marco && contenedorDelMarco) contenedorDelMarco.removeChild(marco);
        marco = null;
        contenedorDelMarco = null;
    }

    var api = {
        URL_MARCO: URL_MARCO,
        leerFragmento: leerFragmento,
        fijarCarpetas: fijarCarpetas,
        carpetas: carpetas,
        olvidarCarpetas: olvidarCarpetas,
        asegurarMarco: asegurarMarco
    };
    raiz.EngramPanelMapa = api;
    if (typeof module === 'object' && module.exports) module.exports = api;
})(typeof globalThis !== 'undefined' ? globalThis : this);
