// Prueba de `lanzarInteractivo` (core/ejecutable.js) con un proceso real y barato: el propio Node.
// Ejecutar: node --test extension/core/test/interactivo.test.js
import test from 'node:test';
import assert from 'node:assert/strict';
import { lanzarInteractivo } from '../ejecutable.js';

/** Recoge la salida del proceso hasta que termina. */
function correr(codigoJs, alIniciar) {
    let salida = '';
    const p = lanzarInteractivo(process.execPath, ['-e', codigoJs], { onSalida: (t) => { salida += t; } });
    if (alIniciar) alIniciar(p);
    return p.fin.then((r) => ({ ...r, salida }));
}

test('lanzarInteractivo: entrega stdout y stderr en vivo y el código de salida directamente', async () => {
    const r = await correr("process.stdout.write('uno'); process.stderr.write('dos'); process.exit(3)");
    assert.equal(r.codigo, 3);
    assert.equal(r.error, null);
    assert.ok(r.salida.includes('uno') && r.salida.includes('dos'));
});

test('lanzarInteractivo: lo escrito llega a la entrada del proceso (confirmaciones tecleadas)', async () => {
    const r = await correr(
        "process.stdin.once('data', (d) => { process.stdout.write('eco:' + d); process.exit(0); })",
        (p) => p.escribir('si\n'),
    );
    assert.equal(r.codigo, 0);
    assert.match(r.salida, /eco:si/);
});

test('lanzarInteractivo: un ejecutable inexistente no rechaza: sale con error y sin código', async () => {
    const p = lanzarInteractivo('/no/existe/engram-inexistente', [], { onSalida: () => {} });
    const r = await p.fin;
    assert.equal(r.codigo, null);
    assert.ok(r.error);
});

test('lanzarInteractivo: matar() termina un proceso vivo sin código numérico (fallo, nunca éxito)', async () => {
    const r = await correr('setInterval(() => {}, 1000)', (p) => setTimeout(() => p.matar(), 100));
    assert.notEqual(r.codigo, 0);
});
