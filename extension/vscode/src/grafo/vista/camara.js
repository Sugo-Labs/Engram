'use strict';
/*
 * Dueño ÚNICO de la cámara del mapa en 3D y de todo lo que sabe de perspectiva en JS: órbita (giro,
 * inclinación, distancia y centro), encaje, giro automático, matriz vista-proyección, paso de un
 * punto del mapa a pantalla CON su profundidad, y las dos reglas de profundidad (tamaño y luz según
 * la distancia). Puro: sin DOM ni VS Code; sirve igual en el webview y en `node --test`.
 *
 * Quién la usa: los dos pintores (el de GPU recibe la matriz tal cual, el 2D proyecta con ella), la
 * geometría (qué nodo hay bajo el cursor) y mapa.js (que guarda el estado y lo mueve con la
 * interacción). Nadie recalcula una proyección: todos le piden a este módulo.
 *
 * El ESTADO de la cámara es un objeto plano e INMUTABLE por convención (las funciones devuelven
 * estados nuevos): `{az, el, dist, objetivo, centro, radio, meta}`. `centro` y `radio` describen la
 * escena (el encaje y la luz por profundidad parten de ellos); `objetivo` es el punto al que mira la
 * órbita; `meta` es el destino de una animación de encaje en curso (null si no hay).
 *
 * Convención de ejes: Y arriba en el mundo, cámara orbital alrededor de `objetivo`; la matriz es de
 * columnas (como la espera el sombreador) y su `w` de clip es la profundidad de vista.
 */
