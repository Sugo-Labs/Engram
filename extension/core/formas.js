/**
 * Forma de las salidas JSON de `engram doctor --json`, `engram servicio status --json` y
 * `engram actualizar` (`--comprobar`, `--si`/`--recuperar` y `--diario`, todas con `--json`).
 *
 * Es el ÚNICO sitio de la extensión que conoce las claves del ejecutable de Rust (snake_case,
 * `detail`, `daemon_status`...). Las vistas reciben objetos ya normalizados y solo pintan: si el
 * ejecutable cambia una clave, se corrige aquí y la prueba con salida real capturada (fixtures/)
 * lo delata. No hay lectura doble de claves antiguas del Node: la extensión solo habla con el
 * ejecutable.
 *
 * Puerta pública: `normalizarDoctor`, `normalizarServicio`, `normalizarComprobacion`,
 * `normalizarDesenlace`, `normalizarDiario`, `leerJson`.
 */

/**
 * Normaliza la salida de `engram doctor --json`.
 * @param {Object} crudo Objeto parseado tal cual lo imprime el ejecutable.
 * @returns {{
 *   version: string, plataforma: string, backend: string, runtime: string,
 *   gguf: {ruta: string, existe: boolean},
 *   gpu: {disponible: boolean, vendor: ?string, modelo: ?string, vramMb: ?number, cantidad: number},
 *   driverCuda: ?string,
 *   corpus: {error: string}|{total: number, conVectores: number, coberturaPct: number},
 *   dispositivo: {efectivo: ?string, solicitado: ?string, origen: ?string, avisos: string[]},
 *   recomendaciones: string[]
 * }} Vista plana; los campos ausentes quedan en `null`/vacío en vez de `undefined`.
 */
export function normalizarDoctor(crudo) {
    const d = crudo || {};
    const g = d.gpu || {};
    const c = d.corpus_status || {};
    const plan = (d.accelerators && d.accelerators.plan) || {};
    return {
        version: d.engram_version ?? null,
        plataforma: d.platform ?? null,
        backend: d.embedding_backend ?? null,
        runtime: d.runtime ?? null,
        gguf: { ruta: d.gguf_path ?? null, existe: d.gguf_exists === true },
        gpu: {
            disponible: g.available === true,
            vendor: g.vendor ?? null,
            modelo: g.model ?? null,
            vramMb: g.vram_mb ?? null,
            cantidad: g.gpu_count ?? 0,
        },
        driverCuda: d.cuda_driver_version ?? null,
        // Con la base ausente el ejecutable devuelve `{error}` en vez de las cifras.
        corpus: c.error != null
            ? { error: String(c.error) }
            : { total: c.total_memories ?? 0, conVectores: c.has_lesson_vectors ?? 0, coberturaPct: c.coverage_percent ?? 0 },
        dispositivo: {
            efectivo: plan.effective ?? null,
            solicitado: plan.requested ?? null,
            origen: plan.source ?? null,
            avisos: Array.isArray(plan.warnings) ? plan.warnings.map(String) : [],
        },
        recomendaciones: Array.isArray(d.recommendations) ? d.recommendations.map(String) : [],
    };
}

/**
 * Normaliza la salida de `engram servicio status --json`.
 * @param {Object} crudo Objeto parseado tal cual lo imprime el ejecutable.
 * @returns {{
 *   instalado: boolean, activo: boolean, detalle: ?string, daemon: ?Object,
 *   log: {ruta: ?string, existe: boolean, bytes: number, ultima: ?string, rotado: boolean}
 * }} `daemon` es el `admin.status` del demonio si responde (se usa para comprobar a qué base
 *   está atado), `null` si no.
 */
export function normalizarServicio(crudo) {
    const s = crudo || {};
    const l = s.log || {};
    return {
        instalado: s.installed === true,
        activo: s.running === true,
        detalle: s.detail ?? null,
        daemon: s.daemon_status ?? null,
        log: {
            ruta: l.ruta ?? null,
            existe: l.existe === true,
            bytes: l.bytes ?? 0,
            ultima: l.ultima ?? null,
            rotado: l.rotado === true,
        },
    };
}

