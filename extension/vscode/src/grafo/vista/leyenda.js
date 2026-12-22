'use strict';
/*
 * Panel lateral del mapa: leyenda de las cuatro clases de relación y lista de proyectos, ambas
 * pulsables. Solo presenta y avisa: el estado (qué clases se pintan, qué proyectos están encendidos)
 * es del modelo y de mapa.js, que repintan tras cada aviso.
 *
 * DOM con createElement + textContent: los nombres de proyecto salen del corpus del usuario y no
 * deben interpretarse nunca como HTML.
 */
(function (g) {
    'use strict';

    var estilo = g.GrafoVista.estilo;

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
     * @param {HTMLElement} contenedor Donde se monta el panel lateral.
     * @param {{alternarClase: function(string), alternarProyecto: function(number)}} acciones
     *        `alternarProyecto(-1)` es «Sin proyecto».
     * @returns {{pintar: function(Object, Object<string, boolean>, Object): void}} `pintar(modelo,
     *          clases, tema)` reconstruye el contenido; es barato (decenas de filas) y se llama tras
     *          cada cambio de estado, tema o datos.
     */
    function crearLeyenda(contenedor, acciones) {
        var cabeceraClases = el('h3', 'gv-titulo', 'Relaciones');
        var listaClases = el('div', 'gv-lista');
        var cabeceraProyectos = el('h3', 'gv-titulo', 'Proyectos');
        var listaProyectos = el('div', 'gv-lista');
        contenedor.appendChild(cabeceraClases);
        contenedor.appendChild(listaClases);
        contenedor.appendChild(cabeceraProyectos);
        contenedor.appendChild(listaProyectos);

        function pintar(modelo, clases, tema) {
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
            modelo.proyectos.forEach(function (p, i) {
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
