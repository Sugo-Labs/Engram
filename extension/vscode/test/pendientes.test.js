'use strict';
// Vista «Pendientes»: el árbol y las órdenes. La lista y los argumentos de `pending` son los del
// fichero que las pruebas del motor comparan con el demonio de verdad (nombres fijados en los dos
// lados).
// Ejecutar: node --test extension/vscode/test/*.test.js

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const Module = require('node:module');
const path = require('node:path');

const FRONTERA = JSON.parse(fs.readFileSync(
  path.join(__dirname, '..', '..', '..', 'motor', 'tests', 'datos', 'pendientes_para_interfaces.json'), 'utf8'));

class TreeItem {
  constructor(label, collapsibleState) { this.label = label; this.collapsibleState = collapsibleState; }
}
const dicho = { errores: [], avisos: [] };
const respuestas = { pick: undefined, input: undefined, modal: undefined };
const vscode = {
  TreeItem,
  TreeItemCollapsibleState: { None: 0, Collapsed: 1, Expanded: 2 },
  ThemeIcon: class { constructor(id) { this.id = id; } },
  EventEmitter: class { fire() {} },
  window: {
    showErrorMessage: (t) => { dicho.errores.push(t); },
    showInformationMessage: (t) => { dicho.avisos.push(t); },
    showQuickPick: (opciones) => Promise.resolve(opciones.find((o) => o.label === respuestas.pick)),
    showInputBox: () => Promise.resolve(respuestas.input),
    showWarningMessage: () => Promise.resolve(respuestas.modal)
  }
};
const original = Module._load;
Module._load = (id, ...resto) => (id === 'vscode' ? vscode : original(id, ...resto));

const { PendientesTreeProvider } = require('../src/pendientesTree');
const { registrarOrdenes } = require('../src/pendientesOrdenes');
const plan = require('../src/pendientesPlan');

const arbol = (datos) => new PendientesTreeProvider(async () => datos);
const hijos = (p, n) => p.getChildren(n);

async function ordenes(respuesta) {
  const registradas = {};
  const mandados = [];
  let repintados = 0;
  registrarOrdenes({
    reg: (id, fn) => { registradas[id] = fn; },
    pending: async (args) => { mandados.push(args); return respuesta || { isError: false, text: 'ok' }; },
    refrescar: () => { repintados += 1; }
  });
  const p = arbol(FRONTERA.lista);
  const raiz = await hijos(p);
  const filas = [];
  for (const n of raiz) filas.push(...await hijos(p, n));
  const item = (id) => filas.find((f) => f._pendiente.id === id);
  return { registradas, mandados, item, repintados: () => repintados };
}

test('un nodo por proyecto con sus pendientes y los cerrados al final', async () => {
  const p = arbol(FRONTERA.lista);
  const raiz = await hijos(p);
  assert.deepEqual(raiz.map((n) => [n.label, n.description]), [
    ['Alfa', '3 pendientes'], ['Beta', '1 pendiente'], ['Sin proyecto', '1 pendiente'], ['Cerrados', 'últimos 2']]);
  assert.equal(raiz[3].collapsibleState, 1);
  const [vencido] = await hijos(p, raiz[1]);
  assert.equal(vencido.label, '#4 · Responder sobre <b>el presupuesto</b>');
  assert.match(vencido.description, /^vencido el .* · espera tu respuesta$/);
  assert.equal(typeof vencido.tooltip, 'string', 'el tooltip es texto plano, no Markdown');
  assert.equal(vencido.contextValue, 'engramPendiente');
  const [, , enEspera] = await hijos(p, raiz[0]);
  assert.equal(enEspera.description, 'después del #1');
  assert.ok((await hijos(p, enEspera)).some((l) => l.label === 'Espera a #1 · Actualizar el plugin de pagos'));
  const [descartado] = await hijos(p, raiz[3]);
  assert.equal(descartado.contextValue, 'engramCerrado');
  assert.ok((await hijos(p, descartado)).some((l) => l.label === 'Motivo: Ya no hay foro'));
});

test('vacío, sin motor y error se dicen', async () => {
  const vacio = await hijos(arbol({ proyectos: [], cerrados: [] }));
  assert.deepEqual(vacio.map((n) => n.label), ['No hay nada pendiente']);
  assert.deepEqual((await hijos(arbol(null))).map((n) => n.label), ['Engram no está disponible']);
  const roto = await hijos(new PendientesTreeProvider(async () => { throw new Error('sin demonio'); }));
  assert.equal(roto[0].label, 'No se pudieron cargar los pendientes');
  assert.equal(roto[0].tooltip, 'sin demonio');
});

