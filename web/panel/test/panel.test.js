'use strict';
// Pruebas del Panel local (criterios 7, 8, 10, 12 de la especificación del mapa en el panel):
// enrutado por hash con Mapa primera, listado de Sparks perezoso, localizar un Spark desde el mapa
// y recogida del vale y las carpetas del fragmento. Corren sin navegador sobre el arnés de dobles.
// Ejecutar: node --test web/panel/test/*.test.js

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { cargarPanel, sesionAbierta, RAIZ_PANEL, SCRIPTS_PANEL } = require('./arnes');

const PESTANAS = ['mapa', 'sparks', 'pendientes', 'preferencias', 'config', 'estado'];

/** Qué pestañas tienen su sección visible. */
function visibles(p) {
  return PESTANAS.filter((t) => !p.elemento('tab-' + t).hidden);
}

const CORPUS = [
  { id: 7, trigger: 'siete', type: 'memory', topic: 'a', project_scope: 'p1' },
  { id: 42, trigger: 'cuarenta y dos', type: 'memory', topic: 'b', project_scope: 'p2', lesson: 'l', evidence: 'e' },
  { id: 99, trigger: 'una preferencia', type: 'preference', topic: 'c' }
];
const conCorpus = (url) => (url.indexOf('/mcp/list_memories') === 0 ? { json: { memories: CORPUS } } : { json: {} });

test('criterio 7: sin hash, o con uno desconocido o solo con el vale, se ve la pestaña Mapa', async () => {
  for (const hash of ['', '#', '#nada', '#vale=abc', '#vale=abc&carpetas=%2Fx']) {
    const p = cargarPanel({ hash });
    await p.reposo();
    assert.deepEqual(visibles(p), ['mapa'], 'hash ' + JSON.stringify(hash));
    assert.ok(p.elemento('pestana-mapa').classList.contains('activa'));
    assert.ok(!p.elemento('pestana-sparks').classList.contains('activa'));
  }
});

test('criterio 7: los enlaces guardados a cada pestaña siguen llevando a ella', async () => {
  for (const [hash, pestana] of [['#sparks', 'sparks'], ['#pendientes', 'pendientes'], ['#preferencias', 'preferencias'], ['#config', 'config'],
    ['#estado/daemon', 'estado'], ['#estado', 'estado'], ['#mapa', 'mapa']]) {
    const p = cargarPanel({ hash });
    await p.reposo();
    assert.deepEqual(visibles(p), [pestana], hash);
  }
});

test('criterio 7: cambiar el hash en caliente cambia de pestaña', async () => {
  const p = cargarPanel({ hash: '' });
  p.ubicacion.hash = '#config';
  assert.deepEqual(visibles(p), ['config']);
  p.ubicacion.hash = '#mapa';
  assert.deepEqual(visibles(p), ['mapa']);
});

test('criterio 8: al arrancar en el mapa no se pide list_memories; se pide al entrar en Sparks', async () => {
  const p = cargarPanel({ hash: '', session: sesionAbierta('k'), responder: conCorpus });
  await p.reposo();
  assert.equal(p.peticionesListado().length, 0);
  p.ubicacion.hash = '#sparks';
  await p.reposo();
  assert.equal(p.peticionesListado().length, 1);
  // Volver a entrar no repite la carga: el listado ya está en memoria.
  p.ubicacion.hash = '#mapa';
  p.ubicacion.hash = '#sparks';
  await p.reposo();
  assert.equal(p.peticionesListado().length, 1);
});

test('criterio 8: un enlace directo a #sparks carga el listado una sola vez', async () => {
  const p = cargarPanel({ hash: '#sparks', session: sesionAbierta('k'), responder: conCorpus });
  await p.reposo();
  assert.equal(p.peticionesListado().length, 1);
  assert.equal(p.ctx.sparks.length, 2); // la preferencia no entra en el listado
});

test('criterio 8: si la carga del listado falla, se avisa y entrar de nuevo la reintenta', async () => {
  let falla = true;
  const p = cargarPanel({
    hash: '#sparks',
    session: sesionAbierta('k'),
    responder: (url) => (url.indexOf('/mcp/list_memories') === 0 ? (falla ? { status: 500, json: { error: 'roto' } } : { json: { memories: CORPUS } }) : { json: {} })
  });
  await p.reposo();
  assert.match(p.elemento('banner-error').textContent, /No se pudo cargar el corpus/);
  falla = false;
  p.ubicacion.hash = '#mapa';
  p.ubicacion.hash = '#sparks';
  await p.reposo();
  assert.equal(p.ctx.sparks.length, 2);
});

