'use strict';
const vscode = require('vscode');
const { fmtUptime, fmtEdad } = require('./util');
const doc = require('./docsEstado'); // tooltips-documentación (qué ES · de dónde SALE · qué significan)

// TreeDataProvider de la vista "Estado". Responsabilidad única: pintar el snapshot
// de estado del core (instalación + daemon + hive + servicio SO + health checks)
// como un árbol. NO llama al core: consume lo que la extensión le inyecta vía
// setState()/setDoctor()/setService(), para no bloquear el render con IO.
class EstadoTreeProvider {
  constructor() {
    this._emitter = new vscode.EventEmitter();
    this.onDidChangeTreeData = this._emitter.event;
    this._estado = null;   // snapshot de core.estado
    this._doctor = null;   // resultado de core.doctor() (entorno)
    this._health = null;   // resultado de la tool health ({ok, summary, checks})
    this._healthTs = null; // ms epoch de la MEDICIÓN del health (sello de frescura, ver setHealth)
    this._service = null;  // resultado de core.serviceStatus()
    this._share = null;    // { total, team, private } de admin.snapshot (Hive, B2)
    this._update = null;   // { hay, actual, latest } del chequeo de release del motor
    this._diario = null;   // estado del diario si el demonio NO puede abrir la base (actualización cortada), si no null
    this._filtro = '';     // filtro de texto por label (B5)
  }

  setState(estado) { this._estado = estado; this.refresh(); }
  setDoctor(doctor) { this._doctor = doctor; this.refresh(); }
  // SELLA la hora de la medición junto al informe. PORQUÉ: a diferencia del panel central
  // (que re-mide en vivo en cada apertura vía GET /mcp/health), este árbol pinta una FOTO —
  // se re-mide en activación, en comandos y al recuperar el foco (throttle de 5 min), no en
  // cada tick del polling. Sin fecha, esa foto se lee como estado PRESENTE: caso real
  // 28-07-2026, árbol «OK con 1 aviso» vs panel «TODO EN VERDE» con la misma línea de
  // health.js. El nodo «Health checks» pinta la edad para que la foto no mienta por omisión.
  setHealth(health) {
    this._health = health;
    this._healthTs = health ? Date.now() : null;
    this.refresh();
  }
  setService(service) { this._service = service; this.refresh(); }
  setShare(share) { this._share = share; this.refresh(); }
  // Chequeo de actualización del MOTOR (release nueva en origin): la extensión lo
  // inyecta; el nodo «Instalación» lo pinta como aviso clicable (DI, no llama al core).
  setUpdate(update) { this._update = update; this.refresh(); }
  // Banner de recuperación: la extensión inyecta el estado del diario SOLO cuando el ejecutable dice
  // `abre: false` (actualización cortada a medias); null lo retira. DI como el resto: no llama al core.
  setDiario(diario) { this._diario = diario; this.refresh(); }
  setFiltro(texto) { this._filtro = (texto || '').trim(); this.refresh(); return this._filtro; }
  get filtro() { return this._filtro; }
  refresh() { this._emitter.fire(); }

  getTreeItem(item) { return item; }

  getChildren(element) {
    if (!element) {
      const roots = this._roots();
      if (!this._filtro) return roots;
      // Filtro por label (case-insensitive): oculta los nodos raíz que no casan (B5).
      const f = this._filtro.toLowerCase();
      return roots.filter((it) => String(it.label || '').toLowerCase().includes(f));
    }
    if (element._kids) return element._kids;
    return [];
  }

