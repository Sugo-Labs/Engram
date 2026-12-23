/**
 * extension/core/test/puente.test.js
 *
 * Pruebas del transporte {@link Puente} y de {@link ejecutarOrden} contra un EJECUTABLE FALSO que
 * habla el protocolo de líneas (ver la cabecera de `motor/src/puente/mod.rs`): lo que no se puede
 * provocar de forma determinista con el ejecutable real (un puente que muere a media llamada, que
 * no contesta, que escribe basura, respuestas desordenadas) se prueba aquí. El comportamiento con
 * el ejecutable real y un demonio real está en `core.test.js`.
 *
 * El ejecutable falso es `node` con un guion llamado `puente` (sin extensión) en el directorio de
 * trabajo: `Puente` lanza `<ejecutable> puente`, y `node puente` carga ese guion. Así no se toca el
 * código de producción para probarlo.
 *
 * Ejecución: node --test extension/core/test/*.test.js
 */

import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdtempSync, rmSync, writeFileSync, readFileSync, existsSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { Puente, ErrorDaemon, ejecutarOrden, ejecutarOrdenConProgreso, rutaSemilla } from '../ejecutable.js';

/** Guion del puente falso: un método por comportamiento a provocar. */
const GUION = `
const fs = require('fs');
fs.appendFileSync(process.env.REG, 'inicio ' + process.pid + '\\n');
let buf = '';
process.stdin.setEncoding('utf8');
process.stdin.on('data', (d) => {
  buf += d;
  let i;
  while ((i = buf.indexOf('\\n')) >= 0) { const l = buf.slice(0, i); buf = buf.slice(i + 1); atender(JSON.parse(l)); }
});
process.stdin.on('end', () => { fs.appendFileSync(process.env.REG, 'fin\\n'); process.exit(0); });
const responder = (o) => process.stdout.write(JSON.stringify(o) + '\\n');
function atender(p) {
  switch (p.metodo) {
    case 'eco': responder({ id: p.id, resultado: { params: p.params, arrancar: p.arrancar, tiempo_ms: p.tiempo_ms === undefined ? null : p.tiempo_ms } }); break;
    case 'lento': setTimeout(() => responder({ id: p.id, resultado: 'lento' }), p.params.ms); break;
    case 'error': responder({ id: p.id, error: { codigo: 'unknown_tool', mensaje: 'no existe' } }); break;
    case 'basura':
      process.stdout.write('esto no es json\\n');
      responder({ id: null, error: { codigo: 'bad_request', mensaje: 'sin id' } });
      responder({ id: 99999, resultado: 'de nadie' });
      responder({ id: p.id, resultado: 'tras la basura' });
      break;
    case 'muere': process.exit(3); break;
    case 'mudo': break;
    default: responder({ id: p.id, error: { codigo: 'bad_request', mensaje: 'método desconocido' } });
  }
}
`;

const dir = mkdtempSync(join(tmpdir(), 'engram-puente-'));
writeFileSync(join(dir, 'puente'), GUION);
let n = 0;
const abiertos = [];

/** Puente nuevo sobre el guion falso; devuelve también la ruta de su registro de arranques. */
function nuevo(opts = {}) {
    const reg = join(dir, `reg-${n++}.txt`);
    const p = new Puente({ ejecutable: process.execPath, cwd: dir, env: { ...process.env, REG: reg }, ...opts });
    abiertos.push(p);
    return { p, reg, arranques: () => (existsSync(reg) ? readFileSync(reg, 'utf8').split('\n').filter((l) => l.startsWith('inicio')).length : 0) };
}

test.after(async () => {
    for (const p of abiertos) p.cerrar();
    // En Windows un hijo que aún sale (o recién matado: `kill` es asíncrono) retiene su directorio de
    // trabajo y el borrado da EPERM: se reintenta hasta que lo suelta.
    for (let intento = 0; ; intento++) {
        try { rmSync(dir, { recursive: true, force: true }); return; } catch (e) {
            if (intento >= 20) throw e;
            await new Promise((r) => setTimeout(r, 200));
        }
    }
});

