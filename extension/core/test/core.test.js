/**
 * extension/core/test/core.test.js
 *
 * Pruebas del core (@sugo/engram-client-core) contra el EJECUTABLE REAL compilado (`engram puente`,
 * `engram doctor`, `engram servicio`) y un DEMONIO DE RUST REAL por escenario, ambos aislados en una
 * instalación y un hogar temporales (ver `arnes.mjs`: base, extremo, token y `.env` propios; el
 * demonio del usuario no interviene). No hay demonio falso ni código de Node del producto. El
 * transporte (hijo que muere, que no contesta...) se prueba aparte en `puente.test.js`.
 *
 * Requiere el ejecutable compilado: `cargo build -p engram` (o `ENGRAM_EXE`). Las tres pruebas de
 * `engram actualizar` contra el ejecutable real exigen además uno con `canal-de-pruebas`
 * (`cargo build -p engram --bins --examples`) declarado con `ENGRAM_EXE_CANAL_PRUEBAS=1`; si no, se saltan.
 *
 * Cubre: detectarInstalacion y esInstalacionValida (marcador `bin/engram[.exe]`), init sin install, refrescarEstado con
 * demonio caído / parado por el usuario / vivo (y que el sondeo NO lo resucita), auto-arranque de
 * las llamadas de herramientas y administración, tool() (data/texto/isError), snapshot, listar,
 * share, serves, admin.envSet (sustituto de la escritura directa del .env), errores tipados,
 * doctor, serviceStatus, comprobarMotor, polling sin solapes, cerrar.
 *
 * Ejecución: node --test extension/core/test/*.test.js
 */

import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdtempSync, rmSync, mkdirSync, writeFileSync, readFileSync, existsSync, copyFileSync } from 'node:fs';
import { execFileSync } from 'node:child_process';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { once } from 'node:events';

import { EngramCore, ErrorInstalacion, ErrorDaemon, carpetaPorDefecto, hallarInstalacionesNode, esInstalacionValida, candidatosDesdeClaudeSettings, rutaEjecutable } from '../index.js';
import { crearInstalacion, lanzarDemonio, motivoSinPuerta, borrarCarpetaTemporal } from './arnes.mjs';

const inst = crearInstalacion();
const raiz = mkdtempSync(join(tmpdir(), 'engram-core-aux-'));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const cores = [];
const demonios = [];

/** Core sobre la instalación temporal y una base propia (aislada); se cierra al terminar. */
function nuevoCore(db, opts = {}) {
    const core = new EngramCore({ projectRoot: inst.raiz, dbPath: db, env: inst.entornoDe(db), ...opts });
    cores.push(core);
    return core;
}

/** Demonio de Rust real sobre una base nueva, con su core; se apaga al terminar. */
async function conDemonio(opts = {}) {
    const db = inst.dbNueva();
    const demonio = await lanzarDemonio(inst, db);
    demonios.push(demonio);
    return { db, demonio, core: nuevoCore(db, opts) };
}

/** Espera (acotada) a que el estado del demonio sea `vivo`. */
async function esperarVivo(core, vivo) {
    const limite = Date.now() + 15000;
    for (;;) {
        const s = await core.refrescarEstado();
        if (s.daemonVivo === vivo) return s;
        assert.ok(Date.now() < limite, `el demonio no llegó a daemonVivo:${vivo}`);
        await sleep(100);
    }
}

test.after(async () => {
    for (const c of cores) { try { await c.stopDaemon(); } catch { /* ya caído */ } }
    for (const c of cores) { try { await c.cerrar(); } catch { /* noop */ } }
    for (const d of demonios) { try { await d.apagar(); } catch { /* noop */ } }
    await sleep(300);
    inst.limpiar();
    try { rmSync(raiz, { recursive: true, force: true }); } catch { /* noop */ }
});

