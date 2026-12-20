'use strict';
// Pruebas del bloqueo del Panel por inactividad: plazo, qué cuenta como actividad (página y marco
// del mapa), vuelta de suspensión, olvido de la llave y las carpetas, DOM vaciado y reapertura.
// Corren sin navegador sobre el arnés, con reloj y temporizadores controlados.
// Ejecutar: node --test web/panel/test/*.test.js

const test = require('node:test');
const assert = require('node:assert/strict');
const { cargarPanel, Elemento } = require('./arnes');

const MIN = 60 * 1000;
const PLAZO = 30 * MIN;
const TITULO_AVISO = 'Panel bloqueado por inactividad';
const SPARKS = [{ id: 42, trigger: 'secreto-del-corpus', type: 'memory', topic: 'b', project_scope: 'p2', lesson: 'leccion-reservada', evidence: 'e' }];
const conCorpus = (url) => (url.indexOf('/mcp/list_memories') === 0 ? { json: { memories: SPARKS } } : { json: {} });

/** Panel con llave y carpetas guardadas, sparks pintados y el marco del mapa creado. */
async function panelAbierto() {
  const p = cargarPanel({ hash: '#llave=k1&carpetas=%2Funo', responder: conCorpus });
  p.ubicacion.hash = '#sparks';
  await p.reposo();
  p.ubicacion.hash = '#mapa';
  await p.reposo();
  // El arnés no tiene árbol: cuelga del cuerpo lo que el HTML real tendría colgado.
  for (const e of p.elementos.values()) p.cuerpo.appendChild(e);
  return p;
}

const bloqueado = (p) => p.cuerpo.textoCompleto().indexOf(TITULO_AVISO) !== -1;

test('el plazo es una constante nombrada de 30 minutos', () => {
  const { EngramPanelBloqueo } = cargarPanel({ hash: '#llave=k' }).ctx;
  assert.equal(EngramPanelBloqueo.PLAZO_INACTIVIDAD_MS, PLAZO);
});

test('sin actividad: a los 29:59 sigue abierto y al cumplirse el plazo se bloquea', async () => {
  const p = await panelAbierto();
  p.reloj.avanzar(PLAZO - 1000);
  assert.ok(!bloqueado(p));
  assert.equal(p.session.getItem('engram-llave'), 'k1');
  p.reloj.avanzar(1000);
  assert.ok(bloqueado(p));
});

test('al bloquear, la llave y las carpetas desaparecen de memoria y de sessionStorage', async () => {
  const p = await panelAbierto();
  assert.equal(p.session.getItem('engram-llave'), 'k1');
  assert.deepEqual(p.ctx.EngramPanelApi.carpetas(), ['/uno']);
  p.reloj.avanzar(PLAZO);
  assert.equal(p.session.getItem('engram-llave'), null);
  assert.equal(p.session.getItem('engram-carpetas'), null);
  assert.deepEqual([...p.session.datos.keys()], []);
  assert.equal(p.ctx.EngramPanelApi.carpetas().length, 0);
});

test('al bloquear no queda texto del corpus en el DOM y el aviso explica cómo volver', async () => {
  const p = await panelAbierto();
  assert.ok(p.cuerpo.textoCompleto().indexOf('secreto-del-corpus') !== -1, 'el arnés debe haber pintado el corpus');
  p.reloj.avanzar(PLAZO);
  const texto = p.cuerpo.textoCompleto();
  assert.ok(texto.indexOf('secreto-del-corpus') === -1 && texto.indexOf('leccion-reservada') === -1);
  assert.ok(texto.indexOf(TITULO_AVISO) !== -1);
  assert.ok(texto.indexOf('extensión') !== -1 && texto.indexOf('engram panel') !== -1);
  assert.equal(p.cuerpo.children.length, 1, 'solo queda el aviso');
});

test('el marco del mapa se descarta al bloquear', async () => {
  const p = await panelAbierto();
  const contenedor = p.elemento('mapa-contenedor');
  assert.equal(contenedor.children.length, 1, 'el marco existía');
  p.reloj.avanzar(PLAZO);
  assert.equal(contenedor.children.length, 0);
});

