'use strict';
// Smoke test SIN GUI: stubbea el módulo `vscode` (hook de Module._load), carga
// src/extension.js y ejecuta activate() con un contexto falso. Verifica que:
//  1. activate() registra las 3 vistas y los comandos sin lanzar.
//  2. Con el core AUSENTE (ErrorInstalacion / core no encontrado) la extensión
//     no revienta y muestra estado degradado.
//  3. deactivate() no lanza.
// Ejecutar: node extension/vscode/test/smoke.js  → exit 0 si verde.

const Module = require('module');
const path = require('path');
const fs = require('fs');
const os = require('os');

// ---------------- Stub mínimo del API de vscode ----------------
const registered = { commands: [], views: [], webviews: [], webviewPanels: [], statusBars: 0, outputs: [] };

class EventEmitter {
  constructor() { this._l = []; }
  get event() { return (fn) => { this._l.push(fn); return { dispose() {} }; }; }
  fire(v) { for (const fn of this._l) fn(v); }
  dispose() {}
}

class TreeItem {
  constructor(label, collapsibleState) { this.label = label; this.collapsibleState = collapsibleState; }
}
class ThemeIcon { constructor(id, color) { this.id = id; this.color = color; } }
// B3: ThemeColor para el semáforo de salud. El stub solo guarda el id.
class ThemeColor { constructor(id) { this.id = id; } }
class MarkdownString { constructor(v) { this.value = v; } }

// Procesos que el núcleo falso «lanza» para una terminal y terminales que la extensión abre (ver
// `createTerminal` del stub): las pruebas los inspeccionan y los terminan con el código que toque.
const terminalesAbiertas = [];
globalThis.__procesos = [];
globalThis.__nuevoProceso = (ejecutable, args, onSalida) => {
  const pr = { ejecutable, args, onSalida, escrito: [], matado: false };
  pr.fin = new Promise((r) => { pr.terminar = (codigo, error = null) => r({ codigo, error }); });
  pr.escribir = (t) => { pr.escrito.push(t); };
  pr.matar = () => { pr.matado = true; pr.terminar(null); };
  globalThis.__procesos.push(pr);
  return pr;
};
// Espera a que existan `n` procesos lanzados (el pty se abre un turno después de crear la terminal).
const esperarProcesos = async (n) => {
  const limite = Date.now() + 3000;
  while (globalThis.__procesos.length < n && Date.now() < limite) await new Promise((r) => setTimeout(r, 5));
  assert(globalThis.__procesos.length >= n, 'se lanzó el proceso de la terminal (' + globalThis.__procesos.length + ' de ' + n + ')');
};

const vscodeStub = {
  EventEmitter,
  TreeItem,
  ThemeIcon,
  ThemeColor,
  MarkdownString,
  TreeItemCollapsibleState: { None: 0, Collapsed: 1, Expanded: 2 },
  StatusBarAlignment: { Left: 1, Right: 2 },
  ViewColumn: { Beside: -2, One: 1, Active: -1 },
  ProgressLocation: { Notification: 15, Window: 10 }, // F1: withProgress de repararCheck.
  ConfigurationTarget: { Global: 1, Workspace: 2 },
  Uri: { file: (p) => ({ fsPath: p }), joinPath: (u, ...t) => ({ fsPath: path.join(u.fsPath, ...t) }) },
  window: {
    createOutputChannel: (name) => {
      const ch = { name, lines: [], appendLine: (s) => ch.lines.push(s), show() {}, dispose() {}, clear() {} };
      registered.outputs.push(ch);
      return ch;
    },
    createStatusBarItem: () => {
      registered.statusBars++;
      return { text: '', tooltip: '', command: '', show() {}, hide() {}, dispose() {} };
    },
    registerTreeDataProvider: (id, provider) => { registered.views.push({ id, provider }); return { dispose() {} }; },
    // createTreeView (B5): devuelve un TreeView con description escribible + reveal/focus.
    createTreeView: (id, opts) => {
      registered.views.push({ id, provider: opts && opts.treeDataProvider });
      return { description: '', message: '', reveal() { return Promise.resolve(); }, onDidChangeVisibility: () => ({ dispose() {} }), dispose() {} };
    },
    // registerWebviewViewProvider (B4): el buscador es una webview view.
    registerWebviewViewProvider: (id, provider) => { registered.webviews.push({ id, provider }); return { dispose() {} }; },
    // El panel guarda el handler de mensajes y lo que se postea: así un test puede DRIVAR el
    // protocolo del webview (pedir datos, guardar, error) sin GUI. Va a su propio array para no
    // contaminar el recuento de `registerWebviewViewProvider`.
    createWebviewPanel: () => {
      const panel = {
        title: '', reveal() {},
        webview: {
          html: '',
          _handler: null,
          _posted: [],
          cspSource: 'csp-de-prueba',
          asWebviewUri: (u) => 'webview:' + u.fsPath.replace(/\\/g, '/'),
          onDidReceiveMessage(fn) { panel.webview._handler = fn; return { dispose() {} }; },
          postMessage(m) { panel.webview._posted.push(m); return Promise.resolve(true); },
        },
        onDidDispose() { return { dispose() {} }; },
        dispose() {},
      };
      registered.webviewPanels.push(panel);
      return panel;
    },
    // Terminal propia (pty): registra la salida que pinta y si se cerró. `open()` se llama en el turno
    // siguiente, como hace VS Code, para ejercitar que el proceso se lanza al abrirse y no antes.
    createTerminal: (o) => {
      const t = { nombre: o.name, pty: o.pty, salida: '', cerrada: false, show() {}, dispose() { if (!t.cerrada) { t.cerrada = true; o.pty.close(); } } };
      o.pty.onDidWrite((x) => { t.salida += x; });
      o.pty.onDidClose(() => { t.cerrada = true; });
      terminalesAbiertas.push(t);
      setImmediate(() => o.pty.open());
      return t;
    },
    // F1: withProgress ejecuta la tarea y devuelve su resultado (sin GUI).
    withProgress: (_opts, task) => Promise.resolve(task({ report() {} })),
    showInformationMessage: () => Promise.resolve(undefined),
    showWarningMessage: () => Promise.resolve(undefined),
    showErrorMessage: () => Promise.resolve(undefined),
    showInputBox: () => Promise.resolve(undefined),
    showQuickPick: () => Promise.resolve(undefined),
    showOpenDialog: () => Promise.resolve(undefined),
    // Re-chequeo por foco (0.7.1): activate() se suscribe a los cambios de estado de la
    // ventana; el mock registra el listener por si un test quiere simular un foco.
    onDidChangeWindowState: (fn) => { registered.windowStateListeners = registered.windowStateListeners || []; registered.windowStateListeners.push(fn); return { dispose() {} }; },
  },
  workspace: {
    workspaceFolders: undefined,
    getConfiguration: () => ({
      get: () => '',
      inspect: (k) => ({
        globalValue: { projectRoot: EMPTY_ROOT, dbPath: '\\\\servidor\\base.db' }[k],
        workspaceValue: k === 'dbPath' ? 'VALOR-DEL-PROYECTO' : undefined,
      }),
      update: () => Promise.resolve(),
    }),
    onDidChangeConfiguration: () => ({ dispose() {} }),
  },
  commands: {
    registerCommand: (id, fn) => { registered.commands.push({ id, fn }); return { dispose() {} }; },
    executeCommand: () => Promise.resolve(),
  },
};

// Hook: intercepta require('vscode') y lo resuelve al stub.
const origLoad = Module._load;
Module._load = function (request, parent, isMain) {
  if (request === 'vscode') return vscodeStub;
  return origLoad.call(this, request, parent, isMain);
};

// ---------------- Fixture: core FALSO que lanza ErrorInstalacion ----------------
// Montamos un árbol temporal .../fake/vscode (extensionPath) con hermano
// .../fake/core/index.js exportando un EngramCore cuyo init() lanza ErrorInstalacion,
// para ejercitar la rama de "instalación no detectada" del extension.js.
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'engram-vsx-'));
// Limpieza en CUALQUIER salida: `assert` y los fallos acaban con process.exit(1), que se saltaba el
// borrado del final y dejaba una carpeta engram-vsx-* por cada fallo (causa raíz de los residuos del
// temporal). El gancho `exit` corre también en ese caso; solo borra lo creado aquí (`tmp`).
process.on('exit', () => { try { fs.rmSync(tmp, { recursive: true, force: true, maxRetries: 5 }); } catch { /* sin permisos: se verá en el temporal */ } });
const fakeVscodeDir = path.join(tmp, 'vscode');
const fakeCoreDir = path.join(tmp, 'core');
const EMPTY_ROOT = path.join(tmp, 'proyecto-vacio');
fs.mkdirSync(fakeVscodeDir, { recursive: true });
fs.mkdirSync(fakeCoreDir, { recursive: true });
fs.mkdirSync(EMPTY_ROOT, { recursive: true });
fs.writeFileSync(path.join(fakeCoreDir, 'index.js'), `
import { EventEmitter } from 'events';
export class ErrorInstalacion extends Error { constructor(m, code){ super(m); this.code = code || 'no_instalado'; } }
export class EngramCore extends EventEmitter {
  constructor(opts){ super(); this._opts = opts; }
  get instalado(){ return false; }
  get projectRoot(){ return this._opts && this._opts.projectRoot; }
  get estado(){ return { instalado:false }; }
  async init(){ throw new ErrorInstalacion('sin instalación en el dir vacío', 'no_instalado'); }
  iniciarPolling(){} pararPolling(){}
  async cerrar(){}
}
`);

// ---------------- Contexto falso de extensión ----------------
const memoriaGlobal = new Map(); // globalState falso: respaldo del interruptor de avanzadas (0.9.0).
const context = {
  extensionPath: fakeVscodeDir,
  extensionUri: { fsPath: fakeVscodeDir },
  extension: { packageJSON: { version: '0.2.0' } }, // B6: versión propia para el auto-update.
  subscriptions: [],
  globalState: {
    get: (k, def) => (memoriaGlobal.has(k) ? memoriaGlobal.get(k) : def),
    update: (k, v) => { memoriaGlobal.set(k, v); return Promise.resolve(); },
  },
};

// ---------------- Ejecutar activate / deactivate ----------------
function assert(cond, msg) { if (!cond) { console.error('❌ ' + msg); process.exit(1); } console.log('✅ ' + msg); }

// Espera activa a una condición real (nunca un sleep a ciegas): falla con `que` si no llega a tiempo.
async function esperarSmoke(cond, que, ms = 3000) {
  for (const limite = Date.now() + ms; !cond();) {
    if (Date.now() > limite) { console.error('❌ no llegó a tiempo: ' + que); process.exit(1); }
    await new Promise((r) => setTimeout(r, 10));
  }
}

