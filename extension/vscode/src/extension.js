'use strict';
const vscode = require('vscode');
const path = require('path');
const fs = require('fs');
const { pathToFileURL } = require('url');
const { EstadoTreeProvider } = require('./estadoTree');
const { PrefsTreeProvider } = require('./prefsTree');
const { SparkPanel } = require('./sparkPanel');
const { PanelWebEngram } = require('./panelWeb');
const { PrefsEditorPanel } = require('./prefsEditor');
const prefsPlan = require('./prefsPlan');
const { BuscarViewProvider } = require('./buscarView');
const { GrafoPanel } = require('./grafo/grafoPanel');
const { Apertura } = require('./grafo/apertura');
const actualizacion = require('./actualizar');
const { decidirCoherencia } = require('./actualizarPlan');
const instalacion = require('./instalacion');
const { abrirTerminal } = require('./terminal');
const { textoOrden } = require('./terminalEntrada');
const { buscarCheck, textoRemedioSinEfecto } = require('./saludPlan');
const { OPCION_ACTUALIZAR, OPCION_AHORA_NO, decidirRaiz, textoAviso: textoAvisoRaiz, ambitoDelAjuste } = require('./raizPlan');
const { EnvEditorPanel } = require('./envEditor');
// La extensión no escribe el `.env`: ni la edición de ajustes ni el atajo de activar el panel REST.
// Lo hace el motor por IPC (admin.envSet), que es quien valida contra el catálogo.
const { truncate, fmtMiles } = require('./util');

// Estado del módulo (una única instancia de extensión por proceso EDH).
let core = null;
let statusItem = null;
let estadoProvider = null;
let prefsProvider = null;
let buscarProvider = null;
let estadoView = null;   // TreeView (para fijar description del filtro, B5)
let prefsView = null;
let out = null;
let _extensionContext = null; // context de activate(): version propia (B6) + subscriptions.
let _extensionPath = null; // lo fija activate(); lo usan comandos que cargan el core a demanda.
let _ultimaHealth = null;  // último resultado de la tool health (para el buscador, B4).

// El core es ESM; la extensión es CJS. Se carga con import() dinámico.
// La VSIX empaqueta el core en ./dist-core (ver scripts/preparar-vsix.js); en
// desarrollo (F5) vive en ../core. Probamos ambos y usamos el primero que exista.
async function cargarCore(extRoot) {
  const candidatos = [
    path.join(extRoot, '..', 'core', 'index.js'),   // monorepo / F5
    path.join(extRoot, 'dist-core', 'index.js'),     // VSIX empaquetada
  ];
  const encontrado = candidatos.find((p) => fs.existsSync(p));
  if (!encontrado) {
    throw new Error(
      `No se encontró el cliente core en: ${candidatos.join(' | ')}. ` +
      `Para empaquetar la VSIX ejecuta "node scripts/preparar-vsix.js".`
    );
  }
  return import(pathToFileURL(encontrado).href);
}

function log(msg) {
  if (out) out.appendLine(`[${new Date().toISOString()}] ${msg}`);
}

// Resuelve config del usuario. OJO: el workspace NO va como projectRoot explícito
// (si no fuera el repo de Engram, el core lo rechazaría con install_invalido SIN
// caer a las heurísticas); va como HINT de detectarInstalacion, que además mira
// ENGRAM_HOME y los hooks de ~/.claude/settings.json (la marca del instalador).
function leerConfig() {
  const cfg = vscode.workspace.getConfiguration('sugoEngram');
  const ws = vscode.workspace.workspaceFolders;
  return {
    configuredRoot: cfg.get('projectRoot') || '',
    workspaceHints: ws ? ws.map((f) => f.uri.fsPath) : [],
    dbPath: cfg.get('dbPath') || undefined,
    pollIntervalMs: cfg.get('pollIntervalMs') || 15000,
  };
}

async function activate(context) {
  _extensionContext = context;
  _extensionPath = context.extensionPath;
  out = vscode.window.createOutputChannel('SUGO Engram');
  context.subscriptions.push(out);

  // --- Trees registrados YA (activate no bloquea; se rellenan async) ---
  estadoProvider = new EstadoTreeProvider();
  // La vista «Sparks» del lateral se retiró en 0.8.0: la gestión de Sparks vive ahora en el
  // Panel local (web/panel), más completo (tabla, filtros por tipo/visibilidad, paginación).
  // Las preferencias llegan ESTRUCTURADAS (con id, para editar/borrar) vía
  // admin.snapshot — la tool get_preferences devuelve markdown, inservible para la UI.
  prefsProvider = new PrefsTreeProvider(async () => {
    if (!core || !core.instalado) return [];
    const snap = await core.snapshot();
    return Array.isArray(snap.preferencias) ? snap.preferencias : [];
  });
  // createTreeView (no registerTreeDataProvider) para poder fijar .description con el
  // filtro activo (B5) y enfocar vistas desde el buscador (B4).
  estadoView = vscode.window.createTreeView('engramStatus', { treeDataProvider: estadoProvider });
  prefsView = vscode.window.createTreeView('engramPrefs', { treeDataProvider: prefsProvider });
  context.subscriptions.push(estadoView, prefsView);

  // Una Apertura por ventana (su estado ES la ventana); se declara antes del buscador porque su
  // aviso la usa.
  const apertura = new Apertura();

  // --- Buscador unificado (webview view, primera del contenedor, B4) ---
  buscarProvider = new BuscarViewProvider(context.extensionUri, {
    buscar: buscarUnificado,
    onAbrir: onAbrirResultado,
    // Visibilidad de la vista (la primera la anuncia resolveWebviewView): alimenta la
    // apertura automática del mapa. Es un aviso inyectado: el buscador no conoce el mapa.
    onVisibilidad: (visible) => avisarVisibilidadMapa(apertura, 'engramBuscar', visible),
  });
  context.subscriptions.push(
    vscode.window.registerWebviewViewProvider('engramBuscar', buscarProvider),
  );

  // --- Apertura automática del mapa del corpus (una vez por ventana) ---
  // registrada() va DESPUÉS de registrar las tres vistas para que el «visible» que VS Code
  // lanza al registrar una vista que ya estaba a la vista caiga dentro de la gracia y no abra.
  apertura.registrada(Date.now());
  context.subscriptions.push(
    estadoView.onDidChangeVisibility((e) => avisarVisibilidadMapa(apertura, 'engramStatus', e.visible)),
    prefsView.onDidChangeVisibility((e) => avisarVisibilidadMapa(apertura, 'engramPrefs', e.visible)),
  );

  // --- Status bar ---
  statusItem = vscode.window.createStatusBarItem(vscode.StatusBarAlignment.Left, 50);
  statusItem.command = 'workbench.view.extension.sugo-engram';
  statusItem.text = '$(sync~spin) Engram';
  statusItem.tooltip = 'SUGO Engram — inicializando…';
  statusItem.show();
  context.subscriptions.push(statusItem);

  // --- Registro de comandos (no dependen de que el core exista) ---
  registrarComandos(context);

  // --- Inicialización async del core: NO bloquea activate() ---
  inicializarCore(context).catch((e) => log(`inicializarCore error: ${e.stack || e}`));

  // Cambios en los ajustes sugoEngram.* → reinicializar el core con la config nueva
  // (p. ej. el usuario acaba de fijar projectRoot desde "Ubicar instalación…").
  context.subscriptions.push(vscode.workspace.onDidChangeConfiguration(async (ev) => {
    if (!ev.affectsConfiguration('sugoEngram')) return;
    log('config sugoEngram cambiada: reinicializando core');
    await reinicializarCore(context);
  }));

  // Re-chequeo de actualizaciones AL RECUPERAR EL FOCO (con throttle). PORQUÉ: los dos
  // chequeos silenciosos corren tras inicializar el core, o sea UNA vez por activación —
  // quien no recarga la ventana en días no se enteraba nunca de una versión nueva (caso
  // real 2026-07-22: v4.9.2/ext-0.7.0 publicadas a mediodía y la ventana abierta desde
  // la mañana no ofreció nada). El foco es la señal barata de «el usuario ha vuelto»;
  // el throttle de 4h evita martillear fs/cache en cada Alt+Tab. Ambos chequeos son
  // baratos (fs local + cache 24h del motor) y solo hablan si HAY novedad.
  const RECHECK_FOCO_MS = 4 * 60 * 60 * 1000;
  let ultimoChequeo = Date.now(); // la activación ya chequea (inicializarCore): el primer foco no repite.

  // Re-medición del HEALTH al recuperar el foco, con throttle PROPIO (más corto que el de
  // updates). PORQUÉ: el nodo «Health checks» del árbol solo se medía en activación y en
  // comandos — el polling de 15 s del core refresca `admin.status`, NO el health —, así que
  // pintaba una foto congelada mientras el panel central re-mide en vivo en cada apertura
  // (GET /mcp/health?verbose=true). Caso real 28-07-2026: árbol «OK con 1 aviso (espejo de
  // preferencias)» vs panel «TODO EN VERDE», la MISMA línea de health.js medida en momentos
  // distintos. 5 min es el compromiso: el health completo lee ficheros y abre la BD (barato,
  // pero no gratis) — mantiene la foto honesta sin martillear en cada Alt+Tab.
  const RECHECK_HEALTH_MS = 5 * 60 * 1000;
  let ultimoHealth = Date.now(); // la activación ya mide (refrescarTodo): el primer foco no repite.

  context.subscriptions.push(vscode.window.onDidChangeWindowState((ws) => {
    if (!ws.focused) return;
    const ahora = Date.now();
    // Dos throttles INDEPENDIENTES sobre el mismo evento: el health caduca en minutos,
    // una release nueva en horas. Un único umbral serviría mal a los dos.
    if ((ahora - ultimoHealth) >= RECHECK_HEALTH_MS) {
      ultimoHealth = ahora;
      refrescarHealthSiDaemonVivo();
    }
    if ((ahora - ultimoChequeo) >= RECHECK_FOCO_MS) {
      ultimoChequeo = ahora;
      comprobarActualizacionMotor({ silencioso: true }).catch((e) => log(`recheck foco (motor) falló: ${e.message || e}`));
    }
  }));
}

