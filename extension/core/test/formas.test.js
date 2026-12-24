/**
 * Pruebas de la normalización de `doctor --json` y `servicio status --json` (formas.js) sobre
 * salidas REALES del ejecutable de Rust capturadas en una instalación temporal aislada
 * (fixtures/, con las rutas de máquina sustituidas). Si el ejecutable cambia una clave, falla aquí.
 *
 * `engram actualizar --si|--recuperar|--diario --json`: `actualizar-*-rust.json` y `diario-*-rust.json` son
 * salida REAL del mismo binario en cajones aislados (sin red; el diario ilegible se provoca escribiendo
 * basura en `data/actualizador.json` del cajón). `actualizada` y `vuelta` solo se alcanzan con una
 * release firmada, así que sus fixtures son `*-sintetico.json` con la forma de `desenlace_json`.
 *
 * `engram actualizar --extension --json`: `actualizar-extension-no-se-pudo-rust.json` es salida REAL (llavero
 * vacío: no hay release de confianza que consultar); `descargada` y `sin_tocar` solo se alcanzan con una
 * release firmada, así que sus fixtures son `*-sintetico.json` con la forma de `extension_json`.
 *
 * `engram actualizar --comprobar --json`: los fixtures `*-rust.json` son salida REAL del binario
 * compilado en un cajón aislado (sin red: el llavero vacío cierra antes de consultar; ver los
 * desenlaces alcanzables hoy: «no se pudo» y «desactivada»). Los `*-sintetico.json` NO son capturas:
 * tienen la forma que `consola::actualizar` fija en sus pruebas de Rust (`a_json`) para los
 * desenlaces que hoy no se alcanzan sin una release firmada (al día, hay nueva, en curso).
 */
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';

import {
    leerJson, normalizarComprobacion, normalizarDesenlace, normalizarDiario, normalizarDoctor, normalizarExtension, normalizarServicio,
} from '../formas.js';

const fixture = (n) => JSON.parse(readFileSync(join(dirname(fileURLToPath(import.meta.url)), 'fixtures', n), 'utf8'));

test('normalizarDoctor: salida real del ejecutable', () => {
    const d = normalizarDoctor(fixture('doctor-rust.json'));
    assert.equal(d.version, '4.22.1');
    assert.equal(d.backend, 'qwen-gguf');
    assert.equal(d.gguf.existe, false);
    assert.equal(d.gpu.disponible, true);
    assert.equal(d.gpu.vramMb, 16375);
    assert.equal(d.driverCuda, '13.3');
    assert.match(d.corpus.error, /no existe la base/);
    assert.equal(d.dispositivo.efectivo, 'cpu');
    assert.equal(d.dispositivo.origen, 'default');
    assert.equal(d.recomendaciones.length, 1);
});

test('normalizarDoctor: corpus con cifras y GPU ausente', () => {
    const crudo = fixture('doctor-rust.json');
    crudo.corpus_status = { total_memories: 10, has_lesson_vectors: 9, coverage_percent: 90 };
    crudo.gpu = { available: false, vendor: null, model: null, vram_mb: null, gpu_count: 0 };
    const d = normalizarDoctor(crudo);
    assert.deepEqual(d.corpus, { total: 10, conVectores: 9, coberturaPct: 90 });
    assert.equal(d.gpu.disponible, false);
    assert.equal(d.gpu.modelo, null);
});

test('normalizarDoctor: objeto vacío no revienta', () => {
    const d = normalizarDoctor({});
    assert.equal(d.version, null);
    assert.deepEqual(d.recomendaciones, []);
    assert.equal(d.dispositivo.efectivo, null);
});

test('normalizarServicio: salida real del ejecutable', () => {
    const s = normalizarServicio(fixture('servicio-rust.json'));
    assert.deepEqual(Object.keys(s), ['activo', 'daemon', 'log']);
    assert.equal(s.activo, false);
    assert.equal(s.daemon, null);
    assert.equal(s.log.existe, false);
    assert.equal(s.log.bytes, 0);
});

