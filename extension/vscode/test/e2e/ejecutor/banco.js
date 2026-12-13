'use strict';
// El BANCO: lo que el ejecutor necesita para manejar la extensión de verdad desde dentro del
// anfitrión de extensiones, sin tocar el producto. Dueño único de cuatro cosas:
//  1. Cómo se obtiene el objeto de API `vscode` QUE USA LA EXTENSIÓN (no el del script de pruebas).
//  2. Cómo se contestan y registran los diálogos (mostrados, botones, respuestas programadas).
//  3. Cómo se observa lo demás que ve el usuario (terminales reales, canal de salida, progreso, árbol).
//  4. Las esperas con plazo y el registro de lo que pasa.
//
// PORQUÉ hace falta el punto 1: el anfitrión de extensiones entrega a CADA extensión su propio objeto
// `vscode` (su `window` es un objeto distinto por extensión). Sustituir `vscode.window.showXxx` en el
// script de pruebas no afectaría a la extensión. La vía legítima y sin ganchos en el producto: cargar
// `vscode` con un `require` cuyo origen sea un fichero DENTRO de la carpeta de la extensión
// (`Module.createRequire`); el interceptor del anfitrión resuelve por la ruta de quien pide y
// devuelve el mismo objeto cacheado que usa la extensión. Los módulos de la extensión llaman a
// `vscode.window.showXxx(...)` buscando la propiedad en cada llamada, así que lo sustituido surte
// efecto.
const Module = require('module');
const path = require('path');
const fs = require('fs');

/**
 * Crea el banco.
 * @param {object} cfg Configuración que escribió el lanzador (`config-e2e.json`).
 * @returns {Promise<object>} El banco.
 */
