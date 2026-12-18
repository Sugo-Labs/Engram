'use strict';
/*
 * Montaje del mapa: construye el DOM dentro del contenedor, une modelo, geometría, dibujo,
 * interacción y leyenda, y habla con el anfitrión a través del puente. No recalcula luces (modelo.js
 * las pide a luces.js) ni geometría (geometria.js): solo orquesta.
 *
 * SE REPINTA SOLO CUANDO ALGO CAMBIA: cada cambio de estado pide un fotograma con
 * `requestAnimationFrame` (varias peticiones seguidas se funden en una). No hay lazo permanente.
 */
(function (g) {
    'use strict';

    var estilo = g.GrafoVista.estilo;
    var geometria = g.GrafoVista.geometria;
    var dibujo = g.GrafoVista.dibujo;
    var interaccion = g.GrafoVista.interaccion;
    var leyendaMod = g.GrafoVista.leyenda;
    var modeloMod = g.GrafoVista.modelo;

    /** Máximo de caracteres del disparador en la etiqueta flotante. */
    var MAX_TEXTO_INFO = 220;

    function el(etiqueta, clase, texto) {
        var e = document.createElement(etiqueta);
        e.className = clase;
        if (texto !== undefined) e.textContent = texto;
        return e;
    }

    /**
     * Estilo computado desde el que se leen los colores. Es el del `body` y no el de la raíz porque
     * mapa.css define la gama de líneas bajo `body.vscode-*` (la clase de tipo de tema vive ahí) y
     * una propiedad de `body` no es visible desde `html`; las variables que VS Code escribe en la
     * raíz sí llegan al `body` por herencia, así que un solo punto de lectura sirve para todo.
     * @returns {CSSStyleDeclaration}
     */
    function estiloTema() {
        return getComputedStyle(document.body);
    }

    function boton(texto, alPulsar) {
        var b = el('button', 'gv-boton', texto);
        b.type = 'button';
        b.addEventListener('click', alPulsar);
        return b;
    }

    /**
     * Monta el mapa en `contenedor` y arranca la conversación con el anfitrión.
     *
     * @param {HTMLElement} contenedor Elemento vacío donde se construye la vista.
     * @param {{enviar: function(Object), escuchar: function(function(Object))}} puente
     * @returns {{lienzo: HTMLCanvasElement, modelo: Object, repintarAhora: function(): number,
     *            moverPor: function(number, number), ampliarSobre: function(number, number, number),
     *            encajar: function(), ponerClases: function(Object<string, boolean>)}} Instancia. Los
     *          métodos públicos son los mismos que usa la interacción; el banco de pruebas los
     *          conduce para medir el repintado.
     */
    function crear(contenedor, puente) {
        var modelo = modeloMod.crearModelo();
        var clases = estilo.clasesPorDefecto();
        var tema = estilo.leerTema(estiloTema());
        var vista = { escala: 1, ox: 0, oy: 0 };
        var limites = { min: 0.1, max: 100 };
        var rejilla = null;
        var hover = -1;
        var pendiente = false;
        var ancho = 0;
        var alto = 0;
        var dpr = 1;
        var encajePendiente = false;

        // ── DOM ──
        contenedor.textContent = '';
        var raiz = el('div', 'gv-raiz');
        var barra = el('div', 'gv-barra');
        var aviso = el('span', 'gv-aviso');
        aviso.hidden = true;
        barra.appendChild(boton('Encajar', function () { encajar(); }));
        barra.appendChild(boton('Recargar', function () { puente.enviar({ type: 'recargar' }); }));
        barra.appendChild(aviso);
        var cuerpo = el('div', 'gv-cuerpo');
        var caja = el('div', 'gv-caja');
        var lienzo = el('canvas', 'gv-lienzo');
        var info = el('div', 'gv-info');
        info.hidden = true;
        var velo = el('div', 'gv-velo');
        var veloTexto = el('p', 'gv-velo-texto', 'Cargando el mapa…');
        var veloBoton = boton('Reintentar', function () { puente.enviar({ type: 'recargar' }); });
        veloBoton.hidden = true;
        velo.appendChild(veloTexto);
        velo.appendChild(veloBoton);
        caja.appendChild(lienzo);
        caja.appendChild(info);
        caja.appendChild(velo);
        var lateral = el('div', 'gv-lateral');
        cuerpo.appendChild(caja);
        cuerpo.appendChild(lateral);
        raiz.appendChild(barra);
        raiz.appendChild(cuerpo);
        contenedor.appendChild(raiz);
        var ctx = lienzo.getContext('2d');

        var leyenda = leyendaMod.crearLeyenda(lateral, {
            alternarClase: function (clave) {
                var nuevas = Object.assign({}, clases);
                nuevas[clave] = !nuevas[clave];
                ponerClases(nuevas);
            },
            alternarProyecto: function (i) {
                // Recalcula las luces en el momento y SIN volver al motor (criterio 27).
                modelo.alternarProyecto(i);
                pintarLeyenda();
                pedirRepintado();
            }
        });

        function pintarLeyenda() { leyenda.pintar(modelo, clases, tema); }

        // ── Estado visible ──
        function mostrarVelo(texto, conReintento) {
            veloTexto.textContent = texto;
            veloBoton.hidden = !conReintento;
            velo.hidden = false;
        }

        function ocultarInfo() { info.hidden = true; }

        /** Etiqueta flotante: disparador, tema y proyecto del punto señalado. */
        function mostrarInfo(i, px, py) {
            var t = modelo.textos[i] || ['', ''];
            var p = modelo.proyectoDe[i];
            var trigger = String(t[0] || '');
            info.textContent = '';
            info.appendChild(el('div', 'gv-info-trigger', trigger.length > MAX_TEXTO_INFO ? trigger.slice(0, MAX_TEXTO_INFO) + '…' : trigger));
            info.appendChild(el('div', 'gv-info-dato', 'Tema: ' + (t[1] || '—')));
            info.appendChild(el('div', 'gv-info-dato', 'Proyecto: ' + (p >= 0 ? modelo.proyectos[p].nombre : 'Sin proyecto')));
            info.hidden = false;
            // A la derecha y debajo del cursor salvo que se salga de la caja.
            var x = px + 14;
            var y = py + 14;
            if (x + info.offsetWidth > ancho) x = Math.max(px - 14 - info.offsetWidth, 0);
            if (y + info.offsetHeight > alto) y = Math.max(py - 14 - info.offsetHeight, 0);
            info.style.left = x + 'px';
            info.style.top = y + 'px';
        }

        // ── Pintado ──
        /**
         * Pinta ya, de forma síncrona, y devuelve cuánto tardó el código de pintado (ms).
         * @returns {number}
         */
        function repintarAhora() {
            pendiente = false;
            var t0 = performance.now();
            dibujo.dibujar(ctx, { ancho: ancho, alto: alto, dpr: dpr, modelo: modelo, vista: vista, clases: clases, hover: hover, tema: tema });
            return performance.now() - t0;
        }

        function pedirRepintado() {
            if (pendiente) return;
            pendiente = true;
            requestAnimationFrame(function () { if (pendiente) repintarAhora(); });
        }

        function ajustarTamano() {
            var r = caja.getBoundingClientRect();
            ancho = Math.floor(r.width);
            alto = Math.floor(r.height);
            dpr = g.devicePixelRatio || 1;
            lienzo.width = Math.max(Math.floor(ancho * dpr), 1);
            lienzo.height = Math.max(Math.floor(alto * dpr), 1);
            // Los datos pueden llegar con la pestaña aún sin tamaño (oculta): el encaje espera a tenerlo.
            if (encajePendiente && ancho > 0 && alto > 0) encajar();
            else pedirRepintado();
        }

        /** Encaja el mapa entero en el lienzo. */
        function encajar() {
            if (ancho === 0 || alto === 0) { encajePendiente = true; return; }
            encajePendiente = false;
            vista = geometria.encajar(modelo.caja, ancho, alto);
            limites = geometria.limitesDeEscala(vista);
            pedirRepintado();
        }

        function moverPor(dx, dy) {
            vista = geometria.desplazar(vista, dx, dy);
            ocultarInfo();
            pedirRepintado();
        }

        function ampliarSobre(factor, px, py) {
            vista = geometria.ampliar(vista, factor, px, py, limites);
            ocultarInfo();
            pedirRepintado();
        }

        /**
         * Cambia la leyenda, la repinta y avisa al anfitrión para que la recuerde.
         * @param {Object<string, boolean>} nuevas
         */
        function ponerClases(nuevas) {
            clases = estilo.normalizarClases(nuevas);
            pintarLeyenda();
            pedirRepintado();
            puente.enviar({ type: 'clases', clases: clases });
        }

        function apuntar(px, py) {
            var i = rejilla ? geometria.nodoBajo(rejilla, modelo.xs, modelo.ys, modelo.radios, vista, px, py) : -1;
            lienzo.style.cursor = i >= 0 ? 'pointer' : 'grab';
            if (i >= 0) mostrarInfo(i, px, py); else ocultarInfo();
            if (i !== hover) { hover = i; pedirRepintado(); }
        }

        function salir() {
            ocultarInfo();
            if (hover !== -1) { hover = -1; pedirRepintado(); }
        }

        interaccion.conectar(lienzo, {
            mover: moverPor,
            ampliar: ampliarSobre,
            apuntar: apuntar,
            salir: salir,
            pulsar: function (px, py) {
                var i = rejilla ? geometria.nodoBajo(rejilla, modelo.xs, modelo.ys, modelo.radios, vista, px, py) : -1;
                if (i >= 0) puente.enviar({ type: 'abrirDetalle', id: modelo.ids[i] });
            }
        });

        // ── Mensajes del anfitrión ──
        puente.escuchar(function (msg) {
            if (!msg) return;
            if (msg.type === 'cargando') {
                mostrarVelo('Cargando el mapa…', false);
            } else if (msg.type === 'error') {
                mostrarVelo(String(msg.mensaje || 'No se pudo cargar el mapa.'), true);
            } else if (msg.type === 'datos') {
                modelo.cargar(msg.datos);
                clases = estilo.normalizarClases(msg.clases);
                hover = -1;
                rejilla = geometria.crearRejilla(modelo.xs, modelo.ys, modelo.radios);
                aviso.hidden = !modelo.recortado;
                aviso.textContent = modelo.recortado ? 'Mapa recortado: solo se dibujan los Sparks de mayor importancia.' : '';
                velo.hidden = true;
                pintarLeyenda();
                encajePendiente = true;
                ajustarTamano();
            } else if (msg.type === 'entidad') {
                if (modelo.ponerEntidad(String(msg.revision), msg.entidad)) {
                    pintarLeyenda();
                    pedirRepintado();
                }
            }
        });

        // El tema cambia reescribiendo las variables (`style` de <html>) y la clase de <body>
        // (vscode-light/dark/high-contrast): se vigilan los dos y se relee todo.
        var observadorTema = new MutationObserver(function () {
            tema = estilo.leerTema(estiloTema());
            pintarLeyenda();
            pedirRepintado();
        });
        var opcionesTema = { attributes: true, attributeFilter: ['class', 'style'] };
        observadorTema.observe(document.documentElement, opcionesTema);
        observadorTema.observe(document.body, opcionesTema);

        new ResizeObserver(ajustarTamano).observe(caja);

        ajustarTamano();
        pintarLeyenda();
        puente.enviar({ type: 'listo' });

        return {
            lienzo: lienzo, modelo: modelo, repintarAhora: repintarAhora, moverPor: moverPor,
            ampliarSobre: ampliarSobre, encajar: encajar, ponerClases: ponerClases
        };
    }

    (g.GrafoVista = g.GrafoVista || {}).mapa = { crear: crear };
})(typeof self !== 'undefined' ? self : this);