// Re-mide el health SOLO si el daemon YA está vivo, leyendo el último snapshot del polling.
// MISMO invariante que refrescarTodo (ver su cabecera): la tool `health` viaja por IPC y
// AUTO-ARRANCA el daemon (ensureDaemon del core), así que un refresco de FONDO —que el
// usuario no ha pedido— jamás debe resucitar un daemon que él paró a mano.
function refrescarHealthSiDaemonVivo() {
  if (!core || !core.instalado) return;
  const est = core.estado;
  if (!est || !est.daemonVivo) return;
  refrescarDoctor().catch((e) => log(`recheck foco (health) falló: ${e.message || e}`));
}

// Desmonta el core actual (si lo hay) y vuelve a inicializar con la config vigente.
async function reinicializarCore(context) {
  try { if (core) await core.cerrar(); } catch { /* best-effort */ }
  core = null;
  await inicializarCore(context).catch((e) => log(`reinicializar error: ${e.stack || e}`));
}

// Aviso (UNA vez por activación) de que el ajuste `sugoEngram.projectRoot` no vale y se usa la
// raíz detectada. PORQUÉ una sola vez: `reinicializarCore` repite la inicialización con cada cambio
// de ajustes y el mismo aviso en bucle sería ruido. El ajuste NUNCA se escribe sin que el usuario
// pulse «Actualizar ajuste»; se escribe en el ámbito donde estaba definido (`inspect`).
let _avisoRaizMostrado = false;
function avisarRaizInvalida(configurada, detectada) {
  if (_avisoRaizMostrado) return;
  _avisoRaizMostrado = true;
  vscode.window.showInformationMessage(textoAvisoRaiz(configurada, detectada), OPCION_ACTUALIZAR, OPCION_AHORA_NO)
    .then(async (eleccion) => {
      if (eleccion !== OPCION_ACTUALIZAR) return;
      const cfg = vscode.workspace.getConfiguration('sugoEngram');
      const ambito = ambitoDelAjuste(cfg.inspect('projectRoot'));
      const destino = {
        workspaceFolder: vscode.ConfigurationTarget.WorkspaceFolder,
        workspace: vscode.ConfigurationTarget.Workspace,
        global: vscode.ConfigurationTarget.Global,
      }[ambito];
      await cfg.update('projectRoot', detectada, destino);
      log(`ajuste projectRoot actualizado (${ambito}): ${detectada}`);
    })
    .catch((e) => log(`no se pudo actualizar el ajuste projectRoot: ${e.message || e}`));
}

async function inicializarCore(context) {
  try {
    const mod = await cargarCore(context.extensionPath);
    const cfg = leerConfig();
    // Setting explícito y válido → manda. Sin setting, o con uno que no vale (típico: apunta a la
    // carpeta 4.x tras el relevo) → detección: hints del workspace + ENGRAM_HOME + hooks de
    // ~/.claude/settings.json. La decisión es pura (raizPlan.js); aquí solo se consulta al core.
    const configuradaValida = !!cfg.configuredRoot && mod.esInstalacionValida(cfg.configuredRoot);
    const detectada = configuradaValida ? null : await mod.detectarInstalacion(cfg.workspaceHints);
    const decision = decidirRaiz({ configurada: cfg.configuredRoot, configuradaValida, detectada });
    const root = decision.raiz;
    if (!root) {
      log('instalación no detectada por ninguna heurística');
      estadoProvider.setState({ instalado: false });
      setStatus({ instalado: false });
      return;
    }
    if (decision.origen === 'detectada') log(`instalación detectada en: ${root}`);
    if (decision.avisar) avisarRaizInvalida(cfg.configuredRoot, root);
    core = new mod.EngramCore({
      projectRoot: root,
      dbPath: cfg.dbPath,
      pollIntervalMs: cfg.pollIntervalMs,
    });

    // Escuchamos cambios de estado ANTES de init para no perder el primer emit.
    core.on('estado', (snap) => aplicarEstado(snap));
    core.on('cambio', (snap) => { log('cambio de estado detectado'); aplicarEstado(snap); });
    core.on('error', (e) => log(`core error: ${e && e.message ? e.message : e}`));

    try {
      await core.init();
    } catch (err) {
      // ErrorInstalacion → estado degradado "no instalado" en la vista Estado.
      if (mod.ErrorInstalacion && err instanceof mod.ErrorInstalacion) {
        log(`instalación no detectada (${err.code || 'no_instalado'}): ${err.message}`);
        estadoProvider.setState({ instalado: false, error: err.message });
        setStatus({ instalado: false });
        return;
      }
      throw err;
    }

    core.iniciarPolling();
    context.subscriptions.push({ dispose: () => core && core.pararPolling() });

    // Primer refresco: estado + datos, cada uno tolerante a fallo por separado.
    await refrescarTodo();

    // Chequeo silencioso de release nueva del MOTOR y de coherencia con la extensión: solo avisa
    // si HAY novedad (nunca molesta si todo coincide). Tolerante a fallo — nunca rompe la activación.
    comprobarActualizacionMotor({ silencioso: true }).catch((e) => log(`motor-update check falló: ${e.message || e}`));
  } catch (err) {
    log(`fallo al inicializar el core: ${err.stack || err}`);
    estadoProvider.setState({ instalado: false, error: String(err.message || err) });
    setStatus({ instalado: false });
    vscode.window.showWarningMessage(`SUGO Engram: no se pudo inicializar (${err.message || err}).`);
  }
}

