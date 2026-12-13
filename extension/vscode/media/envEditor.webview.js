'use strict';
/*
 * Cara visible del editor «Ajustes del motor»: construye la lista de variables dentro del webview
 * a partir del catálogo REAL del motor (`src/env-catalog.js`), que llega proyectado por IPC
 * (`admin.env`) desde el host. Es el hermano de la pestaña Config del panel web: misma política,
 * mismas palabras, mismos distintivos — dos superficies para el mismo estado.
 *
 * POR QUÉ ESTE FICHERO EXISTE APARTE (y no como cadena dentro de envEditor.js):
 *   - Es JavaScript de verdad, no texto: se lee con resaltado, se pueden probar sus funciones
 *     puras y nadie tiene que escapar comillas dentro de una cadena de 400 líneas.
 *   - El host lo inyecta tal cual en el <script> de la página (`envEditor.js`), así que no hay
 *     que cablear `asWebviewUri` ni tocar `localResourceRoots`.
 *
 * DOM, NO HTML EN CADENAS: cada fila se construye con createElement + textContent (el patrón de
 * `web/panel/panel.js`). Además de ser inmune al escapado —las descripciones del catálogo llevan
 * comillas, «guiones» y símbolos—, permite sustituir UNA fila tras guardar sin repintar las 127:
 * repintar todo cerraría los desplegables abiertos y perdería el sitio donde estabas leyendo.
 *
 * SIN plantillas de cadena (backticks): norma de estilo del proyecto para el JavaScript de las
 * vistas. Todo va con concatenación.
 */

