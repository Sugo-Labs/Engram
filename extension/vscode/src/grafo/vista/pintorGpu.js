'use strict';
/*
 * Adaptador del pintor con GPU (el crate `engram-pintor`, compilado a WebAssembly) al contrato común
 * de pintores que documenta pintor.js. Es el ÚNICO fichero de la vista que carga el módulo wasm y
 * pregunta por WebGPU; quien decide cuándo se usa es pintor.js, y a este fichero solo llega pintor.js.
 *
 * Qué hace y qué no: traduce la escena de JS (modelo, luces, colores del tema, vista) a las llamadas
 * de la puerta del crate (ver el comentario de cabecera de `pintor/src/puerta.rs`, que es el
 * contrato). No decide nada sobre la escena: posiciones, luces (luces.js), color de cada nodo
 * (paleta.js vía modelo), colores (estilo.js), transformación y encaje (geometria.js) llegan ya
 * decididos. Lo único propio es copiar al crate solo lo que cambió (las llamadas caras de la puerta
 * se hacen al cargar datos, no por fotograma).
 *
 * El módulo se carga con `import()` dinámico desde la carpeta `pintor/` que cuelga de ESTE script
 * (la URL se toma de `document.currentScript`): así no hace falta que el anfitrión pase rutas y vale
 * igual en el webview, en el banco y en la VSIX. La política de contenido de la vista lo permite con
 * `'wasm-unsafe-eval'` (compilar el wasm) y `connect-src` del propio origen (descargarlo).
 */