// Refresca vistas de estado y datos, aislando fallos (daemon caído → degradado).
// OJO: snapshot() y las tools AUTO-ARRANCAN el daemon (ensureDaemon del core), así
// que solo se piden datos si el daemon YA está vivo — si el usuario lo paró, el
// refresco no debe resucitarlo a sus espaldas.
async function refrescarTodo() {
  if (!core || !core.instalado) return;
  let s = null;
  try { s = await core.refrescarEstado(); aplicarEstado(s); }
  catch (e) { log(`refrescarEstado falló: ${e.message || e}`); }
  const tareas = [refrescarService()];
  if (s && s.daemonVivo) tareas.push(refrescarDatos(), refrescarDoctor());
  // Demonio caído: puede ser un diario de actualización a medias (el demonio se niega a abrir). Con
  // el demonio vivo la base se abrió, así que no hay nada que preguntar.
  else if (s) tareas.push(refrescarDiario());
  await Promise.allSettled(tareas);
}

async function refrescarDatos() {
  try {
    const snap = await core.snapshot();
    estadoProvider.setShare(snap.share || null); // recuento Hive del nodo Estado (B2).
    // aplicarContadorSparks guarda el snapshot (_ultimoSnapshot) para el status bar y para
    // el buscador unificado (topics/prefs/checks cacheados de la webview Buscar).
    aplicarContadorSparks(snap);
  } catch (e) {
    log(`snapshot falló: ${e.message || e}`);
  }
  prefsProvider.refresh();
}

async function refrescarDoctor() {
  // Dos fuentes distintas: la tool `health` da la CHECKLIST estructurada
  // ({ok, summary, checks:[{id,label,status,detail}]}); el doctor --json da el
  // ENTORNO (node, backend, gpu, recomendaciones). El árbol pinta cada una en su nodo.
  await medirHealth();
  try { estadoProvider.setDoctor(await core.doctor()); }
  catch (e) { log(`doctor falló: ${e.message || e}`); }
}

// Mide el health, lo pinta en el árbol y lo devuelve (`null` si no se pudo): un solo sitio que lo
// mide, para el refresco general, el re-chequeo tras un remedio y el aviso tras instalar.
async function medirHealth() {
  if (!core || !core.instalado) return null;
  try {
    const h = await core.tool('health');
    if (h && h.data) { estadoProvider.setHealth(h.data); _ultimaHealth = h.data; return h.data; }
  } catch (e) { log(`health falló: ${e.message || e}`); }
  return null;
}

async function refrescarService() {
  try { estadoProvider.setService(await core.serviceStatus()); }
  catch (e) { log(`serviceStatus falló: ${e.message || e}`); }
}

let _ultimoSnapshot = null;
function aplicarContadorSparks(snap) {
  _ultimoSnapshot = snap;
  setStatus(core ? core.estado : null);
}

function aplicarEstado(snap) {
  estadoProvider.setState(snap);
  setStatus(snap);
}

// Status bar: "🧠 N sparks · daemon ✓/✗" con tooltip de detalle.
function setStatus(estado) {
  if (!statusItem) return;
  if (!estado || estado.instalado === false) {
    statusItem.text = '$(warning) Engram: no instalado';
    statusItem.tooltip = (estado && estado.error) || 'SUGO Engram no detectado. Fija sugoEngram.projectRoot.';
    return;
  }
  const nRaw = _ultimoSnapshot && _ultimoSnapshot.stats
    ? (_ultimoSnapshot.stats.total ?? _ultimoSnapshot.stats.memories ?? _ultimoSnapshot.stats.count ?? null)
    : null;
  const nSparks = nRaw == null ? '?' : fmtMiles(nRaw); // separador de miles (B7).
  const vivo = !!estado.daemonVivo;
  statusItem.text = `$(database) ${nSparks} sparks · daemon ${vivo ? '$(check)' : '$(x)'}`;
  const st = estado.status || {};
  statusItem.tooltip = new vscode.MarkdownString(
    [
      `**SUGO Engram**${st.version ? ' v' + st.version : ''}`,
      `Daemon: ${vivo ? 'vivo' : 'caído'}${st.pid ? ' (pid ' + st.pid + ')' : ''}`,
      st.embedder ? `Embedder: ${st.embedder.loaded ? 'cargado' : 'sin cargar'} ${st.embedder.backend || ''}` : '',
      `Sparks: ${nSparks}`,
    ].filter(Boolean).join('\n\n')
  );
}

