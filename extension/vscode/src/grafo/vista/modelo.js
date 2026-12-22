'use strict';
/*
 * Dueño de los DATOS del mapa en la vista: convierte la respuesta del motor (apartados 7.1 y 7.2
 * de la spec) a columnas tipadas, guarda qué proyectos están encendidos y mantiene al día los
 * niveles de luz (pidiéndoselos a luces.js; no los calcula él) y el color de cada nodo (pidiéndole el
 * reparto de la paleta a paleta.js). Sin DOM: se prueba en Node.
 *
 * POR QUÉ COLUMNAS TIPADAS: los pintores recorren hasta ~30.000 líneas por fotograma; leer dos
 * `Int32Array` es mucho más barato que desestructurar 30.000 arrays pequeños, y la conversión se
 * paga una sola vez al cargar. Son además lo que se le pasa tal cual al pintor GPU.
 */
(function (g) {
    'use strict';

    var luces = typeof require === 'function' ? require('./luces') : g.GrafoVista.luces;
    var estilo = typeof require === 'function' ? require('./estilo') : g.GrafoVista.estilo;
    var paleta = typeof require === 'function' ? require('./paleta') : g.GrafoVista.paleta;

    /**
     * Pasa `[[i, j, ...], ...]` a columnas, descartando los pares cuyo índice no sea un entero
     * dentro de rango: la respuesta viene de otro proceso y un índice suelto no debe romper el
     * dibujo ni leer fuera de las columnas de nodos.
     *
     * El peso (tercer elemento) se conserva para el pintor GPU, que lo normaliza por clase. Hay
     * clases que el motor manda SIN peso (las hermanas): ahí, y con cualquier peso que no sea un
     * número finito, vale 1. Es aquí y no en el pintor porque «qué pesa un par que no dice su peso»
     * es una regla de los datos, no de cómo se pinta.
     *
     * @param {Array<Array<number>>} pares
     * @param {number} n Número de nodos.
     * @returns {{a: Int32Array, b: Int32Array, p: Float32Array, n: number}}
     */
    function aColumnas(pares, n) {
        var a = new Int32Array(Array.isArray(pares) ? pares.length : 0);
        var b = new Int32Array(a.length);
        var pesos = new Float32Array(a.length);
        var k = 0;
        for (var e = 0; e < a.length; e++) {
            var p = pares[e];
            var i = p && p[0];
            var j = p && p[1];
            if (Number.isInteger(i) && Number.isInteger(j) && i >= 0 && j >= 0 && i < n && j < n && i !== j) {
                a[k] = i;
                b[k] = j;
                pesos[k] = Number.isFinite(p[2]) ? p[2] : 1;
                k++;
            }
        }
        return { a: a.subarray(0, k), b: b.subarray(0, k), p: pesos.subarray(0, k), n: k };
    }

    /**
     * Crea el modelo vacío. Los campos son de solo lectura para el resto de la vista: se cambian
     * únicamente por los métodos.
     *
     * @returns {{
     *   n: number, ids: Int32Array, xs: Float64Array, ys: Float64Array, zs: Float64Array, radios: Float32Array,
     *   importancias: Float32Array, proyectoDe: Int32Array, textos: Array, proyectos: Array,
     *   caja: number[], recortado: boolean, revision: string, relaciones: Object, encendido: Object,
     *   niveles: Uint8Array, colorDeNodo: Uint8Array,
     *   cargar: function(Object), ponerEntidad: function(string, Array): boolean,
     *   entidadPerdida: boolean, perderEntidad: function(string): boolean,
     *   alternarProyecto: function(number), paletaDe: function(number): number,
     *   numLineas: function(string): ?number, incidentes: function(number): Object,
     *   relacionesDe: function(number): Object<string, number>
     * }}
     * `radios` es el radio del pintor 2D; el visible depende del pintor activo (`pintor.radios`).
     * `colorDeNodo` es, por nodo, 0 = neutro o k = color k-1 de la paleta (el del proyecto del nodo,
     * si está encendido): UN dato que leen los dos pintores, no una decisión de cada uno.
     */
    function crearModelo() {
        var m = {
            n: 0, ids: new Int32Array(0), xs: new Float64Array(0), ys: new Float64Array(0), zs: new Float64Array(0),
            radios: new Float32Array(0), importancias: new Float32Array(0), proyectoDe: new Int32Array(0),
            textos: [], proyectos: [], caja: [0, 0, 0, 1, 1, 1], recortado: false, revision: '', relaciones: {}, entidadPerdida: false,
            encendido: { proyectos: [], sinProyecto: false }, niveles: new Uint8Array(0),
            colorDeNodo: new Uint8Array(0)
        };
        var reparto = paleta.crearReparto(estilo.NUM_COLORES_PROYECTO);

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
         * Recalcula el color de cada nodo: el de su proyecto si está encendido (el que el reparto le
         * dio al encenderse), y el neutro para el resto, incluidos los de «Sin proyecto» aunque
         * estén encendidos (no tienen color propio).
         */
        function recalcularColores() {
            m.colorDeNodo = new Uint8Array(m.n);
            for (var i = 0; i < m.n; i++) {
                var p = m.proyectoDe[i];
                if (p >= 0 && m.encendido.proyectos[p] === true) m.colorDeNodo[i] = 1 + reparto.de(p);
            }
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
            m.zs = new Float64Array(n);
            m.radios = new Float32Array(n);
            m.importancias = new Float32Array(n);
            m.proyectoDe = new Int32Array(n);
            var nProy = (datos.proyectos || []).length;
            for (var i = 0; i < n; i++) {
                var f = nodos[i];
                m.ids[i] = f[0];
                m.xs[i] = f[1];
                m.ys[i] = f[2];
                m.zs[i] = f[3];
                m.importancias[i] = f[4] > 0 ? (f[4] < 1 ? f[4] : 1) : 0;
                m.radios[i] = estilo.radioDeImportancia(f[4]);
                // Un índice de proyecto fuera de rango se trata como «sin proyecto».
                m.proyectoDe[i] = Number.isInteger(f[5]) && f[5] >= 0 && f[5] < nProy ? f[5] : -1;
            }
            m.textos = datos.textos || [];
            m.proyectos = datos.proyectos || [];
            m.caja = Array.isArray(datos.caja) && datos.caja.length === 6 ? datos.caja : [0, 0, 0, 1, 1, 1];
            m.recortado = datos.recortado === true;
            m.revision = String(datos.revision || '');
            var rel = datos.relaciones || {};
            m.relaciones = {
                parecido: aColumnas(rel.parecido, n),
                hermanas: aColumnas(rel.hermanas, n),
                juntas: aColumnas(rel.juntas, n)
            };
            m.entidadPerdida = false;
            m.encendido = {
                proyectos: m.proyectos.map(function (p) { return p.encendido === true; }),
                sinProyecto: false
            };
            // Reparto nuevo: los proyectos que el motor ya trae encendidos toman los primeros colores
            // libres en el orden de la lista.
            reparto = paleta.crearReparto(estilo.NUM_COLORES_PROYECTO);
            m.encendido.proyectos.forEach(function (on, p) { if (on) reparto.encender(p); });
            recalcularLuces();
            recalcularColores();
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
         * Da por perdida la relación por entidad: ya no va a llegar para esta carga.
         * @param {string} revision Revisión a la que responde.
         * @returns {boolean} false si la revisión ya no es la cargada.
         */
        m.perderEntidad = function (revision) {
            if (revision !== m.revision) return false;
            m.entidadPerdida = true;
            return true;
        };

        /**
         * Enciende o apaga un proyecto a mano y recalcula las luces al momento, sin volver al motor.
         * @param {number} indice Índice en `proyectos`, o -1 para «Sin proyecto».
         */
        m.alternarProyecto = function (indice) {
            if (indice < 0) m.encendido.sinProyecto = !m.encendido.sinProyecto;
            else {
                m.encendido.proyectos[indice] = !m.encendido.proyectos[indice];
                if (m.encendido.proyectos[indice]) reparto.encender(indice); else reparto.apagar(indice);
            }
            recalcularLuces();
            recalcularColores();
        };

        /**
         * Posición en la paleta del color de un proyecto encendido (para la muestra de la leyenda).
         * @param {number} indice Índice en `proyectos`.
         * @returns {number} Posición en la paleta, o -1 si el proyecto está apagado.
         */
        m.paletaDe = function (indice) { return reparto.de(indice); };

        /**
         * @param {string} clave Clase de relación.
         * @returns {?number} Número de líneas, o null si no ha llegado (entidad; `entidadPerdida` dice si aún se espera).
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

        /**
         * Cuántas relaciones tiene un nodo de cada clase cargada (para la etiqueta al señalar).
         * Las clases que aún no han llegado (la de entidad, que viaja aparte) no aparecen.
         * @param {number} i Índice del nodo.
         * @returns {Object<string, number>} Clave de clase a número de relaciones.
         */
        m.relacionesDe = function (i) {
            var inc = m.incidentes(i);
            var r = {};
            Object.keys(inc).forEach(function (clave) { r[clave] = inc[clave].length; });
            return r;
        };

        return m;
    }

    var api = { crearModelo: crearModelo, aColumnas: aColumnas };
    if (typeof module === 'object' && module.exports) module.exports = api;
    else (g.GrafoVista = g.GrafoVista || {}).modelo = api;
})(typeof self !== 'undefined' ? self : this);
