/*
 * SUGO Engram — Panel local (lógica de UI).
 * ─────────────────────────────────────────────────────────────────────────────
 * Vanilla JS ESTRICTO: sin frameworks, sin CDN, SIN template literals/backticks
 * (estándar del proyecto). El contenido del corpus (trigger/lesson/evidence) se pinta
 * con textContent — NUNCA con innerHTML — para no interpretar HTML incrustado (anti-XSS)
 * y conservarlo verbatim.
 *
 * UI de PESTAÑAS (6 secciones, mostradas/ocultas por JS; enrutado por hash para que F5
 * conserve la pestaña; sin hash o con uno desconocido, #mapa):
 *   #mapa         → la vista del mapa de la extensión en un marco (/panel/mapa/). Lo suyo vive en
 *                   panel-mapa.js y mapa/anfitrion-web.js; aquí solo el alta de la pestaña y el
 *                   contrato window.EngramPanelApi que usa esa página.
 *   #sparks       → métricas + filtros (búsqueda/proyecto/topic/tipo/visibilidad) + tabla
 *                   con selección múltiple + botonera de colmena. Modelo en memoria: una
 *                   carga (GET /mcp/list_memories, PEREZOSA: la primera vez que se entra en la pestaña) y
 *                   los filtros re-renderizan sin red. Puede llegar con un Spark localizado desde el mapa.
 *   #pendientes   → por proyecto, con sus acciones y los cerrados (panel-pendientes.js).
 *   #preferencias → alta/edición/borrado de preferencias (endpoints /mcp/*_preference).
 *   #config       → TODAS las variables del `.env` con su estado real (GET /api/env), agrupadas
 *                   por dominio, editables in situ (PUT /api/env) y con su utilidad, default y
 *                   recomendación en un desplegable por fila. TRES NIVELES de edición: se ven
 *                   solo las 'libre' y el interruptor de la cabecera añade 'avanzada' (con aviso)
 *                   y 'motor' (solo lectura). El PUT lo rechaza igual con 403: el nivel se decide
 *                   en el servidor, aquí solo se pinta.
 *   #estado/<sub> → SUB-PESTAÑAS con hash compuesto (salud/daemon/colmena/entorno):
 *                   Salud (/mcp/health?verbose), Daemon (/api/daemon/status), Colmena
 *                   (/api/hive/status y la tarjeta de tráfico, panel-trafico.js), Entorno
 *                   (/api/doctor + /mcp/stats). Carga perezosa
 *                   por sub-pestaña al entrar + botón Refrescar (recarga solo la activa).
 */

'use strict';

// ── Estado en memoria (pestaña Sparks) ────────────────────────────────────────
var sparks = [];        // Sparks cargados (todos los tipos salvo preferencias, activos).
var expandedId = null;  // id del Spark con el detalle inline abierto (o null).
// Ids seleccionados (checkboxes de fila). PORQUÉ un Set en estado JS y no leer el DOM:
// render() reconstruye TODAS las filas en cada expand/filtro/acción, así que los checks
// del DOM se perderían (bug: expandir una fila borraba la selección). Persistir los ids
// aquí hace que la selección sobreviva al re-render; el DOM pasa a ser un reflejo del Set.
var seleccionados = new Set();
// Página vigente (1-based) de la tabla de Sparks y filas realmente pintadas en ella. La
// paginación es CLIENT-SIDE sobre el array YA FILTRADO (ver render): el fetch único ya trae
// todo el corpus a memoria. `filasVisibles` es la ventana en pantalla — la usan el check
// maestro y su sincronización, que gobiernan SOLO la página visible (no todo el filtrado).
var paginaActual = 1;
var filasVisibles = [];
// Carga perezosa del listado: sparksListos cuando ya llegó y cargaSparks mientras viaja.
var sparksListos = false;
var cargaSparks = null;
// Spark que el mapa pidió localizar (o null). Es ESTADO, no un filtro del DOM, para que valga igual
// si el listado aún no ha llegado cuando se pide: render() lo aplica al pintar.
var localizadoId = null;

// Etiquetas es_ES legibles para el `type` de cada Spark. Mapa con FALLBACK al valor crudo:
// un tipo nuevo que aún no esté aquí se muestra tal cual (no rompe la UI). 'prospective' es
// el valor real de BD de una acción pendiente; se alía 'pending' por robustez.
var ETIQUETAS_TIPO = {
    memory: 'memoria',
    handoff: 'handoff',
    prospective: 'pendiente',
    pending: 'pendiente',
    preference: 'preferencia',
};
function etiquetaTipo(t) {
    var k = t || 'memory';
    return ETIQUETAS_TIPO[k] || k;
}

// ── Utilidades DOM ─────────────────────────────────────────────────────────────
function $(id) { return document.getElementById(id); }

function mostrarError(msg) {
    var b = $('banner-error');
    if (!b) return; // el bloqueo ha vaciado la página: lo que falle después ya no tiene dónde salir
    b.textContent = 'Error: ' + msg;
    b.hidden = false;
}
function limpiarError() {
    var b = $('banner-error');
    b.hidden = true;
    b.textContent = '';
}

// Banner de ÉXITO efímero (confirmación de acciones). Auto-oculta a los 3s; un temporizador
// único evita que dos acciones seguidas dejen el banner colgado.
var _okTimer = null;
function mostrarOk(msg) {
    var b = $('banner-ok');
    b.textContent = msg;
    b.hidden = false;
    if (_okTimer) clearTimeout(_okTimer);
    _okTimer = setTimeout(function () { b.hidden = true; b.textContent = ''; _okTimer = null; }, 3000);
}

// ── Apertura y sesión ─────────────────────────────────────────────────────────
// `engram panel` y la extensión abren el panel con un vale de un solo uso y las carpetas de trabajo en
// el FRAGMENTO de la dirección (#vale=...), que el navegador no manda al servidor. Se recogen ANTES del
// enrutado por hash, que usa el mismo fragmento para las pestañas, y se borran de la barra ANTES de
// canjear el vale: ni uno ni otras deben quedar en el historial ni en un marcador.
/** El vale con el que se abrió ESTA carga, o null (recarga, o dirección abierta a mano). */
var valeDeApertura = recogerApertura();
/** La sesión con el demonio (panel-sesion.js, su dueño). */
var sesion = EngramPanelSesion.crear({
    ventana: window, almacen: almacenSesion, vale: valeDeApertura,
    // Se mira ahora: al armar el bloqueo, una apertura nueva reescribe la marca.
    anteriorVigente: EngramPanelBloqueo.actividadVigente(window, almacenSesion()) !== null
});

/** sessionStorage de esta pestaña, o null si el navegador lo bloquea (acceder ya puede lanzar). */
function almacenSesion() {
    try { return window.sessionStorage; } catch (e) { return null; }
}

/** Lee el fragmento de una apertura, guarda sus carpetas (panel-mapa.js, su dueño) y limpia la barra. */
function recogerApertura() {
    var f = EngramPanelMapa.leerFragmento(location.hash);
    if (f.vale === null) return null;
    history.replaceState(null, '', location.pathname + location.search);
    EngramPanelMapa.fijarCarpetas(almacenSesion(), f.carpetas);
    return f.vale || null;
}

/**
 * Bloqueo por inactividad (dueño del plazo y de la pantalla: panel-bloqueo.js; null si no hay sesión
 * que proteger).
 */
var bloqueo = null;

/** Olvida todo lo de esta pestaña: la sesión (que además se cierra), las carpetas y el marco del mapa. */
function olvidarSesion() {
    sesion.cerrar();
    EngramPanelMapa.olvidarCarpetas(almacenSesion());
}

/** fetch JSON a la API con la sesión del panel (ver panel-sesion.js, su dueño). */
function fetchJSON(url, opts) { return sesion.pedir(url, opts); }

/** YYYY-MM-DD a partir del ISO (los renders del proyecto muestran la fecha, no la hora). */
function fecha(iso) { return (iso || '').slice(0, 10); }

// ══════════════════════════════════════════════════════════════════════════════
// Enrutado por pestañas (hash → sección visible)
// ══════════════════════════════════════════════════════════════════════════════
// 'mapa' va la primera y es la de por defecto (decisión de producto: al abrir el panel se ve el mapa).
var PESTANAS = ['mapa', 'sparks', 'pendientes', 'preferencias', 'config', 'estado'];
// Sub-pestañas de Estado (hash compuesto #estado/<sub>). El orden = el de la sub-nav del HTML.
var SUBESTADOS = ['salud', 'daemon', 'colmena', 'entorno'];

/**
 * Parte el hash en {tab, sub}. Formato: #tab o #tab/sub. tab cae a 'mapa' si falta o es
 * desconocido; `sub` se devuelve crudo (lo valida subEstadoActual con su propio default).
 */