/** Los cuatro veredictos que emite `engram actualizar --comprobar --json` (campo `estado`). */
const ESTADOS_COMPROBACION = ['al_dia', 'hay_nueva', 'no_se_pudo', 'en_curso'];

/**
 * Normaliza el veredicto de `engram actualizar --comprobar --json`.
 *
 * La extensión NO compara versiones ni lee la caché del motor: quien sabe si hay una versión
 * nueva es el ejecutable (`actualizador::comprobar`), y aquí solo se le da forma a lo que dice.
 * Un `estado` que este código no conoce (un ejecutable más nuevo con un veredicto añadido) se
 * degrada a `no_se_pudo` en vez de pintarse como «al día»: preferimos no afirmar lo que no
 * sabemos. Que el usuario haya desactivado la comprobación NO es un estado aparte: el ejecutable
 * lo contesta como `no_se_pudo` con su motivo, y ese motivo se muestra tal cual.
 * @param {Object} crudo Objeto parseado tal cual lo imprime el ejecutable.
 * @returns {{
 *   estado: 'al_dia'|'hay_nueva'|'no_se_pudo'|'en_curso',
 *   instalada: ?string, nueva: ?string, motivo: ?string
 * }} `nueva` solo con `hay_nueva`; `motivo` solo con `no_se_pudo`.
 */
export function normalizarComprobacion(crudo) {
    const c = crudo || {};
    const conocido = ESTADOS_COMPROBACION.includes(c.estado);
    const estado = conocido ? c.estado : 'no_se_pudo';
    return {
        estado,
        instalada: c.instalada ?? null,
        nueva: estado === 'hay_nueva' ? (c.nueva ?? null) : null,
        motivo: estado === 'no_se_pudo'
            ? String(c.motivo ?? (conocido ? 'sin motivo' : 'respuesta no reconocida del ejecutable'))
            : null,
    };
}

/**
 * Lee la salida estándar de una orden con `--json` y devuelve su objeto. Con `--json` el ejecutable
 * deja en stdout UNA línea; si algún día antepusiera ruido, vale la última línea no vacía. Es el
 * único parseo de «lo que dijo Rust» de la extensión: quien lo llama decide qué hacer si es `null`.
 * @param {string} texto Salida estándar completa.
 * @returns {?Object} Objeto parseado, o `null` si no hay un objeto JSON legible (p. ej. el texto de
 *          ayuda del código de uso 4, o una salida vacía por un plazo vencido).
 */
export function leerJson(texto) {
    const lineas = String(texto ?? '').split('\n').map((l) => l.trim()).filter(Boolean);
    for (const candidato of [lineas.join(''), lineas[lineas.length - 1]]) {
        if (!candidato) continue;
        try {
            const v = JSON.parse(candidato);
            if (v && typeof v === 'object' && !Array.isArray(v)) return v;
        } catch { /* se prueba la siguiente forma */ }
    }
    return null;
}

/**
 * Desenlaces que emite `engram actualizar --json` (`consola/actualizar.rs`, `desenlace_json`) con el
 * código de salida que Rust fija para cada uno (`Desenlace::codigo`). `exito` marca los que dejan la
 * instalación bien: solo con código 0 y solo estos cuatro se pintan como logro.
 */
const DESENLACES = {
    actualizada: { codigo: 0, exito: true },
    al_dia: { codigo: 0, exito: true },
    recuperada: { codigo: 0, exito: true },
    vuelta_manual: { codigo: 0, exito: true },
    vuelta: { codigo: 1, exito: false },
    manual: { codigo: 2, exito: false },
    cortada: { codigo: 2, exito: false },
    sin_tocar: { codigo: 3, exito: false },
};

