'use strict';
// Pestaña Pendientes. La lista y los cuerpos de las acciones son los del fichero que las pruebas del
// motor comparan con el demonio de verdad (nombres fijados en los dos lados).
// Ejecutar: node --test web/panel/test/*.test.js

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { cargarPanel, sesionAbierta, Elemento, RELOJ_INICIAL } = require('./arnes');

const FRONTERA = JSON.parse(fs.readFileSync(
  path.join(__dirname, '..', '..', '..', 'motor', 'tests', 'datos', 'pendientes_para_interfaces.json'), 'utf8'));

const copia = () => JSON.parse(JSON.stringify(FRONTERA.lista));

async function montar(opciones) {
  const o = opciones || {};
  const estado = { lista: o.lista || copia() };
  const p = cargarPanel({
    hash: '#pendientes',
    session: sesionAbierta('k'),
    responder: (url, opts) => {
      if (url !== '/api/pendientes') return { json: {} };
      if (opts.method === 'POST') return o.accion || { json: { success: true, id: 1, titulo: 't', siguientes: [] } };
      return o.lectura || { json: estado.lista };
    }
  });
  await p.reposo();
  return { p, estado };
}

const todos = (nodo, filtro) => {
  const hallados = [];
  const bajar = (n) => {
    if (filtro(n)) hallados.push(n);
    n.children.forEach(bajar);
  };
  bajar(nodo);
  return hallados;
};
const texto = (nodo) => nodo.textoCompleto().replace(/\s+/g, ' ');
const proyectos = (p) => p.elemento('pend-listado').children;
const item = (p, id) => todos(p.elemento('pend-listado'),
  (n) => n.tagName === 'DETAILS' && n.className === 'pend-item' && texto(n.children[0]).startsWith('#' + id + ' '))[0];
const boton = (nodo, rotulo) => todos(nodo, (n) => n.tagName === 'BUTTON' && n.textContent === rotulo)[0];
const posts = (p) => p.fetches.filter((f) => f.url === '/api/pendientes' && f.opts.method === 'POST')
  .map((f) => JSON.parse(f.opts.body));