  // Construye un TreeItem. Icono opcional con COLOR (ThemeColor) para el semáforo de
  // salud (B3). TODOS los nodos con hijos arrancan COLAPSADOS (no expandidos).
  _node(label, { desc, tooltip, icon, color, kids, ctx } = {}) {
    const collapsible = kids && kids.length
      ? vscode.TreeItemCollapsibleState.Collapsed
      : vscode.TreeItemCollapsibleState.None;
    const it = new vscode.TreeItem(label, collapsible);
    if (desc != null) it.description = String(desc);
    if (tooltip != null) it.tooltip = tooltip;
    if (icon) it.iconPath = color ? new vscode.ThemeIcon(icon, new vscode.ThemeColor(color)) : new vscode.ThemeIcon(icon);
    if (ctx) it.contextValue = ctx;
    it._kids = kids || null;
    return it;
  }

  _roots() {
    const e = this._estado;
    if (!e) return [this._node('Cargando estado…', { icon: 'loading~spin' })];

    // Instalación no detectada: estado degradado con ACCIONES clicables (los items
    // llevan command — un tree item sin command es un cartel muerto).
    if (e.instalado === false) {
      const noInstalado = this._node('SUGO Engram no detectado', {
        icon: 'warning',
        tooltip: e.error || 'No se detectó ninguna instalación (workspace, ENGRAM_HOME, hooks de ~/.claude).',
      });
      const ubicar = this._node('Ubicar instalación existente…', { icon: 'folder-opened' });
      ubicar.command = { command: 'sugoEngram.ubicarInstalacion', title: 'Ubicar instalación' };
      // «Instalar» va primero: es el camino de quien no tiene nada (la VSIX trae el motor), y
      // «Ubicar» el de quien ya instaló por otra vía. El tooltip avisa del traslado de Engram 4 sin
      // detectarlo aquí: lo detecta `relevo --hallar` (Rust) al instalar y la extensión pregunta.
      const instalar = this._node('Instalar SUGO Engram…', {
        icon: 'cloud-download',
        tooltip: 'Instala el motor que trae esta extensión. Si tienes Engram 4 instalado con Node, te preguntará si trasladas tus memorias a la instalación nueva.',
      });
      instalar.command = { command: 'sugoEngram.instalar', title: 'Instalar' };
      return [noInstalado, instalar, ubicar];
    }

    const roots = [];
    const status = e.status || {};

    // --- Banner de actualización interrumpida: lo PRIMERO, porque con el diario así el demonio se
    // niega a abrir y todo lo demás del árbol es una consecuencia. El texto del aviso es de Rust. ---
    if (this._diario) {
      const banner = this._node('Actualización interrumpida', {
        desc: 'pulsa para recuperar',
        icon: 'error',
        color: 'errorForeground',
        tooltip: this._diario.aviso || 'Una actualización quedó a medias y el demonio no puede abrir la base hasta recuperarla.',
        ctx: 'engramDiario.recuperable',
      });
      banner.command = { command: 'sugoEngram.recuperarActualizacion', title: 'Recuperar' };
      roots.push(banner);
    }

    // --- Instalación (con aviso de actualización del motor si la hay) ---
    // Si el chequeo de release detectó una versión más nueva, el nodo cambia a
    // «vX → vY disponible» + icono cloud-download + contextValue/command que
    // disparan la actualización (`engram actualizar`). Si no, se queda como estaba.
    const up = this._update;
    const actualizable = !!(up && up.hay);
    const instalNode = this._node('Instalación', {
      desc: actualizable
        ? `v${up.actual} → v${up.latest} disponible`
        : (status.version ? `v${status.version}` : 'detectada'),
      icon: actualizable ? 'cloud-download' : 'check',
      color: actualizable ? 'charts.blue' : undefined,
      tooltip: doc.instalacion({ version: status.version, projectRoot: e.projectRoot }),
      ctx: actualizable ? 'engramInstalacion.actualizable' : undefined,
    });
    if (actualizable) {
      instalNode.command = { command: 'sugoEngram.actualizarMotor', title: 'Actualizar el motor' };
    }
    roots.push(instalNode);

    // --- Daemon ---
    const vivo = !!e.daemonVivo;
    // DERIVA DE VERSIÓN: el daemon es un proceso de larga vida; si el fuente en disco
    // avanzó (commit/upgrade del dev) el proceso vivo sigue reportando su versión de
    // ARRANQUE (status.version) mientras el disco ya va por otra (status.source_version).
    // Ese ✓ verde mentiría. La versión del disco la da SOLO el daemon (source_version): la
    // extensión ya no lee un package.json de la raíz (el motor de Rust no lo necesita y su
    // ausencia no es un fallo). Solo se marca deriva si TENEMOS ambas y difieren.
    const daemonVer = status.version ? String(status.version).trim() : null;
    const fuenteVer = status.source_version ? String(status.source_version).trim() : null;
    const deriva = !!(vivo && daemonVer && fuenteVer && daemonVer !== fuenteVer);
    const daemonKids = [];
    if (vivo) {
      // Acción de reinicio al frente: nodo ámbar clicable que dispara el reinicio completo
      // (stop + arranque), la ÚNICA vía que carga el binario nuevo (el motor no tiene recarga
      // en caliente).
      if (deriva) {
        const reiniciar = this._node(`Reiniciar para cargar v${fuenteVer}`, {
          icon: 'warning',
          color: 'charts.yellow',
          tooltip: `El daemon corre v${daemonVer} pero el fuente en disco es v${fuenteVer}. Reinícialo para cargar el código nuevo.`,
        });
        reiniciar.command = { command: 'sugoEngram.reiniciarDaemon', title: 'Reiniciar daemon' };
        daemonKids.push(reiniciar);
      }
      if (status.pid != null) daemonKids.push(this._node('PID', { desc: status.pid, icon: 'server-process', tooltip: doc.pid({ pid: status.pid }) }));
      if (status.uptime_ms != null) daemonKids.push(this._node('Uptime', { desc: fmtUptime(status.uptime_ms), icon: 'watch', tooltip: doc.uptime({ uptimeMs: status.uptime_ms }) }));
      const emb = status.embedder || {};
      // Descripción con la FICHA real (bloque A): "Qwen3-Embedding-0.6B · Q8_0 · 1024d".
      // Si faltan metadatos (backend legacy o daemon viejo), cae al estado + backend.
      const fichaDesc = [emb.model, emb.quant, emb.dim != null ? `${emb.dim}d` : null]
        .filter(Boolean).join(' · ');
      daemonKids.push(this._node('Embedder', {
        desc: fichaDesc || `${emb.loaded ? 'cargado' : 'sin cargar'}${emb.backend ? ' · ' + emb.backend : ''}`,
        icon: emb.loaded ? 'check' : 'circle-outline',
        tooltip: doc.embedder(emb),
      }));
      const http = status.http || {};
      daemonKids.push(this._node('HTTP', {
        desc: http.enabled ? `on :${http.port ?? '?'}` : 'off',
        icon: http.enabled ? 'globe' : 'circle-slash',
        tooltip: doc.http(http),
      }));
      if (status.sessions != null) {
        const n = Array.isArray(status.sessions) ? status.sessions.length : status.sessions;
        daemonKids.push(this._node('Sesiones', { desc: n, icon: 'account', tooltip: doc.sesiones({ n }) }));
      }
    }
    // Con deriva el nodo raíz pasa a AVISO ámbar (aunque el daemon esté vivo): el ✓ verde
    // sería un falso «al día». El command lo hace clicable para reiniciar de un toque.
    const daemonNode = this._node('Daemon', {
      desc: deriva ? `v${daemonVer} ≠ fuente v${fuenteVer}` : (vivo ? 'vivo' : 'caído'),
      icon: deriva ? 'warning' : (vivo ? 'pass' : 'error'),
      color: deriva ? 'charts.yellow' : (vivo ? 'charts.green' : 'charts.red'),
      tooltip: deriva
        ? `Daemon v${daemonVer} ≠ fuente v${fuenteVer} — reiniciar para cargar el código nuevo`
        : doc.daemon({ vivo }),
      kids: daemonKids,
    });
    if (deriva) daemonNode.command = { command: 'sugoEngram.reiniciarDaemon', title: 'Reiniciar daemon' };
    roots.push(daemonNode);

    // --- Hive ---
    const hive = status.hive || {};
    if (hive.enabled != null || vivo) {
      const fed = Array.isArray(hive.federados) ? hive.federados.length : (hive.federados ?? 0);
      // Recuento de compartición (admin.snapshot.share): compartidos con la Colmena vs privados (B2).
      const sh = this._share || {};
      const hiveKids = [];
      if (sh.total != null) {
        hiveKids.push(this._node('Compartidos', { desc: sh.team ?? 0, icon: 'broadcast', color: 'charts.green', tooltip: doc.hiveCompartidos({ team: sh.team ?? 0 }) }));
        hiveKids.push(this._node('Privados', { desc: sh.private ?? 0, icon: 'lock', tooltip: doc.hivePrivados({ priv: sh.private ?? 0 }) }));
      }
      roots.push(this._node('Hive', {
        desc: sh.total != null
          ? `compartidos ${sh.team ?? 0} · privados ${sh.private ?? 0}`
          : (hive.enabled ? (hive.connected ? `conectado · ${fed} federados` : 'habilitado, sin conexión') : 'off'),
        icon: hive.enabled ? (hive.connected ? 'broadcast' : 'circle-outline') : 'circle-slash',
        tooltip: doc.hive(hive, sh),
        kids: hiveKids,
      }));
    }

    // --- Servicio del SO ---
    if (this._service) {
      const svc = this._service;
      const label = `${svc.instalado ? 'instalado' : 'no instalado'} · ${svc.activo ? 'activo' : 'parado'}`;
      roots.push(this._node('Servicio del SO', { desc: label, icon: 'gear', tooltip: doc.servicio(svc), ctx: 'engramServicio' }));
    }

    // --- Health checks (tool health) + Entorno (doctor --json) ---
    roots.push(this._healthNode());
    if (this._doctor) roots.push(this._doctorNode());

    return roots;
  }