/**
 * Juicio común de la salida de una orden con `--json` contra una tabla «nombre → código de salida»:
 * es la ÚNICA mecánica de «¿puedo creerme lo que dice el JSON?», compartida por el desenlace de
 * `actualizar` y por la descarga de la VSIX (`--extension`). Reglas, las mismas para las dos:
 *  - sin objeto JSON (código de uso 4, ejecutable viejo, plazo vencido, fallo de lanzamiento) →
 *    `sin_informe`;
 *  - un nombre que no está en la tabla, o que no casa con el código con el que salió el PROCESO
 *    (un JSON que dice «éxito» con código 1 es una contradicción, no un éxito) → `desconocido`.
 * El código que manda es el del proceso; el del JSON solo se contrasta con él. Así nada que este
 * código no entienda puede pintarse como logro, y dos normalizadores no pueden discrepar de criterio.
 * @param {?Object} crudo Objeto de {@link leerJson}, o `null`.
 * @param {Object<string, {codigo: number}>} tabla Nombres conocidos con el código que Rust les fija.
 * @param {string} campo Clave del JSON que lleva el nombre (`desenlace`, `estado`).
 * @param {{codigo: ?number, cola?: string}} proceso Código de salida (`null` si no llegó a salir) y
 *        cola de su stderr.
 * @returns {{base: {codigo: ?number, exito: boolean, motivo: ?string, cola: string},
 *   veredicto: string, regla: ?Object}} `veredicto` es `sin_informe`, `desconocido` o el nombre
 *   reconocido (con su `regla` de la tabla).
 */
function juzgarSalida(crudo, tabla, campo, { codigo, cola = '' }) {
    const base = {
        codigo: Number.isInteger(codigo) ? codigo : null,
        exito: false,
        motivo: null,
        cola: String(cola ?? '').trim(),
    };
    if (!crudo) return { base, veredicto: 'sin_informe', regla: null };
    const nombre = crudo[campo];
    const regla = typeof nombre === 'string' && Object.hasOwn(tabla, nombre) ? tabla[nombre] : null;
    if (!regla || regla.codigo !== base.codigo) {
        return {
            base: { ...base, motivo: `respuesta no reconocida del ejecutable (${campo} «${String(nombre)}», código ${base.codigo})` },
            veredicto: 'desconocido',
            regla: null,
        };
    }
    return { base, veredicto: nombre, regla };
}

/**
 * Normaliza el desenlace de `engram actualizar [--si|--recuperar|--volver] --json`.
 *
 * Quien juzga qué pasó es Rust: aquí solo se le da forma, con el juicio común de {@link juzgarSalida}
 * (sin JSON → `sin_informe`; desenlace desconocido o que contradice el código → `desconocido`).
 * `instalada` es la versión del proceso que CORRIÓ la orden (tras actualizar, la ANTERIOR); la que quedó
 * colocada es `nueva`. Quien necesite «con qué versión quedó Engram» debe leer `quedo` (= `nueva` o, sin
 * ella, `instalada`), no elegir por su cuenta: leer `instalada` hacía creer que la extensión ya coincidía.
 * @param {?Object} crudo Objeto de {@link leerJson}, o `null` si la salida no lo tenía.
 * @param {{codigo: ?number, cola?: string}} proceso Código de salida del proceso y cola de su stderr.
 * @returns {{
 *   desenlace: 'actualizada'|'al_dia'|'recuperada'|'vuelta_manual'|'vuelta'|'manual'|'cortada'|'sin_tocar'|'sin_informe'|'desconocido',
 *   codigo: ?number, exito: boolean, instalada: ?string, anterior: ?string, nueva: ?string, quedo: ?string,
 *   protoCambia: boolean, avisos: string[], motivo: ?string, orden: ?string, cola: string
 * }} `orden` solo con `manual` (la orden literal de recuperación que compone Rust); `protoCambia`
 *   solo es true con `actualizada` y `proto_cambia: true`.
 */
export function normalizarDesenlace(crudo, proceso) {
    const { base, veredicto, regla } = juzgarSalida(crudo, DESENLACES, 'desenlace', proceso);
    const vacio = { instalada: null, anterior: null, nueva: null, quedo: null, protoCambia: false, avisos: [], orden: null };
    if (!regla) return { ...base, ...vacio, desenlace: veredicto };
    const c = crudo;
    return {
        ...base,
        desenlace: veredicto,
        exito: regla.exito,
        instalada: c.instalada ?? null,
        anterior: c.anterior ?? null,
        nueva: c.nueva ?? null,
        quedo: c.nueva ?? c.instalada ?? null,
        protoCambia: veredicto === 'actualizada' && c.proto_cambia === true,
        avisos: Array.isArray(c.avisos) ? c.avisos.map(String) : [],
        motivo: c.motivo != null ? String(c.motivo) : null,
        orden: veredicto === 'manual' && typeof c.orden === 'string' ? c.orden : null,
    };
}