(async () => {
  let ext;
  try {
    ext = require(path.join(__dirname, '..', 'src', 'extension.js'));
  } catch (e) {
    console.error('❌ no se pudo cargar extension.js:', e.stack || e);
    process.exit(1);
  }

  const informados = [];
  const origInformar = vscodeStub.window.showInformationMessage;
  vscodeStub.window.showInformationMessage = (m) => { informados.push(m); return Promise.resolve(undefined); };
  const advertidos = [];
  const origAdvertir = vscodeStub.window.showWarningMessage;
  vscodeStub.window.showWarningMessage = (m) => { advertidos.push(m); return Promise.resolve(undefined); };

  try {
    await ext.activate(context);
  } catch (e) {
    console.error('❌ activate() lanzó:', e.stack || e);
    process.exit(1);
  }
  assert(true, 'activate() no lanzó');
  vscodeStub.window.showInformationMessage = origInformar;
  vscodeStub.window.showWarningMessage = origAdvertir;
  assert(advertidos.filter((m) => /no se usa sugoEngram\.dbPath/.test(m)).length === 1,
    'una ruta del usuario que no se admite se avisa en pantalla una vez');
  const ignorados = informados.filter((m) => /se ignora sugoEngram\.dbPath/.test(m));
  assert(ignorados.length === 1 && !ignorados[0].includes('VALOR-DEL-PROYECTO'),
    'un ajuste de ruta puesto por el proyecto se avisa una vez, sin enseñar su valor');

  // Dar tiempo al init async del core (import dinámico + init).
  await new Promise((r) => setTimeout(r, 300));

  // 0.8.0: la vista «Sparks» del lateral se retiró (gestión de Sparks = Panel local).
  assert(registered.views.length === 2, `registra 2 tree-views (got ${registered.views.length})`);
  const viewIds = registered.views.map((v) => v.id).sort();
  assert(
    ['engramPrefs', 'engramStatus'].every((id) => viewIds.includes(id)),
    'registra engramStatus/engramPrefs'
  );
  assert(!viewIds.includes('engramSparks'), 'ya NO registra la vista engramSparks (0.8.0)');
  // B4: el buscador es una webview view registrada aparte.
  assert(registered.webviews.length === 1, `registra 1 webview view (got ${registered.webviews.length})`);
  assert(registered.webviews[0].id === 'engramBuscar', 'registra la webview view engramBuscar');

  const cmdIds = registered.commands.map((c) => c.id);
  const esperados = [
    'sugoEngram.refrescar', 'sugoEngram.doctor', 'sugoEngram.daemonStart', 'sugoEngram.daemonStop',
    'sugoEngram.abrirPanel', 'sugoEngram.abrirGrafo', 'sugoEngram.recall', 'sugoEngram.sparkDetalle',
    'sugoEngram.prefNueva', 'sugoEngram.prefEditar', 'sugoEngram.prefBorrar',
    'sugoEngram.serviceStatus',
    // v0.8.1: reinicio completo del daemon (remedio del aviso de deriva de versión).
    'sugoEngram.reiniciarDaemon',
    // v0.2.0: filtros por vista (B5), auto-update (B6). 0.8.0: los comandos de la vista
    // Sparks (filtrarSparks, compartirSpark/retirarSpark, compartirTopic) murieron con ella.
    'sugoEngram.filtrarEstado', 'sugoEngram.filtrarPrefs',
    // Primera instalación desde la semilla de la VSIX (el comando solo delega en instalacion.js).
    'sugoEngram.instalar',
    // v0.3.0: reparación de checks de health (F1) + editor de preferencias (F2).
    'sugoEngram.repararCheck', 'sugoEngram.prefsEditor',
    // v0.3.1: botón «Quitar filtro» por vista (C).
    'sugoEngram.limpiarFiltroEstado', 'sugoEngram.limpiarFiltroPrefs',
    // v0.4.0: gestión del servicio del SO (M5).
    'sugoEngram.servicioInstalar', 'sugoEngram.servicioReiniciar', 'sugoEngram.servicioDesinstalar',
    // v0.6.0: actualización del motor + editor de ajustes (.env).
    'sugoEngram.actualizarMotor', 'sugoEngram.buscarActualizacionMotor', 'sugoEngram.ajustesMotor',
    // Recuperar una actualización cortada (banner del diario).
    'sugoEngram.recuperarActualizacion',
  ];
  for (const id of esperados) assert(cmdIds.includes(id), `registra comando ${id}`);

  // 0.8.0: comandos que murieron con la vista «Sparks» del lateral — no deben quedar registrados.
  const retirados = [
    'sugoEngram.sparksPagina', 'sugoEngram.filtrarSparks', 'sugoEngram.limpiarFiltroSparks',
    'sugoEngram.compartirSpark', 'sugoEngram.retirarSpark', 'sugoEngram.compartirTopic',
    // Una sola versión para todo: ya no hay comprobación aparte de la extensión (buscaba VSIX en el repo).
    'sugoEngram.buscarActualizacion',
  ];
  for (const id of retirados) assert(!cmdIds.includes(id), `ya NO registra el comando ${id} (retirado)`);

  assert(registered.statusBars === 1, 'crea 1 status bar item');

  // El estado degradado no debe reventar al invocar comandos que requieren core.
  const refrescar = registered.commands.find((c) => c.id === 'sugoEngram.refrescar');
  try { await refrescar.fn(); } catch (e) { console.error('❌ refrescar lanzó:', e); process.exit(1); }
  assert(true, 'comando refrescar tolera core ausente');

  const doctor = registered.commands.find((c) => c.id === 'sugoEngram.doctor');
  try { await doctor.fn(); } catch (e) { console.error('❌ doctor lanzó:', e); process.exit(1); }
  assert(true, 'comando doctor (core ausente) no revienta la extensión');

  // B5: filtrar tolera InputBox cancelado (showInputBox del stub → undefined). Se ejercita
  // sobre la vista Estado (la de Sparks se retiró en 0.8.0; el mecanismo de filtro es común).
  const filtrar = registered.commands.find((c) => c.id === 'sugoEngram.filtrarEstado');
  try { await filtrar.fn(); } catch (e) { console.error('❌ filtrarEstado lanzó:', e); process.exit(1); }
  assert(true, 'comando filtrarEstado tolera cancelación del InputBox');

  // C: activar filtro con valor y luego quitarlo no lanza (setContext vía executeCommand).
  // Sobrescribimos showInputBox para que devuelva un texto real y el filtro quede activo.
  const origInput = vscodeStub.window.showInputBox;
  vscodeStub.window.showInputBox = () => Promise.resolve('arquitectura');
  try { await filtrar.fn(); } catch (e) { console.error('❌ filtrarEstado (con valor) lanzó:', e); process.exit(1); }
  vscodeStub.window.showInputBox = origInput;
  assert(true, 'comando filtrarEstado activa filtro sin lanzar');
  for (const id of ['sugoEngram.limpiarFiltroEstado', 'sugoEngram.limpiarFiltroPrefs']) {
    const cmd = registered.commands.find((c) => c.id === id);
    try { await cmd.fn(); } catch (e) { console.error(`❌ ${id} lanzó:`, e); process.exit(1); }
    assert(true, `comando ${id} quita el filtro sin lanzar`);
  }

  // Panel embebido: abrirPanel ahora exige core (requireCore) → con core ausente el guard
  // captura y no revienta (antes abría una terminal sin core; ahora embebe el panel REST).
  const abrirPanel = registered.commands.find((c) => c.id === 'sugoEngram.abrirPanel');
  try { await abrirPanel.fn(); } catch (e) { console.error('❌ abrirPanel lanzó:', e); process.exit(1); }
  assert(true, 'comando abrirPanel tolera core ausente');

  // F1: repararCheck con core ausente (requireCore falla dentro del guard) no revienta.
  const reparar = registered.commands.find((c) => c.id === 'sugoEngram.repararCheck');
  try { await reparar.fn({ _check: { fix: { kind: 'tool', value: 'repair', label: 'x' } } }); }
  catch (e) { console.error('❌ repararCheck lanzó:', e); process.exit(1); }
  assert(true, 'comando repararCheck tolera core ausente');

  // F2: prefsEditor con core ausente (requireCore falla dentro del guard) no revienta.
  const prefsEditor = registered.commands.find((c) => c.id === 'sugoEngram.prefsEditor');
  try { await prefsEditor.fn(); } catch (e) { console.error('❌ prefsEditor lanzó:', e); process.exit(1); }
  assert(true, 'comando prefsEditor tolera core ausente');

  // M5: los comandos de servicio del SO no revientan (core ausente / diálogo cancelado).
  for (const id of ['sugoEngram.servicioInstalar', 'sugoEngram.servicioReiniciar', 'sugoEngram.servicioDesinstalar']) {
    const cmd = registered.commands.find((c) => c.id === id);
    try { await cmd.fn(); } catch (e) { console.error(`❌ ${id} lanzó:`, e); process.exit(1); }
    assert(true, `comando ${id} tolera core ausente / cancelación`);
  }

  // v0.8.1: reiniciarDaemon exige core (requireCore) → con core ausente el guard captura y no revienta.
  const reiniciar = registered.commands.find((c) => c.id === 'sugoEngram.reiniciarDaemon');
  try { await reiniciar.fn(); } catch (e) { console.error('❌ reiniciarDaemon lanzó:', e); process.exit(1); }
  assert(true, 'comando reiniciarDaemon tolera core ausente');

  // v0.6.0: comandos de actualización del motor + ajustes (.env) no revientan con core
  // ausente / diálogo cancelado. buscarActualizacionMotor no lanza nada sin instalación
  // (la comprobación es del ejecutable, vía core.comprobarMotor).
  for (const id of ['sugoEngram.actualizarMotor', 'sugoEngram.buscarActualizacionMotor', 'sugoEngram.ajustesMotor']) {
    const cmd = registered.commands.find((c) => c.id === id);
    try { await cmd.fn(); } catch (e) { console.error(`❌ ${id} lanzó:`, e); process.exit(1); }
    assert(true, `comando ${id} tolera core ausente / cancelación`);
  }

  // Unidad: el escritor del .env tiene UN dueño (el motor, por admin.envSet): la extensión ya no
  // lleva su propia copia (patchEnvVar/removeEnvVar se retiraron; el escritor se prueba en el motor
  // y la escritura por IPC en extension/core/test/core.test.js).
  {
    const util = require(path.join(__dirname, '..', 'src', 'util'));
    assert(util.patchEnvVar === undefined && util.removeEnvVar === undefined,
      'util ya no exporta un segundo escritor del .env');
  }

  // ── Ajustes del motor (0.9.0): helpers PUROS de la vista sobre el shape que sirve el motor ──
  // Sustituye a las pruebas de parseEnvCatalog/parseEnvValues, muertas con el parseo de
  // .env.example: el catálogo lo sirve ahora el motor por IPC (admin.env) y aquí solo se decide
  // qué se enseña y qué se deja tocar.
  {
    const vista = require(path.join(__dirname, '..', 'media', 'envEditor.webview.js'));

    // Muestra con los tres niveles de edición, un secreto y un enum con sus explicaciones.
    const vars = [
      { key: 'ENGRAM_RERANKER', label: 'Reranker', group: 'reranker', type: 'bool', edicion: 'libre', sensible: false, default: false, descripcion: 'Reordena el tramo de precisión.' },
      { key: 'ENGRAM_GPU', label: 'GPU', group: 'embebedor / GPU', type: 'enum', edicion: 'libre', sensible: false, default: 'off', descripcion: 'Dónde corre el embebedor.', enumValues: ['off', 'vulkan'], enumDescripciones: { off: 'Todo en CPU.', vulkan: 'Cualquier GPU con controlador Vulkan.' } },
      { key: 'ENGRAM_FULL_LIMIT', label: 'Sparks completos', group: 'recall', type: 'int', edicion: 'avanzada', sensible: false, default: 5, min: 0, max: 100, descripcion: 'Render escalonado.' },
      { key: 'ENGRAM_ADAPTIVE_RENDER', label: 'Render adaptativo', group: 'recall', type: 'bool', edicion: 'motor', sensible: false, default: false, descripcion: 'Lo calibra el canary.' },
      { key: 'ENGRAM_HIVE_ID_TOKEN', label: 'Token de colmena', group: 'colmena', type: 'secret', edicion: 'libre', sensible: true, default: null, descripcion: 'Credencial del nodo.' },
    ];

    // Sin búsqueda y con el interruptor apagado: SOLO las de nivel libre (incluido el secreto,
    // que se ve pero no se edita). Es la pantalla con la que se abre el editor.
    const libres = vista.filtrar(vars, '', false);
    assert(libres.length === 3 && libres.every((v) => v.edicion === 'libre'),
      `filtrar sin búsqueda muestra solo el nivel libre (got ${libres.length})`);

    // Con el interruptor encendido entran también avanzadas y motor.
    assert(vista.filtrar(vars, '', true).length === 5, 'el interruptor de avanzadas destapa las 5');

    // Con búsqueda se busca en TODAS sin importar el nivel: esconder un resultado por ser del
    // motor sería mentir por omisión cuando lo que se quiere es diagnosticar.
    const porMotor = vista.filtrar(vars, 'canary', false);
    assert(porMotor.length === 1 && porMotor[0].key === 'ENGRAM_ADAPTIVE_RENDER',
      'la búsqueda alcanza también a las variables del motor con el interruptor apagado');

    // La búsqueda indexa los valores del enum y sus explicaciones: «vulkan» encuentra ENGRAM_GPU.
    const porOpcion = vista.filtrar(vars, 'vulkan', false);
    assert(porOpcion.length === 1 && porOpcion[0].key === 'ENGRAM_GPU',
      'la búsqueda encuentra una variable por el texto de una de sus opciones');

    // Lista blanca de edición: el secreto y el nivel motor NO se editan; un nivel desconocido
    // (catálogo nuevo, extensión vieja) cae del lado seguro.
    const porClave = Object.fromEntries(vars.map((v) => [v.key, v]));
    assert(vista.esEditable(porClave.ENGRAM_RERANKER) === true, 'una variable libre es editable');
    assert(vista.esEditable(porClave.ENGRAM_FULL_LIMIT) === true, 'una avanzada es editable (con aviso)');
    assert(vista.esEditable(porClave.ENGRAM_ADAPTIVE_RENDER) === false, 'una del motor NO es editable');
    assert(vista.esEditable(porClave.ENGRAM_HIVE_ID_TOKEN) === false, 'un secreto NO es editable');
    assert(vista.esEditable({ key: 'X', edicion: 'nivel-que-no-existe', sensible: false }) === false,
      'un nivel de edición desconocido cae del lado seguro (solo lectura)');

    // Default legible: `defaultTexto` manda cuando el default no es un valor fijo.
    assert(vista.textoDefault(porClave.ENGRAM_RERANKER) === 'desactivado', 'el default de un bool se dice en palabras');
    assert(vista.textoDefault(porClave.ENGRAM_FULL_LIMIT) === '5', 'el default de un numérico se muestra tal cual');
    assert(vista.textoDefault({ type: 'int', default: 0, defaultTexto: 'se deriva de los anclajes' }) === 'se deriva de los anclajes',
      'defaultTexto gana cuando el default no es un valor fijo');
    assert(vista.textoDefault({ type: 'string', default: null }) === 'sin valor', 'sin default se dice «sin valor»');

    // Orden de grupos: el del catálogo primero; un grupo que el catálogo no declare va al final
    // (estrenar grupo en el motor no puede esconder variables en una extensión vieja).
    const orden = vista.ordenGrupos(['recall', 'reranker'], vars);
    assert(orden[0] === 'recall' && orden[1] === 'reranker' && orden.indexOf('colmena') > 1,
      'ordenGrupos respeta el orden del catálogo y manda los grupos desconocidos al final');

    // Vaciar el campo = retirar el ajuste (value null en el contrato del motor).
    assert(vista.valorAEnviar('  ') === null && vista.valorAEnviar(' 7 ') === '7',
      'un campo vacío se traduce a «retirar el ajuste» y el resto se recorta');
  }

  // ── Ajustes del motor: contrato del webview (datos → guardar → filas/error) ────────
  {
    const { EnvEditorPanel } = require(path.join(__dirname, '..', 'src', 'envEditor'));
    const antes = registered.webviewPanels.length;

    const fila = { key: 'ENGRAM_GPU', type: 'enum', edicion: 'libre', group: 'embebedor / GPU', sensible: false, source: 'env-file', fileValue: 'cuda', valorActual: 'cuda', pendingRestart: true };
    const llamadas = { guardar: [], avanzadas: [] };

    EnvEditorPanel.show(
      { vars: [Object.assign({}, fila, { fileValue: null, source: 'default', valorActual: 'off', pendingRestart: false })], grupos: ['embebedor / GPU'], envPath: '/tmp/.env', avanzadas: false },
      {
        onGuardar: async (cambios) => { llamadas.guardar.push(cambios); return [fila]; },
        onAvanzadas: (v) => { llamadas.avanzadas.push(v); },
      },
    );
    const panel = registered.webviewPanels[registered.webviewPanels.length - 1];
    assert(registered.webviewPanels.length === antes + 1 && /id="listado"/.test(panel.webview.html),
      'EnvEditorPanel pinta el esqueleto de la página (la lista la construye el script con el DOM)');
    assert(!/ENGRAM_GPU/.test(panel.webview.html),
      'el HTML no interpola el catálogo: los datos viajan por postMessage (nada que escapar)');

    // (1) El script pide los datos al arrancar (evita la carrera del webview vacío).
    await panel.webview._handler({ type: 'listo' });
    const datos = panel.webview._posted.find((m) => m.type === 'datos');
    assert(datos && datos.vars.length === 1 && datos.envPath === '/tmp/.env',
      'ante «listo» el host manda el catálogo, los grupos y la ruta del .env');

    // (2) Guardar: un cambio por llamada, y la fila FRESCA del motor vuelve al webview.
    await panel.webview._handler({ type: 'guardar', cambios: [{ key: 'ENGRAM_GPU', value: 'cuda' }] });
    const filas = panel.webview._posted.find((m) => m.type === 'filas');
    assert(llamadas.guardar.length === 1 && llamadas.guardar[0][0].value === 'cuda',
      'onGuardar recibe el cambio tal cual (value null = retirar el ajuste)');
    assert(filas && filas.vars[0].fileValue === 'cuda',
      'la fila fresca que devuelve el motor se reenvía al webview para repintar solo esa fila');

    // (3) Un rechazo del motor (403 del nivel motor, daemon caído…) se enseña con SU mensaje y
    //     libera la fila, en vez de dejar el control colgado o reventar la extensión.
    EnvEditorPanel._current._cb.onGuardar = async () => { throw new Error('ENGRAM_ADAPTIVE_RENDER la gobierna el motor'); };
    await panel.webview._handler({ type: 'guardar', cambios: [{ key: 'ENGRAM_ADAPTIVE_RENDER', value: '1' }] });
    const err = panel.webview._posted.find((m) => m.type === 'error');
    assert(err && /gobierna el motor/.test(err.message) && err.keys[0] === 'ENGRAM_ADAPTIVE_RENDER',
      'un rechazo del motor viaja al webview con su mensaje y la clave afectada');

    // (4) El interruptor de avanzadas se recuerda FUERA del webview (globalState del host).
    await panel.webview._handler({ type: 'avanzadas', valor: true });
    assert(llamadas.avanzadas.length === 1 && llamadas.avanzadas[0] === true,
      'el interruptor de avanzadas se delega al host para recordarlo entre sesiones');

    EnvEditorPanel._current = null; // el stub no dispara onDidDispose: se suelta el singleton a mano.
  }

  // ── Unidad: fmtEdad (util) — formateador PURO de la edad de una foto (0.8.2) ──
  {
    const { fmtEdad } = require(path.join(__dirname, '..', 'src', 'util'));
    assert(fmtEdad(0) === '0s' && fmtEdad(12_400) === '12s' && fmtEdad(59_999) === '59s',
      'fmtEdad: por debajo del minuto va en segundos');
    assert(fmtEdad(60_000) === '1min' && fmtEdad(4 * 60_000 + 30_000) === '4min' && fmtEdad(3_599_999) === '59min',
      'fmtEdad: del minuto a la hora va en minutos');
    assert(fmtEdad(3_600_000) === '1h' && fmtEdad(36 * 3_600_000) === '36h',
      'fmtEdad: desde la hora va en horas (sin escalar a días: menos unidades, menos ambigüedad)');
    assert(fmtEdad(null) === '—' && fmtEdad(-1) === '—' && fmtEdad('x') === '—',
      'fmtEdad: entrada no válida o negativa → «—» (nunca un número absurdo)');
  }

  // ── Unidad: estadoTree — Entorno y Servicio con SALIDA REAL del ejecutable de Rust ──
  // Las capturas de `engram doctor --json` y `engram servicio status --json` (core/test/fixtures,
  // sin rutas de máquina) pasan por el normalizador del core (único dueño de las claves) y el árbol
  // las pinta. Si el ejecutable cambia una clave o la vista lee una que no existe, esto cae.
  {
    const { normalizarDoctor, normalizarServicio } = await import(
      require('url').pathToFileURL(path.join(__dirname, '..', '..', 'core', 'formas.js')).href);
    const fx = (n) => JSON.parse(fs.readFileSync(path.join(__dirname, '..', '..', 'core', 'test', 'fixtures', n), 'utf8'));
    const { EstadoTreeProvider } = require(path.join(__dirname, '..', 'src', 'estadoTree'));
    const p = new EstadoTreeProvider();
    p.setState({ instalado: true, daemonVivo: false, projectRoot: EMPTY_ROOT, status: {} });
    p.setDoctor(normalizarDoctor(fx('doctor-rust.json')));
    p.setService(normalizarServicio(fx('servicio-rust.json')));
    const raices = p._roots();
    const servicioNodo = raices.find((n) => n.label === 'Servicio del SO');
    assert(servicioNodo && servicioNodo.description === 'instalado · parado',
      `estadoTree: servicio real → «instalado · parado» (got «${servicioNodo && servicioNodo.description}»)`);
    assert(/Run de HKCU/.test(servicioNodo.tooltip.value) && /arranque al logon/.test(servicioNodo.tooltip.value),
      'estadoTree: el tooltip del servicio cuenta el mecanismo real (clave Run) y el detalle del ejecutable');
    assert(!/schtasks/.test(servicioNodo.tooltip.value), 'estadoTree: el tooltip del servicio ya no habla de schtasks');
    const entorno = raices.find((n) => n.label === 'Entorno técnico');
    assert(entorno, 'estadoTree: con doctor real aparece el nodo «Entorno técnico»');
    const hijo = (etiqueta) => entorno._kids.find((k) => k.label === etiqueta);
    assert(hijo('engram_version').description === '4.22.1', 'estadoTree: versión del motor del doctor real');
    assert(hijo('embedding_backend').description === 'qwen-gguf', 'estadoTree: backend del doctor real');
    assert(hijo('Dispositivo').description === 'cpu', 'estadoTree: dispositivo efectivo (accelerators.plan.effective)');
    assert(/RTX 4070 Ti SUPER · 16375 MB/.test(hijo('GPU').description), 'estadoTree: GPU con modelo y VRAM');
    assert(/^error: no existe la base/.test(hijo('Corpus').description),
      'estadoTree: corpus_status {error} se pinta como error, no como 0 memorias');
    assert(entorno._kids.some((k) => k.label === 'recomendación' && /GPU detectada/.test(k.description)),
      'estadoTree: la recomendación del doctor sale a primer nivel');
    const mas = hijo('Más detalles')._kids.map((k) => k.label);
    assert(['platform', 'runtime', 'gguf_path', 'cuda_driver_version'].every((k) => mas.includes(k)),
      `estadoTree: «Más detalles» trae plataforma, runtime, GGUF y driver CUDA (got ${mas.join(',')})`);
    // Corpus con datos (forma de diagnostico.rs): el resumen del nodo cambia a cobertura.
    const conDatos = fx('doctor-rust.json');
    conDatos.corpus_status = { total_memories: 120, has_lesson_vectors: 114, coverage_percent: 95 };
    p.setDoctor(normalizarDoctor(conDatos));
    const e2 = p._roots().find((n) => n.label === 'Entorno técnico');
    assert(e2.description === 'cobertura 95%' && e2._kids.find((k) => k.label === 'Corpus').description === '120 memorias · 95% dual',
      'estadoTree: corpus con cifras → «cobertura 95%» y «120 memorias · 95% dual»');
  }


  // ── Unidad: estadoTree — sello de frescura del health y resumen de fuente única (0.8.2) ──
  // El provider es DI puro (no llama al core): se le inyecta el informe con setHealth y se
  // inspecciona el nodo que pinta. Cubre el caso real 28-07-2026 (árbol con foto vieja vs
  // panel re-medido en vivo): la foto DEBE decir cuándo se midió.
  {
    const { EstadoTreeProvider } = require(path.join(__dirname, '..', 'src', 'estadoTree'));
    const p = new EstadoTreeProvider();

    // (1) Sin informe: nodo «sin ejecutar» y sin sello (nada que fechar).
    assert(p._healthTs === null, 'estadoTree: arranca sin sello de hora del health');
    const vacio = p._healthNode();
    assert(vacio.description === 'sin ejecutar' && !/medido hace/.test(vacio.description),
      'estadoTree: sin informe el nodo sigue en «sin ejecutar» (sin edad)');

    // (2) setHealth SELLA la hora de la medición.
    const t0 = Date.now();
    p.setHealth({ ok: true, summary: 'OK con 1 aviso(s) menor(es): Espejo de preferencias', checks: [
      { id: 'a', label: 'A', status: 'ok' },
      { id: 'b', label: 'Espejo de preferencias', status: 'warn' },
    ] });
    assert(typeof p._healthTs === 'number' && p._healthTs >= t0,
      'estadoTree: setHealth sella la hora de la medición (_healthTs)');

    // (3) El nodo pinta el resumen DEL MOTOR + la edad de la foto.
    const fresco = p._healthNode();
    assert(/^OK con 1 aviso\(s\) menor\(es\): Espejo de preferencias · medido hace 0s$/.test(fresco.description),
      `estadoTree: description = resumen del motor + «· medido hace 0s» (got «${fresco.description}»)`);
    assert(fresco.iconPath && fresco.iconPath.id === 'warning' && fresco.iconPath.color.id === 'charts.yellow',
      'estadoTree: el semáforo sigue saliendo de fails/warns de los checks (aviso → ámbar)');
    assert(/Medido hace \*\*0s\*\*/.test(fresco.tooltip.value) && /recuperar el foco/.test(fresco.tooltip.value),
      'estadoTree: el tooltip explicita que es una FOTO y cómo se refresca');

    // (4) Foto VIEJA: la edad escala (se envejece el sello, que es el mecanismo que se prueba).
    p._healthTs = Date.now() - 90 * 60 * 1000;
    assert(/· medido hace 1h$/.test(p._healthNode().description),
      'estadoTree: una foto de hace 90 min se anuncia como «medido hace 1h»');

    // (5) FIX 3: el resumen tiene UNA fuente (el motor). Sin summary, fallback INERTE — el
    // árbol NO vuelve a recalcular «N fallo(s)/N aviso(s)» duplicando health.js:347.
    p.setHealth({ ok: false, checks: [{ id: 'c', label: 'C', status: 'fail' }] });
    const sinResumen = p._healthNode();
    assert(/^— · medido hace 0s$/.test(sinResumen.description),
      `estadoTree: sin summary el fallback es inerte («—»), sin recálculo local (got «${sinResumen.description}»)`);
    assert(sinResumen.iconPath.id === 'error' && sinResumen.iconPath.color.id === 'charts.red',
      'estadoTree: el semáforo rojo sí sale de los checks (fail) aunque el resumen sea inerte');

    // (6) setHealth(null) limpia el sello: sin foto no hay edad que mostrar.
    p.setHealth(null);
    assert(p._healthTs === null && p._healthNode().description === 'sin ejecutar',
      'estadoTree: setHealth(null) limpia el sello y vuelve a «sin ejecutar»');

    // (7) Un informe SIN checks conserva el aviso «sin checks» (no lo tapa la edad).
    p.setHealth({ ok: true, summary: 'X', checks: [] });
    assert(/^sin checks · medido hace 0s$/.test(p._healthNode().description),
      'estadoTree: informe sin checks → «sin checks» + edad');
  }

  // ── Listener de foco: dos throttles independientes conviviendo (0.8.2) ────────
  // El listener pasó de un `return` temprano único a dos ramas con umbral propio (health
  // 5 min, updates 4 h). Aquí solo se comprueba que ninguna combinación LANZA: los dos
  // umbrales están recién armados en activate(), así que en este disparo ambas ramas se
  // saltan — el valor del check es cazar una regresión del control de flujo (un throw en
  // el listener de la ventana rompería la extensión en silencio en cada Alt+Tab).
  {
    const listeners = registered.windowStateListeners || [];
    assert(listeners.length >= 1, 'activate() registra el listener de onDidChangeWindowState');
    for (const fn of listeners) {
      try { fn({ focused: false }); fn({ focused: true }); }
      catch (e) { console.error('❌ el listener de foco lanzó:', e.stack || e); process.exit(1); }
    }
    assert(true, 'el listener de foco tolera focused true/false sin lanzar (throttles armados)');
  }

  // NOTA (0.8.0): el bloque de test de sparksTree.js (paginación del árbol) se retiró junto con
  // el fichero — la gestión de Sparks vive ahora en el Panel local (web/panel), con su propio test.

  // ── Fase 2: núcleo FALSO que SÍ inicializa (instalación válida) ──────────────────────────────
  // Cubre lo que la extensión hace con el ejecutable y el motor cuando hay instalación: el servicio
  // del SO se lanza EN UNA TERMINAL cuyo proceso es el propio ejecutable (sin cadena de shell),
  // activar el REST escribe el .env por admin.envSet (no por un escritor propio) y ubicar una
  // instalación se valida por bin/engram. El núcleo real (puente, demonio) se prueba en
  // extension/core/test; aquí solo el cableado de la extensión.
  {
    const http = require('node:http');
    const ext2 = path.join(tmp, 'ext2');
    fs.mkdirSync(path.join(ext2, 'vscode'), { recursive: true });
    fs.mkdirSync(path.join(ext2, 'core'), { recursive: true });
    fs.writeFileSync(path.join(ext2, 'core', 'package.json'), '{"type":"module"}');
    fs.writeFileSync(path.join(ext2, 'core', 'index.js'), `
import { EventEmitter } from 'events';
export class ErrorInstalacion extends Error {}
export const rutaEjecutable = (raiz) => raiz + '/bin/engram';
export const rutaSemilla = (ep) => ep + '/motor/engram';
export async function carpetaPorDefecto(semilla) {
  globalThis.__semillaPreguntada = semilla;
  return globalThis.__carpetaDefecto === undefined ? null : globalThis.__carpetaDefecto;
}
export async function hallarInstalacionesNode(semilla) {
  globalThis.__semillaHallar = semilla;
  if (globalThis.__hallazgoFalla) throw new Error('fallo de lanzamiento');
  return globalThis.__hallazgo === undefined ? null : globalThis.__hallazgo;
}
export async function detectarInstalacion() { return null; }
// Dueño real de «qué es una raíz válida» (el core): extension.js se lo pregunta desde que un ajuste
// projectRoot inválido cae a la detección. Sin esta exportación inicializarCore lanzaba antes de
// construir el núcleo y la terminal nunca llegaba a abrirse. La carpeta vacía del smoke NO es una
// instalación: se responde false, igual que el core real, y la extensión se queda con el ajuste.
// (Este texto vive dentro de una plantilla: sin acentos graves ni dólares.)
export function esInstalacionValida(raiz) { return (globalThis.__raicesValidas || []).includes(raiz); }
export const lanzarInteractivo = (ejecutable, args, o) => globalThis.__nuevoProceso(ejecutable, args, o.onSalida);
const llamadas = globalThis.__llamadas = [];
export class EngramCore extends EventEmitter {
  constructor(o) { super(); this._o = o; llamadas.push(['construido']); }
  get instalado() { return true; }
  get projectRoot() { return this._o.projectRoot; }
  get ejecutable() { return '/instalacion/bin/engram'; }
  lanzarInteractivo(args, o) { return globalThis.__nuevoProceso(o.ejecutable || '/instalacion/bin/engram', args, o.onSalida); }
  get estado() { return { instalado: true, daemonVivo: globalThis.__daemonVivo !== false, status: { http: { enabled: true, port: globalThis.__puerto } } }; }
  async init() {}
  iniciarPolling() {} pararPolling() {}
  async cerrar() { llamadas.push(['cerrar']); }
  async actualizarMotor(o) {
    llamadas.push(['actualizarMotor', !!(o && o.recuperar)]);
    if (o && o.onLinea) o.onLinea('· hito de progreso');
    if (globalThis.__puerta) await globalThis.__puerta;
    if (o && o.recuperar) globalThis.__diario = { abre: true, fase: 'reposo', aviso: null, motivo: null };
    return globalThis.__desenlace;
  }
  async descargarExtension(o) { llamadas.push(['descargarExtension', o && o.version]); return globalThis.__descarga; }
  async estadoDiario() { llamadas.push(['estadoDiario']); return globalThis.__diario || { abre: true, fase: 'reposo', aviso: null, motivo: null }; }
  async refrescarEstado() { return this.estado; }
  async ensureDaemon() { llamadas.push(['ensureDaemon']); return true; }
  async stopDaemon() { llamadas.push(['stopDaemon']); return true; }
  async admin(m, p) { llamadas.push(['admin', m, p]); return { success: true }; }
  async snapshot() { throw new Error('sin datos'); }
  async tool(n) { if (n === 'health' && globalThis.__health) return { data: globalThis.__health }; throw new Error('sin datos'); }
  async doctor() { throw new Error('sin datos'); }
  async comprobarMotor() { llamadas.push(['comprobarMotor']); return globalThis.__veredicto || { estado: 'al_dia', instalada: '5.0.0', nueva: null, motivo: null }; }
  async serviceStatus() { throw new Error('sin datos'); }
  async urlPanel(carpetas) { llamadas.push(['urlPanel', carpetas]); return 'http://127.0.0.1:' + globalThis.__puerto + '/#vale=v' + llamadas.filter((l) => l[0] === 'urlPanel').length; }
}
`);
    // Servidor local mínimo: el panel sondea el REST con http.get hasta ver un 200.
    const servidor = http.createServer((_q, r) => { r.statusCode = 200; r.end('ok'); });
    await new Promise((r) => servidor.listen(0, '127.0.0.1', r));
    globalThis.__puerto = servidor.address().port;

    // Versión propia de la extensión (mutable por las pruebas de coherencia): la misma que dice el motor
    // falso, para que «todo coincide» sea el punto de partida de cada escenario.
    const ctx2 = { ...context, extensionPath: path.join(ext2, 'vscode'), subscriptions: [], extension: { packageJSON: { version: '5.0.0' } } };
    try { await ext.activate(ctx2); } catch (e) { console.error('❌ activate() con instalación lanzó:', e); process.exit(1); }
    await new Promise((r) => setTimeout(r, 300));
    const llamadas = globalThis.__llamadas;
    const cmd = (id) => registered.commands.find((c) => c.id === id).fn;

    // (1) Servicio del SO: terminal con shellPath/shellArgs, tras confirmación modal.
    const procesos = globalThis.__procesos;
    const origWarn = vscodeStub.window.showWarningMessage;
    vscodeStub.window.showWarningMessage = (_m, _o, boton) => Promise.resolve(boton);
    for (const [id, accion] of [['servicioInstalar', 'install'], ['servicioReiniciar', 'restart'], ['servicioDesinstalar', 'uninstall']]) {
      const antes = procesos.length;
      await cmd('sugoEngram.' + id)();
      await esperarProcesos(antes + 1);
      const t = procesos[procesos.length - 1];
      assert(t.ejecutable === '/instalacion/bin/engram' && JSON.stringify(t.args) === JSON.stringify(['servicio', accion]),
        `${id}: la terminal ejecuta el ejecutable con «servicio ${accion}» (sin npm ni shell de por medio)`);
      assert(terminalesAbiertas[terminalesAbiertas.length - 1].salida.startsWith('> /instalacion/bin/engram servicio ' + accion), `${id}: la terminal enseña la orden que ejecuta`);
      t.terminar(0);
      await new Promise((r) => setTimeout(r, 10));
      assert(terminalesAbiertas[terminalesAbiertas.length - 1].cerrada, `${id}: el servicio acabó bien y su terminal se cierra sola`);
    }

    // (1a) Buscar actualización (va antes de (1b): el flujo de actualizar deja una recarga pendiente a propósito): el veredicto del ejecutable manda; «no se pudo» (p. ej. comprobación
    // desactivada) se muestra con su motivo tal cual, sin tratarse como error propio.
    {
      const avisosB = [];
      const origW = vscodeStub.window.showWarningMessage;
      vscodeStub.window.showWarningMessage = (m) => { avisosB.push(m); return Promise.resolve(undefined); };
      globalThis.__veredicto = { estado: 'no_se_pudo', instalada: '5.0.0', nueva: null, motivo: 'la comprobación está desactivada (ENGRAM_DISABLE_UPDATE_CHECK)' };
      await cmd('sugoEngram.buscarActualizacionMotor')();
      assert(avisosB.some((m) => m.includes('desactivada (ENGRAM_DISABLE_UPDATE_CHECK)')), 'buscar actualización: muestra el motivo del ejecutable');
      vscodeStub.window.showWarningMessage = origW;
    }

    // (1b) Actualizar Engram (E9): el flujo ENTERO con el núcleo simulado, una prueba por fila de la
    // tabla de la especificación. Nada sale a la red ni instala en el VS Code real: `executeCommand`
    // es un registrador, el ejecutable es el falso de arriba y la terminal un stub.
    {
      const origCmd = vscodeStub.commands.executeCommand;
      const origW2 = vscodeStub.window.showWarningMessage;
      const origE2 = vscodeStub.window.showErrorMessage;
      const origI2 = vscodeStub.window.showInformationMessage;
      const ejecutados = [];
      const terminalesU = globalThis.__procesos;
      terminalesU.length = 0;
      // Respuestas de la ventana: el modal de confirmación se acepta solo; lo demás, lo que pida el test.
      let elegir = () => undefined;
      let notifs = [];
      const confirmar = (nivel, m, op, botones) => (nivel === 'Warning' && op && op.modal && (botones[0] === 'Actualizar' || botones[0] === 'Recuperar') ? botones[0] : elegir(nivel, m, op, botones));
      for (const nivel of ['Information', 'Warning', 'Error']) {
        vscodeStub.window['show' + nivel + 'Message'] = (m, ...resto) => {
          const op = resto.length && typeof resto[0] === 'object' ? resto.shift() : null;
          notifs.push({ nivel, m, op, botones: resto.slice() });
          return Promise.resolve(confirmar(nivel, m, op, resto));
        };
      }
      vscodeStub.commands.executeCommand = (id, ...a) => { ejecutados.push([id, ...a]); return Promise.resolve(); };
      const logCanal = () => registered.outputs[registered.outputs.length - 1].lines;
      // `quedo` lo calcula el núcleo real (nueva, o instalada si no la hay); aquí se replica para que el desenlace falso tenga la forma normalizada.
      const desenlace = (o) => {
        const d = Object.assign({ desenlace: 'al_dia', codigo: 0, exito: true, instalada: '5.0.0', anterior: null, nueva: null, protoCambia: false, avisos: [], motivo: null, orden: null, cola: '' }, o);
        return Object.assign(d, { quedo: d.nueva || d.instalada });
      };
      const versionExt = (v) => { ctx2.extension.packageJSON.version = v; };
      const finales = () => notifs.filter((n) => !(n.op && n.op.modal && n.nivel === 'Warning'));
      const contar = (nombre) => llamadas.filter((l) => l[0] === nombre).length;
      // Corre un comando de actualización con un desenlace y devuelve lo que vio la ventana.
      async function correr(id, d, ext) {
        notifs = [];
        ejecutados.length = 0;
        llamadas.length = 0;
        globalThis.__desenlace = d;
        globalThis.__descarga = ext;
        await cmd(id)();
        return { finales: finales(), ejecutados: ejecutados.slice(), llamadas: llamadas.slice() };
      }
      const orden = (r) => r.llamadas.map((l) => l[0]);
      versionExt('5.0.0');

      // Aviso «vX → vY disponible» del árbol: tras actualizar NO debe seguir anunciándose. La comprobación
      // silenciosa de la reinicialización se salta mientras la actualización está en curso, así que lo limpia
      // la propia actualización al terminar (y antes de presentar el resultado).
      const proveedorEstado = registered.views.filter((v) => v.id === 'engramStatus').pop().provider;
      globalThis.__veredicto = { estado: 'hay_nueva', instalada: '5.0.0', nueva: '5.1.0', motivo: null };
      await cmd('sugoEngram.buscarActualizacionMotor')();
      assert(proveedorEstado._update && proveedorEstado._update.hay === true, 'hay motor nuevo: el árbol anuncia «disponible»');
      globalThis.__veredicto = { estado: 'al_dia', instalada: '5.1.0', nueva: null, motivo: null };

      // Fila «0 actualizada»: el puente se cierra ANTES, se actualiza, se reabre DESPUÉS (núcleo nuevo),
      // el progreso llega al canal y NO se toca la extensión si ya coincide con la versión nueva.
      versionExt('5.1.0');
      let r = await correr('sugoEngram.actualizarMotor', desenlace({ desenlace: 'actualizada', anterior: '5.0.0', nueva: '5.1.0', instalada: '5.0.0' }));
      const o = orden(r);
      assert(o.indexOf('cerrar') >= 0 && o.indexOf('cerrar') < o.indexOf('actualizarMotor') && o.indexOf('actualizarMotor') < o.indexOf('construido'),
        'actualizar: el puente se cierra antes, se actualiza y se reabre después (' + o.join(',') + ')');
      assert(r.llamadas.find((l) => l[0] === 'actualizarMotor')[1] === false, 'actualizar: sin --recuperar');
      assert(proveedorEstado._update && proveedorEstado._update.hay === false, 'tras actualizar el árbol ya no anuncia «disponible»');
      assert(logCanal().some((l) => l.includes('· hito de progreso')), 'actualizar: el progreso llega al canal de salida');
      assert(r.finales.length === 1 && r.finales[0].nivel === 'Information' && /actualizado de v5\.0\.0 a v5\.1\.0/.test(r.finales[0].m)
        && /Reinicia tu cliente MCP/.test(r.finales[0].m), 'actualizada: info «de vA a vN» y recomienda reiniciar el cliente MCP');
      assert(contar('descargarExtension') === 0 && !r.ejecutados.some((e) => e[0] === 'workbench.extensions.installExtension'),
        'actualizada con la extensión ya a la par: no se baja ni se instala nada');
      assert(!terminalesU.length, 'actualizar no abre terminales ni escribe órdenes de shell');

      // actualizada con cambio de protocolo: aviso reforzado y avisos de Rust.
      r = await correr('sugoEngram.actualizarMotor', desenlace({ desenlace: 'actualizada', anterior: '5.0.0', nueva: '5.1.0', instalada: '5.0.0', protoCambia: true, avisos: ['falló el cableado posterior'] }));
      assert(/IMPRESCINDIBLE reiniciar el cliente MCP/.test(r.finales[0].m) && /falló el cableado posterior/.test(r.finales[0].m),
        'actualizada con proto_cambia: aviso IMPRESCINDIBLE y los avisos de Rust');

      // al_dia con la extensión por delante del motor: se dice, sin bajar nada.
      versionExt('5.2.0');
      r = await correr('sugoEngram.actualizarMotor', desenlace({ desenlace: 'al_dia' }));
      assert(r.finales.length === 1 && r.finales[0].nivel === 'Warning' && /más nueva que el motor/.test(r.finales[0].m) && contar('descargarExtension') === 0,
        'al_dia con la extensión por delante: aviso, sin descarga');
      versionExt('5.0.0');
      r = await correr('sugoEngram.actualizarMotor', desenlace({ desenlace: 'al_dia' }));
      assert(r.finales.length === 1 && r.finales[0].nivel === 'Information' && /ya está en la última versión/.test(r.finales[0].m),
        'al_dia (código 0): info «ya estás en la última»');

      // recuperada: por el comando de recuperar (--recuperar --si --json) y con el modal de «Recuperar».
      r = await correr('sugoEngram.recuperarActualizacion', desenlace({ desenlace: 'recuperada' }));
      assert(r.llamadas.find((l) => l[0] === 'actualizarMotor')[1] === true, 'recuperar: lanza el núcleo con recuperar');
      assert(notifs.some((n) => n.op && n.op.modal && n.botones[0] === 'Recuperar'), 'recuperar: el modal ofrece «Recuperar»');
      assert(r.finales[0].nivel === 'Information' && /recuperado/.test(r.finales[0].m) && contar('descargarExtension') === 0, 'recuperada: info y sin paso de extensión');
      r = await correr('sugoEngram.actualizarMotor', desenlace({ desenlace: 'vuelta_manual', motivo: 'se restauró a mano' }));
      assert(r.finales[0].nivel === 'Information' && /se restauró a mano/.test(r.finales[0].m), 'vuelta_manual (código 0): info con el estado');

      // vuelta (código 1).
      r = await correr('sugoEngram.actualizarMotor', desenlace({ desenlace: 'vuelta', codigo: 1, exito: false, motivo: 'la base no migró', avisos: ['aviso uno'] }));
      assert(r.finales[0].nivel === 'Warning' && /volvió a la versión anterior: la base no migró/.test(r.finales[0].m) && /aviso uno/.test(r.finales[0].m),
        'vuelta (código 1): aviso con el motivo y los avisos');
      assert(contar('construido') === 1, 'vuelta: el núcleo se reabre');

      // manual (código 2): modal con la orden copiable; el botón la lanza SIN shell y solo si casa.
      const ordenBuena = '"/r/bin/engram" actualizar --recuperar';
      elegir = () => undefined;
      r = await correr('sugoEngram.actualizarMotor', desenlace({ desenlace: 'manual', codigo: 2, exito: false, motivo: 'diario ilegible', orden: ordenBuena }));
      let f = r.finales[0];
      assert(f.nivel === 'Error' && f.op && f.op.modal && f.op.detail.includes(ordenBuena) && /diario ilegible/.test(f.m) && f.botones.includes('Abrir terminal con la orden'),
        'manual (código 2): error modal con motivo, orden copiable y botón «Abrir terminal con la orden»');
      assert(!terminalesU.length, 'manual: sin pulsar el botón no se abre nada');
      elegir = (nivel) => (nivel === 'Error' ? 'Abrir terminal con la orden' : undefined);
      terminalesU.length = 0;
      await correr('sugoEngram.actualizarMotor', desenlace({ desenlace: 'manual', codigo: 2, exito: false, motivo: 'm', orden: ordenBuena }));
      await esperarProcesos(1);
      assert(terminalesU.length === 1 && terminalesU[0].ejecutable === '/r/bin/engram' && JSON.stringify(terminalesU[0].args) === JSON.stringify(['actualizar', '--recuperar']),
        'manual: el botón lanza el ejecutable de la orden con args fijos (sin shell)');
      terminalesU.length = 0;
      r = await correr('sugoEngram.actualizarMotor', desenlace({ desenlace: 'manual', codigo: 2, exito: false, motivo: 'm', orden: ordenBuena + ' && calc' }));
      assert(!r.finales[0].botones.includes('Abrir terminal con la orden') && !terminalesU.length && r.finales[0].op.detail.includes('&& calc'),
        'manual con una orden que no casa: se enseña pero no se ofrece ni se ejecuta');
      elegir = () => undefined;

      // sin_tocar (código 3).
      r = await correr('sugoEngram.actualizarMotor', desenlace({ desenlace: 'sin_tocar', codigo: 3, exito: false, motivo: 'hay otra actualización en curso' }));
      assert(r.finales[0].nivel === 'Warning' && /No se ha tocado nada: hay otra actualización en curso/.test(r.finales[0].m), 'sin_tocar (código 3): aviso con el motivo');

      // código 4 (uso): al canal, sin pintarlo como fallo de Engram; el núcleo se reabre igualmente.
      r = await correr('sugoEngram.actualizarMotor', desenlace({ desenlace: 'sin_informe', codigo: 4, exito: false, cola: 'argumento desconocido' }));
      assert(logCanal().some((l) => l.includes('código de uso 4: argumento desconocido')) && r.finales[0].nivel === 'Warning' && /no entiende la orden/.test(r.finales[0].m),
        'código 4: registrado en el canal y mensaje suave, no un error de Engram');
      assert(contar('construido') === 1, 'código 4: el núcleo cerrado se reabre (si no, la extensión quedaría muerta)');

      // sin informe con otro código, y desconocido: jamás éxito.
      r = await correr('sugoEngram.actualizarMotor', desenlace({ desenlace: 'sin_informe', codigo: 7, exito: false, cola: 'se rompió algo' }));
      assert(r.finales[0].nivel === 'Error' && /código 7 sin informe/.test(r.finales[0].m) && /se rompió algo/.test(r.finales[0].m), 'sin informe: error con código y cola de stderr');
      r = await correr('sugoEngram.actualizarMotor', desenlace({ desenlace: 'desconocido', codigo: 0, exito: false, motivo: 'respuesta no reconocida del ejecutable' }));
      assert(r.finales[0].nivel === 'Error' && /no reconocida/.test(r.finales[0].m) && contar('descargarExtension') === 0, 'desconocido: error, nunca éxito ni paso de extensión');

      // Cancelar el modal no toca nada.
      notifs = []; llamadas.length = 0;
      const guardaConfirmar = vscodeStub.window.showWarningMessage;
      vscodeStub.window.showWarningMessage = () => Promise.resolve(undefined);
      await cmd('sugoEngram.actualizarMotor')();
      vscodeStub.window.showWarningMessage = guardaConfirmar;
      assert(llamadas.length === 0, 'cancelar el modal: ni se cierra el puente ni se actualiza');

      // Extensión: la descarga la hace Rust y se instala la ruta que devuelve; los demás estados no instalan.
      versionExt('5.0.0');
      const vsix = path.join(tmp, 'sugo-engram-5.1.0.vsix');
      const act = desenlace({ desenlace: 'actualizada', anterior: '5.0.0', nueva: '5.1.0', instalada: '5.0.0' });
      const dl = (o) => Object.assign({ estado: 'descargada', codigo: 0, exito: true, version: '5.1.0', ruta: vsix, sha256: 'a'.repeat(64), bytes: 3, motivo: null, cola: '' }, o);
      const filas = [
        ['sin_tocar', dl({ estado: 'sin_tocar', codigo: 3, exito: false, ruta: null, version: null, motivo: 'la release no trae VSIX' }), /No hay extensión nueva que instalar: la release no trae VSIX/, 'Warning'],
        ['no_se_pudo', dl({ estado: 'no_se_pudo', codigo: 5, exito: false, ruta: null, version: null, motivo: 'sin red' }), /No se pudo bajar la extensión: sin red/, 'Warning'],
        ['sin_informe', dl({ estado: 'sin_informe', codigo: 4, exito: false, ruta: null, version: null }), /código 4 sin informe/, 'Error'],
        ['desconocido', dl({ estado: 'desconocido', exito: false, ruta: null, version: null, motivo: 'respuesta no reconocida' }), /no reconocida/, 'Error'],
      ];
      for (const [nombre, ext, patron, nivel] of filas) {
        fs.writeFileSync(vsix, 'vsix');
        r = await correr('sugoEngram.actualizarMotor', act, ext);
        assert(r.finales.length === 1 && r.finales[0].nivel === nivel && patron.test(r.finales[0].m) && /actualizado de v5\.0\.0 a v5\.1\.0/.test(r.finales[0].m),
          'extensión ' + nombre + ': un solo resumen con el motor y el motivo');
        assert(!r.ejecutados.some((e) => e[0] === 'workbench.extensions.installExtension') && !r.finales[0].botones.includes('Recargar ventana'),
          'extensión ' + nombre + ': no se instala nada ni se ofrece recargar');
      }
      const baja = r.llamadas.find((l) => l[0] === 'descargarExtension');
      assert(baja && baja[1] === '5.1.0', 'se pide a Rust la VSIX de la versión del MOTOR, no «la última»');
      assert(r.llamadas.map((l) => l[0]).lastIndexOf('construido') < r.llamadas.map((l) => l[0]).indexOf('descargarExtension'),
        'la VSIX se baja con el núcleo ya reinicializado (el ejecutable vigente)');

      // Comprobación silenciosa: no molesta si todo coincide; sí avisa si la extensión va por detrás.
      // Se dispara por el listener de foco (umbral de 4 h) falseando el reloj, como el usuario que vuelve.
      {
        const ahora = Date.now;
        // El umbral se mide contra el último chequeo (también el falseado): cada disparo salta 5 h MÁS.
        let saltos = 0;
        const dispararFoco = async () => {
          notifs = []; llamadas.length = 0;
          const desplazamiento = (++saltos) * 5 * 60 * 60 * 1000;
          Date.now = () => ahora() + desplazamiento;
          try { for (const fn of registered.windowStateListeners) fn({ focused: true }); } finally { Date.now = ahora; }
          await esperarSmoke(() => contar('comprobarMotor') >= 1, 'comprobación silenciosa');
          await new Promise((res) => setTimeout(res, 50));
          return notifs.slice();
        };
        // El listener de foco de ACTIVACIONES anteriores comparte el núcleo global: basta con que corra.
        versionExt('5.0.0');
        globalThis.__veredicto = { estado: 'al_dia', instalada: '5.0.0', nueva: null, motivo: null };
        let n = await dispararFoco();
        assert(n.length === 0, 'comprobación silenciosa con todo a la par: no muestra nada');
        globalThis.__veredicto = { estado: 'no_se_pudo', instalada: '5.0.0', nueva: null, motivo: 'sin red' };
        n = await dispararFoco();
        assert(n.length === 0, 'comprobación silenciosa sin red y a la par: no muestra nada');
        versionExt('0.9.1');
        globalThis.__veredicto = { estado: 'al_dia', instalada: '5.0.0', nueva: null, motivo: null };
        n = await dispararFoco();
        assert(n.length >= 1 && n.every((x) => /no coincide con el motor/.test(x.m) && x.botones.includes('Actualizar Engram…')),
          'comprobación silenciosa con la extensión por detrás: ofrece «Actualizar Engram…»');
        versionExt('5.0.0');
        globalThis.__veredicto = { estado: 'al_dia', instalada: '5.0.0', nueva: null, motivo: null };
      }

      // Reentrada: un segundo clic con la actualización en vuelo no lanza otra ni rompe la primera.
      {
        let soltar;
        globalThis.__puerta = new Promise((res) => { soltar = res; });
        notifs = []; llamadas.length = 0;
        globalThis.__desenlace = desenlace({ desenlace: 'al_dia' });
        const primera = cmd('sugoEngram.actualizarMotor')();
        await esperarSmoke(() => contar('actualizarMotor') === 1, 'primera actualización en vuelo');
        await cmd('sugoEngram.actualizarMotor')();
        assert(contar('actualizarMotor') === 1 && notifs.some((x) => /ya hay una actualización en curso/.test(x.m)),
          'reentrada: el segundo clic se muestra («en curso») y no lanza otra actualización');
        soltar();
        globalThis.__puerta = null;
        await primera;
        assert(finales().some((x) => /ya está en la última versión/.test(x.m)), 'reentrada: la primera actualización termina con normalidad');
        // Y el cerrojo se libera: una nueva sí corre.
        r = await correr('sugoEngram.actualizarMotor', desenlace({ desenlace: 'al_dia' }));
        assert(contar('actualizarMotor') === 1, 'reentrada: terminada la primera, se puede actualizar de nuevo');
      }

      // Banner del diario: SOLO con abre === false. Con el demonio caído, refrescar pregunta al ejecutable.
      {
        const proveedor = registered.views.filter((v) => v.id === 'engramStatus').pop().provider;
        const raiz0 = () => proveedor._roots()[0];
        globalThis.__daemonVivo = false;
        for (const [dia, hay] of [[{ abre: true, fase: 'reposo', aviso: null, motivo: null }, false], [{ abre: null, fase: null, aviso: null, motivo: 'sin respuesta' }, false]]) {
          globalThis.__diario = dia;
          await cmd('sugoEngram.refrescar')();
          assert(!hay && raiz0().label !== 'Actualización interrumpida', 'banner del diario: con abre ' + dia.abre + ' no sale');
        }
        globalThis.__diario = { abre: false, fase: 'colocando', aviso: 'quedó a medias: ejecuta engram actualizar --recuperar', motivo: null };
        llamadas.length = 0;
        await cmd('sugoEngram.refrescar')();
        assert(llamadas.some((l) => l[0] === 'estadoDiario'), 'con el demonio caído se pregunta el estado del diario al ejecutable');
        assert(raiz0().label === 'Actualización interrumpida' && raiz0().command.command === 'sugoEngram.recuperarActualizacion'
          && raiz0().tooltip.includes('--recuperar'), 'banner del diario: con abre:false sale primero, con el aviso de Rust y el botón Recuperar');
        // Con el demonio vivo no se pregunta (la base se abrió: no hay nada que recuperar).
        globalThis.__daemonVivo = true;
        llamadas.length = 0;
        await cmd('sugoEngram.refrescar')();
        assert(!llamadas.some((l) => l[0] === 'estadoDiario'), 'con el demonio vivo no se consulta el diario');
        // Recuperar desde el banner: tras recuperar, el diario vuelve a reposo y el banner desaparece.
        globalThis.__daemonVivo = false;
        await cmd('sugoEngram.refrescar')();
        assert(raiz0().label === 'Actualización interrumpida', 'banner presente antes de recuperar');
        await correr(raiz0().command.command, desenlace({ desenlace: 'recuperada' }));
        assert(raiz0().label !== 'Actualización interrumpida', 'tras recuperar el banner desaparece');
        globalThis.__daemonVivo = true;
        globalThis.__diario = null;
      }

      // Instalación de la VSIX (última: deja una recarga pendiente): se instala la ruta de Rust SIN
      // verificar nada aquí, se BORRA el fichero, y la recarga solo se ofrece DESPUÉS de actualizar.
      versionExt('5.0.0');
      fs.writeFileSync(vsix, 'vsix');
      elegir = () => 'Recargar ventana';
      r = await correr('sugoEngram.actualizarMotor', act, dl({}));
      const iInstalar = r.ejecutados.findIndex((e) => e[0] === 'workbench.extensions.installExtension');
      const iRecargar = r.ejecutados.findIndex((e) => e[0] === 'workbench.action.reloadWindow');
      assert(iInstalar >= 0 && r.ejecutados[iInstalar][1].fsPath === vsix, 'se instala la VSIX con la ruta que devolvió Rust');
      assert(!fs.existsSync(vsix), 'la VSIX bajada se borra tras instalarla');
      assert(r.finales.length === 1 && r.finales[0].botones.includes('Recargar ventana') && /actualizado de v5\.0\.0 a v5\.1\.0/.test(r.finales[0].m) && /actualizado a v5\.1\.0/.test(r.finales[0].m),
        'resumen único: motor y extensión, con «Recargar ventana»');
      assert(iRecargar > iInstalar && iRecargar >= 0 && r.llamadas.some((l) => l[0] === 'actualizarMotor'), 'la recarga se ofrece y ejecuta DESPUÉS de instalar (y de que actualizar haya terminado)');
      // Recarga pendiente: no se vuelve a ofrecer ni a actualizar; la comprobación calla.
      elegir = () => undefined;
      notifs = []; llamadas.length = 0;
      await cmd('sugoEngram.actualizarMotor')();
      assert(contar('actualizarMotor') === 0 && notifs.some((x) => /Recarga la ventana/.test(x.m)), 'recarga pendiente: el botón no vuelve a actualizar, recuerda recargar');
      await cmd('sugoEngram.buscarActualizacionMotor')();
      assert(contar('comprobarMotor') === 0, 'recarga pendiente: la comprobación no ofrece nada');
      // Recuperar una actualización cortada NO depende de la recarga pendiente (son cosas distintas).
      notifs = []; llamadas.length = 0;
      globalThis.__desenlace = desenlace({ desenlace: 'recuperada' });
      await cmd('sugoEngram.recuperarActualizacion')();
      assert(contar('actualizarMotor') === 1 && llamadas.find((l) => l[0] === 'actualizarMotor')[1] === true
        && !notifs.some((x) => /Recarga la ventana/.test(x.m)), 'recarga pendiente: recuperar una actualización cortada sí se ejecuta');

      vscodeStub.commands.executeCommand = origCmd;
      vscodeStub.window.showWarningMessage = origW2;
      vscodeStub.window.showErrorMessage = origE2;
      vscodeStub.window.showInformationMessage = origI2;
    }

    // (1d) Remedio de salud estructurado (E10): `orden` lanza el ejecutable con los args tal cual y, al
    // acabar, re-mide la salud y cuenta lo que ve; el `script` heredado y los args mal formados NO
    // ejecutan nada.
    {
      const procesos = globalThis.__procesos;
      const mensajes = [];
      const origW = vscodeStub.window.showWarningMessage;
      const origE = vscodeStub.window.showErrorMessage;
      const origI = vscodeStub.window.showInformationMessage;
      vscodeStub.window.showWarningMessage = (m) => { mensajes.push('W:' + m); return Promise.resolve(undefined); };
      vscodeStub.window.showErrorMessage = (m) => { mensajes.push('E:' + m); return Promise.resolve(undefined); };
      vscodeStub.window.showInformationMessage = (m) => { mensajes.push('I:' + m); return Promise.resolve(undefined); };
      const reparar = (fix, id = 'hook_stop') => cmd('sugoEngram.repararCheck')({ _check: { id, fix } });
      const fixHooks = { kind: 'orden', args: ['instalar', '--apply'], label: 'Ejecutar engram instalar --apply' };
      const hooksEnFallo = { summary: 'aviso', checks: [{ id: 'hook_stop', label: 'Hook Stop', status: 'warn', detail: 'ningún cliente instalado donde cablear' }] };

      procesos.length = 0;
      globalThis.__health = hooksEnFallo;
      let pr = reparar(fixHooks);
      await esperarProcesos(1);
      assert(procesos.length === 1 && procesos[0].ejecutable === '/instalacion/bin/engram'
        && JSON.stringify(procesos[0].args) === JSON.stringify(['instalar', '--apply']),
        'remedio orden: la terminal ejecuta el ejecutable con los args recibidos');
      procesos[0].terminar(0);
      await pr;
      assert(mensajes.some((m) => m.startsWith('W:') && /«Hook Stop» sigue sin estar bien: ningún cliente instalado donde cablear/.test(m)),
        'remedio que sale con 0 pero no arregla la comprobación: se enseña el detalle del motor');
      assert(!terminalesAbiertas[terminalesAbiertas.length - 1].cerrada, 'remedio: la terminal queda abierta para leer su salida');

      mensajes.length = 0;
      globalThis.__health = { summary: 'todo bien', checks: [{ id: 'hook_stop', label: 'Hook Stop', status: 'ok', detail: 'cableado' }] };
      procesos.length = 0;
      pr = reparar(fixHooks);
      await esperarProcesos(1);
      procesos[0].terminar(0);
      await pr;
      assert(mensajes.length === 1 && mensajes[0].startsWith('I:') && /Reparación aplicada/.test(mensajes[0]), 'remedio que arregla: aviso de reparación aplicada');

      mensajes.length = 0;
      procesos.length = 0;
      pr = reparar(fixHooks);
      await esperarProcesos(1);
      procesos[0].terminar(3);
      await pr;
      assert(mensajes.length === 1 && mensajes[0].startsWith('W:') && /código 3/.test(mensajes[0]) && /sigue abierta/.test(mensajes[0]),
        'remedio que falla: lo dice con el código y remite a la terminal, que sigue abierta');
      assert(!terminalesAbiertas[terminalesAbiertas.length - 1].cerrada, 'remedio fallido: la terminal no se cierra sola');

      mensajes.length = 0;
      globalThis.__health = undefined;
      procesos.length = 0;
      pr = reparar(fixHooks);
      await esperarProcesos(1);
      procesos[0].terminar(0);
      await pr;
      assert(mensajes.length === 1 && /no se pudo re-medir/.test(mensajes[0]), 'remedio sin poder re-medir la salud: no afirma que arregló nada');

      procesos.length = 0;
      mensajes.length = 0;
      await cmd('sugoEngram.repararCheck')({ _check: { id: 'x', fix: { kind: 'script', value: 'npm run migrate', label: 'x' } } });
      assert(procesos.length === 0 && mensajes.some((m) => m.includes('npm run migrate')), 'remedio script heredado: se muestra y no se ejecuta');

      for (const args of [undefined, [], 'instalar', ['instalar', 3], [null]]) {
        mensajes.length = 0;
        await reparar({ kind: 'orden', args, label: 'x' });
        assert(procesos.length === 0 && mensajes.some((m) => m.includes('desconocido')),
          'remedio orden con args mal formado (' + JSON.stringify(args) + '): no ejecuta');
      }
      mensajes.length = 0;
      await reparar({ kind: 'otra', label: 'x' });
      assert(procesos.length === 0 && mensajes.some((m) => m.includes('desconocido')), 'remedio de kind desconocido: mensaje, sin ejecutar');
      vscodeStub.window.showWarningMessage = origW;
      vscodeStub.window.showErrorMessage = origE;
      vscodeStub.window.showInformationMessage = origI;
    }

    // (2) Activar el REST desde el panel: .env por admin.envSet, luego reinicio del demonio.
    // Criterio 15: el panel se abre con las carpetas del espacio de trabajo abierto.
    vscodeStub.workspace.workspaceFolders = [{ uri: { fsPath: path.join(tmp, 'proyecto-a') } }, { uri: { fsPath: path.join(tmp, 'proyecto b') } }];
    await cmd('sugoEngram.abrirPanel')();
    await new Promise((r) => setTimeout(r, 200));
    const panel = registered.webviewPanels[registered.webviewPanels.length - 1];
    await panel.webview._handler({ type: 'activar' });
    const limite = Date.now() + 5000;
    while (!llamadas.some((l) => l[0] === 'stopDaemon') && Date.now() < limite) await new Promise((r) => setTimeout(r, 50));
    const iEnv = llamadas.findIndex((l) => l[0] === 'admin' && l[1] === 'envSet');
    assert(iEnv >= 0 && llamadas[iEnv][2].key === 'ENGRAM_HTTP' && llamadas[iEnv][2].value === true,
      'activar el REST escribe ENGRAM_HTTP por admin.envSet');
    assert(llamadas.findIndex((l) => l[0] === 'stopDaemon') > iEnv,
      'el reinicio del demonio viene DESPUÉS de escribir el .env');
    assert(!fs.existsSync(path.join(EMPTY_ROOT, '.env')), 'la extensión no escribe ningún .env por su cuenta');
    // La dirección abre el panel una sola vez: el documento no la lleva escrita y se la da el anfitrión,
    // recién pedida al motor (`engram panel --json`), cada vez que se monta.
    const limiteMarco = Date.now() + 5000;
    while (!/panelMarco\.js/.test(panel.webview.html || '') && Date.now() < limiteMarco) await new Promise((r) => setTimeout(r, 50));
    assert(/panelMarco\.js/.test(panel.webview.html || '') && !/#vale=/.test(panel.webview.html) && !llamadas.some((l) => l[0] === 'urlPanel'),
      'el documento del panel embebido no lleva la dirección que lo abre');
    const direcciones = () => panel.webview._posted.filter((m) => m.type === 'direccion').map((m) => m.url);
    for (let i = 1; i <= 2; i++) {
      await panel.webview._handler({ type: 'montado' });
      while (direcciones().length < i && Date.now() < limiteMarco) await new Promise((r) => setTimeout(r, 20));
    }
    assert(direcciones().length === 2 && /#vale=v1$/.test(direcciones()[0]) && /#vale=v2$/.test(direcciones()[1]),
      'cada montaje del documento (también al recargarlo el editor) recibe una dirección nueva');
    const pedida = llamadas.find((l) => l[0] === 'urlPanel');
    assert(pedida && JSON.stringify(pedida[1]) === JSON.stringify([path.join(tmp, 'proyecto-a'), path.join(tmp, 'proyecto b')]),
      'la URL del panel se pide con las carpetas del espacio de trabajo abierto');
    vscodeStub.workspace.workspaceFolders = undefined;
    vscodeStub.window.showWarningMessage = origWarn;
    servidor.close();

    // (3) Ubicar la instalación: el marcador es bin/engram (no el cliente de Node).
    const buena = path.join(tmp, 'instalacion-buena');
    const mala = path.join(tmp, 'instalacion-mala');
    fs.mkdirSync(path.join(buena, 'bin'), { recursive: true });
    fs.mkdirSync(mala, { recursive: true });
    fs.writeFileSync(path.join(buena, 'bin', 'engram'), '');
    const origDialog = vscodeStub.window.showOpenDialog;
    const origInfo = vscodeStub.window.showInformationMessage;
    const origErr = vscodeStub.window.showErrorMessage;
    const avisos = { info: [], error: [] };
    vscodeStub.window.showInformationMessage = (m) => { avisos.info.push(m); return Promise.resolve(undefined); };
    vscodeStub.window.showErrorMessage = (m) => { avisos.error.push(m); return Promise.resolve(undefined); };
    // Qué es una instalación lo responde el núcleo (aquí, el falso).
    const validasAntes = globalThis.__raicesValidas;
    globalThis.__raicesValidas = [buena];
    vscodeStub.window.showOpenDialog = () => Promise.resolve([{ fsPath: mala }]);
    await cmd('sugoEngram.ubicarInstalacion')();
    assert(avisos.error.some((m) => m.includes('falta bin/engram')) && !avisos.info.some((m) => m.includes('fijada')),
      'ubicar: una carpeta sin bin/engram se rechaza');
    vscodeStub.window.showOpenDialog = () => Promise.resolve([{ fsPath: buena }]);
    await cmd('sugoEngram.ubicarInstalacion')();
    assert(avisos.info.some((m) => m.includes('instalación fijada')), 'ubicar: una carpeta con bin/engram se acepta');
    globalThis.__raicesValidas = validasAntes;
    vscodeStub.window.showOpenDialog = origDialog;
    vscodeStub.window.showInformationMessage = origInfo;
    vscodeStub.window.showErrorMessage = origErr;


    // (4) Primera instalación (instalacion.js): el comando solo delega; el flujo se prueba con la
    // ventana simulada. Ninguna prueba lanza la semilla de verdad: el proceso de la terminal es un
    // falso que solo apunta con qué se lanzó, y su final lo dispara el test con el código que toque.
    {
      const semilla = path.join(ext2, 'vscode', 'motor', 'engram');
      const defecto = path.join(tmp, 'por-defecto');
      const otra = path.join(tmp, 'otra carpeta');
      const conEjecutable = (carpeta) => {
        fs.mkdirSync(path.join(carpeta, 'bin'), { recursive: true });
        fs.writeFileSync(path.join(carpeta, 'bin', 'engram'), '');
      };
      const guardas = {};
      for (const k of ['showInformationMessage', 'showErrorMessage', 'showOpenDialog']) guardas[k] = vscodeStub.window[k];
      guardas.showWarningMessage = vscodeStub.window.showWarningMessage;
      guardas.showQuickPick = vscodeStub.window.showQuickPick;
      guardas.getConfiguration = vscodeStub.workspace.getConfiguration;

      let env;
      const nuevoEntorno = (proyectoActual = '') => {
        globalThis.__procesos.length = 0;
        terminalesAbiertas.length = 0;
        env = { modales: [], respModal: [], notif: [], errores: [], respError: [], dialogo: [], ajustes: [], proyectoActual };
      };
      nuevoEntorno();
      vscodeStub.window.showInformationMessage = (m, o) => {
        if (o && o.modal) { env.modales.push({ m, detalle: o.detail }); return Promise.resolve(env.respModal.shift()); }
        env.notif.push(m);
        return Promise.resolve(undefined);
      };
      vscodeStub.window.showErrorMessage = (m) => { env.errores.push(m); return Promise.resolve(env.respError.shift()); };
      vscodeStub.window.showOpenDialog = () => Promise.resolve(env.dialogo.shift());
      vscodeStub.workspace.getConfiguration = () => ({
        inspect: (k) => ({ globalValue: k === 'projectRoot' ? env.proyectoActual : undefined }),
        update: (k, v, t) => { env.ajustes.push([k, v, t]); return Promise.resolve(); },
      });
      const esperar = async (cond, que) => {
        const limite = Date.now() + 3000;
        while (!cond() && Date.now() < limite) await new Promise((r) => setTimeout(r, 10));
        assert(cond(), 'instalar: ' + que);
      };
      // Termina el proceso n-ésimo con `codigo` (undefined = el usuario cierra la terminal a mano, con el
      // proceso aún vivo).
      const cerrar = async (n, codigo) => {
        if (codigo === undefined) terminalesAbiertas[n].dispose();
        else globalThis.__procesos[n].terminar(codigo);
        await new Promise((res) => setImmediate(res));
      };
      const instalar = cmd('sugoEngram.instalar');

      try {
        // (a) Semilla ausente: lo dice, remite al ejecutable suelto y no lanza nada.
        globalThis.__carpetaDefecto = defecto;
        await instalar();
        assert(env.errores.length === 1 && /ejecutable suelto de la release/.test(env.errores[0]) && globalThis.__procesos.length === 0,
          'instalar sin semilla: lo dice, remite al ejecutable suelto y no abre terminal');
        assert(!/https?:\/\//.test(env.errores[0]), 'instalar sin semilla: no inventa ninguna URL');

        fs.mkdirSync(path.dirname(semilla), { recursive: true });
        fs.writeFileSync(semilla, '');

        // (b) Modal cancelado: no lanza.
        nuevoEntorno();
        env.respModal = [undefined];
        await instalar();
        assert(env.modales.length === 1 && globalThis.__procesos.length === 0, 'instalar con el modal cancelado no lanza nada');
        assert(path.normalize(globalThis.__semillaPreguntada) === semilla, 'la carpeta por defecto se le pregunta a la semilla (no se calcula en la extensión)');
        assert(env.modales[0].m.includes(defecto) && /base de datos y los modelos/.test(env.modales[0].detalle),
          'el modal propone la carpeta de Rust y avisa de que contendrá la base y los modelos');

        // (c) Terminal correcta y cierre con código 0 PERO sin ejecutable: no es éxito, no guarda nada.
        nuevoEntorno();
        env.respModal = ['Instalar aquí'];
        let p = instalar();
        await esperar(() => globalThis.__procesos.length === 1, 'abre la terminal y espera su cierre');
        assert(path.normalize(globalThis.__procesos[0].ejecutable) === semilla && JSON.stringify(globalThis.__procesos[0].args) === JSON.stringify(['instalar', '--en', defecto, '--apply']),
          'la terminal ejecuta la semilla con «instalar --en <carpeta> --apply» (sin shell ni git ni npm)');
        await cerrar(0, 0);
        await p;
        assert(env.ajustes.length === 0 && /no dejó el ejecutable/.test(env.errores[0]),
          'código 0 sin bin/engram: error y no guarda ningún ajuste');

        // (d) Éxito: código 0 y ejecutable presente → guarda el ajuste y avisa de reiniciar el cliente MCP.
        conEjecutable(defecto);
        nuevoEntorno();
        env.respModal = ['Instalar aquí'];
        p = instalar();
        await esperar(() => globalThis.__procesos.length === 1, 'segunda instalación: abre la terminal');
        await cerrar(0, 0);
        await p;
        assert(env.ajustes.length === 1 && env.ajustes[0][0] === 'projectRoot' && env.ajustes[0][1] === defecto && env.ajustes[0][2] === true,
          'éxito: guarda sugoEngram.projectRoot (Global) con la carpeta instalada');
        assert(env.notif.some((m) => m.includes('instalado en ' + defecto) && /Reinicia tu cliente MCP/.test(m)),
          'éxito: avisa de reiniciar el cliente MCP');

        // (e) Código 1: error, sin ajuste; «Reintentar» relanza sobre la misma carpeta y puede acabar bien.
        nuevoEntorno();
        env.respModal = ['Instalar aquí'];
        env.respError = ['Reintentar'];
        p = instalar();
        await esperar(() => globalThis.__procesos.length === 1, 'tercera instalación: abre la terminal');
        await cerrar(0, 1);
        await esperar(() => globalThis.__procesos.length === 2, 'Reintentar abre una segunda terminal');
        assert(/código 1/.test(env.errores[0]) && env.ajustes.length === 0, 'código 1: error con el código y sin ajuste');
        assert(JSON.stringify(globalThis.__procesos[1].args) === JSON.stringify(['instalar', '--en', defecto, '--apply']),
          'Reintentar vuelve a lanzar la misma orden sobre la misma carpeta');
        await cerrar(1, 0);
        await p;
        assert(env.ajustes.length === 1, 'tras el reintento con código 0 se guarda el ajuste');

        // (f) Cierre a mano (sin estado de salida): fallo, nunca éxito.
        nuevoEntorno();
        env.respModal = ['Instalar aquí'];
        p = instalar();
        await esperar(() => globalThis.__procesos.length === 1, 'cuarta instalación: abre la terminal');
        await cerrar(0, undefined);
        await p;
        assert(env.ajustes.length === 0 && /se cerró antes/.test(env.errores[0]) && globalThis.__procesos[0].matado, 'terminal cerrada a mano: se interrumpe el proceso, fallo y sin ajuste');

        // (g) «Elegir otra carpeta»: el selector, y el modal vuelve con la carpeta nueva (y su aviso de espacios).
        conEjecutable(otra);
        nuevoEntorno();
        env.respModal = ['Elegir otra carpeta', 'Instalar aquí'];
        env.dialogo = [[{ fsPath: otra }]];
        p = instalar();
        await esperar(() => globalThis.__procesos.length === 1, 'con otra carpeta abre la terminal');
        assert(env.modales.length === 2 && env.modales[1].m.includes(otra) && /AVISO: la ruta lleva espacios/.test(env.modales[1].detalle),
          'tras elegir otra carpeta se vuelve a confirmar, con el aviso de espacios');
        assert(globalThis.__procesos[0].args[2] === otra, 'la instalación va a la carpeta elegida');
        await cerrar(0, 0);
        await p;
        assert(env.ajustes[0][1] === otra, 'se guarda la carpeta elegida');

        // (h) Selector cancelado tras «Elegir otra»: vuelve a preguntar por la propuesta de Rust.
        nuevoEntorno();
        env.respModal = ['Elegir otra carpeta', undefined];
        env.dialogo = [undefined];
        await instalar();
        assert(env.modales.length === 2 && env.modales[1].m.includes(defecto) && globalThis.__procesos.length === 0,
          'selector cancelado: reaparece la propuesta y, cancelada, no se lanza nada');

        // (i) Sin carpeta por defecto (Rust no la dio): va directo al selector; cancelado, no lanza.
        globalThis.__carpetaDefecto = null;
        nuevoEntorno();
        env.dialogo = [undefined];
        await instalar();
        assert(env.modales.length === 0 && globalThis.__procesos.length === 0, 'sin carpeta sugerida y selector cancelado: nada que hacer');
        globalThis.__carpetaDefecto = defecto;

        // (j) Reentrada: con una instalación en marcha, otra pulsación no abre otra terminal.
        nuevoEntorno();
        env.respModal = ['Instalar aquí'];
        env.respError = [undefined];
        p = instalar();
        await esperar(() => globalThis.__procesos.length === 1, 'quinta instalación: abre la terminal');
        await instalar();
        assert(globalThis.__procesos.length === 1 && env.notif.some((m) => /ya hay una instalación en curso/.test(m)),
          'una segunda instalación mientras hay una en curso no abre otra terminal');
        await cerrar(0, 2);
        await p;
        await instalar().catch(() => {}); // la bandera se liberó: se puede volver a empezar (modal sin respuesta = cancelado)

        // (k) Reinicio del núcleo: si el ajuste YA valía la carpeta no hay evento de configuración y se
        // reinicializa a mano; si cambia, lo hace el oyente de configuración (hacerlo aquí también
        // lanzaría dos reinicializaciones concurrentes).
        {
          const { instalar: instalarDirecto } = require(path.join(__dirname, '..', 'src', 'instalacion'));
          const nucleoFalso = { rutaSemilla: () => semilla, carpetaPorDefecto: async () => defecto, rutaEjecutable: (r) => path.join(r, 'bin', 'engram'), lanzarInteractivo: (e, a, o) => globalThis.__nuevoProceso(e, a, o.onSalida) };
          for (const [actual, vecesEsperadas] of [[defecto, 1], ['otro', 0]]) {
            nuevoEntorno(actual);
            env.respModal = ['Instalar aquí'];
            let reinicios = 0;
            const q = instalarDirecto({ extensionPath: path.join(ext2, 'vscode'), nucleo: nucleoFalso, reinicializar: async () => { reinicios++; }, salud: async () => null, terminalDelMotor() {}, log() {} });
            await esperar(() => globalThis.__procesos.length === 1, 'instalación directa: abre la terminal');
            await cerrar(0, 0);
            const r = await q;
            assert(r.estado === 'instalado' && reinicios === vecesEsperadas,
              'reinicialización explícita solo si el ajuste ya valía la carpeta (' + reinicios + ' de ' + vecesEsperadas + ')');
          }
        }

        // (l) Tras instalar con éxito se pregunta al MOTOR por la salud: si dice que falta el modelo, avisa con
        // un botón que lanza «engram preparar» en la terminal. Si la propia instalación salió con el código de
        // «instalado, falta el modelo» (4: sin red) es un éxito que avisa SIN medir la salud (informe ok de prueba).
        {
          const { instalar: instalarDirecto } = require(path.join(__dirname, '..', 'src', 'instalacion'));
          const nucleoFalso = { rutaSemilla: () => semilla, carpetaPorDefecto: async () => defecto, rutaEjecutable: (r) => path.join(r, 'bin', 'engram'), lanzarInteractivo: (e, a, o) => globalThis.__nuevoProceso(e, a, o.onSalida) };
          for (const [informe, avisa, codigoSalida] of [[{ checks: [{ id: 'modelo', status: 'warn', detail: 'sin GGUF' }] }, true, 0], [{ checks: [{ id: 'modelo', status: 'ok', detail: 'presente' }] }, false, 0], [null, false, 0], [{ checks: [{ id: 'modelo', status: 'ok', detail: 'presente' }] }, true, 4]]) {
            nuevoEntorno('otro');
            env.respModal = ['Instalar aquí'];
            const avisos = [];
            let clic = 'Preparar el modelo';
            vscodeStub.window.showWarningMessage = (m, ...b) => { avisos.push({ m, b }); return Promise.resolve(clic); };
            const lanzadas = [];
            const q = instalarDirecto({
              extensionPath: path.join(ext2, 'vscode'), nucleo: nucleoFalso, reinicializar: async () => {},
              salud: async () => informe, terminalDelMotor: (o) => { lanzadas.push(o); return {}; }, log() {},
            });
            await esperar(() => globalThis.__procesos.length === 1, 'sexta instalación: abre la terminal');
            await cerrar(0, codigoSalida);
            const res = await q;
            await new Promise((res2) => setImmediate(res2));
            assert(res.estado === 'instalado' && avisos.length === (avisa ? 1 : 0), 'modelo ' + (avisa ? 'ausente: avisa tras instalar' : 'presente o salud ilegible: no avisa'));
            if (avisa) {
              assert(/falta el modelo/.test(avisos[0].m) && avisos[0].b.includes('Preparar el modelo'), 'el aviso del modelo lleva el botón «Preparar el modelo»');
              assert(lanzadas.length === 1 && JSON.stringify(lanzadas[0].args) === JSON.stringify(['preparar']), 'el botón lanza «engram preparar» en la terminal del motor');
            } else {
              assert(lanzadas.length === 0, 'sin aviso no se lanza nada');
            }
          }
          // La terminal de la instalación se queda abierta aunque salga bien (su salida puede traer el aviso del modelo).
          assert(!terminalesAbiertas[0].cerrada, 'instalación correcta: la terminal NO se cierra sola');
        }

        // (m) Terminal del propio instalador: el fallo no la cierra y enseña el motivo (sin responder al
        // error: el usuario aún no ha decidido nada).
        nuevoEntorno();
        env.respModal = ['Instalar aquí'];
        env.respError = [undefined];
        conEjecutable(defecto);
        p = instalar();
        await esperar(() => globalThis.__procesos.length === 1, 'séptima instalación: abre la terminal');
        globalThis.__procesos[0].onSalida('Descargando...' + '\n' + 'error: sin red' + '\n');
        await cerrar(0, 1);
        await p;
        assert(!terminalesAbiertas[0].cerrada && terminalesAbiertas[0].salida.includes('Descargando...\r\nerror: sin red\r\n') && /terminó con código 1/.test(terminalesAbiertas[0].salida),
          'instalación fallida: la terminal sigue abierta con la salida (CRLF) y el código');
        assert(/sigue abierta/.test(env.errores[0]), 'el aviso del fallo remite a la terminal que de verdad sigue ahí');

        // (n) Al reintentar se descarta la terminal del intento fallido (no se apilan).
        nuevoEntorno();
        env.respModal = ['Instalar aquí'];
        env.respError = ['Reintentar'];
        p = instalar();
        await esperar(() => globalThis.__procesos.length === 1, 'octava instalación: abre la terminal');
        await cerrar(0, 1);
        await esperar(() => globalThis.__procesos.length === 2, 'Reintentar abre otra terminal');
        assert(terminalesAbiertas[0].cerrada, 'al reintentar se descarta la terminal del intento fallido');
        await cerrar(1, 0);
        await p;

        // (o) Una instalación 4.x (Node): antes de lanzar se busca con `relevo --hallar` y se PREGUNTA;
        // la respuesta viaja en los argumentos. Sin 4.x, o si la búsqueda falla, se lanza como siempre.
        const hallazgo = (...nodos) => JSON.stringify({ encontradas: nodos, descartadas: [] });
        const buena = { raiz: path.join(tmp, 'nodo-4'), version: '4.23.0' };
        const vieja = { raiz: path.join(tmp, 'nodo-vieja'), version: '4.22.1' };
        const argsDe = (...extra) => JSON.stringify(['instalar', '--en', defecto, '--apply', ...extra]);
        const lanzar = async (respuestasModal, hallado, quick) => {
          nuevoEntorno();
          globalThis.__hallazgo = hallado;
          env.respModal = respuestasModal;
          const apuntes = [];
          vscodeStub.window.showQuickPick = (items, o) => { apuntes.push({ items, o }); return Promise.resolve(typeof quick === 'function' ? quick(items) : quick); };
          const q = instalar();
          return { q, apuntes };
        };
        // (o1) Sin 4.x, salida ilegible o búsqueda que falla: como siempre, sin diálogos extra.
        for (const [hallado, falla] of [[hallazgo(), false], ['esto no es json', false], [null, false], [undefined, true]]) {
          globalThis.__hallazgoFalla = falla;
          const { q } = await lanzar(['Instalar aquí'], hallado);
          await esperar(() => globalThis.__procesos.length === 1, 'sin 4.x utilizable: lanza la instalación de siempre');
          assert(env.modales.length === 1 && globalThis.__procesos[0].args.join('|') === JSON.parse(argsDe()).join('|'),
            'sin 4.x (o búsqueda inservible) la orden es la de siempre y no hay más diálogos');
          await cerrar(0, 0);
          await q;
        }
        globalThis.__hallazgoFalla = false;
        assert(path.normalize(globalThis.__semillaHallar) === semilla, 'la 4.x se busca con la semilla de la VSIX');
        // (o2) Una 4.x: modal con los dos botones; cada uno añade su opción.
        for (const [boton, extra] of [['Trasladar mis memorias', ['--trasladar-desde', buena.raiz]], ['Instalar sin trasladar', ['--sin-trasladar']]]) {
          const { q } = await lanzar(['Instalar aquí', boton], hallazgo(buena));
          await esperar(() => globalThis.__procesos.length === 1, 'con la 4.x decidida: lanza la instalación');
          assert(env.modales.length === 2 && env.modales[1].m.includes(buena.raiz) && env.modales[1].m.includes('4.23.0')
            && /¿Traslado tus memorias, modelos y configuración/.test(env.modales[1].m) && /no se borran ni se cambian: se copian/.test(env.modales[1].detalle),
            'el modal de la 4.x dice dónde está, su versión y qué se traslada');
          assert(JSON.stringify(globalThis.__procesos[0].args) === argsDe(...extra), 'el botón «' + boton + '» añade ' + extra.join(' '));
          await cerrar(0, 0);
          await q;
        }
        // (o3) Cerrar el diálogo cancela la instalación: no se lanza nada.
        {
          const { q } = await lanzar(['Instalar aquí', undefined], hallazgo(buena));
          const r = await q;
          assert(r.estado === 'cancelado' && globalThis.__procesos.length === 0 && env.ajustes.length === 0,
            'cerrar el diálogo de la 4.x cancela la instalación');
        }
        // (o4) Una 4.x antigua (4.22) se ofrece igual que cualquier otra: sin suelo de versión no hay
        // cuadro «solo instalar sin trasladar».
        {
          const { q } = await lanzar(['Instalar aquí', 'Trasladar mis memorias'], hallazgo(vieja));
          await esperar(() => globalThis.__procesos.length === 1, 'una 4.22 se puede trasladar');
          assert(/¿Traslado tus memorias, modelos y configuración/.test(env.modales[1].m) && env.modales[1].m.includes('4.22.1'),
            'una 4.22 pregunta con el mismo texto que cualquier 4.x');
          assert(JSON.stringify(globalThis.__procesos[0].args) === argsDe('--trasladar-desde', vieja.raiz), 'una 4.22 traslada desde su raíz');
          await cerrar(0, 0);
          await q;
        }
        // (o5) Varias: selector con cada raíz y su versión más «Instalar sin trasladar»; cancelar el selector cancela.
        {
          const h = hallazgo(buena, vieja);
          let r = await lanzar(['Instalar aquí'], h, undefined);
          assert((await r.q).estado === 'cancelado' && globalThis.__procesos.length === 0, 'varias: cancelar el selector cancela la instalación');
          assert(r.apuntes.length === 1 && r.apuntes[0].items.length === 3 && r.apuntes[0].items[0].label === buena.raiz
            && /versión 4\.23\.0/.test(r.apuntes[0].items[0].description) && r.apuntes[0].items[2].label === 'Instalar sin trasladar',
            'varias: una entrada por raíz con su versión y «Instalar sin trasladar» al final');
          // Elegir una trasladable: confirma con el modal y traslada desde esa.
          r = await lanzar(['Instalar aquí', 'Trasladar mis memorias'], h, (items) => items[0]);
          await esperar(() => globalThis.__procesos.length === 1, 'varias: elegir una lanza la instalación');
          assert(JSON.stringify(globalThis.__procesos[0].args) === argsDe('--trasladar-desde', buena.raiz), 'varias: la raíz elegida va en --trasladar-desde');
          await cerrar(0, 0);
          await r.q;
          // Elegir «Instalar sin trasladar» del selector: sin más preguntas.
          const { q: q2 } = await lanzar(['Instalar aquí'], h, (items) => items[items.length - 1]);
          await esperar(() => globalThis.__procesos.length === 1, 'varias: «Instalar sin trasladar» lanza');
          assert(env.modales.length === 1 && JSON.stringify(globalThis.__procesos[0].args) === argsDe('--sin-trasladar'), 'varias + sin trasladar: --sin-trasladar y sin otro modal');
          await cerrar(0, 0);
          await q2;
        }
      } finally {
        for (const k of ['showInformationMessage', 'showErrorMessage', 'showOpenDialog', 'showWarningMessage', 'showQuickPick']) {
          vscodeStub.window[k] = guardas[k];
        }
        vscodeStub.workspace.getConfiguration = guardas.getConfiguration;
        delete globalThis.__carpetaDefecto;
        delete globalThis.__hallazgo;
        delete globalThis.__hallazgoFalla;
      }
    }
  }

  try { await ext.deactivate(); } catch (e) { console.error('❌ deactivate lanzó:', e); process.exit(1); }
  assert(true, 'deactivate() no lanzó');

  // La limpieza de `tmp` la hace el gancho `exit` de arriba.
  console.log('\n🟢 SMOKE OK');
  process.exit(0);
})();