  // Checklist real del motor: la tool `health` devuelve {ok, summary,
  // checks:[{id, label, status:'ok'|'warn'|'fail', detail}]} — fuente estructurada,
  // a diferencia del doctor (que describe el ENTORNO, ver _doctorNode).
  _healthNode() {
    const h = this._health;
    if (!h) return this._node('Health checks', { desc: 'sin ejecutar', icon: 'pulse', tooltip: doc.healthRoot({}) });

    const checks = Array.isArray(h.checks) ? h.checks : [];
    // Semáforo con color (B3): pass→verde, warn→amarillo, fail→rojo.
    const iconoPorStatus = { ok: 'pass', warn: 'warning', fail: 'error' };
    const colorPorStatus = { ok: 'charts.green', warn: 'charts.yellow', fail: 'charts.red' };
    const kids = checks.map((c) => {
      // Un check con `fix` es REPARABLE: contextValue dedicado (habilita el menú
      // click-derecho de sugoEngram.repararCheck) + guarda el check para el comando.
      const node = this._node(c.label || c.id || 'check', {
        desc: c.status,
        icon: iconoPorStatus[c.status] || 'question',
        color: colorPorStatus[c.status],
        tooltip: doc.check(c),
        ctx: c.fix ? 'engramCheck.fixable' : undefined,
      });
      if (c.fix) node._check = c;
      return node;
    });
    // fails/warns solo alimentan el SEMÁFORO (icono + color) del nodo raíz.
    const fails = checks.filter((c) => c.status === 'fail').length;
    const warns = checks.filter((c) => c.status === 'warn').length;
    // El resumen tiene UNA fuente: el motor (`summary` lo produce runHealthCheck
    // incondicionalmente, health.js:347). El fallback es INERTE a propósito — el
    // recálculo local que había aquí duplicaba la lógica del motor y se habría
    // bifurcado al primer retoque de la redacción del veredicto.
    const resumen = h.summary || '—';
    // Edad de la foto (ver setHealth): sufijo del description + línea del tooltip. Se calcula
    // EN CADA RENDER, y el contador avanza porque el polling del core emite 'estado' en cada
    // tick (~15 s) SIN condición → setState → refresh(). Si algún día ese emit pasa a ser
    // solo-si-cambia, la edad se congelaría aquí (el número, no el informe): habría que
    // repintar este nodo con su propio timer.
    const edad = this._healthTs != null ? fmtEdad(Date.now() - this._healthTs) : null;
    return this._node('Health checks', {
      desc: (checks.length ? resumen : 'sin checks') + (edad ? ` · medido hace ${edad}` : ''),
      icon: fails ? 'error' : warns ? 'warning' : 'pass',
      color: fails ? 'charts.red' : warns ? 'charts.yellow' : 'charts.green',
      tooltip: doc.healthRoot({ summary: h.summary, fails, warns, edad }),
      kids,
    });
  }