function parseHash() {
    var h = (location.hash || '').replace(/^#/, '');
    var partes = h.split('/');
    var tab = PESTANAS.indexOf(partes[0]) !== -1 ? partes[0] : 'mapa';
    return { tab: tab, sub: partes[1] || '' };
}

/** Pestaña principal derivada del hash actual. */
function pestanaActual() { return parseHash().tab; }

/** Sub-pestaña de Estado; cae a 'salud' si falta o es desconocida (#estado a secas → salud). */
function subEstadoActual() {
    var s = parseHash().sub;
    return SUBESTADOS.indexOf(s) !== -1 ? s : 'salud';
}

/**
 * Muestra una pestaña principal (oculta el resto) y marca su enlace activo. Carga PEREZOSA:
 * Mapa crea su marco la primera vez (y lo conserva); Sparks pide el listado la primera vez que se
 * entra (arrancar en el mapa no paga un listado que quizá no se mire); Preferencias pide sus datos
 * al entrar; Estado delega en mostrarSubEstado, que solo carga la SUB-pestaña activa (no las cuatro).
 */
function mostrarPestana(nombre) {
    for (var i = 0; i < PESTANAS.length; i++) {
        var p = PESTANAS[i];
        $('tab-' + p).hidden = (p !== nombre);
        var enlace = $('pestana-' + p);
        if (p === nombre) enlace.classList.add('activa');
        else enlace.classList.remove('activa');
    }
    if (nombre === 'mapa') EngramPanelMapa.asegurarMarco($('mapa-contenedor'), document);
    else if (nombre === 'sparks') mostrarSparks();
    else if (nombre === 'pendientes') EngramPanelPendientes.abrir();
    else if (nombre === 'preferencias') cargarPreferencias();
    else if (nombre === 'config') cargarConfig();
    else if (nombre === 'estado') mostrarSubEstado(subEstadoActual());
}

/**
 * Muestra una sub-pestaña de Estado (oculta el resto), marca su enlace activo y CARGA sus
 * datos. Perezosa por sub-pestaña: cada una pide su endpoint al entrar. Cada loader es
 * tolerante a fallos (pinta su propio mensaje) para no romper el resto de la pestaña.
 */
function mostrarSubEstado(sub) {
    for (var i = 0; i < SUBESTADOS.length; i++) {
        var s = SUBESTADOS[i];
        $('subtab-' + s).hidden = (s !== sub);
        var enlace = $('subpestana-' + s);
        if (s === sub) enlace.classList.add('activa');
        else enlace.classList.remove('activa');
    }
    cargarSubEstado(sub);
}

/** Despacha la carga de la sub-pestaña activa (usado al entrar y por «Refrescar»). */
function cargarSubEstado(sub) {
    if (sub === 'salud') cargarSalud();
    else if (sub === 'daemon') cargarDaemon();
    else if (sub === 'colmena') cargarColmena();
    else if (sub === 'entorno') cargarEntorno();
}

/**
 * Un fragmento con vale es otra apertura en esta misma pestaña, y cambiar el fragmento no recarga la
 * página: se recarga para empezar de cero. Es además la única salida de un panel bloqueado, cuyo
 * contenido ya no existe; cualquier otro cambio se ignora entonces.
 */
function onHashChange() {
    if (EngramPanelMapa.leerFragmento(location.hash).vale !== null) location.reload();
    else if (!(bloqueo && bloqueo.bloqueado())) mostrarPestana(pestanaActual());
}

// ══════════════════════════════════════════════════════════════════════════════
// Cabecera: chip de colmena (visible en todas las pestañas)
// ══════════════════════════════════════════════════════════════════════════════
function cargarEstadoColmena() {
    return fetchJSON('/api/hive/status').then(function (st) {
        pintarChipColmena(st);
    }).catch(function (e) {
        // El estado de la colmena es informativo: si falla, el chip queda neutro pero
        // el panel sigue funcionando (el listado no depende de la colmena).
        var chip = $('chip-colmena');
        chip.textContent = 'colmena: no disponible';
        chip.className = 'chip chip-neutro';
        void e;
    });
}

function pintarChipColmena(st) {
    var chip = $('chip-colmena');
    if (!st || !st.hive_enabled) {
        chip.textContent = 'colmena OFF';
        chip.className = 'chip chip-off';
        chip.title = 'La colmena está desactivada (ENGRAM_HIVE != 1).';
        return;
    }
    if (st.identity && st.identity.node_id) {
        var corto = String(st.identity.node_id).slice(0, 8);
        var texto = '🐝 conectada · ' + corto;
        if (st.panel_url) texto += ' · ' + st.panel_url;
        chip.textContent = texto;
        chip.className = 'chip chip-ok';
        chip.title = 'Nodo dado de alta (node_id ' + st.identity.node_id + ').';
    } else {
        chip.textContent = '⚪ sin alta';
        chip.className = 'chip chip-neutro';
        chip.title = 'La colmena está activada pero este nodo no está dado de alta (hive join).';
    }
}

// ══════════════════════════════════════════════════════════════════════════════
// Pestaña SPARKS
// ══════════════════════════════════════════════════════════════════════════════
/**
 * Entrada de la pestaña Sparks: la primera vez pide el listado; las siguientes solo repinta (el
 * listado ya está en memoria y repintar aplica un Spark localizado desde el mapa). Un fallo se
 * muestra y se olvida el intento, de modo que volver a entrar en la pestaña reintenta.
 */
function mostrarSparks() {
    if (sparksListos) { render(); return; }
    if (cargaSparks) return; // ya en vuelo: render() lo pinta al terminar.
    cargaSparks = cargarSparks().then(function () {
        sparksListos = true;
    }).catch(function (e) {
        mostrarError('No se pudo cargar el corpus: ' + e.message);
    }).then(function () {
        cargaSparks = null;
    });
}

function cargarSparks() {
    // Una sola llamada: es local, no hay coste de red. SIN filtro `type` ⇒ el server
    // devuelve TODOS los tipos; aquí se EXCLUYEN las preferencias (tienen su propia
    // pestaña y jamás se mezclan ni se comparten). verbose=true trae lesson+evidence
    // para el detalle inline. Los tipos restantes (memory/handoff/prospective/…) alimentan
    // el filtro por tipo, que se puebla con los realmente presentes (como proyecto/topic).
    return fetchJSON('/mcp/list_memories?limit=100000&verbose=true').then(function (data) {
        var todos = (data && Array.isArray(data.memories)) ? data.memories : [];
        sparks = todos.filter(function (s) { return (s.type || 'memory') !== 'preference'; });
        // Orden importa por la CASCADA proyecto→topics: primero se puebla el select de
        // proyecto (su valor gobierna qué topics ofrece el segundo), luego los topics.
        poblarProyectos();
        poblarTopics();
        poblarTipos();
        render();
    });
}

// ── Filtros ──────────────────────────────────────────────────────────────────

// Valor centinela de la opción «(sin proyecto)»: distinto de '' (que significa
// «Todos») para poder filtrar explícitamente los Sparks con project_scope null.
var PROYECTO_NULL = '\u0000sin-proyecto';

/**
 * Puebla el select de proyectos con los project_scope presentes en el corpus.
 * PORQUÉ automático (no lista fija): la procedencia se estampa al capturar (v2a),
 * así que el conjunto de proyectos emerge del uso — el panel lo refleja tal cual.
 */
function poblarProyectos() {
    var sel = $('filtro-proyecto');
    var previo = sel.value;
    sel.textContent = '';
    var todos = document.createElement('option');
    todos.value = '';
    todos.textContent = 'Todos los proyectos';
    sel.appendChild(todos);

    var vistos = {};
    var lista = [];
    var hayNull = false;
    for (var i = 0; i < sparks.length; i++) {
        var p = sparks[i].project_scope;
        if (p) {
            if (!vistos[p]) { vistos[p] = true; lista.push(p); }
        } else {
            hayNull = true;
        }
    }
    lista.sort();
    for (var j = 0; j < lista.length; j++) {
        var opt = document.createElement('option');
        opt.value = lista[j];
        opt.textContent = lista[j];
        sel.appendChild(opt);
    }
    // La opción «(sin proyecto)» solo aparece si hay Sparks sin procedencia.
    if (hayNull) {
        var optNull = document.createElement('option');
        optNull.value = PROYECTO_NULL;
        optNull.textContent = '(sin proyecto)';
        sel.appendChild(optNull);
    }
    if (previo) sel.value = previo;
}
/**
 * Sparks que pertenecen al proyecto actualmente seleccionado (o TODOS si «Todos
 * los proyectos»). Es la BASE de la cascada proyecto→topics: el select de topic
 * solo debe ofrecer los topics presentes en este subconjunto, no en todo el corpus.
 */
function sparksDelProyecto() {
    var proyecto = $('filtro-proyecto').value;
    if (!proyecto) return sparks; // «Todos los proyectos».
    return sparks.filter(function (s) {
        if (proyecto === PROYECTO_NULL) return !s.project_scope; // «(sin proyecto)».
        return s.project_scope === proyecto;
    });
}

/**
 * Puebla el select de topics con los topics del proyecto seleccionado (cascada).
 * Se re-invoca al cambiar de proyecto: si el topic elegido ya no existe en la nueva
 * población, cae a «Todos los topics» (un filtro que no casaría con nada confunde).
 */
function poblarTopics() {
    var sel = $('filtro-topic');
    var previo = sel.value;
    // Reset (dejando la opción "todos").
    sel.textContent = '';
    var todos = document.createElement('option');
    todos.value = '';
    todos.textContent = 'Todos los topics';
    sel.appendChild(todos);

    var base = sparksDelProyecto();
    var vistos = {};
    var lista = [];
    for (var i = 0; i < base.length; i++) {
        var t = base[i].topic;
        if (t && !vistos[t]) { vistos[t] = true; lista.push(t); }
    }
    lista.sort();
    for (var j = 0; j < lista.length; j++) {
        var opt = document.createElement('option');
        opt.value = lista[j];
        opt.textContent = lista[j];
        sel.appendChild(opt);
    }
    // Conserva la selección previa SOLO si sigue existiendo en la nueva población;
    // si no, resetea a «Todos los topics» (cascada proyecto→topics).
    sel.value = (previo && vistos[previo]) ? previo : '';
}

/**
 * Puebla el select de TIPO con los tipos presentes en el corpus cargado (memory/handoff/
 * prospective/…). Es GLOBAL (no cascada con proyecto): el conjunto de tipos es pequeño y
 * estable, y cascadearlo confundiría más que ayudaría. Etiquetas es_ES legibles; el value
 * es el tipo crudo (con el que filtra). Conserva la selección previa si sigue existiendo.
 */
function poblarTipos() {
    var sel = $('filtro-tipo');
    var previo = sel.value;
    sel.textContent = '';
    var todos = document.createElement('option');
    todos.value = '';
    todos.textContent = 'Todos los tipos';
    sel.appendChild(todos);

    var vistos = {};
    var lista = [];
    for (var i = 0; i < sparks.length; i++) {
        var t = sparks[i].type || 'memory';
        if (!vistos[t]) { vistos[t] = true; lista.push(t); }
    }
    lista.sort();
    for (var j = 0; j < lista.length; j++) {
        var opt = document.createElement('option');
        opt.value = lista[j];
        opt.textContent = etiquetaTipo(lista[j]);
        sel.appendChild(opt);
    }
    sel.value = (previo && vistos[previo]) ? previo : '';
}

/** Sparks que pasan los filtros actuales (búsqueda + proyecto + topic + tipo + visibilidad). */
function filtrados() {
    // Localizado desde el mapa: solo ese Spark (el resto de filtros no pueden esconderlo).
    if (localizadoId !== null) {
        return sparks.filter(function (s) { return s.id === localizadoId; });
    }
    var q = $('busqueda').value.trim().toLowerCase();
    var proyecto = $('filtro-proyecto').value;
    var topic = $('filtro-topic').value;
    var tipo = $('filtro-tipo').value;
    var vis = $('filtro-visibilidad').value;

    return sparks.filter(function (s) {
        if (proyecto === PROYECTO_NULL) {
            if (s.project_scope) return false; // «(sin proyecto)» = solo los null.
        } else if (proyecto && s.project_scope !== proyecto) {
            return false;
        }
        if (topic && s.topic !== topic) return false;
        if (tipo && (s.type || 'memory') !== tipo) return false;
        if (vis && (s.visibility || 'private') !== vis) return false;
        if (q) {
            var enTrigger = (s.trigger || '').toLowerCase().indexOf(q) !== -1;
            var enTopic = (s.topic || '').toLowerCase().indexOf(q) !== -1;
            var enId = String(s.id).indexOf(q) !== -1;
            if (!enTrigger && !enTopic && !enId) return false;
        }
        return true;
    });
}

// ── Render (pestaña Sparks) ─────────────────────────────────────────────────────

/** Resetea a la página 1 y repinta. Lo usan los cambios de filtro/búsqueda (el conjunto
 *  filtrado cambia, así que la página vigente deja de tener sentido). */
function paginarYRender() {
    // Tocar un filtro o la búsqueda es pedir otra cosa: se suelta el Spark localizado.
    localizadoId = null;
    paginaActual = 1;
    render();
}

function render() {
    renderMetricas();
    pintarLocalizado();
    var cuerpo = $('cuerpo-listado');
    cuerpo.textContent = '';

    var lista = filtrados();
    $('vacio').hidden = lista.length !== 0;
    $('pie-conteo').textContent = lista.length + ' de ' + sparks.length + ' Sparks';

    // Paginación CLIENT-SIDE sobre el array YA FILTRADO: se pinta solo la ventana de la página
    // vigente (PAGE_SIZE filas), no las cientos/miles del corpus. El fetch único se queda como
    // está a propósito — los filtros ricos son client-side y el payload actual es asumible;
    // PAGINAR EN SERVIDOR (list_memories ya acepta limit+offset) cuando la escala del corpus lo
    // exija, no ahora (evidencia, no profilaxis). paginar() clampa la página si un filtro encogió
    // la lista, así que `paginaActual` se reajusta a la página REAL devuelta.
    var pag = EngramPaginacion.paginar(lista, paginaActual, EngramPaginacion.PAGE_SIZE);
    paginaActual = pag.pagina;
    filasVisibles = pag.filas;

    for (var i = 0; i < filasVisibles.length; i++) {
        cuerpo.appendChild(construirFila(filasVisibles[i]));
    }
    renderPaginacion(pag);
    // La selección por fila SÍ persiste entre re-renders y entre páginas (Set `seleccionados`);
    // el check maestro se reevalúa a partir de ella (marcado solo si toda la PÁGINA visible lo está).
    sincronizarCheckMaestro();
}

/**
 * Aviso del Spark localizado desde el mapa, con el enlace para volver. Si el número no está en el
 * listado (es una preferencia, o se retiró desde que se pintó el mapa) lo dice: dejar una tabla
 * vacía sin explicación parecería un fallo.
 */
function pintarLocalizado() {
    var aviso = $('sparks-localizado');
    aviso.hidden = localizadoId === null;
    if (localizadoId === null) return;
    var presente = sparks.some(function (s) { return s.id === localizadoId; });
    $('sparks-localizado-texto').textContent = presente
        ? 'Spark ' + localizadoId + ' localizado desde el mapa.'
        : 'El Spark ' + localizadoId + ' no está en el listado (puede ser una preferencia o haberse retirado).';
}

/**
 * Contrato con la página del mapa (misma procedencia, ver panel-mapa.js): lo único de panel.js que
 * el anfitrión web de esa página usa. Así la sesión, su olvido ante un 401 y el enrutado siguen
 * teniendo UN dueño y la página del mapa no lee sessionStorage por su cuenta.
 */
window.EngramPanelApi = {
    /** fetch JSON con la sesión del panel (rechaza con cómo volver a abrirlo si no hay). */
    fetchJSON: fetchJSON,
    /** Carpetas de trabajo con las que se abrió el panel (vacío si se abrió a mano). */
    carpetas: function () { return EngramPanelMapa.carpetas(almacenSesion()); },
    /** Lleva a la pestaña Sparks con ese número localizado y su detalle abierto. */
    abrirSpark: abrirSpark,
    /**
     * Engancha al bloqueo por inactividad la ventana de la página del mapa: los eventos de dentro
     * de un marco no suben a la página, así que el marco avisa por aquí de que hay un usuario.
     */
    vigilarActividad: function (ventana) { if (bloqueo) bloqueo.vigilar(ventana); }
};

/**
 * Lleva a Sparks con ese id localizado. Cambia de pestaña por el hash (el botón Atrás vuelve al mapa)
 * y, si ya se está en Sparks, repinta directamente porque el hash no cambia y no habría evento.
 * @param {number} id Id del Spark que pulsó el usuario en el mapa.
 */
function abrirSpark(id) {
    localizadoId = id;
    expandedId = id;
    paginaActual = 1;
    if (pestanaActual() === 'sparks') mostrarPestana('sparks');
    else location.hash = '#sparks';
}

/**
 * Pinta la barra de paginación (◀ Anteriores · pág X/Y (N resultados) · Siguientes ▶). Se
 * oculta cuando todo cabe en una sola página (nada que navegar); los botones se deshabilitan
 * en los extremos.
 */
function renderPaginacion(pag) {
    // Dos barras gemelas (superior + inferior): se actualizan TODAS por clase para que el
    // estado no pueda divergir entre ellas. (El bug del estreno fue justo un $ por id contra
    // un nodo que solo tenía clase → null; gobernar por clase elimina esa familia de fallo.)
    var texto = 'pág ' + pag.pagina + '/' + pag.totalPaginas + ' (' + pag.total + ' resultados)';
    document.querySelectorAll('.paginacion').forEach(function (nav) {
        nav.hidden = pag.totalPaginas <= 1;
    });
    document.querySelectorAll('.pag-info').forEach(function (el) { el.textContent = texto; });
    document.querySelectorAll('.pag-anterior').forEach(function (b) { b.disabled = pag.pagina <= 1; });
    document.querySelectorAll('.pag-siguiente').forEach(function (b) { b.disabled = pag.pagina >= pag.totalPaginas; });
}

/**
 * Reevalúa el check maestro: marcado solo si TODA la PÁGINA visible está seleccionada. El
 * maestro gobierna la página en pantalla, no todo el filtrado (ver el handler en cablear).
 */
function sincronizarCheckMaestro() {
    var marcados = 0;
    for (var i = 0; i < filasVisibles.length; i++) {
        if (seleccionados.has(filasVisibles[i].id)) marcados++;
    }
    $('check-maestro').checked = filasVisibles.length > 0 && marcados === filasVisibles.length;
}

function renderMetricas() {
    var total = sparks.length;
    var team = 0;
    for (var i = 0; i < sparks.length; i++) {
        if ((sparks[i].visibility || 'private') === 'team') team++;
    }
    $('m-total').textContent = String(total);
    $('m-team').textContent = String(team);
    $('m-private').textContent = String(total - team);
}

function construirFila(s) {
    var fila = document.createElement('div');
    fila.className = 'fila fila-spark';
    fila.setAttribute('data-id', String(s.id));

    // Checkbox de selección.
    var celdaCheck = document.createElement('span');
    celdaCheck.className = 'col-check';
    var chk = document.createElement('input');
    chk.type = 'checkbox';
    chk.className = 'check-fila';
    chk.setAttribute('data-id', String(s.id));
    chk.checked = seleccionados.has(s.id); // Restaura el estado desde el Set tras un re-render.
    celdaCheck.appendChild(chk);

    // id.
    var celdaId = document.createElement('span');
    celdaId.className = 'col-id';
    celdaId.textContent = String(s.id);

    // Badge de visibilidad.
    var celdaVis = document.createElement('span');
    celdaVis.className = 'col-vis';
    var compartido = (s.visibility || 'private') === 'team';
    var badge = document.createElement('span');
    badge.className = 'badge-vis';
    badge.textContent = compartido ? '🐝' : '🔒';
    badge.title = compartido ? 'Compartido con la colmena (team)' : 'Privado';
    celdaVis.appendChild(badge);

    // Trigger (truncado por CSS; title con el texto completo). Cuando el tipo ≠ memory,
    // se antepone un badge de tipo para distinguir handoff/pendiente de un vistazo. Se
    // compone con nodos (badge + nodo de texto + span de texto), NUNCA con innerHTML.
    var celdaTrigger = document.createElement('span');
    celdaTrigger.className = 'col-trigger';
    var tipo = s.type || 'memory';
    if (tipo !== 'memory') {
        var badgeTipo = document.createElement('span');
        badgeTipo.className = 'badge-tipo badge-tipo-' + tipo;
        badgeTipo.textContent = etiquetaTipo(tipo);
        badgeTipo.title = 'Tipo: ' + etiquetaTipo(tipo);
        celdaTrigger.appendChild(badgeTipo);
        celdaTrigger.appendChild(document.createTextNode(' '));
    }
    var textoTrigger = document.createElement('span');
    textoTrigger.className = 'trigger-texto';
    textoTrigger.textContent = s.trigger || '';
    celdaTrigger.appendChild(textoTrigger);
    celdaTrigger.title = s.trigger || '';

    // Topic.
    var celdaTopic = document.createElement('span');
    celdaTopic.className = 'col-topic';
    celdaTopic.textContent = s.topic || '';
    celdaTopic.title = s.topic || '';

    // Proyecto (chip discreto; vacío si el Spark no tiene procedencia).
    var celdaProyecto = document.createElement('span');
    celdaProyecto.className = 'col-proyecto';
    if (s.project_scope) {
        var chipP = document.createElement('span');
        chipP.className = 'chip-proyecto';
        chipP.textContent = s.project_scope;
        chipP.title = s.project_scope;
        celdaProyecto.appendChild(chipP);
    }

    // Fecha.
    var celdaFecha = document.createElement('span');
    celdaFecha.className = 'col-fecha';
    celdaFecha.textContent = fecha(s.created_at_iso);

    fila.appendChild(celdaCheck);
    fila.appendChild(celdaId);
    fila.appendChild(celdaVis);
    fila.appendChild(celdaTrigger);
    fila.appendChild(celdaTopic);
    fila.appendChild(celdaProyecto);
    fila.appendChild(celdaFecha);

    // Click en la fila (no en el checkbox) → expande/colapsa el detalle inline.
    fila.addEventListener('click', function (ev) {
        if (ev.target === chk) return; // el checkbox gestiona su propio toggle.
        expandedId = (expandedId === s.id) ? null : s.id;
        render();
    });
    // Evita que un click en el checkbox burbujee al listener de la fila.
    chk.addEventListener('click', function (ev) { ev.stopPropagation(); });
    // Toggle del checkbox → sincroniza el Set (fuente de verdad de la selección).
    chk.addEventListener('change', function () {
        if (chk.checked) seleccionados.add(s.id);
        else seleccionados.delete(s.id);
        sincronizarCheckMaestro(); // Reeval sin re-render completo (barato, no pierde foco).
    });

    if (expandedId === s.id) fila.appendChild(construirDetalle(s));
    return fila;
}

function construirDetalle(s) {
    var det = document.createElement('div');
    det.className = 'detalle';

    det.appendChild(bloqueDetalle('Lección', s.lesson || '(sin lesson)'));
    det.appendChild(bloqueDetalle('Evidencia', s.evidence || '(sin evidence)'));
    // `sector` RETIRADO del detalle (v3.18.0): etiqueta sin gobierno; no se pinta.
    return det;
}

function bloqueDetalle(etiqueta, texto) {
    var b = document.createElement('div');
    b.className = 'detalle-bloque';
    var e = document.createElement('span');
    e.className = 'detalle-etiqueta';
    e.textContent = etiqueta + ':';
    var t = document.createElement('span');
    t.className = 'detalle-texto';
    t.textContent = texto;
    b.appendChild(e);
    b.appendChild(t);
    return b;
}

// ── Selección y acciones de colmena (pestaña Sparks) ─────────────────────────────
function idsSeleccionados() {
    // Acciones sobre la INTERSECCIÓN selección ∩ FILTRADOS: compartir es una acción de
    // privacidad, así que nunca debe operar a ciegas sobre Sparks seleccionados que un
    // filtro dejó fuera de vista (seleccionaste en el proyecto A, cambiaste al B y le das
    // a «compartir» → NO se comparte lo de A que no ves). Los seleccionados-ocultos siguen
    // en el Set (no se pierden), solo no se actúan hasta volver a hacerlos visibles.
    // OJO: «filtrados» abarca TODAS las páginas (filtrados() no está paginado), así que la
    // acción sí opera sobre lo seleccionado en páginas no visibles del mismo filtro — solo
    // la PAGINACIÓN oculta filas, no las saca del conjunto sobre el que se actúa.
    var visibles = {};
    var lista = filtrados();
    for (var i = 0; i < lista.length; i++) visibles[lista[i].id] = true;
    return Array.from(seleccionados).filter(function (id) { return visibles[id]; });
}

/** POST a /mcp/share o /mcp/unshare y muta el modelo local en éxito. */
function cambiarVisibilidad(ids, visibility) {
    if (ids.length === 0) return;
    limpiarError();
    var ruta = visibility === 'team' ? '/mcp/share' : '/mcp/unshare';
    fetchJSON(ruta, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ ids: ids }),
    }).then(function (resp) {
        // Mutación local: refleja el cambio sin recargar todo el corpus.
        var set = {};
        for (var i = 0; i < ids.length; i++) set[ids[i]] = true;
        for (var j = 0; j < sparks.length; j++) {
            if (set[sparks[j].id]) sparks[j].visibility = visibility;
        }
        // La acción CONSUME la selección: limpia los ids tratados para no dejar checks
        // colgando marcados sobre Sparks ya compartidos/retirados tras el re-render.
        for (var k = 0; k < ids.length; k++) seleccionados.delete(ids[k]);
        render();
        // Confirmación visible (usa el conteo REAL del servidor si viene; si no, los ids).
        var n = (resp && typeof resp.changes === 'number') ? resp.changes : ids.length;
        mostrarOk(visibility === 'team'
            ? (n + ' Spark(s) compartidos con la colmena.')
            : (n + ' Spark(s) retirados (privados de nuevo).'));
    }).catch(function (e) {
        mostrarError(e.message);
    });
}