test('esInstalacionValida: el marcador es bin/engram[.exe]; sin él no vale (ni el esquema viejo de Node)', () => {
    const valido = join(raiz, 'install-valido');
    mkdirSync(join(valido, 'bin'), { recursive: true });
    writeFileSync(rutaEjecutable(valido), '// marcador');
    assert.equal(esInstalacionValida(valido), true);

    // El esquema anterior (cliente de Node + package.json) YA NO es una instalación.
    const viejo = join(raiz, 'install-viejo');
    mkdirSync(join(viejo, 'src', 'daemon'), { recursive: true });
    writeFileSync(join(viejo, 'src', 'daemon', 'cliente.js'), '// fake');
    writeFileSync(join(viejo, 'package.json'), '{}');
    assert.equal(esInstalacionValida(viejo), false, 'sin bin/engram no es instalación');
});

test('detectarInstalacion: un bin/engram puesto en el cwd del proceso no se elige', () => {
    const senuelo = join(raiz, 'proyecto-ajeno');
    const perfil = join(raiz, 'perfil-vacio');
    mkdirSync(join(senuelo, 'bin'), { recursive: true });
    mkdirSync(perfil, { recursive: true });
    writeFileSync(rutaEjecutable(senuelo), '// señuelo');
    // Proceso aparte con perfil vacío: la instalación real del equipo no debe tapar el resultado.
    const env = { ...process.env, HOME: perfil, USERPROFILE: perfil };
    delete env.ENGRAM_HOME;
    const guion = `import(${JSON.stringify(new URL('../index.js', import.meta.url).href)})`
        + '.then(async (m) => process.stdout.write(JSON.stringify(await m.detectarInstalacion())))';
    const salida = execFileSync(process.execPath, ['-e', guion], { cwd: senuelo, env, encoding: 'utf8' });
    assert.notEqual(JSON.parse(salida), senuelo);
});

test('init sin install → ErrorInstalacion (install_invalido), también con el esquema viejo', async () => {
    for (const nombre of ['sin-install', 'install-viejo']) {
        const ruta = join(raiz, nombre);
        mkdirSync(ruta, { recursive: true });
        const core = new EngramCore({ projectRoot: ruta });
        await assert.rejects(
            () => core.init(),
            (err) => err instanceof ErrorInstalacion && err.code === 'install_invalido',
        );
        assert.equal(core.instalado, false);
    }
});

test('init con install válida expone la raíz y el ejecutable (único sitio que lo calcula)', async () => {
    const core = nuevoCore(inst.dbNueva());
    await core.init();
    assert.equal(core.instalado, true);
    assert.equal(core.projectRoot, inst.raiz);
    assert.equal(core.ejecutable, rutaEjecutable(inst.raiz));
});

test('refrescarEstado con demonio caído → daemonVivo:false y NO lo arranca', async () => {
    const core = nuevoCore(inst.dbNueva());
    const snap = await core.refrescarEstado();
    assert.equal(snap.daemonVivo, false);
    assert.equal(snap.instalado, true);
    assert.equal(core.estado.daemonVivo, false);
    await sleep(700); // un arranque desligado dejaría su rastro en este margen.
    assert.equal((await core.refrescarEstado()).daemonVivo, false, 'el sondeo no arrancó el demonio');
});

test('refrescarEstado con demonio real → snapshot aislado + evento cambio', async () => {
    const { db, core } = await conDemonio();
    const cambio = once(core, 'cambio');
    const snap = await core.refrescarEstado();
    assert.equal(snap.daemonVivo, true);
    assert.equal(snap.status.db_path, db, 'el demonio sondeado es el aislado, no uno real');
    assert.equal(typeof snap.status.pid, 'number');
    assert.equal(typeof snap.status.version, 'string');
    const [snapCambio] = await cambio;
    assert.equal(snapCambio.daemonVivo, true, 'el paso caído→vivo emite cambio');
});

