'use strict';
// Tarjeta «Tráfico» de la Colmena. Las lecturas son las del fichero que las pruebas del motor
// comparan con el demonio de verdad (nombres fijados en los dos lados).
// Ejecutar: node --test web/panel/test/*.test.js

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { cargarPanel, sesionAbierta, Elemento } = require('./arnes');

const FRONTERA = JSON.parse(fs.readFileSync(
  path.join(__dirname, '..', '..', '..', 'motor', 'tests', 'datos', 'trafico_para_interfaces.json'), 'utf8'));

const lectura = (dias) => JSON.parse(JSON.stringify(FRONTERA.lecturas[dias]));
const RUTA = '/api/hive/trafico?dias=';

/** Deja asentarse las cadenas de promesas de una carga. */
const reposar = async (p) => { await p.reposo(); await p.reposo(); };

async function montar(opciones) {
  const o = opciones || {};
  const p = cargarPanel({
    hash: '#estado/colmena',
    session: sesionAbierta('k'),
    responder: (url) => {
      if (url === '/api/hive/status') return { json: { estado: o.estado || 'alta' } };
      if (url.indexOf(RUTA) !== 0) return { json: {} };
      const dias = url.slice(RUTA.length);
      return o.trafico ? o.trafico(dias) : { json: lectura(dias) };
    }
  });
  await reposar(p);
  return p;
}

async function elegir(p, dias) {
  p.elemento('trafico-periodo-' + dias).disparar('click');
  await reposar(p);
}

const todos = (n, filtro) => (filtro(n) ? [n] : []).concat(...n.children.map((h) => todos(h, filtro)));
const porClase = (n, clase) => todos(n, (x) => x.className === clase || x.getAttribute('class') === clase);
const porEtiqueta = (n, etiqueta) => todos(n, (x) => x.tagName === etiqueta);
const textos = (nodos) => nodos.map((n) => n.textContent);
const cuerpo = (p) => p.elemento('trafico-cuerpo');
const graficas = (p) => porEtiqueta(cuerpo(p), 'svg');
const titulos = (svg) => textos(porEtiqueta(svg, 'title'));
const tarjetas = (p) => porClase(cuerpo(p), 'metrica').map((m) => textos(m.children));
const nota = (p) => textos(porClase(cuerpo(p), 'trafico-nota')).join('');
const perdidas = (p) => porClase(cuerpo(p), 'estado-dato').map((d) => textos(d.children));
/** Alto en unidades del dibujo, sacado del trazo: base menos el punto más alto. */
const alturas = (svg) => porClase(svg, 'trafico-barra').map((b) => {
  const [, base, lateral, radio] = /^M[^,]+,([\d.]+)V([\d.]+)q0,-([\d.]+)/.exec(b.getAttribute('d')).map(Number);
  return base - (lateral - radio);
});

test('al entrar pide 7 días y pinta las cifras del contrato', async () => {
  const p = await montar();
  assert.equal(p.peticionesA(RUTA + '7').length, 1);
  assert.equal(p.elemento('trafico-tarjeta').hidden, false);
  assert.deepEqual(tarjetas(p), [
    ['65', 'preguntas enviadas', '21 con respuesta'],
    ['38', 'memorias recibidas', 'de 3 compañeros'],
    ['26', 'preguntas recibidas', '14 las pudiste contestar'],
    ['29', 'memorias entregadas', 'a 2 compañeros']
  ]);
  assert.deepEqual(textos(porEtiqueta(cuerpo(p), 'H3')), ['Lo que pides a tus compañeros', 'Lo que das']);
  assert.deepEqual(perdidas(p), [
    ['Preguntas que no salieron por falta de conexión', '2'],
    ['Entregas cortadas a medias', '1'],
    ['Preguntas recibidas que no se pudieron atender', '0']
  ]);
  assert.equal(nota(p), '');
});

test('hasta 12 barras: cifra y etiqueta en cada una, título con el día y lectura completa', async () => {
  const p = await montar();
  const [enviadas, recibidas] = graficas(p);
  assert.deepEqual(textos(porClase(enviadas, 'trafico-valor')), ['9', '14', '6', '0', '11', '17', '8']);
  assert.deepEqual(textos(porClase(enviadas, 'trafico-dia')), ['sáb 19', 'dom 20', 'lun 21', 'mar 22', 'mié 23', 'jue 24', 'hoy']);
  assert.equal(titulos(enviadas)[0], 'sábado 19 de diciembre de 2026: 9');
  assert.equal(porClase(enviadas, 'trafico-zona').length, 7);
  assert.equal(enviadas.getAttribute('role'), 'img');
  const hablado = recibidas.getAttribute('aria-label');
  assert.match(hablado, /^Preguntas recibidas por día: sábado 19 de diciembre de 2026, 3; /);
  assert.equal(hablado.split('; ').length, 7);
  assert.deepEqual(textos(porEtiqueta(cuerpo(p), 'FIGCAPTION')),
    ['Preguntas enviadas por día', 'Preguntas recibidas por día']);
});