test('las órdenes mandan a pending los argumentos del fichero', async () => {
  const [hecho, posponer, descartar, reabrir] = FRONTERA.acciones_de_vscode;
  const o = await ordenes();
  await o.registradas['sugoEngram.pendHecho'](o.item(hecho.id));
  respuestas.pick = 'Una semana';
  await o.registradas['sugoEngram.pendPosponer'](o.item(posponer.id));
  respuestas.modal = 'Descartar';
  await o.registradas['sugoEngram.pendDescartar'](o.item(descartar.id));
  // El 1 aún figura como vivo en el doble: reabrir solo mira el id.
  await o.registradas['sugoEngram.pendReabrir'](o.item(reabrir.id));
  const hasta = o.mandados[1].until;
  assert.ok(hasta > Date.now() + 5 * 86400000 && hasta <= Date.now() + 7 * 86400000, String(hasta));
  assert.deepEqual(o.mandados, [hecho, { ...posponer, until: hasta }, descartar, reabrir]);
  assert.equal(o.repintados(), 4);
});

test('sin confirmar no se descarta, y sin fecha no se pospone', async () => {
  const o = await ordenes();
  respuestas.modal = undefined;
  await o.registradas['sugoEngram.pendDescartar'](o.item(1));
  respuestas.pick = 'Elegir fecha…';
  respuestas.input = undefined;
  await o.registradas['sugoEngram.pendPosponer'](o.item(1));
  assert.deepEqual(o.mandados, []);
  respuestas.input = '2027-03-09';
  await o.registradas['sugoEngram.pendPosponer'](o.item(1));
  assert.deepEqual(o.mandados, [plan.argsPosponer(1, new Date(2027, 2, 9).getTime())]);
  assert.equal(plan.diaElegido('2027-02-30'), null);
});

test('la respuesta de la herramienta se enseña, también si falla', async () => {
  const bien = await ordenes({ isError: false, text: 'Cerrada. Ahora toca: #2' });
  await bien.registradas['sugoEngram.pendHecho'](bien.item(1));
  assert.equal(dicho.avisos.at(-1), 'Cerrada. Ahora toca: #2');
  const mal = await ordenes({ isError: true, text: 'pending done: no vale' });
  await mal.registradas['sugoEngram.pendHecho'](mal.item(1));
  assert.equal(dicho.errores.at(-1), 'no vale');
});

test('un rechazo llega en llano, sin el nombre de la herramienta', async () => {
  const { motor, pantallas } = FRONTERA.reabrir_lo_ya_reabierto;
  const o = await ordenes({ isError: true, text: `pending reopen: ${motor}` });
  await o.registradas['sugoEngram.pendReabrir'](o.item(1));
  assert.equal(dicho.errores.at(-1), pantallas);
  assert.equal(o.repintados(), 1);
  assert.equal(plan.motivo('sin demonio: pending list'), 'sin demonio: pending list');
});

test('con 20 o menos los proyectos salen abiertos; con más, plegados', async () => {
  const molde = FRONTERA.lista.proyectos[0].pendientes[0];
  const de = (n) => ({
    proyectos: [{ nombre: 'Alfa', pendientes: Array.from({ length: n }, (_, i) => ({ ...molde, id: 100 + i })) }],
    cerrados: []
  });
  assert.equal((await hijos(arbol(de(20))))[0].collapsibleState, 2);
  assert.equal((await hijos(arbol(de(21))))[0].collapsibleState, 1);
});

test('un mes desde el 31 de enero es el último día de febrero', () => {
  const mes = plan.plazos(new Date(2027, 0, 31, 12).getTime()).find((o) => o.label === 'Un mes');
  assert.equal(mes.hasta, new Date(2027, 1, 28).getTime());
});

test('lo que firma «usuario» se lee «por ti»', () => {
  const [p] = FRONTERA.lista.proyectos[0].pendientes;
  assert.ok(plan.lineas({ ...p, apuntado_por: 'usuario' }).some((l) => /^Apuntado el [\d/]+ por ti/.test(l)));
  assert.match(plan.comoSeCerro({ ...FRONTERA.lista.cerrados[0], cerrado_por: 'usuario' }), / por ti/);
});