test('ensureDaemon arranca el demonio caído; parado por el usuario, el sondeo no lo resucita y ensureDaemon sí', async () => {
    const db = inst.dbNueva();
    const core = nuevoCore(db);
    assert.equal(await core.ensureDaemon(), true, 'ensureDaemon auto-arranca');
    const primero = (await core.refrescarEstado()).status;
    assert.equal(primero.db_path, db);

    assert.equal(await core.stopDaemon(), true, 'admin.shutdown confirmado');
    await esperarVivo(core, false);
    await sleep(500);
    assert.equal((await core.refrescarEstado()).daemonVivo, false, 'parado se queda parado');
    assert.equal(await core.stopDaemon(), false, 'apagar un demonio caído no lo levanta');
    assert.equal((await core.refrescarEstado()).daemonVivo, false, 'ni el sondeo ni stopDaemon lo relanzaron');

    // Sin guion intermedio ya no hay registro de arranques: un proceso nuevo se reconoce por su pid.
    assert.equal(await core.ensureDaemon(), true, 'el reinicio explícito sí');
    assert.notEqual((await core.refrescarEstado()).status.pid, primero.pid, 'es un demonio nuevo');
});

test('tool() concatena content[].text y parsea data; texto no JSON → data null; isError del demonio', async () => {
    const { core } = await conDemonio();
    const json = await core.tool('stats', {});
    assert.equal(json.isError, false);
    assert.equal(json.data.total, 0);
    assert.ok(json.text.includes('"total"'));

    const texto = await core.tool('get_preferences', {});
    assert.equal(texto.isError, false);
    assert.equal(texto.data, null);
    assert.ok(texto.text.length > 0);

    const error = await core.tool('pending', {}); // sin `op`: el demonio lo rechaza como resultado isError.
    assert.equal(error.isError, true);
});

test('llamadas concurrentes comparten el puente y cada una recibe SU respuesta', async () => {
    const { core } = await conDemonio();
    const [a, b, vivo, c] = await Promise.all([
        core.tool('stats', {}), core.tool('get_preferences', {}), core.ensureDaemon(), core.tool('list_memories', {}),
    ]);
    assert.equal(a.data.total, 0);
    assert.equal(b.data, null);
    assert.equal(vivo, true);
    assert.equal(c.data.count, 0);
});

test('snapshot(): admin.snapshot con los datos estructurados de la UI', async () => {
    const { core } = await conDemonio();
    const snap = await core.snapshot({ recentLimit: 5 });
    assert.equal(snap.stats.total, 0);
    assert.ok(Array.isArray(snap.sparksRecientes ?? []));
    assert.ok('share' in snap, 'incluye el recuento de la Colmena');
});

test('listar / share / serves: admin.list, admin.share y admin.serves, tolerantes con corpus vacío', async () => {
    const { core } = await conDemonio();
    assert.deepEqual(await core.listar({ topic: 'arq', limit: 5, offset: 0 }), []);
    assert.deepEqual(await core.listar({ visibility: 'team' }), []);
    assert.equal(await core.share([3, 4, 5], 'team'), 0, 'sin esos Sparks no cambia nada');
    assert.deepEqual(await core.serves(42), []);
});

test('admin("envSet"): escribe el .env por el escritor del motor y rechaza lo que no debe', async () => {
    const { core } = await conDemonio();
    const r = await core.admin('envSet', { key: 'ENGRAM_HTTP', value: true });
    assert.equal(r.success, true);
    const env = readFileSync(join(inst.raiz, '.env'), 'utf8');
    assert.match(env, /^ENGRAM_HTTP=1$/m, 'activar el REST escribe ENGRAM_HTTP=1');

    await assert.rejects(
        () => core.admin('admin.envSet', { key: 'NO_EXISTE_EN_EL_CATALOGO', value: 1 }),
        (e) => e instanceof ErrorDaemon && e.code === 'bad_request',
    );
});

test('un método desconocido del demonio llega como ErrorDaemon con el código del contrato', async () => {
    const { core } = await conDemonio();
    await assert.rejects(
        () => core.admin('metodoQueNoExiste', {}),
        (e) => e instanceof ErrorDaemon && typeof e.code === 'string' && e.code.length > 0,
    );
});

test('doctor() y serviceStatus() salen de las órdenes del ejecutable', async () => {
    const { db, core } = await conDemonio();
    const d = await core.doctor();
    assert.equal(typeof d.version, 'string');
    assert.equal(typeof d.plataforma, 'string');
    const svc = await core.serviceStatus();
    assert.deepEqual(Object.keys(svc), ['activo', 'daemon', 'log']);
    assert.equal(typeof svc.activo, 'boolean');
    // El hogar aislado hace que el estado del demonio en el servicio sea el del demonio de la prueba.
    if (svc.daemon) assert.equal(svc.daemon.db_path, db);
});

