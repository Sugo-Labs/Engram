'use strict';
/*
 * Dueño ÚNICO del aspecto del mapa y del vocabulario de clases de relación: opacidades por luz,
 * radios, colores (variables del tema de VS Code con valores de respaldo) PARA LOS DOS PINTORES (el 2D
 * los lee como CSS; el de GPU, como números por `coloresGpu`), etiquetas y clases pintadas de entrada. Todos los números «de partida» que se afinarán viven AQUÍ y solo aquí.
 *
 * Lo comparten el webview y el panel del lado de la extensión (que lo `require`), de modo que las
 * claves de clase del protocolo («parecido», «hermanas», «juntas», «entidad») tienen un único dueño.
 */
(function (g) {
    'use strict';

    /** Opacidad de un punto según su nivel de luz (índice = nivel - 1: tenue, media, plena). */
    var OPACIDAD_POR_NIVEL = [0.25, 0.6, 1];

    /** Radio del punto en píxeles: de la importancia más baja a la más alta. */
    var RADIO_MIN = 2;
    var RADIO_MAX = 6;

    /** Grosor de las líneas normales y de las resaltadas al señalar un punto. */
    var GROSOR_LINEA = 1;
    var GROSOR_LINEA_RESALTADA = 1.6;
    var OPACIDAD_LINEA_RESALTADA = 0.95;

    /**
     * Las cuatro clases de relación, en el orden de la leyenda. `fuerte` decide qué clases cuentan
     * para la luz de nivel 2 y cuáles se pintan de entrada. `factor` atenúa la clase sobre la luz de
     * su línea (la de entidad es muy numerosa: más tenue para no apelmazar el mapa).
     *
     * Los colores de línea son una gama PROPIA, eléctrica y FRÍA (cian, azul, violeta;
     * `--engram-linea-*`, definida por tipo de tema en mapa.css), disjunta de la paleta de proyectos
     * (cálida): antes compartían los azules, verdes, naranjas y morados del tema y una línea
     * «Hermanas» se confundía con un proyecto verde. La
     * disjunción la fija una prueba (ninguna variable de CLASES puede estar en PALETA).
     */
    var CLASES = [
        { clave: 'parecido', etiqueta: 'Parecido', fuerte: true, factor: 0.55, variable: '--engram-linea-parecido', respaldo: '#2fd3ff' },
        { clave: 'hermanas', etiqueta: 'Hermanas', fuerte: true, factor: 0.55, variable: '--engram-linea-hermanas', respaldo: '#4d7cff' },
        { clave: 'juntas', etiqueta: 'Recordados juntos', fuerte: true, factor: 0.55, variable: '--engram-linea-juntas', respaldo: '#b06cff' },
        { clave: 'entidad', etiqueta: 'Entidad compartida', fuerte: false, factor: 0.3, variable: '--engram-linea-entidad', respaldo: '#5a6a8a' }
    ];

    /**
     * Variables (con respaldo) de la paleta de proyectos encendidos, en orden de reparto: naranja,
     * verde, rojo, magenta y amarillo (cinco colores, sin ningún tono de la gama de líneas: el violeta
     * es de línea), y del neutro del resto.
     *
     * Por qué el amarillo va el ÚLTIMO y es una variable PROPIA (`--engram-amarillo-mapa`, en mapa.css
     * por tipo de tema): `--vscode-charts-yellow` es en los temas oscuros un ámbar casi igual al
     * naranja y, con tres proyectos encendidos (los tres primeros colores), siempre coincidían. Así el
     * limón claro solo aparece con cinco proyectos y no depende de lo que defina cada tema. El respaldo
     * es el del tema oscuro.
     */
    var PALETA = [
        { variable: '--vscode-charts-orange', respaldo: '#d18616' },
        { variable: '--vscode-charts-green', respaldo: '#89d185' },
        { variable: '--vscode-charts-red', respaldo: '#f14c4c' },
        { variable: '--vscode-terminal-ansiMagenta', respaldo: '#bc3fbc' },
        { variable: '--engram-amarillo-mapa', respaldo: '#f2e05a' }
    ];
    var NEUTRO = { variable: '--vscode-descriptionForeground', respaldo: '#9d9d9d' };

    /** Colores de la paleta de proyectos: el reparto (paleta.js) no puede dar más índices que esto. */
    var NUM_COLORES_PROYECTO = PALETA.length;

    /**
     * Colores que solo usa el pintor con GPU y que por eso no salen del tema de VS Code (el fondo de
     * ese mapa es SIEMPRE casi negro, sea cual sea el editor oscuro): el fondo liso y el neutro del
     * tejido (azul grisáceo, 0,40 / 0,44 / 0,58 en 0..1) de los Sparks que no son de un proyecto
     * encendido. Valores en mapa.css, por tipo de tema, como las líneas; los respaldos son los
     * aprobados por Javi (18/12/2026) por si la hoja no los define (banco, temas raros).
     */
    var FONDO_GPU = { variable: '--engram-fondo-gpu', respaldo: '#090a11' };
    var TEJIDO_GPU = { variable: '--engram-tejido-gpu', respaldo: '#667094' };

    /**
     * Propiedad (en mapa.css, por tipo de tema) que activa la luz que se suma: 1 en los temas
     * oscuros, 0 en los claros. Sobre fondo claro sumar luz no enciende nada (satura a blanco), por
     * eso el tema decide y el pintor solo obedece.
     */
    var VARIABLE_LUZ_SUMADA = '--engram-luz-sumada';

    /**
     * Estado de la leyenda de partida: las tres clases fuertes pintadas, la de entidad no (sirve para
     * colocar y aparece al señalar un punto o al activarla).
     * @returns {Object<string, boolean>}
     */
    function clasesPorDefecto() {
        var r = {};
        for (var i = 0; i < CLASES.length; i++) r[CLASES[i].clave] = CLASES[i].fuerte;
        return r;
    }

    /**
     * Normaliza una leyenda recordada (puede venir de un `globalState` antiguo o manipulado): solo
     * claves conocidas y booleanas; lo demás cae al valor de partida.
     * @param {*} crudo
     * @returns {Object<string, boolean>}
     */
    function normalizarClases(crudo) {
        var r = clasesPorDefecto();
        if (crudo && typeof crudo === 'object') {
            for (var i = 0; i < CLASES.length; i++) {
                var v = crudo[CLASES[i].clave];
                if (typeof v === 'boolean') r[CLASES[i].clave] = v;
            }
        }
        return r;
    }

    /**
     * Radio en píxeles de un punto según su importancia (0 a 1; fuera de rango se recorta).
     * @param {number} importancia
     * @returns {number}
     */
    function radioDeImportancia(importancia) {
        var t = importancia > 0 ? (importancia < 1 ? importancia : 1) : 0;
        return RADIO_MIN + (RADIO_MAX - RADIO_MIN) * t;
    }

    /**
     * Opacidad de un punto o línea según su nivel de luz (1, 2 o 3).
     * @param {number} nivel
     * @returns {number}
     */
    function opacidadDeNivel(nivel) {
        return OPACIDAD_POR_NIVEL[nivel - 1];
    }

    /**
     * Componentes RGB (0..1, sin gamma: los del color CSS entre 255) de un color CSS. Entiende lo que
     * escribe VS Code en sus variables y lo que se escribe en mapa.css: `#rgb`, `#rgba`,
     * `#rrggbb`, `#rrggbbaa` y `rgb()`/`rgba()` con enteros. El alfa se ignora: el pintor GPU pinta
     * sobre su propio fondo y el 2D sobre el del editor, no mezcla el color con otro.
     * @param {string} css
     * @returns {?number[]} `[r, g, b]`, o null si no se entiende.
     */
    function aRgb(css) {
        var t = String(css || '').trim().toLowerCase();
        var m = /^#([0-9a-f]{3,8})$/.exec(t);
        if (m && (m[1].length === 3 || m[1].length === 4)) {
            return [0, 1, 2].map(function (k) { return parseInt(m[1][k] + m[1][k], 16) / 255; });
        }
        if (m && (m[1].length === 6 || m[1].length === 8)) {
            return [0, 2, 4].map(function (k) { return parseInt(m[1].slice(k, k + 2), 16) / 255; });
        }
        m = /^rgba?\(\s*(\d{1,3})\s*[, ]\s*(\d{1,3})\s*[, ]\s*(\d{1,3})\s*(?:[,/]\s*[\d.]+%?\s*)?\)$/.exec(t);
        if (m) {
            var rgb = [m[1], m[2], m[3]].map(function (x) { return Number(x) / 255; });
            return rgb.every(function (x) { return x <= 1; }) ? rgb : null;
        }
        return null;
    }

    /**
     * Lee un color de una variable CSS; si el tema no la define, o la define con algo que no se
     * entiende como color, usa el respaldo. Lo segundo importa porque el pintor GPU necesita los
     * números (`aRgb`) y un valor ilegible no debe llegar hasta él.
     * @param {{getPropertyValue: function(string): string}} estilo Estilo computado de la raíz.
     * @param {{variable: string, respaldo: string}} def
     * @returns {string}
     */
    function leerColor(estilo, def) {
        var v = String(estilo.getPropertyValue(def.variable) || '').trim();
        return v && aRgb(v) ? v : def.respaldo;
    }

    /**
     * Resuelve todos los colores del mapa contra el tema vigente. Se vuelve a llamar cuando el tema
     * cambia (VS Code reescribe las variables en la raíz del documento del webview y pone la clase del tipo
     * de tema en el `body`).
     *
     * @param {{getPropertyValue: function(string): string}} estilo `getComputedStyle(body)`: desde el `body` se ven
     *        tanto las variables del tema (heredadas de la raíz) como las `--engram-linea-*`, que mapa.css
     *        define bajo la clase de tema del propio `body` y que la raíz no puede ver.
     * @returns {{paleta: string[], neutro: string, clases: Object<string, string>, luzSumada: boolean,
     *            fondoGpu: string, tejidoGpu: string}} `luzSumada` vale también como «tema oscuro»: es
     *          lo que decide si se intenta el pintor GPU (pintor.js).
     */
    function leerTema(estilo) {
        var clases = {};
        for (var i = 0; i < CLASES.length; i++) clases[CLASES[i].clave] = leerColor(estilo, CLASES[i]);
        var luzSumada = String(estilo.getPropertyValue(VARIABLE_LUZ_SUMADA) || '').trim() === '1';
        return {
            paleta: PALETA.map(function (d) { return leerColor(estilo, d); }), neutro: leerColor(estilo, NEUTRO),
            clases: clases, luzSumada: luzSumada, fondoGpu: leerColor(estilo, FONDO_GPU), tejidoGpu: leerColor(estilo, TEJIDO_GPU)
        };
    }

    /**
     * Color de un proyecto encendido por su posición en la PALETA (no por índice de proyecto): quién
     * lleva cuál lo decide paleta.js (primer color libre al encenderse) y llega por el modelo.
     * @param {{paleta: string[]}} tema
     * @param {number} indicePaleta Posición en la paleta (>= 0; se da la vuelta si se pasa).
     * @returns {string}
     */
    function colorDeProyecto(tema, indicePaleta) {
        return tema.paleta[indicePaleta % tema.paleta.length];
    }

    /**
     * Los colores del tema como los pide el pintor con GPU (componentes 0..1, arreglos planos): uno
     * por clase de línea en el orden de CLASES (que es el código de clase del crate), el fondo, el
     * neutro de los anillos y los colores de nodo. En `nodo` el 0 es el neutro del tejido y del 1 en
     * adelante van los de la paleta: el índice de color de cada nodo (`modelo.colorDeNodo`) apunta
     * ahí, y es el mismo que usa el 2D (que descuenta el 1). Único sitio que traduce el tema a
     * números: el pintor no trae colores propios.
     * @param {Object} tema Resultado de {@link leerTema}.
     * @returns {{clases: number[], fondo: number[], neutro: number[], nodo: number[]}}
     */
    function coloresGpu(tema) {
        var clases = [];
        for (var i = 0; i < CLASES.length; i++) clases = clases.concat(aRgb(tema.clases[CLASES[i].clave]));
        var nodo = aRgb(tema.tejidoGpu);
        for (var k = 0; k < tema.paleta.length; k++) nodo = nodo.concat(aRgb(tema.paleta[k]));
        return { clases: clases, fondo: aRgb(tema.fondoGpu), neutro: aRgb(tema.neutro), nodo: nodo };
    }

    var api = {
        CLASES: CLASES, RADIO_MIN: RADIO_MIN, RADIO_MAX: RADIO_MAX, GROSOR_LINEA: GROSOR_LINEA,
        GROSOR_LINEA_RESALTADA: GROSOR_LINEA_RESALTADA, OPACIDAD_LINEA_RESALTADA: OPACIDAD_LINEA_RESALTADA,
        clasesPorDefecto: clasesPorDefecto, normalizarClases: normalizarClases,
        radioDeImportancia: radioDeImportancia, opacidadDeNivel: opacidadDeNivel,
        leerTema: leerTema, colorDeProyecto: colorDeProyecto, NUM_COLORES_PROYECTO: NUM_COLORES_PROYECTO,
        aRgb: aRgb, coloresGpu: coloresGpu
    };
    if (typeof module === 'object' && module.exports) module.exports = api;
    else (g.GrafoVista = g.GrafoVista || {}).estilo = api;
})(typeof self !== 'undefined' ? self : this);
