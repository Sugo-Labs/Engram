'use strict';
// Arnés de pruebas del Panel local SIN navegador ni dependencias: carga los scripts reales de
// `web/panel` (los de SCRIPTS_PANEL) en un contexto aislado de `vm` con un DOM
// de dobles mínimos. Existe porque panel.js es un script plano de navegador con efectos al cargar
// (cablea el DOM, pide a la API): la única forma de probar su enrutado y su carga perezosa sin
// jsdom es darle un `document` y un `fetch` que graban lo que se les hace. No simula layout ni
// eventos reales: solo lo que panel.js toca.

const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const RAIZ_PANEL = path.join(__dirname, '..');

/** Los scripts del panel, en el orden en que los enlaza index.html (lo cruza una prueba). */
const SCRIPTS_PANEL = ['paginacion.js', 'panel-mapa.js', 'panel-capas.js', 'panel-pendientes.js', 'panel-trafico.js', 'panel-sesion.js', 'panel-bloqueo.js', 'panel.js'];

/** Hora (ms) con la que arranca el reloj controlado: las pruebas fabrican con ella marcas pasadas o futuras. */
const RELOJ_INICIAL = 1700000000000;

/** Elemento doble: lo justo que panel.js lee y escribe; todo lo demás es inerte. */
class Elemento {
  constructor(id, etiqueta) {
    this.id = id || '';
    this.tagName = (etiqueta || 'div').toUpperCase();
    this.hidden = false;
    this.value = '';
    this.checked = false;
    this.disabled = false;
    this.className = '';
    this.title = '';
    this.href = '';
    this.src = '';
    this.style = {};
    this.dataset = {};
    this.children = [];
    this.oyentes = {};
    this.atributos = {};
    this._texto = '';
    const clases = new Set();
    this.classList = {
      add: (c) => { clases.add(c); },
      remove: (c) => { clases.delete(c); },
      contains: (c) => clases.has(c),
      toggle: (c, f) => { if (f === undefined ? !clases.has(c) : f) clases.add(c); else clases.delete(c); }
    };
  }

  get textContent() { return this._texto; }
  set textContent(v) { this._texto = String(v); this.children = []; }
  set innerHTML(v) { this._texto = String(v); this.children = []; }
  get innerHTML() { return this._texto; }

  appendChild(hijo) { this.children.push(hijo); return hijo; }
  removeChild(hijo) { this.children = this.children.filter((h) => h !== hijo); return hijo; }
  addEventListener(tipo, f) { (this.oyentes[tipo] = this.oyentes[tipo] || []).push(f); }
  setAttribute(k, v) { this.atributos[k] = String(v); }
  getAttribute(k) { return k in this.atributos ? this.atributos[k] : null; }
  focus() {}
  scrollIntoView() {}
  querySelector() { return null; }
  querySelectorAll() { return []; }

  /** Dispara los oyentes de un evento (lo que el navegador haría al pulsar). */
  disparar(tipo, ev) { (this.oyentes[tipo] || []).forEach((f) => f(ev || { target: this, preventDefault() {} })); }

  /** Texto de todo el subárbol, para comprobar lo que el usuario leería. */
  textoCompleto() { return this._texto + this.children.map((h) => h.textoCompleto()).join(' '); }
}

/**
 * Reloj y temporizadores CONTROLADOS: el bloqueo por inactividad depende de la hora real y de
 * temporizadores de 30 minutos, que una prueba no puede esperar. `avanzar` mueve la hora y dispara
 * los temporizadores vencidos EN ORDEN (como un navegador despierto); `saltar` mueve solo la hora,
 * sin disparar nada: es una pestaña en segundo plano o un equipo suspendido, cuyo temporizador no
 * corrió aunque pasara el tiempo.
 */
