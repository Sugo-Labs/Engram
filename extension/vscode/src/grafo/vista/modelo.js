'use strict';
/*
 * Dueño de los DATOS del mapa en la vista: convierte la respuesta del motor (apartados 7.1 y 7.2
 * de la spec) a columnas tipadas, guarda qué proyectos están encendidos y mantiene al día los
 * niveles de luz (pidiéndoselos a luces.js; no los calcula él). Sin DOM: se prueba en Node.
 *
 * POR QUÉ COLUMNAS TIPADAS: dibujo.js recorre hasta ~30.000 líneas por fotograma; leer dos
 * `Int32Array` es mucho más barato que desestructurar 30.000 arrays pequeños, y la conversión se
 * paga una sola vez al cargar.
 */
(function (g) {
    'use strict';

    var luces = typeof require === 'function' ? require('./luces') : g.GrafoVista.luces;
    var estilo = typeof require === 'function' ? require('./estilo') : g.GrafoVista.estilo;

    /**
     * Pasa `[[i, j, ...], ...]` a columnas, descartando los pares cuyo índice no sea un entero
     * dentro de rango: la respuesta viene de otro proceso y un índice suelto no debe romper el
     * dibujo ni leer fuera de las columnas de nodos.
     *
     * @param {Array<Array<number>>} pares
     * @param {number} n Número de nodos.
     * @returns {{a: Int32Array, b: Int32Array, n: number}}
     */
    function aColumnas(pares, n) {
        var a = new Int32Array(Array.isArray(pares) ? pares.length : 0);
        var b = new Int32Array(a.length);
        var k = 0;
        for (var e = 0; e < a.length; e++) {
            var p = pares[e];
            var i = p && p[0];
            var j = p && p[1];
            if (Number.isInteger(i) && Number.isInteger(j) && i >= 0 && j >= 0 && i < n && j < n && i !== j) {
                a[k] = i;
                b[k] = j;
                k++;
            }
        }
        return { a: a.subarray(0, k), b: b.subarray(0, k), n: k };
    }

    /**
     * Crea el modelo vacío. Los campos son de solo lectura para el resto de la vista: se cambian
     * únicamente por los métodos.
     *
     * @returns {{
     *   n: number, ids: Int32Array, xs: Float64Array, ys: Float64Array, radios: Float32Array,
     *   proyectoDe: Int32Array, textos: Array, proyectos: Array, caja: number[], recortado: boolean,
     *   revision: string, relaciones: Object, encendido: Object, niveles: Uint8Array,
     *   cargar: function(Object), ponerEntidad: function(string, Array): boolean,
     *   alternarProyecto: function(number), numLineas: function(string): ?number,
     *   incidentes: function(number): Object
     * }}
     */
    function crearModelo() {
        var m = {
            n: 0, ids: new Int32Array(0), xs: new Float64Array(0), ys: new Float64Array(0),
            radios: new Float32Array(0), proyectoDe: new Int32Array(0), textos: [], proyectos: [],
            caja: [0, 0, 1, 1], recortado: false, revision: '', relaciones: {},
            encendido: { proyectos: [], sinProyecto: false }, niveles: new Uint8Array(0)
        };

        /** Recalcula los niveles de luz con el encendido y las relaciones fuertes vigentes. */
        function recalcularLuces() {
            var fuertes = [];
            for (var i = 0; i < estilo.CLASES.length; i++) {
                var c = estilo.CLASES[i];
                if (c.fuerte && m.relaciones[c.clave]) fuertes.push(m.relaciones[c.clave]);
            }
            m.niveles = luces.calcularNiveles(m.proyectoDe, m.encendido, fuertes);
        }

        /**
         * Sustituye todo el contenido por una respuesta de `admin.grafo` (7.1). La de entidad se
         * descarta: pertenece a la revisión anterior y llegará aparte (7.2).
         * @param {Object} datos Respuesta de `admin.grafo`.
         */
        m.cargar = function (datos) {
            var nodos = datos.nodos || [];
            var n = nodos.length;
            m.n = n;
            m.ids = new Int32Array(n);
            m.xs = new Float64Array(n);
            m.ys = new Float64Array(n);
            m.radios = new Float32Array(n);
            m.proyectoDe = new Int32Array(n);
            var nProy = (datos.proyectos || []).length;
            for (var i = 0; i < n; i++) {
                var f = nodos[i];
                m.ids[i] = f[0];
                m.xs[i] = f[1];
                m.ys[i] = f[2];
                m.radios[i] = estilo.radioDeImportancia(f[3]);
                // Un índice de proyecto fuera de rango se trata como «sin proyecto».
                m.proyectoDe[i] = Number.isInteger(f[4]) && f[4] >= 0 && f[4] < nProy ? f[4] : -1;
            }
            m.textos = datos.textos || [];
            m.proyectos = datos.proyectos || [];
            m.caja = Array.isArray(datos.caja) && datos.caja.length === 4 ? datos.caja : [0, 0, 1, 1];
            m.recortado = datos.recortado === true;
            m.revision = String(datos.revision || '');
            var rel = datos.relaciones || {};
            m.relaciones = {
                parecido: aColumnas(rel.parecido, n),
                hermanas: aColumnas(rel.hermanas, n),
                juntas: aColumnas(rel.juntas, n)
            };
            m.encendido = {
                proyectos: m.proyectos.map(function (p) { return p.encendido === true; }),
                sinProyecto: false
            };
            recalcularLuces();
        };

        /**
         * Guarda la relación por entidad (7.2).
         * @param {string} revision Revisión a la que responde.
         * @param {Array<Array<number>>} pares `[i, j, peso]`.
         * @returns {boolean} false si la revisión ya no es la cargada (respuesta tardía: se ignora).
         */
        m.ponerEntidad = function (revision, pares) {
            if (revision !== m.revision) return false;
            m.relaciones.entidad = aColumnas(pares, m.n);
            return true;
        };

        /**
         * Enciende o apaga un proyecto a mano y recalcula las luces al momento, sin volver al motor.
         * @param {number} indice Índice en `proyectos`, o -1 para «Sin proyecto».
         */
        m.alternarProyecto = function (indice) {
            if (indice < 0) m.encendido.sinProyecto = !m.encendido.sinProyecto;
            else m.encendido.proyectos[indice] = !m.encendido.proyectos[indice];
            recalcularLuces();
        };

        /**
         * @param {string} clave Clase de relación.
         * @returns {?number} Número de líneas, o null si todavía no ha llegado (entidad).
         */
        m.numLineas = function (clave) {
            return m.relaciones[clave] ? m.relaciones[clave].n : null;
        };

        /**
         * Vecinos de un nodo por clase, con TODAS las clases cargadas (también las que la leyenda
         * tiene quitadas): al señalar un punto se enseñan sus líneas de entidad aunque no se pinten.
         * @param {number} i Índice del nodo.
         * @returns {Object<string, Int32Array|number[]>} Clave de clase a índices vecinos.
         */
        m.incidentes = function (i) {
            var r = {};
            Object.keys(m.relaciones).forEach(function (clave) {
                var col = m.relaciones[clave];
                var vecinos = [];
                for (var e = 0; e < col.n; e++) {
                    if (col.a[e] === i) vecinos.push(col.b[e]);
                    else if (col.b[e] === i) vecinos.push(col.a[e]);
                }
                r[clave] = vecinos;
            });
            return r;
        };

        return m;
    }

    var api = { crearModelo: crearModelo, aColumnas: aColumnas };
    if (typeof module === 'object' && module.exports) module.exports = api;
    else (g.GrafoVista = g.GrafoVista || {}).modelo = api;
})(typeof self !== 'undefined' ? self : this);
