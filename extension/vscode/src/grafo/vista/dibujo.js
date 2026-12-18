'use strict';
/*
 * Pintor del mapa sobre un lienzo 2D: el RESPALDO del pintor con GPU (pintor.js decide cuál pinta).
 * Solo pinta: no guarda estado, no escucha eventos y no decide luces (las lee del modelo), colores
 * de los nodos (`modelo.colorDeNodo`, que reparte paleta.js) ni geometría (la recibe en `vista`).
 *
 * RENDIMIENTO (criterios 31 y 36): el trazo se AGRUPA por estilo. Cada clase de relación usa un único
 * `Path2D` por nivel de luz (3 por clase), de modo que 26.000 líneas de entidad son 3 llamadas de
 * trazo y no 26.000. Los puntos igual: un trazado por combinación de color y nivel. Las líneas
 * totalmente fuera de pantalla se descartan antes de añadirlas al trazado.
 *
 * LUZ SUMADA: si el tema la pide (`tema.luzSumada`, solo oscuros) las líneas de las clases FUERTES
 * se pintan con 'lighter' (donde se cruzan se encienden) y los puntos a plena luz llevan un halo.
 * La clase de entidad (26.000 líneas en el corpus real) se pinta SIN sumar: sumar luz es lo que
 * disparaba el tiempo del fotograma (107 a 187 ms de media con entidad, medido en el prototipo) y
 * en esa clase, tenue y numerosa, apenas se nota. El pintor no decide nada de eso: obedece al tema.
 */