// ══════════════════════════════════════════════════════════════════════════════
// Pestaña PREFERENCIAS
// ══════════════════════════════════════════════════════════════════════════════
var preferencias = [];        // Preferencias cargadas (type='preference').
var prefCapas = [];           // Capas en el orden del demonio, como { nombre, cuando, ficheros }.
// Lo que el usuario abrió o cerró, por nombre de capa: cada pintado reconstruye los bloques.
var capasAbiertas = new Map();
var prefEditandoId = null;    // id de la preferencia en edición inline (o null).

function cargarPreferencias() {
    return fetchJSON('/mcp/get_preferences').then(function (data) {
        preferencias = (data && Array.isArray(data.preferences)) ? data.preferences : [];
        prefCapas = (data && Array.isArray(data.capas)) ? data.capas : [];
        renderPreferencias();
    }).catch(function (e) {
        mostrarError('No se pudieron cargar las preferencias: ' + e.message);
    });
}

function renderPreferencias() {
    var n = preferencias.length;
    $('pref-contador').textContent = n + (n === 1 ? ' preferencia' : ' preferencias');
    var cont = $('pref-listado');
    cont.textContent = '';
    $('pref-vacio').hidden = n !== 0;
    EngramPanelCapas.agruparPorCapa(preferencias, prefCapas).forEach(function (grupo) {
        cont.appendChild(construirBloqueCapa(grupo));
    });
}