/**
 * Estados que emite `engram actualizar --extension --json` (`consola/actualizar.rs`,
 * `extension_json`) con el código de salida de `DesenlaceExtension::codigo`. Solo `descargada`
 * (código 0) deja una VSIX utilizable.
 */
const ESTADOS_EXTENSION = {
    descargada: { codigo: 0, exito: true },
    sin_tocar: { codigo: 3, exito: false },
    no_se_pudo: { codigo: 5, exito: false },
};

/**
 * Normaliza `engram actualizar --extension [--destino] [--version] --json`: la VSIX que Rust ha
 * bajado y VERIFICADO (firma del manifiesto, huella y longitud). La extensión no comprueba ni calcula
 * ninguna huella: `ruta` es lo único que se instala. Mismo juicio que {@link normalizarDesenlace}
 * ({@link juzgarSalida}) y una guarda más propia de este contrato: una `descargada` sin `ruta` o sin
 * `version` utilizables es `desconocido`, porque instalar «nada» no es un éxito.
 * @param {?Object} crudo Objeto de {@link leerJson}, o `null`.
 * @param {{codigo: ?number, cola?: string}} proceso Código de salida del proceso y cola de su stderr.
 * @returns {{
 *   estado: 'descargada'|'sin_tocar'|'no_se_pudo'|'sin_informe'|'desconocido',
 *   codigo: ?number, exito: boolean, version: ?string, ruta: ?string, sha256: ?string,
 *   bytes: ?number, motivo: ?string, cola: string
 * }} `version`, `ruta`, `sha256` y `bytes` solo con `descargada`; `motivo` con `sin_tocar` y `no_se_pudo`.
 */
export function normalizarExtension(crudo, proceso) {
    const { base, veredicto, regla } = juzgarSalida(crudo, ESTADOS_EXTENSION, 'estado', proceso);
    const vacio = { version: null, ruta: null, sha256: null, bytes: null };
    if (!regla) return { ...base, ...vacio, estado: veredicto };
    if (veredicto !== 'descargada') {
        return { ...base, ...vacio, estado: veredicto, motivo: String(crudo.motivo ?? 'sin motivo') };
    }
    const utilizable = typeof crudo.ruta === 'string' && crudo.ruta !== '' && typeof crudo.version === 'string' && crudo.version !== '';
    if (!utilizable) {
        return { ...base, ...vacio, estado: 'desconocido', motivo: 'la descarga no indicó la ruta o la versión de la VSIX' };
    }
    return {
        ...base,
        estado: 'descargada',
        exito: regla.exito,
        version: crudo.version,
        ruta: crudo.ruta,
        sha256: typeof crudo.sha256 === 'string' ? crudo.sha256 : null,
        bytes: Number.isFinite(crudo.bytes) ? crudo.bytes : null,
    };
}

/**
 * Normaliza `engram actualizar --diario --json`: ¿puede el demonio abrir la base ahora?
 *
 * La regla (qué fases del diario lo impiden y qué aviso se da) es del diario del actualizador en
 * Rust; aquí solo se le da forma. Tres valores en `abre`: `true`, `false` y `null` («no se supo»:
 * ejecutable sin esa opción, salida ilegible). Que no se sepa NO se pinta como «abre»: quien muestra
 * el banner de recuperación lo hace solo con `false`, y con `null` enseña el `motivo`.
 * @param {?Object} crudo Objeto de {@link leerJson}, o `null`.
 * @param {string} [motivoSiNulo] Por qué no hay objeto (la cola de stderr o la causa del núcleo).
 * @returns {{abre: ?boolean, fase: ?string, aviso: ?string, motivo: ?string}}
 */
export function normalizarDiario(crudo, motivoSiNulo = '') {
    const c = crudo || {};
    const abre = c.abre === true ? true : (c.abre === false ? false : null);
    return {
        abre,
        fase: typeof c.fase === 'string' ? c.fase : null,
        aviso: abre === false && c.aviso != null ? String(c.aviso) : null,
        motivo: abre === null ? (String(motivoSiNulo ?? '').trim() || 'respuesta no reconocida del ejecutable') : null,
    };
}
