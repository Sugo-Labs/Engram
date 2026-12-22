'use strict';
/*
 * Montaje del mapa: construye el DOM dentro del contenedor, une modelo, cámara, geometría, pintor,
 * interacción y leyenda, y habla con el anfitrión a través del puente. Guarda el ESTADO de la cámara
 * (el de camara.js, que es quien sabe de perspectiva) y lo mueve con los gestos de interacción.js;
 * no recalcula luces (modelo.js las pide a luces.js), colores de nodo (paleta.js) ni proyecciones, y
 * no sabe qué pintor pinta (GPU o 2D): solo le habla a pintor.js, que además cambia el lienzo de
 * sitio cuando cambia de pintor (por eso los eventos del puntero se escuchan en la caja y no en un
 * lienzo concreto).
 *
 * SE REPINTA SOLO CUANDO ALGO CAMBIA: cada cambio de estado pide un fotograma (varias peticiones
 * seguidas se funden en una). El único bucle permanente es la animación del pintor GPU, que gobierna
 * pintor.js (con la pestaña visible, la ventana en primer plano y el ajuste activado).
 */
(function (g) {
    'use strict';

    var estilo = g.GrafoVista.estilo;
    var etiquetaMod = g.GrafoVista.etiqueta;
    var camaraMod = g.GrafoVista.camara;
    var geometria = g.GrafoVista.geometria;
    var pintorMod = g.GrafoVista.pintor;
    var interaccion = g.GrafoVista.interaccion;
    var leyendaMod = g.GrafoVista.leyenda;
    var modeloMod = g.GrafoVista.modelo;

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
     *            girarPor: function(number, number), desplazarPor: function(number, number),
     *            acercarPor: function(number), encajar: function(), camara: function(): Object,
     *            ponerClases: function(Object<string, boolean>)}} Instancia. Los métodos públicos son
     *          los mismos que usa la interacción; el banco de pruebas los conduce para medir el
     *          repintado y pregunta al `pintor` cuál está activo.
     */
    function crear(contenedor, puente, opciones) {
        var modelo = modeloMod.crearModelo();
        var clases = estilo.clasesPorDefecto();
        var tema = estilo.leerTema(estiloTema());
        /** Estado de la cámara (camara.js); se sustituye por uno nuevo en cada gesto. */
        var cam = camaraMod.crear([], [], [], [0, 0, 0, 1, 1, 1]);
        /** Último instante (ms) en que el usuario tocó algo: de él depende el giro automático. */
        var ultimoToque = 0;
        var hover = -1;
        /** Nodo cuyos datos enseña la etiqueta ahora (para no rehacerla en cada movimiento del ratón). */
        var infoDe = -1;
        var animandoCamara = false;
        var ancho = 0;
        var alto = 0;
        var dpr = 1;
        var encajePendiente = false;
        var hayDatos = false;

        // ── DOM ──
        contenedor.textContent = '';
        var raiz = el('div', 'gv-raiz');
        var barra = el('div', 'gv-barra');
        var aviso = el('span', 'gv-aviso');
        aviso.hidden = true;
        var nota = el('span', 'gv-nota');
        nota.hidden = true;
        barra.appendChild(boton('Encajar', function () { encajarAnimado(); }));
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

        function ocultarInfo() { info.hidden = true; infoDe = -1; }

        /**
         * Etiqueta flotante del punto señalado. Qué dice lo decide etiqueta.js; aquí solo se pinta y
         * se coloca. El contenido solo se rehace al cambiar de punto; al mover el ratón solo se recoloca.
         */
        function mostrarInfo(i, px, py) {
            if (infoDe !== i) {
                info.textContent = '';
                etiquetaMod.lineas(modelo, i).forEach(function (l) { info.appendChild(el('div', l.clase, l.texto)); });
                infoDe = i;
            }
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
            return { ancho: ancho, alto: alto, dpr: dpr, camara: cam, clases: clases, hover: hover };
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
            // Los datos pueden llegar con la pestaña aún sin tamaño (oculta): el encuadre espera a tenerlo.
            if (encajePendiente && ancho > 0 && alto > 0) encajar();
            else pedirRepintado();
        }

        /**
         * Encaja el mapa entero ya, sin animar (al cargar los datos y en el banco de pruebas). Con el
         * mismo ángulo de vista, y el mismo para los dos pintores: la cámara es una sola.
         */
        function encajar() {
            if (ancho === 0 || alto === 0) { encajePendiente = true; return; }
            encajePendiente = false;
            cam = camaraMod.encuadrarYa(cam, ancho / alto);
            pedirRepintado();
        }

        /**
         * Encaje animado (botón y doble clic). El avance lo mueve un bucle propio y corto, y no el del
         * pintor: así encajar también se anima con el 2D, que no tiene bucle de fotogramas.
         */
        function encajarAnimado() {
            if (ancho === 0 || alto === 0) { encajePendiente = true; return; }
            cam = camaraMod.encajar(cam, ancho / alto);
            if (animandoCamara) return;
            animandoCamara = true;
            var previo = g.performance.now();
            (function paso(ahora) {
                var dt = Math.min((ahora - previo) / 1000, 0.1);
                previo = ahora;
                cam = camaraMod.paso(cam, dt);
                pedirRepintado();
                if (camaraMod.enMovimiento(cam)) g.requestAnimationFrame(paso);
                else animandoCamara = false;
            })(previo);
        }

        function girarPor(dx, dy) {
            cam = camaraMod.girar(cam, dx, dy);
            ocultarInfo();
            pedirRepintado();
        }

        function desplazarPor(dx, dy) {
            cam = camaraMod.desplazar(cam, dx, dy, alto);
            ocultarInfo();
            pedirRepintado();
        }

        function acercarPor(delta) {
            cam = camaraMod.acercar(cam, delta);
            ocultarInfo();
            pedirRepintado();
        }

        /** El usuario ha hecho algo: el giro automático espera de nuevo. */
        function tocar() { ultimoToque = g.performance.now(); }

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

        /** Nodo bajo el cursor con la cámara de ahora y el radio con el que se ve en el pintor activo. */
        function nodoBajoElCursor(px, py) {
            if (modelo.n === 0 || ancho === 0 || alto === 0) return -1;
            return geometria.nodoBajo(camaraMod.proyeccion(cam, ancho, alto), modelo.xs, modelo.ys, modelo.zs, pintor.radios(), px, py);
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
            girar: girarPor,
            desplazar: desplazarPor,
            acercar: acercarPor,
            encajar: encajarAnimado,
            tocar: tocar,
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
                // Sin datos la leyenda solo puede decir «cargando…», y ya no va a llegar nada.
                lateral.hidden = !hayDatos;
            } else if (msg.type === 'datos') {
                modelo.cargar(msg.datos);
                hayDatos = true;
                lateral.hidden = false;
                clases = estilo.normalizarClases(msg.clases);
                hover = -1;
                infoDe = -1;
                cam = camaraMod.crear(modelo.xs, modelo.ys, modelo.zs, modelo.caja);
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
                    // La etiqueta abierta, si la hay, se rehace con las relaciones por entidad.
                    infoDe = -1;
                    pintor.entidad();
                    pintarLeyenda();
                    pedirRepintado();
                }
            } else if (msg.type === 'sinEntidad') {
                if (modelo.perderEntidad(String(msg.revision))) pintarLeyenda();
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
            // Giro automático: solo llega aquí cuando pintor.js dice que se anima (GPU, visible, con
            // foco, ajuste activo, sin «reducir movimiento»). Se queda quieto mientras el usuario
            // acaba de tocar algo, mientras hay un punto señalado (la etiqueta se desharía debajo
            // del cursor) y mientras se anima un encaje.
            alAnimar: function (dt) {
                if (hover >= 0 || camaraMod.enMovimiento(cam)) return;
                cam = camaraMod.girarAuto(cam, dt, g.performance.now() - ultimoToque);
            },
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
            caja: caja, pintor: pintor, modelo: modelo, repintarAhora: repintarAhora, girarPor: girarPor,
            desplazarPor: desplazarPor, acercarPor: acercarPor, encajar: encajar,
            camara: function () { return cam; }, ponerClases: ponerClases
        };
    }

    (g.GrafoVista = g.GrafoVista || {}).mapa = { crear: crear };
})(typeof self !== 'undefined' ? self : this);
