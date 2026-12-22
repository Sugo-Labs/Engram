'use strict';
// Textos DOC (tooltips-documentación) del árbol Estado. Vive APARTE de estadoTree.js
// para no engordar el provider con prosa: estadoTree solo pinta, este módulo explica.
//
// Responsabilidad única: dado el dato dinámico de cada nodo, construir un
// `vscode.MarkdownString` RICO (qué ES · de dónde SALE el dato · qué significan sus
// valores) para que el usuario aprenda cada concepto pasando el ratón. Todo el
// contenido es FIEL al proyecto (arquitectura SLE, contrato daemon-ipc, CLAUDE.md);
// nada inventado.
const vscode = require('vscode');
const { fmtUptime, fmtBytes } = require('./util');

// ── Helpers de formato seguro ────────────────────────────────────────────────
// Escapa los metacaracteres Markdown de un valor DINÁMICO mostrado como texto
// (rutas, versiones): evita que un `_` o `*` en un path deforme el render.
function esc(v) {
  return String(v == null ? '' : v).replace(/([\\`*_{}\[\]()#+\-.!|>~])/g, '\\$1');
}
// Valor dentro de un code-span: los backticks internos romperían el span → se
// sustituyen por un carácter visualmente equivalente (no se escapa nada más dentro
// de un span de código, por eso no usamos esc()).
function code(v) {
  return '`' + String(v == null ? '' : v).replace(/`/g, 'ʼ') + '`';
}

// Ensambla el MarkdownString final a partir de bloques (separados por párrafo).
// supportThemeIcons permite $(icon) inline; isTrusted queda OFF (no ejecutamos
// comandos desde el tooltip — solo texto).
function md(bloques) {
  const ms = new vscode.MarkdownString(bloques.filter(Boolean).join('\n\n'));
  ms.supportThemeIcons = true;
  return ms;
}

// ── Builders por nodo (id → función que recibe su dato dinámico) ──────────────

// Instalación: raíz del install + versión del motor (de admin.status.version).
function instalacion({ version, projectRoot } = {}) {
  return md([
    '$(check) **Instalación de SUGO Engram**',
    'Servidor MCP de memoria asociativa con embeddings locales (SUGO Labs).',
    version ? `Versión del motor: **v${esc(version)}**` : 'Versión del motor: desconocida.',
    projectRoot ? `Raíz del repo:\n${code(projectRoot)}` : 'Raíz del repo: no resuelta.',
    '_Dato de `admin.status` (campos `version` y la raíz detectada del proyecto)._',
  ]);
}

// Daemon: proceso engramd compartido.
function daemon({ vivo } = {}) {
  return md([
    `${vivo ? '$(pass)' : '$(error)'} **Daemon \`engramd\`**`,
    'Proceso ÚNICO dueño de la BD SQLite y del embebedor. Los clientes MCP (uno por '
      + 'IDE), los hooks de cada ventana de Claude Code y esta extensión se conectan a '
      + 'ÉL por un pipe/socket local — así el modelo de embeddings se carga UNA vez y no '
      + 'una por proceso.',
    'La conexión lleva **handshake mutuo HMAC** (cliente y daemon se autentican con un '
      + 'token local). **Un daemon por corpus.**',
    vivo
      ? 'Estado: **vivo** — responde a `admin.status`.'
      : 'Estado: **caído** — usa «Engram: Arrancar daemon».',
  ]);
}

// PID: id del proceso (para taskkill si no responde).
function pid({ pid: p } = {}) {
  return md([
    '$(server-process) **PID del daemon**',
    p != null ? `Identificador del proceso \`engramd\`: **${esc(p)}**.` : 'Sin PID.',
    'Útil para terminarlo a mano (`taskkill /pid <n>` en Windows) si dejara de '
      + 'responder al apagado limpio. Dato de `admin.status.pid`.',
  ]);
}

// Uptime: tiempo desde el arranque.
function uptime({ uptimeMs } = {}) {
  return md([
    '$(watch) **Uptime del daemon**',
    uptimeMs != null ? `Lleva **${esc(fmtUptime(uptimeMs))}** en marcha.` : 'Sin dato.',
    'Tiempo transcurrido desde que arrancó el demonio. Dato de '
      + '`admin.status.uptime_ms` (milisegundos en marcha).',
  ]);
}

// Embedder: ficha completa (bloque A de admin.status.embedder).
function embedder(emb = {}) {
  const bloques = [
    '$(circuit-board) **Embebedor (embeddings locales)**',
    'Convierte texto en vectores para la búsqueda semántica (recall). Corre en **CPU** '
      + 'y se carga de forma **perezosa**: el modelo entra en RAM en el PRIMER embed '
      + '(remember/recall), no al arrancar el daemon.',
  ];
  const filas = [];
  if (emb.model) filas.push(`- Modelo: ${code(emb.model)}`);
  if (emb.quant) filas.push(`- Cuantización: ${code(emb.quant)} _(derivada del nombre del GGUF)_`);
  if (emb.dim != null) filas.push(`- Dimensiones del vector: **${esc(emb.dim)}**`);
  filas.push(`- Backend: ${code(emb.backend || 'qwen-gguf')}`);
  if (emb.runtime) filas.push(`- Runtime: ${code(emb.runtime)}`);
  filas.push(`- Device: ${code(emb.device || 'cpu')}`);
  filas.push(`- Estado: ${emb.loaded ? '**cargado** en RAM' : 'sin cargar (carga lazy pendiente)'}`);
  if (filas.length) bloques.push(filas.join('\n'));
  if (emb.gguf) {
    bloques.push(
      `**Fichero GGUF**\n`
      + `- Ruta:\n${code(emb.gguf)}\n`
      + `- Tamaño: **${esc(fmtBytes(emb.gguf_bytes))}**`
      + (emb.gguf_bytes == null ? ' _(aún no descargado; se baja en el primer arranque)_' : ''),
    );
  }
  bloques.push('_Ficha de `admin.status.embedder` — metadatos leídos de disco/env SIN cargar el modelo._');
  return md(bloques);
}

// HTTP: transporte REST opcional del panel local.
function http(h = {}) {
  return md([
    `${h.enabled ? '$(globe)' : '$(circle-slash)'} **HTTP (REST opcional)**`,
    'Transporte REST del panel local, atado a **loopback** (127.0.0.1). Es OPCIONAL y '
      + 'se arranca aparte del daemon.',
    h.enabled
      ? `Estado: **on** en el puerto \`${esc(h.port ?? '?')}\`.`
      : 'Estado: **off** — el acceso va solo por IPC (pipe/socket local). Quien quiera '
        + 'recall usa un cliente MCP.',
  ]);
}

// Sesiones: LA duda del usuario — sesiones lógicas activas en el daemon.
function sesiones({ n } = {}) {
  return md([
    '$(account) **Sesiones lógicas activas**',
    n != null ? `Ahora mismo: **${esc(n)}**.` : 'Sin dato.',
    'NO son usuarios: es el nº de **clientes conectados** al daemon, cada uno con su '
      + '`session_id` y estado propio. Un cliente = el servidor MCP de un IDE, los hooks '
      + 'de una ventana de Claude Code, esta extensión…',
    'Cada sesión guarda su **dedup del render escalonado** de recall (para no repetir '
      + 'Sparks ya servidos) y su **presupuesto anti-cascada**. Es estado **volátil por '
      + 'diseño**: se purga tras **24 h sin uso** y se pierde al reiniciar el daemon. '
      + 'Dato de `admin.status.sessions`.',
  ]);
}

// Hive: colmena federada opt-in.
function hive(h = {}, share = {}) {
  const conectado = !!h.connected;
  const recuento = share && share.total != null
    ? `Sparks **compartidos** (visibilidad ${code('team')}, visibles para tu empresa en la Colmena): `
      + `**${esc(share.team ?? 0)}** · privados (el resto): **${esc(share.private ?? 0)}**.`
    : (h.enabled ? (conectado ? 'Estado: conectado.' : 'Estado: habilitado, sin conexión.') : 'Estado: off.');
  return md([
    `${h.enabled ? (conectado ? '$(broadcast)' : '$(circle-outline)') : '$(circle-slash)'} **Hive (colmena federada)**`,
    'Compartición de Sparks entre nodos. Solo salen de este nodo si está en una Colmena, y '
      + 'entrar en una es **opt-in**. Conectado = hay enlace con el **broker**.',
    recuento,
    `Los Sparks **nacen compartidos** (${code('team')}): para que uno no salga hay que ocultarlo.`,
    'El intercambio es **P2P cifrado** con carnets firmados. Al buscar no viaja el texto de '
      + 'los Sparks.',
  ]);
}

// Hive · Compartidos.
function hiveCompartidos({ team } = {}) {
  return md([
    '$(broadcast) **Sparks compartidos con la Colmena**',
    team != null ? `Total: **${esc(team)}**.` : 'Sin dato.',
    `Sparks con visibilidad ${code('team')}, la que tienen al nacer: cualquiera de tu empresa en la `
      + 'Colmena puede consultarlos si este nodo está en ella. El intercambio es P2P cifrado y al '
      + 'buscar no viaja su texto.',
  ]);
}

// Hive · Privados.
function hivePrivados({ priv } = {}) {
  return md([
    '$(lock) **Sparks privados**',
    priv != null ? `Total: **${esc(priv)}**.` : 'Sin dato.',
    'Sparks ocultos a la Colmena: no salen de este nodo. Los Sparks nacen compartidos, así '
      + 'que para que uno no salga hay que ocultarlo.',
    'Ocultar uno no borra las copias que otros ya hayan recibido.',
  ]);
}

// Servicio del SO: arranque por-usuario del demonio (sin admin/root). Recibe el estado ya
// normalizado por el core (core/formas.js).
function servicio(svc = {}) {
  const log = svc.log || {};
  return md([
    '$(gear) **Servicio del SO**',
    'Registro del demonio como servicio **por-usuario**: clave **Run de HKCU** en Windows '
      + '(lo arranca al iniciar sesión), **LaunchAgent** en macOS y **systemd user** en '
      + 'Linux. Solo macOS y Linux lo **relanzan** si muere; en Windows no hay '
      + 'supervisión, lo vuelve a levantar el primer cliente que lo necesite.',
    `Estado: ${svc.instalado ? 'instalado' : 'no instalado'} · ${svc.activo ? 'activo' : 'parado'}.`,
    svc.detalle ? `Mecanismo: ${esc(svc.detalle)}` : '',
    log.existe ? `Log del demonio: ${esc(fmtBytes(log.bytes))}${log.rotado ? ' (rotado)' : ''}.` : '',
    'Es **opcional**: sin él, el daemon lo **auto-arranca** el primer cliente que lo '
      + 'necesita (MCP/hook/extensión). Instalarlo solo adelanta el arranque al **login**.',
    'Click derecho → **Instalar / Reiniciar / Desinstalar servicio del SO** (se ejecuta en '
      + 'la terminal integrada, a la vista). Dato de `engram servicio status --json`.',
  ]);
}

// Health checks (raíz): la checklist de la tool health del motor.
// `edad` (ya formateada por fmtEdad) explicita que esto es una FOTO, no una medición en
// vivo: el panel central re-mide al abrirlo y puede diferir de un árbol con la foto vieja
// (caso 28-07-2026). Decir cuándo se midió y cómo se refresca evita leer el desfase como
// contradicción entre dos superficies.
function healthRoot({ summary, fails, warns, edad } = {}) {
  return md([
    '$(pulse) **Health checks**',
    'Checklist de salud que devuelve la tool `health` del motor: cada check trae un '
      + 'estado (`ok`/`warn`/`fail`) y, si procede, una reparación disponible.',
    summary ? `Resumen: ${esc(summary)}.`
      : (fails ? `**${esc(fails)}** fallo(s), ${esc(warns || 0)} aviso(s).` : 'Todo ok.'),
    edad ? `$(history) Medido hace **${esc(edad)}** (foto). Se re-mide al recuperar el foco `
      + 'la ventana (como mucho cada 5 min) y con **Engram: Refrescar**.' : '',
    'Semáforo: $(pass) ok · $(warning) aviso · $(error) fallo. Un check reparable ofrece '
      + '«Reparar» en su menú contextual.',
  ]);
}

// Un check individual: su detail + (si tiene fix) cómo se repara.
function check(c = {}) {
  const bloques = [
    `**${esc(c.label || c.id || 'check')}** — estado \`${esc(c.status || '?')}\``,
  ];
  if (c.detail) bloques.push(esc(c.detail));
  if (c.fix) {
    bloques.push(`$(tools) **Reparación disponible:** ${esc(c.fix.label || c.fix.value || 'aplicar fix')}`);
    bloques.push('_Click derecho → «Reparar» para aplicarla._');
  }
  return md(bloques);
}

// Entorno (doctor): diagnóstico de `engram doctor --json`, ya normalizado por el core.
function entorno(d = {}) {
  const c = d.corpus || {};
  return md([
    '$(beaker) **Entorno técnico (doctor)**',
    'Diagnóstico de `engram doctor --json`: versión del motor, backend de embeddings, '
      + 'dispositivo de cómputo, GPU y cobertura del corpus (Sparks con embedding vigente).',
    d.version ? `Motor: ${code(d.version)}` : '',
    d.backend ? `Backend: ${code(d.backend)}` : '',
    d.dispositivo && d.dispositivo.efectivo ? `Dispositivo efectivo: ${code(d.dispositivo.efectivo)}` : '',
    c.coberturaPct != null ? `Cobertura del corpus: **${esc(c.coberturaPct)}%**` : '',
    '_Las claves esenciales se muestran arriba; el resto, bajo «Más detalles». Las '
      + 'recomendaciones aparecen con $(lightbulb)._',
  ]);
}

module.exports = {
  instalacion, daemon, pid, uptime, embedder, http, sesiones,
  hive, hiveCompartidos, hivePrivados, servicio, healthRoot, check, entorno,
};