test('el marco del mapa se crea al entrar por primera vez y se conserva al cambiar de pestaña', async () => {
  const p = cargarPanel({ hash: '#config', session: sesionAbierta('k') });
  await p.reposo();
  const marcos = () => p.creados.filter((e) => e.tagName === 'IFRAME');
  assert.equal(marcos().length, 0, 'no se crea mientras no se entra en Mapa');
  p.ubicacion.hash = '#mapa';
  assert.equal(marcos().length, 1);
  assert.equal(marcos()[0].src, '/panel/mapa/');
  p.ubicacion.hash = '#sparks';
  p.ubicacion.hash = '#mapa';
  assert.equal(marcos().length, 1, 'volver al mapa no lo recrea (no recarga el mapa)');
  assert.ok(p.elemento('mapa-contenedor').children.includes(marcos()[0]));
});

test('criterio 10: pulsar un punto lleva a Sparks con ese número localizado y un enlace para volver', async () => {
  const p = cargarPanel({ hash: '', session: sesionAbierta('k'), responder: conCorpus });
  await p.reposo();
  p.ctx.EngramPanelApi.abrirSpark(42);
  await p.reposo();
  assert.deepEqual(visibles(p), ['sparks']);
  assert.deepEqual(p.ctx.filtrados().map((s) => s.id), [42]);
  assert.equal(p.ctx.expandedId, 42);
  assert.equal(p.elemento('sparks-localizado').hidden, false);
  assert.match(p.elemento('sparks-localizado-texto').textContent, /42/);
  // El enlace de vuelta es un <a href="#mapa"> de la página (lo gobierna el hash, sin código).
  const html = fs.readFileSync(path.join(RAIZ_PANEL, 'index.html'), 'utf8');
  assert.match(html, /id="sparks-volver" href="#mapa"/);
  assert.equal(p.peticionesListado().length, 1);
});

test('criterio 10: volver al mapa regresa sin recrear el marco; el localizado se quita con «Ver todos»', async () => {
  const p = cargarPanel({ hash: '', session: sesionAbierta('k'), responder: conCorpus });
  await p.reposo();
  const marcos = () => p.creados.filter((e) => e.tagName === 'IFRAME');
  const marco = marcos()[0];
  p.ctx.EngramPanelApi.abrirSpark(7);
  await p.reposo();
  p.ubicacion.hash = '#mapa'; // lo que hace el enlace «Volver al mapa»
  assert.deepEqual(visibles(p), ['mapa']);
  assert.equal(marcos().length, 1);
  assert.equal(marcos()[0], marco);
  // El listado sigue localizado hasta que el usuario lo suelte.
  p.ubicacion.hash = '#sparks';
  assert.deepEqual(p.ctx.filtrados().map((s) => s.id), [7]);
  p.elemento('sparks-ver-todos').disparar('click');
  assert.deepEqual(p.ctx.filtrados().map((s) => s.id), [7, 42]);
  assert.equal(p.elemento('sparks-localizado').hidden, true);
});

test('criterio 10: escribir en un filtro suelta el Spark localizado', async () => {
  const p = cargarPanel({ hash: '', session: sesionAbierta('k'), responder: conCorpus });
  await p.reposo();
  p.ctx.EngramPanelApi.abrirSpark(42);
  await p.reposo();
  p.elemento('busqueda').value = 'siete';
  p.elemento('busqueda').disparar('input');
  assert.deepEqual(p.ctx.filtrados().map((s) => s.id), [7]);
  assert.equal(p.elemento('sparks-localizado').hidden, true);
});

test('criterio 10: un Spark que no está en el listado se dice, no se deja la pestaña vacía en silencio', async () => {
  const p = cargarPanel({ hash: '', session: sesionAbierta('k'), responder: conCorpus });
  await p.reposo();
  p.ctx.EngramPanelApi.abrirSpark(99); // es una preferencia: no está en el listado de Sparks
  await p.reposo();
  assert.equal(p.elemento('sparks-localizado').hidden, false);
  assert.match(p.elemento('sparks-localizado-texto').textContent, /99/);
  assert.match(p.elemento('sparks-localizado-texto').textContent, /no está/i);
  assert.deepEqual(p.ctx.filtrados().map((s) => s.id), []);
});