// -------------------- Comandos --------------------
function registrarComandos(context) {
  const reg = (id, fn) => context.subscriptions.push(
    vscode.commands.registerCommand(id, guard(fn))
  );

  reg('sugoEngram.refrescar', () => refrescarTodo());

  reg('sugoEngram.abrirGrafo', () => abrirGrafo(context));

  reg('sugoEngram.doctor', async () => {
    requireCore();
    out.show(true);
    // Checklist estructurada de la tool `health` + entorno del doctor --json.
    out.appendLine('== Engram Health ==');
    try {
      const h = await core.tool('health');
      const checks = (h.data && Array.isArray(h.data.checks)) ? h.data.checks : [];
      const marca = { ok: '✅', warn: '⚠️', fail: '❌' };
      for (const c of checks) {
        out.appendLine(`${marca[c.status] || '·'} ${c.label || c.id}: ${c.detail || ''}`);
      }
      if (h.data && h.data.summary) out.appendLine(`— ${h.data.summary}`);
      if (h.data) { estadoProvider.setHealth(h.data); _ultimaHealth = h.data; }
    } catch (e) { out.appendLine(`health falló: ${e.message || e}`); }
    out.appendLine('== Engram Doctor (entorno) ==');
    const d = await core.doctor();
    out.appendLine(JSON.stringify(d, null, 2));
    estadoProvider.setDoctor(d);
  });

  reg('sugoEngram.daemonStart', async () => {
    requireCore();
    const ok = await core.ensureDaemon();
    vscode.window.showInformationMessage(`Daemon ${ok ? 'arrancado' : 'no se pudo arrancar'}.`);
    await refrescarTodo();
  });

  reg('sugoEngram.daemonStop', async () => {
    requireCore();
    const ok = await core.stopDaemon();
    vscode.window.showInformationMessage(`Daemon ${ok ? 'detenido' : 'no se pudo detener'}.`);
    // Solo estado (refrescarTodo pediría datos → snapshot → auto-arranque del
    // daemon recién parado). El usuario lo paró: se queda parado.
    const s = await core.refrescarEstado();
    aplicarEstado(s);
  });

  // Reinicio del daemon (stop + arranque). El motor Rust no tiene recarga en caliente
  // (`admin.reload` responde «desactivado»), así que reiniciar el proceso es la única vía de
  // cargar el binario nuevo: remedio del AVISO DE DERIVA (daemon vivo con versión de arranque
  // vieja frente al instalado).
  reg('sugoEngram.reiniciarDaemon', async () => {
    requireCore();
    await core.stopDaemon();
    const ok = await core.ensureDaemon();
    vscode.window.showInformationMessage(`Daemon ${ok ? 'reiniciado (código nuevo cargado)' : 'no se pudo reiniciar'}.`);
    await refrescarTodo();
  });

  // Panel local DENTRO del IDE: en vez de lanzar `npm run panel` en una terminal (que
  // abriría un 2º motor sobre la misma BD si ya hay daemon, justo lo que engramd evita),
  // embebemos el panel REST del PROPIO daemon en un webview. Todo el sondeo y el reinicio
  // del daemon los hace el HOST; el webview (panelWeb.js) sólo pinta la máquina de estados.
  reg('sugoEngram.abrirPanel', () => {
    requireCore();
    PanelWebEngram.show({
      // (a→b/c) Estado HTTP del daemon (arrancándolo si hace falta) para decidir la pantalla.
      obtenerHttp: async () => {
        await core.ensureDaemon();
        return conUrlDelPanel(await esperarHttpDaemon(5, 1000));
      },
      // (c→b) Activar el REST: confirmación modal (toca el .env del proyecto y reinicia el
      // daemon) → escritura del .env por el motor → reinicio → devolver el estado HTTP resultante.
      activarHttp: async () => {
        const ok = await vscode.window.showWarningMessage(
          'Se escribirá ENGRAM_HTTP=1 en el .env del proyecto y se reiniciará el daemon para '
          + 'servir el panel local. El panel queda en loopback (127.0.0.1), sin exponerse a la red.',
          { modal: true, detail: 'Activar el panel REST del daemon' },
          'Activar',
        );
        if (ok !== 'Activar') return null; // cancelado: el panel se queda en su pantalla
        // El .env lo escribe el MOTOR (admin.envSet, como el editor de ajustes): su escritor es el
        // único dueño del formato (fin de línea, comentarios, claves duplicadas) y valida la clave
        // contra el catálogo. Antes la extensión llevaba su propia copia del escritor. envSet
        // necesita demonio: auto-arranca uno si está parado, que el reinicio de abajo relanza ya
        // con el valor leído.
        await core.admin('envSet', { key: 'ENGRAM_HTTP', value: true });
        await core.stopDaemon();
        await core.ensureDaemon();
        // Tras un reinicio el margen es mayor: arranque frío = cargar el embebedor.
        return conUrlDelPanel(await esperarHttpDaemon(15, 1000));
      },
      abrirExterno: (url) => vscode.env.openExternal(vscode.Uri.parse(url)),
      log,
    });
  });

  reg('sugoEngram.serviceStatus', async () => {
    requireCore();
    const svc = await core.serviceStatus();
    out.show(true);
    out.appendLine('== Estado del servicio del SO ==');
    out.appendLine(JSON.stringify(svc, null, 2));
    estadoProvider.setService(svc);
  });

  reg('sugoEngram.recall', async () => {
    requireCore();
    const query = await vscode.window.showInputBox({
      prompt: 'Recall — busca en la memoria de Engram',
      placeHolder: 'p. ej. "cómo transporta el server MCP"',
    });
    if (!query) return;
    const r = await core.tool('recall', { query, top_k: 15 });
    const rows = Array.isArray(r.data) ? r.data
      : (r.data && Array.isArray(r.data.results)) ? r.data.results : [];
    if (!rows.length) {
      vscode.window.showInformationMessage(
        r.text ? `Recall sin resultados estructurados.` : 'Recall sin resultados.'
      );
      if (r.text) { out.show(true); out.appendLine('== Recall ==\n' + r.text); }
      return;
    }
    const pick = await vscode.window.showQuickPick(
      rows.map((s) => ({
        label: truncate(s.trigger, 70),
        description: s.topic || '',
        detail: s.similarity != null ? `sim ${Number(s.similarity).toFixed(3)}` : undefined,
        _spark: s,
      })),
      { placeHolder: `${rows.length} resultados — elige uno para ver el detalle` }
    );
    if (pick) await abrirDetalleSpark(pick._spark);
  });

  // sparkDetalle lo dispara la webview Buscar (onAbrirResultado) y el comando Recall.
  reg('sugoEngram.sparkDetalle', (spark) => abrirDetalleSpark(spark));

  // Selector de carpeta para fijar la instalación a mano: valida que la carpeta
  // elegida SEA un install de Engram antes de guardar el setting (global).
  reg('sugoEngram.ubicarInstalacion', async () => {
    const pick = await vscode.window.showOpenDialog({
      canSelectFiles: false,
      canSelectFolders: true,
      canSelectMany: false,
      openLabel: 'Usar esta carpeta como instalación de Engram',
      title: 'Ubicar la instalación de SUGO Engram (raíz del repo)',
    });
    if (!pick || !pick.length) return;
    const carpeta = pick[0].fsPath;
    const mod = await cargarCore(_extensionPath);
    const valida = await mod.detectarInstalacion([carpeta]);
    // detectarInstalacion puede resolver OTRA raíz por heurísticas; solo aceptamos
    // si validó exactamente la carpeta elegida (el usuario señaló ESTA).
    if (valida !== carpeta && !fs.existsSync(mod.rutaEjecutable(carpeta))) {
      vscode.window.showErrorMessage(
        `"${carpeta}" no parece una instalación de SUGO Engram (falta bin/engram). ` +
        'Elige la carpeta de la instalación (la que contiene bin/ y data/), o usa "Engram: Instalar SUGO Engram…".'
      );
      return;
    }
    await vscode.workspace.getConfiguration('sugoEngram')
      .update('projectRoot', carpeta, vscode.ConfigurationTarget.Global);
    vscode.window.showInformationMessage(`SUGO Engram: instalación fijada en ${carpeta}.`);
    // El listener de configuración reinicializa el core solo.
  });

  // Primera instalación guiada: el flujo entero es de instalacion.js (semilla de la VSIX, carpeta
  // sugerida por Rust, terminal visible, juicio al cerrar, ajuste y reinicio del núcleo). Aquí solo
  // se delega, con lo que ese módulo necesita de la extensión y no puede importar sin ciclo.
  reg('sugoEngram.instalar', async () => instalacion.instalar({
    extensionPath: _extensionPath,
    nucleo: await cargarCore(_extensionPath),
    reinicializar: () => reinicializarCore(_extensionContext),
    salud: medirHealth,
    terminalDelMotor,
    log,
  }));

  reg('sugoEngram.prefNueva', async () => {
    requireCore();
    const trigger = await vscode.window.showInputBox({ prompt: 'Preferencia — situación/trigger' });
    if (!trigger) return;
    const lesson = await vscode.window.showInputBox({ prompt: 'Preferencia — regla/lesson' });
    if (!lesson) return;
    await aplicarPlanDePrefs(prefsPlan.planCrear(trigger, lesson));
    vscode.window.showInformationMessage('Preferencia creada.');
    prefsProvider.refresh();
  });

  reg('sugoEngram.prefEditar', async (item) => {
    requireCore();
    const pref = item && item._pref;
    if (!pref || pref.id == null) { vscode.window.showErrorMessage('Preferencia sin id.'); return; }
    const lesson = await vscode.window.showInputBox({
      prompt: `Editar preferencia #${pref.id} — nueva regla/lesson`,
      value: pref.lesson || '',
    });
    if (lesson == null) return;
    const plan = prefsPlan.planRetocar(await cargarPrefs(), pref.id, undefined, lesson);
    if (!plan) { vscode.window.showInformationMessage(`Preferencia #${pref.id} sin cambios.`); return; }
    await aplicarPlanDePrefs(plan);
    vscode.window.showInformationMessage(`Preferencia #${pref.id} actualizada.`);
    prefsProvider.refresh();
  });

  reg('sugoEngram.prefBorrar', async (item) => {
    requireCore();
    const pref = item && item._pref;
    if (!pref || pref.id == null) { vscode.window.showErrorMessage('Preferencia sin id.'); return; }
    const ok = await vscode.window.showWarningMessage(
      `¿Borrar la preferencia #${pref.id}?`, { modal: true }, 'Borrar'
    );
    if (ok !== 'Borrar') return;
    await aplicarPlanDePrefs(prefsPlan.planBorrar(pref.id));
    vscode.window.showInformationMessage(`Preferencia #${pref.id} borrada.`);
    prefsProvider.refresh();
  });

  // --- B5: filtros por vista (InputBox → provider.setFiltro → description) ---
  // El 4º arg es la clave de contexto (setContext) que gobierna la visibilidad del
  // botón «Quitar filtro» de esa vista (C): true mientras haya filtro activo.
  reg('sugoEngram.filtrarEstado', () => pedirFiltro(estadoProvider, estadoView, 'Estado', 'sugoEngram.filtroEstado'));
  reg('sugoEngram.filtrarPrefs', () => pedirFiltro(prefsProvider, prefsView, 'Preferencias', 'sugoEngram.filtroPrefs'));

  // --- C: quitar el filtro de una vista (visible solo si esa vista lo tiene activo) ---
  reg('sugoEngram.limpiarFiltroEstado', () => limpiarFiltro(estadoProvider, estadoView, 'sugoEngram.filtroEstado'));
  reg('sugoEngram.limpiarFiltroPrefs', () => limpiarFiltro(prefsProvider, prefsView, 'sugoEngram.filtroPrefs'));

  // NOTA (0.8.0): los comandos filtrarSparks/limpiarFiltroSparks, compartirSpark/retirarSpark
  // y compartirTopic murieron con la vista «Sparks» del lateral (eran su menú contextual). La
  // compartición por Spark sigue viva en el detalle (webview) vía onShare; la compartición por
  // topic y los filtros de topic viven ahora en el Panel local.

  // --- M5: gestión del servicio del SO (arranque al login) ---
  reg('sugoEngram.servicioInstalar', () => gestionarServicio('install'));
  reg('sugoEngram.servicioReiniciar', () => gestionarServicio('restart'));
  reg('sugoEngram.servicioDesinstalar', () => gestionarServicio('uninstall'));

  // --- Actualización de Engram (motor y extensión, con la versión del motor como referencia) ---
  reg('sugoEngram.actualizarMotor', () => actualizarEngram(false));
  reg('sugoEngram.recuperarActualizacion', () => actualizarEngram(true));
  reg('sugoEngram.buscarActualizacionMotor', () => comprobarActualizacionMotor({ forzar: true }));

  // --- Editor de ajustes del motor (.env) ---
  reg('sugoEngram.ajustesMotor', async () => { requireCore(); await abrirEnvEditor(); });

  // --- F1: reparar un check de health desde su fix estructurado ---
  reg('sugoEngram.repararCheck', (item) => repararCheck(item));

  // --- F2: editor legible de preferencias (webview panel) ---
  reg('sugoEngram.prefsEditor', async (item) => {
    requireCore();
    const focusId = item && item._pref ? item._pref.id : undefined;
    await abrirEditorPrefs(focusId);
  });
}

