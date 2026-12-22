'use strict';
// Pruebas de la sesión del Panel: canje único del vale, F5, latido solo con actividad real, y los
// nombres que comparten el panel y el demonio (rutas, campos y plazos), leídos de los dos lados.
// Ejecutar: node --test web/panel/test/*.test.js

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { cargarPanel, crearReloj, sesionAbierta, RAIZ_PANEL, RELOJ_INICIAL } = require('./arnes');
const { crear } = require('../panel-sesion');

const MIN = 60 * 1000;
const LATIDO = '/api/sesion/latido';
const DEMONIO = path.join(RAIZ_PANEL, '..', '..', 'motor', 'src');
const leer = (...tramos) => fs.readFileSync(path.join(...tramos), 'utf8');
const NO_SIRVE = { status: 401, json: { error: 'Este enlace ya se ha usado o ha caducado.', isError: true } };
const reposo = () => new Promise((r) => setImmediate(r));

/**
 * La sesión sola, con una red en la que cada respuesta llega cuando la prueba la da:
 * `salidas[i].responder(estado, json)` o `salidas[i].fallar()`.
 */
function sesionSola({ vale = null, guardada = 'k' } = {}) {
  const reloj = crearReloj();
  const salidas = [];
  const almacen = { clave: guardada, getItem() { return this.clave; }, setItem(_k, v) { this.clave = v; }, removeItem() { this.clave = null; } };
  const fetch = (url, opts) => new Promise((ok, mal) => {
    salidas.push({
      url, clave: (opts.headers.Authorization || '').replace('Bearer ', ''),
      responder: (status, json) => { ok({ ok: status < 300, status, json: async () => json }); return reposo(); },
      fallar: () => { mal(new Error('sin red')); return reposo(); }
    });
  });
  const ventana = { fetch, Date: { now: () => reloj.t }, setTimeout: reloj.setTimeout };
  const sesion = crear({ ventana, almacen: () => almacen, vale, anteriorVigente: true });
  return { sesion, reloj, almacen, salidas, latidos: () => salidas.filter((s) => s.url === LATIDO) };
}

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

const cierres = (p) => p.peticionesA('/api/sesion/cerrar').map((f) => f.opts.headers.Authorization);

test('una apertura nueva en una pestaña con sesión cierra la que tenía, pero cuando ya hay otra', async () => {
  const p = cargarPanel({ hash: '#vale=v2', session: sesionAbierta('vieja') });
  assert.deepEqual(p.fetches.map((f) => f.url), ['/api/sesion'], 'todavía no se sabe si el vale sirve');
  assert.equal(p.session.getItem('engram-sesion'), 'vieja');
  await p.reposo();
  assert.deepEqual(cierres(p), ['Bearer vieja']);
  assert.equal(p.session.getItem('engram-sesion'), 'sesion-de-v2');
  assert.ok(p.fetches.slice(1).every((f) => f.url === '/api/sesion/cerrar' || f.opts.headers.Authorization === 'Bearer sesion-de-v2'));
});

test('con un vale que no sirve se sigue con la sesión que ya tenía la pestaña', async () => {
  for (const canje of [NO_SIRVE, { status: 500, json: {} }, { json: {} }]) {
    const p = cargarPanel({ hash: '#vale=gastado', session: sesionAbierta('vieja'), canje });
    await p.reposo();
    assert.deepEqual(cierres(p), []);
    assert.equal(p.session.getItem('engram-sesion'), 'vieja');
    assert.equal(p.elemento('banner-error').textContent, '');
    assert.ok(p.fetches.length > 1 && p.fetches.slice(1).every((f) => f.opts.headers.Authorization === 'Bearer vieja'));
  }
});

test('una sesión que el bloqueo ya no dejaría recuperar no vuelve por presentar un vale que no sirve', async () => {
  const vencida = { 'engram-sesion': 'vieja', 'engram-ultima-actividad': String(RELOJ_INICIAL - 30 * MIN) };
  for (const session of [vencida, { 'engram-sesion': 'vieja' }]) {
    const p = cargarPanel({ hash: '#vale=gastado', session, canje: NO_SIRVE });
    await p.reposo();
    assert.deepEqual(cierres(p), ['Bearer vieja']);
    assert.equal(p.session.getItem('engram-sesion'), null);
    assert.match(p.elemento('banner-error').textContent, /ya se ha usado o ha caducado/);
    assert.equal(p.fetches.length, 2, 'el canje y el cierre');
  }
});

test('otra dirección con vale en una pestaña abierta la recarga para empezar de cero', async () => {
  const p = cargarPanel({ session: sesionAbierta('k') });
  p.ubicacion.hash = '#vale=v3';
  assert.equal(p.recargas.length, 1);
});