async function crearBanco(cfg) {
  const rutas = cfg.rutas;
  const extSrc = (f) => path.join(rutas.extDev, 'src', f);
  const probador = require('vscode'); // el del script de pruebas: solo para comparar identidades
  const api = Module.createRequire(extSrc('extension.js'))('vscode');

  const banco = {
    cfg, api, probador,
    mismoObjetoQueElProbador: api === probador,
    mostrados: [],
    guion: [],
    terminales: [],
    canales: new Map(),
    progresos: [],
    proveedorEstado: null,
    sustituciones: {},
  };

  /** Registro con hora, al fichero del cajón (sobrevive a un cuelgue del anfitrión). */
  banco.log = (msg) => {
    try { fs.appendFileSync(rutas.registro, new Date().toISOString() + ' ' + msg + '\n'); } catch { /* sin registro no se rompe la batería */ }
  };

  /**
   * Espera hasta que `cond()` sea verdadera.
   * @param {() => any} cond Condición (puede ser asíncrona).
   * @param {{ms?: number, cada?: number, que: string}} o Plazo y qué se espera (para el error).
   * @returns {Promise<any>} Lo que devolvió `cond`.
   */
  banco.esperar = async (cond, { ms = 30000, cada = 150, que } = {}) => {
    const limite = Date.now() + ms;
    for (;;) {
      const v = await cond();
      if (v) return v;
      if (Date.now() > limite) throw new Error('plazo agotado (' + ms + ' ms) esperando: ' + que);
      await new Promise((r) => setTimeout(r, cada));
    }
  };
  banco.pausa = (ms) => new Promise((r) => setTimeout(r, ms));

  // ---------------- Diálogos ----------------
  /**
   * Programa una respuesta. Se consulta en orden; la primera que casa se consume (`veces` veces).
   * @param {string|RegExp|Function} cuando Texto contenido en el mensaje, expresión o predicado
   *        sobre la entrada registrada.
   * @param {any} respuesta Valor devuelto al llamante (el texto del botón, `undefined` para
   *        descartar, una lista de Uri para `showOpenDialog`) o función que lo calcula.
   * @param {{veces?: number}} [o]
   */
  banco.guionar = (cuando, respuesta, { veces = 1 } = {}) => {
    banco.guion.push({ cuando, respuesta, veces });
  };
  banco.vaciarGuion = () => { banco.guion.length = 0; };
  const casa = (cuando, e) => (typeof cuando === 'function' ? cuando(e)
    : cuando instanceof RegExp ? cuando.test(e.mensaje || '')
      : String(e.mensaje || '').includes(cuando));
  async function responder(entrada) {
    const i = banco.guion.findIndex((g) => casa(g.cuando, entrada));
    if (i < 0) { entrada.sinGuion = true; return undefined; }
    const g = banco.guion[i];
    if (--g.veces <= 0) banco.guion.splice(i, 1);
    entrada.respuesta = typeof g.respuesta === 'function' ? await g.respuesta(entrada) : g.respuesta;
    return entrada.respuesta;
  }

  function sustituir(objeto, nombre, nuevo) {
    const original = objeto[nombre];
    objeto[nombre] = nuevo;
    if (objeto[nombre] !== nuevo) throw new Error('no se pudo sustituir ' + nombre + ' (objeto de API de solo lectura)');
    banco.sustituciones[nombre] = original;
    return original;
  }

  for (const tipo of ['showInformationMessage', 'showWarningMessage', 'showErrorMessage']) {
    sustituir(api.window, tipo, (mensaje, ...resto) => {
      const opciones = resto.length && resto[0] && typeof resto[0] === 'object' ? resto.shift() : {};
      const entrada = {
        t: Date.now(), tipo: tipo.replace('show', '').replace('Message', ''), mensaje: String(mensaje),
        modal: !!opciones.modal, detalle: opciones.detail,
        botones: resto.map((b) => (typeof b === 'string' ? b : b && b.title)),
      };
      banco.mostrados.push(entrada);
      banco.log('DIALOGO ' + entrada.tipo + (entrada.modal ? ' (modal)' : '') + ': ' + entrada.mensaje + ' [' + entrada.botones.join(' | ') + ']');
      return responder(entrada);
    });
  }
  sustituir(api.window, 'showOpenDialog', (opciones) => {
    const entrada = {
      t: Date.now(), tipo: 'OpenDialog', mensaje: String((opciones && (opciones.title || opciones.openLabel)) || ''),
      modal: true, botones: [], opciones,
    };
    banco.mostrados.push(entrada);
    banco.log('DIALOGO OpenDialog: ' + entrada.mensaje);
    return responder(entrada);
  });
  sustituir(api.window, 'showInputBox', (opciones) => {
    const entrada = { t: Date.now(), tipo: 'InputBox', mensaje: String((opciones && opciones.prompt) || ''), modal: true, botones: [] };
    banco.mostrados.push(entrada);
    return responder(entrada);
  });
  sustituir(api.window, 'showQuickPick', (items, opciones) => {
    const entrada = { t: Date.now(), tipo: 'QuickPick', mensaje: String((opciones && opciones.placeHolder) || ''), modal: true, botones: [] };
    banco.mostrados.push(entrada);
    return responder(entrada);
  });

  // ---------------- Terminales reales (se registran y se delega en la real) ----------------
  // Las terminales de la extensión son una Pseudoterminal propia: no hay shellPath ni código de salida
  // que leer del objeto. Lo que ve el usuario es lo que pinta el pty, y eso es lo que se registra
  // (`salida`): su primera línea es la orden ejecutada y, al acabar el proceso, una línea con el código
  // (`codigo`). Se envuelve `onDidWrite` del pty ANTES de entregárselo a VS Code, que es quien lo
  // suscribe; solo observa y delega.
  const crearTerminalReal = api.window.createTerminal.bind(api.window);
  sustituir(api.window, 'createTerminal', (...args) => {
    const opciones = args[0] && typeof args[0] === 'object' ? args[0] : { name: args[0] };
    const reg = {
      t: Date.now(), nombre: opciones.name, shellPath: opciones.shellPath, shellArgs: opciones.shellArgs,
      cwd: opciones.cwd, esPty: !!opciones.pty, salida: '', term: null, cerrada: false, tCierre: null, codigoAlCerrar: undefined,
    };
    if (opciones.pty) {
      const original = opciones.pty.onDidWrite;
      opciones.pty.onDidWrite = (fn, ...resto) => original((texto) => { reg.salida += texto; return fn(texto); }, ...resto);
    }
    reg.term = crearTerminalReal(...args);
    /** ¿Acabó ya el proceso de la terminal? (línea final del pty, o la terminal se cerró sola). */
    reg.acabado = () => reg.cerrada || /\[El proceso (terminó|se interrumpió)|No se pudo lanzar el proceso/.test(reg.salida);
    /** Código con el que salió el proceso, o `undefined` si no hubo (interrumpido, no se lanzó, aún corre). */
    reg.codigo = () => {
      const m = /\[El proceso terminó con código (-?\d+)\./.exec(reg.salida);
      if (m) return Number(m[1]);
      if (/\[El proceso terminó correctamente\./.test(reg.salida)) return 0;
      return reg.cerrada && reg.codigoAlCerrar === 0 ? 0 : undefined;
    };
    banco.terminales.push(reg);
    banco.log('TERMINAL creada «' + reg.nombre + '» pty=' + reg.esPty);
    return reg.term;
  });
  api.window.onDidCloseTerminal((t) => {
    const reg = banco.terminales.find((x) => x.term === t);
    if (!reg) return;
    reg.cerrada = true;
    reg.tCierre = Date.now();
    reg.codigoAlCerrar = t.exitStatus ? t.exitStatus.code : undefined;
    banco.log('TERMINAL cerrada «' + reg.nombre + '» código=' + reg.codigoAlCerrar + ' salida=' + JSON.stringify(reg.salida.slice(-300)));
  });

  // ---------------- Progreso (lo que ve el usuario en la notificación) ----------------
  const conProgresoReal = api.window.withProgress.bind(api.window);
  sustituir(api.window, 'withProgress', (opciones, tarea) => {
    const reg = { t: Date.now(), titulo: opciones && opciones.title, mensajes: [] };
    banco.progresos.push(reg);
    return conProgresoReal(opciones, (progreso, token) => tarea({
      report: (v) => { if (v && v.message) reg.mensajes.push(v.message); progreso.report(v); },
    }, token));
  });

  // ---------------- Canal de salida de la extensión ----------------
  const crearCanalReal = api.window.createOutputChannel.bind(api.window);
  sustituir(api.window, 'createOutputChannel', (nombre, ...resto) => {
    const canal = crearCanalReal(nombre, ...resto);
    const lineas = [];
    banco.canales.set(nombre, lineas);
    const append = canal.append.bind(canal);
    const appendLine = canal.appendLine.bind(canal);
    canal.append = (s) => { lineas.push(String(s)); return append(s); };
    canal.appendLine = (s) => { lineas.push(String(s)); return appendLine(s); };
    return canal;
  });

  // ---------------- Árbol de Estado ----------------
  // La instancia del proveedor es privada de extension.js. Se la captura envolviendo `refresh` en el
  // PROTOTIPO de la clase: cada `setState`/`setDiario`... ya llama a `refresh`, así que la primera
  // vez que la extensión pinta, el banco guarda la instancia. Solo observa; no cambia lo que hace
  // `refresh`. PORQUÉ se busca el módulo en la caché sin distinguir mayúsculas: el anfitrión carga
  // la extensión con la ruta en la forma de su URI (letra de unidad en minúscula en Windows) y Node
  // distingue mayúsculas en las claves de la caché; un `require` con la ruta del lanzador cargaría
  // una SEGUNDA copia de la clase y el parche no vería nunca la instancia de la extensión.
  // Se llama tras activar la extensión (hasta entonces el módulo no está cargado).
  banco.capturarArbol = () => {
    const meta = extSrc('estadoTree.js').toLowerCase();
    const clave = Object.keys(require.cache).find((k) => k.toLowerCase() === meta);
    if (!clave) throw new Error('el anfitrión no ha cargado estadoTree.js de la extensión');
    const { EstadoTreeProvider } = require.cache[clave].exports;
    if (EstadoTreeProvider.prototype.refresh.observado) return;
    const refreshOriginal = EstadoTreeProvider.prototype.refresh;
    EstadoTreeProvider.prototype.refresh = function refrescarObservado() {
      banco.proveedorEstado = this;
      return refreshOriginal.apply(this, arguments);
    };
    EstadoTreeProvider.prototype.refresh.observado = true;
  };

  const volcar = (n) => ({
    label: String(n.label), descripcion: n.description == null ? undefined : String(n.description),
    ctx: n.contextValue, comando: n.command && n.command.command,
    tooltip: typeof n.tooltip === 'string' ? n.tooltip : undefined,
    hijos: (n._kids || []).map(volcar),
  });
  /** Lo que pinta hoy el árbol de Estado (raíces con sus hijos), como datos planos. */
  banco.arbol = () => (banco.proveedorEstado ? banco.proveedorEstado.getChildren().map(volcar) : null);
  /** Nodos del árbol (los reales, con `_check`, `command`…) por etiqueta, a cualquier profundidad. */
  banco.nodosReales = () => {
    const salida = [];
    const ir = (n) => { salida.push(n); (n._kids || []).forEach(ir); };
    if (banco.proveedorEstado) banco.proveedorEstado.getChildren().forEach(ir);
    return salida;
  };
  /** Una línea por nodo, indentada: lo que se guarda como «mostrado» en el informe. */
  banco.arbolComoTexto = () => {
    const arbol = banco.arbol();
    if (!arbol) return ['(árbol aún no pintado)'];
    const lineas = [];
    const ir = (n, nivel) => {
      lineas.push('  '.repeat(nivel) + n.label + (n.descripcion ? ' · ' + n.descripcion : '') + (n.ctx ? ' {' + n.ctx + '}' : '') + (n.comando ? ' => ' + n.comando : ''));
      n.hijos.forEach((h) => ir(h, nivel + 1));
    };
    arbol.forEach((n) => ir(n, 0));
    return lineas;
  };

  // ---------------- Utilidades de los casos ----------------
  banco.marca = () => banco.mostrados.length;
  /** Resumen legible de los diálogos mostrados desde una marca. */
  banco.mostradoDesde = (marca) => banco.mostrados.slice(marca).map((e) => (
    '[' + e.tipo + (e.modal ? ' modal' : '') + '] ' + e.mensaje
    + (e.detalle ? ' || detalle: ' + String(e.detalle).replace(/\n+/g, ' / ') : '')
    + (e.botones.length ? ' {' + e.botones.join(' | ') + '}' : '')
    + (e.sinGuion ? ' -> (descartado)' : ' -> ' + JSON.stringify(e.respuesta && e.respuesta.map ? e.respuesta.map((u) => u.fsPath) : e.respuesta))));
  banco.ejecutar = (id, ...args) => api.commands.executeCommand(id, ...args);
  banco.ajuste = (clave) => {
    const i = api.workspace.getConfiguration('sugoEngram').inspect(clave);
    return i && i.globalValue;
  };
  banco.uri = (ruta) => api.Uri.file(ruta);

  /**
   * «Publica» una release en el canal local: copia su carpeta a la raíz que sirve el lanzador (que
   * lee del disco en cada petición). Sustituye lo que hubiera publicado.
   * @param {string} origen Carpeta de la release (`latest/` y `download/`).
   */
  banco.publicarRelease = (origen) => {
    banco.retirarRelease();
    fs.cpSync(origen, rutas.canal, { recursive: true });
  };
  /** Deja el canal vacío: toda petición da 404. */
  banco.retirarRelease = () => {
    for (const n of fs.readdirSync(rutas.canal)) fs.rmSync(path.join(rutas.canal, n), { recursive: true, force: true });
  };
  /** Cambia (o quita, con `undefined`) un ajuste global de la extensión; dispara su reinicialización. */
  banco.fijarAjuste = (clave, valor) => api.workspace.getConfiguration('sugoEngram').update(clave, valor, api.ConfigurationTarget.Global);
  /** Líneas del registro de peticiones del canal local (las pide el motor, no la extensión). */
  banco.peticionesAlCanal = () => (fs.existsSync(cfg.registroCanal) ? fs.readFileSync(cfg.registroCanal, 'utf8').split('\n').filter(Boolean) : []);

  /** Espera a que una terminal creada tras `desde` (índice) tenga el proceso terminado y devuelve su registro (`reg.codigo()` da el código). */
  banco.esperarProcesoDeTerminal = async (desde, ms = 180000) => {
    const reg = await banco.esperar(() => banco.terminales[desde], { ms: 30000, que: 'que se cree una terminal' });
    await banco.esperar(() => reg.acabado(), { ms, que: 'que termine el proceso de la terminal «' + reg.nombre + '»' });
    return reg;
  };

  return banco;
}

module.exports = { crearBanco };
