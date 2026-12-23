/**
 * Lanzamiento del ejecutable `engram`: el ÚNICO sitio de la extensión que sabe cómo se arranca.
 * ─────────────────────────────────────────────────────────────────────────────
 *
 * El contrato de la tubería del demonio (nombre del extremo, saludo HMAC, marco, arranque
 * automático, reintentos) lo posee el cliente de Rust. La extensión sigue siendo JavaScript porque
 * VS Code lo exige, pero NO reimplementa ese contrato: lanza `engram puente` como proceso hijo
 * persistente y le habla por líneas JSON. El protocolo de líneas está documentado en UN sitio, la
 * cabecera de `motor/src/puente/mod.rs` (`engram_motor::puente`); aquí solo se usan sus campos.
 *
 * Dos usos, un solo dueño del «cómo se lanza»:
 *   - {@link Puente}: el hijo persistente para las llamadas al demonio.
 *   - {@link ejecutarOrden}: una orden de consola de una sola vez (`doctor --json`,
 *     `servicio status --json`).
 *   - {@link ejecutarOrdenConProgreso}: lo mismo, entregando el progreso (stderr) línea a línea
 *     (`actualizar --si --json`).
 *   - {@link lanzarInteractivo}: una orden que ve el usuario (salida en flujo y entrada abierta),
 *     para la terminal propia de la extensión.
 *
 * Es también el ÚNICO módulo de la extensión que importa `child_process`: lo demás (VS Code) lanza
 * por el núcleo o por una terminal propia de la ventana.
 *
 * @module extension/core/ejecutable
 */

import { spawn } from 'node:child_process';
import { join } from 'node:path';

/** Tope de la cola de stderr que se conserva para explicar una caída del puente. */
const COLA_STDERR = 4096;

/**
 * Margen que se suma al `tiempo_ms` pedido para el plazo de seguridad de este lado: el límite lo
 * aplica el puente (y contesta `timeout`); este plazo solo evita colgarse si el propio puente se
 * atasca sin contestar.
 */
const MARGEN_MS = 5000;

/** Plazo de seguridad de una llamada sin `tiempo_ms`: 60 s del contrato más el arranque (3 s) y margen. */
const PLAZO_POR_DEFECTO_MS = 70000;

/** Espera máxima a que el puente salga solo tras cerrarle la entrada, antes de matarlo. */
const ESPERA_CIERRE_MS = 3000;

/** Códigos de una llamada que no llegó a tener respuesta del demonio. */
const SIN_RESPUESTA = new Set([
    'sin_daemon', 'base_ocupada', 'sin_conexion', 'conexion_caida', 'timeout',
    'puente_caido', 'puente_cerrado', 'puente_timeout',
]);

/**
 * Error de una llamada al demonio a través del puente. `code` es el código estable de la tubería
 * (`sin_daemon`, `timeout`, `unknown_tool`, `internal`...) o uno del propio puente:
 *   - `puente_caido`  : el proceso del puente murió con la llamada en vuelo o no pudo lanzarse.
 *   - `puente_cerrado`: se llamó tras `cerrar()`.
 *   - `puente_timeout`: el puente no contestó dentro del plazo de seguridad.
 */
export class ErrorDaemon extends Error {
    /**
     * @param {string} code Código estable.
     * @param {string} message Mensaje humano.
     */
    constructor(code, message) {
        super(message);
        this.name = 'ErrorDaemon';
        /** @type {string} */
        this.code = code;
    }

    /** ¿Se quedó la llamada sin respuesta del demonio? Con cualquier otro código, contestó. */
    get sinRespuesta() {
        return SIN_RESPUESTA.has(this.code);
    }
}

/**
 * Nombre del ejecutable según la plataforma.
 * @returns {string}
 */
function nombreEjecutable() {
    return process.platform === 'win32' ? 'engram.exe' : 'engram';
}

/**
 * Ruta del ejecutable de una instalación: `<raíz>/bin/engram[.exe]`. Es también el marcador de
 * «instalación válida» (existe el fichero).
 * @param {string} raiz Raíz de la instalación.
 * @returns {string}
 */