test('normalizarServicio: las claves de más de un motor 5.2.0 no pasan a la vista', () => {
    const s = normalizarServicio({
        installed: true, running: true, detail: 'arranque', otra_instalacion: 'x',
        daemon_status: { version: '5.2.0' }, log: { ruta: '/r', existe: true, bytes: 7, ultima: 'u', rotado: false },
    });
    assert.deepEqual(s, {
        activo: true,
        daemon: { version: '5.2.0' },
        log: { ruta: '/r', existe: true, bytes: 7, ultima: 'u', rotado: false },
    });
});

test('normalizarComprobacion: «no se pudo» real (llavero vacío)', () => {
    const c = normalizarComprobacion(fixture('comprobar-no-se-pudo-rust.json'));
    assert.equal(c.estado, 'no_se_pudo');
    assert.match(c.instalada, /^\d+\.\d+\.\d+/);
    assert.match(c.motivo, /no es de confianza/);
    assert.equal(c.nueva, null);
});

test('normalizarComprobacion: comprobación desactivada real = «no se pudo» con su motivo', () => {
    const c = normalizarComprobacion(fixture('comprobar-desactivada-rust.json'));
    assert.equal(c.estado, 'no_se_pudo');
    assert.match(c.motivo, /desactivada \(ENGRAM_DISABLE_UPDATE_CHECK\)/);
});

test('normalizarComprobacion: al día, hay nueva y en curso (forma sintética)', () => {
    assert.deepEqual(normalizarComprobacion(fixture('comprobar-al-dia-sintetico.json')),
        { estado: 'al_dia', instalada: '5.0.0', nueva: null, motivo: null });
    assert.deepEqual(normalizarComprobacion(fixture('comprobar-hay-nueva-sintetico.json')),
        { estado: 'hay_nueva', instalada: '5.0.0', nueva: '5.1.0', motivo: null });
    assert.deepEqual(normalizarComprobacion(fixture('comprobar-en-curso-sintetico.json')),
        { estado: 'en_curso', instalada: '5.0.0', nueva: null, motivo: null });
});

test('normalizarComprobacion: un estado desconocido o vacío NUNCA se pinta como «al día»', () => {
    for (const crudo of [{ estado: 'quizas', instalada: '5.0.0' }, {}, null]) {
        const c = normalizarComprobacion(crudo);
        assert.equal(c.estado, 'no_se_pudo');
        assert.ok(c.motivo.length > 0);
    }
});

test('leerJson: una línea, ruido previo y salidas que no son un objeto', () => {
    assert.deepEqual(leerJson('{"a":1}\n'), { a: 1 });
    assert.deepEqual(leerJson('ruido\n{"a":1}\n'), { a: 1 });
    for (const t of ['', '   ', 'solo texto de ayuda\nmás texto', '[1,2]', '7', null, undefined]) {
        assert.equal(leerJson(t), null, JSON.stringify(t));
    }
});

test('normalizarDesenlace: «sin tocar» y «recuperada» reales', () => {
    const st = normalizarDesenlace(fixture('actualizar-sin-tocar-rust.json'), { codigo: 3, cola: '· estado revisado\n' });
    assert.equal(st.desenlace, 'sin_tocar');
    assert.equal(st.exito, false);
    assert.equal(st.codigo, 3);
    assert.match(st.motivo, /no es de confianza/);
    assert.equal(st.cola, '· estado revisado');
    const re = normalizarDesenlace(fixture('actualizar-recuperada-rust.json'), { codigo: 0 });
    assert.equal(re.desenlace, 'recuperada');
    assert.equal(re.exito, true);
    assert.equal(re.instalada, '4.22.1');
    assert.deepEqual(re.avisos, []);
});

test('normalizarDesenlace: «manual» real lleva la orden literal de recuperación', () => {
    const m = normalizarDesenlace(fixture('actualizar-manual-rust.json'), { codigo: 2 });
    assert.equal(m.desenlace, 'manual');
    assert.equal(m.exito, false);
    assert.match(m.orden, /^"[^"\r\n]+" actualizar --recuperar$/);
    assert.match(m.motivo, /diario de actualización/);
});