test('urlPanel() pide la URL a engram panel --json; sin panel activo rechaza con el motivo del ejecutable', async () => {
    const { core } = await conDemonio();
    await assert.rejects(core.urlPanel(), /ENGRAM_HTTP=1/);
});

test('urlPanel(carpetas) pasa una --carpeta por ruta, tal cual, y sin carpetas no pasa ninguna', async () => {
    // Ejecutable falso: `panel` devuelve como «url» los argumentos que recibió, para verlos exactos.
    const raiz = raizFalsa();
    try {
        writeFileSync(join(raiz, 'panel'), "console.log(JSON.stringify({ url: JSON.stringify(process.argv.slice(2)) }));\n");
        const core = new EngramCore({ projectRoot: raiz });
        const rutas = ['C:\\Mis Proyectos\\a&b', '/x/ñ'];
        assert.deepEqual(JSON.parse(await core.urlPanel(rutas)),
            ['--json', '--carpeta', rutas[0], '--carpeta', rutas[1]]);
        assert.deepEqual(JSON.parse(await core.urlPanel()), ['--json']);
        assert.deepEqual(JSON.parse(await core.urlPanel([])), ['--json']);
    } finally {
        borrarCarpetaTemporal(raiz);
    }
});

/**
 * Ejecutable falso de `panel` que cuenta sus llamadas (una línea por llamada en `llamadas.txt`) y
 * responde según FALSO_PANEL: `viejo` rechaza `--carpeta` como un motor anterior (código de uso y
 * «opción desconocida» por stderr), `caido` falla por otra causa aunque se le pida `--carpeta`.
 */
function panelFalsoConLlamadas(raiz) {
    writeFileSync(join(raiz, 'panel'), `
const fs = require('fs'), path = require('path');
const args = process.argv.slice(2);
fs.appendFileSync(path.join(__dirname, 'llamadas.txt'), JSON.stringify(args) + '\\n');
const modo = process.env.FALSO_PANEL;
if (modo === 'viejo' && args.includes('--carpeta')) {
  console.error('engram panel: opción desconocida «--carpeta»\\nprueba \`engram panel --help\`');
  process.exit(2);
}
if (modo === 'caido') { console.error('No se pudo lanzar el demonio: boom'); process.exit(1); }
console.log(JSON.stringify({ url: JSON.stringify(args) }));
`);
}

const llamadasPanel = (raiz) => readFileSync(join(raiz, 'llamadas.txt'), 'utf8').trim().split('\n').map((l) => JSON.parse(l));

test('urlPanel(carpetas): un motor que no conoce --carpeta se reintenta sin carpetas y sin error', async () => {
    const raiz = raizFalsa();
    const antes = process.env.FALSO_PANEL;
    try {
        panelFalsoConLlamadas(raiz);
        process.env.FALSO_PANEL = 'viejo';
        const core = new EngramCore({ projectRoot: raiz });
        assert.deepEqual(JSON.parse(await core.urlPanel(['/x/a'])), ['--json']);
        assert.deepEqual(llamadasPanel(raiz), [['--json', '--carpeta', '/x/a'], ['--json']]);
    } finally {
        if (antes === undefined) delete process.env.FALSO_PANEL; else process.env.FALSO_PANEL = antes;
        borrarCarpetaTemporal(raiz);
    }
});

test('urlPanel(carpetas): un motor que la acepta recibe una sola llamada', async () => {
    const raiz = raizFalsa();
    try {
        panelFalsoConLlamadas(raiz);
        const core = new EngramCore({ projectRoot: raiz });
        await core.urlPanel(['/x/a']);
        assert.equal(llamadasPanel(raiz).length, 1);
    } finally {
        borrarCarpetaTemporal(raiz);
    }
});

