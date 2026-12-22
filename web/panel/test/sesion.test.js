'use strict';
// Pruebas de la sesión del Panel: canje único del vale, F5, latido solo con actividad real, y los
// nombres que comparten el panel y el demonio (rutas, campos y plazos), leídos de los dos lados.
// Ejecutar: node --test web/panel/test/*.test.js

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { cargarPanel, sesionAbierta, RAIZ_PANEL } = require('./arnes');

const MIN = 60 * 1000;
const LATIDO = '/api/sesion/latido';
const DEMONIO = path.join(RAIZ_PANEL, '..', '..', 'motor', 'src');
const leer = (...tramos) => fs.readFileSync(path.join(...tramos), 'utf8');

test('la dirección se limpia ANTES de canjear, y el vale va una sola vez en el cuerpo', async () => {
  const p = cargarPanel({ hash: '#vale=v1&carpetas=%2Fx' });
  // Sin esperar a nada: el canje ya ha salido y la barra ya estaba limpia.
  assert.deepEqual(p.reemplazos, ['/']);
  const [canje] = p.peticionesA('/api/sesion');
  assert.equal(canje.hashAlSalir, '', 'la barra llevaba todavía el vale');
  assert.equal(canje.opts.method, 'POST');
  assert.equal(canje.opts.headers['Content-Type'], 'application/json');
  assert.deepEqual(JSON.parse(canje.opts.body), { vale: 'v1' });
  p.ubicacion.hash = '#sparks';
  await p.reposo();
  await p.ctx.EngramPanelApi.fetchJSON('/mcp/health');
  assert.equal(p.peticionesA('/api/sesion').length, 1, 'un segundo canje revocaría la sesión');
  assert.ok(p.fetches.slice(1).every((f) => !f.url.includes('v1') && f.opts.headers.Authorization === 'Bearer sesion-de-v1'));
});

test('ninguna petición a la API sale antes de tener la sesión', () => {
  const p = cargarPanel({ hash: '#vale=v1' });
  assert.deepEqual(p.fetches.map((f) => f.url), ['/api/sesion']);
});

test('F5: la recarga sigue dentro con la sesión guardada, sin canjear nada', async () => {
  const p = cargarPanel({ hash: '#vale=v1' });
  await p.reposo();
  const q = cargarPanel({ hash: p.ubicacion.hash, session: Object.fromEntries(p.session.datos) });
  await q.reposo();
  assert.equal(q.peticionesA('/api/sesion').length, 0);
  assert.equal(q.elemento('banner-error').textContent, '');
  assert.ok(q.fetches.length > 0 && q.fetches.every((f) => f.opts.headers.Authorization === 'Bearer sesion-de-v1'));
});

test('un vale que no sirve: se dice con las palabras del demonio, no se reintenta y no se pide nada más', async () => {
  const motivo = 'Este enlace ya se ha usado o ha caducado. Vuelve a abrir el panel con engram panel o desde la extensión.';
  const p = cargarPanel({ hash: '#vale=v1', canje: { status: 401, json: { error: motivo, isError: true } } });
  await p.reposo();
  assert.equal(p.elemento('banner-error').textContent, 'Error: ' + motivo);
  await assert.rejects(p.ctx.EngramPanelApi.fetchJSON('/api/mapa'), { message: motivo });
  assert.deepEqual(p.fetches.map((f) => f.url), ['/api/sesion']);
  assert.equal(p.session.getItem('engram-sesion'), null);
});

test('un canje que se queda sin respuesta tampoco se reintenta', async () => {
  const p = cargarPanel({ hash: '#vale=v1', sinRed: true });
  await p.reposo();
  p.dispararVentana('pointerdown');
  await assert.rejects(p.ctx.EngramPanelApi.fetchJSON('/mcp/health'), /No se ha podido abrir la sesión/);
  assert.equal(p.peticionesA('/api/sesion').length, 1);
});

test('una apertura nueva en una pestaña con sesión cierra la que tenía', async () => {
  const p = cargarPanel({ hash: '#vale=v2', session: sesionAbierta('vieja') });
  await p.reposo();
  assert.deepEqual(p.peticionesA('/api/sesion/cerrar').map((f) => f.opts.headers.Authorization), ['Bearer vieja']);
  assert.equal(p.session.getItem('engram-sesion'), 'sesion-de-v2');
});

test('otra dirección con vale en una pestaña abierta la recarga para empezar de cero', async () => {
  const p = cargarPanel({ session: sesionAbierta('k') });
  p.ubicacion.hash = '#vale=v3';
  assert.equal(p.recargas.length, 1);
});

