'use strict';
/*
 * Elección y vigilancia del pintor del mapa. ES EL ÚNICO fichero al que llama mapa.js para pintar y el
 * único que decide si pinta el módulo con GPU (pintorGpu.js, el crate `engram-pintor` en wasm) o el
 * lienzo 2D de respaldo (dibujo.js). Nadie más pregunta por la GPU.
 *
 * CONTRATO COMÚN. Los dos pintores se presentan con la misma forma (un «adaptador») y no deciden nada
 * sobre la escena: reciben posiciones en 3D, luces (luces.js), color de cada nodo (paleta.js), colores
 * del tema (estilo.js) y la proyección de la cámara (camara.js) ya decididos. Propiedades: `nombre` ('gpu' o '2d'), `lienzo`
 * (el `<canvas>` donde pinta: cada pintor tiene el suyo porque un lienzo que ya tuvo contexto 2D no
 * puede tenerlo de WebGPU ni al revés) y `anima` (si tiene sentido un bucle de fotogramas). Métodos:
 *   redimensionar(ancho, alto, dpr)  tamaño CSS del lienzo y densidad de píxeles
 *   cambiarTema(tema)                colores nuevos (estilo.leerTema)
 *   cargarDatos(modelo)              nodos y relaciones (tras modelo.cargar)
 *   cargarEntidad(modelo)            llegó la clase de entidad (tras modelo.ponerEntidad)
 *   cambiarLuces(modelo)             se encendió o apagó un proyecto (luces y color de nodo)
 *   pintar(f) -> boolean             un fotograma; f = {ancho, alto, dpr, modelo, camara, proy,
 *                                    clases, hover, tema, segundos}; `proy` es camara.proyeccion del
 *                                    estado `camara`, calculada UNA vez por fotograma; false si se saltó
 *   esperar() -> Promise             se resuelve cuando lo pintado está terminado (medidas)
 *   perdida() -> Promise             se resuelve si el dispositivo se pierde (el 2D no se pierde: nunca)
 *   radios(modelo) -> {de(i, esc)}   radio VISIBLE del cuerpo del nodo i, en px, con la escala de
 *                                    tamaño por distancia `esc` (camara.js), para tocar
 *   cifras() -> Object               diagnóstico
 *   liberar()                        suelta los recursos
 *
 * RESPALDO (spec 17, «Elección y respaldo»): GPU si hay WebGPU, adaptador, dispositivo y tema oscuro;
 * si no, 2D. Si el dispositivo se pierde con el mapa abierto, o los primeros 30 fotogramas tardan de
 * media más de 33 ms (adaptador por software), o cualquier llamada al módulo falla, se pasa al 2D sin
 * recargar y se dice por qué. Cambiar de tema oscuro a claro cambia de pintor en caliente. Si la GPU
 * falla una vez ya no se reintenta en esta vista: el aviso no debe bailar.
 *
 * ARRANQUE: la GPU se pide justo después del primer dibujo con el 2D (o, como mucho, a los
 * ESPERA_MAX_GPU_MS de crearse la vista si los datos tardan), y entra después con un fundido: el
 * mapa no sale nunca en blanco y el primer dibujo no espera a la tarjeta gráfica. El primer
 * adaptador de un proceso nuevo tarda del orden de 2 s y MIENTRAS tanto el proceso de GPU está
 * ocupado: medido en una ventana de pruebas, pedirlo ANTES del primer dibujo del 2D (en paralelo
 * con la petición de datos al motor) dejaba ese primer dibujo esperando ~2,2 s (lienzo 2D acelerado
 * contra un proceso de GPU ocupado); pedirlo después lo deja en 0,2 a 0,3 s desde abrir la pestaña y la GPU llega solo ~0,2 s más tarde.
 *
 * ANIMACIÓN (spec 17): solo con el pintor GPU, con la pestaña visible y la ventana en primer plano,
 * con el ajuste activado y sin «reducir movimiento»; tope de 30 fotogramas por segundo. Fuera de eso
 * no hay bucle (cero fotogramas, cero trabajo) y se pinta solo cuando algo cambia, con el reloj
 * parado: la imagen es fija.
 *
 * GIRO AUTOMÁTICO (spec, apartado 22): es de la cámara, que vive en mapa.js, pero QUIÉN lo permite es
 * este fichero: solo avisa (`op.alAnimar(dt)`) en los fotogramas en que `debeAnimar()` es cierto, así que
 * con el 2D, con la pestaña oculta, sin foco, con el ajuste desactivado o con «reducir movimiento» la
 * cámara no gira nunca (criterio 52). Una sola regla, un solo dueño.
 */