  // Entorno según el doctor YA NORMALIZADO por el core (core/formas.js: es el único sitio que
  // conoce las claves del ejecutable). Vista CURADA: a primer nivel solo lo que se quiere ver de
  // un vistazo (versión del motor, backend, dispositivo, GPU, corpus) + las recomendaciones; el
  // resto (plataforma, runtime, GGUF, driver CUDA) baja a un hijo colapsado.
  _doctorNode() {
    const d = this._doctor;
    const kids = [];

    kids.push(this._node('engram_version', { desc: String(d.version ?? '?'), icon: 'circle-small' }));
    if (d.backend) kids.push(this._node('embedding_backend', { desc: d.backend, icon: 'circle-small' }));
    if (d.dispositivo.efectivo) {
      const aviso = d.dispositivo.avisos.length ? ` · ${d.dispositivo.avisos.length} aviso(s)` : '';
      kids.push(this._node('Dispositivo', {
        desc: d.dispositivo.efectivo + aviso,
        icon: 'chip',
        tooltip: d.dispositivo.avisos.join(' · ') || undefined,
      }));
    }
    kids.push(this._node('GPU', { desc: this._gpuDesc(d.gpu), icon: 'circuit-board' }));
    kids.push(this._node('Corpus', { desc: this._corpusDesc(d.corpus), icon: 'database' }));

    for (const r of d.recomendaciones) {
      kids.push(this._node('recomendación', { desc: r, icon: 'lightbulb', tooltip: r }));
    }

    const detalles = [];
    const par = (k, v) => { if (v != null && v !== '') detalles.push(this._node(k, { desc: String(v), icon: 'circle-small' })); };
    par('platform', d.plataforma);
    par('runtime', d.runtime);
    par('gguf_path', d.gguf.ruta);
    par('gguf_exists', d.gguf.existe ? 'sí' : 'no');
    par('cuda_driver_version', d.driverCuda);
    par('dispositivo solicitado', d.dispositivo.solicitado && `${d.dispositivo.solicitado} (${d.dispositivo.origen || '?'})`);
    if (detalles.length) kids.push(this._node('Más detalles', { icon: 'ellipsis', kids: detalles }));

    const desc = d.corpus.error == null ? `cobertura ${d.corpus.coberturaPct}%` : '';
    return this._node('Entorno técnico', { desc, icon: 'beaker', tooltip: doc.entorno(d), kids });
  }

  // Resúmenes legibles (el detalle íntegro vive en el tooltip del entorno).
  _gpuDesc(g) {
    return g.disponible
      ? [g.modelo, g.vramMb != null ? `${g.vramMb} MB` : null].filter(Boolean).join(' · ')
      : 'no detectada (CPU)';
  }

  _corpusDesc(c) {
    return c.error != null ? `error: ${c.error}` : `${c.total} memorias · ${c.coberturaPct}% dual`;
  }
}

module.exports = { EstadoTreeProvider };