// Espera a que el bloque `http` del status del daemon aparezca como enabled, sondeando
// con paciencia. PORQUÉ: engramd levanta primero el IPC y el REST DESPUÉS (startRestServer
// es async y en frío carga el embebedor) — leer el status UNA sola vez justo tras
// ensureDaemon da falsos «el panel REST sigue desactivado» (carrera vista el 2026-07-17
// con la 0.5.0 recién instalada). Se devuelve el último estado leído: si de verdad está
// desactivado (sin ENGRAM_HTTP en el .env), todos los intentos coinciden y el panel
// muestra la pantalla de activación igual que antes — solo que ahora sin falsos negativos.
// Añade al estado HTTP la URL del panel con la llave del demonio (`core.urlPanel()`, es decir
// `engram panel --json`). PORQUÉ: la API del panel exige la llave (Authorization: Bearer) y el
// panel la lee del fragmento de su URL; quien la compone es el motor, dueño de dónde está y cómo
// se lee `daemon.token`. Sin panel activo no hay nada que pedir. La URL lleva la llave: no se
// registra en el canal de salida. Las carpetas abiertas se le dan al motor para que las ponga en el
// fragmento junto a la llave (así el mapa del panel enciende los proyectos del espacio de trabajo,
// igual que la pestaña suelta); la forma de la dirección sigue teniendo un solo dueño, el motor.
async function conUrlDelPanel(http) {
  if (!http || !http.enabled) return http;
  return Object.assign({}, http, { url: await core.urlPanel(carpetasAbiertas()) });
}

// Rutas absolutas de las carpetas del espacio de trabajo abierto: única fuente de «qué proyectos
// están abiertos», común al mapa de la pestaña suelta y al del panel (ambos deben encender los mismos).
function carpetasAbiertas() {
  return (vscode.workspace.workspaceFolders || []).map((f) => f.uri.fsPath);
}

async function esperarHttpDaemon(intentos, pausaMs) {
  let http = { enabled: false };
  for (let i = 0; i < intentos; i++) {
    try {
      const s = await core.refrescarEstado();
      aplicarEstado(s);
      http = (s.status && s.status.http) || { enabled: false };
      if (http.enabled) return http;
    } catch (e) {
      log(`esperarHttpDaemon: refrescarEstado falló (${e.message || e})`);
    }
    await new Promise((r) => setTimeout(r, pausaMs));
  }
  return http;
}

// Ejecuta el remedio `fix` del check reparable (F1). kind='tool' → llama la tool MCP y
// re-chequea al vuelo; kind='script' → lo lanza en la terminal integrada (a la vista) y
// ofrece re-chequear al terminar (el comando shell puede tardar y no lo podemos esperar).
async function repararCheck(item) {
  requireCore();
  const check = item && item._check;
  const fix = check && check.fix;
  if (!fix) { vscode.window.showErrorMessage('Este check no tiene una reparación asociada.'); return; }

  if (fix.kind === 'tool') {
    await vscode.window.withProgress(
      { location: vscode.ProgressLocation.Notification, title: `Engram: ${fix.label}…`, cancellable: false },
      async () => { await core.tool(fix.value, {}); }
    );
    // Re-lanza health y refresca el árbol; notifica con el resumen resultante.
    await refrescarDoctor();
    const resumen = (_ultimaHealth && _ultimaHealth.summary) || 'health re-ejecutado';
    vscode.window.showInformationMessage(`Reparación aplicada (${fix.label}). ${resumen}`);
  } else if (fix.kind === 'orden' && argsValidos(fix.args)) {
    // Orden estructurada: la regla «qué remedios existen y con qué argumentos» es de Rust; aquí
    // solo se lanza el ejecutable de ESTA instalación con los args tal cual, sin shell de por
    // medio (un texto remoto tecleado en un shell sería inyección y obligaría a citar rutas).
    if (!core.ejecutable) { vscode.window.showErrorMessage('No hay un ejecutable de Engram para ejecutar la reparación.'); return; }
    const { codigo } = await terminalDelMotor({ nombre: 'Engram: reparar', args: fix.args }).terminado;
    // Se re-mide SIEMPRE al acabar el remedio: que el proceso saliera con 0 no prueba que la
    // comprobación se arreglara (p. ej. los hooks sin ningún cliente instalado donde cablear), y
    // callarlo dejaba al usuario sin saber que seguía en fallo.
    const informe = await medirHealth();
    const etiqueta = fix.label || ('engram ' + fix.args.join(' '));
    const sin = informe ? textoRemedioSinEfecto(buscarCheck(informe, check.id), etiqueta) : null;
    if (codigo !== 0) {
      vscode.window.showWarningMessage(
        `«${etiqueta}» no terminó bien (${codigo === undefined ? 'se interrumpió' : 'código ' + codigo}). El motivo está en la terminal «Engram: reparar», que sigue abierta.`
      );
    } else if (!informe) {
      vscode.window.showWarningMessage(`Se ejecutó «${etiqueta}», pero no se pudo re-medir la salud para comprobar si quedó arreglado.`);
    } else if (sin) {
      (sin.nivel === 'error' ? vscode.window.showErrorMessage : vscode.window.showWarningMessage)(sin.mensaje);
    } else {
      vscode.window.showInformationMessage(`Reparación aplicada (${etiqueta}). ${(informe && informe.summary) || 'health re-ejecutado'}`);
    }
  } else if (fix.kind === 'script' && typeof fix.value === 'string') {
    // Forma heredada (motor antiguo): un texto para un shell. Jamás se ejecuta, porque viene del
    // motor sin escapar; se muestra para que el usuario decida a mano.
    vscode.window.showWarningMessage(
      `Este motor propone una reparación que la extensión no ejecuta sola: ${fix.value}`
    );
  } else {
    vscode.window.showErrorMessage(`Tipo de reparación desconocido: ${fix.kind}`);
  }
}