(function (global) {

    // ── Textos de política (los MISMOS que el panel web: es la misma regla) ──────────

    /** Qué hay que reiniciar para que cada variable haga efecto (campo `requiereReinicio`). */
    var TEXTO_REINICIO = {
        daemon: 'Se aplica al reiniciar el daemon (botón de arriba, o engram servicio restart).',
        cliente: 'Se aplica al reiniciar tu cliente MCP (cierra y abre la ventana del editor).',
        no: 'Se aplica en el turno siguiente, sin reiniciar nada.',
    };

    /** Nota estándar de las variables que gobierna el motor (idéntica en todas: es una política). */
    var NOTA_MOTOR = 'La calibra el motor (el canary y el juez continuo): tocarla a mano puede degradar el recall. '
        + 'Solo lectura desde aquí; si sabes lo que haces, edítala en el .env.';

    var AVISO_AVANZADAS = '⚠ Esta sección incluye ajustes avanzados: tienen efecto fuerte en el comportamiento, '
        + 'el coste de contexto o la memoria. Cámbialos solo con un criterio claro de qué esperas medir.';

    // ══════════════════════════════════════════════════════════════════════════════
    // FUNCIONES PURAS (las ejercita extension/vscode/test/smoke.js)
    // ══════════════════════════════════════════════════════════════════════════════

    /**
     * ¿Puede esta vista escribir la variable? LISTA BLANCA, igual que `esEditable` en el motor: un
     * nivel desconocido (catálogo nuevo servido a una extensión vieja) cae del lado SEGURO, que es
     * solo lectura. La regla de verdad la aplica el servidor con un 403/`forbidden`; esto es la
     * cara amable de la misma política, no la política.
     * @param {Object} v Fila proyectada.
     * @returns {boolean}
     */
    function esEditable(v) {
        return !v.sensible && (v.edicion === 'libre' || v.edicion === 'avanzada');
    }

    /**
     * Default legible. `defaultTexto` gana cuando el default NO es un valor fijo (se deriva de los
     * anclajes del embebedor, de la ventana del modelo…): escribir ahí un número sería mentir.
     * @param {Object} v Fila proyectada.
     * @returns {string}
     */
    function textoDefault(v) {
        if (v.defaultTexto) return v.defaultTexto;
        if (v.type === 'bool') return v.default === true ? 'activado' : 'desactivado';
        if (v.default === null || v.default === undefined || v.default === '') return 'sin valor';
        return String(v.default);
    }

    /**
     * Variables visibles. Dos modos que NO se mezclan:
     *   - Con búsqueda: se busca en TODAS (clave, etiqueta, grupo, descripción y, en los enum, los
     *     valores con sus explicaciones) sin importar el nivel. «¿Qué valor tiene X ahora?» es una
     *     pregunta de diagnóstico, y esconder un resultado por ser avanzada o del motor sería
     *     mentir por omisión (saldrá igual, pero sin control de edición si es del motor).
     *   - Sin búsqueda: solo las 'libre', salvo que el interruptor de avanzadas esté encendido.
     *
     * @param {Object[]} vars Catálogo proyectado.
     * @param {string} q Búsqueda ya normalizada a minúsculas ('' = sin búsqueda).
     * @param {boolean} avanzadas Interruptor «Mostrar avanzadas y del motor».
     * @returns {Object[]}
     */
    function filtrar(vars, q, avanzadas) {
        if (q) {
            return vars.filter(function (v) {
                var texto = v.key + ' ' + (v.label || '') + ' ' + (v.group || '') + ' ' + (v.descripcion || '');
                if (v.enumDescripciones) {
                    for (var val in v.enumDescripciones) {
                        texto += ' ' + val + ' ' + v.enumDescripciones[val];
                    }
                }
                return texto.toLowerCase().indexOf(q) !== -1;
            });
        }
        if (avanzadas) return vars.slice();
        return vars.filter(function (v) { return v.edicion === 'libre'; });
    }

    /**
     * Orden de los grupos a pintar: el del catálogo primero y, detrás, cualquier grupo que la lista
     * traiga y el catálogo no declare. Fail-safe: estrenar un grupo en el motor nunca esconde sus
     * variables en una extensión que todavía no lo conoce.
     *
     * @param {string[]} grupos Orden declarado por el motor.
     * @param {Object[]} lista Variables que se van a pintar.
     * @returns {string[]}
     */
    function ordenGrupos(grupos, lista) {
        var orden = (grupos || []).slice();
        for (var i = 0; i < lista.length; i++) {
            if (orden.indexOf(lista[i].group) === -1) orden.push(lista[i].group);
        }
        return orden;
    }

    /**
     * Traduce lo tecleado en un campo al `value` de la petición: vaciar el campo se entiende como
     * «vuelve al default» (es lo que espera cualquiera al borrar el contenido), y eso en el
     * contrato es `null`, que retira el ajuste comentando la línea.
     *
     * @param {string} texto Contenido del campo.
     * @returns {?string} El valor a enviar, o null para retirar.
     */
    function valorAEnviar(texto) {
        var limpio = String(texto === null || texto === undefined ? '' : texto).trim();
        return limpio === '' ? null : limpio;
    }

    // ══════════════════════════════════════════════════════════════════════════════
    // VISTA (necesita `document`: solo se arranca dentro del webview)
    // ══════════════════════════════════════════════════════════════════════════════

    function arrancar() {
        var vscode = acquireVsCodeApi();

        /** Modelo vivo de la vista. `vars` es la verdad que devuelve el motor, no lo que se tecleó. */
        var estado = { vars: [], grupos: [], envPath: '', avanzadas: false };
        /** Elemento DOM de cada fila por clave: tras guardar se sustituye SOLO esa. */
        var filas = {};
        /** Claves con una escritura EN VUELO (su control queda deshabilitado hasta la respuesta). */
        var enVuelo = {};

        function $(id) { return document.getElementById(id); }

        function mostrarError(mensaje) {
            var caja = $('err');
            caja.textContent = '⚠️ ' + mensaje;
            caja.hidden = false;
        }
        function limpiarError() {
            var caja = $('err');
            caja.hidden = true;
            caja.textContent = '';
        }

        // ── Construcción de la lista ────────────────────────────────────────────────

        function render() {
            var q = $('busqueda').value.trim().toLowerCase();
            var lista = filtrar(estado.vars, q, estado.avanzadas);
            var cont = $('listado');
            cont.textContent = '';
            filas = {};

            // El contador dice cuántas se esconden POR NIVEL (no por la búsqueda): si no, «56 de
            // 127» parecería un fallo de carga.
            var ocultas = (!q && !estado.avanzadas) ? estado.vars.length - lista.length : 0;
            $('contador').textContent = estado.vars.length === 0
                ? ''
                : lista.length + ' de ' + estado.vars.length + ' variables'
                    + (ocultas > 0 ? ' · ' + ocultas + ' avanzadas y del motor ocultas' : '');

            if (lista.length === 0) {
                var vacio = document.createElement('p');
                vacio.className = 'vacio';
                vacio.textContent = estado.vars.length === 0
                    ? 'No se pudo leer la configuración del motor.'
                    : 'Ninguna variable casa con la búsqueda.';
                cont.appendChild(vacio);
                pintarAvisoReinicio();
                return;
            }

            var orden = ordenGrupos(estado.grupos, lista);
            for (var g = 0; g < orden.length; g++) {
                var delGrupo = lista.filter(function (v) { return v.group === orden[g]; });
                if (delGrupo.length === 0) continue;
                cont.appendChild(construirGrupo(orden[g], delGrupo));
            }
            pintarAvisoReinicio();
        }

        /** Tarjeta de un grupo con sus filas dentro. */
        function construirGrupo(nombre, lista) {
            var sec = document.createElement('section');
            sec.className = 'cfg-grupo';

            var h = document.createElement('h2');
            h.textContent = nombre + ' (' + lista.length + ')';
            sec.appendChild(h);

            // El aviso ámbar solo si la sección enseña DE VERDAD algún ajuste avanzado (con el
            // interruptor apagado y sin búsqueda no hay ninguno, y el aviso sobraría).
            var hayAvanzadas = lista.some(function (v) { return v.edicion === 'avanzada'; });
            if (hayAvanzadas) {
                var aviso = document.createElement('p');
                aviso.className = 'cfg-aviso-avanzada';
                aviso.textContent = AVISO_AVANZADAS;
                sec.appendChild(aviso);
            }

            for (var i = 0; i < lista.length; i++) {
                var fila = construirFila(lista[i]);
                filas[lista[i].key] = fila;
                sec.appendChild(fila);
            }
            return sec;
        }

        /** Fila de una variable: identidad e insignias a la izquierda, control a la derecha. */
        function construirFila(v) {
            var fila = document.createElement('div');
            fila.className = 'cfg-fila' + (v.edicion === 'motor' ? ' cfg-fila-motor' : '')
                + (enVuelo[v.key] ? ' cfg-fila-ocupada' : '');

            var izq = document.createElement('div');
            izq.className = 'cfg-izq';

            var clave = document.createElement('code');
            clave.className = 'cfg-clave';
            clave.textContent = v.key;
            izq.appendChild(clave);

            var etiqueta = document.createElement('span');
            etiqueta.className = 'cfg-label';
            etiqueta.textContent = v.label || '';
            izq.appendChild(etiqueta);

            izq.appendChild(construirBadges(v));
            izq.appendChild(construirDetalle(v));

            var der = document.createElement('div');
            der.className = 'cfg-der';
            der.appendChild(construirControl(v));

            // «Volver al default» solo cuando hay algo que retirar Y se puede escribir esa clave:
            // si el valor ya viene del default el botón no haría nada, y en una del motor el
            // servidor devolvería un rechazo (retirar el ajuste también es escribir el fichero).
            if (v.source === 'env-file' && esEditable(v)) {
                var reset = document.createElement('button');
                reset.type = 'button';
                reset.className = 'sutil';
                reset.textContent = 'Volver al default';
                reset.title = 'Comenta la línea en el .env (queda el rastro) y deja mandar al valor por defecto.';
                reset.disabled = !!enVuelo[v.key];
                reset.addEventListener('click', function () { guardar(v, null); });
                der.appendChild(reset);
            }

            fila.appendChild(izq);
            fila.appendChild(der);
            return fila;
        }

        /** Insignias de procedencia, reinicio pendiente, secreto y nivel de edición. */
        function construirBadges(v) {
            var caja = document.createElement('span');
            caja.className = 'cfg-badges';

            var proc = document.createElement('span');
            if (v.source === 'env-file') {
                proc.className = 'cfg-badge cfg-badge-override';
                proc.textContent = 'override';
                proc.title = 'Su valor está fijado en tu .env.';
            } else if (v.source === 'process') {
                proc.className = 'cfg-badge cfg-badge-proceso';
                proc.textContent = 'del entorno';
                proc.title = 'No está en el .env: la inyecta el entorno del sistema o quien arrancó el daemon.';
            } else {
                proc.className = 'cfg-badge cfg-badge-default';
                proc.textContent = 'default';
                proc.title = 'No está en el .env: manda el valor por defecto del código.';
            }
            caja.appendChild(proc);

            if (v.pendingRestart) {
                var pend = document.createElement('span');
                pend.className = 'cfg-badge cfg-badge-pendiente';
                pend.textContent = 'pendiente de reinicio';
                pend.title = TEXTO_REINICIO[v.requiereReinicio] || '';
                caja.appendChild(pend);
            }
            if (v.sensible) {
                var sec = document.createElement('span');
                sec.className = 'cfg-badge cfg-badge-secreto';
                sec.textContent = 'secreto';
                sec.title = 'Solo lectura: edítalo a mano en el .env.';
                caja.appendChild(sec);
            }
            // Insignia de NIVEL: identifica la fila cuando aparece por búsqueda con el interruptor
            // apagado (si no, no se entendería por qué esa fila no se deja tocar).
            if (v.edicion === 'avanzada' || v.edicion === 'motor') {
                var esMotor = v.edicion === 'motor';
                var niv = document.createElement('span');
                niv.className = 'cfg-badge ' + (esMotor ? 'cfg-badge-motor' : 'cfg-badge-avanzada');
                niv.textContent = esMotor ? '🔒 motor' : 'avanzada';
                niv.title = esMotor ? NOTA_MOTOR : 'Editable con criterio: tiene efecto fuerte en el comportamiento del motor.';
                caja.appendChild(niv);
            }
            return caja;
        }

        /** Desplegable con la utilidad, las opciones del enum, el default y la recomendación. */
        function construirDetalle(v) {
            var det = document.createElement('details');
            det.className = 'cfg-detalles';

            var sum = document.createElement('summary');
            sum.textContent = 'Para qué sirve';
            det.appendChild(sum);

            det.appendChild(parrafo('', v.descripcion || ''));
            var opciones = listaEnum(v);
            if (opciones) det.appendChild(opciones);
            // La nota del motor va JUNTO a la descripción, no en su lugar: hace falta saber qué
            // hace la variable además de por qué no se toca.
            if (v.edicion === 'motor') det.appendChild(parrafo('cfg-meta cfg-nota-motor', NOTA_MOTOR));
            det.appendChild(parrafo('cfg-meta', 'Default: ' + textoDefault(v)));
            if (v.recomendacion) det.appendChild(parrafo('cfg-meta', 'Recomendación: ' + v.recomendacion));
            det.appendChild(parrafo('cfg-meta', TEXTO_REINICIO[v.requiereReinicio] || ''));
            return det;
        }

        /**
         * Mini-lista «valor → qué hace» de una variable enum, o null si no aplica. Se recorren los
         * `enumValues` (no las claves de `enumDescripciones`) para que el orden coincida EXACTO con
         * el del desplegable: leer la explicación en un orden y elegir en otro obliga a buscar.
         */
        function listaEnum(v) {
            if (v.type !== 'enum' || !v.enumDescripciones) return null;
            var valores = v.enumValues || [];
            var lista = document.createElement('dl');
            lista.className = 'cfg-enum';
            var pintadas = 0;
            for (var i = 0; i < valores.length; i++) {
                var texto = v.enumDescripciones[valores[i]];
                if (!texto) continue;
                var dt = document.createElement('dt');
                dt.textContent = valores[i];
                var dd = document.createElement('dd');
                dd.textContent = texto;
                lista.appendChild(dt);
                lista.appendChild(dd);
                pintadas++;
            }
            return pintadas > 0 ? lista : null;
        }

        function parrafo(clase, texto) {
            var p = document.createElement('p');
            if (clase) p.className = clase;
            p.textContent = texto;
            return p;
        }

        /** Control de edición según el tipo (interruptor, lista, campo o solo lectura). */
        function construirControl(v) {
            var ocupada = !!enVuelo[v.key];

            // Secretos: se ve QUE están puestos, nunca su valor (llegan ya enmascarados del motor).
            if (v.sensible || v.type === 'secret') {
                var sec = document.createElement('span');
                sec.className = 'cfg-secreto';
                sec.textContent = v.valorActual ? v.valorActual : '(sin definir)';
                sec.title = 'Los secretos se editan a mano en el .env.';
                return sec;
            }

            // Nivel 'motor': se enseña el valor VIGENTE (ver qué gobierna el motor ahora mismo es
            // media razón de ser de esta vista) pero sin ningún control con el que fijarlo.
            if (v.edicion === 'motor') {
                var mot = document.createElement('span');
                mot.className = 'cfg-motor-valor';
                mot.textContent = '🔒 ' + (v.type === 'bool'
                    ? (v.activo ? 'activado' : 'desactivado')
                    : (v.valorActual === null || v.valorActual === '' ? '(sin definir)' : v.valorActual));
                mot.title = NOTA_MOTOR;
                return mot;
            }

            // Decisión de tres estados (sin decidir / sí / no): un interruptor de dos posiciones
            // enseñaba «apagado» tanto si la persona dijo que no como si nunca contestó.
            if (v.type === 'bool' && v.triestado) {
                var selTri = document.createElement('select');
                selTri.className = 'cfg-select';
                selTri.disabled = ocupada;
                selTri.setAttribute('aria-label', v.label || v.key);
                var opcionesTri = [['', v.triestado.sinDecidir], ['1', v.triestado.si], ['0', v.triestado.no]];
                for (var t = 0; t < opcionesTri.length; t++) {
                    var optTri = document.createElement('option');
                    optTri.value = opcionesTri[t][0];
                    optTri.textContent = opcionesTri[t][1];
                    selTri.appendChild(optTri);
                }
                selTri.value = v.valorTriestado || '';
                selTri.addEventListener('change', function () { guardar(v, selTri.value === '' ? null : selTri.value); });
                return selTri;
            }

            if (v.type === 'bool') {
                var etiqueta = document.createElement('label');
                etiqueta.className = 'cfg-switch';
                var chk = document.createElement('input');
                chk.type = 'checkbox';
                chk.checked = v.activo === true;
                chk.disabled = ocupada;
                chk.setAttribute('aria-label', v.label || v.key);
                chk.addEventListener('change', function () { guardar(v, chk.checked); });
                etiqueta.appendChild(chk);
                return etiqueta;
            }

            if (v.type === 'enum') {
                var sel = document.createElement('select');
                sel.className = 'cfg-select';
                sel.disabled = ocupada;
                sel.setAttribute('aria-label', v.label || v.key);
                var opciones = v.enumValues || [];
                for (var i = 0; i < opciones.length; i++) {
                    var opt = document.createElement('option');
                    opt.value = opciones[i];
                    opt.textContent = opciones[i];
                    // El texto de cada opción, también como title: en el desplegable abierto es
                    // donde de verdad hace falta saber qué implica elegirla.
                    if (v.enumDescripciones && v.enumDescripciones[opciones[i]]) {
                        opt.title = v.enumDescripciones[opciones[i]];
                    }
                    sel.appendChild(opt);
                }
                if (v.valorActual !== null && v.valorActual !== undefined) sel.value = v.valorActual;
                sel.addEventListener('change', function () { guardar(v, sel.value); });
                return sel;
            }

            // int / float / string / path: campo + botón. El botón (y no el `change` a secas)
            // evita guardar a medio teclear un número o una ruta.
            var caja = document.createElement('span');
            caja.className = 'cfg-campo';
            var inp = document.createElement('input');
            inp.type = 'text';
            inp.className = 'cfg-input';
            inp.value = (v.valorActual === null || v.valorActual === undefined) ? '' : v.valorActual;
            inp.placeholder = textoDefault(v);
            inp.disabled = ocupada;
            inp.setAttribute('aria-label', v.label || v.key);
            // Pista de rango para los numéricos. La validación de VERDAD la hace el servidor (es la
            // única que no se puede saltar); esto solo evita el viaje de ida y vuelta obvio.
            if ((v.type === 'int' || v.type === 'float')) {
                var limites = [];
                if (v.min !== null && v.min !== undefined) limites.push('mín. ' + v.min);
                if (v.max !== null && v.max !== undefined) limites.push('máx. ' + v.max);
                if (limites.length) inp.title = limites.join(' · ');
            }

            var btn = document.createElement('button');
            btn.type = 'button';
            btn.textContent = 'Aplicar';
            btn.disabled = ocupada;

            var aplicar = function () {
                var valor = valorAEnviar(inp.value);
                var aviso = validacionLigera(v, valor);
                if (aviso) { mostrarError(aviso); return; }
                guardar(v, valor);
            };
            btn.addEventListener('click', aplicar);
            inp.addEventListener('keydown', function (ev) {
                if (ev.key === 'Enter') { ev.preventDefault(); aplicar(); }
            });

            caja.appendChild(inp);
            caja.appendChild(btn);
            return caja;
        }

        /**
         * Comprobación LIGERA de cliente para los numéricos: ahorra el viaje al daemon cuando el
         * error es evidente. No sustituye a la del servidor —que es la única que nadie puede
         * saltarse— y por eso solo mira lo obvio: que sea un número y que respete min/max.
         *
         * @returns {?string} Mensaje si hay que parar, null si se puede enviar.
         */
        function validacionLigera(v, valor) {
            if (valor === null) return null; // retirar el ajuste siempre es válido
            if (v.type !== 'int' && v.type !== 'float') return null;
            var normalizado = valor.replace(',', '.');
            var n = Number(normalizado);
            if (normalizado === '' || isNaN(n)) return v.key + ' espera un número, no «' + valor + '».';
            if (v.type === 'int' && normalizado.indexOf('.') !== -1) return v.key + ' espera un número entero.';
            if (v.min !== null && v.min !== undefined && n < v.min) return v.key + ' no puede bajar de ' + v.min + '.';
            if (v.max !== null && v.max !== undefined && n > v.max) return v.key + ' no puede pasar de ' + v.max + '.';
            return null;
        }

        /** Aviso agregado: cuántos ajustes están escritos pero el daemon vivo aún no los ha leído. */
        function pintarAvisoReinicio() {
            var pendientes = estado.vars.filter(function (v) { return v.pendingRestart; });
            var caja = $('reinicio');
            if (pendientes.length === 0) {
                caja.hidden = true;
                caja.textContent = '';
                return;
            }
            var claves = pendientes.map(function (v) { return v.key; }).join(', ');
            caja.textContent = '';
            var texto = document.createElement('span');
            texto.textContent = '⚠ ' + pendientes.length
                + (pendientes.length === 1 ? ' ajuste guardado que el motor' : ' ajustes guardados que el motor')
                + ' todavía no ha leído (' + claves + ').';
            caja.appendChild(texto);

            var btn = document.createElement('button');
            btn.type = 'button';
            btn.textContent = 'Reiniciar el motor para aplicar';
            btn.addEventListener('click', function () {
                btn.disabled = true;
                btn.textContent = 'Reiniciando…';
                vscode.postMessage({ type: 'reiniciar' });
            });
            caja.appendChild(btn);
            caja.hidden = false;
        }

        // ── Guardado ────────────────────────────────────────────────────────────────

        /**
         * Pide al host que escriba un valor (o lo retire con null) y deja la fila ocupada hasta la
         * respuesta. El repintado lo dispara la fila FRESCA que devuelve el motor, que es la única
         * verdad: él relee el fichero y recalcula procedencia y pendiente de reinicio.
         */
        function guardar(v, valor) {
            limpiarError();
            enVuelo[v.key] = true;
            repintarFila(v);
            vscode.postMessage({ type: 'guardar', cambios: [{ key: v.key, value: valor }] });
        }

        /** Sustituye en el DOM la fila de una variable por otra recién construida con su estado. */
        function repintarFila(v) {
            var vieja = filas[v.key];
            if (!vieja || !vieja.parentNode) return;
            var nueva = construirFila(v);
            vieja.parentNode.replaceChild(nueva, vieja);
            filas[v.key] = nueva;
        }

        /** Mete en el modelo las filas frescas que devuelve el motor y repinta solo esas. */
        function aplicarFilas(lista) {
            for (var i = 0; i < lista.length; i++) {
                var fresca = lista[i];
                delete enVuelo[fresca.key];
                for (var j = 0; j < estado.vars.length; j++) {
                    if (estado.vars[j].key === fresca.key) { estado.vars[j] = fresca; break; }
                }
                repintarFila(fresca);
            }
            pintarAvisoReinicio();
        }

        /** Libera las filas que se quedaron ocupadas por un error y las devuelve a su estado previo. */
        function liberar(claves) {
            for (var i = 0; i < (claves || []).length; i++) {
                delete enVuelo[claves[i]];
                for (var j = 0; j < estado.vars.length; j++) {
                    if (estado.vars[j].key === claves[i]) { repintarFila(estado.vars[j]); break; }
                }
            }
        }

        // ── Cableado ────────────────────────────────────────────────────────────────

        $('busqueda').addEventListener('input', render);

        $('avanzadas').addEventListener('change', function (ev) {
            estado.avanzadas = ev.target.checked;
            // La elección se recuerda ENTRE SESIONES, y de eso se encarga el host (globalState de
            // la extensión): el almacén del webview muere con la pestaña.
            vscode.postMessage({ type: 'avanzadas', valor: estado.avanzadas });
            render();
        });

        window.addEventListener('message', function (ev) {
            var m = ev.data || {};
            if (m.type === 'datos') {
                estado.vars = Array.isArray(m.vars) ? m.vars : [];
                estado.grupos = Array.isArray(m.grupos) ? m.grupos : [];
                estado.envPath = m.envPath || '';
                estado.avanzadas = m.avanzadas === true;
                enVuelo = {};
                $('avanzadas').checked = estado.avanzadas;
                $('ruta').textContent = estado.envPath;
                if (m.error) mostrarError(m.error); else limpiarError();
                render();
            } else if (m.type === 'filas') {
                aplicarFilas(Array.isArray(m.vars) ? m.vars : []);
            } else if (m.type === 'error') {
                mostrarError(m.message || 'error desconocido');
                liberar(m.keys);
            }
        });

        // El host NO puede mandar los datos nada más fijar el HTML (el script aún no existe): se
        // los pedimos nosotros en cuanto estamos vivos.
        vscode.postMessage({ type: 'listo' });
    }

    // Doble vida a propósito: en Node (el smoke test) el módulo EXPORTA sus funciones puras y no
    // toca el DOM —que no existe—; dentro del webview no hay `module`, así que arranca la vista.
    if (typeof module !== 'undefined' && module.exports) {
        module.exports = { esEditable, textoDefault, filtrar, ordenGrupos, valorAEnviar, TEXTO_REINICIO };
        return;
    }
    global.arrancarEnvEditor = arrancar;
    arrancar();

})(typeof globalThis !== 'undefined' ? globalThis : this);
