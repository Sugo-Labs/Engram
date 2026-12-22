/**
 * @sugo/engram-client-core — paquete de CONEXIÓN de la extensión de VS Code/Codium
 * con el motor SUGO Engram.
 * ─────────────────────────────────────────────────────────────────────────────
 *
 * PRINCIPIO ARQUITECTÓNICO INVIOLABLE: cero duplicación del contrato de la tubería. Este core NO
 * reimplementa el transporte (marco NDJSON, saludo mutuo, reintentos, auto-arranque) NI abre la BD
 * NI importa código de Node del producto: el contrato lo posee el cliente de Rust y el core lo usa
 * lanzando `<raíz>/bin/engram puente` como hijo persistente (ver `ejecutable.js` y, para el
 * protocolo de líneas, la cabecera de `motor/src/puente/mod.rs`). Si el contrato evoluciona, el
 * core lo hereda del ejecutable instalado, nunca de una copia rancia.
 *
 * La extensión se escribe contra la API CONGELADA que exporta este módulo (ver README). El
 * contrato solo se AMPLÍA, nunca se rompe.
 *
 * @module extension/core
 */

import { EventEmitter } from 'node:events';
import { existsSync, readFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { join, resolve, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';
import { randomUUID } from 'node:crypto';
import { ErrorDaemon, Puente, ejecutarOrden, ejecutarOrdenConProgreso, lanzarInteractivo, rutaEjecutable, rutaSemilla } from './ejecutable.js';
import { leerJson, normalizarComprobacion, normalizarDesenlace, normalizarDiario, normalizarExtension, normalizarDoctor, normalizarServicio } from './formas.js';

export { ErrorDaemon, lanzarInteractivo, rutaEjecutable, rutaSemilla };
// Dueño de «qué es una raíz válida»: la extensión lo pregunta, no lo repite (ver raizPlan.js).
export { esInstalacionValida };

/** Plazo de la consulta de la carpeta de instalación por defecto: solo imprime una línea, es instantánea. */
const PLAZO_RUTA_POR_DEFECTO_MS = 15000;

/**
 * Plazo de una actualización del motor: descarga, copia de la base y relevo del demonio. Es largo a
 * propósito: vencerlo MATA el proceso a mitad y deja el diario en una fase intermedia (el demonio se
 * negaría a abrir hasta recuperarlo), así que solo debe saltar ante un cuelgue real.
 */
const PLAZO_ACTUALIZAR_MS = 30 * 60 * 1000;

/**
 * Plazo de la descarga de la VSIX: unos MiB por la red. Vencerlo mata el proceso, pero a diferencia
 * de una actualización no deja nada a medias (escribe a un parcial con renombrado atómico).
 */
const PLAZO_DESCARGA_EXTENSION_MS = 10 * 60 * 1000;

/**
 * Pregunta a un ejecutable (la semilla de la VSIX) cuál es la carpeta de instalación que sugiere
 * para este sistema: `<semilla> instalar --ruta-por-defecto`. La tabla por sistema es de Rust
 * (`rutas::instalacion::carpeta_por_defecto`); la extensión no la recalcula. Es función suelta y no
 * método de {@link EngramCore} porque se usa ANTES de que exista instalación (no hay raíz, ni core).
 * Nunca rechaza.
 * @param {string} semilla Ruta del ejecutable semilla (de {@link rutaSemilla}).
 * @returns {Promise<?string>} La carpeta, o `null` si el ejecutable no la dio (sin directorio
 *          personal, ejecutable que no arranca o que no conoce la opción).
 */
export async function carpetaPorDefecto(semilla) {
    const { stdout, code } = await ejecutarOrden(semilla, ['instalar', '--ruta-por-defecto'], { timeoutMs: PLAZO_RUTA_POR_DEFECTO_MS });
    const linea = stdout.split('\n').map((l) => l.trim()).find(Boolean);
    return code === 0 && linea ? linea : null;
}

/** Plazo de la búsqueda de una instalación 4.x: lee unos pocos ficheros de configuración. */
const PLAZO_HALLAR_NODE_MS = 30000;

/**
 * Pregunta a un ejecutable (la semilla de la VSIX) si hay una instalación de Engram 4.x (Node) que
 * trasladar: `<semilla> relevo --hallar`. Solo LEE (no modifica nada). Qué es una 4.x lo decide
 * Rust; el core entrega su salida sin interpretarla. Función suelta, como
 * {@link carpetaPorDefecto}: se usa antes de que exista instalación. Nunca rechaza.
 * @param {string} semilla Ruta del ejecutable semilla (de {@link rutaSemilla}).
 * @returns {Promise<?string>} La salida estándar (una línea de JSON
 *          `{encontradas:[{raiz,version}], descartadas:[{raiz,motivo}]}`), o `null`
 *          si la orden no terminó bien (ejecutable que no la conoce, plazo, fallo de lanzamiento).
 */
export async function hallarInstalacionesNode(semilla) {
    const { stdout, code } = await ejecutarOrden(semilla, ['relevo', '--hallar'], { timeoutMs: PLAZO_HALLAR_NODE_MS });
    return code === 0 ? stdout : null;
}

/** Cola de stderr que acompaña a un desenlace sin informe: lo justo para explicar el fallo. */
const COLA_STDERR_INFORME = 4096;

/** Directorio de ESTE módulo (para la heurística «el core corre dentro del repo»). */
const CORE_DIR = dirname(fileURLToPath(import.meta.url));

/**
 * Error tipado de instalación: el core no encuentra un install de Engram usable.
 * `code` distingue las dos causas para que la UI elija el mensaje/acción:
 *   - `no_instalado`   : no se detectó ninguna instalación (ni hints, ni env, ni heurísticas).
 *   - `install_invalido`: se dio un `projectRoot` explícito pero no es un install válido.
 */
export class ErrorInstalacion extends Error {
    /**
     * @param {'no_instalado'|'install_invalido'} code
     * @param {string} message
     */
    constructor(code, message) {
        super(message);
        this.name = 'ErrorInstalacion';
        /** @type {'no_instalado'|'install_invalido'} */
        this.code = code;
    }
}

/**
 * ¿Es `root` una instalación de Engram usable? Criterio: existe el ejecutable
 * `<root>/bin/engram[.exe]`, que es lo único que la extensión lanza (no hay código de Node del
 * producto que importar).
 * @param {string} root Ruta candidata.
 * @returns {boolean}
 */
function esInstalacionValida(root) {
    if (typeof root !== 'string' || !root) return false;
    return existsSync(rutaEjecutable(root));
}

/**
 * Detecta la raíz de un install de Engram válido.
 *
 * Orden de búsqueda (el primero válido gana):
 *   1. `hints` (rutas candidatas que pasa el llamador, p. ej. la config de la extensión).
 *   2. `ENGRAM_HOME` (override explícito por entorno).
 *   3. Los hooks de `~/.claude/settings.json`: el instalador de Engram cablea ahí
 *      comandos con la RUTA ABSOLUTA del install (`…/bin/engram hook …`) — es la marca
 *      global más fiable cuando el core corre empaquetado en una VSIX, lejos del repo.
 *   4. Heurísticas locales: el propio repo si el core corre dentro de él
 *      (extension/core → raíz) y el `cwd` del proceso.
 *
 * Válido = existe `<root>/bin/engram[.exe]`.
 *
 * @param {string[]} [hints=[]] Rutas candidatas prioritarias.
 * @returns {Promise<?string>} La raíz válida encontrada, o `null` si no hay ninguna.
 */
export async function detectarInstalacion(hints = []) {
    const candidatas = [];
    for (const h of Array.isArray(hints) ? hints : []) {
        if (typeof h === 'string' && h) candidatas.push(resolve(h));
    }
    if (process.env.ENGRAM_HOME) candidatas.push(resolve(process.env.ENGRAM_HOME));
    candidatas.push(...candidatosDesdeClaudeSettings());
    // El core vive en `<raíz>/extension/core/`: subir dos niveles da la raíz del repo.
    candidatas.push(resolve(CORE_DIR, '..', '..'));
    candidatas.push(resolve(process.cwd()));

    for (const c of candidatas) {
        if (esInstalacionValida(c)) return c;
    }
    return null;
}

/**
 * Extrae raíces candidatas de install desde los hooks de `~/.claude/settings.json`.
 * El instalador de Engram registra ahí comandos del tipo
 * `node "C:\…\miura-recall\bin\hook-session-start.js"` o, para los hooks ya portados a Rust,
 * `"C:\…\miura-recall\bin\engram.exe" hook stop`: la carpeta dos niveles por encima del
 * ejecutable o del guion es la raíz del repo. Se parsea el JSON crudo con una regex (no la
 * estructura) para tolerar cualquier forma del árbol de hooks presente o futura.
 *
 * POR QUÉ NO USA el reconocedor del instalador: este paso existe para HALLAR la raíz del install y
 * ese reconocedor vive dentro de él; usarlo exigiría conocer ya lo que se busca. Aquí no se
 * reconoce una orden, se extrae una ruta, y la forma del sufijo (`bin/hook-*.js` de las órdenes
 * antiguas, `bin/engram[.exe] hook|statusline` de las del ejecutable) debe seguir la de
 * `motor/src/instalador/ordenes_propias.rs` (la prueba del core cubre ambas formas).
 * Best-effort: cualquier fallo (fichero ausente, JSON roto) devuelve [].
 * @param {string} [home] Perfil de usuario (default: el real; inyectable en tests).
 * @returns {string[]} Raíces candidatas (pueden no ser válidas; el llamador valida).
 */
export function candidatosDesdeClaudeSettings(home = homedir()) {
    try {
        const raw = readFileSync(join(home, '.claude', 'settings.json'), 'utf8');
        const rutas = new Set();
        // Captura la ruta que precede a `bin/hook-*.js` (forma vieja, con `node` delante) o a
        // `bin/engram[.exe] hook|statusline` (forma nueva). Separadores \ o /; las `\` llegan
        // escapadas como `\\` dentro del JSON crudo y la comilla de cierre de la ruta del ejecutable
        // como `\"`.
        const raiz = '([A-Za-z]:\\\\\\\\[^"]+?|/[^"]+?)';
        const patrones = [
            new RegExp('"[^"]*?node[^"]*?"?' + raiz + '[\\\\/]+bin[\\\\/]+hook-[\\w-]+\\.js', 'g'),
            new RegExp(raiz + '[\\\\/]+bin[\\\\/]+engram(?:\\.exe)?(?:\\\\"|")?\\s+(?:hook\\s|statusline)', 'g'),
        ];
        for (const re of patrones) {
            for (const m of raw.matchAll(re)) {
                // Des-escapa las barras del JSON crudo para obtener la ruta real.
                rutas.add(resolve(m[1].replaceAll('\\\\', '\\')));
            }
        }
        return [...rutas];
    } catch {
        return [];
    }
}

/**
 * Fachada de conexión con el daemon `engramd`. EventEmitter: emite `estado` en cada
 * refresco y `cambio` cuando el snapshot difiere del anterior. Una instancia = una
 * sesión lógica (su propio `session_id`) y UN proceso hijo `engram puente` compartido.
 *
 * @fires EngramCore#estado Snapshot en cada `refrescarEstado()`.
 * @fires EngramCore#cambio Snapshot cuando difiere del anterior (daemonVivo/version/hive/pid).
 */
export class EngramCore extends EventEmitter {
    /** @type {?string} */
    #projectRoot;
    /** @type {string|undefined} Override de la ruta de BD (aísla la instancia por corpus). */
    #dbPath;
    /** @type {Object<string,string>} Variables extra para el hijo (aislamiento en pruebas). */
    #envExtra;
    /** @type {number} Intervalo del polling. */
    #pollIntervalMs;
    /** @type {string} session_id propio de esta instancia (contrato §4.1). */
    #sessionId = randomUUID();

    /** @type {boolean} init() completado. */
    #instalado = false;
    /** @type {?string} Ruta del ejecutable `engram` de la instalación. */
    #ejecutable = null;
    /** @type {?Promise<void>} init en vuelo (idempotencia ante llamadas concurrentes). */
    #initEnVuelo = null;

    /** @type {?Puente} Hijo `engram puente` compartido por todas las llamadas. */
    #puente = null;

    /** @type {Object} Último snapshot de estado. */
    #estado = { instalado: false, daemonVivo: false, ts: Date.now() };

    /** @type {?NodeJS.Timeout} */
    #pollTimer = null;
    /** @type {boolean} Hay un refresco en vuelo (evita solapes del polling). */
    #refrescando = false;
    /** @type {boolean} cerrar() ya ejecutado. */
    #cerrado = false;

    /**
     * @param {Object} [opts]
     * @param {string} [opts.projectRoot] Raíz del install (si se omite, se detecta en init()).
     * @param {string} [opts.dbPath] Override de la ruta de BD (aísla endpoint+token por corpus).
     * @param {Object<string,string>} [opts.env] Variables de entorno extra para el ejecutable
     *        (aislamiento en pruebas); se aplican sobre el entorno del proceso.
     * @param {number} [opts.pollIntervalMs=15000] Intervalo del polling de estado.
     */
    constructor({ projectRoot, dbPath, env, pollIntervalMs = 15000 } = {}) {
        super();
        this.#projectRoot = projectRoot ? resolve(projectRoot) : null;
        this.#dbPath = dbPath;
        this.#envExtra = env && typeof env === 'object' ? env : {};
        this.#pollIntervalMs = pollIntervalMs;
    }

    /** @returns {boolean} true si init() completó con un install válido. */
    get instalado() { return this.#instalado; }

    /** @returns {?string} La raíz del install resuelta (o null antes de init). */
    get projectRoot() { return this.#projectRoot; }

    /**
     * Ruta del ejecutable `engram` de la instalación (para las terminales que la extensión muestra
     * al usuario: servicio, etc.). Es el único sitio que la calcula.
     * @returns {?string} La ruta, o null antes de init.
     */
    get ejecutable() { return this.#ejecutable; }

    /** @returns {Object} Último snapshot: { instalado, daemonVivo, status?, error?, ts }. */
    get estado() { return this.#estado; }

    /**
     * Resuelve `projectRoot` (detección si falta), comprueba que existe el ejecutable y deja el
     * core listo. Idempotente: llamadas repetidas (y concurrentes) no repiten el trabajo. No lanza
     * ningún proceso: el hijo `engram puente` se lanza en la primera llamada.
     *
     * @returns {Promise<void>}
     * @throws {ErrorInstalacion} `install_invalido` si el `projectRoot` dado no es válido;
     *         `no_instalado` si no se detecta ninguna instalación.
     */
    async init() {
        if (this.#instalado) return;
        if (this.#initEnVuelo) return this.#initEnVuelo;
        this.#initEnVuelo = this.#hacerInit();
        try {
            await this.#initEnVuelo;
        } finally {
            this.#initEnVuelo = null;
        }
    }

    /** Cuerpo real de init() (aislado para la guarda de concurrencia). @returns {Promise<void>} */
    async #hacerInit() {
        let root = this.#projectRoot;
        if (root) {
            // projectRoot EXPLÍCITO inválido → install_invalido (no se cae a heurísticas:
            // el llamador dijo dónde está, y no está).
            if (!esInstalacionValida(root)) {
                throw new ErrorInstalacion('install_invalido', `no es un install de Engram válido: ${root} (falta ${rutaEjecutable(root)})`);
            }
        } else {
            root = await detectarInstalacion();
            if (!root) {
                throw new ErrorInstalacion('no_instalado', 'no se detectó ninguna instalación de SUGO Engram (ni hints, ni ENGRAM_HOME, ni heurísticas)');
            }
        }

        this.#projectRoot = root;
        this.#ejecutable = rutaEjecutable(root);
        this.#puente = new Puente({ ejecutable: this.#ejecutable, cwd: root, env: this.#entorno() });
        this.#instalado = true;
        this.#estado = { instalado: true, daemonVivo: false, ts: Date.now() };
    }

    /**
     * Entorno del ejecutable: el del proceso, las variables extra del llamador y, si hay `dbPath`,
     * `MCP_MEMORY_DB` (de la ruta de la BD salen el extremo y el token del demonio, así que fijarla
     * aísla la instancia por corpus). Único sitio que lo compone: lo usan el puente y las órdenes
     * de una sola vez.
     * @returns {Object<string,string>}
     */
    #entorno() {
        const env = { ...process.env, ...this.#envExtra };
        if (this.#dbPath) env.MCP_MEMORY_DB = this.#dbPath;
        return env;
    }

    /**
     * Consulta `admin.status` SIN auto-arranque. Un daemon caído NO es un error: se refleja como
     * `{ daemonVivo:false }`. Emite `estado` SIEMPRE y `cambio` si el snapshot difiere del anterior.
     * @returns {Promise<Object>} El snapshot resultante.
     */
    async refrescarEstado() {
        await this.init();
        let snap;
        try {
            // arrancar:false — status informa, no arranca (contrato §6.1): el sondeo de fondo no
            // debe resucitar un daemon que el usuario paró.
            const status = await this.#puente.llamar('admin.status', {}, { arrancar: false });
            snap = { instalado: true, daemonVivo: true, status, ts: Date.now() };
        } catch {
            // Cualquier fallo (sin daemon, saludo, puente caído) = daemon no vivo: no es error del core.
            snap = { instalado: true, daemonVivo: false, ts: Date.now() };
        }
        const prev = this.#estado;
        this.#estado = snap;
        this.emit('estado', snap);
        if (this.#difiere(prev, snap)) this.emit('cambio', snap);
        return snap;
    }

    /**
     * Compara dos snapshots de forma SUPERFICIAL en los campos que la UI considera un
     * «cambio» real: vivo/caído, versión, conexión a la Colmena y pid del daemon.
     * @param {?Object} a Snapshot anterior.
     * @param {Object} b Snapshot nuevo.
     * @returns {boolean}
     */
    #difiere(a, b) {
        if (!a) return true;
        if (a.daemonVivo !== b.daemonVivo) return true;
        const sa = a.status || {};
        const sb = b.status || {};
        if (sa.version !== sb.version) return true;
        if (sa.pid !== sb.pid) return true;
        if ((sa.hive?.connected) !== (sb.hive?.connected)) return true;
        return false;
    }

    /**
     * Arranca el polling periódico de `refrescarEstado`. El timer va `unref`'d (no ata
     * el proceso) y sin SOLAPES: si un refresco sigue en vuelo cuando toca el siguiente,
     * se salta ese tick. Idempotente (un solo timer).
     */
    iniciarPolling() {
        if (this.#pollTimer) return;
        this.#pollTimer = setInterval(() => {
            if (this.#refrescando) return; // sin solapes: refresco anterior aún en vuelo.
            this.#refrescando = true;
            this.refrescarEstado()
                .catch(() => { /* el polling nunca propaga: el snapshot ya refleja el fallo */ })
                .finally(() => { this.#refrescando = false; });
        }, this.#pollIntervalMs);
        this.#pollTimer.unref?.();
    }

    /** Detiene el polling periódico. Idempotente. */
    pararPolling() {
        if (this.#pollTimer) {
            clearInterval(this.#pollTimer);
            this.#pollTimer = null;
        }
    }

    /**
     * Arranque EXPLÍCITO del daemon (`admin.ping` con auto-arranque, contrato §6.2). Comparte la
     * conexión persistente de `tool()`/`admin()`: con ella viva no hace nada más que el ping.
     * @returns {Promise<boolean>} true si hay un daemon vivo tras la llamada.
     */
    async ensureDaemon() {
        await this.init();
        try {
            await this.#puente.llamar('admin.ping', {}, { arrancar: true });
            return true;
        } catch {
            return false; // solo falla si el daemon no respondió ni arrancó (o el puente cayó).
        }
    }

    /**
     * Apagado limpio del daemon (`admin.shutdown`, contrato §4.3), SIN auto-arranque: apagar un
     * daemon caído no debe levantarlo para luego apagarlo.
     * @returns {Promise<boolean>} true si el daemon confirmó el apagado.
     */
    async stopDaemon() {
        await this.init();
        try {
            const r = await this.#puente.llamar('admin.shutdown', {}, { arrancar: false });
            return r?.ok === true;
        } catch {
            return false; // sin daemon que apagar (o cerró antes de responder).
        }
    }

    /**
     * Llama un método `admin.*` CRUDO (con auto-arranque). Acepta el nombre con o sin el prefijo
     * `admin.`.
     * @param {string} metodo p. ej. 'status', 'snapshot', 'admin.version'.
     * @param {Object} [params={}]
     * @returns {Promise<*>} El `result` del daemon.
     * @throws {ErrorDaemon} Con el código de la tubería (`sin_daemon`, `forbidden`...).
     */
    async admin(metodo, params = {}) {
        await this.init();
        const full = metodo.startsWith('admin.') ? metodo : `admin.${metodo}`;
        return this.#puente.llamar(full, params, { arrancar: true });
    }

    /**
     * Invoca una tool MCP (`tool.call`) con el `session_id` propio de esta instancia.
     * @param {string} name Nombre de la tool (recall, remember, stats, …).
     * @param {Object} [args={}] Argumentos de la tool.
     * @param {Object} [opts]
     * @param {number} [opts.timeoutMs] Timeout de la llamada (default del contrato).
     * @returns {Promise<{isError: boolean, text: string, data: ?Object}>} `text` =
     *          concatenación de `content[].text`; `data` = `JSON.parse(text)` si parsea, si no null.
     */
    async tool(name, args = {}, { timeoutMs } = {}) {
        await this.init();
        const result = await this.#puente.llamar(
            'tool.call',
            { name, args, session_id: this.#sessionId },
            { arrancar: true, timeoutMs },
        );
        const text = (result?.content ?? [])
            .filter((c) => c && c.type === 'text' && typeof c.text === 'string')
            .map((c) => c.text)
            .join('');
        let data = null;
        try { data = JSON.parse(text); } catch { /* no era JSON: data queda null */ }
        return { isError: result?.isError === true, text, data };
    }

    /**
     * Snapshot ESTRUCTURADO del corpus para la UI (via `admin.snapshot` server-side).
     * @param {Object} [opts]
     * @param {number} [opts.recentLimit] Cuántos Sparks recientes traer.
     * @param {?string} [opts.projectScope] Scope para filtrar pendientes/handoff.
     * @returns {Promise<{stats: Object, topics: Array, sparksRecientes: Array, pendientes: Array, handoff: ?Object}>}
     */
    async snapshot({ recentLimit, projectScope } = {}) {
        const params = {};
        if (Number.isInteger(recentLimit)) params.recent_limit = recentLimit;
        if (typeof projectScope === 'string') params.project_scope = projectScope;
        return this.admin('snapshot', params);
    }

    /**
     * Lista PAGINADA de Sparks (via `admin.list` server-side), opcionalmente filtrada
     * por topic. Alimenta la carga PEREZOSA del árbol de Sparks: al expandir un topic la
     * extensión pide SUS Sparks aquí (los pocos `sparksRecientes` del snapshot no bastan).
     * @param {Object} [opts]
     * @param {string} [opts.topic] Filtra por topic exacto ('(sin topic)' = topic vacío).
     * @param {number} [opts.limit] Máximo de filas (default del daemon: 50).
     * @param {number} [opts.offset] Desplazamiento para paginar.
     * @returns {Promise<Array<Object>>} Filas de Spark (stub: id, trigger, topic, visibility, …).
     */
    async listar({ topic, limit, offset, visibility } = {}) {
        const params = {};
        if (typeof topic === 'string') params.topic = topic;
        if (Number.isInteger(limit)) params.limit = limit;
        if (Number.isInteger(offset)) params.offset = offset;
        // Navegar lo compartido con la colmena ('team') sin pasar por recall.
        if (visibility === 'team' || visibility === 'private') params.visibility = visibility;
        const r = await this.admin('list', params);
        return Array.isArray(r?.sparks) ? r.sparks : [];
    }

    /**
     * Comparte ('team') o retira ('private') Sparks de la Colmena (via `admin.share`).
     * @param {number[]} ids IDs de Sparks a marcar.
     * @param {'team'|'private'} visibility Destino de la visibilidad.
     * @returns {Promise<number>} Filas realmente actualizadas (`changed`).
     */
    async share(ids, visibility) {
        const r = await this.admin('share', { ids, visibility });
        return Number(r?.changed ?? 0);
    }

    /**
     * Historial de entregas federadas de un Spark (via `admin.serves`): a quién y cuándo lo
     * sirvió este nodo a la Colmena. Alimenta la sección «Consultas» del detalle del Spark.
     * @param {number} sparkId ID del Spark.
     * @returns {Promise<Array<{ask_id: ?string, to_owner: ?string, to_peer: ?string, served_at: number}>>}
     */
    async serves(sparkId) {
        const r = await this.admin('serves', { spark_id: sparkId });
        return Array.isArray(r?.serves) ? r.serves : [];
    }

    /**
     * Ejecuta `engram doctor --json` en el install y devuelve su diagnóstico normalizado.
     * @returns {Promise<Object>} El diagnóstico (forma de `normalizarDoctor`, en formas.js).
     * @throws {Error} Si el ejecutable no pudo lanzarse o su salida no es JSON.
     */
    async doctor() {
        await this.init();
        const { stdout } = await ejecutarOrden(this.#ejecutable, ['doctor', '--json'], { cwd: this.#projectRoot, env: this.#entorno() });
        return normalizarDoctor(JSON.parse(stdout));
    }

    /**
     * Estado del servicio del SO vía `engram servicio status --json`, normalizado.
     * @returns {Promise<Object>} Estado (forma de `normalizarServicio`, en formas.js).
     * @throws {Error} Si la salida no es JSON (el ejecutable siempre lo imprime con `--json`).
     */
    async serviceStatus() {
        await this.init();
        const { stdout } = await ejecutarOrden(this.#ejecutable, ['servicio', 'status', '--json'], { cwd: this.#projectRoot, env: this.#entorno() });
        return normalizarServicio(JSON.parse(stdout));
    }

    /**
     * Dirección que abre el panel local UNA vez, vía `engram panel --json`:
     * `http://127.0.0.1:<puerto>/#vale=<vale>`. Hay que pedir una nueva por cada apertura: el vale se
     * gasta al cargar y caduca a los dos minutos. PORQUÉ el ejecutable y no componerla aquí: el vale lo
     * emite el demonio y la forma de la dirección tiene un solo dueño en el motor. No debe ir a un
     * registro.
     *
     * Las carpetas de trabajo se las damos al ejecutable (`--carpeta`, una por ruta, sin codificar) y
     * es ÉL quien las pone en el fragmento: la forma de la dirección (orden, codificación con %) tiene
     * un solo dueño en el motor y aquí no se recompone. Sin ellas el ejecutable usaría NUESTRO
     * directorio de trabajo (la raíz de la instalación), que no es el proyecto que el usuario tiene abierto.
     * Compatibilidad con motores anteriores: uno que no conoce `--carpeta` rechaza la orden entera
     * (código de uso y «opción desconocida «--carpeta»» por stderr) y, sin remedio, una extensión
     * nueva instalada sobre él no podría abrir el panel. Solo en ESE fallo concreto se repite la
     * petición sin carpetas (los proyectos salen apagados, que era el comportamiento anterior). Un
     * demonio caído u otro error NO reintenta: duplicaría la espera de arranque y taparía la causa.
     * La detección es por el texto del rechazo porque el motor no expone sus capacidades por
     * otra vía que esta orden usase ya.
     * @param {string[]} [carpetas=[]] Rutas absolutas de las carpetas abiertas en el editor.
     * @returns {Promise<string>} La URL con el vale (y las carpetas) en el fragmento.
     * @throws {Error} Si el demonio no sirve el panel o la salida no trae la URL (con lo que dijo
     *         el ejecutable por stderr).
     */
    async urlPanel(carpetas = []) {
        await this.init();
        const pedir = (rutas) => ejecutarOrden(this.#ejecutable, ['panel', '--json', ...rutas.flatMap((c) => ['--carpeta', c])], { cwd: this.#projectRoot, env: this.#entorno() });
        let resultado = await pedir(carpetas);
        const rechazaCarpeta = (r) => r.code !== 0 && /--carpeta/.test(r.stderr || '') && /desconocid|unknown/i.test(r.stderr || '');
        if (carpetas.length > 0 && rechazaCarpeta(resultado)) resultado = await pedir([]);
        const { stdout, stderr, code } = resultado;
        let url = null;
        try { url = JSON.parse(stdout).url; } catch { /* salida no JSON: se informa abajo */ }
        if (code !== 0 || typeof url !== 'string' || !url) {
            throw new Error((stderr || '').trim() || 'engram panel no devolvió la URL del panel');
        }
        return url;
    }

    /**
     * Lanza una orden del ejecutable de la instalación para que la VEA el usuario (terminal propia de
     * la extensión): salida en flujo y entrada abierta. Mismo entorno y carpeta que el resto de
     * órdenes de la instalación, que es lo que la distingue de {@link lanzarInteractivo} suelto (la
     * semilla de la VSIX, que aún no tiene instalación).
     * @param {string[]} args Argumentos de la orden.
     * @param {Object} opts
     * @param {(texto: string) => void} opts.onSalida Cada trozo de salida según llega.
     * @param {string} [opts.ejecutable] Otro ejecutable de la misma instalación (la orden de
     *        recuperación de una actualización cortada puede venir de `engram-anterior-*`); por
     *        defecto el vigente.
     * @returns {{escribir: Function, matar: Function, fin: Promise<{codigo: ?number, error: ?string}>}}
     */
    lanzarInteractivo(args, { onSalida, ejecutable }) {
        return lanzarInteractivo(ejecutable || this.#ejecutable, args, { cwd: this.#projectRoot, env: this.#entorno(), onSalida });
    }

    /**
     * Pregunta al EJECUTABLE si hay una versión nueva del motor (`engram actualizar --comprobar
     * --json`). La comprobación (red, caché, comparación, interruptor del usuario) es del
     * ejecutable; la extensión solo dispara y pinta. Nunca rechaza: una salida que no es JSON
     * (ejecutable viejo, código de uso 4, plazo vencido) sale como `no_se_pudo` con lo que
     * dijo el proceso, para que el llamador lo muestre sin tratarlo como un error propio.
     * @returns {Promise<Object>} Veredicto (forma de `normalizarComprobacion`, en formas.js).
     */
    async comprobarMotor() {
        await this.init();
        const { stdout, stderr } = await ejecutarOrden(
            this.#ejecutable, ['actualizar', '--comprobar', '--json'],
            // Plazo propio: la consulta de red del ejecutable tiene el suyo; este solo evita colgarse.
            { cwd: this.#projectRoot, env: this.#entorno(), timeoutMs: 40000 },
        );
        const crudo = leerJson(stdout);
        if (crudo) return normalizarComprobacion(crudo);
        return normalizarComprobacion({ estado: 'no_se_pudo', motivo: (stderr || stdout).trim() || 'el ejecutable no contestó' });
    }

    /**
     * Actualiza el motor con `engram actualizar --si --json` SIN terminal: la extensión necesita el
     * desenlace estructurado (la orden de recuperación, `proto_cambia`, los avisos), que una terminal
     * no devuelve. `--si` porque la extensión ya pide su propio modal (la pregunta del ejecutable solo
     * se hace con terminal). El orden de la actualización, la parada del demonio y la vuelta atrás son
     * del flujo de Rust; aquí solo se lanza y se da forma a lo que cuenta.
     *
     * Con `recuperar` lanza `actualizar --recuperar --si --json`: es la misma orden y el mismo
     * desenlace (`recuperada` o `manual`), que Rust documenta como la salida de una actualización
     * cortada a medias; un solo camino de lanzamiento para ambas.
     *
     * Nunca rechaza: sin JSON legible sale `sin_informe` (con el código y la cola de stderr) y un
     * desenlace que no se entiende sale `desconocido`, jamás como éxito (ver `normalizarDesenlace`).
     * El llamador debe cerrar su puente ANTES (en Windows mantiene abierto el ejecutable que el flujo
     * aparta) y reabrirlo DESPUÉS; esto no lo hace porque el puente es de quien lo posee.
     * @param {Object} [opts]
     * @param {(linea: string) => void} [opts.onLinea] Recibe cada hito de progreso (`· <hito>`), según llega.
     * @param {boolean} [opts.recuperar=false] Recuperar una actualización interrumpida en vez de actualizar.
     * @returns {Promise<Object>} Desenlace (forma de `normalizarDesenlace`, en formas.js).
     */
    async actualizarMotor({ onLinea, recuperar = false } = {}) {
        await this.init();
        const args = recuperar ? ['actualizar', '--recuperar', '--si', '--json'] : ['actualizar', '--si', '--json'];
        const { stdout, stderr, code } = await ejecutarOrdenConProgreso(
            this.#ejecutable, args,
            { cwd: this.#projectRoot, env: this.#entorno(), timeoutMs: PLAZO_ACTUALIZAR_MS, onLinea },
        );
        return normalizarDesenlace(leerJson(stdout), { codigo: code, cola: stderr.slice(-COLA_STDERR_INFORME) });
    }

    /**
     * Baja la VSIX de la release con `engram actualizar --extension --json`. Quien consulta el
     * manifiesto firmado, elige el activo de ESTA plataforma, lo baja y verifica su huella y longitud
     * es Rust; la extensión solo recibe la ruta ya verificada (ni comprueba ni calcula huellas).
     * Sin `version`, Rust baja la del propio ejecutable, que es lo que mantiene extensión y motor en
     * la misma versión aunque ya haya una release más nueva. Sin `destino`, la carpeta de descargas de
     * la instalación. El llamador debe borrar el fichero tras instalarlo.
     *
     * Nunca rechaza (ver `normalizarExtension`): sin JSON legible sale `sin_informe` y un estado o un
     * código que no se entiende sale `desconocido`, jamás como `descargada`.
     * @param {Object} [opts]
     * @param {string} [opts.version] Versión `X.Y.Z` pedida (`--version`).
     * @param {string} [opts.destino] Carpeta de descarga (`--destino`).
     * @returns {Promise<Object>} Resultado (forma de `normalizarExtension`, en formas.js).
     */
    async descargarExtension({ version, destino } = {}) {
        await this.init();
        const args = ['actualizar', '--extension', '--json'];
        if (version) args.push('--version', version);
        if (destino) args.push('--destino', destino);
        const { stdout, stderr, code } = await ejecutarOrden(
            this.#ejecutable, args,
            { cwd: this.#projectRoot, env: this.#entorno(), timeoutMs: PLAZO_DESCARGA_EXTENSION_MS },
        );
        return normalizarExtension(leerJson(stdout), { codigo: code, cola: stderr.slice(-COLA_STDERR_INFORME) });
    }

    /**
     * ¿Puede el demonio abrir la base ahora? (`engram actualizar --diario --json`.) Una actualización
     * cortada a medias (luz, ventana cerrada) deja el diario en una fase en la que el demonio se niega
     * a abrir; desde fuera solo se le ve «caído». La regla es del diario de Rust, que además redacta
     * el aviso (con la orden de recuperación): aquí solo se pregunta. Nunca rechaza: si no hay
     * respuesta legible, `abre` es `null` («no se supo»), que no es lo mismo que «abre».
     * @returns {Promise<Object>} Estado (forma de `normalizarDiario`, en formas.js).
     */
    async estadoDiario() {
        await this.init();
        const { stdout, stderr, code } = await ejecutarOrden(
            this.#ejecutable, ['actualizar', '--diario', '--json'],
            { cwd: this.#projectRoot, env: this.#entorno(), timeoutMs: 15000 },
        );
        const crudo = leerJson(stdout);
        return normalizarDiario(crudo, (stderr || stdout).trim() || `el ejecutable terminó con código ${code}`);
    }

    /**
     * Para el polling y cierra el puente. Idempotente.
     * @returns {Promise<void>}
     */
    async cerrar() {
        if (this.#cerrado) return;
        this.#cerrado = true;
        this.pararPolling();
        this.#puente?.cerrar();
    }
}