test('las dos gráficas comparten escala y un cero no pinta barra', async () => {
  const p = await montar();
  const [enviadas, recibidas] = graficas(p).map(alturas);
  assert.equal(enviadas.length, 6);
  // 17 es el máximo de las dos: el 11 de «mié 23» mide lo mismo en ambas y el máximo de abajo no llena.
  assert.equal(recibidas[3], enviadas[3]);
  assert.ok(Math.max(...recibidas) < Math.max(...enviadas));
});

test('más de 12 barras: una sola cifra y una etiqueta de cada 5 contando desde hoy', async () => {
  const p = await montar();
  await elegir(p, '30');
  const [enviadas] = graficas(p);
  assert.equal(porClase(enviadas, 'trafico-zona').length, 30);
  assert.deepEqual(textos(porClase(enviadas, 'trafico-valor')), ['17']);
  assert.deepEqual(textos(porClase(enviadas, 'trafico-dia')), ['lun 30', 'sáb 5', 'jue 10', 'mar 15', 'dom 20', 'hoy']);
});

test('con dos máximos iguales la cifra va sobre el último', async () => {
  const d = lectura('30');
  d.serie[2].enviadas = 17;
  const p = await montar({ trafico: () => ({ json: d }) });
  const [enviadas] = graficas(p);
  const conCifra = porEtiqueta(enviadas, 'g').filter((g) => porClase(g, 'trafico-valor').length);
  assert.deepEqual(conCifra.map((g) => titulos(g)[0]), ['jueves 24 de diciembre de 2026: 17']);
});

test('«Todo» por meses, con la nota de desde cuándo se cuenta', async () => {
  const p = await montar();
  await elegir(p, 'todo');
  const [enviadas, recibidas] = graficas(p);
  assert.deepEqual(textos(porClase(enviadas, 'trafico-dia')), ['sep', 'oct', 'nov', 'dic']);
  assert.deepEqual(textos(porClase(recibidas, 'trafico-valor')), ['5', '0', '0', '26']);
  assert.equal(titulos(enviadas)[0], 'septiembre de 2026: 0');
  assert.equal(textos(porEtiqueta(cuerpo(p), 'FIGCAPTION'))[0], 'Preguntas enviadas por mes');
  assert.equal(nota(p), 'Se cuenta desde el 10/09/2026. Las memorias entregadas ya se guardaban de antes.');
});

test('los días anteriores a primer_dia son «sin datos», no ceros', async () => {
  const d = lectura('7');
  d.primer_dia = '2026-12-23';
  const p = await montar({ trafico: () => ({ json: d }) });
  const [enviadas] = graficas(p);
  assert.deepEqual(textos(porClase(enviadas, 'trafico-valor')), ['–', '–', '–', '–', '11', '17', '8']);
  assert.equal(titulos(enviadas)[3], 'martes 22 de diciembre de 2026: sin datos');
  assert.match(enviadas.getAttribute('aria-label'), /martes 22 de diciembre de 2026, sin datos/);
  assert.equal(alturas(enviadas).length, 3);
  assert.equal(nota(p), 'Se cuenta desde el 23/12/2026. Las memorias entregadas ya se guardaban de antes.');
});

test('sin primer_dia todo son rayas y se dice cuándo empezará a contar', async () => {
  const d = lectura('7');
  d.primer_dia = null;
  const p = await montar({ trafico: () => ({ json: d }) });
  assert.equal(nota(p), 'Todavía no hay cifras: se empieza a contar cuando la Colmena se conecta.');
  assert.deepEqual(textos(porClase(graficas(p)[0], 'trafico-valor')), ['–', '–', '–', '–', '–', '–', '–']);
  assert.equal(alturas(graficas(p)[0]).length, 0);
});