test('criterio 12: el vale y las carpetas del fragmento se retiran de la barra; se guardan las carpetas y la sesión, no el vale', async () => {
  const p = cargarPanel({ hash: '#vale=abc123&carpetas=%2Funo%20dos&carpetas=D%3A%5Cotra' });
  await p.reposo();
  assert.deepEqual(p.reemplazos, ['/'], 'se borra el fragmento entero');
  assert.equal(p.ubicacion.hash, '');
  assert.equal(p.session.getItem('engram-sesion'), 'sesion-de-abc123');
  assert.deepEqual(p.ctx.EngramPanelApi.carpetas(), ['/uno dos', 'D:\\otra']);
  // Recargar (F5): sin fragmento, todo sale de sessionStorage.
  const q = cargarPanel({ hash: '', session: Object.fromEntries(p.session.datos) });
  assert.deepEqual(q.ctx.EngramPanelApi.carpetas(), ['/uno dos', 'D:\\otra']);
});

test('criterio 12: una dirección sin carpetas no deja ninguna', async () => {
  const p = cargarPanel({ hash: '#vale=solo', session: { 'engram-carpetas': '["/vieja"]' } });
  assert.deepEqual(p.ctx.EngramPanelApi.carpetas(), []);
});

test('criterio 12: carpetas mal formadas se ignoran sin tumbar el panel', async () => {
  const p = cargarPanel({ hash: '#vale=k&carpetas=%E0%A4%A&carpetas=&carpetas=%2Fbuena&basura&carpetas' });
  await p.reposo();
  assert.deepEqual(p.ctx.EngramPanelApi.carpetas(), ['/buena']);
  assert.equal(p.session.getItem('engram-sesion'), 'sesion-de-k');
});

test('criterio 12: la sesión que ya no vale (401) se olvida y las carpetas se conservan', async () => {
  const p = cargarPanel({ hash: '#vale=k&carpetas=%2Fx', responder: () => ({ status: 401, json: {} }) });
  await assert.rejects(() => p.ctx.EngramPanelApi.fetchJSON('/api/mapa'), /no tiene una sesión abierta o ha caducado/);
  assert.equal(p.session.getItem('engram-sesion'), null);
  assert.deepEqual(p.ctx.EngramPanelApi.carpetas(), ['/x']);
});

test('ni el vale ni la sesión se escriben en el almacén local ni en la barra', async () => {
  const p = cargarPanel({ hash: '#vale=secreta&carpetas=%2Fx' });
  await p.reposo();
  assert.equal([...p.local.datos.values()].some((v) => v.includes('secreta')), false);
  assert.ok(p.reemplazos.every((u) => !u.includes('secreta')));
});

test('la API del panel para el anfitrión web manda la sesión en la cabecera', async () => {
  const p = cargarPanel({ hash: '#vale=k1', responder: () => ({ json: { ok: 1 } }) });
  const r = await p.ctx.EngramPanelApi.fetchJSON('/api/mapa', { method: 'POST', body: '{}' });
  assert.deepEqual(r, { ok: 1 });
  const f = p.fetches.find((x) => x.url === '/api/mapa');
  assert.equal(f.opts.headers.Authorization, 'Bearer sesion-de-k1');
});

test('la barra de pestañas de index.html abre con Mapa y el resto sigue en su orden', () => {
  const html = fs.readFileSync(path.join(RAIZ_PANEL, 'index.html'), 'utf8');
  const enlaces = [...html.matchAll(/<a href="#(\w+)" class="pestana"/g)].map((m) => m[1]);
  assert.deepEqual(enlaces, PESTANAS);
  const scripts = [...html.matchAll(/<script src="\/panel\/([^"]+)"><\/script>/g)].map((m) => m[1]);
  assert.deepEqual(scripts, SCRIPTS_PANEL, 'el arnés carga lo mismo que la página, y en su orden');
});

test('todo id que panel.js y panel-mapa.js buscan por nombre existe en index.html (el arnés los inventaría)', () => {
  const html = fs.readFileSync(path.join(RAIZ_PANEL, 'index.html'), 'utf8');
  const enHtml = new Set([...html.matchAll(/\bid="([^"]+)"/g)].map((m) => m[1]));
  // Los de pestaña los compone panel.js con `'tab-' + nombre`: el literal no se ve, se comprueban aparte.
  for (const t of PESTANAS) {
    assert.ok(enHtml.has('tab-' + t) && enHtml.has('pestana-' + t), 'falta la pestaña ' + t);
  }
  for (const fichero of ['panel.js', 'panel-mapa.js', 'panel-pendientes.js']) {
    const fuente = fs.readFileSync(path.join(RAIZ_PANEL, fichero), 'utf8');
    for (const m of fuente.matchAll(/\$\('([\w-]+)'\)/g)) {
      assert.ok(enHtml.has(m[1]), fichero + ' busca #' + m[1] + ' y index.html no lo tiene');
    }
  }
});