test('urlPanel(carpetas): un fallo por otra causa se propaga sin reintento', async () => {
    const raiz = raizFalsa();
    const antes = process.env.FALSO_PANEL;
    try {
        panelFalsoConLlamadas(raiz);
        process.env.FALSO_PANEL = 'caido';
        const core = new EngramCore({ projectRoot: raiz });
        await assert.rejects(core.urlPanel(['/x/a']), /boom/);
        assert.equal(llamadasPanel(raiz).length, 1);
    } finally {
        if (antes === undefined) delete process.env.FALSO_PANEL; else process.env.FALSO_PANEL = antes;
        borrarCarpetaTemporal(raiz);
    }
});

test('comprobarMotor() pregunta al ejecutable y nunca rechaza',{ skip: motivoSinPuerta }, async () => {
    // Raíz temporal con el ejecutable real y el llavero vacío de pruebas (ver `arnes.mjs`): contesta
    // «no se pudo» (cerrado) SIN abrir la red; la prueba no sale a Internet.
    const core = nuevoCore(inst.dbNueva());
    const v = await core.comprobarMotor();
    assert.equal(v.estado, 'no_se_pudo');
    assert.equal(typeof v.motivo, 'string');
    assert.match(v.instalada, /^\d+\.\d+\.\d+/);
    assert.equal(v.nueva, null);
    await core.cerrar();
});

test('iniciarPolling: refrescos sin solapes', async () => {
    const core = nuevoCore(inst.dbNueva(), { pollIntervalMs: 10 });
    await core.init();

    let enVuelo = 0;
    let maxSimultaneos = 0;
    let llamadas = 0;
    // Sustituimos el refresco por uno lento y contador: el guard de solapes del
    // polling debe garantizar que nunca haya dos a la vez.
    core.refrescarEstado = async () => {
        enVuelo++;
        maxSimultaneos = Math.max(maxSimultaneos, enVuelo);
        llamadas++;
        await sleep(60);
        enVuelo--;
    };

    core.iniciarPolling();
    await sleep(250); // varios ticks de 10 ms sobre refrescos de 60 ms.
    core.pararPolling();
    await sleep(80); // deja terminar el último en vuelo.

    assert.equal(maxSimultaneos, 1, 'nunca hay dos refrescos solapados');
    assert.ok(llamadas >= 2, 'el polling ejecutó varios refrescos');
});

test('cerrar() es idempotente y las llamadas posteriores se rechazan', async () => {
    const { core } = await conDemonio();
    await core.refrescarEstado();
    core.iniciarPolling();
    await core.cerrar();
    await core.cerrar(); // segunda vez: no debe lanzar.
    await assert.rejects(() => core.tool('stats', {}), (e) => e.code === 'puente_cerrado');
});

test('candidatosDesdeClaudeSettings: halla la raíz tanto en órdenes viejas (node) como en las del ejecutable', () => {
    // Formas reales de la orden en `~/.claude/settings.json`; el JSON se serializa con JSON.stringify
    // (las `\` de Windows llegan escapadas como `\\`, y la comilla de la ruta del ejecutable como `\"`).
    const home = join(raiz, 'home-settings');
    mkdirSync(join(home, '.claude'), { recursive: true });
    const raizVieja = join(raiz, 'instalacion-vieja');
    const raizNueva = join(raiz, 'instalacion-nueva');
    const exe = rutaEjecutable(raizNueva);
    const settings = {
        hooks: {
            SessionStart: [{ hooks: [{ type: 'command', command: `node "${join(raizVieja, 'bin', 'hook-session-start.js')}"` }] }],
            Stop: [{ hooks: [{ type: 'command', command: `"${exe}" hook stop` }] }],
            Status: [{ hooks: [{ type: 'command', command: `"${exe}" statusline` }] }],
        },
    };
    writeFileSync(join(home, '.claude', 'settings.json'), JSON.stringify(settings), 'utf8');
    const halladas = candidatosDesdeClaudeSettings(home);
    assert.ok(halladas.includes(raizVieja), 'orden vieja (node …/bin/hook-*.js)');
    assert.ok(halladas.includes(raizNueva), 'orden nueva (…/bin/engram[.exe] hook|statusline)');
    assert.deepEqual(candidatosDesdeClaudeSettings(join(raiz, 'sin-settings')), [], 'sin settings.json → vacío');
    assert.ok(!existsSync(join(raiz, 'sin-settings')));
});