/** Bloque plegable de una capa: cabecera, su freno si lo tiene y sus tarjetas. */
function construirBloqueCapa(grupo) {
    var bloque = document.createElement('details');
    bloque.className = 'pref-capa';
    var guardado = capasAbiertas.get(grupo.nombre);
    bloque.open = guardado === undefined ? EngramPanelCapas.abiertaDeEntrada(grupo) : guardado;
    bloque.addEventListener('toggle', function () { capasAbiertas.set(grupo.nombre, bloque.open); });

    var cabecera = document.createElement('summary');
    cabecera.className = 'pref-capa-cabecera';
    var nombre = document.createElement('span');
    nombre.className = 'pref-capa-nombre';
    nombre.textContent = EngramPanelCapas.titulo(grupo);
    var resumen = document.createElement('span');
    resumen.className = 'pref-nota';
    resumen.textContent = ' · ' + EngramPanelCapas.resumen(grupo);
    cabecera.appendChild(nombre);
    cabecera.appendChild(resumen);
    bloque.appendChild(cabecera);

    var avisoFreno = EngramPanelCapas.freno(grupo);
    if (avisoFreno) {
        var freno = document.createElement('p');
        freno.className = 'pref-capa-freno pref-nota';
        freno.textContent = avisoFreno;
        bloque.appendChild(freno);
    }

    var cuerpo = document.createElement('div');
    cuerpo.className = 'pref-capa-cuerpo';
    grupo.preferencias.forEach(function (p) {
        // La tarjeta en edición se sustituye por su formulario inline (mismo id).
        cuerpo.appendChild(prefEditandoId === p.id
            ? construirTarjetaPrefEdicion(p)
            : construirTarjetaPref(p));
    });
    bloque.appendChild(cuerpo);
    return bloque;
}

function construirTarjetaPref(p) {
    var card = document.createElement('div');
    card.className = 'pref-card';

    var trig = document.createElement('div');
    trig.className = 'pref-trigger';
    trig.textContent = p.trigger || '';

    var les = document.createElement('div');
    les.className = 'pref-lesson';
    les.textContent = p.lesson || '';

    var meta = document.createElement('div');
    meta.className = 'pref-meta';
    var fechaTxt = fecha(p.created_at_iso);
    if (fechaTxt) {
        var f = document.createElement('span');
        f.className = 'pref-fecha';
        f.textContent = fechaTxt;
        meta.appendChild(f);
    }
    var idSpan = document.createElement('span');
    idSpan.className = 'pref-id';
    idSpan.textContent = '#' + p.id;
    meta.appendChild(idSpan);

    var acciones = document.createElement('div');
    acciones.className = 'pref-acciones';
    var btnEd = document.createElement('button');
    btnEd.type = 'button';
    btnEd.className = 'boton boton-sutil';
    btnEd.textContent = 'Editar';
    btnEd.addEventListener('click', function () {
        prefEditandoId = p.id;
        renderPreferencias();
    });
    var btnDel = document.createElement('button');
    btnDel.type = 'button';
    btnDel.className = 'boton boton-peligro';
    btnDel.textContent = 'Borrar';
    btnDel.addEventListener('click', function () { borrarPreferencia(p); });
    acciones.appendChild(btnEd);
    acciones.appendChild(btnDel);

    card.appendChild(trig);
    card.appendChild(les);
    card.appendChild(meta);
    card.appendChild(acciones);
    return card;
}

/** La misma tarjeta transformada en formulario inline (textarea de trigger + lesson). */
function construirTarjetaPrefEdicion(p) {
    var card = document.createElement('div');
    card.className = 'pref-card pref-card-edicion';

    var etTrig = document.createElement('label');
    etTrig.className = 'pref-etiqueta';
    etTrig.textContent = 'Disparador';
    var taTrig = document.createElement('textarea');
    taTrig.className = 'control pref-textarea';
    taTrig.rows = 2;
    taTrig.value = p.trigger || '';

    var etLes = document.createElement('label');
    etLes.className = 'pref-etiqueta';
    etLes.textContent = 'Regla';
    var taLes = document.createElement('textarea');
    taLes.className = 'control pref-textarea';
    taLes.rows = 3;
    taLes.value = p.lesson || '';

    var acciones = document.createElement('div');
    acciones.className = 'pref-acciones';
    var btnGuardar = document.createElement('button');
    btnGuardar.type = 'button';
    btnGuardar.className = 'boton boton-team';
    btnGuardar.textContent = 'Guardar';
    btnGuardar.addEventListener('click', function () {
        guardarEdicionPreferencia(p, taTrig.value, taLes.value);
    });
    var btnCancelar = document.createElement('button');
    btnCancelar.type = 'button';
    btnCancelar.className = 'boton';
    btnCancelar.textContent = 'Cancelar';
    btnCancelar.addEventListener('click', function () {
        prefEditandoId = null;
        renderPreferencias();
    });
    acciones.appendChild(btnGuardar);
    acciones.appendChild(btnCancelar);

    card.appendChild(etTrig);
    card.appendChild(taTrig);
    card.appendChild(etLes);
    card.appendChild(taLes);
    card.appendChild(acciones);
    return card;
}

function crearPreferencia(trigger, lesson) {
    limpiarError();
    return fetchJSON('/mcp/set_preference', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ trigger: trigger, lesson: lesson }),
    }).then(function (resp) {
        $('pref-nuevo-trigger').value = '';
        $('pref-nuevo-lesson').value = '';
        // created=false = upsert idempotente (misma preferencia): no es error, se avisa distinto.
        mostrarOk(resp && resp.created === false ? 'Ya existía esa preferencia (actualizada).' : 'Preferencia creada.');
        return cargarPreferencias(); // Re-render con la lista fresca del server (fuente de verdad).
    }).catch(function (e) { mostrarError(e.message); });
}