(function (g) {
    'use strict';

    var luces = typeof require === 'function' ? require('./luces') : g.GrafoVista.luces;
    var estilo = typeof require === 'function' ? require('./estilo') : g.GrafoVista.estilo;
    var TAU = Math.PI * 2;

    /** Radio del halo respecto al del punto, y lado en píxeles del sello pre-pintado. */
    var FACTOR_HALO = 3;
    var LADO_SELLO = 64;

    /**
     * Sellos de halo por tema y color. La clave es el OBJETO tema: `leerTema` devuelve uno nuevo al
     * cambiar el tema y el viejo se descarta con su caché (WeakMap), de modo que no hace falta
     * invalidar a mano ni queda un sello con el color del tema anterior.
     * @type {WeakMap<Object, Object<string, HTMLCanvasElement>>}
     */
    var sellosPorTema = new WeakMap();

    /**
     * Sello de halo de un color: lienzo auxiliar con degradado radial (opaco medio en el centro, casi
     * nada en el borde). Se pinta una vez por color y tema; `shadowBlur` cuesta un desenfoque por
     * punto y por fotograma, un `drawImage` de sello no. El color se vuelca y luego se recorta con
     * 'destination-in' para aceptar cualquier sintaxis CSS (hex, rgb, nombres) sin parsearla.
     * @param {Object} tema Objeto tema vigente (clave de la caché).
     * @param {string} color Color CSS.
     * @returns {HTMLCanvasElement}
     */
    function selloDeHalo(tema, color) {
        var porColor = sellosPorTema.get(tema);
        if (!porColor) { porColor = {}; sellosPorTema.set(tema, porColor); }
        if (porColor[color]) return porColor[color];
        var lienzo = document.createElement('canvas');
        lienzo.width = LADO_SELLO;
        lienzo.height = LADO_SELLO;
        var c = lienzo.getContext('2d');
        c.fillStyle = color;
        c.fillRect(0, 0, LADO_SELLO, LADO_SELLO);
        var mitad = LADO_SELLO / 2;
        var grad = c.createRadialGradient(mitad, mitad, 0, mitad, mitad, mitad);
        grad.addColorStop(0, 'rgba(0,0,0,0.6)');
        grad.addColorStop(0.35, 'rgba(0,0,0,0.3)');
        grad.addColorStop(1, 'rgba(0,0,0,0)');
        c.globalCompositeOperation = 'destination-in';
        c.fillStyle = grad;
        c.fillRect(0, 0, LADO_SELLO, LADO_SELLO);
        porColor[color] = lienzo;
        return lienzo;
    }

    /**
     * Pinta un fotograma completo.
     *
     * @param {CanvasRenderingContext2D} ctx
     * @param {Object} p Parámetros del fotograma.
     * @param {number} p.ancho Ancho CSS del lienzo (px).
     * @param {number} p.alto Alto CSS del lienzo (px).
     * @param {number} p.dpr Densidad de píxeles del dispositivo.
     * @param {Object} p.modelo Modelo de datos (modelo.js).
     * @param {{escala: number, ox: number, oy: number}} p.vista Transformación mapa a pantalla.
     * @param {Object<string, boolean>} p.clases Clases de relación pintadas.
     * @param {number} p.hover Nodo señalado, o -1.
     * @param {{paleta: string[], neutro: string, clases: Object<string, string>}} p.tema Colores.
     */
    function dibujar(ctx, p) {
        var m = p.modelo;
        var v = p.vista;
        ctx.setTransform(p.dpr, 0, 0, p.dpr, 0, 0);
        ctx.clearRect(0, 0, p.ancho, p.alto);
        if (m.n === 0) return;

        // Posiciones en pantalla: una vez por fotograma y reutilizadas por líneas y puntos.
        var sx = new Float32Array(m.n);
        var sy = new Float32Array(m.n);
        for (var i = 0; i < m.n; i++) {
            sx[i] = m.xs[i] * v.escala + v.ox;
            sy[i] = m.ys[i] * v.escala + v.oy;
        }

        pintarLineas(ctx, p, sx, sy);
        if (p.hover >= 0) pintarResaltado(ctx, p, sx, sy);
        pintarPuntos(ctx, p, sx, sy);
    }

    /**
     * Líneas de las clases activas, agrupadas por (clase, nivel de luz de la línea).
     * @param {CanvasRenderingContext2D} ctx
     * @param {Object} p Parámetros del fotograma (ver {@link dibujar}).
     * @param {Float32Array} sx
     * @param {Float32Array} sy
     */
    function pintarLineas(ctx, p, sx, sy) {
        var niveles = p.modelo.niveles;
        ctx.lineWidth = estilo.GROSOR_LINEA;
        for (var c = 0; c < estilo.CLASES.length; c++) {
            var clase = estilo.CLASES[c];
            var col = p.modelo.relaciones[clase.clave];
            if (!p.clases[clase.clave] || !col) continue;
            // Suma de luz: sin ella, líneas superpuestas se tapan; con ella se encienden (efecto
            // neurona). Solo las clases fuertes: la de entidad, numerosísima, se pinta sin sumar
            // (ver la cabecera: es lo que disparaba el tiempo).
            ctx.globalCompositeOperation = p.tema.luzSumada && clase.fuerte ? 'lighter' : 'source-over';
            var trazos = [new Path2D(), new Path2D(), new Path2D()];
            var usado = [false, false, false];
            for (var e = 0; e < col.n; e++) {
                var a = col.a[e];
                var b = col.b[e];
                var ax = sx[a], ay = sy[a], bx = sx[b], by = sy[b];
                if ((ax < 0 && bx < 0) || (ay < 0 && by < 0) || (ax > p.ancho && bx > p.ancho) || (ay > p.alto && by > p.alto)) continue;
                var k = luces.nivelDeLinea(niveles[a], niveles[b]) - 1;
                trazos[k].moveTo(ax, ay);
                trazos[k].lineTo(bx, by);
                usado[k] = true;
            }
            ctx.strokeStyle = p.tema.clases[clase.clave];
            for (var k2 = 0; k2 < 3; k2++) {
                if (!usado[k2]) continue;
                ctx.globalAlpha = estilo.opacidadDeNivel(k2 + 1) * clase.factor;
                ctx.stroke(trazos[k2]);
            }
        }
        ctx.globalAlpha = 1;
        ctx.globalCompositeOperation = 'source-over';
    }

    /**
     * Todas las líneas del punto señalado, de TODAS las clases cargadas (incluida entidad aunque
     * la leyenda la tenga quitada), a opacidad alta y más gruesas.
     * @param {CanvasRenderingContext2D} ctx
     * @param {Object} p Parámetros del fotograma.
     * @param {Float32Array} sx
     * @param {Float32Array} sy
     */
    function pintarResaltado(ctx, p, sx, sy) {
        var inc = p.modelo.incidentes(p.hover);
        ctx.lineWidth = estilo.GROSOR_LINEA_RESALTADA;
        ctx.globalAlpha = estilo.OPACIDAD_LINEA_RESALTADA;
        for (var c = 0; c < estilo.CLASES.length; c++) {
            var clave = estilo.CLASES[c].clave;
            var vecinos = inc[clave];
            if (!vecinos || vecinos.length === 0) continue;
            var trazo = new Path2D();
            for (var q = 0; q < vecinos.length; q++) {
                trazo.moveTo(sx[p.hover], sy[p.hover]);
                trazo.lineTo(sx[vecinos[q]], sy[vecinos[q]]);
            }
            ctx.strokeStyle = p.tema.clases[clave];
            ctx.stroke(trazo);
        }
        ctx.globalAlpha = 1;
    }

    /**
     * Puntos agrupados por (color, nivel), del más apagado al más encendido para que la luz plena
     * quede encima. Color: el del proyecto si está encendido; neutro para el resto (ambos salen de
     * `modelo.colorDeNodo`: 0 neutro, k el color k-1 de la paleta).
     * @param {CanvasRenderingContext2D} ctx
     * @param {Object} p Parámetros del fotograma.
     * @param {Float32Array} sx
     * @param {Float32Array} sy
     */
    function pintarPuntos(ctx, p, sx, sy) {
        var m = p.modelo;
        var margen = estilo.RADIO_MAX + 2;
        // Clave de grupo: nivel (1..3) y color de nodo (0 neutro, k color k-1 de la paleta).
        var grupos = new Map();
        for (var i = 0; i < m.n; i++) {
            var x = sx[i], y = sy[i];
            if (x < -margen || y < -margen || x > p.ancho + margen || y > p.alto + margen) continue;
            var clave = m.niveles[i] * 100000 + m.colorDeNodo[i];
            var trazo = grupos.get(clave);
            if (!trazo) { trazo = new Path2D(); grupos.set(clave, trazo); }
            trazo.moveTo(x + m.radios[i], y);
            trazo.arc(x, y, m.radios[i], 0, TAU);
        }
        if (p.tema.luzSumada) pintarHalos(ctx, p, sx, sy, margen);
        for (var nivel = luces.TENUE; nivel <= luces.PLENA; nivel++) {
            ctx.globalAlpha = estilo.opacidadDeNivel(nivel);
            grupos.forEach(function (trazo, clave) {
                if (Math.floor(clave / 100000) !== nivel) return;
                var idx = (clave % 100000) - 1;
                ctx.fillStyle = idx < 0 ? p.tema.neutro : estilo.colorDeProyecto(p.tema, idx);
                ctx.fill(trazo);
            });
        }
        ctx.globalAlpha = 1;
        if (p.hover >= 0) pintarAnillos(ctx, p, sx, sy);
    }

    /**
     * Halo de los puntos a PLENA luz de un proyecto encendido (los de media luz y apagados no lo
     * llevan: el resplandor es lo que distingue lo que está activo). Un `drawImage` del sello del
     * color del proyecto, aditivo, antes de los puntos para que estos queden nítidos encima.
     * @param {CanvasRenderingContext2D} ctx
     * @param {Object} p Parámetros del fotograma.
     * @param {Float32Array} sx
     * @param {Float32Array} sy
     * @param {number} margen Margen de descarte fuera de pantalla.
     */
    function pintarHalos(ctx, p, sx, sy, margen) {
        var m = p.modelo;
        var holgura = margen + estilo.RADIO_MAX * FACTOR_HALO;
        ctx.globalCompositeOperation = 'lighter';
        ctx.globalAlpha = 1;
        for (var i = 0; i < m.n; i++) {
            if (m.niveles[i] !== luces.PLENA || m.colorDeNodo[i] === 0) continue;
            var x = sx[i], y = sy[i];
            if (x < -holgura || y < -holgura || x > p.ancho + holgura || y > p.alto + holgura) continue;
            var r = m.radios[i] * FACTOR_HALO;
            ctx.drawImage(selloDeHalo(p.tema, estilo.colorDeProyecto(p.tema, m.colorDeNodo[i] - 1)), x - r, y - r, r * 2, r * 2);
        }
        ctx.globalCompositeOperation = 'source-over';
    }

    /**
     * Anillo sobre el punto señalado y sus vecinos, para que se vean aunque estén a luz tenue.
     * @param {CanvasRenderingContext2D} ctx
     * @param {Object} p Parámetros del fotograma.
     * @param {Float32Array} sx
     * @param {Float32Array} sy
     */
    function pintarAnillos(ctx, p, sx, sy) {
        var m = p.modelo;
        var inc = m.incidentes(p.hover);
        var trazo = new Path2D();
        Object.keys(inc).forEach(function (clave) {
            for (var q = 0; q < inc[clave].length; q++) {
                var j = inc[clave][q];
                trazo.moveTo(sx[j] + m.radios[j] + 1.5, sy[j]);
                trazo.arc(sx[j], sy[j], m.radios[j] + 1.5, 0, TAU);
            }
        });
        ctx.lineWidth = 1;
        ctx.strokeStyle = p.tema.neutro;
        ctx.stroke(trazo);
        ctx.lineWidth = 2;
        ctx.strokeStyle = p.tema.neutro;
        ctx.beginPath();
        ctx.arc(sx[p.hover], sy[p.hover], m.radios[p.hover] + 3, 0, TAU);
        ctx.stroke();
    }

    var api = { dibujar: dibujar };
    if (typeof module === 'object' && module.exports) module.exports = api;
    else (g.GrafoVista = g.GrafoVista || {}).dibujo = api;
})(typeof self !== 'undefined' ? self : this);