test('normalizarDesenlace: actualizada y vuelta (forma sintética)', () => {
    const a = normalizarDesenlace(fixture('actualizar-actualizada-sintetico.json'), { codigo: 0 });
    assert.equal(a.desenlace, 'actualizada');
    assert.equal(a.exito, true);
    assert.equal(a.anterior, '5.0.0');
    assert.equal(a.nueva, '5.1.0');
    assert.equal(a.protoCambia, true);
    assert.equal(a.avisos.length, 1);
    assert.equal(a.orden, null);
    const v = normalizarDesenlace(fixture('actualizar-vuelta-sintetico.json'), { codigo: 1 });
    assert.equal(v.desenlace, 'vuelta');
    assert.equal(v.exito, false);
    assert.match(v.motivo, /no arrancó/);
});

test('normalizarDesenlace: quedo es la versión colocada (nueva) y, sin ella, la del proceso (instalada)', () => {
    // Forma real de Rust: el proceso que corre la orden es el ejecutable viejo.
    const a = normalizarDesenlace({ desenlace: 'actualizada', codigo: 0, instalada: '5.0.0', anterior: '5.0.0', nueva: '5.1.0' }, { codigo: 0 });
    assert.deepEqual([a.instalada, a.nueva, a.quedo], ['5.0.0', '5.1.0', '5.1.0']);
    const vm = normalizarDesenlace({ desenlace: 'vuelta_manual', codigo: 0, instalada: '5.1.0', anterior: '5.1.0', nueva: '5.0.0' }, { codigo: 0 });
    assert.equal(vm.quedo, '5.0.0');
    const rec = normalizarDesenlace(fixture('actualizar-recuperada-rust.json'), { codigo: 0 });
    assert.equal(rec.quedo, rec.instalada);
    assert.equal(normalizarDesenlace(null, { codigo: 4 }).quedo, null);
});

test('normalizarDesenlace: sin JSON legible = sin_informe con código y cola (también código 4 y fallo de lanzamiento)', () => {
    const uso = normalizarDesenlace(leerJson('engram actualizar [--version X.Y.Z]...'), { codigo: 4, cola: 'argumento desconocido' });
    assert.deepEqual([uso.desenlace, uso.codigo, uso.exito, uso.cola], ['sin_informe', 4, false, 'argumento desconocido']);
    const nolanzo = normalizarDesenlace(null, { codigo: null, cola: 'spawn ENOENT' });
    assert.deepEqual([nolanzo.desenlace, nolanzo.codigo, nolanzo.exito], ['sin_informe', null, false]);
});

test('normalizarDesenlace: un desenlace o un código desconocido o contradictorio JAMÁS es éxito', () => {
    const casos = [
        [{ desenlace: 'teletransportada', codigo: 0 }, 0],
        [{ desenlace: 'actualizada', codigo: 0 }, 1],
        [{ desenlace: 'al_dia', codigo: 0 }, null],
        [{ desenlace: 'toString', codigo: 0 }, 0],
        [{ desenlace: 'vuelta', codigo: 1 }, 0],
        [{ codigo: 0 }, 0],
        [{}, 0],
    ];
    for (const [crudo, codigo] of casos) {
        const d = normalizarDesenlace(crudo, { codigo });
        assert.equal(d.desenlace, 'desconocido', JSON.stringify([crudo, codigo]));
        assert.equal(d.exito, false);
        assert.ok(d.motivo.length > 0);
    }
});

test('normalizarDesenlace: protoCambia y orden solo donde corresponden', () => {
    const noActualizada = normalizarDesenlace({ desenlace: 'al_dia', codigo: 0, proto_cambia: true, orden: 'x' }, { codigo: 0 });
    assert.equal(noActualizada.protoCambia, false);
    assert.equal(noActualizada.orden, null);
    const manualSinOrden = normalizarDesenlace({ desenlace: 'manual', codigo: 2, motivo: 'm' }, { codigo: 2 });
    assert.equal(manualSinOrden.orden, null);
});