export function rutaEjecutable(raiz) {
    return join(raiz, 'bin', nombreEjecutable());
}

/**
 * Ruta del ejecutable SEMILLA: el motor que viaja dentro de la VSIX en `<extensión>/motor/engram[.exe]`.
 * Solo sirve para la primera instalación (`instalar --en`, que lo copia a `<raíz>/bin/`): no se
 * ejecuta de forma permanente porque la carpeta de la extensión cambia de nombre en cada versión y
 * los hooks, el MCP y el servicio del SO necesitan una ruta estable. No comprueba que exista: quien
 * la pide (la primera instalación) decide qué decir si falta.
 * @param {string} raizExtension Carpeta de la extensión (`context.extensionPath`).
 * @returns {string}
 */
export function rutaSemilla(raizExtension) {
    return join(raizExtension, 'motor', nombreEjecutable());
}

/**
 * Proceso hijo `engram puente` persistente, con las peticiones casadas por `id`.
 *
 * Se lanza en la primera llamada (`#asegurar` es síncrono, así que no puede haber dos aperturas en
 * vuelo) y se relanza en la siguiente si murió: la caída rechaza lo que había en vuelo, no deja la
 * instancia inservible. No interpreta métodos: es transporte.
 */
export class Puente {
    /** @type {string} */
    #ejecutable;
    /** @type {string} */
    #cwd;
    /** @type {Object<string,string>} */
    #env;
    /** @type {?import('node:child_process').ChildProcess} */
    #proc = null;
    /** @type {Map<number, {resolve: Function, reject: Function, timer: NodeJS.Timeout}>} */
    #pendientes = new Map();
    /** @type {number} Siguiente `id` de petición (un contador por instancia basta: el hijo es nuestro). */
    #siguiente = 1;
    /** @type {string} Texto de stdout aún sin completar una línea. */
    #buf = '';
    /** @type {string} Cola de stderr del hijo actual. */
    #cola = '';
    /** @type {boolean} */
    #cerrado = false;
    /** @type {number} */
    #margenMs;

    /**
     * @param {Object} opts
     * @param {string} opts.ejecutable Ruta del ejecutable `engram`.
     * @param {string} opts.cwd Directorio de trabajo del hijo (la raíz de la instalación).
     * @param {Object<string,string>} opts.env Entorno completo del hijo.
     * @param {number} [opts.margenMs=5000] Margen del plazo de seguridad sobre el `timeoutMs` de
     *        cada llamada (inyectable para probar el plazo sin esperar segundos).
     */
    constructor({ ejecutable, cwd, env, margenMs = MARGEN_MS }) {
        this.#ejecutable = ejecutable;
        this.#cwd = cwd;
        this.#env = env;
        this.#margenMs = margenMs;
    }

    /**
     * Una llamada al demonio.
     * @param {string} metodo Método del contrato del demonio (`admin.status`, `tool.call`...).
     * @param {Object} [params={}] Parámetros, tal cual.
     * @param {Object} [opts]
     * @param {boolean} [opts.arrancar=false] Si la llamada puede lanzar el demonio caído.
     * @param {number} [opts.timeoutMs] Tiempo máximo de la llamada (sin él, el del contrato).
     * @returns {Promise<*>} El `resultado` del demonio.
     * @throws {ErrorDaemon} Con el código de la tubería, o `puente_*` si falla el propio puente.
     */
    llamar(metodo, params = {}, { arrancar = false, timeoutMs } = {}) {
        if (this.#cerrado) {
            return Promise.reject(new ErrorDaemon('puente_cerrado', 'el puente ya está cerrado'));
        }
        const proc = this.#asegurar();
        const id = this.#siguiente++;
        const peticion = { id, metodo, params, arrancar };
        if (Number.isInteger(timeoutMs) && timeoutMs > 0) peticion.tiempo_ms = timeoutMs;
        return new Promise((resolve, reject) => {
            const plazo = peticion.tiempo_ms ? peticion.tiempo_ms + this.#margenMs : PLAZO_POR_DEFECTO_MS;
            const timer = setTimeout(() => {
                this.#pendientes.delete(id);
                reject(new ErrorDaemon('puente_timeout', `el puente no contestó a ${metodo} en ${plazo} ms`));
            }, plazo);
            timer.unref?.();
            this.#pendientes.set(id, { resolve, reject, timer });
            // Un fallo de escritura (el hijo ya murió) lo trata el evento `error` de stdin.
            proc.stdin.write(JSON.stringify(peticion) + '\n');
        });
    }