function guardarEdicionPreferencia(p, trigger, lesson) {
    var t = (trigger || '').trim();
    var l = (lesson || '').trim();
    if (!t || !l) { mostrarError('El disparador y la regla no pueden quedar vacíos.'); return; }
    limpiarError();
    // Se envían AMBOS campos: el server (Preferences.edit) aplica solo lo realmente distinto.
    return fetchJSON('/mcp/edit_preference', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ id: p.id, trigger: t, lesson: l }),
    }).then(function () {
        prefEditandoId = null;
        mostrarOk('Preferencia actualizada.');
        return cargarPreferencias();
    }).catch(function (e) { mostrarError(e.message); });
}

function borrarPreferencia(p) {
    // Borrado FÍSICO e irreversible: confirmación explícita antes de tocar el server.
    var ok = window.confirm('¿Borrar esta preferencia? Es irreversible.\n\n' + (p.trigger || ''));
    if (!ok) return;
    limpiarError();
    return fetchJSON('/mcp/delete_preference', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ id: p.id }),
    }).then(function () {
        if (prefEditandoId === p.id) prefEditandoId = null;
        mostrarOk('Preferencia borrada.');
        return cargarPreferencias();
    }).catch(function (e) { mostrarError(e.message); });
}

// ══════════════════════════════════════════════════════════════════════════════
// Pestaña CONFIG (variables del .env)
// ══════════════════════════════════════════════════════════════════════════════
// El servidor manda el catálogo YA resuelto (GET /api/env): valor en el fichero, valor efectivo
// del proceso, procedencia, si queda pendiente de reinicio y, en los interruptores, el estado
// booleano ya interpretado. Aquí NO se reinterpreta nada de eso: la semántica de un booleano
// depende de su default (unos se encienden con 1, otros se apagan con 0) y duplicar esa regla en
// el navegador es garantía de que un día diga una cosa y el motor haga otra.

var configVars = [];        // Filas del catálogo tal cual las manda el server.
var configGrupos = [];      // Orden de grupos que dicta el catálogo.
var configEnvPath = '';     // Ruta del .env que se está editando (para el pie informativo).
var configAvanzadas = false; // Interruptor «Mostrar avanzadas» (se lee de localStorage al cablear).
// Elemento DOM de cada fila, por clave: tras un PUT se sustituye SOLO esa fila (repintar las
// 127 cerraría los desplegables abiertos y perdería el sitio donde estabas leyendo).
var configFilas = {};

/** Texto legible del reinicio que exige cada variable (tres casos, ver el catálogo). */
var CFG_REINICIO = {
    daemon: 'Se aplica al reiniciar el daemon: engram servicio restart (o al próximo arranque).',
    cliente: 'Se aplica al reiniciar tu cliente MCP (cierra y abre la ventana del editor).',
    no: 'Se aplica en el turno siguiente, sin reiniciar nada.',
};

// ── Niveles de edición (campo `edicion` del catálogo) ─────────────────────────────
// POR QUÉ: 127 variables editables de golpe son una invitación a arruinar la herramienta. Al
// abrir solo se ven las 'libre'; el interruptor de la cabecera añade las 'avanzada' (editables,
// con aviso) y las 'motor' (solo lectura). La regla de verdad la aplica el servidor con un 403;
// esto es la cara amable de la misma política, no la política.

/** Clave de localStorage del interruptor: la elección se recuerda entre visitas. */
var CFG_LS_AVANZADAS = 'engram-cfg-avanzadas';

/** Nota estándar de las variables que gobierna el motor (idéntica en todas: es una política). */
var CFG_NOTA_MOTOR = 'La calibra el motor (el canary y el juez continuo): tocarla a mano puede degradar el recall. '
    + 'Solo lectura desde el panel; si sabes lo que haces, edítala en el .env.';

var CFG_AVISO_AVANZADAS = '⚠ Esta sección incluye ajustes avanzados: tienen efecto fuerte en el comportamiento, '
    + 'el coste de contexto o la memoria. Cámbialos solo con un criterio claro de qué esperas medir.';

/**
 * ¿Puede el panel escribir esta variable? LISTA BLANCA, igual que `esEditable` en el servidor: un
 * nivel desconocido (catálogo nuevo servido a un panel viejo en caché) cae del lado seguro.
 */
function cfgEditable(v) {
    return !v.sensible && (v.edicion === 'libre' || v.edicion === 'avanzada');
}

/** Lee el interruptor de localStorage. Si el almacén no está disponible, se asume apagado. */
function cfgLeerAvanzadas() {
    try { return window.localStorage.getItem(CFG_LS_AVANZADAS) === '1'; } catch (e) { return false; }
}

/** Guarda el interruptor. Un almacén bloqueado no debe romper la pestaña: se sigue en memoria. */
function cfgGuardarAvanzadas(valor) {
    try { window.localStorage.setItem(CFG_LS_AVANZADAS, valor ? '1' : '0'); } catch (e) { /* sin persistencia */ }
}

function cargarConfig() {
    return fetchJSON('/api/env').then(function (data) {
        configVars = (data && Array.isArray(data.vars)) ? data.vars : [];
        configGrupos = (data && Array.isArray(data.grupos)) ? data.grupos : [];
        configEnvPath = (data && data.envPath) ? data.envPath : '';
        renderConfig();
    }).catch(function (e) {
        mostrarError('No se pudo leer la configuración: ' + e.message);
    });
}

/**
 * Variables visibles. Dos modos que NO se mezclan:
 *   - Con búsqueda: se busca en TODAS (clave, etiqueta, grupo, descripción y, en los enum, los
 *     valores con sus explicaciones: «vulkan» debe encontrar ENGRAM_GPU) sin importar el nivel.
 *     El caso «¿qué valor tiene X ahora?» es diagnóstico, y esconder un match porque sea
 *     avanzada o del motor sería mentir por omisión (la fila saldrá igualmente sin control de
 *     edición si es del motor).
 *   - Sin búsqueda: solo las 'libre', salvo que el interruptor esté encendido.
 *
 * @param {string} q Búsqueda ya normalizada a minúsculas (cadena vacía = sin búsqueda).
 */
function configFiltradas(q) {
    if (q) {
        return configVars.filter(function (v) {
            var enumTxt = '';
            if (v.enumDescripciones) {
                for (var val in v.enumDescripciones) {
                    enumTxt += ' ' + val + ' ' + v.enumDescripciones[val];
                }
            }
            return (v.key + ' ' + (v.label || '') + ' ' + (v.group || '') + ' ' + (v.descripcion || '') + enumTxt)
                .toLowerCase().indexOf(q) !== -1;
        });
    }
    if (configAvanzadas) return configVars;
    return configVars.filter(function (v) { return v.edicion === 'libre'; });
}

function renderConfig() {
    var q = $('cfg-busqueda').value.trim().toLowerCase();
    var lista = configFiltradas(q);
    var cont = $('cfg-listado');
    cont.textContent = '';
    configFilas = {};

    // El contador dice CUÁNTAS se están escondiendo por nivel (y no por la búsqueda): si no,
    // «13 de 127» parecería un fallo de carga.
    var ocultas = (!q && !configAvanzadas) ? configVars.length - lista.length : 0;
    $('cfg-contador').textContent = lista.length + ' de ' + configVars.length + ' variables'
        + (ocultas > 0 ? ' · ' + ocultas + ' avanzadas y del motor ocultas' : '');
    $('cfg-vacio').hidden = lista.length !== 0;

    // Los grupos se pintan en el orden del catálogo; uno desconocido cae al final (nunca se
    // esconde una variable por haber estrenado grupo).
    var orden = configGrupos.slice();
    for (var i = 0; i < lista.length; i++) {
        if (orden.indexOf(lista[i].group) === -1) orden.push(lista[i].group);
    }
    for (var g = 0; g < orden.length; g++) {
        var delGrupo = lista.filter(function (v) { return v.group === orden[g]; });
        if (delGrupo.length === 0) continue;
        cont.appendChild(construirGrupoConfig(orden[g], delGrupo));
    }
    pintarAvisoReinicio();
}

/** Aviso agregado: cuántos ajustes están escritos pero el proceso vivo aún no los ha leído. */
function pintarAvisoReinicio() {
    var pendientes = configVars.filter(function (v) { return v.pendingRestart; });
    var aviso = $('cfg-aviso-reinicio');
    if (pendientes.length === 0) {
        aviso.hidden = true;
        aviso.textContent = '';
        return;
    }
    var claves = pendientes.map(function (v) { return v.key; }).join(', ');
    aviso.textContent = '⚠ ' + pendientes.length + (pendientes.length === 1 ? ' ajuste guardado que el motor' : ' ajustes guardados que el motor')
        + ' todavía no ha leído (' + claves + '). Reinicia el daemon para aplicarlos: engram servicio restart';
    aviso.hidden = false;
}

/** Tarjeta de un grupo con sus filas dentro. */
function construirGrupoConfig(nombre, lista) {
    var art = document.createElement('article');
    art.className = 'tarjeta-estado cfg-grupo';

    var h = document.createElement('h2');
    h.className = 'tarjeta-titulo';
    h.textContent = nombre + ' (' + lista.length + ')';
    art.appendChild(h);

    // Aviso ámbar SOLO si la sección enseña de verdad algún ajuste avanzado (con el interruptor
    // apagado y sin búsqueda no hay ninguno, y el aviso sobraría).
    var hayAvanzadas = lista.some(function (v) { return v.edicion === 'avanzada'; });
    if (hayAvanzadas) {
        var aviso = document.createElement('p');
        aviso.className = 'cfg-aviso-avanzada';
        aviso.textContent = CFG_AVISO_AVANZADAS;
        art.appendChild(aviso);
    }

    for (var i = 0; i < lista.length; i++) {
        var fila = construirFilaConfig(lista[i]);
        configFilas[lista[i].key] = fila;
        art.appendChild(fila);
    }
    return art;
}

/**
 * Fila de una variable: identidad + insignias de estado a la izquierda, control a la derecha y
 * un desplegable con para qué sirve, su default y la recomendación.
 */