test('normalizarDiario: reposo e ilegible reales', () => {
    assert.deepEqual(normalizarDiario(fixture('diario-reposo-rust.json')),
        { abre: true, fase: 'reposo', aviso: null, motivo: null });
    const i = normalizarDiario(fixture('diario-ilegible-rust.json'));
    assert.equal(i.abre, false);
    assert.equal(i.fase, 'ilegible');
    assert.match(i.aviso, /engram actualizar --recuperar/);
    assert.equal(i.motivo, null);
});

test('normalizarDiario: sin respuesta legible NO es «abre» (es null con motivo)', () => {
    for (const [crudo, motivo] of [[null, ''], [{}, 'x'], [{ abre: 'si' }, ''], [{ abre: 1 }, '']]) {
        const d = normalizarDiario(crudo, motivo);
        assert.equal(d.abre, null);
        assert.ok(d.motivo.length > 0);
        assert.equal(d.aviso, null);
    }
    assert.equal(normalizarDiario(null, 'código 4: uso').motivo, 'código 4: uso');
});

test('normalizarExtension: «no se pudo» real (llavero vacío) con su motivo y sin ruta', () => {
    const e = normalizarExtension(fixture('actualizar-extension-no-se-pudo-rust.json'), { codigo: 5, cola: 'x\n' });
    assert.equal(e.estado, 'no_se_pudo');
    assert.equal(e.exito, false);
    assert.equal(e.codigo, 5);
    assert.match(e.motivo, /no es de confianza/);
    assert.deepEqual([e.ruta, e.version, e.sha256, e.bytes], [null, null, null, null]);
    assert.equal(e.cola, 'x');
});

test('normalizarExtension: descargada y sin_tocar (forma sintética)', () => {
    const d = normalizarExtension(fixture('actualizar-extension-descargada-sintetico.json'), { codigo: 0 });
    assert.equal(d.estado, 'descargada');
    assert.equal(d.exito, true);
    assert.equal(d.version, '5.1.0');
    assert.match(d.ruta, /sugo-engram-win32-x64-5\.1\.0\.vsix$/);
    assert.equal(d.bytes, 4194304);
    assert.equal(d.sha256.length, 64);
    const s = normalizarExtension(fixture('actualizar-extension-sin-tocar-sintetico.json'), { codigo: 3 });
    assert.equal(s.estado, 'sin_tocar');
    assert.equal(s.exito, false);
    assert.match(s.motivo, /no trae VSIX/);
});

test('normalizarExtension: nada que no se entienda se pinta como descargada (mismo juicio que el desenlace)', () => {
    const buena = fixture('actualizar-extension-descargada-sintetico.json');
    // El código del PROCESO manda: «descargada» con código 5, o con código nulo (plazo vencido), es contradicción.
    for (const codigo of [5, 3, 1, 4, null]) {
        const d = normalizarExtension(buena, { codigo });
        assert.equal(d.estado, 'desconocido', `código ${codigo}`);
        assert.equal(d.exito, false);
        assert.match(d.motivo, /respuesta no reconocida/);
    }
    // Estado nuevo de un ejecutable más reciente, o no textual.
    for (const estado of ['inventada', undefined, 7, null, '__proto__']) {
        assert.equal(normalizarExtension({ estado }, { codigo: 0 }).estado, 'desconocido');
    }
    // «descargada» sin ruta o sin versión: instalar nada no es un éxito.
    for (const roto of [{ estado: 'descargada', version: '5.1.0' }, { estado: 'descargada', ruta: '/x.vsix' }, { estado: 'descargada', ruta: '', version: '5.1.0' }]) {
        const d = normalizarExtension(roto, { codigo: 0 });
        assert.equal(d.estado, 'desconocido');
        assert.equal(d.exito, false);
    }
    // Sin JSON: uso (4), ejecutable viejo, fallo de lanzamiento.
    for (const codigo of [4, 1, null]) {
        const s = normalizarExtension(null, { codigo, cola: ' ayuda ' });
        assert.deepEqual([s.estado, s.codigo, s.exito, s.cola], ['sin_informe', codigo, false, 'ayuda']);
    }
});