test('un bloque plegable por proyecto con su número y una cabecera por pendiente', async () => {
  const { p } = await montar();
  assert.deepEqual(proyectos(p).map((b) => texto(b.children[0]).trim()),
    ['Alfa · 3 pendientes', 'Beta · 1 pendiente', 'Sin proyecto · 1 pendiente']);
  assert.equal(p.elemento('pend-contador').textContent, '5 pendientes');
  assert.equal(p.elemento('pend-estado').hidden, true);
  assert.match(texto(item(p, 1).children[0]), /^#1 · Actualizar el plugin de pagos/);
  assert.equal(item(p, 1).open, false);
  assert.match(texto(item(p, 1)), /Subir a la 3\.2 y probar un cobro/);
});

test('las etiquetas salen de lo que dice el demonio, sin recalcular fechas', async () => {
  const lista = copia();
  // Vence en 2099 pero el demonio dice que está vencido: manda el demonio.
  lista.proyectos[1].pendientes[0].vence = 4070908800000;
  const { p } = await montar({ lista });
  assert.match(texto(item(p, 4).children[0]), /vencido el .*2099 .*espera tu respuesta/);
  assert.match(texto(item(p, 2).children[0]), /después del #1/);
  assert.match(texto(item(p, 2)), /Espera a #1 · Actualizar el plugin de pagos/);
  assert.match(texto(item(p, 3)), /con condición.*Cuando: salga la 5\.2 en GitHub/);
  assert.match(texto(item(p, 5).children[0]), /pospuesto hasta el/);
});

test('un título con HTML se ve como texto y la pestaña no usa innerHTML', async () => {
  const original = Object.getOwnPropertyDescriptor(Elemento.prototype, 'innerHTML');
  const interpretado = [];
  Object.defineProperty(Elemento.prototype, 'innerHTML', { ...original, set(v) { interpretado.push(v); } });
  try {
    const { p } = await montar();
    assert.match(texto(item(p, 4).children[0]), /Responder sobre <b>el presupuesto<\/b>/);
    assert.deepEqual(interpretado, []);
  } finally {
    Object.defineProperty(Elemento.prototype, 'innerHTML', original);
  }
});

test('cerrados plegados, con su prueba o motivo y Reabrir', async () => {
  const { p } = await montar();
  const bloque = p.elemento('pend-cerrados').children[0];
  assert.equal(bloque.open, false);
  assert.match(texto(bloque), /#7 · Migrar el foro antiguo.*Descartado el .*Motivo: Ya no hay foro/);
  assert.match(texto(bloque), /#6 · Publicar las notas.*Hecho el .* por claude-code · Alfa.*Prueba: commit 1a2b3c/);
  assert.equal(todos(bloque, (n) => n.tagName === 'BUTTON' && n.textContent === 'Reabrir').length, 2);
});

test('Hecho, Posponer, Descartar y Reabrir mandan los cuerpos del fichero', async () => {
  const { p } = await montar();
  const [hecho, posponer, descartar, reabrir] = FRONTERA.acciones_del_panel;
  boton(item(p, hecho.id), 'Hecho').disparar('click');
  await p.reposo();
  boton(item(p, posponer.id), 'Posponer').disparar('click');
  boton(item(p, posponer.id), 'Mañana').disparar('click');
  await p.reposo();
  boton(item(p, descartar.id), 'Descartar').disparar('click');
  await p.reposo();
  // Reabrir: el 6 de la lista, con la acción y la forma del fichero.
  todos(p.elemento('pend-cerrados'), (n) => n.textContent === 'Reabrir')[1].disparar('click');
  await p.reposo();
  const manana = new Date(RELOJ_INICIAL);
  manana.setHours(0, 0, 0, 0);
  manana.setDate(manana.getDate() + 1);
  assert.deepEqual(posts(p), [hecho, { ...posponer, hasta: manana.getTime() }, descartar, { ...reabrir, id: 6 }]);
});

test('posponer ofrece mañana, una semana, un mes y elegir fecha', async () => {
  const { p } = await montar();
  boton(item(p, 1), 'Posponer').disparar('click');
  for (const rotulo of ['Mañana', 'Una semana', 'Un mes', 'Posponer a esa fecha']) {
    assert.ok(boton(item(p, 1), rotulo), rotulo);
  }
  // Sin fecha elegida no se manda nada.
  boton(item(p, 1), 'Posponer a esa fecha').disparar('click');
  await p.reposo();
  assert.equal(posts(p).length, 0);
  assert.match(p.elemento('banner-error').textContent, /Elige una fecha/);
  todos(item(p, 1), (n) => n.tagName === 'INPUT')[0].value = '2027-03-09';
  boton(item(p, 1), 'Posponer a esa fecha').disparar('click');
  await p.reposo();
  assert.deepEqual(posts(p), [{ accion: 'posponer', id: 1, hasta: new Date(2027, 2, 9).getTime() }]);
});

test('descartar pide confirmación y sin ella no manda nada', async () => {
  const { p } = await montar();
  p.ctx.confirm = () => false;
  boton(item(p, 1), 'Descartar').disparar('click');
  await p.reposo();
  assert.equal(posts(p).length, 0);
});

test('tras cerrar se nombran los que esperaban por él y la lista se vuelve a pedir', async () => {
  const { p } = await montar({ accion: { json: { success: true, id: 1, titulo: 'Uno', siguientes: [{ id: 2, titulo: 'Dos' }] } } });
  const antes = p.peticionesA('/api/pendientes').length;
  boton(item(p, 1), 'Hecho').disparar('click');
  await p.reposo();
  await p.reposo();
  assert.equal(p.elemento('pend-aviso').hidden, false);
  assert.equal(p.elemento('pend-aviso').textContent, 'Hecho: #1 · Uno. Ahora toca: #2 · Dos.');
  assert.equal(p.peticionesA('/api/pendientes').length, antes + 2);
});

test('un rechazo del demonio se enseña y no anuncia nada hecho', async () => {
  const { p } = await montar({ accion: { status: 400, json: { error: 'no vale', isError: true } } });
  boton(item(p, 1), 'Hecho').disparar('click');
  await p.reposo();
  assert.match(p.elemento('banner-error').textContent, /no vale/);
  assert.equal(p.elemento('pend-aviso').hidden, true);
});

test('reabrir uno que ya se reabrió lo dice en llano y pide la lista otra vez', async () => {
  const { motor, pantallas } = FRONTERA.reabrir_lo_ya_reabierto;
  const { p } = await montar({ accion: { status: 400, json: { error: motor, isError: true } } });
  const antes = p.peticionesA('/api/pendientes').length;
  todos(p.elemento('pend-cerrados'), (n) => n.textContent === 'Reabrir')[0].disparar('click');
  await p.reposo();
  await p.reposo();
  assert.equal(p.elemento('banner-error').textContent, 'Error: ' + pantallas);
  assert.equal(p.peticionesA('/api/pendientes').length, antes + 2);
});

test('cargando, vacío y error', async () => {
  const vacio = await montar({ lista: { proyectos: [], cerrados: [] } });
  assert.equal(vacio.p.elemento('pend-estado').textContent, 'No hay nada pendiente.');
  assert.equal(vacio.p.elemento('pend-estado').hidden, false);

  const roto = await montar({ lectura: { status: 500, json: { error: 'base cerrada', isError: true } } });
  assert.match(texto(roto.p.elemento('pend-estado')), /No se pudieron cargar los pendientes: base cerrada.*Reintentar/);
  assert.equal(proyectos(roto.p).length, 0);

  const p = cargarPanel({ hash: '#pendientes', session: sesionAbierta('k') });
  assert.equal(p.elemento('pend-estado').textContent, 'Cargando…');
});

/** Una lista de `n` pendientes repartidos en dos proyectos. */
function muchos(n) {
  const lista = copia();
  const molde = lista.proyectos[0].pendientes[0];
  const fila = (i) => ({ ...molde, id: 100 + i, titulo: 'Tarea ' + i });
  const todas = Array.from({ length: n }, (_, i) => fila(i));
  lista.proyectos = [
    { nombre: 'Alfa', pendientes: todas.slice(0, 10) },
    { nombre: 'Beta', pendientes: todas.slice(10) }
  ];
  return lista;
}

test('con 20 o menos los proyectos salen abiertos; con más, plegados salvo lo que se abrió', async () => {
  const pocos = await montar({ lista: muchos(20) });
  assert.deepEqual(proyectos(pocos.p).map((b) => b.open), [true, true]);

  const { p, estado } = await montar({ lista: muchos(20) });
  // El navegador lanza `toggle` también al pintarlos abiertos: eso no es una decisión de la persona.
  proyectos(p).forEach((b) => b.disparar('toggle'));
  estado.lista = muchos(21);
  boton(item(p, 100), 'Hecho').disparar('click');
  await p.reposo();
  await p.reposo();
  assert.deepEqual(proyectos(p).map((b) => b.open), [false, false]);

  const beta = proyectos(p)[1];
  beta.open = true;
  beta.disparar('toggle');
  boton(item(p, 100), 'Hecho').disparar('click');
  await p.reposo();
  await p.reposo();
  assert.deepEqual(proyectos(p).map((b) => b.open), [false, true]);
});

test('un mes desde el 31 de enero es el último día de febrero', async () => {
  const hora = new Date(2027, 0, 31, 12).getTime();
  const p = cargarPanel({
    hash: '#pendientes',
    hora,
    session: { ...sesionAbierta('k'), 'engram-ultima-actividad': String(hora) },
    responder: (url) => ({ json: url === '/api/pendientes' ? copia() : {} })
  });
  await p.reposo();
  boton(item(p, 1), 'Posponer').disparar('click');
  boton(item(p, 1), 'Un mes').disparar('click');
  await p.reposo();
  assert.equal(posts(p)[0].hasta, new Date(2027, 1, 28).getTime());
});

test('lo que firma «usuario» se lee «por ti»', async () => {
  const lista = copia();
  lista.proyectos[0].pendientes[0].apuntado_por = 'usuario';
  lista.cerrados[0].cerrado_por = 'usuario';
  const { p } = await montar({ lista });
  assert.match(texto(item(p, 3)), /Apuntado el [\d/]+ por ti/);
  const cerrados = texto(p.elemento('pend-cerrados'));
  assert.match(cerrados, / el [\d/]+ por ti/);
  assert.doesNotMatch(texto(item(p, 3)) + cerrados, /por usuario/);
});