test('la actividad del usuario en la página reinicia el plazo, cada tipo de evento', async () => {
  for (const tipo of ['pointerdown', 'pointermove', 'keydown', 'wheel', 'touchstart']) {
    const p = await panelAbierto();
    p.reloj.avanzar(20 * MIN);
    p.dispararVentana(tipo);
    p.reloj.avanzar(29 * MIN);
    assert.ok(!bloqueado(p), tipo + ' debía reiniciar el plazo');
    p.reloj.avanzar(1 * MIN);
    assert.ok(bloqueado(p), tipo + ': 30 min tras la actividad se bloquea');
  }
});

test('la actividad dentro del marco del mapa también reinicia el plazo', async () => {
  const p = await panelAbierto();
  const oyentes = {};
  const ventanaMarco = { addEventListener: (t, f) => { (oyentes[t] = oyentes[t] || []).push(f); } };
  p.ctx.EngramPanelApi.vigilarActividad(ventanaMarco);
  p.reloj.avanzar(25 * MIN);
  (oyentes.pointermove || []).forEach((f) => f({ type: 'pointermove' }));
  p.reloj.avanzar(29 * MIN);
  assert.ok(!bloqueado(p));
  p.reloj.avanzar(1 * MIN);
  assert.ok(bloqueado(p));
});

test('las peticiones automáticas a la API no cuentan como actividad', async () => {
  const p = await panelAbierto();
  p.reloj.avanzar(20 * MIN);
  await p.ctx.EngramPanelApi.fetchJSON('/mcp/health');
  p.reloj.avanzar(10 * MIN);
  assert.ok(bloqueado(p));
});

test('vuelta de una suspensión: pasado el plazo se bloquea al instante, sin esperar al temporizador', async () => {
  const p = await panelAbierto();
  p.reloj.saltar(3 * 60 * MIN); // el equipo durmió: ningún temporizador corrió
  assert.ok(!bloqueado(p));
  p.dispararDocumento('visibilitychange');
  assert.ok(bloqueado(p));
});

test('vuelta de una suspensión sin plazo cumplido: no se bloquea', async () => {
  const p = await panelAbierto();
  p.reloj.saltar(10 * MIN);
  p.dispararDocumento('visibilitychange');
  assert.ok(!bloqueado(p));
});

test('un temporizador tardío (pestaña dormida) también compara con la hora real', async () => {
  const p = await panelAbierto();
  p.reloj.saltar(PLAZO + 5 * MIN);
  p.reloj.avanzar(0); // el navegador por fin dispara el temporizador vencido
  assert.ok(bloqueado(p));
});

test('tras el bloqueo ninguna petición posterior manda la llave', async () => {
  const p = await panelAbierto();
  p.reloj.avanzar(PLAZO);
  const antes = p.fetches.length;
  await assert.rejects(p.ctx.EngramPanelApi.fetchJSON('/mcp/health'));
  p.dispararVentana('keydown'); // tocar algo ya no desbloquea
  await assert.rejects(p.ctx.EngramPanelApi.fetchJSON('/mcp/health'));
  assert.equal(p.fetches.length, antes);
  assert.ok(bloqueado(p));
});

test('abrir de nuevo el panel con una dirección con llave lo desbloquea con normalidad', async () => {
  const p = await panelAbierto();
  p.reloj.avanzar(PLAZO);
  // Pestaña nueva (engram panel o la extensión): página recién cargada con su fragmento.
  const q = cargarPanel({ hash: '#llave=k2&carpetas=%2Fdos', responder: conCorpus });
  await q.reposo();
  await q.ctx.EngramPanelApi.fetchJSON('/mcp/health');
  const ultima = q.fetches[q.fetches.length - 1];
  assert.equal(ultima.opts.headers.Authorization, 'Bearer k2');
  assert.ok(!bloqueado(q));
});

test('en la misma pestaña bloqueada, una dirección con llave recarga la página para desbloquearla', async () => {
  const p = await panelAbierto();
  p.reloj.avanzar(PLAZO);
  p.ubicacion.hash = '#sparks';
  assert.equal(p.recargas.length, 0, 'un cambio de pestaña no recarga');
  p.ubicacion.hash = '#llave=k3';
  assert.equal(p.recargas.length, 1);
});

test('sin llave no se arma ningún bloqueo', async () => {
  const p = cargarPanel({ hash: '' });
  await p.reposo();
  assert.equal(p.reloj.pendientes.length, 0);
});

test('Elemento del arnés: cuerpo disponible', () => {
  assert.ok(new Elemento('x') instanceof Elemento);
});