function construirFilaConfig(v) {
    var fila = document.createElement('div');
    // La fila del motor se pinta apagada (y sin control): se ve, se lee, no se toca.
    fila.className = v.edicion === 'motor' ? 'cfg-fila cfg-fila-motor' : 'cfg-fila';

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

    izq.appendChild(badgesConfig(v));
    izq.appendChild(detalleConfig(v));

    var der = document.createElement('div');
    der.className = 'cfg-der';
    der.appendChild(controlConfig(v));

    // «Volver al default» solo cuando hay algo que retirar Y el panel puede escribir esa clave:
    // si el valor ya viene del default el botón no haría nada, y en una del motor el servidor
    // devolvería 403 (retirar el ajuste también es escribir el fichero).
    if (v.source === 'env-file' && cfgEditable(v)) {
        var btnReset = document.createElement('button');
        btnReset.type = 'button';
        btnReset.className = 'boton boton-sutil cfg-reset';
        btnReset.textContent = 'Volver al default';
        btnReset.title = 'Comenta la línea en el .env (queda el rastro) y deja mandar al valor por defecto.';
        btnReset.addEventListener('click', function () { guardarConfig(v, null); });
        der.appendChild(btnReset);
    }

    fila.appendChild(izq);
    fila.appendChild(der);
    return fila;
}

/** Insignias de procedencia y de reinicio pendiente. */
function badgesConfig(v) {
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
        proc.title = 'No está en el .env: la inyecta el entorno del sistema o quien arrancó el proceso.';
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
        pend.title = CFG_REINICIO[v.requiereReinicio] || '';
        caja.appendChild(pend);
    }
    if (v.sensible) {
        var sec = document.createElement('span');
        sec.className = 'cfg-badge cfg-badge-secreto';
        sec.textContent = 'secreto';
        sec.title = 'Solo lectura desde el panel: edítalo a mano en el .env.';
        caja.appendChild(sec);
    }

    // Insignia de NIVEL: identifica la fila cuando aparece por búsqueda con el interruptor
    // apagado (si no, el usuario no entendería por qué esa fila no se deja tocar).
    if (v.edicion === 'avanzada' || v.edicion === 'motor') {
        var niv = document.createElement('span');
        var esMotor = v.edicion === 'motor';
        niv.className = 'cfg-badge ' + (esMotor ? 'cfg-badge-motor' : 'cfg-badge-avanzada');
        niv.textContent = esMotor ? '🔒 motor' : 'avanzada';
        niv.title = esMotor ? CFG_NOTA_MOTOR : 'Editable con criterio: tiene efecto fuerte en el comportamiento del motor.';
        caja.appendChild(niv);
    }
    return caja;
}

/** Desplegable con la utilidad, el default y la recomendación. */
function detalleConfig(v) {
    var det = document.createElement('details');
    det.className = 'cfg-detalles';

    var sum = document.createElement('summary');
    sum.textContent = 'Para qué sirve';
    det.appendChild(sum);

    det.appendChild(parrafoConfig('cfg-desc', v.descripcion || ''));
    // Qué hace CADA OPCIÓN, justo debajo de la descripción de la variable. Va en el detalle (y no
    // como title del select) para que se lea igual en las filas de solo lectura del motor, donde no
    // hay select con el que descubrirlo.
    var opciones = listaEnumConfig(v);
    if (opciones) det.appendChild(opciones);
    // La nota del motor va JUNTO a la descripción, no en su lugar: hace falta saber qué hace la
    // variable además de por qué no se toca.
    if (v.edicion === 'motor') det.appendChild(parrafoConfig('cfg-meta cfg-nota-motor', CFG_NOTA_MOTOR));
    det.appendChild(parrafoConfig('cfg-meta', 'Default: ' + textoDefaultConfig(v)));
    if (v.recomendacion) det.appendChild(parrafoConfig('cfg-meta', 'Recomendación: ' + v.recomendacion));
    det.appendChild(parrafoConfig('cfg-meta', CFG_REINICIO[v.requiereReinicio] || ''));
    return det;
}

/**
 * Mini-lista «valor → qué hace» de una variable de tipo enum, o null si no aplica.
 *
 * Se recorren los `enumValues` (no las claves de `enumDescripciones`) para que el orden coincida
 * EXACTO con el del desplegable: leer la explicación en un orden y elegir en otro obliga a buscar.
 * Un valor sin texto se salta en vez de pintar un hueco (fail-safe: el cerrojo que exige la
 * cobertura completa vive en tests/env-catalog.test.js, aquí no se rompe la ficha por eso).
 *
 * @param {Object} v Variable proyectada por GET /api/env.
 * @returns {?HTMLElement} Lista de definiciones, o null si la variable no es enum o no trae textos.
 */