test('actualizarMotor() contra el ejecutable real: «sin tocar» sin red (llavero vacío), con el progreso en vivo y sin rechazar', { skip: motivoSinPuerta }, async () => {
    const core = nuevoCore(inst.dbNueva());
    const hitos = [];
    const d = await core.actualizarMotor({ onLinea: (l) => hitos.push(l) });
    assert.equal(d.desenlace, 'sin_tocar');
    assert.equal(d.codigo, 3);
    assert.equal(d.exito, false);
    assert.match(d.motivo, /no es de confianza/);
    assert.ok(hitos.length >= 1 && hitos.every((h) => h.startsWith('· ')), `hitos: ${JSON.stringify(hitos)}`);
});

test('estadoDiario() contra el ejecutable real: en reposo abre; un diario ilegible lo niega con el aviso de Rust', async () => {
    const core = nuevoCore(inst.dbNueva());
    assert.deepEqual(await core.estadoDiario(), { abre: true, fase: 'reposo', aviso: null, motivo: null });

    // Raíz propia: un diario roto en la compartida dejaría el resto de pruebas con el demonio negado.
    const propia = crearInstalacion();
    try {
        writeFileSync(join(propia.raiz, 'data', 'actualizador.json'), '{ roto');
        const roto = new EngramCore({ projectRoot: propia.raiz, env: propia.entornoDe(propia.dbNueva()) });
        cores.push(roto);
        const d = await roto.estadoDiario();
        assert.equal(d.abre, false);
        assert.equal(d.fase, 'ilegible');
        assert.match(d.aviso, /engram actualizar --recuperar/);
        // Y el desenlace de actualizar sobre ese mismo diario es «manual», con la orden literal de Rust.
        const man = await roto.actualizarMotor();
        assert.equal(man.desenlace, 'manual');
        assert.equal(man.codigo, 2);
        assert.match(man.orden, /actualizar --recuperar$/);
    } finally {
        propia.limpiar();
    }
});

/**
 * Raíz con un ejecutable FALSO para lo que el real no provoca sin una release firmada. En POSIX y en
 * Windows el truco es el del transporte: `bin/engram[.exe]` es una copia de `node` y `<raíz>/actualizar`
 * es el guion (node lo carga como primer argumento, y el core lanza con cwd = raíz). El guion exige los
 * argumentos EXACTOS que el core debe pasar y se comporta según FALSO_MODO.
 */
function raizFalsa() {
    const raiz = mkdtempSync(join(tmpdir(), 'engram-falso-'));
    mkdirSync(join(raiz, 'bin'));
    mkdirSync(join(raiz, 'data'));
    copyFileSync(process.execPath, rutaEjecutable(raiz));
    writeFileSync(join(raiz, 'data', 'engram-raiz.json'), '{"formato":1}\n');
    writeFileSync(join(raiz, 'actualizar'), `
const a = process.argv.slice(2).join(' ');
const modo = process.env.FALSO_MODO;
if (a === '--si --json') {
  console.error('· parando el demonio');
  console.error('· colocando la versión nueva');
  if (modo === 'actualizada') { console.log(JSON.stringify({ desenlace: 'actualizada', codigo: 0, instalada: '5.0.0', anterior: '5.0.0', nueva: '5.1.0', proto_cambia: false, avisos: [] })); process.exit(0); }
  if (modo === 'contradictorio') { console.log(JSON.stringify({ desenlace: 'actualizada', codigo: 0, instalada: '5.0.0' })); process.exit(1); }
  if (modo === 'ruido') { console.log('texto de ayuda que no es JSON'); process.exit(4); }
  if (modo === 'nuevo') { console.log(JSON.stringify({ desenlace: 'inventado', codigo: 0 })); process.exit(0); }
  process.exit(7);
}
if (a.startsWith('--extension --json')) {
  if (modo === 'extension-buena') { console.log(JSON.stringify({ estado: 'descargada', version: '5.1.0', ruta: process.env.FALSO_RUTA, sha256: 'a'.repeat(64), bytes: 12 })); process.exit(0); }
  if (modo === 'extension-sin') { console.log(JSON.stringify({ estado: 'sin_tocar', motivo: 'la release no trae VSIX para esta plataforma' })); process.exit(3); }
  if (modo === 'extension-contradice') { console.log(JSON.stringify({ estado: 'descargada', version: '5.1.0', ruta: process.env.FALSO_RUTA })); process.exit(5); }
  if (modo === 'extension-eco') { console.log(JSON.stringify({ estado: 'no_se_pudo', motivo: a })); process.exit(5); }
  console.error('uso'); console.log('ayuda'); process.exit(4);
}
if (a === '--recuperar --si --json') {
  console.log(JSON.stringify({ desenlace: 'recuperada', codigo: 0, instalada: '5.0.0' }));
  process.exit(0);
}
if (a === '--diario --json') {
  if (modo === 'diario-ruido') { console.error('argumento desconocido'); console.log('ayuda'); process.exit(4); }
  console.log(JSON.stringify({ abre: false, fase: 'colocando', aviso: 'quedó a medias: ejecuta engram actualizar --recuperar' }));
  process.exit(0);
}
console.error('argumentos inesperados: ' + a);
process.exit(9);
`);
    return raiz;
}

