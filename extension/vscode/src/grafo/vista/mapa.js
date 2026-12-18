'use strict';
/*
 * Montaje del mapa: construye el DOM dentro del contenedor, une modelo, geometría, pintor,
 * interacción y leyenda, y habla con el anfitrión a través del puente. No recalcula luces (modelo.js
 * las pide a luces.js), colores de nodo (paleta.js) ni geometría (geometria.js), y no sabe qué pintor
 * pinta (GPU o 2D): solo le habla a pintor.js, que además cambia el lienzo de sitio cuando cambia
 * de pintor (por eso los eventos del puntero se escuchan en la caja y no en un lienzo concreto).
 *
 * SE REPINTA SOLO CUANDO ALGO CAMBIA: cada cambio de estado pide un fotograma (varias peticiones
 * seguidas se funden en una). El único bucle permanente es la animación del pintor GPU, que gobierna
 * pintor.js (con la pestaña visible, la ventana en primer plano y el ajuste activado).
 */
(function (g) {
    'use strict';

    var estilo = g.GrafoVista.estilo;
    var geometria = g.GrafoVista.geometria;
    var pintorMod = g.GrafoVista.pintor;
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
     * @param {{pintor?: string}} [opciones] `pintor`: 'auto' (por defecto), 'gpu' o '2d'; solo el
     *        banco de pruebas lo cambia, para comparar los dos pintores con los mismos datos.
     * @returns {{caja: HTMLElement, pintor: Object, modelo: Object, repintarAhora: function(): number,
     *            moverPor: function(number, number), ampliarSobre: function(number, number, number),
     *            encajar: function(), ponerClases: function(Object<string, boolean>)}} Instancia. Los
     *          métodos públicos son los mismos que usa la interacción; el banco de pruebas los
     *          conduce para medir el repintado y pregunta al `pintor` cuál está activo.
     */
    function crear(contenedor, puente, opciones) {
        var modelo = modeloMod.crearModelo();
        var clases = estilo.clasesPorDefecto();
        var tema = estilo.leerTema(estiloTema());
        var vista = { escala: 1, ox: 0, oy: 0 };
        var limites = { min: 0.1, max: 100 };
        /** Escala que encaja el mapa entero: referencia del tamaño de los cuerpos al ampliar (pintor GPU). */
        var escalaEncaje = 1;
        var rejilla = null;
        var hover = -1;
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
        var nota = el('span', 'gv-nota');
        nota.hidden = true;
        barra.appendChild(boton('Encajar', function () { encajar(); }));
        barra.appendChild(boton('Recargar', function () { puente.enviar({ type: 'recargar' }); }));
        barra.appendChild(aviso);
        barra.appendChild(nota);
        var cuerpo = el('div', 'gv-cuerpo');
        var caja = el('div', 'gv-caja');
        var info = el('div', 'gv-info');
        info.hidden = true;
        var velo = el('div', 'gv-velo');
        var veloTexto = el('p', 'gv-velo-texto', 'Cargando el mapa…');
        var veloBoton = boton('Reintentar', function () { puente.enviar({ type: 'recargar' }); });
        veloBoton.hidden = true;
        velo.appendChild(veloTexto);
        velo.appendChild(veloBoton);
        caja.appendChild(info);
        caja.appendChild(velo);
        var lateral = el('div', 'gv-lateral');
        cuerpo.appendChild(caja);
        cuerpo.appendChild(lateral);
        raiz.appendChild(barra);
        raiz.appendChild(cuerpo);
        contenedor.appendChild(raiz);

        var leyenda = leyendaMod.crearLeyenda(lateral, {
            alternarClase: function (clave) {
                var nuevas = Object.assign({}, clases);
                nuevas[clave] = !nuevas[clave];
                ponerClases(nuevas);
            },
            alternarProyecto: function (i) {
                // Recalcula las luces y los colores en el momento y SIN volver al motor (criterio 27).
                modelo.alternarProyecto(i);
                pintor.luces();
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

        // ── Pintado (lo hace pintor.js) ──
        /** Estado de la vista que el pintor lee en cada fotograma (lo demás es del modelo y del tema). */
        function estado() {
            return { ancho: ancho, alto: alto, dpr: dpr, vista: vista, escalaEncaje: escalaEncaje, clases: clases, hover: hover };
        }

        /** Pinta ya, de forma síncrona, y devuelve cuánto tardó el código de pintado (ms). @returns {number} */
        function repintarAhora() { return pintor.repintarAhora(); }

        function pedirRepintado() { pintor.pedirRepintado(); }

        /** Mide la caja: tamaño CSS y densidad de píxeles. Aparte de reaccionar al tamaño porque el pintor la necesita al crearse. */
        function medirCaja() {
            var r = caja.getBoundingClientRect();
            ancho = Math.floor(r.width);
            alto = Math.floor(r.height);
            dpr = g.devicePixelRatio || 1;
        }

        function ajustarTamano() {
            medirCaja();
            pintor.tamano(ancho, alto, dpr);
            // Los datos pueden llegar con la pestaña aún sin tamaño (oculta): el encaje espera a tenerlo.
            if (encajePendiente && ancho > 0 && alto > 0) encajar();
            else pedirRepintado();
        }

        /** Encaja el mapa entero en el lienzo. */
        function encajar() {
            if (ancho === 0 || alto === 0) { encajePendiente = true; return; }
            encajePendiente = false;
            vista = geometria.encajar(modelo.caja, ancho, alto);
            escalaEncaje = vista.escala;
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

        /** Nodo bajo el cursor, con el radio con el que se ve en el pintor activo. */
        function nodoBajoElCursor(px, py) {
            return rejilla ? geometria.nodoBajo(rejilla, modelo.xs, modelo.ys, pintor.radios(vista, escalaEncaje), vista, px, py) : -1;
        }

        function apuntar(px, py) {
            var i = nodoBajoElCursor(px, py);
            caja.style.cursor = i >= 0 ? 'pointer' : 'grab';
            if (i >= 0) mostrarInfo(i, px, py); else ocultarInfo();
            if (i !== hover) { hover = i; pedirRepintado(); }
        }

        function salir() {
            ocultarInfo();
            if (hover !== -1) { hover = -1; pedirRepintado(); }
        }

        interaccion.conectar(caja, {
            mover: moverPor,
            ampliar: ampliarSobre,
            apuntar: apuntar,
            salir: salir,
            pulsar: function (px, py) {
                var i = nodoBajoElCursor(px, py);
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
                rejilla = geometria.crearRejilla(modelo.xs, modelo.ys);
                pintor.datos();
                aviso.hidden = !modelo.recortado;
                aviso.textContent = modelo.recortado ? 'Mapa recortado: solo se dibujan los Sparks de mayor importancia.' : '';
                velo.hidden = true;
                pintarLeyenda();
                encajePendiente = true;
                ajustarTamano();
            } else if (msg.type === 'ajustes') {
                pintor.animacion(msg.animacion !== false);
            } else if (msg.type === 'entidad') {
                if (modelo.ponerEntidad(String(msg.revision), msg.entidad)) {
                    pintor.entidad();
                    pintarLeyenda();
                    pedirRepintado();
                }
            }
        });

        // El tema cambia reescribiendo las variables (`style` de <html>) y la clase de <body>
        // (vscode-light/dark/high-contrast): se vigilan los dos y se relee todo.
        var observadorTema = new MutationObserver(function () {
            tema = estilo.leerTema(estiloTema());
            pintor.tema(tema);
            pintarLeyenda();
            pedirRepintado();
        });
        var opcionesTema = { attributes: true, attributeFilter: ['class', 'style'] };
        observadorTema.observe(document.documentElement, opcionesTema);
        observadorTema.observe(document.body, opcionesTema);

        new ResizeObserver(ajustarTamano).observe(caja);

        // El pintor se crea en cuanto la vista tiene caja: pide la GPU YA, mientras el anfitrión
        // todavía no ha recibido ni el «listo» (el primer adaptador de una ventana nueva tarda ~2 s).
        medirCaja();
        var pintor = pintorMod.crear({
            modelo: modelo, tema: tema, estado: estado, caja: caja, ancla: info,
            preferencia: (opciones && opciones.pintor) || 'auto',
            log: function (texto) { if (g.console) g.console.warn('[mapa] ' + texto); },
            alCambiar: function (cambio) {
                nota.hidden = !cambio.motivo;
                nota.textContent = cambio.motivo ? 'Mapa en modo sencillo: ' + cambio.motivo + '.' : '';
            }
        });

        ajustarTamano();
        pintarLeyenda();
        puente.enviar({ type: 'listo' });

        return {
            caja: caja, pintor: pintor, modelo: modelo, repintarAhora: repintarAhora, moverPor: moverPor,
            ampliarSobre: ampliarSobre, encajar: encajar, ponerClases: ponerClases
        };
    }

    (g.GrafoVista = g.GrafoVista || {}).mapa = { crear: crear };
})(typeof self !== 'undefined' ? self : this);