    /**
     * Cierra el puente: rechaza lo pendiente, cierra su entrada (salida limpia del hijo) y lo mata
     * si no sale solo en {@link ESPERA_CIERRE_MS}. Idempotente.
     */
    cerrar() {
        if (this.#cerrado) return;
        this.#cerrado = true;
        const proc = this.#proc;
        this.#rechazarTodo(new ErrorDaemon('puente_cerrado', 'el puente se cerró con la llamada en vuelo'));
        if (!proc) return;
        try { proc.stdin.end(); } catch { /* ya cerrada */ }
        const matar = setTimeout(() => { try { proc.kill(); } catch { /* ya salió */ } }, ESPERA_CIERRE_MS);
        matar.unref?.();
        proc.once('close', () => clearTimeout(matar));
    }

    /**
     * Devuelve el hijo vivo, lanzándolo si no lo hay.
     * @returns {import('node:child_process').ChildProcess}
     */
    #asegurar() {
        if (this.#proc) return this.#proc;
        const proc = spawn(this.#ejecutable, ['puente'], {
            cwd: this.#cwd,
            env: this.#env,
            windowsHide: true,
            stdio: ['pipe', 'pipe', 'pipe'],
        });
        this.#proc = proc;
        this.#buf = '';
        this.#cola = '';
        proc.stdout.setEncoding('utf8');
        proc.stderr.setEncoding('utf8');
        proc.stdout.on('data', (d) => this.#alRecibir(d));
        proc.stderr.on('data', (d) => { this.#cola = (this.#cola + d).slice(-COLA_STDERR); });
        // Escribir en un hijo muerto emite `error` en stdin: sin este oyente tumbaría el proceso de la extensión.
        proc.stdin.on('error', () => { /* la caída la trata `close`/`error` del hijo */ });
        proc.on('error', (e) => this.#alCaer(proc, `no se pudo lanzar ${this.#ejecutable}: ${e.message}`));
        proc.on('close', (codigo) => this.#alCaer(proc, `el puente terminó (código ${codigo})`));
        return proc;
    }

    /**
     * Trocea stdout en líneas y entrega cada respuesta a su petición.
     * @param {string} datos Texto recibido.
     */
    #alRecibir(datos) {
        this.#buf += datos;
        let i;
        while ((i = this.#buf.indexOf('\n')) >= 0) {
            const linea = this.#buf.slice(0, i);
            this.#buf = this.#buf.slice(i + 1);
            if (!linea.trim()) continue;
            let msg;
            try { msg = JSON.parse(linea); } catch { continue; /* stdout es protocolo puro: una línea ilegible no casa con nada */ }
            const pend = this.#pendientes.get(msg && msg.id);
            if (!pend) continue; // respuesta a una petición ya vencida, o rechazo con id null.
            this.#pendientes.delete(msg.id);
            clearTimeout(pend.timer);
            if (msg.error) pend.reject(new ErrorDaemon(String(msg.error.codigo), String(msg.error.mensaje)));
            else pend.resolve(msg.resultado);
        }
    }

    /**
     * El hijo `proc` murió: rechaza lo pendiente y lo olvida para que la próxima llamada lo relance.
     * Se ignora si `proc` ya no es el actual (un `error` y un `close` del mismo hijo llegan los dos).
     * @param {import('node:child_process').ChildProcess} proc Hijo que murió.
     * @param {string} motivo Texto humano.
     */
    #alCaer(proc, motivo) {
        if (this.#proc !== proc) return;
        this.#proc = null;
        const cola = this.#cola.trim();
        this.#rechazarTodo(new ErrorDaemon('puente_caido', cola ? `${motivo}: ${cola}` : motivo));
    }

    /**
     * Rechaza todas las peticiones pendientes con el mismo error.
     * @param {ErrorDaemon} error
     */
    #rechazarTodo(error) {
        for (const p of this.#pendientes.values()) {
            clearTimeout(p.timer);
            p.reject(error);
        }
        this.#pendientes.clear();
    }
}

/**
 * Ejecuta UNA orden del ejecutable y captura su salida (`doctor --json`, `servicio status --json`).
 * Nunca rechaza: un fallo de lanzamiento o un plazo vencido salen en `stderr` y `code: null`, para
 * que el llamador decida (el estado del servicio, por ejemplo, degrada a `{ raw }`).
 * @param {string} ejecutable Ruta del ejecutable `engram`.
 * @param {string[]} args Argumentos (la orden y sus opciones).
 * @param {Object} opts
 * @param {string} [opts.cwd] Directorio de trabajo (por defecto el del proceso).
 * @param {Object<string,string>} [opts.env] Entorno completo (por defecto el del proceso).
 * @param {number} [opts.timeoutMs=60000] Plazo máximo; vencido, se mata el proceso.
 * @returns {Promise<{stdout: string, stderr: string, code: ?number}>}
 */
export function ejecutarOrden(ejecutable, args, opts = {}) {
    return ejecutarOrdenConProgreso(ejecutable, args, opts);
}

/**
 * Lanza `ejecutable` y lo vigila: es el ÚNICO `spawn` de las órdenes de una sola vez y de las
 * interactivas, para que el plazo, la decodificación y el tratamiento de «no se pudo lanzar» no
 * existan en dos versiones. No acumula nada: cada llamador decide qué hace con la salida.
 * @param {string} ejecutable Ruta del ejecutable `engram`.
 * @param {string[]} args Argumentos.
 * @param {Object} opts
 * @param {string} [opts.cwd] Directorio de trabajo.
 * @param {Object<string,string>} [opts.env] Entorno completo.
 * @param {number} [opts.timeoutMs] Plazo máximo; vencido, se mata el proceso. Sin él, sin plazo.
 * @param {(d: string) => void} [opts.onStdout] Cada trozo de stdout según llega.
 * @param {(d: string) => void} [opts.onStderr] Cada trozo de stderr según llega.
 * @returns {{proc: import('node:child_process').ChildProcess,
 *   fin: Promise<{code: ?number, vencido: boolean, error: ?string}>}} `fin` nunca rechaza: un fallo
 *   de lanzamiento sale en `error` con `code: null`, y un plazo vencido con `vencido: true`.
 */
function lanzarVigilado(ejecutable, args, { cwd, env, timeoutMs, onStdout, onStderr } = {}) {
    const proc = spawn(ejecutable, args, { cwd, env, windowsHide: true });
    let vencido = false;
    const timer = timeoutMs
        ? setTimeout(() => { vencido = true; try { proc.kill(); } catch { /* ya salió */ } }, timeoutMs)
        : null;
    timer?.unref?.();
    proc.stdout.setEncoding('utf8');
    proc.stderr.setEncoding('utf8');
    if (onStdout) proc.stdout.on('data', onStdout);
    if (onStderr) proc.stderr.on('data', onStderr);
    // Escribir en un hijo muerto emite `error` en stdin: sin este oyente tumbaría el proceso de la extensión.
    proc.stdin.on('error', () => { /* la caída la trata `close`/`error` del hijo */ });
    const fin = new Promise((resolver) => {
        proc.on('error', (e) => { clearTimeout(timer); resolver({ code: null, vencido, error: String(e) }); });
        proc.on('close', (code) => { clearTimeout(timer); resolver({ code: vencido ? null : code, vencido, error: null }); });
    });
    return { proc, fin };
}

/**
 * Como {@link ejecutarOrden}, pero entrega cada línea de stderr a `onLinea` según llega. PORQUÉ
 * stderr: con `--json` el ejecutable manda el progreso (`· <hito>`) a stderr y deja stdout para UNA
 * línea JSON final (contrato de `consola/actualizar.rs`), así que el progreso no se mezcla con el
 * informe. Es la única implementación del «lanzar, capturar y vencer por plazo»: `ejecutarOrden` es
 * este mismo camino sin oyente. Nunca rechaza (ver {@link ejecutarOrden}); un fallo del propio
 * `onLinea` se ignora, porque pintar el progreso no puede tumbar la orden que ya está corriendo.
 * @param {string} ejecutable Ruta del ejecutable `engram`.
 * @param {string[]} args Argumentos (la orden y sus opciones).
 * @param {Object} opts
 * @param {string} [opts.cwd] Directorio de trabajo (por defecto el del proceso).
 * @param {Object<string,string>} [opts.env] Entorno completo (por defecto el del proceso).
 * @param {number} [opts.timeoutMs=60000] Plazo máximo; vencido, se mata el proceso.
 * @param {(linea: string) => void} [opts.onLinea] Recibe cada línea de stderr (sin salto de línea,
 *        ni CR de Windows; las vacías se omiten). La última, aunque no acabe en salto, llega al cerrar.
 * @returns {Promise<{stdout: string, stderr: string, code: ?number}>}
 */
export function ejecutarOrdenConProgreso(ejecutable, args, { cwd, env, timeoutMs = 60000, onLinea } = {}) {
    let stdout = '';
    let stderr = '';
    let pendiente = '';
    const entregar = (linea) => {
        const l = linea.replace(/\r$/, '');
        if (!l.trim() || !onLinea) return;
        try { onLinea(l); } catch { /* el oyente no puede tumbar la orden */ }
    };
    const { fin } = lanzarVigilado(ejecutable, args, {
        cwd,
        env,
        timeoutMs,
        onStdout: (d) => { stdout += d; },
        onStderr: (d) => {
            stderr += d;
            pendiente += d;
            let i;
            while ((i = pendiente.indexOf('\n')) >= 0) {
                entregar(pendiente.slice(0, i));
                pendiente = pendiente.slice(i + 1);
            }
        },
    });
    return fin.then(({ code, vencido, error }) => {
        if (error) return { stdout, stderr: stderr || error, code: null };
        entregar(pendiente);
        return { stdout, stderr: vencido ? `${stderr}\nplazo de ${timeoutMs} ms vencido` : stderr, code };
    });
}

/**
 * Lanza una orden VISIBLE para el usuario: su salida (stdout y stderr mezcladas, tal cual llegan,
 * sin trocear en líneas) va a `onSalida` y la entrada queda abierta para que quien la muestra le
 * escriba lo que teclee el usuario (el instalador puede pedir confirmaciones escritas). Sin plazo:
 * una instalación con descarga del modelo no tiene duración acotada y el usuario la ve y la cancela.
 * Es la variante interactiva de {@link ejecutarOrdenConProgreso} (mismo `lanzarVigilado`).
 * @param {string} ejecutable Ruta del ejecutable (el de la instalación o la semilla de la VSIX).
 * @param {string[]} args Argumentos, sin shell de por medio.
 * @param {Object} opts
 * @param {string} [opts.cwd] Directorio de trabajo.
 * @param {Object<string,string>} [opts.env] Entorno completo.
 * @param {(texto: string) => void} opts.onSalida Cada trozo de salida según llega.
 * @returns {{escribir: (texto: string) => void, matar: () => void,
 *   fin: Promise<{codigo: ?number, error: ?string}>}} `fin` nunca rechaza; `codigo` es `null` si el
 *   proceso no llegó a lanzarse o lo mató una señal (quien juzga lo trata como fallo, no como éxito).
 */
export function lanzarInteractivo(ejecutable, args, { cwd, env, onSalida }) {
    const { proc, fin } = lanzarVigilado(ejecutable, args, { cwd, env, onStdout: onSalida, onStderr: onSalida });
    return {
        escribir(texto) { try { proc.stdin.write(texto); } catch { /* el hijo ya salió */ } },
        matar() { try { proc.kill(); } catch { /* ya salió */ } },
        fin: fin.then(({ code, error }) => ({ codigo: code, error })),
    };
}
