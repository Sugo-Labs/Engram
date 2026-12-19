'use strict';
// Pruebas de interaccion.js: qué gesto es cada combinación de botones y movimientos (apartado 22).
// Ejecutar: node --test extension/vscode/test/grafoInteraccion.test.js

const test = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');
const interaccion = require(path.join(__dirname, '..', 'src', 'grafo', 'vista', 'interaccion'));

/** Elemento falso: registra los oyentes y deja disparar eventos. */
function lienzoFalso() {
  const oyentes = {};
  return {
    addEventListener: (tipo, fn) => { oyentes[tipo] = fn; },
    getBoundingClientRect: () => ({ left: 10, top: 20 }),
    setPointerCapture: () => {},
    emitir: (tipo, e) => oyentes[tipo](Object.assign({ button: 0, shiftKey: false, clientX: 10, clientY: 20, pointerId: 1, preventDefault() {} }, e)),
    oyentes
  };
}

/** Acciones que anotan lo que reciben, y un temporizador manual. */
function montar() {
  const l = lienzoFalso();
  const log = [];
  const nombres = ['girar', 'desplazar', 'acercar', 'encajar', 'apuntar', 'salir', 'pulsar', 'tocar'];
  const acciones = {};
  nombres.forEach((n) => { acciones[n] = (...a) => log.push([n, ...a]); });
  const t = { pendientes: [], sig: 1 };
  const entorno = {
    esperar: (fn, ms) => { const id = t.sig++; t.pendientes.push({ id, fn, ms }); return id; },
    cancelar: (id) => { t.pendientes = t.pendientes.filter((x) => x.id !== id); }
  };
  interaccion.conectar(l, acciones, entorno);
  /** Vence el temporizador más antiguo. */
  const vencer = () => { const p = t.pendientes.shift(); if (p) p.fn(); };
  const sinToques = () => log.filter((x) => x[0] !== 'tocar');
  return { l, log, t, vencer, sinToques };
}

test('arrastrar con el botón izquierdo gira, con el delta entre movimientos', () => {
  const { l, sinToques } = montar();
  l.emitir('pointerdown', { clientX: 110, clientY: 120 });
  l.emitir('pointermove', { clientX: 130, clientY: 125 });
  l.emitir('pointermove', { clientX: 135, clientY: 140 });
  l.emitir('pointerup', { clientX: 135, clientY: 140 });
  assert.deepEqual(sinToques(), [['girar', 20, 5], ['girar', 5, 15]]);
});

test('botón derecho, rueda pulsada y Mayús+arrastrar desplazan', () => {
  for (const e of [{ button: 2 }, { button: 1 }, { button: 0, shiftKey: true }]) {
    const { l, sinToques } = montar();
    l.emitir('pointerdown', Object.assign({ clientX: 50, clientY: 50 }, e));
    l.emitir('pointermove', { clientX: 70, clientY: 60 });
    l.emitir('pointerup', {});
    assert.deepEqual(sinToques(), [['desplazar', 20, 10]], JSON.stringify(e));
  }
});

test('la rueda acerca (con las líneas de un ratón antiguo convertidas a píxeles) y el menú contextual no sale', () => {
  const { l, sinToques } = montar();
  let impedido = 0;
  l.emitir('wheel', { deltaY: 100, deltaMode: 0, preventDefault: () => impedido++ });
  l.emitir('wheel', { deltaY: -3, deltaMode: 1, preventDefault: () => impedido++ });
  l.emitir('contextmenu', { preventDefault: () => impedido++ });
  assert.deepEqual(sinToques(), [['acercar', 100], ['acercar', -48]]);
  assert.equal(impedido, 3);
});

test('pulsar sin arrastrar abre el detalle, pero espera por si es un doble clic', () => {
  const { l, vencer, sinToques, t } = montar();
  l.emitir('pointerdown', { clientX: 60, clientY: 70 });
  l.emitir('pointerup', { clientX: 60, clientY: 70 });
  assert.deepEqual(sinToques(), [], 'aún no: puede venir el segundo clic');
  assert.equal(t.pendientes[0].ms, interaccion.DOBLE_CLIC_MS);
  vencer();
  assert.deepEqual(sinToques(), [['pulsar', 50, 50]]);
});

test('el doble clic encaja y descarta la pulsación pendiente (no se abre el detalle)', () => {
  const { l, vencer, sinToques, t } = montar();
  for (let k = 0; k < 2; k++) {
    l.emitir('pointerdown', {});
    l.emitir('pointerup', {});
  }
  l.emitir('dblclick', {});
  assert.equal(t.pendientes.length, 0);
  vencer();
  assert.deepEqual(sinToques(), [['encajar']]);
});

test('un arrastre, o una pulsación con el botón derecho o con Mayús, no abre el detalle', () => {
  const { l, vencer, sinToques, t } = montar();
  l.emitir('pointerdown', { clientX: 20, clientY: 30 });
  l.emitir('pointermove', { clientX: 60, clientY: 30 });
  l.emitir('pointerup', { clientX: 60, clientY: 30 });
  l.emitir('pointerdown', { button: 2 });
  l.emitir('pointerup', { button: 2 });
  l.emitir('pointerdown', { shiftKey: true });
  l.emitir('pointerup', { shiftKey: true });
  assert.equal(t.pendientes.length, 0);
  vencer();
  assert.ok(sinToques().every((x) => x[0] !== 'pulsar'));
});

test('un temblor de menos de 4 px sigue siendo una pulsación, no un giro', () => {
  const { l, vencer, sinToques } = montar();
  l.emitir('pointerdown', { clientX: 30, clientY: 30 });
  l.emitir('pointermove', { clientX: 32, clientY: 31 });
  l.emitir('pointerup', { clientX: 32, clientY: 31 });
  vencer();
  assert.deepEqual(sinToques(), [['pulsar', 22, 11]]);
});

test('sin botón el movimiento apunta, y salir solo avisa si no se está arrastrando', () => {
  const { l, sinToques } = montar();
  l.emitir('pointermove', { clientX: 40, clientY: 50 });
  l.emitir('pointerleave', {});
  l.emitir('pointerdown', {});
  l.emitir('pointerleave', {});
  assert.deepEqual(sinToques(), [['apuntar', 30, 30], ['salir']]);
});

test('cualquier gesto avisa de que el usuario ha tocado algo (reinicia la espera del giro automático)', () => {
  for (const emitir of [
    (l) => l.emitir('pointermove', { clientX: 11, clientY: 21 }),
    (l) => l.emitir('pointerdown', {}),
    (l) => l.emitir('wheel', { deltaY: 1, deltaMode: 0 }),
    (l) => l.emitir('dblclick', {})
  ]) {
    const { l, log } = montar();
    emitir(l);
    assert.ok(log.some((x) => x[0] === 'tocar'));
  }
});
