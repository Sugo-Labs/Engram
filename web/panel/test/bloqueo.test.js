'use strict';
// Pruebas del bloqueo del Panel por inactividad: plazo, qué cuenta como actividad (página y marco
// del mapa), vuelta de suspensión, cierre de la sesión y olvido de las carpetas, DOM vaciado y reapertura.
// Corren sin navegador sobre el arnés, con reloj y temporizadores controlados.
// Ejecutar: node --test web/panel/test/*.test.js

const test = require('node:test');
const assert = require('node:assert/strict');
const { cargarPanel, sesionAbierta, Elemento } = require('./arnes');

const MIN = 60 * 1000;
const PLAZO = 30 * MIN;
const TITULO_AVISO = 'Panel bloqueado por inactividad';
const SPARKS = [{ id: 42, trigger: 'secreto-del-corpus', type: 'memory', topic: 'b', project_scope: 'p2', lesson: 'leccion-reservada', evidence: 'e' }];
const conCorpus = (url) => (url.indexOf('/mcp/list_memories') === 0 ? { json: { memories: SPARKS } } : { json: {} });

/** Panel con sesión y carpetas guardadas, sparks pintados y el marco del mapa creado. */
async function panelAbierto() {
  const p = cargarPanel({ hash: '#vale=k1&carpetas=%2Funo', responder: conCorpus });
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
  const { EngramPanelBloqueo } = cargarPanel({ hash: '#vale=k' }).ctx;
  assert.equal(EngramPanelBloqueo.PLAZO_INACTIVIDAD_MS, PLAZO);
});

test('sin actividad: a los 29:59 sigue abierto y al cumplirse el plazo se bloquea', async () => {
  const p = await panelAbierto();
  p.reloj.avanzar(PLAZO - 1000);
  assert.ok(!bloqueado(p));
  assert.equal(p.session.getItem('engram-sesion'), 'sesion-de-k1');
  p.reloj.avanzar(1000);
  assert.ok(bloqueado(p));
});