/**
 * Indica si `args` es una lista no vacía de textos: lo único que se acepta como argumentos
 * de una orden del motor. Cualquier otra forma se trata como remedio desconocido, no se adivina.
 * @param {unknown} args
 * @returns {boolean}
 */
function argsValidos(args) {
  return Array.isArray(args) && args.length > 0 && args.every((a) => typeof a === 'string');
}

/**
 * Abre una terminal propia (terminal.js, su dueño) cuyo proceso es el ejecutable de la INSTALACIÓN con
 * `args`, lanzado por el núcleo con su carpeta y entorno. Requiere `core.ejecutable`.
 * @param {Object} o
 * @param {string} o.nombre Título de la terminal.
 * @param {string[]} o.args Argumentos para el ejecutable, tal cual.
 * @param {string} [o.ejecutable] Otro ejecutable de la misma instalación (la orden de recuperación puede
 *        venir de una copia anterior); por defecto el vigente.
 * @param {boolean} [o.cerrarAlAcabarBien=false] Cerrar la terminal si el proceso sale con 0.
 * @returns {{terminal: object, terminado: Promise<{codigo: (number|undefined)}>, cerrar: () => void}}
 */
function terminalDelMotor({ nombre, args, ejecutable, cerrarAlAcabarBien = false }) {
  return abrirTerminal({
    nombre,
    cerrarAlAcabarBien,
    orden: textoOrden(ejecutable || core.ejecutable, args),
    lanzar: (onSalida) => core.lanzarInteractivo(args, { onSalida, ejecutable }),
  });
}

// Gestiona el servicio del SO (install/restart/uninstall) SIEMPRE con confirmación modal
// previa y ejecución EN LA TERMINAL INTEGRADA visible (`engram servicio <accion>`): cambia
// estado del SO (registra/elimina una tarea programada · LaunchAgent · systemd-user por
// USUARIO, sin admin, que arranca engramd al login), así que el usuario debe verlo — nunca
// oculto. Tras lanzar, ofrece re-chequear el estado del servicio en el árbol.
async function gestionarServicio(accion) {
  if (!core || !core.ejecutable) { vscode.window.showErrorMessage('No hay una instalación de Engram para gestionar el servicio del SO.'); return; }

  const textos = {
    install: {
      titulo: 'Instalar servicio del SO',
      cuerpo: 'Registrará una tarea/agent POR USUARIO (Windows: tarea programada · macOS: '
        + 'LaunchAgent · Linux: systemd-user; sin permisos de administrador) que arranca el '
        + 'daemon engramd al iniciar sesión.\n\nEl servicio es opcional: sin él, el daemon lo '
        + 'auto-arranca el primer cliente que lo necesita.',
      boton: 'Instalar',
    },
    restart: {
      titulo: 'Reiniciar servicio del SO',
      cuerpo: 'Parará y volverá a arrancar el servicio del SO que supervisa a engramd.',
      boton: 'Reiniciar',
    },
    uninstall: {
      titulo: 'Desinstalar servicio del SO',
      cuerpo: 'Parará el servicio y eliminará su registro del SO (la tarea/agent de arranque '
        + 'al login). El daemon seguirá auto-arrancándose bajo demanda cuando un cliente lo use.',
      boton: 'Desinstalar',
    },
  };
  const t = textos[accion];
  if (!t) { vscode.window.showErrorMessage(`Acción de servicio desconocida: ${accion}`); return; }

  const ok = await vscode.window.showWarningMessage(t.cuerpo, { modal: true, detail: t.titulo }, t.boton);
  if (ok !== t.boton) return;

  terminalDelMotor({ nombre: `Engram: servicio (${accion})`, args: ['servicio', accion], cerrarAlAcabarBien: true });
  const sel = await vscode.window.showInformationMessage(
    `Ejecutando «${t.titulo.toLowerCase()}» en la terminal. Cuando termine, re-chequea el estado.`,
    'Re-chequear estado',
  );
  if (sel === 'Re-chequear estado') await refrescarService();
}

// Escribe preferencias por la PUERTA HUMANA del demonio (admin.preferenciasAplicar, origen
// «extension»): el usuario actúa en persona, así que no pasa por el repaso ni la propuesta de las
// herramientas del modelo, y la revisión queda en el historial con su origen. Los planes los arma
// prefsPlan.js; la validación es del motor y su mensaje llega tal cual si rechaza.
async function aplicarPlanDePrefs(params) {
  return core.admin('preferenciasAplicar', params);
}

// Carga la lista ESTRUCTURADA de preferencias (con id/capa/fechas) vía admin.snapshot.
async function cargarPrefs() {
  const snap = await core.snapshot();
  return Array.isArray(snap.preferencias) ? snap.preferencias : [];
}

// Abre (o reenfoca) el editor de preferencias y le cablea los callbacks de mutación.
// Cada callback muta vía tool, refresca el árbol de prefs y devuelve la lista FRESCA
// para que el panel re-renderice sus tarjetas (o null si la acción se canceló).
async function abrirEditorPrefs(focusId) {
  const prefs = await cargarPrefs();
  PrefsEditorPanel.show(prefs, {
    focusId,
    onSave: async ({ id, trigger, lesson }) => {
      const plan = prefsPlan.planRetocar(await cargarPrefs(), id, trigger, lesson);
      if (plan) await aplicarPlanDePrefs(plan);
      prefsProvider.refresh();
      return cargarPrefs();
    },
    onDelete: async ({ id }) => {
      const ok = await vscode.window.showWarningMessage(
        `¿Borrar la preferencia #${id}?`, { modal: true }, 'Borrar'
      );
      if (ok !== 'Borrar') return null; // cancelado: el panel solo desbloquea botones.
      await aplicarPlanDePrefs(prefsPlan.planBorrar(id));
      prefsProvider.refresh();
      return cargarPrefs();
    },
    onCreate: async ({ trigger, lesson }) => {
      await aplicarPlanDePrefs(prefsPlan.planCrear(trigger, lesson));
      prefsProvider.refresh();
      return cargarPrefs();
    },
  });
}

// Refleja el filtro activo en la descripción de la vista + el contexto que gobierna
// el botón «Quitar filtro» (C). Fuente ÚNICA de esos dos side-effects para que fijar
// y limpiar no diverjan.
function reflejarFiltro(view, key, f) {
  if (view) view.description = f ? `filtro: ${f}` : '';
  if (key) vscode.commands.executeCommand('setContext', key, !!f);
}

// InputBox de filtro: guarda el texto en el provider y refleja el estado activo en la
// descripción de la vista y en el contexto del botón «Quitar filtro» (B5 + C). Vacío = limpiar.
async function pedirFiltro(provider, view, titulo, key) {
  const texto = await vscode.window.showInputBox({
    prompt: `${titulo}: filtrar (deja vacío para limpiar)`,
    value: provider.filtro || '',
  });
  if (texto === undefined) return; // cancelado con Esc → no tocar el filtro.
  const f = provider.setFiltro(texto);
  reflejarFiltro(view, key, f);
}

// Quita el filtro de una vista: vacía el provider (refresca), limpia la descripción y
// baja el contexto (oculta el botón). Idempotente si ya no había filtro (C).
function limpiarFiltro(provider, view, key) {
  provider.setFiltro('');
  reflejarFiltro(view, key, '');
}