function crearReloj(inicial) {
  const reloj = { t: inicial === undefined ? RELOJ_INICIAL : inicial, pendientes: [], siguiente: 1 };
  reloj.setTimeout = (f, ms) => {
    const id = reloj.siguiente++;
    reloj.pendientes.push({ id, f, en: reloj.t + (ms || 0) });
    return id;
  };
  reloj.clearTimeout = (id) => { reloj.pendientes = reloj.pendientes.filter((p) => p.id !== id); };
  reloj.saltar = (ms) => { reloj.t += ms; };
  reloj.avanzar = (ms) => {
    const meta = reloj.t + ms;
    for (;;) {
      reloj.pendientes.sort((a, b) => a.en - b.en);
      const p = reloj.pendientes[0];
      if (!p || p.en > meta) break;
      reloj.pendientes.shift();
      reloj.t = Math.max(reloj.t, p.en);
      p.f();
    }
    reloj.t = meta;
  };
  return reloj;
}

/** Almacén tipo `Storage` en memoria. */
function almacen(inicial) {
  const datos = new Map(Object.entries(inicial || {}));
  return {
    getItem: (k) => (datos.has(k) ? datos.get(k) : null),
    setItem: (k, v) => { datos.set(k, String(v)); },
    removeItem: (k) => { datos.delete(k); },
    datos
  };
}

/**
 * Crea el entorno y carga los scripts del panel.
 *
 * @param {Object} [opciones]
 * @param {string} [opciones.hash] Fragmento inicial de la dirección (con o sin `#`).
 * @param {Object} [opciones.session] Contenido inicial de `sessionStorage`.
 * @param {Object} [opciones.local] Contenido inicial de `localStorage`.
 * @param {number} [opciones.hora] Hora (ms) con la que arranca el reloj; por defecto RELOJ_INICIAL.
 * @param {(url: string, opts: Object) => {status?: number, json?: *}} [opciones.responder] Respuesta
 *        de la API doble; por defecto `{}` con 200 y, para list_memories, un corpus vacío.
 * @param {{status?: number, json?: *}} [opciones.canje] Respuesta al canje del vale; por defecto lo
 *        acepta con la sesión `sesion-de-<vale>`.
 * @param {boolean} [opciones.sinRed] Toda petición falla como sin conexión.
 * @returns {Object} Entorno: `ctx` (globales de panel.js), `elemento(id)`, `fetches`, `reemplazos`...
 */