(function (g) {
    'use strict';

    var dibujo = typeof require === 'function' ? require('./dibujo') : g.GrafoVista.dibujo;
    var camara = typeof require === 'function' ? require('./camara') : g.GrafoVista.camara;
    var pintorGpu = typeof require === 'function' ? require('./pintorGpu') : g.GrafoVista.pintorGpu;

    /** Fotogramas con los que se juzga si la GPU es demasiado lenta, y media máxima admitida (ms). */
    var SONDEO_FOTOGRAMAS = 30;
    var SONDEO_MAX_MS = 33;
    /** Tope de la animación: 30 fotogramas por segundo. La holgura absorbe la irregularidad del vsync. */
    var CADENCIA_MS = 1000 / 30;
    var HOLGURA_CADENCIA_MS = 2;
    /**
     * Instante del reloj de la animación al abrir el mapa, y salto máximo entre dos fotogramas. El
     * reloj solo avanza mientras se anima: con la animación parada la imagen queda fija en el último
     * instante (en el 3 s inicial si nunca se animó). El tope evita que un fotograma tras una pausa
     * larga haga saltar los impulsos.
     */
    var RELOJ_INICIAL_S = 3;
    var SALTO_MAX_S = 0.1;
    /** Duración del fundido entre pintores; debe ser la de la transición de `.gv-lienzo` en mapa.css. */
    var FUNDIDO_MS = 350;
    /** Espera máxima al primer dibujo del 2D antes de pedir la GPU de todos modos (datos que no llegan). */
    var ESPERA_MAX_GPU_MS = 500;

    /** Propiedades y métodos del contrato (ver la cabecera). */
    var CONTRATO = {
        propiedades: ['nombre', 'lienzo', 'anima'],
        metodos: ['redimensionar', 'cambiarTema', 'cargarDatos', 'cargarEntidad', 'cambiarLuces', 'pintar',
            'esperar', 'perdida', 'radios', 'cifras', 'liberar']
    };

    /**
     * @param {Object} adaptador
     * @returns {string[]} Lo que le falta para cumplir el contrato (vacío si lo cumple).
     */
    function faltasDeContrato(adaptador) {
        var faltas = [];
        CONTRATO.propiedades.forEach(function (p) { if (adaptador[p] === undefined) faltas.push(p); });
        CONTRATO.metodos.forEach(function (m) { if (typeof adaptador[m] !== 'function') faltas.push(m + '()'); });
        return faltas;
    }

    /** Motivo, en español y para la línea discreta de la vista, de cada fallo con nombre estable. */
    var MOTIVOS = {
        SinWebGpu: 'este equipo no ofrece WebGPU',
        SinAdaptador: 'no hay una tarjeta gráfica utilizable',
        SinDispositivo: 'la tarjeta gráfica no ha concedido un dispositivo',
        Superficie: 'no se pudo preparar la superficie de dibujo',
        DispositivoPerdido: 'se ha perdido el dispositivo gráfico',
        SuperficiePerdida: 'se ha perdido la superficie de dibujo'
    };
    /** Errores cuyo mensaje ya es el motivo (los fabrica este fichero o pintorGpu.js, en español). */
    var CON_MENSAJE_PROPIO = { Lento: true, Modulo: true };

    /**
     * Motivo legible de un fallo del pintor con GPU.
     * @param {Error|*} e
     * @returns {string}
     */
    function motivoDe(e) {
        var nombre = e && e.name;
        var mensaje = (e && e.message) || String(e);
        if (MOTIVOS[nombre]) return MOTIVOS[nombre];
        if (CON_MENSAJE_PROPIO[nombre]) return mensaje;
        return 'el pintor con GPU ha fallado (' + mensaje + ')';
    }

    // ── Adaptador del pintor 2D ──

    /**
     * Radio visible de los puntos del 2D: el de siempre (`modelo.radios`, de 2 a 6 px a la distancia
     * del centro de la escena) por la escala de tamaño por distancia.
     * @param {Object} modelo
     * @returns {{de: function(number, number): number}}
     */
    function radios2d(modelo) {
        return { de: function (i, esc) { return modelo.radios[i] * esc; } };
    }

    /**
     * Adapta dibujo.js (que lee del modelo en cada fotograma) al contrato: casi todas las
     * notificaciones son vacías porque el 2D no guarda copia de la escena.
     * @param {HTMLCanvasElement} lienzo
     * @returns {Object} Adaptador.
     */
    function crearAdaptador2d(lienzo) {
        var ctx = lienzo.getContext('2d');
        function nada() {}
        return {
            nombre: '2d',
            lienzo: lienzo,
            anima: false,
            redimensionar: function (ancho, alto, dpr) {
                // Asignar width/height vacía el lienzo: el llamante repinta después.
                lienzo.width = Math.max(Math.floor(ancho * dpr), 1);
                lienzo.height = Math.max(Math.floor(alto * dpr), 1);
            },
            cambiarTema: nada,
            cargarDatos: nada,
            cargarEntidad: nada,
            cambiarLuces: nada,
            pintar: function (f) { dibujo.dibujar(ctx, f); return true; },
            // El 2D pinta de forma síncrona, pero el navegador puede rasterizar después: leer un píxel
            // obliga a terminar y hace honesta la medida (sin esto solo mediríamos el recorrido de trazos).
            esperar: function () { ctx.getImageData(0, 0, 1, 1); return Promise.resolve(); },
            perdida: function () { return new Promise(nada); },
            radios: function (modelo) { return radios2d(modelo); },
            cifras: function () { return { pintor: '2d' }; },
            liberar: nada
        };
    }

    // ── Entorno del navegador ──

    /**
     * Todo lo que el elector toca del navegador, en un solo sitio y con una forma que las pruebas
     * sustituyen por un doble: lienzos, visibilidad y foco, «reducir movimiento», fotogramas y reloj.
     *
     * Sobre el foco: en un webview el documento solo tiene foco mientras lo tiene el propio panel (no
     * el editor de al lado), así que la animación se para también al teclear en otro sitio. Es lo
     * prudente para «ventana en primer plano» y se puede aflojar en el ajuste fino con Javi.
     *
     * @param {HTMLElement} caja Contenedor de los lienzos.
     * @param {HTMLElement} ancla Elemento de `caja` ANTE el que se insertan los lienzos (la etiqueta flotante, que debe quedar encima).
     * @returns {Object}
     */
    function entornoDelNavegador(caja, ancla) {
        var reducir = typeof g.matchMedia === 'function' ? g.matchMedia('(prefers-reduced-motion: reduce)') : null;
        return {
            crearLienzo: function () {
                var l = document.createElement('canvas');
                l.className = 'gv-lienzo';
                return l;
            },
            poner: function (lienzo, entrando) {
                if (entrando) lienzo.classList.add('gv-entrando');
                caja.insertBefore(lienzo, ancla);
                // Fuerza a calcular el estilo con opacidad 0: sin esto, quitar la clase en el mismo
                // fotograma no animaría nada (la transición parte del último estilo calculado).
                void g.getComputedStyle(lienzo).opacity;
            },
            mostrar: function (lienzo) { lienzo.classList.remove('gv-entrando'); },
            retirar: function (lienzo, suave) {
                if (!suave) { lienzo.remove(); return; }
                lienzo.classList.add('gv-saliendo');
                setTimeout(function () { lienzo.remove(); }, FUNDIDO_MS);
            },
            visible: function () { return document.visibilityState === 'visible'; },
            enFoco: function () { return document.hasFocus(); },
            reducirMovimiento: function () { return !!(reducir && reducir.matches); },
            esperar: function (fn, ms) { return g.setTimeout(fn, ms); },
            cancelarEspera: function (id) { g.clearTimeout(id); },
            pedirFotograma: function (fn) { return g.requestAnimationFrame(fn); },
            cancelarFotograma: function (id) { g.cancelAnimationFrame(id); },
            ahora: function () { return g.performance.now(); },
            alCambiarEntorno: function (fn) {
                document.addEventListener('visibilitychange', fn);
                g.addEventListener('focus', fn);
                g.addEventListener('blur', fn);
                if (reducir && reducir.addEventListener) reducir.addEventListener('change', fn);
                return function () {
                    document.removeEventListener('visibilitychange', fn);
                    g.removeEventListener('focus', fn);
                    g.removeEventListener('blur', fn);
                    if (reducir && reducir.removeEventListener) reducir.removeEventListener('change', fn);
                };
            }
        };
    }

    // ── Elector ──

    /**
     * Crea el elector de pintor de un mapa y arranca la GPU si procede.
     *
     * @param {Object} op
     * @param {Object} op.modelo Modelo de datos del mapa (modelo.js), el mismo objeto durante toda la vida de la vista.
     * @param {Object} op.tema Tema vigente (estilo.leerTema).
     * @param {function(): {ancho: number, alto: number, dpr: number, camara: Object, clases: Object, hover: number}} op.estado
     *        Estado de la vista en este momento (lo que no es del modelo ni del tema); `camara` es el
     *        estado de camara.js.
     * @param {function(number)} [op.alAnimar] Se llama con los segundos transcurridos en cada fotograma
     *        pintado MIENTRAS se anima (ver «GIRO AUTOMÁTICO» en la cabecera), antes de leer `estado`.
     * @param {function({nombre: string, motivo: ?string})} op.alCambiar Avisa cuando cambia el pintor
     *        activo o el motivo del respaldo (`motivo` es null si no hay nada que decir).
     * @param {HTMLElement} [op.caja] Contenedor de los lienzos (solo con el entorno del navegador).
     * @param {HTMLElement} [op.ancla] Elemento de `caja` ante el que se insertan los lienzos.
     * @param {string} [op.preferencia='auto'] 'auto', 'gpu' (aunque el tema sea claro) o '2d'; para comparar en el banco.
     * @param {Object} [op.entorno] Entorno del navegador; solo lo sustituyen las pruebas.
     * @param {Object} [op.gpu] Fábrica del pintor GPU (`crear(lienzo, ancho, alto, dpr)`); solo pruebas.
     * @param {function(string)} [op.log] Registro de diagnóstico.
     * @returns {{
     *   datos: function(), entidad: function(), luces: function(), tema: function(Object),
     *   tamano: function(number, number, number), pedirRepintado: function(), repintarAhora: function(): number,
     *   radios: function(): Object, animacion: function(boolean), esperar: function(): Promise,
     *   cifras: function(): Object, nombre: function(): ?string, motivo: function(): ?string,
     *   lienzo: function(): ?HTMLCanvasElement, liberar: function()
     * }} Fachada que usa mapa.js.
     */
    function crear(op) {
        var modelo = op.modelo;
        var tema = op.tema;
        var preferencia = op.preferencia || 'auto';
        var entorno = op.entorno || entornoDelNavegador(op.caja, op.ancla);
        var fabricaGpu = op.gpu || pintorGpu;
        var log = op.log || function () {};

        var activo = null;
        var liberado = false;
        /** Temporizador de salvaguarda del arranque de la GPU (null: ya no se espera al primer dibujo). */
        var esperaGpu = null;
        /** Motivo por el que la GPU quedó descartada en esta vista (null mientras pueda usarse). */
        var descartada = null;
        /** Generación de la petición de GPU en curso; cualquier otra cosa que la invalide la incrementa. */
        var generacion = 0;
        var enCamino = false;
        var cargado = false;
        var ajusteAnimacion = true;
        var segundos = RELOJ_INICIAL_S;
        var ultimaPintura = null;
        var pendiente = false;
        var idPeticion = null;
        var idBucle = null;
        var sondeo = nuevoSondeo();
        var lienzoPorMostrar = null;
        var avisado = null;
        /** Diagnóstico: instante (reloj del documento, ms) de la creación, de la activación de cada pintor y de su primer dibujo. */
        var creadoEn = entorno.ahora();
        var activadoEn = {};
        var primerDibujoEn = {};
        var fotogramas = 0;

        function nuevoSondeo() { return { emitidos: 0, completados: 0, suma: 0 }; }

        function quiereGpu() {
            return descartada === null && (preferencia === 'gpu' || (preferencia === 'auto' && tema.luzSumada === true));
        }

        /** Motivo que se enseña: solo si la GPU se quiso y no pudo, no si el tema o el usuario piden el 2D. */
        function nota() {
            return preferencia === '2d' ? null : descartada;
        }

        function notificar() {
            var nombre = activo ? activo.nombre : null;
            var motivo = nota();
            if (avisado && avisado.nombre === nombre && avisado.motivo === motivo) return;
            avisado = { nombre: nombre, motivo: motivo };
            op.alCambiar({ nombre: nombre, motivo: motivo });
        }

        // ── Cambios de pintor ──

        /** Pasa a un adaptador ya preparado: lo muestra, retira el anterior y repinta. */
        function activar(adaptador, suave) {
            var anterior = activo;
            activo = adaptador;
            if (activadoEn[adaptador.nombre] === undefined) activadoEn[adaptador.nombre] = entorno.ahora();
            sondeo = nuevoSondeo();
            if (anterior) {
                anterior.liberar();
                entorno.retirar(anterior.lienzo, suave);
            }
            if (adaptador.nombre === 'gpu') {
                adaptador.perdida().then(function () {
                    // `destroyed` llega también cuando lo liberamos nosotros: solo cuenta si sigue activo.
                    fallar(adaptador, { name: 'DispositivoPerdido', message: 'dispositivo perdido' });
                }, function () {});
            }
            lienzoPorMostrar = suave ? adaptador.lienzo : null;
            notificar();
            reevaluarAnimacion();
            if (cargado) repintarAhora();
        }

        /** Crea el pintor 2D, lo monta y le pasa lo que ya hay. `suave`: con fundido desde el anterior. */
        function pasarA2d(suave) {
            var a = crearAdaptador2d(entorno.crearLienzo());
            entorno.poner(a.lienzo, suave);
            var t = op.estado();
            a.redimensionar(t.ancho, t.alto, t.dpr);
            if (cargado) a.cargarDatos(modelo);
            activar(a, suave);
        }

        /**
         * La GPU falló estando activa: se descarta para esta vista y se pasa al 2D con el motivo.
         * Un fallo de un adaptador que ya no es el activo (llegó tarde) no importa.
         */
        function fallar(adaptador, error) {
            if (adaptador !== activo) return;
            descartada = motivoDe(error);
            log('pintor con GPU descartado: ' + descartada + (error && error.message ? ' [' + error.message + ']' : ''));
            pasarA2d(false);
        }

        /** Falló la CREACIÓN de la GPU (no había nada activo de GPU): se anota el motivo y se sigue con el 2D. */
        function descartarGpu(error) {
            descartada = motivoDe(error);
            log('pintor con GPU no disponible: ' + descartada + (error && error.message ? ' [' + error.message + ']' : ''));
            if (!activo) { if (cargado) pasarA2d(false); } else notificar();
        }

        /** Pide la GPU ya, sin esperar a los datos (el adaptador de una ventana nueva tarda unos 2 s). */
        function arrancarGpu() {
            var mia = ++generacion;
            var t = op.estado();
            var lienzo = entorno.crearLienzo();
            entorno.poner(lienzo, true);
            enCamino = true;
            var promesa;
            try { promesa = fabricaGpu.crear(lienzo, t.ancho, t.alto, t.dpr); } catch (e) { promesa = Promise.reject(e); }
            promesa.then(function (a) {
                if (mia !== generacion) { a.liberar(); entorno.retirar(lienzo, false); return; }
                enCamino = false;
                try {
                    a.cambiarTema(tema);
                    var t2 = op.estado();
                    a.redimensionar(t2.ancho, t2.alto, t2.dpr);
                    if (cargado) a.cargarDatos(modelo);
                } catch (e) {
                    a.liberar();
                    entorno.retirar(lienzo, false);
                    descartarGpu(e);
                    return;
                }
                activar(a, true);
            }, function (e) {
                entorno.retirar(lienzo, false);
                if (mia !== generacion) return;
                enCamino = false;
                descartarGpu(e);
            });
        }

        /**
         * Pide la GPU tras el primer dibujo del 2D, o a los ESPERA_MAX_GPU_MS si no llega a haberlo
         * (ver «ARRANQUE» en la cabecera: pedirla antes bloquea ese primer dibujo).
         */
        function arrancarGpuTrasPrimerDibujo() {
            esperaGpu = entorno.esperar(function () { esperaGpu = null; arrancarSiProcede(); }, ESPERA_MAX_GPU_MS);
        }

        /** Arranca la GPU si sigue siendo lo que toca y no hay ya una en marcha o activa. */
        function arrancarSiProcede() {
            if (liberado || !quiereGpu() || enCamino || (activo && activo.nombre === 'gpu')) return;
            arrancarGpu();
        }

        /** Primer dibujo del 2D hecho: ya se puede pedir la GPU (en el siguiente fotograma, con lo pintado ya entregado). */
        function primerDibujoHecho() {
            if (esperaGpu === null) return;
            entorno.cancelarEspera(esperaGpu);
            esperaGpu = null;
            entorno.pedirFotograma(arrancarSiProcede);
        }

        /** Revisa si el pintor activo es el que toca (arranque, cambio de tema, datos que llegan). */
        function reconsiderar() {
            if (quiereGpu()) {
                // Mientras se espera al primer dibujo (arranque) no se adelanta la petición.
                if (esperaGpu === null) arrancarSiProcede();
                return;
            }
            if (esperaGpu !== null) { entorno.cancelarEspera(esperaGpu); esperaGpu = null; }
            if (enCamino) { generacion++; enCamino = false; }
            if (!activo || activo.nombre === 'gpu') {
                if (activo || cargado) pasarA2d(!!activo);
            }
        }

        /** Llama al adaptador activo; si lanza, cae al 2D (cualquier excepción del módulo lo es). */
        function guardar(fn) {
            var a = activo;
            if (!a) return;
            try { fn(a); } catch (e) { fallar(a, e); }
        }

        // ── Fotogramas ──

        function debeAnimar() {
            return !!activo && activo.anima && ajusteAnimacion && !entorno.reducirMovimiento()
                && entorno.visible() && entorno.enFoco();
        }

        /**
         * Pinta ya, de forma síncrona, y devuelve cuánto tardó el código de pintado (ms).
         * @returns {number}
         */
        function repintarAhora() {
            pendiente = false;
            // Una petición de fotograma que ya no tiene nada que pintar se cancela: así «animación
            // parada» deja de verdad la cola vacía.
            if (idPeticion !== null) { entorno.cancelarFotograma(idPeticion); idPeticion = null; }
            if (!activo || !cargado) return 0;
            var t0 = entorno.ahora();
            // El reloj avanza solo mientras se anima (ver RELOJ_INICIAL_S).
            if (debeAnimar() && ultimaPintura !== null) {
                var dt = Math.min((t0 - ultimaPintura) / 1000, SALTO_MAX_S);
                segundos += dt;
                // Antes de leer el estado: la cámara que se pinta es la ya girada.
                if (op.alAnimar) op.alAnimar(dt);
            }
            ultimaPintura = t0;
            var a = activo;
            var e = op.estado();
            var f = {
                ancho: e.ancho, alto: e.alto, dpr: e.dpr, camara: e.camara, proy: camara.proyeccion(e.camara, e.ancho, e.alto),
                clases: e.clases, hover: e.hover, modelo: modelo, tema: tema, segundos: segundos
            };
            var pintado;
            try { pintado = a.pintar(f); } catch (err) { fallar(a, err); return entorno.ahora() - t0; }
            var ms = entorno.ahora() - t0;
            if (pintado !== false) {
                fotogramas++;
                if (a.nombre === '2d') primerDibujoHecho();
                if (primerDibujoEn[a.nombre] === undefined) primerDibujoEn[a.nombre] = entorno.ahora();
            }
            if (lienzoPorMostrar === a.lienzo) { entorno.mostrar(a.lienzo); lienzoPorMostrar = null; }
            if (a.nombre === 'gpu' && pintado !== false && sondeo.emitidos < SONDEO_FOTOGRAMAS) sondear(a, t0);
            return ms;
        }

        /**
         * Mide hasta que la GPU termina cada uno de los primeros fotogramas. Se espera a la GPU y no
         * solo al código de pintado porque la lentitud de un adaptador por software está en el
         * rasterizado, que sigue después de que `pintar` vuelva.
         */
        function sondear(a, t0) {
            var mio = sondeo;
            mio.emitidos++;
            a.esperar().then(function () {
                if (activo !== a || sondeo !== mio) return;
                mio.suma += entorno.ahora() - t0;
                mio.completados++;
                if (mio.completados !== SONDEO_FOTOGRAMAS) return;
                var media = mio.suma / SONDEO_FOTOGRAMAS;
                if (media > SONDEO_MAX_MS) {
                    fallar(a, { name: 'Lento', message: 'la tarjeta gráfica va lenta (' + media.toFixed(0) + ' ms por fotograma, y se piden menos de ' + SONDEO_MAX_MS + ')' });
                }
            }, function (e) { fallar(a, e); });
        }

        function pedirRepintado() {
            pendiente = true;
            if (idPeticion !== null || !entorno.visible()) return;
            idPeticion = entorno.pedirFotograma(function () {
                idPeticion = null;
                // Si entre tanto se ocultó la pestaña, el cambio queda pendiente hasta que vuelva a verse.
                if (pendiente && entorno.visible()) repintarAhora();
            });
        }

        function tick() {
            idBucle = null;
            if (!debeAnimar()) return;
            idBucle = entorno.pedirFotograma(tick);
            if (ultimaPintura !== null && entorno.ahora() - ultimaPintura < CADENCIA_MS - HOLGURA_CADENCIA_MS) return;
            repintarAhora();
        }

        /** Arranca o para el bucle de animación según el estado actual, y repinta lo que quedó pendiente al ocultarse. */
        function reevaluarAnimacion() {
            var debe = debeAnimar();
            if (debe && idBucle === null) idBucle = entorno.pedirFotograma(tick);
            else if (!debe && idBucle !== null) { entorno.cancelarFotograma(idBucle); idBucle = null; }
            if (pendiente && entorno.visible()) pedirRepintado();
        }

        var dejarDeEscuchar = entorno.alCambiarEntorno(reevaluarAnimacion);

        // ── Arranque ──
        if (quiereGpu()) arrancarGpuTrasPrimerDibujo(); else pasarA2d(false);

        return {
            /** Llegaron los datos del mapa (tras modelo.cargar): se cargan en el pintor activo. */
            datos: function () {
                cargado = true;
                // Si la GPU aún no está lista, el 2D pinta ya y la GPU entrará después.
                if (!activo) pasarA2d(false);
                else guardar(function (a) { a.cargarDatos(modelo); });
                pedirRepintado();
            },
            /** Llegó la clase de entidad (tras modelo.ponerEntidad). */
            entidad: function () { guardar(function (a) { a.cargarEntidad(modelo); }); },
            /** Se encendió o apagó un proyecto (tras modelo.alternarProyecto). */
            luces: function () { guardar(function (a) { a.cambiarLuces(modelo); }); },
            /** Cambió el tema (tras estilo.leerTema): puede cambiar de pintor. */
            tema: function (nuevo) {
                tema = nuevo;
                guardar(function (a) { a.cambiarTema(tema); });
                reconsiderar();
            },
            /** Cambió el tamaño del lienzo (px CSS) o la densidad; el llamante repinta después. */
            tamano: function (ancho, alto, dpr) {
                guardar(function (a) { a.redimensionar(ancho, alto, dpr); });
            },
            pedirRepintado: pedirRepintado,
            repintarAhora: repintarAhora,
            /** Radio visible de los nodos con el pintor activo (para «qué hay bajo el cursor»). */
            radios: function () {
                return activo ? activo.radios(modelo) : radios2d(modelo);
            },
            /** Ajuste del usuario (`sugoEngram.grafo.animacion`). */
            animacion: function (activada) { ajusteAnimacion = activada !== false; reevaluarAnimacion(); },
            esperar: function () { return activo ? activo.esperar() : Promise.resolve(); },
            /** Diagnóstico: lo del pintor activo más los instantes (ms del reloj del documento) de creación, activación y primer dibujo. */
            cifras: function () {
                return Object.assign({}, activo ? activo.cifras() : {}, {
                    pintor: activo ? activo.nombre : null, fotogramas: fotogramas,
                    creadoEn: creadoEn, activadoEn: Object.assign({}, activadoEn), primerDibujoEn: Object.assign({}, primerDibujoEn)
                });
            },
            nombre: function () { return activo ? activo.nombre : null; },
            /** Motivo del respaldo que se está enseñando (null si no hay). */
            motivo: nota,
            lienzo: function () { return activo ? activo.lienzo : null; },
            liberar: function () {
                liberado = true;
                generacion++;
                dejarDeEscuchar();
                if (esperaGpu !== null) entorno.cancelarEspera(esperaGpu);
                esperaGpu = null;
                if (idBucle !== null) entorno.cancelarFotograma(idBucle);
                if (idPeticion !== null) entorno.cancelarFotograma(idPeticion);
                idBucle = idPeticion = null;
                var a = activo;
                activo = null;
                if (a) { a.liberar(); entorno.retirar(a.lienzo, false); }
            }
        };
    }

    var api = {
        crear: crear, crearAdaptador2d: crearAdaptador2d, faltasDeContrato: faltasDeContrato, motivoDe: motivoDe,
        CONTRATO: CONTRATO, CADENCIA_MS: CADENCIA_MS, SONDEO_FOTOGRAMAS: SONDEO_FOTOGRAMAS, SONDEO_MAX_MS: SONDEO_MAX_MS,
        RELOJ_INICIAL_S: RELOJ_INICIAL_S
    };
    if (typeof module === 'object' && module.exports) module.exports = api;
    else (g.GrafoVista = g.GrafoVista || {}).pintor = api;
    // Solo el navegador tiene entorno propio; las pruebas pasan el suyo.
    api.entornoDelNavegador = entornoDelNavegador;
})(typeof self !== 'undefined' ? self : this);