test('si el panel se bloquea durante el canje, la sesión recién abierta se cierra', async () => {
  const p = cargarPanel({ hash: '#vale=v1', session: sesionAbierta('vieja') });
  assert.ok(p.ctx.sesion.hay());
  p.reloj.avanzar(30 * MIN);
  assert.equal(p.ctx.sesion.hay(), false, 'cerrada, aunque el canje siga en marcha');
  // El bloqueo ha vaciado la página: el rechazo no debe acabar en un fallo por no encontrar el aviso.
  const buscar = p.ctx.document.getElementById;
  p.ctx.document.getElementById = (id) => (id === 'banner-error' ? null : buscar(id));
  await assert.rejects(p.ctx.sesion.abierta, /no tiene una sesión abierta/);
  await p.reposo();
  assert.deepEqual(cierres(p), ['Bearer vieja', 'Bearer sesion-de-v1']);
  assert.equal(p.session.getItem('engram-sesion'), null);
  assert.equal(p.ctx.sesion.hay(), false);
});

test('un 401 olvida la clave que se mandó, no otra que haya ocupado su sitio', async () => {
  for (const [enElAlmacen, queda] of [['k', null], ['otra', 'otra']]) {
    const s = sesionSola();
    const peticion = assert.rejects(s.sesion.pedir('/api/mapa'), /ha caducado/);
    await reposo();
    s.almacen.clave = enElAlmacen;
    await s.salidas[0].responder(401, {});
    await peticion;
    assert.equal(s.almacen.clave, queda);
    assert.equal(s.sesion.hay(), false, 'esta página se queda sin sesión en los dos casos');
  }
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

test('latido: una sesión recuperada tras F5 no da por reciente su último contacto', async () => {
  const s = sesionSola();
  s.sesion.actividad();
  await reposo();
  assert.deepEqual(s.salidas.map((x) => [x.url, x.clave]), [[LATIDO, 'k']]);
});

test('latido: la sesión recién abierta sí cuenta como contacto', async () => {
  const s = sesionSola({ vale: 'v', guardada: null });
  s.sesion.actividad();
  await s.salidas[0].responder(200, { sesion: 'nueva' });
  s.reloj.saltar(5 * MIN - 1);
  s.sesion.actividad();
  await reposo();
  assert.equal(s.latidos().length, 0);
  s.reloj.saltar(1);
  s.sesion.actividad();
  await reposo();
  assert.equal(s.latidos().length, 1);
});

test('latido: uno solo en marcha, y hasta que el demonio no lo atiende no cuenta', async () => {
  const s = sesionSola();
  const mover = async () => { for (let i = 0; i < 5; i++) s.sesion.actividad(); await reposo(); };
  await mover();
  s.reloj.saltar(6 * MIN);
  await mover();
  assert.equal(s.latidos().length, 1, 'el primero no ha vuelto');
  // Vuelve bien, pero cuenta desde que salió, hace 6 minutos: ya toca otro.
  await s.latidos()[0].responder(204, null);
  await mover();
  assert.equal(s.latidos().length, 2);
  // Falla: se reintenta a los 10 segundos, no con cada evento ni a los 5 minutos.
  for (const fallo of [(x) => x.responder(500, {}), (x) => x.fallar()]) {
    const antes = s.latidos().length;
    await fallo(s.latidos()[antes - 1]);
    s.reloj.avanzar(10 * 1000 - 1);
    await mover();
    assert.equal(s.latidos().length, antes, 'dentro de la pausa');
    s.reloj.avanzar(1);
    await mover();
    assert.equal(s.latidos().length, antes + 1);
  }
  await s.latidos()[s.latidos().length - 1].responder(204, null);
  const alDia = s.latidos().length;
  await mover();
  assert.equal(s.latidos().length, alDia);
});

test('latido: un reloj que retrocede no lo bloquea', async () => {
  const s = sesionSola();
  const peticion = s.sesion.pedir('/mcp/health');
  await reposo();
  await s.salidas[0].responder(200, {});
  await peticion;
  s.sesion.actividad();
  await reposo();
  assert.equal(s.latidos().length, 0, 'acaba de responder');
  s.reloj.saltar(-60 * MIN);
  s.sesion.actividad();
  await reposo();
  assert.equal(s.latidos().length, 1);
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

test('solo el fallo de red se marca como sin respuesta: un error del demonio es una respuesta', async () => {
  const red = sesionSola();
  const sinRed = red.sesion.pedir('/api/mapa').then(assert.fail, (e) => e);
  await reposo();
  await red.salidas[0].fallar();
  assert.equal((await sinRed).sinRespuesta, true);

  const demonio = sesionSola();
  const conError = demonio.sesion.pedir('/api/mapa').then(assert.fail, (e) => e);
  await reposo();
  await demonio.salidas[0].responder(500, { error: 'roto', isError: true });
  assert.equal((await conError).sinRespuesta, undefined);

  const usado = sesionSola({ vale: 'v1', guardada: null });
  const gastado = usado.sesion.pedir('/api/mapa').then(assert.fail, (e) => e);
  await usado.salidas[0].responder(NO_SIRVE.status, NO_SIRVE.json);
  assert.equal((await gastado).sinRespuesta, undefined);

  const canje = sesionSola({ vale: 'v1', guardada: null });
  const sinCanje = canje.sesion.pedir('/api/mapa').then(assert.fail, (e) => e);
  await canje.salidas[0].fallar();
  assert.equal((await sinCanje).sinRespuesta, true);
});