// Cambia la visibilidad de un Spark (colmena) y refresca. Lo invoca el botón «Compartir/
// Retirar de la Colmena» del webview de detalle (onShare), que re-renderiza con la nueva.
async function sparkShareHandler(spark, visibility) {
  requireCore();
  if (!spark || spark.id == null) { vscode.window.showErrorMessage('Spark sin id.'); return; }
  const changed = await core.share([spark.id], visibility);
  const verbo = visibility === 'team' ? 'compartido con' : 'retirado de';
  vscode.window.showInformationMessage(
    changed ? `Spark #${spark.id} ${verbo} la Colmena.` : `Sin cambios (¿el Spark #${spark.id} ya estaba así, o no es una memoria?).`
  );
  // Si el panel de detalle está abierto para este Spark, refléjalo con la visibilidad nueva.
  if (SparkPanel._current && SparkPanel._current._spark && SparkPanel._current._spark.id === spark.id) {
    SparkPanel.show({ ...spark, visibility }, { onShare: sparkShareHandler });
  }
  await refrescarDatos();
}

// Chequeo de release nueva del MOTOR y de COHERENCIA con la extensión. La extensión es la puerta, no el
// cerebro: quien sabe consultar la release, compararla y respetar el interruptor del usuario es el
// EJECUTABLE, y se le pregunta con `engram actualizar --comprobar --json` (core.comprobarMotor). Aquí no
// se lee ninguna caché ni se compara ninguna versión del motor; solo se contrasta la versión que dice el
// motor (`instalada`) con la de la extensión mediante decidirCoherencia (dueño único de esa regla).
//   - silencioso (arranque/foco): solo notifica si HAY novedad (versión nueva del motor, o extensión
//     desfasada); si todo coincide, o no se pudo comprobar, se calla.
//   - forzar (comando del usuario): informa de cualquier desenlace, con el motivo tal cual lo da
//     el ejecutable.
//   - soloEstado (al terminar una actualización): solo pinta/limpia el aviso del árbol, sin ofrecer ni
//     avisar de nada.
// No se ofrece nada mientras haya una actualización en curso o una recarga pendiente: lo que se
// ofreciera ya está hecho o corriendo. El estado del aviso, en cambio, se mantiene al día también tras
// la actualización (ver soloEstado).
async function comprobarActualizacionMotor({ forzar = false, silencioso = false, soloEstado = false } = {}) {
  if (!core || !core.instalado) {
    if (!silencioso) vscode.window.showInformationMessage('SUGO Engram: no hay una instalación del motor para comprobar actualizaciones.');
    return;
  }
  if (actualizacion.ocupada() && !soloEstado) {
    log('comprobación de actualizaciones omitida: hay una actualización en curso o una recarga pendiente');
    return;
  }
  const v = await core.comprobarMotor();
  // Pinta/limpia el aviso del nodo «Instalación». Solo «hay nueva» lo enciende; «no se pudo» o
  // «en curso» no dicen nada del estado y lo dejan como estaba (no borran un aviso ya visible).
  if (v.estado === 'hay_nueva' || v.estado === 'al_dia') {
    estadoProvider.setUpdate({ hay: v.estado === 'hay_nueva', actual: v.instalada, latest: v.nueva });
  }
  if (soloEstado) return;

  if (v.estado === 'hay_nueva') {
    const sel = await vscode.window.showInformationMessage(
      `SUGO Engram: hay una versión nueva del motor (v${v.nueva}, tienes v${v.instalada}).`,
      'Actualizar Engram…',
    );
    if (sel === 'Actualizar Engram…') await vscode.commands.executeCommand('sugoEngram.actualizarMotor');
    return;
  }
  // Sin motor nuevo: la extensión puede ir por detrás (el usuario actualizó el motor por otra vía).
  // Funciona también sin red: no depende de que la consulta de la release haya salido bien.
  const coherencia = decidirCoherencia(v.instalada, versionExtension());
  if (coherencia === 'actualizar_extension') {
    const sel = await vscode.window.showInformationMessage(
      `SUGO Engram: la extensión (v${versionExtension()}) no coincide con el motor (v${v.instalada}).`,
      'Actualizar Engram…',
    );
    if (sel === 'Actualizar Engram…') await vscode.commands.executeCommand('sugoEngram.actualizarMotor');
    return;
  }
  // Al día o sin dato: solo el chequeo FORZADO informa (el silencioso calla si no hay novedad).
  if (!forzar) return;
  if (coherencia === 'actualizar_motor') {
    vscode.window.showInformationMessage(`SUGO Engram: la extensión (v${versionExtension()}) es más nueva que el motor (v${v.instalada}) y aún no hay un motor más nuevo publicado.`);
  } else if (v.estado === 'al_dia') {
    vscode.window.showInformationMessage(`SUGO Engram: el motor y la extensión están al día${v.instalada ? ` (v${v.instalada})` : ''}.`);
  } else if (v.estado === 'en_curso') {
    vscode.window.showInformationMessage('SUGO Engram: ya hay una comprobación en curso; inténtalo de nuevo en unos segundos.');
  } else {
    vscode.window.showWarningMessage(`SUGO Engram: no se pudo comprobar la versión del motor (${v.motivo}).`);
  }
}

// Actualiza Engram (o recupera una actualización cortada): todo el flujo es de actualizar.js, que
// recibe de aquí lo que necesita de la extensión y que no puede importar sin ciclo. Cerrar el puente
// antes, reinicializar el núcleo después y el banner del diario dependen de `core`, que es de este
// módulo.
async function actualizarEngram(recuperar) {
  await actualizacion.actualizar({
    recuperar,
    deps: {
      nucleo: () => core,
      reinicializar: () => reinicializarCore(_extensionContext),
      terminalDelMotor,
      repintarAviso: () => comprobarActualizacionMotor({ soloEstado: true, silencioso: true }).catch((e) => log(`repintar el aviso de actualización falló: ${e.message || e}`)),
      versionExtension: versionExtension(),
      log,
    },
  });
}

// Versión de ESTA extensión (la de su package.json): la referencia de la coherencia, junto con la
// versión que dice el motor. Una sola versión para todo: la VSIX de la release X.Y.Z lleva el motor X.Y.Z.
function versionExtension() {
  return _extensionContext && _extensionContext.extension ? _extensionContext.extension.packageJSON.version : '0.0.0';
}

// Pregunta al EJECUTABLE si el demonio puede abrir la base y pinta (o limpia) el banner de recuperación
// del árbol de Estado. Una actualización cortada (luz, ventana cerrada) deja el diario en una fase en la
// que el demonio se niega a abrir; desde fuera solo se le vería «caído». El banner sale SOLO con
// `abre === false`: `null` (no se supo) no es una avería demostrada y no asusta al usuario. Nunca rechaza.
async function refrescarDiario() {
  if (!core || !core.instalado) return;
  try {
    const d = await core.estadoDiario();
    if (d.abre === null) log(`diario de actualización: sin respuesta legible (${d.motivo})`);
    estadoProvider.setDiario(d.abre === false ? d : null);
  } catch (e) {
    log(`consulta del diario falló: ${e.message || e}`);
  }
}

// Clave del interruptor «Mostrar avanzadas y del motor» del editor de ajustes. Vive en el
// globalState de la extensión y NO en el webview: el almacén de un webview muere con su pestaña
// (su origen es efímero), y la elección debe recordarse entre sesiones como en el panel web.
const CLAVE_ENV_AVANZADAS = 'sugoEngram.envAvanzadas';