test('si el panel se bloquea durante el canje, la sesión recién abierta se cierra', async () => {
  const p = cargarPanel({ hash: '#vale=v1' });
  p.reloj.avanzar(30 * MIN);
  await p.reposo();
  assert.deepEqual(p.peticionesA('/api/sesion/cerrar').map((f) => f.opts.headers.Authorization), ['Bearer sesion-de-v1']);
  assert.equal(p.session.getItem('engram-sesion'), null);
});

test('sin sesión ni vale no se toca la red y se explica cómo abrir', async () => {
  const p = cargarPanel({ hash: '' });
  await p.reposo();
  assert.equal(p.fetches.length, 0);
  assert.match(p.elemento('banner-error').textContent, /engram panel o desde la extensión/);
});

test('latido: solo con actividad real y como mucho uno cada 5 minutos', async () => {
  const p = cargarPanel({ session: sesionAbierta('k') });
  await p.reposo();
  const mover = async () => { for (let i = 0; i < 20; i++) p.dispararVentana('pointermove'); await p.reposo(); };
  await mover();
  p.reloj.avanzar(5 * MIN - 1);
  await mover();
  assert.equal(p.peticionesA(LATIDO).length, 0, 'todavía no toca');
  p.reloj.avanzar(1);
  await p.reposo();
  assert.equal(p.peticionesA(LATIDO).length, 0, 'el tiempo solo no es actividad');
  await mover();
  assert.equal(p.peticionesA(LATIDO).length, 1);
  assert.equal(p.peticionesA(LATIDO)[0].opts.headers.Authorization, 'Bearer k');
  // Una petición de datos ya cuenta como señal: retrasa el latido.
  p.reloj.avanzar(4 * MIN);
  await p.ctx.EngramPanelApi.fetchJSON('/mcp/health');
  p.reloj.avanzar(4 * MIN);
  await mover();
  assert.equal(p.peticionesA(LATIDO).length, 1);
  p.reloj.avanzar(1 * MIN);
  await mover();
  assert.equal(p.peticionesA(LATIDO).length, 2);
});

test('las rutas y los campos son los mismos en el panel y en el demonio', () => {
  const panel = leer(RAIZ_PANEL, 'panel-sesion.js');
  const rutas = leer(DEMONIO, 'demonio', 'rest', 'rutas', 'sesion.rs');
  const reparto = leer(DEMONIO, 'demonio', 'rest', 'rutas', 'mod.rs');
  assert.match(panel, /RUTA_CANJE = '\/api\/sesion';/);
  assert.match(rutas, /const RUTA: &str = "\/api\/sesion";/);
  for (const ruta of [LATIDO, '/api/sesion/cerrar']) {
    assert.ok(panel.includes("'" + ruta + "'") && reparto.includes('(MetodoHttp::Post, "' + ruta + '")'), ruta);
  }
  assert.ok(panel.includes('{ vale: vale }') && rutas.includes('.campo("vale")'), 'campo del vale');
  assert.ok(panel.includes('r.sesion') && rutas.includes('objeto([("sesion",'), 'campo de la sesión');
  // La forma de la dirección: la compone la orden y la leen los dos primeros módulos del panel.
  const orden = leer(DEMONIO, 'consola', 'panel.rs');
  const { EngramPanelMapa } = cargarPanel().ctx;
  assert.ok(orden.includes('format!("{}#vale={}"') && orden.includes('push_str("&carpetas=")'));
  const f = EngramPanelMapa.leerFragmento('#vale=ab&carpetas=%2Fx');
  assert.deepEqual([f.vale, [...f.carpetas]], ['ab', ['/x']]);
});

test('el demonio espera más de lo que el panel puede tardar en dar señales', () => {
  const accesos = leer(DEMONIO, 'demonio', 'accesos.rs');
  const inactividad = accesos.match(/INACTIVIDAD_DE_SESION: Duration = Duration::from_secs\((\d+) \* 60\)/);
  assert.ok(inactividad, 'no se encontró el plazo del demonio');
  const { EngramPanelBloqueo, EngramPanelSesion } = cargarPanel().ctx;
  assert.equal(EngramPanelSesion.INTERVALO_LATIDO_MS, 5 * MIN);
  assert.ok(EngramPanelBloqueo.PLAZO_INACTIVIDAD_MS + EngramPanelSesion.INTERVALO_LATIDO_MS <= Number(inactividad[1]) * MIN);
});