function listaEnumConfig(v) {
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

function parrafoConfig(clase, texto) {
    var p = document.createElement('p');
    p.className = clase;
    p.textContent = texto;
    return p;
}

/**
 * Default legible. `defaultTexto` gana cuando el default NO es un valor fijo (se deriva de los
 * anclajes del embebedor, de la ventana del modelo…): escribir ahí un número sería mentir.
 */
function textoDefaultConfig(v) {
    if (v.defaultTexto) return v.defaultTexto;
    if (v.type === 'bool') return v.default === true ? 'activado' : 'desactivado';
    if (v.default === null || v.default === '') return 'sin valor';
    return String(v.default);
}

/** Control de edición según el tipo (interruptor, lista, campo de texto o solo lectura). */
function controlConfig(v) {
    if (v.sensible || v.type === 'secret') {
        var sec = document.createElement('span');
        sec.className = 'cfg-secreto';
        sec.textContent = v.valorActual ? v.valorActual : '(sin definir)';
        return sec;
    }

    // Nivel 'motor': se enseña el valor VIGENTE (ver qué gobierna el motor ahora mismo es media
    // razón de ser de esta pestaña) pero sin ningún control con el que fijarlo.
    if (v.edicion === 'motor') {
        var mot = document.createElement('span');
        mot.className = 'cfg-motor-valor';
        mot.textContent = '🔒 ' + (v.type === 'bool'
            ? (v.activo ? 'activado' : 'desactivado')
            : (v.valorActual === null || v.valorActual === '' ? '(sin definir)' : v.valorActual));
        mot.title = CFG_NOTA_MOTOR;
        return mot;
    }

    // Decisión de tres estados (sin decidir / sí / no): un interruptor de dos posiciones enseñaba
    // «apagado» tanto si la persona dijo que no como si nunca contestó, y la pregunta pendiente
    // quedaba invisible. El desplegable distingue las tres situaciones.
    if (v.type === 'bool' && v.triestado) {
        var selTri = document.createElement('select');
        selTri.className = 'control cfg-select';
        selTri.setAttribute('aria-label', v.label || v.key);
        var opcionesTri = [['', v.triestado.sinDecidir], ['1', v.triestado.si], ['0', v.triestado.no]];
        for (var t = 0; t < opcionesTri.length; t++) {
            var optTri = document.createElement('option');
            optTri.value = opcionesTri[t][0];
            optTri.textContent = opcionesTri[t][1];
            selTri.appendChild(optTri);
        }
        selTri.value = v.valorTriestado || '';
        selTri.addEventListener('change', function () { guardarConfig(v, selTri.value === '' ? null : selTri.value); });
        return selTri;
    }

    if (v.type === 'bool') {
        var etiquetaSw = document.createElement('label');
        etiquetaSw.className = 'cfg-switch';
        var chk = document.createElement('input');
        chk.type = 'checkbox';
        chk.checked = v.activo === true;
        chk.setAttribute('aria-label', v.label || v.key);
        chk.addEventListener('change', function () { guardarConfig(v, chk.checked); });
        var pista = document.createElement('span');
        pista.className = 'cfg-switch-pista';
        etiquetaSw.appendChild(chk);
        etiquetaSw.appendChild(pista);
        return etiquetaSw;
    }

    if (v.type === 'enum') {
        var sel = document.createElement('select');
        sel.className = 'control cfg-select';
        sel.setAttribute('aria-label', v.label || v.key);
        var opciones = v.enumValues || [];
        for (var i = 0; i < opciones.length; i++) {
            var opt = document.createElement('option');
            opt.value = opciones[i];
            opt.textContent = opciones[i];
            sel.appendChild(opt);
        }
        if (v.valorActual !== null) sel.value = v.valorActual;
        sel.addEventListener('change', function () { guardarConfig(v, sel.value); });
        return sel;
    }

    // int / float / string / path: campo + botón. El botón (y no el `change` a secas) evita
    // guardar a medio teclear un número o una ruta.
    var caja = document.createElement('span');
    caja.className = 'cfg-campo';
    var inp = document.createElement('input');
    inp.type = 'text';
    inp.className = 'control cfg-input';
    inp.value = v.valorActual === null ? '' : v.valorActual;
    inp.placeholder = textoDefaultConfig(v);
    inp.setAttribute('aria-label', v.label || v.key);
    var btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'boton cfg-aplicar';
    btn.textContent = 'Aplicar';
    var aplicar = function () {
        var txt = inp.value.trim();
        // Vaciar el campo se entiende como «vuelve al default» (es lo que espera cualquiera al
        // borrar el contenido), que es exactamente el PUT con value null.
        guardarConfig(v, txt === '' ? null : txt);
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
 * Guarda un valor (o lo retira con null) y repinta SOLO esa fila con lo que responde el server,
 * que es la única verdad: él relee el fichero y recalcula procedencia y pendiente de reinicio.
 * Si el server rechaza el cambio (tipo, rango, secreto), se avisa con SU mensaje y la fila se
 * repinta desde el modelo anterior para que el control no se quede mintiendo.
 */
function guardarConfig(v, valor) {
    limpiarError();
    return fetchJSON('/api/env', {
        method: 'PUT',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ key: v.key, value: valor }),
    }).then(function (resp) {
        var actualizada = (resp && resp.var) ? resp.var : null;
        if (!actualizada) return;
        for (var i = 0; i < configVars.length; i++) {
            if (configVars[i].key === actualizada.key) { configVars[i] = actualizada; break; }
        }
        mostrarOk(actualizada.key + (valor === null ? ' vuelve a su valor por defecto.' : ' guardada en el .env.'));
        repintarFilaConfig(actualizada);
        pintarAvisoReinicio();
    }).catch(function (e) {
        mostrarError(e.message);
        repintarFilaConfig(v); // Deshace el movimiento del control rechazado.
    });
}

/** Sustituye en el DOM la fila de una variable por una recién construida con su estado nuevo. */
function repintarFilaConfig(v) {
    var vieja = configFilas[v.key];
    if (!vieja || !vieja.parentNode) return;
    var nueva = construirFilaConfig(v);
    vieja.parentNode.replaceChild(nueva, vieja);
    configFilas[v.key] = nueva;
}

// ══════════════════════════════════════════════════════════════════════════════
// Pestaña ESTADO
// ══════════════════════════════════════════════════════════════════════════════
var SEMAFORO = { ok: '✅', warn: '⚠️', fail: '❌' };

// ── Sub-pestaña SALUD ──────────────────────────────────────────────────────────
function cargarSalud() {
    var resumen = $('salud-resumen');
    var checks = $('salud-checks');
    resumen.textContent = 'Cargando…';
    checks.textContent = '';
    // verbose=true ⇒ el autodiagnóstico completo (summary + checks con semáforo); el
    // /mcp/health pelado es solo liveness y no trae checks.
    return fetchJSON('/mcp/health?verbose=true').then(function (h) {
        resumen.textContent = (h && h.summary) ? h.summary : '(sin resumen)';
        var lista = (h && Array.isArray(h.checks)) ? h.checks : [];
        for (var i = 0; i < lista.length; i++) checks.appendChild(construirCheck(lista[i]));
    }).catch(function (e) {
        resumen.textContent = 'No se pudo leer la salud: ' + e.message;
    });
}

function construirCheck(c) {
    var li = document.createElement('li');
    li.className = 'check check-' + (c.status || 'warn');
    var icono = document.createElement('span');
    icono.className = 'check-icono';
    icono.textContent = SEMAFORO[c.status] || '•';
    var cuerpo = document.createElement('span');
    cuerpo.className = 'check-cuerpo';
    var label = document.createElement('span');
    label.className = 'check-label';
    label.textContent = c.label || c.id || '';
    var detalle = document.createElement('span');
    detalle.className = 'check-detalle';
    detalle.textContent = c.detail || '';
    cuerpo.appendChild(label);
    cuerpo.appendChild(detalle);
    li.appendChild(icono);
    li.appendChild(cuerpo);
    return li;
}

// ── Sub-pestaña DAEMON ──────────────────────────────────────────────────────────
/**
 * Daemon: versión del motor, PID, uptime legible, ficha del embebedor, HTTP y sesiones.
 * GET /api/daemon/status → {daemon:<admin.status>|null}. daemon:null = servidor autónomo
 * (panel sin daemon, el panel autónomo de Node, que no tiene daemon): se pinta como tal, NUNCA como error. Un fallo
 * del endpoint tampoco rompe la pestaña (mensaje claro en su lugar).
 */
function cargarDaemon() {
    var cont = $('daemon-cuerpo');
    cont.textContent = 'Cargando…';
    return fetchJSON('/api/daemon/status').then(function (data) {
        cont.textContent = '';
        var d = data ? data.daemon : null;
        if (!d) {
            var nota = document.createElement('p');
            nota.className = 'estado-resumen';
            nota.textContent = (data && data.error)
                ? ('El daemon no respondió: ' + data.error)
                : 'Servidor autónomo: este panel es dueño de su propio motor (sin daemon). La info de daemon (PID, uptime, sesiones) solo existe cuando el motor corre como daemon (engramd, ENGRAM_HTTP=1).';
            cont.appendChild(nota);
            return;
        }
        if (d.version) cont.appendChild(datoEstado('Versión del motor', 'v' + d.version));

        // AVISO DE DERIVA: el daemon es un proceso de larga vida y reporta su versión de
        // ARRANQUE (d.version); si el fuente en disco avanzó (commit/upgrade) el daemon vivo
        // corre código viejo. Solo se avisa si el daemon MANDA source_version (daemon nuevo) y
        // difiere: un daemon VIEJO no trae el campo → no pintamos nada (sin falsos avisos).
        if (d.source_version && d.source_version !== d.version) {
            var aviso = document.createElement('p');
            aviso.className = 'estado-aviso';
            aviso.textContent = '⚠ v del daemon ≠ v del fuente (v' + d.version
                + ' ≠ v' + d.source_version + '): reinicia el daemon (engram servicio restart)';
            cont.appendChild(aviso);
        }

        if (d.pid != null) cont.appendChild(datoEstado('PID', String(d.pid)));
        if (d.uptime_ms != null) cont.appendChild(datoEstado('Uptime', uptimeLegible(d.uptime_ms)));
        if (d.sessions != null) cont.appendChild(datoEstado('Sesiones', String(d.sessions)));

        // Ficha del embebedor (modelo · quant · dims · cargado), como el sidebar de la extensión.
        var emb = d.embedder || {};
        cont.appendChild(subtituloEstado('Embebedor'));
        var ficha = [];
        if (emb.model) ficha.push(emb.model);
        if (emb.quant) ficha.push(emb.quant);
        if (emb.dim != null) ficha.push(emb.dim + 'd');
        cont.appendChild(datoEstado('Modelo', ficha.length ? ficha.join(' · ') : (emb.backend || '(desconocido)')));
        cont.appendChild(datoEstado('Estado', emb.loaded ? 'cargado en RAM' : 'sin cargar (carga perezosa)'));
        if (emb.runtime) cont.appendChild(datoEstado('Runtime', emb.runtime));
        if (emb.device) cont.appendChild(datoEstado('Dispositivo', emb.device));

        // Descarga por inactividad: sin esta fila, «el daemon ocupa 1,3 GB» y «el daemon ocupa
        // 200 MB» parecen dos averías distintas cuando son el mismo motor con los modelos
        // dentro o fuera de RAM. `armed` = ya no queda ningún cliente y la descarga está en
        // cuenta atrás. El campo solo viaja desde 4.12.0: un daemon anterior no lo trae y
        // entonces no se pinta nada (sin falsos «desactivada»).
        if (d.unload_idle) {
            var unload = d.unload_idle;
            cont.appendChild(subtituloEstado('Descarga por inactividad'));
            if (unload.enabled) {
                cont.appendChild(datoEstado('Estado', 'activa · gracia ' + unload.grace_min + ' min'));
                cont.appendChild(datoEstado('Ahora mismo', unload.armed
                    ? 'armada (sin clientes: los modelos se liberarán al agotarse la gracia)'
                    : 'en espera (hay clientes conectados)'));
            } else {
                cont.appendChild(datoEstado('Estado', 'desactivada (los modelos quedan siempre residentes)'));
            }
        }

        // HTTP: el propio transporte REST que sirve este panel.
        var http = d.http || {};
        cont.appendChild(subtituloEstado('HTTP'));
        cont.appendChild(datoEstado('Estado', http.enabled
            ? ('activo · puerto ' + (http.port != null ? http.port : '?'))
            : 'desactivado'));
    }).catch(function (e) { cont.textContent = 'No se pudo leer el daemon: ' + e.message; });
}

/**
 * uptime_ms → texto legible en días/horas/minutos ("2d 3h 15m", "3h 15m", "15m", "45s").
 * Muestra segundos solo cuando el uptime es < 1 min (arranque reciente). Datos por texto.
 */
function uptimeLegible(ms) {
    var n = Number(ms);
    if (!isFinite(n) || n < 0) return '—';
    var s = Math.floor(n / 1000);
    var d = Math.floor(s / 86400);
    var h = Math.floor((s % 86400) / 3600);
    var m = Math.floor((s % 3600) / 60);
    var seg = s % 60;
    if (d) return d + 'd ' + h + 'h ' + m + 'm';
    if (h) return h + 'h ' + m + 'm';
    if (m) return m + 'm';
    return seg + 's';
}

// ── Sub-pestaña ENTORNO (doctor curado + corpus) ────────────────────────────────
/** Entorno = diagnóstico del doctor (curado) + stats del corpus. Ambos en la misma pestaña. */
function cargarEntorno() {
    cargarDoctor();
    cargarCorpus();
}

/**
 * Entorno técnico: diagnóstico CURADO igual que el árbol Estado del sidebar de la extensión
 * (extension/vscode/src/estadoTree.js). A primer nivel solo lo esencial —node, backend, GPU
 * (resumida), corpus (resumido)— más las recomendaciones (💡); el resto de claves crudas van a
 * un bloque plegable «Más detalles» (<details>). El doctor se cachea server-side; un fallo del
 * spawn se pinta como mensaje claro (sin romper la pestaña).
 */
function cargarDoctor() {
    var cont = $('entorno-cuerpo');
    cont.textContent = 'Cargando…';
    return fetchJSON('/api/doctor').then(function (data) {
        cont.textContent = '';
        var d = data ? data.doctor : null;
        if (!d) { cont.textContent = '(sin datos de entorno)'; return; }

        // (1) Esenciales, en orden fijo de legibilidad (no el arbitrario de las claves).
        if (d.node_version) cont.appendChild(datoEstado('Node.js', String(d.node_version)));
        if (d.embedding_backend) cont.appendChild(datoEstado('Backend embeddings', String(d.embedding_backend)));
        cont.appendChild(datoEstado('GPU', resumenGpu(d.gpu)));
        cont.appendChild(datoEstado('Corpus (vectores)', resumenCorpusStatus(d.corpus_status)));

        // (2) Recomendaciones (💡) a primer nivel.
        var recs = Array.isArray(d.recommendations) ? d.recommendations : [];
        if (recs.length) {
            cont.appendChild(subtituloEstado('Recomendaciones'));
            var ul = document.createElement('ul');
            ul.className = 'estado-recs';
            for (var i = 0; i < recs.length; i++) {
                var li = document.createElement('li');
                li.textContent = '💡 ' + (typeof recs[i] === 'string' ? recs[i] : JSON.stringify(recs[i]));
                ul.appendChild(li);
            }
            cont.appendChild(ul);
        }

        // (3) El RESTO de claves, plegado. Mismo criterio curado que «Más detalles» del sidebar.
        cont.appendChild(construirMasDetalles(d, { node_version: 1, embedding_backend: 1, gpu: 1, corpus_status: 1, recommendations: 1 }));
    }).catch(function (e) { cont.textContent = 'No se pudo leer el entorno: ' + e.message; });
}

/** Resumen legible de la GPU del doctor ("Modelo · 8192 MB" o "no detectada (CPU)"). */
function resumenGpu(gpu) {
    if (!gpu || typeof gpu !== 'object') return '(desconocida)';
    if (!gpu.available) return 'no detectada (CPU)';
    var parts = [];
    if (gpu.model) parts.push(gpu.model);
    if (gpu.vram_mb != null) parts.push(gpu.vram_mb + ' MB');
    return parts.length ? parts.join(' · ') : 'detectada';
}

/** Resumen legible del corpus_status del doctor (memorias + cobertura dual, o error). */
function resumenCorpusStatus(cs) {
    if (!cs || typeof cs !== 'object') return typeof cs === 'string' ? cs : '(desconocido)';
    if (cs.error) return 'error: ' + cs.error;
    var parts = [];
    if (cs.total_memories != null) parts.push(cs.total_memories + ' memorias');
    if (cs.coverage_percent != null) parts.push(cs.coverage_percent + '% dual');
    return parts.length ? parts.join(' · ') : '(sin datos)';
}

/**
 * Bloque plegable <details> con el RESTO de pares clave→valor del doctor (los no mostrados
 * arriba). Los objetos anidados se aplanan a sus escalares (clave.subclave); los arrays se
 * omiten. Datos SIEMPRE por textContent. Mismo criterio que «Más detalles» del sidebar.
 */
function construirMasDetalles(d, excluidas) {
    var det = document.createElement('details');
    det.className = 'estado-detalles';
    var sum = document.createElement('summary');
    sum.textContent = 'Más detalles';
    det.appendChild(sum);

    var cuerpo = document.createElement('div');
    cuerpo.className = 'estado-cuerpo';
    for (var k in d) {
        if (!Object.prototype.hasOwnProperty.call(d, k)) continue;
        if (excluidas[k]) continue;
        var v = d[k];
        if (v == null) continue;
        if (typeof v === 'object') {
            if (Array.isArray(v)) continue;
            for (var sk in v) {
                if (!Object.prototype.hasOwnProperty.call(v, sk)) continue;
                var sv = v[sk];
                if (sv == null || typeof sv === 'object') continue;
                cuerpo.appendChild(datoEstado(k + '.' + sk, String(sv)));
            }
            continue;
        }
        cuerpo.appendChild(datoEstado(k, String(v)));
    }
    det.appendChild(cuerpo);
    return det;
}

function cargarCorpus() {
    var cont = $('corpus-cuerpo');
    cont.textContent = 'Cargando…';
    return fetchJSON('/mcp/stats?verbose=true').then(function (data) {
        var s = data ? data.stats : null;
        cont.textContent = '';
        if (!s) { cont.textContent = '(sin datos)'; return; }
        // Forma real de stats: total/total_active/total_superseded/pending + topics[] (con
        // {topic,n}). NO trae desglose por `type`, así que no se inventa (se muestra lo que hay).
        cont.appendChild(datoEstado('Sparks activos', String(s.total_active)));
        cont.appendChild(datoEstado('Totales (incl. supersedidos)', String(s.total)));
        if (typeof s.pending === 'number') cont.appendChild(datoEstado('Acciones pendientes', String(s.pending)));
        if (Array.isArray(s.topics) && s.topics.length) {
            cont.appendChild(subtituloEstado('Top topics'));
            var ul = document.createElement('ul');
            ul.className = 'estado-lista';
            var lim = Math.min(s.topics.length, 8);
            for (var i = 0; i < lim; i++) {
                var li = document.createElement('li');
                var k = document.createElement('span');
                k.className = 'estado-lista-k';
                k.textContent = s.topics[i].topic;
                var v = document.createElement('span');
                v.className = 'estado-lista-v';
                v.textContent = String(s.topics[i].n);
                li.appendChild(k);
                li.appendChild(v);
                ul.appendChild(li);
            }
            cont.appendChild(ul);
        }
    }).catch(function (e) { cont.textContent = 'No se pudo leer el corpus: ' + e.message; });
}

// ── Sub-pestaña COLMENA ─────────────────────────────────────────────────────────
function cargarColmena() {
    var cont = $('colmena-cuerpo');
    cont.textContent = 'Cargando…';
    var estado = fetchJSON('/api/hive/status');
    EngramPanelTrafico.abrir(estado);
    return estado.then(function (st) {
        cont.textContent = '';
        var ESTADOS = { desactivada: 'Desactivada', sin_alta: 'Activada · nodo sin alta', alta: 'Conectada · nodo dado de alta' };
        cont.appendChild(datoEstado('Estado', ESTADOS[st.estado] || st.estado || '(desconocido)'));
        if (st.identity && st.identity.node_id) cont.appendChild(datoEstado('Nodo', String(st.identity.node_id)));
        if (st.counts) {
            cont.appendChild(datoEstado('🐝 Compartidos', String(st.counts.team)));
            cont.appendChild(datoEstado('🔒 Privados', String(st.counts.private)));
        }
        if (st.broker_url) cont.appendChild(datoEstado('Broker', st.broker_url));
        if (st.panel_url) cont.appendChild(datoEstado('Panel', st.panel_url));
    }).catch(function (e) { cont.textContent = 'No se pudo leer la colmena: ' + e.message; });
}

/** Fila clave→valor de una tarjeta de Estado (datos siempre por textContent). */
function datoEstado(clave, valor) {
    var row = document.createElement('div');
    row.className = 'estado-dato';
    var k = document.createElement('span');
    k.className = 'estado-k';
    k.textContent = clave;
    var v = document.createElement('span');
    v.className = 'estado-v';
    v.textContent = valor;
    row.appendChild(k);
    row.appendChild(v);
    return row;
}

function subtituloEstado(txt) {
    var h = document.createElement('div');
    h.className = 'estado-subtitulo';
    h.textContent = txt;
    return h;
}

// ══════════════════════════════════════════════════════════════════════════════
// Cableado de eventos
// ══════════════════════════════════════════════════════════════════════════════
function cablear() {
    // Pestaña Sparks: filtros + selección + acciones de colmena. Cualquier cambio de filtro o
    // búsqueda RESETEA a la página 1 (paginarYRender): la página vigente pierde sentido cuando
    // el conjunto filtrado cambia bajo los pies.
    $('busqueda').addEventListener('input', paginarYRender);
    // «Ver todos»: suelta el Spark localizado sin tocar el resto de filtros.
    $('sparks-ver-todos').addEventListener('click', paginarYRender);
    // Cambiar de proyecto RECALCULA los topics disponibles (cascada) antes de pintar.
    $('filtro-proyecto').addEventListener('change', function () {
        poblarTopics();
        paginarYRender();
    });
    $('filtro-topic').addEventListener('change', paginarYRender);
    $('filtro-tipo').addEventListener('change', paginarYRender);
    $('filtro-visibilidad').addEventListener('change', paginarYRender);

    // Navegación de página: SUSTITUYE la ventana (no acumula). render() reclampa, así que
    // basta con mover el índice; los botones ya se deshabilitan en los extremos.
    // Hay DOS barras gemelas (superior e inferior, petición del 22-07) → se cablean por
    // CLASE, no por id, para que ambas naveguen y ninguna quede muerta.
    document.querySelectorAll('.pag-anterior').forEach(function (b) {
        b.addEventListener('click', function () {
            if (paginaActual > 1) { paginaActual--; render(); }
        });
    });
    document.querySelectorAll('.pag-siguiente').forEach(function (b) {
        b.addEventListener('click', function () {
            paginaActual++; render();
        });
    });

    $('check-maestro').addEventListener('change', function () {
        var marcado = $('check-maestro').checked;
        // El maestro actúa SOLO sobre la PÁGINA visible (no sobre todo el filtrado): marcar
        // cientos de Sparks de un click invitaría a compartir por accidente. La selección de
        // otras páginas (y de filas ocultas por el filtro) se conserva intacta en el Set.
        for (var i = 0; i < filasVisibles.length; i++) {
            if (marcado) seleccionados.add(filasVisibles[i].id);
            else seleccionados.delete(filasVisibles[i].id);
        }
        var checks = document.querySelectorAll('.check-fila');
        for (var j = 0; j < checks.length; j++) checks[j].checked = marcado;
    });

    $('btn-compartir').addEventListener('click', function () {
        cambiarVisibilidad(idsSeleccionados(), 'team');
    });
    $('btn-retirar').addEventListener('click', function () {
        cambiarVisibilidad(idsSeleccionados(), 'private');
    });
    $('btn-compartir-topic').addEventListener('click', function () {
        // Comparte TODOS los Sparks que pasan el filtro actual, con confirmación.
        var lista = filtrados();
        var ids = lista.map(function (s) { return s.id; });
        if (ids.length === 0) return;
        var ok = window.confirm('Vas a compartir ' + ids.length + ' Spark(s) visibles con la colmena. ¿Continuar?');
        if (ok) cambiarVisibilidad(ids, 'team');
    });

    // Pestaña Preferencias: alta vía el formulario (preventDefault: no recargar la página).
    $('pref-form').addEventListener('submit', function (ev) {
        ev.preventDefault();
        var t = $('pref-nuevo-trigger').value.trim();
        var l = $('pref-nuevo-lesson').value.trim();
        if (!t || !l) { mostrarError('El disparador y la regla no pueden estar vacíos.'); return; }
        crearPreferencia(t, l);
    });

    // Pestaña Config: la búsqueda filtra en memoria (el catálogo entero ya vino en una llamada).
    $('cfg-busqueda').addEventListener('input', renderConfig);

    // Interruptor «Mostrar avanzadas»: el estado se restaura ANTES del primer pintado (cablear()
    // corre antes de cargarConfig), así la pestaña no parpadea de 13 filas a 127.
    var chkAvanzadas = $('cfg-avanzadas');
    configAvanzadas = cfgLeerAvanzadas();
    chkAvanzadas.checked = configAvanzadas;
    chkAvanzadas.addEventListener('change', function () {
        configAvanzadas = chkAvanzadas.checked;
        cfgGuardarAvanzadas(configAvanzadas);
        renderConfig();
    });

    // Pestaña Estado: el botón Refrescar recarga SOLO la sub-pestaña activa (perezosa).
    $('btn-refrescar-estado').addEventListener('click', function () {
        cargarSubEstado(subEstadoActual());
    });

    // Enrutado por hash (F5 / back conservan la pestaña).
    window.addEventListener('hashchange', onHashChange);
}

// ── Arranque ───────────────────────────────────────────────────────────────────
cablear();
if (sesion.hay()) {
    bloqueo = EngramPanelBloqueo.iniciar({
        ventana: window, documento: document, olvidar: olvidarSesion, alActuar: sesion.actividad,
        almacen: almacenSesion, aperturaNueva: valeDeApertura !== null
    });
}
sesion.abierta.catch(function (e) { mostrarError(e.message); }); // sin sesión ninguna carga puede ir bien
// Pestaña restaurada con el plazo ya vencido: iniciar() la bloquea ANTES de este punto, y no se pide
// ni se pinta nada del corpus (el DOM ya es el aviso y la sesión se cerró).
if (!(bloqueo && bloqueo.bloqueado())) {
    cargarEstadoColmena();           // chip de cabecera (todas las pestañas)
    mostrarPestana(pestanaActual()); // enruta a la pestaña del hash (default #mapa); cada una carga lo suyo
}
