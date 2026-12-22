/**
 * Arnés de las pruebas del core: instalación temporal con el ejecutable REAL compilado y un demonio
 * de Rust REAL por escenario, aislados de la máquina.
 *
 * Aislamiento (el demonio en marcha del usuario no se toca jamás): el extremo y el token del
 * demonio salen de un hash de (usuario, ruta de la base), y cada base vive en una carpeta temporal
 * única, así que ni el extremo ni el corpus coinciden con los reales. El entorno del demonio se
 * construye desde cero (solo lo imprescindible del sistema) y apaga Colmena, REST, precarga y
 * descarga de modelos. La raíz de instalación es temporal (copia del ejecutable + el marcador propio
 * de Rust, sin `package.json`), de modo que ni el `.env` ni los datos de ninguna instalación real intervienen.
 *
 * No es un `*.test.js`: `node --test test/*.test.js` no lo ejecuta como prueba.
 */

import { mkdtempSync, mkdirSync, copyFileSync, writeFileSync, existsSync, rmSync, readdirSync, statSync, chmodSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { spawn } from 'node:child_process';

import { Puente, rutaEjecutable } from '../ejecutable.js';

/** Raíz del repo (este fichero vive en extension/core/test/). */
const REPO = resolve(dirname(fileURLToPath(import.meta.url)), '..', '..', '..');
const EXE_NOMBRE = process.platform === 'win32' ? 'engram.exe' : 'engram';

/**
 * El ejecutable de `ENGRAM_EXE` se declara compilado con la característica `canal-de-pruebas`
 * (`ENGRAM_EXE_CANAL_PRUEBAS=1`). PORQUÉ una declaración y no una sonda: el producto no ofrece forma
 * de saberlo sin abrir la red (no se le añaden puertas) y, desde que el llavero de producción lleva
 * claves, las pruebas de `engram actualizar` contra el ejecutable real solo cierran sin red con
 * `ENGRAM_LLAVERO_PRUEBAS=vacio`, que únicamente existe con esa característica. Sin la declaración
 * esas pruebas se saltan (con `motivoSinPuerta`) en lugar de hablar con GitHub de verdad.
 */
export const conPuertaDePruebas = process.env.ENGRAM_EXE_CANAL_PRUEBAS === '1';

/** Motivo de salto de las pruebas que exigen la puerta de pruebas, o `false` si se ejecutan. */
export const motivoSinPuerta = conPuertaDePruebas
    ? false
    : 'ejecutable sin la puerta de pruebas del llavero: compílalo con "cargo build -p engram --bins --examples" '
      + '(activa canal-de-pruebas) y declara ENGRAM_EXE_CANAL_PRUEBAS=1; sin ella iría a la red real';

/** Largo máximo que se tolera para la ruta del socket del demonio (macOS admite 103 bytes; margen). */
const LARGO_MAXIMO_SOCKET = 100;

/**
 * Borra una carpeta temporal de prueba tolerando el bloqueo transitorio de Windows. PORQUÉ: un
 * ejecutable recién terminado (la copia de `node` de los ejecutables falsos) sigue unos instantes
 * abierto para el sistema (antivirus, indexador) y `rmSync` falla con EPERM aunque el proceso ya haya
 * salido; `maxRetries`/`retryDelay` reintentan hasta que lo suelta. En POSIX no cuesta nada.
 * @param {string} dir
 */
export function borrarCarpetaTemporal(dir) {
    rmSync(dir, { recursive: true, force: true, maxRetries: 20, retryDelay: 100 });
}

/**
 * Carpeta de ejecución del demonio en Unix (`TMPDIR` y `XDG_RUNTIME_DIR`): corta y privada. PORQUÉ no
 * cuelga de la raíz de la instalación: el motor pone ahí el socket
 * (`<carpeta>/sugo-engram-<12 hex>.sock`; el de la 5.0 y la 5.1, con `sugo-engram/` en medio, es el
 * más largo) y bajo el `TMPDIR` de macOS (`/var/folders/...`) más la raíz temporal se superaban los
 * 103 bytes de `sun_path` ("path must be shorter than SUN_LEN"). Y debe ser 0700: el motor no usa un
 * `XDG_RUNTIME_DIR` con permisos de grupo u otros y pone el socket junto a la base, en una ruta más
 * larga. `mkdtempSync` la crea 0700; el `chmod` lo deja explícito.
 * @returns {string}
 * @throws {Error} Si la ruta previsible del socket pasaría de `LARGO_MAXIMO_SOCKET` bytes.
 */
function carpetaCortaDelDemonio() {
    const dir = mkdtempSync(join('/tmp', 'ec-'));
    chmodSync(dir, 0o700);
    const socket = join(dir, 'sugo-engram', 'sugo-engram-' + '0'.repeat(12) + '.sock');
    if (Buffer.byteLength(socket) > LARGO_MAXIMO_SOCKET) {
        rmSync(dir, { recursive: true, force: true });
        throw new Error('la ruta del socket del demonio superaría ' + LARGO_MAXIMO_SOCKET + ' bytes (' + socket + '): acorta la carpeta de ejecución del arnés');
    }
    return dir;
}

/** Variables mínimas del sistema que el hijo necesita para lanzarse. */
const HEREDADAS = ['PATH', 'SystemRoot', 'windir', 'ComSpec', 'PATHEXT', 'HOME', 'USERPROFILE'];

/**
 * Contenido del marcador de raíz de una instalación 5.0 (`data/engram-raiz.json`). La regla de qué
 * es una raíz es de Rust (`motor/src/rutas/instalacion.rs`: JSON objeto con `"formato": 1`); el
 * arnés solo lo escribe con esa forma y no la reinterpreta. No hay orden del ejecutable que escriba
 * SOLO el marcador (`instalar --en --apply` cablearía además los clientes de la máquina), de ahí
 * que se redacte aquí, en el único sitio que monta raíces temporales.
 */
const MARCADOR_RAIZ = '{"formato":1}\n';

/** Fuentes cuya fecha decide si el ejecutable de depuración está desfasado. */
const FUENTES_RUST = [
    join(REPO, 'motor', 'src'),
    join(REPO, 'engram', 'src'),
    join(REPO, 'Cargo.toml'),
    join(REPO, 'Cargo.lock'),
    join(REPO, 'motor', 'Cargo.toml'),
    join(REPO, 'engram', 'Cargo.toml'),
];

/**
 * Fecha de modificación (ms) del fichero más reciente bajo `ruta` (fichero o carpeta, recursivo).
 * Lo que falte o no se pueda leer cuenta como 0: es un aviso, no puede tumbar la prueba.
 * @param {string} ruta
 * @returns {number}
 */
function masRecienteBajo(ruta) {
    try {
        const st = statSync(ruta);
        if (!st.isDirectory()) return st.mtimeMs;
        let max = 0;
        for (const nombre of readdirSync(ruta)) max = Math.max(max, masRecienteBajo(join(ruta, nombre)));
        return max;
    } catch {
        return 0;
    }
}

/** El aviso de ejecutable viejo sale una sola vez por proceso de pruebas, no por cada escenario. */
let avisoDadoDeExeViejo = false;

/**
 * Avisa (sin fallar) si `ruta` es más antiguo que el fuente Rust más reciente. Causa raíz: estas
 * pruebas usan el ejecutable YA compilado, y un `target/debug/engram` desfasado respecto al código
 * hace fallar pruebas que no tienen nada roto (visto con `descargarExtension()`). No se compila
 * aquí a propósito: compilar dentro de una prueba es lento y cambia lo que se prueba sin que se
 * note; solo se avisa y se dice cómo regenerarlo.
 * @param {string} ruta
 */
function avisarSiExeViejo(ruta) {
    if (avisoDadoDeExeViejo) return;
    const exe = statSync(ruta).mtimeMs;
    const fuente = Math.max(...FUENTES_RUST.map(masRecienteBajo));
    if (fuente <= exe) return;
    avisoDadoDeExeViejo = true;
    console.warn(
        'AVISO: ' + ruta + ' es mas antiguo que el fuente Rust mas reciente (motor/src, engram/src o Cargo.*): ' +
        'las pruebas contra el ejecutable real pueden fallar por estar desfasado. ' +
        'Regeneralo con "cargo build -p engram".'
    );
}

/**
 * Ruta del ejecutable compilado: `ENGRAM_EXE` o `target/debug/engram[.exe]` del repo. Avisa por la
 * salida (sin fallar) si es más antiguo que el fuente: ver [`avisarSiExeViejo`].
 * @returns {string}
 * @throws {Error} Si no está compilado (la prueba prueba el ejecutable real: no se simula).
 */
export function exeCompilado() {
    const ruta = process.env.ENGRAM_EXE || join(REPO, 'target', 'debug', EXE_NOMBRE);
    if (!existsSync(ruta)) {
        throw new Error('falta el ejecutable compilado en ' + ruta + ': ejecuta "cargo build -p engram" (o fija ENGRAM_EXE)');
    }
    avisarSiExeViejo(ruta);
    return ruta;
}

/**
 * Instalación temporal: `<raíz>/bin/engram[.exe]` (copia del compilado), marcador
 * `data/engram-raiz.json` (la raíz se detecta subiendo desde el ejecutable; sin `package.json`, así
 * que Rust arranca por sí mismo `bin/engram demonio`, sin guion intermedio) y carpetas de datos y
 * temporales. Las pruebas piden aquí la raíz: ninguna monta la suya.
 * @returns {{raiz: string, entornoDe: (db: string) => Object<string,string>, dbNueva: () => string, limpiar: () => void}}
 */
export function crearInstalacion() {
    const raiz = mkdtempSync(join(tmpdir(), 'engram-core-'));
    mkdirSync(join(raiz, 'bin'));
    mkdirSync(join(raiz, 'data'));
    mkdirSync(join(raiz, 'tmp'));
    // En Windows las tuberías no viven en el sistema de ficheros: la carpeta temporal de la raíz basta.
    const ejecucion = process.platform === 'win32' ? join(raiz, 'tmp') : carpetaCortaDelDemonio();
    copyFileSync(exeCompilado(), rutaEjecutable(raiz));
    writeFileSync(join(raiz, 'data', 'engram-raiz.json'), MARCADOR_RAIZ);
    let n = 0;
    return {
        raiz,
        /** Ruta de base única por escenario → extremo y token aislados. */
        dbNueva() {
            const dir = join(raiz, 'data', `corpus-${n++}`);
            mkdirSync(dir, { recursive: true });
            return join(dir, 'memories.db');
        },
        /**
         * Entorno AISLADO desde cero para un demonio sobre `db`. `extra` pisa lo base (p. ej. activar
         * el REST en un puerto efímero): una sola construcción del entorno aislado, sin gemelos.
         */
        entornoDe(db, extra = {}) {
            if (!db.startsWith(raiz)) throw new Error(`la base ${db} no está dentro de la instalación temporal`);
            const env = {};
            for (const k of HEREDADAS) if (process.env[k] !== undefined) env[k] = process.env[k];
            Object.assign(env, {
                MCP_MEMORY_DB: db,
                TEMP: join(raiz, 'tmp'),
                TMP: join(raiz, 'tmp'),
                TMPDIR: ejecucion,
                XDG_RUNTIME_DIR: ejecucion,
                ENGRAM_HIVE: '0',
                ENGRAM_HTTP: '0',
                ENGRAM_WARMUP: '0',
                ENGRAM_RERANKER: '0',
                ENGRAM_UNLOAD_IDLE: '0',
                ENGRAM_DEBUG_CONNECTION: '0',
            });
            Object.assign(env, extra);
            // Llavero sin claves: `actualizar` cierra con «no es de confianza» antes de abrir la red.
            if (conPuertaDePruebas) env.ENGRAM_LLAVERO_PRUEBAS = 'vacio';
            return env;
        },
        limpiar() {
            for (const dir of ejecucion === join(raiz, 'tmp') ? [raiz] : [raiz, ejecucion]) {
                try { rmSync(dir, { recursive: true, force: true }); } catch { /* un proceso aún suelta ficheros */ }
            }
        },
    };
}

/** Máximo de letras que se conservan de cada salida del demonio para explicar un fallo de arranque. */
const COLA_MAXIMA = 2000;

/**
 * Recoge la cola (últimas `COLA_MAXIMA` letras) de un flujo del hijo. PORQUÉ se recoge siempre y no
 * solo al fallar: un flujo con `pipe` que nadie lee acaba bloqueando al hijo, y el motivo de una
 * salida prematura (visto en macOS en CI: «el demonio salió con código 1» sin más) solo se conoce
 * si se guardó mientras ocurría.
 * @param {import('node:stream').Readable} flujo
 * @returns {() => string} Devuelve lo recogido hasta ahora.
 */
function recogerCola(flujo) {
    let cola = '';
    flujo.setEncoding('utf8');
    flujo.on('data', (t) => { cola = (cola + t).slice(-COLA_MAXIMA); });
    return () => cola;
}

/**
 * Lanza `engram demonio` aislado sobre `db` y espera a que conteste `admin.status`.
 * @param {ReturnType<typeof crearInstalacion>} inst Instalación temporal.
 * @param {string} db Ruta de la base (de `inst.dbNueva()`).
 * @param {Object<string,string>} [extra] Variables que pisan el entorno aislado (ver `entornoDe`).
 * @returns {Promise<{apagar: () => Promise<void>}>} Manejador: `apagar` lo cierra por `admin.shutdown`
 *          y, si no obedece, lo mata.
 */
export async function lanzarDemonio(inst, db, extra = {}) {
    const env = inst.entornoDe(db, extra);
    const exe = rutaEjecutable(inst.raiz);
    const hijo = spawn(exe, ['demonio'], { env, cwd: inst.raiz, stdio: ['ignore', 'pipe', 'pipe'], windowsHide: true });
    const errorEstandar = recogerCola(hijo.stderr);
    const salidaEstandar = recogerCola(hijo.stdout);
    const sonda = new Puente({ ejecutable: exe, cwd: inst.raiz, env });
    const limite = Date.now() + 20000;
    try {
        for (;;) {
            try {
                await sonda.llamar('admin.status', {}, { arrancar: false });
                break;
            } catch (e) {
                if (hijo.exitCode !== null) {
                    // Sin esta cola el fallo es opaco; da un instante a que lleguen los últimos datos.
                    await new Promise((r) => setTimeout(r, 50));
                    const err = errorEstandar().trim();
                    const sal = salidaEstandar().trim();
                    throw new Error(
                        `el demonio salió con código ${hijo.exitCode}` +
                        (err ? `\n--- salida de error del demonio ---\n${err}` : '') +
                        (sal ? `\n--- salida estándar del demonio ---\n${sal}` : '')
                    );
                }
                if (Date.now() > limite) throw new Error(`el demonio no contestó: ${e.message}`);
                await new Promise((r) => setTimeout(r, 100));
            }
        }
    } catch (e) {
        sonda.cerrar();
        try { hijo.kill(); } catch { /* ya salió */ }
        throw e;
    }
    return {
        async apagar() {
            try { await sonda.llamar('admin.shutdown', {}, { arrancar: false, timeoutMs: 5000 }); } catch { /* ya caído */ }
            sonda.cerrar();
            const espera = Date.now() + 5000;
            while (hijo.exitCode === null && Date.now() < espera) await new Promise((r) => setTimeout(r, 50));
            if (hijo.exitCode === null) { try { hijo.kill(); } catch { /* ya salió */ } }
        },
    };
}