test('al bloquear, la sesión y las carpetas desaparecen de memoria y de sessionStorage', async () => {
  const p = await panelAbierto();
  assert.equal(p.session.getItem('engram-sesion'), 'sesion-de-k1');
  assert.deepEqual(p.ctx.EngramPanelApi.carpetas(), ['/uno']);
  p.reloj.avanzar(PLAZO);
  assert.equal(p.session.getItem('engram-sesion'), null);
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

test('al bloquear se le pide al demonio que cierre la sesión, y sin red se bloquea igual', async () => {
  const p = await panelAbierto();
  p.reloj.avanzar(PLAZO);
  const cierres = p.peticionesA('/api/sesion/cerrar');
  assert.equal(cierres.length, 1);
  assert.equal(cierres[0].opts.method, 'POST');
  assert.equal(cierres[0].opts.headers.Authorization, 'Bearer sesion-de-k1');
  assert.equal(cierres[0].opts.keepalive, true, 'sale aunque la página se vaya');

  const q = cargarPanel({ session: sesionAbierta('k'), sinRed: true });
  await q.reposo();
  q.reloj.avanzar(PLAZO);
  await q.reposo();
  assert.ok(bloqueado(q));
  assert.equal(q.session.getItem('engram-sesion'), null);
});

test('tras el bloqueo ninguna petición posterior manda la sesión', async () => {
  const p = await panelAbierto();
  p.reloj.avanzar(PLAZO);
  const antes = p.fetches.length;
  await assert.rejects(p.ctx.EngramPanelApi.fetchJSON('/mcp/health'));
  p.dispararVentana('keydown'); // tocar algo ya no desbloquea
  await assert.rejects(p.ctx.EngramPanelApi.fetchJSON('/mcp/health'));
  assert.equal(p.fetches.length, antes);
  assert.ok(bloqueado(p));
});

test('abrir de nuevo el panel con una dirección con vale lo desbloquea con normalidad', async () => {
  const p = await panelAbierto();
  p.reloj.avanzar(PLAZO);
  // Pestaña nueva (engram panel o la extensión): página recién cargada con su fragmento.
  const q = cargarPanel({ hash: '#vale=k2&carpetas=%2Fdos', responder: conCorpus });
  await q.reposo();
  await q.ctx.EngramPanelApi.fetchJSON('/mcp/health');
  const ultima = q.fetches[q.fetches.length - 1];
  assert.equal(ultima.opts.headers.Authorization, 'Bearer sesion-de-k2');
  assert.ok(!bloqueado(q));
  q.reloj.avanzar(25 * MIN - 1000);
  assert.ok(!bloqueado(q), 'el plazo cuenta desde la actividad guardada, no desde la carga');
});

test('en la misma pestaña bloqueada, una dirección con vale recarga la página para desbloquearla', async () => {
  const p = await panelAbierto();
  p.reloj.avanzar(PLAZO);
  p.ubicacion.hash = '#sparks';
  assert.equal(p.recargas.length, 0, 'un cambio de pestaña no recarga');
  p.ubicacion.hash = '#vale=k3';
  assert.equal(p.recargas.length, 1);
});

test('sin sesión no se arma ningún bloqueo', async () => {
  const p = cargarPanel({ hash: '' });
  await p.reposo();
  assert.equal(p.reloj.pendientes.length, 0);
});

test('Elemento del arnés: cuerpo disponible', () => {
  assert.ok(new Elemento('x') instanceof Elemento);
});

// ── Pestaña restaurada: el plazo cuenta desde la última actividad REAL guardada en sessionStorage ──
// Causa: el navegador restaura la pestaña con el sessionStorage (la sesión incluida) y el reloj en
// memoria arrancaba de cero, así que una pestaña abandonada días antes volvía desbloqueada.

const { RELOJ_INICIAL } = require('./arnes');
const MARCA = 'engram-ultima-actividad';

/** Pestaña restaurada: sin fragmento, con la sesión y la marca de actividad que guardó la vida anterior. */
const restaurada = (marca) => {
  const sesion = { 'engram-sesion': 'k1', 'engram-carpetas': '/uno' };
  if (marca !== undefined) sesion[MARCA] = String(marca);
  return cargarPanel({ hash: '', session: sesion, responder: conCorpus });
};

test('restaurada con el plazo vencido: se bloquea al cargar, sin pedir datos y sin sesión ni carpetas', async () => {
  const p = restaurada(RELOJ_INICIAL - PLAZO - 1);
  await p.reposo();
  assert.ok(bloqueado(p));
  assert.deepEqual(p.fetches.map((f) => f.url), ['/api/sesion/cerrar'], 'solo cierra la sesión');
  assert.deepEqual([...p.session.datos.keys()], [], 'ni sesión, ni carpetas, ni la marca');
  assert.equal(p.ctx.EngramPanelApi.carpetas().length, 0);
});

test('restaurada dentro del plazo: sigue abierta y el plazo cuenta desde la última actividad real', async () => {
  const p = restaurada(RELOJ_INICIAL - 20 * MIN);
  await p.reposo();
  assert.ok(!bloqueado(p));
  assert.equal(p.session.getItem('engram-sesion'), 'k1');
  p.reloj.avanzar(10 * MIN - 1000);
  assert.ok(!bloqueado(p), 'faltaban 10 minutos, no 30');
  p.reloj.avanzar(1000);
  assert.ok(bloqueado(p));
});

test('restaurada justo en el límite del plazo: bloqueada', async () => {
  const p = restaurada(RELOJ_INICIAL - PLAZO);
  await p.reposo();
  assert.ok(bloqueado(p));
});

test('apertura nueva con vale en la dirección: actividad nueva aunque quedara una marca vieja', async () => {
  const p = cargarPanel({ hash: '#vale=k2', session: { [MARCA]: String(RELOJ_INICIAL - 5 * PLAZO) }, responder: conCorpus });
  await p.reposo();
  assert.ok(!bloqueado(p));
  assert.equal(p.session.getItem(MARCA), String(RELOJ_INICIAL));
  p.reloj.avanzar(PLAZO - 1000);
  assert.ok(!bloqueado(p));
  p.reloj.avanzar(1000);
  assert.ok(bloqueado(p));
});

test('marca ausente, ilegible o en el futuro: se bloquea (no se puede probar que el plazo no venció)', async () => {
  const casos = [undefined, '', 'ayer', 'NaN', 'Infinity', '-1e999', '12abc', RELOJ_INICIAL + 1, RELOJ_INICIAL + 10 * 365 * 24 * 60 * MIN];
  for (const marca of casos) {
    const p = restaurada(marca);
    await p.reposo();
    assert.ok(bloqueado(p), 'marca ' + String(marca) + ' debía bloquear');
    assert.deepEqual(p.fetches.map((f) => f.url), ['/api/sesion/cerrar']);
    assert.equal(p.session.getItem('engram-sesion'), null);
  }
});

test('la marca se guarda con la actividad, pero como mucho una vez por intervalo', async () => {
  const p = await panelAbierto();
  const escrituras = [];
  const setItem = p.session.setItem;
  p.session.setItem = (k, v) => { if (k === MARCA) escrituras.push(v); setItem(k, v); };
  for (let i = 0; i < 200; i++) p.dispararVentana('pointermove'); // arrastrar el mapa
  assert.equal(escrituras.length, 0, 'dentro del intervalo no se reescribe');
  p.reloj.avanzar(11 * 1000);
  p.dispararVentana('pointermove');
  p.dispararVentana('pointermove');
  assert.equal(escrituras.length, 1);
  assert.equal(p.session.getItem(MARCA), String(RELOJ_INICIAL + 11 * 1000));
});

test('pestaña con actividad reciente guardada y recargada: el plazo cuenta desde esa actividad', async () => {
  const p = await panelAbierto();
  p.reloj.avanzar(20 * MIN);
  p.dispararVentana('keydown'); // escribe la marca (pasó más que el intervalo)
  const guardada = p.session.getItem(MARCA);
  assert.equal(guardada, String(RELOJ_INICIAL + 20 * MIN));
  const q = cargarPanel({ hash: '', hora: RELOJ_INICIAL + 25 * MIN, session: { 'engram-sesion': 'k1', [MARCA]: guardada }, responder: conCorpus });
  await q.reposo();
  assert.ok(!bloqueado(q));
  q.reloj.avanzar(25 * MIN - 1000);
  assert.ok(!bloqueado(q), 'el plazo cuenta desde la actividad guardada, no desde la carga');
});
