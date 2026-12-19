'use strict';
/*
 * Pintor del mapa sobre un lienzo 2D: el RESPALDO del pintor con GPU (pintor.js decide cuál pinta).
 * Solo pinta: no guarda estado, no escucha eventos y no decide luces (las lee del modelo), colores
 * de los nodos (`modelo.colorDeNodo`, que reparte paleta.js) ni perspectiva (recibe la proyección que
 * le da camara.js y le pide a esta el paso a pantalla y las reglas de profundidad).
 *
 * 3D PROYECTADO: pinta la misma escena que la GPU con la misma cámara. Lo lejano sale más pequeño y
 * más tenue (por bandas de profundidad, para no perder el trazo por lotes); las líneas van rectas
 * (las fibras curvas son de la GPU) y no hay giro automático ni impulsos (eso es de quien anima).
 *
 * RENDIMIENTO (criterios 31 y 36): el trazo se AGRUPA por estilo. Cada clase de relación usa un único
 * `Path2D` por nivel de luz y banda de profundidad (12 por clase), de modo que 26.000 líneas de
 * entidad son 12 llamadas de trazo y no 26.000. Los puntos igual: un trazado por combinación de color y nivel. Las líneas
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
    var camara = typeof require === 'function' ? require('./camara') : g.GrafoVista.camara;
    var TAU = Math.PI * 2;

    /** Bandas de profundidad en que se reparte el volumen de la escena (más bandas, más suave y más trazos). */
    var BANDAS = 4;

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
     * Posiciones en pantalla de todos los nodos con la proyección de la cámara, y lo que depende de
     * su profundidad: radio visible y banda de profundidad. Una sola vez por fotograma; líneas y
     * puntos lo reutilizan. Los nodos detrás de la cámara quedan con `sw` por debajo de PROF_W_MIN y
     * no se pintan.
     *
     * @param {Object} p Parámetros del fotograma (ver {@link dibujar}).
     * @returns {{sx: Float32Array, sy: Float32Array, sw: Float32Array, sr: Float32Array, sb: Uint8Array}}
     */
    function proyectarNodos(p) {
        var m = p.modelo;
        var sx = new Float32Array(m.n);
        var sy = new Float32Array(m.n);
        var sw = new Float32Array(m.n);
        var sr = new Float32Array(m.n);
        var sb = new Uint8Array(m.n);
        var s = [0, 0, 0];
        for (var i = 0; i < m.n; i++) {
            camara.proyectar(p.proy, m.xs[i], m.ys[i], m.zs[i], s);
            sx[i] = s[0];
            sy[i] = s[1];
            sw[i] = s[2];
            if (s[2] < camara.PROF_W_MIN) continue;
            sr[i] = m.radios[i] * camara.escalaDeProfundidad(p.proy, s[2]);
            sb[i] = bandaDe(p.proy, s[2]);
        }
        return { sx: sx, sy: sy, sw: sw, sr: sr, sb: sb };
    }

    /**
     * Banda de profundidad (0 la más cercana) de una profundidad de vista. Agrupar por bandas es lo
     * que permite dar opacidad por distancia sin perder el trazo por lotes: cada (clase, luz, banda)
     * sigue siendo UN `Path2D`.
     * @param {Object} proy Proyección (camara.proyeccion).
     * @param {number} w Profundidad de vista.
     * @returns {number}
     */
    function bandaDe(proy, w) {
        return Math.min(Math.floor(camara.profundidad(proy, w) * BANDAS), BANDAS - 1);
    }

    /**
     * Luz relativa (0..1) de cada banda: la atenuación por profundidad de su punto medio, dividida
     * por la de lo más cercano. Con opacidad no se puede pasar de 1, así que lo cercano queda a 1 y
     * lo lejano se apaga; la GPU, que suma luz, sí puede dar más que 1 delante.
     * @param {Object} proy Proyección.
     * @returns {number[]}
     */
    function luzDeBandas(proy) {
        var luz = [];
        for (var b = 0; b < BANDAS; b++) {
            var w = proy.dist - proy.radio + ((b + 0.5) / BANDAS) * 2 * proy.radio;
            luz.push(camara.atenuacion(proy, w) / camara.ATENUACION_MAX);
        }
        return luz;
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
     * @param {{m: Float32Array, ancho: number, alto: number, dist: number, radio: number}} p.proy
     *        Proyección de la cámara (camara.proyeccion): el 2D no calcula ninguna por su cuenta.
     * @param {Object<string, boolean>} p.clases Clases de relación pintadas.
     * @param {number} p.hover Nodo señalado, o -1.
     * @param {{paleta: string[], neutro: string, clases: Object<string, string>}} p.tema Colores.
     */
    function dibujar(ctx, p) {
        var m = p.modelo;
        ctx.setTransform(p.dpr, 0, 0, p.dpr, 0, 0);
        ctx.clearRect(0, 0, p.ancho, p.alto);
        if (m.n === 0) return;

        var e = proyectarNodos(p);
        e.luz = luzDeBandas(p.proy);
        pintarLineas(ctx, p, e);
        if (p.hover >= 0) pintarResaltado(ctx, p, e);
        pintarPuntos(ctx, p, e);
    }

    /**
     * Líneas de las clases activas, agrupadas por (clase, nivel de luz de la línea, banda de
     * profundidad), de la banda más lejana a la más cercana. La banda de una línea es la media de las
     * de sus extremos; una línea con un extremo detrás de la cámara no se pinta.
     * @param {CanvasRenderingContext2D} ctx
     * @param {Object} p Parámetros del fotograma (ver {@link dibujar}).
     * @param {Object} e Nodos proyectados ({@link proyectarNodos}) y luz por banda.
     */
    function pintarLineas(ctx, p, e) {
        var niveles = p.modelo.niveles;
        var sx = e.sx, sy = e.sy;
        ctx.lineWidth = estilo.GROSOR_LINEA;
        for (var c = 0; c < estilo.CLASES.length; c++) {
            var clase = estilo.CLASES[c];
            var col = p.modelo.relaciones[clase.clave];
            if (!p.clases[clase.clave] || !col) continue;
            // Suma de luz: sin ella, líneas superpuestas se tapan; con ella se encienden (efecto
            // neurona). Solo las clases fuertes: la de entidad, numerosísima, se pinta sin sumar
            // (ver la cabecera: es lo que disparaba el tiempo).
            ctx.globalCompositeOperation = p.tema.luzSumada && clase.fuerte ? 'lighter' : 'source-over';
            var trazos = [];
            var usado = [];
            for (var q = 0; q < 3 * BANDAS; q++) { trazos.push(new Path2D()); usado.push(false); }
            for (var k = 0; k < col.n; k++) {
                var a = col.a[k];
                var b = col.b[k];
                if (e.sw[a] < camara.PROF_W_MIN || e.sw[b] < camara.PROF_W_MIN) continue;
                var ax = sx[a], ay = sy[a], bx = sx[b], by = sy[b];
                if ((ax < 0 && bx < 0) || (ay < 0 && by < 0) || (ax > p.ancho && bx > p.ancho) || (ay > p.alto && by > p.alto)) continue;
                var idx = (luces.nivelDeLinea(niveles[a], niveles[b]) - 1) * BANDAS + ((e.sb[a] + e.sb[b]) >> 1);
                trazos[idx].moveTo(ax, ay);
                trazos[idx].lineTo(bx, by);
                usado[idx] = true;
            }
            ctx.strokeStyle = p.tema.clases[clase.clave];
            // De lo lejano a lo cercano: lo de delante queda encima.
            for (var banda = BANDAS - 1; banda >= 0; banda--) {
                for (var nivel = 0; nivel < 3; nivel++) {
                    var i2 = nivel * BANDAS + banda;
                    if (!usado[i2]) continue;
                    ctx.globalAlpha = Math.min(estilo.opacidadDeNivel(nivel + 1) * clase.factor * e.luz[banda], 1);
                    ctx.stroke(trazos[i2]);
                }
            }
        }
        ctx.globalAlpha = 1;
        ctx.globalCompositeOperation = 'source-over';
    }

    /**
     * Todas las líneas del punto señalado, de TODAS las clases cargadas (incluida entidad aunque
     * la leyenda la tenga quitada), a opacidad alta y más gruesas. Sin atenuación por profundidad:
     * son lo que el usuario está mirando.
     * @param {CanvasRenderingContext2D} ctx
     * @param {Object} p Parámetros del fotograma.
     * @param {Object} e Nodos proyectados.
     */
    function pintarResaltado(ctx, p, e) {
        var inc = p.modelo.incidentes(p.hover);
        if (e.sw[p.hover] < camara.PROF_W_MIN) return;
        ctx.lineWidth = estilo.GROSOR_LINEA_RESALTADA;
        ctx.globalAlpha = estilo.OPACIDAD_LINEA_RESALTADA;
        for (var c = 0; c < estilo.CLASES.length; c++) {
            var clave = estilo.CLASES[c].clave;
            var vecinos = inc[clave];
            if (!vecinos || vecinos.length === 0) continue;
            var trazo = new Path2D();
            for (var q = 0; q < vecinos.length; q++) {
                if (e.sw[vecinos[q]] < camara.PROF_W_MIN) continue;
                trazo.moveTo(e.sx[p.hover], e.sy[p.hover]);
                trazo.lineTo(e.sx[vecinos[q]], e.sy[vecinos[q]]);
            }
            ctx.strokeStyle = p.tema.clases[clave];
            ctx.stroke(trazo);
        }
        ctx.globalAlpha = 1;
    }

    /**
     * Puntos agrupados por (banda de profundidad, nivel de luz, color), de la banda más lejana a la
     * más cercana y, dentro de cada una, del nivel más apagado al más encendido para que la luz plena
     * quede encima. Color: el del proyecto si está encendido; neutro para el resto (ambos salen de
     * `modelo.colorDeNodo`: 0 neutro, k el color k-1 de la paleta). El radio es el de siempre por la
     * escala de tamaño por distancia.
     * @param {CanvasRenderingContext2D} ctx
     * @param {Object} p Parámetros del fotograma.
     * @param {Object} e Nodos proyectados.
     */
    function pintarPuntos(ctx, p, e) {
        var m = p.modelo;
        var margen = estilo.RADIO_MAX * camara.PROF_ESC_MAX + 2;
        // Clave de grupo: banda, nivel (1..3) y color de nodo (0 neutro, k color k-1 de la paleta).
        var grupos = new Map();
        for (var i = 0; i < m.n; i++) {
            if (e.sw[i] < camara.PROF_W_MIN) continue;
            var x = e.sx[i], y = e.sy[i];
            if (x < -margen || y < -margen || x > p.ancho + margen || y > p.alto + margen) continue;
            var clave = (e.sb[i] * 10 + m.niveles[i]) * 100000 + m.colorDeNodo[i];
            var trazo = grupos.get(clave);
            if (!trazo) { trazo = new Path2D(); grupos.set(clave, trazo); }
            trazo.moveTo(x + e.sr[i], y);
            trazo.arc(x, y, e.sr[i], 0, TAU);
        }
        if (p.tema.luzSumada) pintarHalos(ctx, p, e, margen);
        for (var banda = BANDAS - 1; banda >= 0; banda--) {
            for (var nivel = luces.TENUE; nivel <= luces.PLENA; nivel++) {
                ctx.globalAlpha = Math.min(estilo.opacidadDeNivel(nivel) * e.luz[banda], 1);
                grupos.forEach(function (trazoG, claveG) {
                    if (Math.floor(claveG / 100000) !== banda * 10 + nivel) return;
                    var idx = (claveG % 100000) - 1;
                    ctx.fillStyle = idx < 0 ? p.tema.neutro : estilo.colorDeProyecto(p.tema, idx);
                    ctx.fill(trazoG);
                });
            }
        }
        ctx.globalAlpha = 1;
        if (p.hover >= 0) pintarAnillos(ctx, p, e);
    }

    /**
     * Halo de los puntos a PLENA luz de un proyecto encendido (los de media luz y apagados no lo
     * llevan: el resplandor es lo que distingue lo que está activo). Un `drawImage` del sello del
     * color del proyecto, aditivo, antes de los puntos para que estos queden nítidos encima. La luz
     * del halo sigue a la profundidad de su punto.
     * @param {CanvasRenderingContext2D} ctx
     * @param {Object} p Parámetros del fotograma.
     * @param {Object} e Nodos proyectados.
     * @param {number} margen Margen de descarte fuera de pantalla.
     */
    function pintarHalos(ctx, p, e, margen) {
        var m = p.modelo;
        var holgura = margen + estilo.RADIO_MAX * camara.PROF_ESC_MAX * FACTOR_HALO;
        ctx.globalCompositeOperation = 'lighter';
        for (var i = 0; i < m.n; i++) {
            if (m.niveles[i] !== luces.PLENA || m.colorDeNodo[i] === 0 || e.sw[i] < camara.PROF_W_MIN) continue;
            var x = e.sx[i], y = e.sy[i];
            if (x < -holgura || y < -holgura || x > p.ancho + holgura || y > p.alto + holgura) continue;
            var r = e.sr[i] * FACTOR_HALO;
            ctx.globalAlpha = Math.min(camara.atenuacion(p.proy, e.sw[i]) / camara.ATENUACION_MAX, 1);
            ctx.drawImage(selloDeHalo(p.tema, estilo.colorDeProyecto(p.tema, m.colorDeNodo[i] - 1)), x - r, y - r, r * 2, r * 2);
        }
        ctx.globalAlpha = 1;
        ctx.globalCompositeOperation = 'source-over';
    }

    /**
     * Anillo sobre el punto señalado y sus vecinos, para que se vean aunque estén a luz tenue.
     * @param {CanvasRenderingContext2D} ctx
     * @param {Object} p Parámetros del fotograma.
     * @param {Object} e Nodos proyectados.
     */
    function pintarAnillos(ctx, p, e) {
        var m = p.modelo;
        var inc = m.incidentes(p.hover);
        var trazo = new Path2D();
        Object.keys(inc).forEach(function (clave) {
            for (var q = 0; q < inc[clave].length; q++) {
                var j = inc[clave][q];
                if (e.sw[j] < camara.PROF_W_MIN) continue;
                trazo.moveTo(e.sx[j] + e.sr[j] + 1.5, e.sy[j]);
                trazo.arc(e.sx[j], e.sy[j], e.sr[j] + 1.5, 0, TAU);
            }
        });
        ctx.lineWidth = 1;
        ctx.strokeStyle = p.tema.neutro;
        ctx.stroke(trazo);
        if (e.sw[p.hover] < camara.PROF_W_MIN) return;
        ctx.lineWidth = 2;
        ctx.strokeStyle = p.tema.neutro;
        ctx.beginPath();
        ctx.arc(e.sx[p.hover], e.sy[p.hover], e.sr[p.hover] + 3, 0, TAU);
        ctx.stroke();
    }

    var api = { dibujar: dibujar };
    if (typeof module === 'object' && module.exports) module.exports = api;
    else (g.GrafoVista = g.GrafoVista || {}).dibujo = api;
})(typeof self !== 'undefined' ? self : this);
