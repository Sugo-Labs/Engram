'use strict';
/*
 * Panel flotante del mapa: leyenda de las cuatro clases de relación y lista de proyectos, ambas
 * pulsables. Solo presenta y avisa: el estado (qué clases se pintan, qué proyectos están encendidos)
 * es del modelo y de mapa.js, que repintan tras cada aviso. Lo único suyo es si la lista de proyectos
 * se ve resumida, que es como empieza: un corpus con decenas de proyectos taparía el mapa.
 *
 * DOM con createElement + textContent: los nombres de proyecto salen del corpus del usuario y no
 * deben interpretarse nunca como HTML.
 */
(function (g) {
    'use strict';

    var estilo = g.GrafoVista.estilo;

    /** Proyectos de la lista resumida; los encendidos salen siempre, aunque sean más. */
    var RESUMIDOS = 6;

    /**
     * Qué proyectos enseña la lista resumida: los encendidos (su color solo se explica aquí), los que
     * ya enseñaba y, hasta llegar a `RESUMIDOS`, los más grandes. Vienen del motor por tamaño.
     * @param {boolean[]} encendidos Uno por proyecto.
     * @param {Object<number, boolean>} vistos Los que ya enseñaba: apagar uno no lo quita de debajo del ratón.
     * @returns {number[]} Índices, en el orden de la lista entera.
     */
    function resumir(encendidos, vistos) {
        var entra = encendidos.map(function (on, i) { return on || vistos[i] === true; });
        var quedan = RESUMIDOS - entra.filter(Boolean).length;
        for (var i = 0; i < entra.length && quedan > 0; i++) if (!entra[i]) { entra[i] = true; quedan--; }
        var elegidos = [];
        entra.forEach(function (si, j) { if (si) elegidos.push(j); });
        return elegidos;
    }

    /**
     * Crea un elemento con clase y texto opcional.
     * @param {string} etiqueta
     * @param {string} clase
     * @param {string} [texto]
     * @returns {HTMLElement}
     */
    function el(etiqueta, clase, texto) {
        var e = document.createElement(etiqueta);
        e.className = clase;
        if (texto !== undefined) e.textContent = texto;
        return e;
    }

    /**
     * Construye una fila pulsable con muestra de color, nombre y número.
     * @param {string} color Color de la muestra.
     * @param {string} nombre
     * @param {string} numero
     * @param {boolean} activa
     * @param {function(): void} alPulsar
     * @returns {HTMLButtonElement}
     */
    function fila(color, nombre, numero, activa, alPulsar) {
        var b = el('button', 'gv-fila' + (activa ? ' gv-activa' : ''));
        b.type = 'button';
        b.setAttribute('aria-pressed', activa ? 'true' : 'false');
        var muestra = el('span', 'gv-muestra');
        muestra.style.background = color;
        b.appendChild(muestra);
        b.appendChild(el('span', 'gv-nombre', nombre));
        b.appendChild(el('span', 'gv-numero', numero));
        b.addEventListener('click', alPulsar);
        return b;
    }

    /**
     * @param {HTMLElement} contenedor Donde se monta el panel.
     * @param {{alternarClase: function(string), alternarProyecto: function(number)}} acciones
     *        `alternarProyecto(-1)` es «Sin proyecto».
     * @returns {{pintar: function(Object, Object<string, boolean>, Object): void}} `pintar(modelo,
     *          clases, tema)` reconstruye las filas; es barato (decenas) y se llama tras cada cambio de
     *          estado, tema o datos.
     */
    function crearLeyenda(contenedor, acciones) {
        var cabeceraClases = el('h3', 'gv-titulo', 'Relaciones');
        var listaClases = el('div', 'gv-lista');
        var cabeceraProyectos = el('div', 'gv-cabecera');
        var alternar = el('button', 'gv-alternar');
        alternar.type = 'button';
        cabeceraProyectos.appendChild(el('h3', 'gv-titulo', 'Proyectos'));
        cabeceraProyectos.appendChild(alternar);
        var listaProyectos = el('div', 'gv-lista gv-proyectos');
        contenedor.appendChild(cabeceraClases);
        contenedor.appendChild(listaClases);
        contenedor.appendChild(cabeceraProyectos);
        contenedor.appendChild(listaProyectos);

        var entera = false;
        /** Proyectos que enseña el resumen, y de qué datos: con otros datos, los índices son otros. */
        var vistos = {};
        var vistosDe = null;
        /** Lo último pintado, para repintar al alternar la lista sin pedírselo a nadie. */
        var ultimo = null;

        alternar.addEventListener('click', function () {
            entera = !entera;
            vistos = {};
            pintar(ultimo.modelo, ultimo.clases, ultimo.tema);
        });

        /** Índices de los proyectos que tocan ahora, y deja el botón diciendo qué hará. */
        function proyectosVisibles(modelo) {
            if (vistosDe !== modelo.proyectos) { vistos = {}; vistosDe = modelo.proyectos; }
            var total = modelo.proyectos.length;
            var resumen = resumir(modelo.encendido.proyectos, vistos);
            // Esconder uno solo ocuparía lo mismo que enseñarlo.
            var cabe = total - resumen.length <= 1;
            alternar.hidden = cabe;
            alternar.textContent = entera ? 'Ver menos' : 'Ver los ' + total;
            alternar.setAttribute('aria-expanded', entera ? 'true' : 'false');
            if (cabe || entera) return modelo.proyectos.map(function (_, i) { return i; });
            resumen.forEach(function (i) { vistos[i] = true; });
            return resumen;
        }

        function pintar(modelo, clases, tema) {
            ultimo = { modelo: modelo, clases: clases, tema: tema };
            listaClases.textContent = '';
            estilo.CLASES.forEach(function (c) {
                var n = modelo.numLineas(c.clave);
                // La entidad llega aparte: mientras no esté, se avisa en lugar de enseñar un 0 falso.
                var falta = modelo.entidadPerdida ? 'no disponible' : 'cargando…';
                var numero = n === null ? falta : n.toLocaleString('es-ES');
                listaClases.appendChild(fila(tema.clases[c.clave], c.etiqueta, numero, clases[c.clave] === true,
                    function () { acciones.alternarClase(c.clave); }));
            });

            listaProyectos.textContent = '';
            proyectosVisibles(modelo).forEach(function (i) {
                var p = modelo.proyectos[i];
                var on = modelo.encendido.proyectos[i] === true;
                // El color de la muestra es el que el modelo (paleta.js) dio al proyecto al encenderlo.
                listaProyectos.appendChild(fila(on ? estilo.colorDeProyecto(tema, modelo.paletaDe(i)) : tema.neutro, p.nombre,
                    String(p.n), on, function () { acciones.alternarProyecto(i); }));
            });
            var sin = 0;
            for (var k = 0; k < modelo.n; k++) if (modelo.proyectoDe[k] < 0) sin++;
            listaProyectos.appendChild(fila(tema.neutro, 'Sin proyecto', String(sin), modelo.encendido.sinProyecto,
                function () { acciones.alternarProyecto(-1); }));
        }

        return { pintar: pintar };
    }

    (g.GrafoVista = g.GrafoVista || {}).leyenda = { crearLeyenda: crearLeyenda };
})(typeof self !== 'undefined' ? self : this);