test('llamar: los parámetros viajan tal cual y arrancar/tiempo_ms por defecto son conservadores', async () => {
    const { p } = nuevo();
    const r = await p.llamar('eco', { a: 1, b: [2] });
    assert.deepEqual(r, { params: { a: 1, b: [2] }, arrancar: false, tiempo_ms: null });
    const r2 = await p.llamar('eco', {}, { arrancar: true, timeoutMs: 1234 });
    assert.deepEqual(r2, { params: {}, arrancar: true, tiempo_ms: 1234 });
});

test('varias en vuelo: cada respuesta casa con SU petición aunque salgan desordenadas', async () => {
    const { p } = nuevo();
    const lenta = p.llamar('lento', { ms: 300 });
    const rapida = p.llamar('eco', { n: 2 });
    let primera = null;
    lenta.then(() => { primera ??= 'lenta'; });
    rapida.then(() => { primera ??= 'rapida'; });
    const [a, b] = await Promise.all([lenta, rapida]);
    assert.equal(a, 'lento');
    assert.equal(b.params.n, 2);
    assert.equal(primera, 'rapida', 'la rápida no espera a la lenta');
});

test('apertura única: llamadas simultáneas sin hijo comparten UN solo proceso', async () => {
    const { p, arranques } = nuevo();
    await Promise.all([1, 2, 3, 4, 5].map((i) => p.llamar('eco', { i })));
    assert.equal(arranques(), 1);
});

test('el error del puente llega como ErrorDaemon con su código y su mensaje', async () => {
    const { p } = nuevo();
    await assert.rejects(
        () => p.llamar('error'),
        (e) => e instanceof ErrorDaemon && e.code === 'unknown_tool' && e.message === 'no existe',
    );
});

test('sin respuesta del demonio y respuesta con error se distinguen por el código', () => {
    for (const code of ['sin_daemon', 'base_ocupada', 'sin_conexion', 'conexion_caida', 'timeout', 'puente_caido', 'puente_cerrado', 'puente_timeout']) {
        assert.equal(new ErrorDaemon(code, 'x').sinRespuesta, true, code);
    }
    for (const code of ['unknown_tool', 'internal', 'bad_request', 'unauthorized']) {
        assert.equal(new ErrorDaemon(code, 'x').sinRespuesta, false, code);
    }
});

test('líneas ilegibles, rechazos con id null y respuestas ajenas no rompen ni casan con nada', async () => {
    const { p } = nuevo();
    assert.equal(await p.llamar('basura'), 'tras la basura');
    assert.deepEqual((await p.llamar('eco', {})).params, {}, 'el puente sigue sirviendo');
});

test('si el hijo muere a media llamada: se rechaza lo pendiente y la siguiente llamada lo relanza', async () => {
    const { p, arranques } = nuevo();
    const pendiente = p.llamar('lento', { ms: 5000 });
    const muerta = p.llamar('muere');
    await assert.rejects(muerta, (e) => e.code === 'puente_caido' && e.message.includes('código 3'));
    await assert.rejects(pendiente, (e) => e.code === 'puente_caido');
    assert.equal(arranques(), 1);
    assert.deepEqual((await p.llamar('eco', { x: 1 })).params, { x: 1 }, 'relanzado');
    assert.equal(arranques(), 2);
});

test('un puente que no contesta agota el plazo de seguridad (puente_timeout) sin colgar al resto', async () => {
    const { p } = nuevo({ margenMs: 50 });
    await assert.rejects(p.llamar('mudo', {}, { timeoutMs: 50 }), (e) => e.code === 'puente_timeout');
    assert.equal((await p.llamar('eco', {})).arrancar, false);
});

test('un ejecutable inexistente es puente_caido, no una excepción sin manejar', async () => {
    const p = new Puente({ ejecutable: join(dir, 'no-existe'), cwd: dir, env: process.env });
    await assert.rejects(p.llamar('eco'), (e) => e.code === 'puente_caido' && e.message.includes('no se pudo lanzar'));
});

test('cerrar: rechaza lo pendiente, el hijo sale limpio al cerrarle la entrada y es idempotente', async () => {
    const { p, reg } = nuevo();
    await p.llamar('eco');
    const pendiente = p.llamar('mudo');
    p.cerrar();
    p.cerrar();
    await assert.rejects(pendiente, (e) => e.code === 'puente_cerrado');
    await assert.rejects(p.llamar('eco'), (e) => e.code === 'puente_cerrado');
    const limite = Date.now() + 5000;
    while (!readFileSync(reg, 'utf8').includes('fin') && Date.now() < limite) await new Promise((r) => setTimeout(r, 20));
    assert.ok(readFileSync(reg, 'utf8').includes('fin'), 'el hijo vio el cierre de su entrada y salió');
});

