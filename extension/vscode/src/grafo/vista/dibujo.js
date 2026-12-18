'use strict';
/*
 * Pintor del mapa sobre un lienzo 2D. Solo pinta: no guarda estado, no escucha eventos y no decide
 * luces (las lee del modelo) ni geometría (la recibe en `vista`).
 *
 * RENDIMIENTO (criterio 31): el trazo se AGRUPA por estilo. Cada clase de relación usa un único
 * `Path2D` por nivel de luz (3 por clase), de modo que 26.000 líneas de entidad son 3 llamadas de
 * trazo y no 26.000. Los puntos igual: un trazado por combinación de color y nivel. Las líneas
 * totalmente fuera de pantalla se descartan antes de añadirlas al trazado.
 */
(function (g) {
    'use strict';

    var luces = g.GrafoVista.luces;
    var estilo = g.GrafoVista.estilo;
    var TAU = Math.PI * 2;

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
     * quede encima. Color: el del proyecto si está encendido; neutro para el resto.
     * @param {CanvasRenderingContext2D} ctx
     * @param {Object} p Parámetros del fotograma.
     * @param {Float32Array} sx
     * @param {Float32Array} sy
     */
    function pintarPuntos(ctx, p, sx, sy) {
        var m = p.modelo;
        var margen = estilo.RADIO_MAX + 2;
        // Clave de grupo: nivel (1..3) y color (-1 neutro, o índice de proyecto encendido).
        var grupos = new Map();
        for (var i = 0; i < m.n; i++) {
            var x = sx[i], y = sy[i];
            if (x < -margen || y < -margen || x > p.ancho + margen || y > p.alto + margen) continue;
            var pr = m.proyectoDe[i];
            var color = pr >= 0 && m.encendido.proyectos[pr] ? pr : -1;
            var clave = m.niveles[i] * 100000 + (color + 1);
            var trazo = grupos.get(clave);
            if (!trazo) { trazo = new Path2D(); grupos.set(clave, trazo); }
            trazo.moveTo(x + m.radios[i], y);
            trazo.arc(x, y, m.radios[i], 0, TAU);
        }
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

    (g.GrafoVista = g.GrafoVista || {}).dibujo = { dibujar: dibujar };
})(typeof self !== 'undefined' ? self : this);
