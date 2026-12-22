'use strict';
// Pestaña Preferencias: un bloque plegable por capa. Lo que llega del demonio es el mismo fichero
// que las pruebas del motor comparan con su respuesta (nombres de campo fijados en los dos lados).
// Ejecutar: node --test web/panel/test/*.test.js

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { cargarPanel, sesionAbierta } = require('./arnes');

const CAPAS = JSON.parse(fs.readFileSync(
  path.join(__dirname, '..', '..', '..', 'motor', 'tests', 'datos', 'capas_para_interfaces.json'), 'utf8'));

const pref = (id, capa) => ({ id, capa, trigger: 'cuándo ' + id, lesson: 'regla ' + id });
const PREFS = [pref(1, 'base'), pref(2, 'base'), pref(3, 'rust')];

async function montar(datos) {
  const estado = { preferences: PREFS.slice(), capas: CAPAS, ...datos };
  const p = cargarPanel({
    hash: '#preferencias',
    session: sesionAbierta('k'),
    responder: (url) => (url === '/mcp/get_preferences' ? { json: estado } : { json: {} })
  });
  await p.reposo();
  return { p, estado };
}

const bloques = (p) => p.elemento('pref-listado').children;
const cabecera = (b) => b.children[0].textoCompleto().replace(/\s+/g, ' ');
const tarjetas = (b) => b.children.filter((h) => h.className === 'pref-capa-cuerpo')[0].children;
const botones = (nodo, texto) => {
  const hallados = [];
  const bajar = (n) => {
    if (n.tagName === 'BUTTON' && n.textContent === texto) hallados.push(n);
    n.children.forEach(bajar);
  };
  bajar(nodo);
  return hallados;
};
const abrir = (b, abierto) => { b.open = abierto; b.disparar('toggle'); };
const abiertos = (p) => bloques(p).map((b) => b.open);

test('un bloque por capa en el orden del motor, con las generales abiertas y la capa vacía a cero', async () => {
  const { p } = await montar();
  assert.deepEqual(bloques(p).map((b) => b.tagName), ['DETAILS', 'DETAILS', 'DETAILS']);
  assert.deepEqual(bloques(p).map(cabecera), [
    'Generales · 2 preferencias · se cargan siempre',
    'php · 0 preferencias · vas a escribir PHP',
    'rust · 1 preferencia · vas a escribir Rust'
  ]);
  assert.deepEqual(abiertos(p), [true, false, false]);
  assert.equal(p.elemento('pref-contador').textContent, '3 preferencias');
});

test('el freno por ficheros se ve dentro del bloque y las tarjetas ya no etiquetan su capa', async () => {
  const { p } = await montar();
  const rust = bloques(p)[2];
  assert.match(rust.textoCompleto(), /Tiene freno: escribir un fichero que case con \*\.rs, Cargo\.toml sin haberla cargado se deniega\./);
  assert.doesNotMatch(bloques(p)[1].textoCompleto(), /Tiene freno/);
  for (const b of bloques(p)) {
    for (const t of tarjetas(b)) assert.doesNotMatch(t.textoCompleto(), /capa /);
  }
});

test('editar, cancelar, guardar y borrar conservan lo que el usuario tenía abierto o cerrado', async () => {
  const { p, estado } = await montar();
  abrir(bloques(p)[0], false);
  abrir(bloques(p)[2], true);
  const esperado = [false, false, true];
  botones(bloques(p)[2], 'Editar')[0].disparar('click');
  assert.deepEqual(abiertos(p), esperado, 'al editar');
  botones(bloques(p)[2], 'Cancelar')[0].disparar('click');
  assert.deepEqual(abiertos(p), esperado, 'al cancelar');
  botones(bloques(p)[2], 'Editar')[0].disparar('click');
  botones(bloques(p)[2], 'Guardar')[0].disparar('click');
  await p.reposo();
  assert.deepEqual(abiertos(p), esperado, 'al guardar');
  estado.preferences = PREFS.slice(0, 2);
  botones(bloques(p)[2], 'Borrar')[0].disparar('click');
  await p.reposo();
  assert.equal(cabecera(bloques(p)[2]), 'rust · 0 preferencias · vas a escribir Rust');
  assert.deepEqual(abiertos(p), esperado, 'al borrar');
});

test('una capa que no viene en la lista sale en un bloque con su nombre', async () => {
  const { p } = await montar({ preferences: [...PREFS, pref(4, 'nueva')] });
  assert.equal(cabecera(bloques(p)[3]), 'nueva · 1 preferencia');
  assert.equal(tarjetas(bloques(p)[3]).length, 1);
});

test('sin lista de capas agrupa igual, sin el cuándo', async () => {
  const { p } = await montar({ capas: undefined });
  assert.deepEqual(bloques(p).map(cabecera), [
    'Generales · 2 preferencias · se cargan siempre',
    'rust · 1 preferencia'
  ]);
});

test('el formulario de alta dice que se crea en las generales', () => {
  const html = fs.readFileSync(path.join(__dirname, '..', 'index.html'), 'utf8');
  assert.match(html, /Se crea en las generales, que se cargan siempre\./);
});

test('propiedad: agrupar no pierde ni duplica ninguna, y los recuentos suman el total', async () => {
  const { p } = await montar();
  const agrupar = p.ctx.EngramPanelCapas.agruparPorCapa;
  let semilla = 7;
  const azar = (n) => { semilla = (semilla * 48271) % 2147483647; return semilla % n; };
  const nombres = ['base', 'php', 'rust', 'js', 'otra', undefined, ''];
  for (let vuelta = 0; vuelta < 300; vuelta++) {
    const prefs = Array.from({ length: azar(30) }, (_, i) => pref(i + 1, nombres[azar(nombres.length)]));
    const capas = azar(3) === 0 ? undefined : CAPAS.slice(0, azar(CAPAS.length + 1));
    const grupos = agrupar(prefs, capas);
    const ids = grupos.flatMap((g) => Array.from(g.preferencias, (x) => x.id));
    assert.deepEqual(Array.from(ids).sort((a, b) => a - b), prefs.map((x) => x.id));
    assert.equal(grupos[0].nombre, 'base');
    assert.equal(new Set(Array.from(grupos, (g) => g.nombre)).size, grupos.length);
  }
});