test('ejecutarOrden: captura stdout/stderr/código y nunca rechaza', async () => {
    const ok = await ejecutarOrden(process.execPath, ['-e', 'console.log("hola"); console.error("aviso"); process.exit(4)'], { cwd: dir, env: process.env });
    assert.equal(ok.stdout.trim(), 'hola');
    assert.equal(ok.stderr.trim(), 'aviso');
    assert.equal(ok.code, 4);
    const noExiste = await ejecutarOrden(join(dir, 'no-existe'), [], { cwd: dir, env: process.env });
    assert.equal(noExiste.code, null);
    assert.ok(noExiste.stderr.length > 0);
});

test('ejecutarOrden: un plazo vencido mata el proceso y lo dice', async () => {
    const r = await ejecutarOrden(process.execPath, ['-e', 'setTimeout(() => {}, 60000)'], { cwd: dir, env: process.env, timeoutMs: 200 });
    assert.equal(r.code, null);
    assert.ok(r.stderr.includes('plazo de 200 ms vencido'));
});

test('ejecutarOrdenConProgreso: entrega el stderr línea a línea, con la última aunque no acabe en salto', async () => {
    const lineas = [];
    const guion = 'process.stderr.write("· uno\\r\\n"); setTimeout(() => { process.stderr.write("\\n· dos\\n· tres sin salto"); console.log("{\\"ok\\":true}"); process.exit(0); }, 50)';
    const r = await ejecutarOrdenConProgreso(process.execPath, ['-e', guion], { cwd: dir, env: process.env, onLinea: (l) => lineas.push(l) });
    assert.deepEqual(lineas, ['· uno', '· dos', '· tres sin salto'], 'sin CR, sin vacías y con la cola final');
    assert.equal(r.stdout.trim(), '{"ok":true}');
    assert.equal(r.code, 0);
    assert.ok(r.stderr.includes('· tres sin salto'), 'stderr sigue entero en el resultado');
});

test('ejecutarOrdenConProgreso: llega el progreso ANTES de que la orden termine', async () => {
    let primeraEn = null;
    const t0 = Date.now();
    const guion = 'process.stderr.write("· pronto\\n"); setTimeout(() => process.exit(0), 600)';
    await ejecutarOrdenConProgreso(process.execPath, ['-e', guion], { onLinea: () => { primeraEn ??= Date.now() - t0; } });
    assert.ok(primeraEn !== null && primeraEn < 500, `la línea llegó en ${primeraEn} ms, no al final`);
});

test('ejecutarOrdenConProgreso: un oyente que lanza no tumba la orden; sin cwd ni env usa los del proceso', async () => {
    const r = await ejecutarOrdenConProgreso(process.execPath, ['-e', 'console.error("x"); console.log("fin")'], {
        onLinea: () => { throw new Error('oyente roto'); },
    });
    assert.equal(r.code, 0);
    assert.equal(r.stdout.trim(), 'fin');
});

test('ejecutarOrdenConProgreso: un plazo vencido mata el proceso, conserva el progreso y no rechaza', async () => {
    const lineas = [];
    const r = await ejecutarOrdenConProgreso(process.execPath, ['-e', 'console.error("· empiezo"); setTimeout(() => {}, 60000)'], {
        timeoutMs: 400, onLinea: (l) => lineas.push(l),
    });
    assert.equal(r.code, null);
    assert.deepEqual(lineas, ['· empiezo']);
    assert.ok(r.stderr.includes('plazo de 400 ms vencido'));
});

test('ejecutarOrdenConProgreso: un ejecutable que no existe no rechaza', async () => {
    const r = await ejecutarOrdenConProgreso(join(dir, 'no-existe'), [], { onLinea: () => {} });
    assert.equal(r.code, null);
    assert.ok(r.stderr.length > 0);
});

test('rutaSemilla: motor/engram[.exe] dentro de la extensión (no la crea ni la comprueba)', () => {
    const esperado = join('/ext', 'motor', process.platform === 'win32' ? 'engram.exe' : 'engram');
    assert.equal(rutaSemilla('/ext'), esperado);
    assert.equal(existsSync(rutaSemilla(dir)), false);
});