test('actualizarMotor() con ejecutable falso: pasa --si --json exactos, entrega el progreso y normaliza cada desenlace', async () => {
    const raiz = raizFalsa();
    try {
        const de = (modo) => new EngramCore({ projectRoot: raiz, env: { FALSO_MODO: modo } });
        const hitos = [];
        const ok = await de('actualizada').actualizarMotor({ onLinea: (l) => hitos.push(l) });
        assert.deepEqual(hitos, ['· parando el demonio', '· colocando la versión nueva']);
        assert.equal(ok.desenlace, 'actualizada');
        assert.equal(ok.exito, true);
        assert.equal(ok.nueva, '5.1.0');

        // Contradicción entre el JSON (código 0) y el proceso (código 1): nunca éxito.
        const contra = await de('contradictorio').actualizarMotor();
        assert.equal(contra.desenlace, 'desconocido');
        assert.equal(contra.exito, false);

        // Sin JSON (código de uso): sin_informe con el código y la cola de stderr.
        const ruido = await de('ruido').actualizarMotor();
        assert.equal(ruido.desenlace, 'sin_informe');
        assert.equal(ruido.codigo, 4);
        assert.match(ruido.cola, /parando el demonio/);

        // Un desenlace que este código no conoce (ejecutable más nuevo): desconocido, no éxito.
        const nuevo = await de('nuevo').actualizarMotor();
        assert.equal(nuevo.desenlace, 'desconocido');
        assert.equal(nuevo.exito, false);

        // Salida inesperada sin nada: sin_informe con el código del proceso.
        const mudo = await de('mudo').actualizarMotor();
        assert.deepEqual([mudo.desenlace, mudo.codigo, mudo.exito], ['sin_informe', 7, false]);
    } finally {
        borrarCarpetaTemporal(raiz);
    }
});

test('descargarExtension() contra el ejecutable real: sin llavero de confianza da no_se_pudo y no rechaza', { skip: motivoSinPuerta }, async () => {
    const core = nuevoCore(inst.dbNueva());
    const e = await core.descargarExtension();
    assert.equal(e.estado, 'no_se_pudo');
    assert.equal(e.codigo, 5);
    assert.equal(e.exito, false);
    assert.match(e.motivo, /no es de confianza/);
    assert.equal(e.ruta, null);
    // Con versión y destino pedidos, igual: la opción es válida (si no, sería uso, código 4) y nada se descarga.
    const dest = join(inst.raiz, 'data', 'descargas-prueba');
    const v = await core.descargarExtension({ version: '9.9.9', destino: dest });
    assert.equal(v.estado, 'no_se_pudo');
    assert.equal(v.codigo, 5);
    assert.ok(!existsSync(dest), 'sin release de confianza no se crea ni la carpeta de descarga');
});