// Abre el editor de «Ajustes del motor» (.env). El catálogo, los valores vigentes y la validación
// los sirve el MOTOR por IPC (admin.env / admin.envSet): la extensión ya no parsea .env.example
// —que era un segundo catálogo envejeciendo solo— ni escribe el fichero por su cuenta. Los
// callbacks se inyectan (DI: la vista no toca el core). Ver el porqué completo en envEditor.js.
async function abrirEnvEditor() {
  const datos = await listarEnvMotor();

  EnvEditorPanel.show(datos, {
    // Un cambio por llamada, como la pestaña Config del panel: el motor devuelve la fila RELEÍDA
    // del disco (procedencia y pendiente-de-reinicio recalculados) y la vista repinta solo esa.
    // `value: null` = retirar el ajuste (comenta la línea, reversible).
    onGuardar: async (cambios) => {
      await core.ensureDaemon();
      const frescas = [];
      for (const c of cambios) {
        const r = await core.admin('envSet', { key: c.key, value: c.value === undefined ? null : c.value });
        if (r && r.var) frescas.push(r.var);
      }
      return frescas;
    },
    // El daemon lee el .env al arrancar: reiniciarlo es lo que APLICA los cambios. Se re-lista al
    // final para que los avisos de «pendiente de reinicio» se apaguen con datos, no por optimismo.
    onReiniciar: async () => {
      await core.stopDaemon();
      await core.ensureDaemon();
      await refrescarTodo();
      vscode.window.showInformationMessage('Motor reiniciado: los ajustes del .env ya están aplicados.');
      return listarEnvMotor();
    },
    onAvanzadas: (valor) => {
      if (_extensionContext) _extensionContext.globalState.update(CLAVE_ENV_AVANZADAS, valor === true);
    },
  });
}

// Pide al motor el catálogo con el estado real de cada variable. Un daemon que no arranca no debe
// dejar la pestaña en blanco sin explicación: se devuelve el error DENTRO de los datos y la vista
// lo enseña en su banner (el usuario puede leer el motivo y reintentar abriendo de nuevo).
async function listarEnvMotor() {
  const avanzadas = _extensionContext
    ? _extensionContext.globalState.get(CLAVE_ENV_AVANZADAS, false) === true
    : false;
  try {
    await core.ensureDaemon();
    const r = await core.admin('env', {});
    return {
      vars: (r && r.vars) || [],
      grupos: (r && r.grupos) || [],
      envPath: (r && r.envPath) || '',
      avanzadas,
    };
  } catch (e) {
    const motivo = (e && e.message) || String(e);
    log(`no se pudo leer la configuración del motor: ${motivo}`);
    return {
      vars: [], grupos: [], envPath: '', avanzadas,
      error: `No se pudo leer la configuración del motor: ${motivo}`,
    };
  }
}

// --- B4: búsqueda unificada (Sparks por recall + topics/prefs/checks cacheados) ---
async function buscarUnificado(query) {
  const grupos = { sparks: [], topics: [], prefs: [], checks: [] };
  const f = String(query || '').toLowerCase();
  // (1) Sparks por recall semántico (requiere daemon; si cae, grupo vacío).
  if (core && core.instalado) {
    try {
      const r = await core.tool('recall', { query, top_k: 10 });
      grupos.sparks = Array.isArray(r.data) ? r.data
        : (r.data && Array.isArray(r.data.results)) ? r.data.results : [];
    } catch (e) { log(`recall del buscador falló: ${e.message || e}`); }
  }
  // (2) Topics por substring (del snapshot cacheado).
  const snap = _ultimoSnapshot || {};
  const topics = Array.isArray(snap.topics) ? snap.topics
    : (snap.stats && Array.isArray(snap.stats.topics)) ? snap.stats.topics : [];
  grupos.topics = topics.filter((t) => String(t.topic || '(sin topic)').toLowerCase().includes(f));
  // (3) Preferencias por substring de trigger/lesson.
  const prefs = Array.isArray(snap.preferencias) ? snap.preferencias : [];
  grupos.prefs = prefs.filter((p) => `${p.trigger || ''} ${p.lesson || ''}`.toLowerCase().includes(f));
  // (4) Checks de health por substring de label/id.
  const checks = (_ultimaHealth && Array.isArray(_ultimaHealth.checks)) ? _ultimaHealth.checks : [];
  grupos.checks = checks.filter((c) => `${c.label || ''} ${c.id || ''}`.toLowerCase().includes(f));
  return grupos;
}

// Navegación al hacer click en un resultado del buscador.
function onAbrirResultado(kind, item) {
  if (kind === 'spark') {
    vscode.commands.executeCommand('sugoEngram.sparkDetalle', item);
  } else if (kind === 'topic') {
    // La gestión de Sparks por topic vive ahora en el Panel local (0.8.0: se retiró la vista
    // «Sparks» del lateral que este click enfocaba). Abrimos ese panel — la casa nueva de los
    // Sparks — en vez de dejar un click muerto colgando de una vista que ya no existe.
    vscode.commands.executeCommand('sugoEngram.abrirPanel');
  } else if (kind === 'pref') {
    vscode.commands.executeCommand('engramPrefs.focus');
  } else if (kind === 'check') {
    vscode.commands.executeCommand('engramStatus.focus');
  }
}

// Abre la pestaña del mapa del corpus (o la trae al frente si ya existe). El mapa no conoce
// vscode.workspace ni el core: recibe sus puertas por inyección.
// Sin requireCore aquí: si el core aún arranca, el error lo enseña la propia pestaña (con
// «reintentar») en vez de un aviso suelto, y la apertura automática no estorba.
function abrirGrafo(context) {
  GrafoPanel.show({
    context,
    admin: (m, p) => { requireCore(); return core.admin(m, p); },
    carpetas: carpetasAbiertas,
    abrirDetalle: (id) => abrirDetalleSpark({ id }),
    log,
  });
}

// Decide si un cambio de visibilidad de una de las tres vistas abre el mapa. El ajuste se lee
// en CADA aviso (no al activar) para que activarlo o desactivarlo surta efecto sin recargar.
function avisarVisibilidadMapa(apertura, vista, visible) {
  const ajuste = vscode.workspace.getConfiguration('sugoEngram').get('grafo.abrirAlEntrar', true);
  if (apertura.visibilidad(vista, visible, Date.now(), ajuste)) {
    vscode.commands.executeCommand('sugoEngram.abrirGrafo');
  }
}

// Abre el detalle de un Spark POR NÚMERO: lee siempre la fila completa con admin.spark (una
// sola puerta para el buscador, el recall y el mapa; antes se enriquecía con un recall por
// disparador, que además traía el Spark equivocado si otro se le parecía más) y adjunta el
// historial de entregas federadas (core.serves → _serves) para la sección «Consultas».
async function abrirDetalleSpark(spark) {
  if (!spark || spark.id == null) return;
  requireCore();
  const { spark: fila } = await core.admin('admin.spark', { id: spark.id });
  if (!fila) {
    vscode.window.showWarningMessage(`Engram: el Spark #${spark.id} ya no existe.`);
    return;
  }
  let full = fila;
  // Trazabilidad federada: a quién y cuándo se sirvió este Spark (admin.serves).
  try { full = { ...full, _serves: await core.serves(full.id) }; }
  catch (e) { log(`serves del spark falló: ${e.message || e}`); }
  // Sin onMarkUseful (0.8.0): el termómetro mark_useful nace del USO REAL del agente (señal
  // N2), no de un click humano de navegación que contaminaría esa métrica. Solo onShare.
  SparkPanel.show(full, { onShare: sparkShareHandler });
}

// Envuelve cada comando en try/catch para que un fallo del core no reviente la extensión.
function guard(fn) {
  return async (...args) => {
    try { return await fn(...args); }
    catch (err) {
      log(`comando error: ${err && err.stack ? err.stack : err}`);
      vscode.window.showErrorMessage(`Engram: ${err && err.message ? err.message : err}`);
    }
  };
}

function requireCore() {
  if (!core || !core.instalado) {
    throw new Error('SUGO Engram no está instalado o no se pudo inicializar. Revisa sugoEngram.projectRoot.');
  }
}

async function deactivate() {
  try { if (core) await core.cerrar(); }
  catch (e) { /* cierre best-effort */ }
}

module.exports = { activate, deactivate };