test('singular con uno', async () => {
  const d = lectura('7');
  d.pides = { enviadas: 1, con_respuesta: 1, memorias: 1, companeros: 1 };
  d.das = { recibidas: 1, contestables: 1, memorias: 1, companeros: 1 };
  const p = await montar({ trafico: () => ({ json: d }) });
  assert.deepEqual(tarjetas(p), [
    ['1', 'pregunta enviada', '1 con respuesta'],
    ['1', 'memoria recibida', 'de 1 compañero'],
    ['1', 'pregunta recibida', '1 la pudiste contestar'],
    ['1', 'memoria entregada', 'a 1 compañero']
  ]);
});

test('el selector marca el periodo, lo pide y «Refrescar» repite el elegido', async () => {
  const p = await montar();
  await elegir(p, '30');
  const pulsados = () => ['7', '30', 'todo'].map((d) => p.elemento('trafico-periodo-' + d).getAttribute('aria-pressed'));
  assert.deepEqual(pulsados(), ['false', 'true', 'false']);
  assert.equal(p.elemento('trafico-periodo-30').classList.contains('activa'), true);
  assert.equal(p.elemento('trafico-periodo-7').classList.contains('activa'), false);
  p.elemento('btn-refrescar-estado').disparar('click');
  await reposar(p);
  assert.equal(p.peticionesA(RUTA + '30').length, 2);
});

test('la respuesta tardía de un periodo que ya no está elegido se descarta', async () => {
  let soltar;
  const lenta = new Promise((r) => { soltar = r; });
  const p = await montar({ trafico: (dias) => ({ json: dias === '7' ? lenta : lectura(dias) }) });
  await elegir(p, '30');
  soltar(lectura('7'));
  await reposar(p);
  assert.equal(porClase(graficas(p)[0], 'trafico-zona').length, 30);
});

test('si falla, el error sale en la tarjeta y la de Colmena se carga igual', async () => {
  const p = await montar({ trafico: () => ({ status: 500, json: { error: 'se rompió' } }) });
  assert.equal(p.elemento('trafico-tarjeta').hidden, false);
  assert.match(cuerpo(p).textContent, /^No se pudo leer el tráfico: .*se rompió/);
  assert.match(p.elemento('colmena-cuerpo').textoCompleto(), /Conectada/);
});

test('con la colmena desactivada y todo a cero no hay tarjeta; con alguna cifra, sí', async () => {
  const vacia = lectura('7');
  for (const bloque of [vacia.pides, vacia.das, vacia.perdidas]) {
    for (const k of Object.keys(bloque)) bloque[k] = 0;
  }
  vacia.serie.forEach((t) => { t.enviadas = 0; t.recibidas = 0; });
  const oculta = await montar({ estado: 'desactivada', trafico: () => ({ json: vacia }) });
  assert.equal(oculta.elemento('trafico-tarjeta').hidden, true);
  const conAlta = await montar({ trafico: () => ({ json: vacia }) });
  assert.equal(conAlta.elemento('trafico-tarjeta').hidden, false);
  const conCifras = await montar({ estado: 'desactivada' });
  assert.equal(conCifras.elemento('trafico-tarjeta').hidden, false);
  // Al cambiar de periodo no desaparece: se iría con ella el selector.
  const cambia = await montar({ estado: 'desactivada', trafico: (d) => ({ json: d === '7' ? lectura('7') : vacia }) });
  await elegir(cambia, '30');
  assert.equal(cambia.elemento('trafico-tarjeta').hidden, false);
});

test('pinta con textContent y nodos, nunca innerHTML', async () => {
  const original = Object.getOwnPropertyDescriptor(Elemento.prototype, 'innerHTML');
  const interpretado = [];
  Object.defineProperty(Elemento.prototype, 'innerHTML', { ...original, set(v) { interpretado.push(v); } });
  try {
    const p = await montar();
    await elegir(p, 'todo');
    assert.equal(graficas(p).length, 2);
    assert.deepEqual(interpretado, []);
  } finally {
    Object.defineProperty(Elemento.prototype, 'innerHTML', original);
  }
});

test('«Todo» por días empieza en primer_dia y aun así avisa: las entregas vienen de antes', async () => {
  const d = lectura('7');
  d.periodo = 'todo';
  d.primer_dia = d.serie[0].desde;
  const p = await montar({ trafico: (dias) => ({ json: dias === 'todo' ? d : lectura(dias) }) });
  await elegir(p, 'todo');
  assert.equal(nota(p), 'Se cuenta desde el 19/12/2026. Las memorias entregadas ya se guardaban de antes.');
});