(function (g) {
    'use strict';

    var luces = typeof require === 'function' ? require('./luces') : g.GrafoVista.luces;
    var estilo = typeof require === 'function' ? require('./estilo') : g.GrafoVista.estilo;

    /**
     * Carpeta del módulo compilado, relativa a este script. En Node (pruebas) no hay script actual y
     * se inyecta el cargador, por lo que no se usa.
     */
    var base = typeof document !== 'undefined' && document.currentScript && document.currentScript.src
        ? new URL('pintor/', document.currentScript.src).href : null;

    /** Nombre base de los ficheros que genera wasm-bindgen (ver scripts/construir-pintor.js). */
    var NOMBRE_MODULO = 'engram_pintor';

    /**
     * Radio del cuerpo con GPU en px CSS (con el mapa entero a la vista), para que «qué hay bajo el
     * cursor» coincida con lo que se ve. ES UNA COPIA, a propósito, de los ajustes del crate
     * (`pintor/src/ajustes.rs`: CUE_RADIO_BASE_PX, CUE_RADIO_IMPORTANCIA_PX, CUE_RADIO_APAGADO,
     * ZOOM_EXPONENTE y ZOOM_RELATIVO_MIN) porque la puerta no expone el radio visible; una prueba
     * (grafoPintor.test.js) lee ese fichero y falla si dejan de coincidir. Si se retoca el aspecto en
     * el crate (fase 6c), se retocan aquí los mismos números.
     */
    var CUERPO = { base: 3.0, importancia: 5.5, apagado: 0.72, zoomExponente: 0.6, zoomRelativoMin: 0.01 };

    /** Código de la clase de entidad en el crate: su posición en `estilo.CLASES` (la que llega aparte, sin recargar nada). */
    var CODIGO_ENTIDAD = estilo.CLASES.map(function (c) { return c.clave; }).indexOf('entidad');

    /** Promesa del módulo ya inicializado: se carga una sola vez por página (también al reintentar la GPU). */
    var moduloCargado = null;

    /**
     * Error con el `name` estable que lee pintor.js para decidir y un mensaje en español.
     * @param {string} nombre Código (los del crate más `Modulo`).
     * @param {string} mensaje
     * @returns {Error}
     */
    function errorDe(nombre, mensaje) {
        var e = new Error(mensaje);
        e.name = nombre;
        return e;
    }

    /**
     * Descarga e inicializa el módulo wasm del pintor (una vez por página).
     * @returns {Promise<{Pintor: Function}>} El módulo de wasm-bindgen.
     * @throws {Error} `Modulo` si no está o no se deja cargar (política de contenido, fichero ausente).
     */
    function cargarModulo() {
        if (moduloCargado) return moduloCargado;
        if (!base) return Promise.reject(errorDe('Modulo', 'no se sabe de dónde cargar el módulo del pintor'));
        moduloCargado = import(base + NOMBRE_MODULO + '.js').then(function (mod) {
            return mod.default({ module_or_path: base + NOMBRE_MODULO + '_bg.wasm' }).then(function () { return mod; });
        }).catch(function (e) {
            // Un fallo de carga no debe quedar cacheado: se reintenta si el tema vuelve a oscuro.
            moduloCargado = null;
            throw errorDe('Modulo', 'no se pudo cargar el pintor con GPU: ' + ((e && e.message) || e));
        });
        return moduloCargado;
    }

    /**
     * Máscara de bits de las clases pintadas, en el código del crate (bit `1 << código`, con el código
     * igual a la posición en `estilo.CLASES`).
     * @param {Object<string, boolean>} clases
     * @returns {number}
     */
    function mascaraDe(clases) {
        var m = 0;
        for (var i = 0; i < estilo.CLASES.length; i++) if (clases[estilo.CLASES[i].clave]) m |= 1 << i;
        return m;
    }

    /**
     * Tamaño del lienzo en px de dispositivo (al menos 1: el crate rechaza lados de 0, y un panel
     * recién creado puede medir 0 hasta que tenga sitio).
     * @param {number} px Lado en px CSS.
     * @param {number} dpr
     * @returns {number}
     */
    function ladoDispositivo(px, dpr) {
        return Math.max(Math.round(px * dpr), 1);
    }

    /**
     * Envuelve un `Pintor` de wasm en el contrato común.
     * @param {Object} p Objeto `Pintor` de la puerta del crate.
     * @param {HTMLCanvasElement} lienzo Lienzo sobre el que pinta.
     * @returns {Object} Adaptador (contrato en pintor.js).
     */
    function adaptar(p, lienzo) {
        // Lo último enviado al crate, para no repetir llamadas que cuestan (fijarSenalado recorre los
        // pares) ni gastar nada por fotograma. -1 / -2: «aún no enviado».
        var mascaraEnviada = -1;
        var senaladoEnviado = -2;

        function pares(clase, columnas) {
            p.cargarPares(clase, columnas.a, columnas.b, columnas.p);
        }

        function cargarPares(modelo) {
            for (var c = 0; c < estilo.CLASES.length; c++) {
                var col = modelo.relaciones[estilo.CLASES[c].clave];
                if (col) pares(c, col);
            }
        }

        return {
            nombre: 'gpu',
            lienzo: lienzo,
            /** Solo el GPU se anima: pintor.js lo lee para decidir si hay bucle de fotogramas. */
            anima: true,

            redimensionar: function (ancho, alto, dpr) {
                p.redimensionar(ladoDispositivo(ancho, dpr), ladoDispositivo(alto, dpr), dpr);
            },

            cambiarTema: function (tema) {
                var c = estilo.coloresGpu(tema);
                p.fijarColores(new Float32Array(c.clases), new Float32Array(c.fondo), new Float32Array(c.neutro), new Float32Array(c.nodo));
            },

            cargarDatos: function (modelo) {
                // `cargarNodos` vacía los pares y el señalado del crate: se vuelven a cargar todos.
                p.cargarNodos(modelo.ids, modelo.xs, modelo.ys, modelo.importancias, modelo.niveles, modelo.colorDeNodo);
                senaladoEnviado = -2;
                cargarPares(modelo);
            },

            cargarEntidad: function (modelo) {
                var col = modelo.relaciones.entidad;
                if (col) pares(CODIGO_ENTIDAD, col);
            },

            cambiarLuces: function (modelo) {
                p.actualizarLuces(modelo.niveles, modelo.colorDeNodo);
            },

            pintar: function (f) {
                var m = mascaraDe(f.clases);
                if (m !== mascaraEnviada) { p.fijarClases(m); mascaraEnviada = m; }
                if (f.hover !== senaladoEnviado) { p.fijarSenalado(f.hover); senaladoEnviado = f.hover; }
                p.fijarVista(f.vista.escala, f.vista.ox, f.vista.oy, f.escalaEncaje);
                return p.pintar(f.segundos);
            },

            esperar: function () { return p.esperarGpu(); },

            perdida: function () { return p.perdida(); },

            /**
             * Radio visible del cuerpo de cada nodo: mismo cálculo que el sombreador
             * (`radio_cuerpo` de comun.wgsl), que crece con la ampliación elevada a un exponente (al
             * acercar, el cuerpo engorda mucho menos que el mapa) y es más pequeño si el nodo no está a
             * plena luz.
             */
            radios: function (modelo, vista, escalaEncaje) {
                var relativa = Math.max(vista.escala / escalaEncaje, CUERPO.zoomRelativoMin);
                var zf = Math.pow(relativa, CUERPO.zoomExponente);
                return {
                    max: (CUERPO.base + CUERPO.importancia) * zf,
                    de: function (i) {
                        var imp = modelo.importancias[i];
                        var r = (CUERPO.base + CUERPO.importancia * imp * imp) * zf;
                        return modelo.niveles[i] === luces.PLENA ? r : r * CUERPO.apagado;
                    }
                };
            },

            cifras: function () { return p.cifras(); },

            /** Libera la GPU. Un fallo al liberar (dispositivo ya perdido) no debe impedir seguir. */
            liberar: function () { try { p.liberar(); } catch (e) { /* el pintor ya estaba inservible */ } }
        };
    }

    /**
     * Crea el pintor con GPU sobre un lienzo. Todo lo que puede fallar falla AQUÍ, con un error de
     * nombre estable, para que pintor.js caiga al 2D con el motivo.
     *
     * @param {HTMLCanvasElement} lienzo Lienzo nuevo (uno que ya tuvo contexto 2D no sirve para WebGPU).
     * @param {number} ancho Ancho CSS.
     * @param {number} alto Alto CSS.
     * @param {number} dpr Densidad de píxeles.
     * @param {{hayGpu?: function(): boolean, cargarModulo?: function(): Promise<Object>}} [deps]
     *        Solo para pruebas: sustituyen la comprobación de WebGPU y la carga del módulo.
     * @returns {Promise<Object>} Adaptador con el contrato común.
     * @throws {Error} `SinWebGpu`, `SinAdaptador`, `SinDispositivo`, `Superficie` (los del crate) o `Modulo`.
     */
    function crear(lienzo, ancho, alto, dpr, deps) {
        var d = deps || {};
        var hayGpu = d.hayGpu || function () { return typeof navigator !== 'undefined' && !!navigator.gpu; };
        // Sin WebGPU no merece la pena ni descargar el módulo.
        if (!hayGpu()) return Promise.reject(errorDe('SinWebGpu', 'este navegador no ofrece WebGPU'));
        return (d.cargarModulo || cargarModulo)().then(function (mod) {
            return mod.Pintor.crear(lienzo, ladoDispositivo(ancho, dpr), ladoDispositivo(alto, dpr), dpr);
        }).then(function (p) { return adaptar(p, lienzo); });
    }

    var api = { crear: crear, adaptar: adaptar, CUERPO: CUERPO };
    if (typeof module === 'object' && module.exports) module.exports = api;
    else (g.GrafoVista = g.GrafoVista || {}).pintorGpu = api;
})(typeof self !== 'undefined' ? self : this);