function cargarPanel(opciones) {
  const o = opciones || {};
  const elementos = new Map();
  const elemento = (id) => {
    if (!elementos.has(id)) elementos.set(id, new Elemento(id));
    return elementos.get(id);
  };
  const fetches = [];
  const reemplazos = [];
  const creados = [];
  const oyentesVentana = {};
  const oyentesDocumento = {};
  const reloj = crearReloj(o.hora);
  const recargas = [];
  const cuerpoDoc = new Elemento('', 'body');
  const session = almacen(o.session);
  const local = almacen(o.local);

  const ubicacion = {
    pathname: '/',
    search: '',
    _hash: o.hash ? (o.hash[0] === '#' ? o.hash : '#' + o.hash) : '',
    get hash() { return this._hash; },
    reload() { recargas.push(this._hash); },
    set hash(v) {
      const nuevo = v[0] === '#' ? v : '#' + v;
      if (nuevo === this._hash) return;
      this._hash = nuevo;
      (oyentesVentana.hashchange || []).forEach((f) => f({}));
    }
  };

  const documento = {
    getElementById: elemento,
    createElement: (etiqueta) => { const e = new Elemento('', etiqueta); creados.push(e); return e; },
    // Como el navegador: un nodo SVG conserva las minúsculas de su etiqueta.
    createElementNS: (ns, etiqueta) => {
      const e = new Elemento('', etiqueta);
      e.tagName = etiqueta;
      e.namespaceURI = ns;
      creados.push(e);
      return e;
    },
    querySelector: () => null,
    querySelectorAll: () => [],
    body: cuerpoDoc,
    addEventListener: (tipo, f) => { (oyentesDocumento[tipo] = oyentesDocumento[tipo] || []).push(f); }
  };

  const respuestaPorDefecto = (url) => {
    if (url.indexOf('/mcp/list_memories') === 0) return { json: { memories: [] } };
    return { json: {} };
  };
  // El canje no pasa por `responder`: casi ninguna prueba va de él y todas las que abren con vale lo
  // necesitan bien.
  const respuestaAlCanje = (opts) => o.canje || { json: { sesion: 'sesion-de-' + JSON.parse(opts.body).vale } };
  const fetchDoble = (url, opts) => {
    fetches.push({ url, opts: opts || {}, hashAlSalir: ubicacion._hash });
    if (o.sinRed) return Promise.reject(new Error('sin red'));
    const r = url === '/api/sesion' ? respuestaAlCanje(opts)
      : (o.responder || respuestaPorDefecto)(url, opts || {}) || respuestaPorDefecto(url);
    const estado = r.status || 200;
    return Promise.resolve({ ok: estado >= 200 && estado < 300, status: estado, json: () => Promise.resolve(r.json) });
  };

  const sandbox = {
    document: documento,
    location: ubicacion,
    history: {
      replaceState: (_a, _b, url) => {
        reemplazos.push(url);
        // Como el navegador: una dirección sin fragmento lo borra de la barra.
        if (url.indexOf('#') === -1) ubicacion._hash = '';
      }
    },
    sessionStorage: session,
    localStorage: local,
    fetch: fetchDoble,
    confirm: () => true,
    // La hora la manda el reloj de la prueba; el resto de `Date` es el de verdad.
    Date: class extends Date { static now() { return reloj.t; } },
    setTimeout: reloj.setTimeout,
    clearTimeout: reloj.clearTimeout,
    console, Promise, Object, Array, JSON, Set, Map, Math, String, Number,
    encodeURIComponent, decodeURIComponent, URLSearchParams
  };
  sandbox.window = sandbox;
  sandbox.globalThis = sandbox;
  sandbox.addEventListener = (tipo, f) => { (oyentesVentana[tipo] = oyentesVentana[tipo] || []).push(f); };
  vm.createContext(sandbox);
  for (const fichero of SCRIPTS_PANEL) {
    vm.runInContext(fs.readFileSync(path.join(RAIZ_PANEL, fichero), 'utf8'), sandbox, { filename: fichero });
  }

  return {
    ctx: sandbox,
    elemento,
    elementos,
    reloj,
    recargas,
    /** `document.body` doble: lo que el bloqueo vacía. */
    cuerpo: cuerpoDoc,
    oyentesVentana,
    oyentesDocumento,
    /** Dispara un evento de la ventana (lo que haría el usuario en la página). */
    dispararVentana: (tipo) => (oyentesVentana[tipo] || []).forEach((f) => f({ type: tipo })),
    dispararDocumento: (tipo) => (oyentesDocumento[tipo] || []).forEach((f) => f({ type: tipo })),
    fetches,
    reemplazos,
    creados,
    session,
    local,
    ubicacion,
    /** Espera a que se vacíen las promesas pendientes (las cargas perezosas son asíncronas). */
    reposo: () => new Promise((r) => setImmediate(r)),
    /** Las llamadas a la API que pidieron el listado de Sparks. */
    peticionesListado: () => fetches.filter((f) => f.url.indexOf('/mcp/list_memories') === 0),
    /** Las llamadas a esa ruta exacta. */
    peticionesA: (ruta) => fetches.filter((f) => f.url === ruta)
  };
}

/**
 * sessionStorage de una pestaña ya abierta con sesión y actividad reciente (marca = la hora de
 * arranque del reloj). Sin la marca el bloqueo trata la pestaña como restaurada de un origen
 * dudoso y la bloquea, así que las pruebas que parten de una pestaña ya abierta la necesitan.
 */
function sesionAbierta(clave) {
  return { 'engram-sesion': clave, 'engram-ultima-actividad': String(RELOJ_INICIAL) };
}

module.exports = { cargarPanel, crearReloj, sesionAbierta, Elemento, RAIZ_PANEL, RELOJ_INICIAL, SCRIPTS_PANEL };