test('descargarExtension() con ejecutable falso: pasa los argumentos exactos y normaliza cada estado', async () => {
    const raiz = raizFalsa();
    try {
        const vsix = join(raiz, 'sugo-engram-5.1.0.vsix');
        const de = (modo) => new EngramCore({ projectRoot: raiz, env: { FALSO_MODO: modo, FALSO_RUTA: vsix } });
        const ok = await de('extension-buena').descargarExtension();
        assert.deepEqual([ok.estado, ok.exito, ok.version, ok.ruta, ok.bytes], ['descargada', true, '5.1.0', vsix, 12]);

        const sin = await de('extension-sin').descargarExtension();
        assert.deepEqual([sin.estado, sin.codigo, sin.exito], ['sin_tocar', 3, false]);
        assert.match(sin.motivo, /no trae VSIX/);

        // El JSON dice «descargada» pero el proceso salió con 5: jamás éxito.
        const contra = await de('extension-contradice').descargarExtension();
        assert.deepEqual([contra.estado, contra.exito], ['desconocido', false]);

        // Código de uso (4) sin JSON: sin_informe con la cola.
        const uso = await de('mudo').descargarExtension();
        assert.deepEqual([uso.estado, uso.codigo, uso.exito], ['sin_informe', 4, false]);
        assert.match(uso.cola, /uso/);

        // Los argumentos opcionales viajan tal cual y en este orden.
        const eco = await de('extension-eco').descargarExtension({ version: '5.1.0', destino: 'C:\\dest ino' });
        assert.equal(eco.motivo, '--extension --json --version 5.1.0 --destino C:\\dest ino');
        const solo = await de('extension-eco').descargarExtension();
        assert.equal(solo.motivo, '--extension --json');
    } finally {
        borrarCarpetaTemporal(raiz);
    }
});

test('actualizarMotor({recuperar}) pasa --recuperar --si --json y entrega el desenlace de recuperación', async () => {
    const raiz = raizFalsa();
    try {
        const r = await new EngramCore({ projectRoot: raiz, env: { FALSO_MODO: 'x' } }).actualizarMotor({ recuperar: true });
        assert.deepEqual([r.desenlace, r.exito, r.codigo], ['recuperada', true, 0]);
    } finally {
        borrarCarpetaTemporal(raiz);
    }
});

test('estadoDiario() con ejecutable falso: pasa --diario --json; sin respuesta legible abre es null, no true', async () => {
    const raiz = raizFalsa();
    try {
        const d = await new EngramCore({ projectRoot: raiz, env: { FALSO_MODO: 'colocando' } }).estadoDiario();
        assert.equal(d.abre, false);
        assert.equal(d.fase, 'colocando');
        assert.match(d.aviso, /--recuperar/);

        const n = await new EngramCore({ projectRoot: raiz, env: { FALSO_MODO: 'diario-ruido' } }).estadoDiario();
        assert.equal(n.abre, null);
        assert.match(n.motivo, /argumento desconocido/);
    } finally {
        borrarCarpetaTemporal(raiz);
    }
});

test('carpetaPorDefecto(): pregunta a la semilla y nunca rechaza (ejecutable real y ausente)', async () => {
    const linea = await carpetaPorDefecto(rutaEjecutable(inst.raiz));
    assert.ok(typeof linea === 'string' && linea.length > 0 && !linea.includes('\n'), `línea: ${linea}`);
    assert.equal(await carpetaPorDefecto(join(raiz, 'no-existe')), null);
});

test('hallarInstalacionesNode(): pregunta a la semilla (solo lectura), entrega su JSON y nunca rechaza', async () => {
    const texto = await hallarInstalacionesNode(rutaEjecutable(inst.raiz));
    // No se afirma qué hay en la máquina que ejecuta la prueba, solo la forma del contrato.
    const j = JSON.parse(texto);
    assert.ok(Array.isArray(j.encontradas) && Array.isArray(j.descartadas), texto);
    for (const n of j.encontradas) {
        assert.equal(typeof n.raiz, 'string');
        assert.equal(typeof n.version, 'string');
        assert.equal(n.trasladable, undefined);
    }
    assert.equal(await hallarInstalacionesNode(join(raiz, 'no-existe')), null);
});
