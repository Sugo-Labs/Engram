/**
 * Comprobación de la PUBLICACIÓN (no de la integración): el ejecutable recién construido lleva el
 * pintor del mapa incrustado y lo sirve.
 *
 * PORQUÉ existe: el pintor se incrusta solo si sus ficheros existen al compilar el motor
 * (`motor/build.rs`); si la publicación lo compilara después, o fallara su herramienta, el motor
 * saldría igualmente sin pintor y el mapa del panel caería a 2D sin que nada lo avisara. Esta
 * prueba convierte ese descuido en un fallo de la publicación.
 *
 * No es un `*.test.js` a propósito: `node --test extension/core/test/*.test.js` (integración) no
 * la recoge, porque la integración compila SIN pintor. La publicación la lanza por su nombre con
 * `ENGRAM_EXE` apuntando al ejecutable de release:
 *   node --test extension/core/test/pintor-publicado.mjs
 *
 * Reutiliza el arnés (demonio aislado: base, extremo y token propios, REST en puerto efímero) y la
 * orden `engram panel --json` para conocer el puerto; no hay una segunda forma de lanzar un demonio.
 */

import test from 'node:test';
import assert from 'node:assert/strict';

import { EngramCore } from '../index.js';
import { crearInstalacion, lanzarDemonio } from './arnes.mjs';

const RUTA_PINTOR = '/panel/mapa/pintor/engram_pintor_bg.wasm';
/** Cabecera de todo módulo WebAssembly: `\0asm`. */
const MAGIA_WASM = [0x00, 0x61, 0x73, 0x6d];

test('el ejecutable publicado sirve el pintor del mapa como application/wasm', async () => {
    const inst = crearInstalacion();
    const db = inst.dbNueva();
    const extra = { ENGRAM_HTTP: '1', ENGRAM_HTTP_PORT: '0' };
    const demonio = await lanzarDemonio(inst, db, extra);
    const core = new EngramCore({ projectRoot: inst.raiz, dbPath: db, env: inst.entornoDe(db, extra) });
    try {
        // La URL del panel la compone el motor (único dueño): de ahí sale el puerto efímero real.
        const url = new URL(await core.urlPanel());
        const r = await fetch(url.origin + RUTA_PINTOR, { signal: AbortSignal.timeout(15000) });
        assert.equal(r.status, 200, 'el ejecutable no sirve el pintor: se compiló sin él');
        assert.match(r.headers.get('content-type') || '', /^application\/wasm\b/);
        const cuerpo = new Uint8Array(await r.arrayBuffer());
        assert.deepEqual(Array.from(cuerpo.slice(0, 4)), MAGIA_WASM, 'el cuerpo no es un módulo WebAssembly');
    } finally {
        await core.cerrar();
        await demonio.apagar();
        inst.limpiar();
    }
});