(function (g) {
    'use strict';

    // ── Ajustes de la órbita ──
    /** Apertura vertical de la cámara (radianes). */
    var FOV = 50 * Math.PI / 180;
    /** Ángulos de partida (acimut e inclinación): de entrada se ve algo de lado y de arriba, no de canto. */
    var AZ_INICIAL = 0.6;
    var EL_INICIAL = 0.35;
    /** Inclinación máxima (rad): sin pasar de ±1,5 la cámara no se vuelca sobre el eje vertical. */
    var EL_MAX = 1.5;
    /** Radianes por píxel de arrastre al girar. */
    var SENSIBILIDAD_GIRO = 0.0055;
    /** Cuánto cambia la distancia por unidad de rueda (exponencial, como la rueda de siempre). */
    var SENSIBILIDAD_ZOOM = 0.0012;
    /** Límites de la distancia al objetivo, en radios de la escena. */
    var DIST_MIN_RADIOS = 0.12;
    var DIST_MAX_RADIOS = 8;
    /** Giro automático: velocidad (rad/s) y quietud del ratón (ms) a partir de la cual empieza. */
    var VELOCIDAD_GIRO_AUTO = 0.12;
    var RETARDO_GIRO_AUTO_MS = 3000;
    /** Rapidez del suavizado exponencial del encaje (1/s) y holgura con que se da por llegado. */
    var SUAVIZADO_ENCAJE = 7;
    var LLEGADA_REL = 0.002;
    /** Cuánto del campo de visión ocupa la escena al encajar. */
    var HOLGURA_ENCAJE = 0.88;
    /** Percentil de la distancia al centro que define el radio de la escena (robusto a los lejanos) y su margen. */
    var PERCENTIL_RADIO = 0.97;
    var MARGEN_RADIO = 1.08;
    /** Radio mínimo de la escena: un solo Spark (o todos juntos) no puede dar un radio nulo. */
    var RADIO_MINIMO = 10;

    // ── Profundidad (COPIA A PROPÓSITO de pintor/src/ajustes.rs, PROF_*; una prueba compara) ──
    /** Por debajo de esta profundidad de vista un punto está detrás de la cámara y no se pinta ni se toca. */
    var PROF_W_MIN = 1;
    /** Escala de tamaño por distancia: 1 en el centro de la escena, entre estos límites. */
    var PROF_ESC_MIN = 0.4;
    var PROF_ESC_MAX = 2.4;
    /** Luz de lo más cercano y de lo más lejano del volumen de la escena (sin niebla de color). */
    var PROF_ATEN_CERCA = 1.35;
    var PROF_ATEN_LEJOS = 0.3;

    function resta(a, b) { return [a[0] - b[0], a[1] - b[1], a[2] - b[2]]; }
    function cruz(a, b) { return [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]; }
    function punto(a, b) { return a[0] * b[0] + a[1] * b[1] + a[2] * b[2]; }
    function norma(a) {
        var l = Math.hypot(a[0], a[1], a[2]) || 1;
        return [a[0] / l, a[1] / l, a[2] / l];
    }
    function acotar(v, min, max) { return v < min ? min : (v > max ? max : v); }

    /**
     * Distancia a la que la esfera de la escena cabe entera: la menor de las dos aperturas (vertical y
     * horizontal) decide.
     * @param {number} radio
     * @param {number} aspecto Ancho entre alto.
     * @returns {number}
     */
    function distanciaDeEncaje(radio, aspecto) {
        var mitad = Math.min(FOV / 2, Math.atan(Math.tan(FOV / 2) * aspecto));
        return radio / Math.sin(mitad) * HOLGURA_ENCAJE;
    }

    /**
     * Crea la cámara de un mapa recién cargado, de partida y encajada para un lienzo cuadrado (el
     * llamante la reencuadra con {@link encuadrarYa} cuando conoce el tamaño real).
     *
     * El radio sale del percentil 97 de la distancia al centro (la media de las posiciones), no del
     * máximo: unos pocos Sparks lejanos no deben alejar la cámara hasta que el resto quede diminuto
     * (así se aprobó sobre el prototipo). Sin nodos usa la caja del mapa.
     *
     * @param {ArrayLike<number>} xs
     * @param {ArrayLike<number>} ys
     * @param {ArrayLike<number>} zs
     * @param {number[]} caja [minX, minY, minZ, maxX, maxY, maxZ]; solo se usa sin nodos.
     * @returns {Object} Estado de la cámara.
     */
    function crear(xs, ys, zs, caja) {
        var n = xs.length;
        var centro = [0, 0, 0];
        var radio = RADIO_MINIMO;
        if (n > 0) {
            for (var i = 0; i < n; i++) {
                centro[0] += xs[i] / n;
                centro[1] += ys[i] / n;
                centro[2] += zs[i] / n;
            }
            var d = new Float64Array(n);
            for (var k = 0; k < n; k++) d[k] = Math.hypot(xs[k] - centro[0], ys[k] - centro[1], zs[k] - centro[2]);
            d.sort();
            radio = d[Math.min(Math.floor(n * PERCENTIL_RADIO), n - 1)] * MARGEN_RADIO;
        } else if (Array.isArray(caja) && caja.length === 6) {
            centro = [(caja[0] + caja[3]) / 2, (caja[1] + caja[4]) / 2, (caja[2] + caja[5]) / 2];
            radio = Math.hypot(caja[3] - caja[0], caja[4] - caja[1], caja[5] - caja[2]) / 2;
        }
        if (!(radio >= RADIO_MINIMO)) radio = RADIO_MINIMO;
        return {
            az: AZ_INICIAL, el: EL_INICIAL, dist: distanciaDeEncaje(radio, 1), objetivo: centro.slice(),
            centro: centro, radio: radio, meta: null
        };
    }

    /**
     * Encaja ya (sin animar) la escena entera para un lienzo de ese aspecto, conservando el ángulo.
     * @param {Object} c Estado.
     * @param {number} aspecto Ancho entre alto.
     * @returns {Object}
     */
    function encuadrarYa(c, aspecto) {
        return Object.assign({}, c, { dist: distanciaDeEncaje(c.radio, aspecto), objetivo: c.centro.slice(), meta: null });
    }

    /**
     * Pide un encaje animado (lo avanza {@link paso}); conserva el ángulo de vista.
     * @param {Object} c Estado.
     * @param {number} aspecto Ancho entre alto.
     * @returns {Object}
     */
    function encajar(c, aspecto) {
        return Object.assign({}, c, { meta: { dist: distanciaDeEncaje(c.radio, aspecto), objetivo: c.centro.slice() } });
    }

    /**
     * Avanza la animación de encaje: suavizado exponencial, independiente de los fotogramas por segundo.
     * @param {Object} c Estado.
     * @param {number} dt Segundos desde el paso anterior.
     * @returns {Object}
     */
    function paso(c, dt) {
        if (!c.meta) return c;
        var k = 1 - Math.exp(-dt * SUAVIZADO_ENCAJE);
        var dist = c.dist + (c.meta.dist - c.dist) * k;
        var objetivo = [0, 0, 0];
        var llegado = Math.abs(c.meta.dist - dist) < c.meta.dist * LLEGADA_REL;
        for (var i = 0; i < 3; i++) {
            objetivo[i] = c.objetivo[i] + (c.meta.objetivo[i] - c.objetivo[i]) * k;
            llegado = llegado && Math.abs(c.meta.objetivo[i] - objetivo[i]) < c.radio * LLEGADA_REL;
        }
        return Object.assign({}, c, { dist: dist, objetivo: objetivo, meta: llegado ? null : c.meta });
    }

    /** @param {Object} c @returns {boolean} Si hay un encaje animándose (hay que seguir pidiendo fotogramas). */
    function enMovimiento(c) { return c.meta !== null; }

    /**
     * Gira la órbita (arrastre). Interrumpe un encaje en curso: lo que hace el usuario manda.
     * @param {Object} c Estado.
     * @param {number} dx Píxeles de arrastre en horizontal.
     * @param {number} dy Píxeles de arrastre en vertical.
     * @returns {Object}
     */
    function girar(c, dx, dy) {
        return Object.assign({}, c, {
            az: c.az - dx * SENSIBILIDAD_GIRO, el: acotar(c.el + dy * SENSIBILIDAD_GIRO, -EL_MAX, EL_MAX), meta: null
        });
    }

    /**
     * Giro automático lento: solo si el ratón lleva quieto el retardo. Quién decide si procede (GPU,
     * animación activa, pestaña visible) es pintor.js; esta función solo sabe cuánto girar.
     * @param {Object} c Estado.
     * @param {number} dt Segundos desde el fotograma anterior.
     * @param {number} quietoMs Milisegundos sin que el usuario toque nada.
     * @returns {Object}
     */
    function girarAuto(c, dt, quietoMs) {
        if (quietoMs < RETARDO_GIRO_AUTO_MS) return c;
        return Object.assign({}, c, { az: c.az + dt * VELOCIDAD_GIRO_AUTO });
    }

    /**
     * Posición del ojo.
     * @param {Object} c Estado.
     * @returns {number[]}
     */
    function ojoDe(c) {
        var ce = Math.cos(c.el);
        return [c.objetivo[0] + c.dist * ce * Math.sin(c.az), c.objetivo[1] + c.dist * Math.sin(c.el), c.objetivo[2] + c.dist * ce * Math.cos(c.az)];
    }

    /**
     * Desplaza el objetivo en el plano de la pantalla (botón derecho, rueda pulsada o Mayús+arrastrar).
     * @param {Object} c Estado.
     * @param {number} dx Píxeles de arrastre en horizontal.
     * @param {number} dy Píxeles de arrastre en vertical.
     * @param {number} alto Alto del lienzo (px): fija cuántas unidades del mapa vale un píxel a esta distancia.
     * @returns {Object}
     */
    function desplazar(c, dx, dy, alto) {
        var f = norma(resta(c.objetivo, ojoDe(c)));
        var der = norma(cruz(f, [0, 1, 0]));
        var arr = cruz(der, f);
        var k = 2 * c.dist * Math.tan(FOV / 2) / Math.max(alto, 1);
        var objetivo = [0, 0, 0];
        for (var i = 0; i < 3; i++) objetivo[i] = c.objetivo[i] + (-dx * der[i] + dy * arr[i]) * k;
        return Object.assign({}, c, { objetivo: objetivo, meta: null });
    }

    /**
     * Acerca o aleja hacia el objetivo (rueda). La distancia queda entre dos límites relativos al radio.
     * @param {Object} c Estado.
     * @param {number} delta `deltaY` de la rueda: positivo aleja.
     * @returns {Object}
     */
    function acercar(c, delta) {
        var dist = acotar(c.dist * Math.exp(delta * SENSIBILIDAD_ZOOM), c.radio * DIST_MIN_RADIOS, c.radio * DIST_MAX_RADIOS);
        return Object.assign({}, c, { dist: dist, meta: null });
    }

    function perspectiva(aspecto, cerca, lejos) {
        var t = 1 / Math.tan(FOV / 2);
        var o = new Float32Array(16);
        o[0] = t / aspecto; o[5] = t; o[10] = (lejos + cerca) / (cerca - lejos); o[11] = -1; o[14] = 2 * lejos * cerca / (cerca - lejos);
        return o;
    }

    function mirarA(ojo, objetivo) {
        var f = norma(resta(objetivo, ojo));
        var s = norma(cruz(f, [0, 1, 0]));
        var u = cruz(s, f);
        var o = new Float32Array(16);
        o[0] = s[0]; o[4] = s[1]; o[8] = s[2]; o[12] = -punto(s, ojo);
        o[1] = u[0]; o[5] = u[1]; o[9] = u[2]; o[13] = -punto(u, ojo);
        o[2] = -f[0]; o[6] = -f[1]; o[10] = -f[2]; o[14] = punto(f, ojo);
        o[15] = 1;
        return o;
    }

    /** a * b, ambas por columnas. */
    function multiplicar(a, b) {
        var o = new Float32Array(16);
        for (var c = 0; c < 4; c++) {
            for (var r = 0; r < 4; r++) {
                var s = 0;
                for (var k = 0; k < 4; k++) s += a[k * 4 + r] * b[c * 4 + k];
                o[c * 4 + r] = s;
            }
        }
        return o;
    }

    /**
     * Proyección de un fotograma: la matriz vista-proyección y lo que hace falta para proyectar y
     * para las reglas de profundidad. Es lo que recibe el pintor GPU y lo que usan el 2D y el toque.
     *
     * @param {Object} c Estado.
     * @param {number} ancho Ancho CSS del lienzo.
     * @param {number} alto Alto CSS del lienzo.
     * @returns {{m: Float32Array, ancho: number, alto: number, dist: number, radio: number}}
     */
    function proyeccion(c, ancho, alto) {
        var vista = mirarA(ojoDe(c), c.objetivo);
        // Plano cercano proporcional a la distancia (para conservar precisión) y lejano que cubre
        // la escena entera aunque se mire desde el otro lado.
        var cerca = Math.max(PROF_W_MIN, c.dist * 0.02);
        var lejos = c.dist + c.radio * 4;
        return {
            m: multiplicar(perspectiva(Math.max(ancho, 1) / Math.max(alto, 1), cerca, lejos), vista),
            ancho: ancho, alto: alto, dist: c.dist, radio: c.radio
        };
    }

    /**
     * Proyecta un punto del mapa a píxeles del lienzo con su profundidad.
     *
     * @param {{m: Float32Array, ancho: number, alto: number}} p Resultado de {@link proyeccion}.
     * @param {number} x Coordenadas del mapa.
     * @param {number} y
     * @param {number} z
     * @param {number[]} [salida] Arreglo a reutilizar (evita crear uno por nodo y fotograma).
     * @returns {number[]} `[px, py, w]`: píxel CSS y profundidad de vista; `w` por debajo de
     *          `PROF_W_MIN` es «detrás de la cámara» y las coordenadas no valen.
     */
    function proyectar(p, x, y, z, salida) {
        var m = p.m;
        var w = m[3] * x + m[7] * y + m[11] * z + m[15];
        var s = salida || [0, 0, 0];
        if (w < PROF_W_MIN) { s[0] = 0; s[1] = 0; s[2] = w; return s; }
        s[0] = ((m[0] * x + m[4] * y + m[8] * z + m[12]) / w * 0.5 + 0.5) * p.ancho;
        s[1] = (0.5 - (m[1] * x + m[5] * y + m[9] * z + m[13]) / w * 0.5) * p.alto;
        s[2] = w;
        return s;
    }

    /**
     * Posición de una profundidad dentro del volumen de la escena: 0 en lo más cercano, 1 en lo más lejano.
     * @param {{dist: number, radio: number}} p Proyección.
     * @param {number} w Profundidad de vista.
     * @returns {number}
     */
    function profundidad(p, w) {
        return acotar((w - (p.dist - p.radio)) / (2 * p.radio), 0, 1);
    }

    /**
     * Escala de tamaño por distancia: 1 en el centro de la escena, mayor delante y menor detrás.
     * @param {{dist: number}} p Proyección.
     * @param {number} w Profundidad de vista.
     * @returns {number}
     */
    function escalaDeProfundidad(p, w) {
        return acotar(p.dist / Math.max(w, PROF_W_MIN), PROF_ESC_MIN, PROF_ESC_MAX);
    }

    /**
     * Luz según la profundidad (más delante, más luz; sin tocar el color). Puede pasar de 1: el 2D
     * la divide por {@link ATENUACION_MAX} para quedarse en opacidades válidas.
     * @param {{dist: number, radio: number}} p Proyección.
     * @param {number} w Profundidad de vista.
     * @returns {number}
     */
    function atenuacion(p, w) {
        var t = profundidad(p, w);
        var s = t * t * (3 - 2 * t);
        return PROF_ATEN_CERCA + (PROF_ATEN_LEJOS - PROF_ATEN_CERCA) * s;
    }

    var api = {
        crear: crear, encuadrarYa: encuadrarYa, encajar: encajar, paso: paso, enMovimiento: enMovimiento,
        girar: girar, girarAuto: girarAuto, desplazar: desplazar, acercar: acercar, proyeccion: proyeccion,
        proyectar: proyectar, profundidad: profundidad, escalaDeProfundidad: escalaDeProfundidad,
        atenuacion: atenuacion, distanciaDeEncaje: distanciaDeEncaje,
        PROF_W_MIN: PROF_W_MIN, PROF_ESC_MIN: PROF_ESC_MIN, PROF_ESC_MAX: PROF_ESC_MAX,
        ATENUACION_MAX: PROF_ATEN_CERCA, PROF_ATEN_LEJOS: PROF_ATEN_LEJOS,
        RETARDO_GIRO_AUTO_MS: RETARDO_GIRO_AUTO_MS, EL_MAX: EL_MAX
    };
    if (typeof module === 'object' && module.exports) module.exports = api;
    else (g.GrafoVista = g.GrafoVista || {}).camara = api;
})(typeof self !== 'undefined' ? self : this);
