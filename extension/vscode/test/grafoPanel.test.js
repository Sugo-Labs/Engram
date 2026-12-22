'use strict';
// Pruebas de grafoPanel.js sin VS Code: dobles mínimos del panel y de las dependencias inyectadas.
// Ejecutar: node --test extension/vscode/test/grafoPanel.test.js

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { GrafoPanel, construirHtml, CLAVE_CLASES, SCRIPTS_VISTA } = require(path.join(__dirname, '..', 'src', 'grafo', 'grafoPanel'));
const ejemplo = require('./datos/grafo-ejemplo.json');

/** Panel doble: registra lo que se le manda y deja disparar mensajes de la vista. */
function montar({ admin, guardado, animacion = true } = {}) {
  const enviados = [];
  const ajustes = [];
  const llamadas = [];
  const guardados = new Map(guardado ? [[CLAVE_CLASES, guardado]] : []);
  const abiertos = [];
  let alMensaje;
  const panel = {
    webview: { postMessage: (m) => { (m.type === 'ajustes' ? ajustes : enviados).push(m); return Promise.resolve(true); }, onDidReceiveMessage: (f) => { alMensaje = f; } },
    onDidDispose: () => {}
  };
  const deps = {
    animacion: () => animacion,
    context: { globalState: { get: (k) => guardados.get(k), update: async (k, v) => { guardados.set(k, v); } } },
    admin: async (metodo, params) => { llamadas.push([metodo, params]); return admin(metodo, params, llamadas.length); },
    carpetas: () => ['/ruta/uno'],
    abrirDetalle: async (id) => { abiertos.push(id); }
  };
  const p = new GrafoPanel(panel, deps);
  return { p, enviados, ajustes, llamadas, guardados, abiertos, vista: (m) => alMensaje(m) };
}

const respuesta = (metodo) => (metodo === 'grafo' ? ejemplo.grafo : ejemplo.entidad);

test('carga: primero admin.grafo con las carpetas, luego admin.grafoEntidad con la revisión', async () => {
  const t = montar({ admin: respuesta });
  await t.vista({ type: 'listo' });
  assert.deepEqual(t.llamadas, [['grafo', { carpetas: ['/ruta/uno'] }], ['grafoEntidad', { revision: ejemplo.grafo.revision }]]);
  assert.deepEqual(t.enviados.map((m) => m.type), ['cargando', 'datos', 'entidad']);
  assert.equal(t.enviados[2].revision, ejemplo.grafo.revision);
});

test('los ajustes de la vista (animación) se mandan antes de cargar, también al recargar', async () => {
  const t = montar({ admin: respuesta, animacion: false });
  await t.vista({ type: 'listo' });
  assert.deepEqual(t.ajustes, [{ type: 'ajustes', animacion: false }]);
  await t.vista({ type: 'recargar' });
  assert.equal(t.ajustes.length, 2);
});

test('sin ajuste inyectado la animación va activada', async () => {
  const t = montar({ admin: respuesta });
  await t.vista({ type: 'listo' });
  assert.equal(t.ajustes[0].animacion, true);
});

test('el ajuste de animación está declarado, activado de fábrica, y la vista lo recibe tal cual', () => {
  const pkg = require('../package.json');
  const def = pkg.contributes.configuration.properties['sugoEngram.grafo.animacion'];
  assert.equal(def.type, 'boolean');
  assert.equal(def.default, true);
});

test('los datos llevan la leyenda recordada, normalizada', async () => {
  const t = montar({ admin: respuesta, guardado: { entidad: true, parecido: false } });
  await t.vista({ type: 'listo' });
  assert.deepEqual(t.enviados[1].clases, { parecido: false, hermanas: true, juntas: true, entidad: true });
});

test('la leyenda que manda la vista se guarda en globalState', async () => {
  const t = montar({ admin: respuesta });
  await t.vista({ type: 'clases', clases: { parecido: true, hermanas: false, juntas: true, entidad: true, basura: 1 } });
  assert.deepEqual(t.guardados.get(CLAVE_CLASES), { parecido: true, hermanas: false, juntas: true, entidad: true });
});

test('revisión caducada: recarga entera y la segunda vez entrega la entidad', async () => {
  let caducadas = 1;
  const t = montar({
    admin: (metodo) => (metodo === 'grafoEntidad' && caducadas-- > 0 ? { caducado: true } : respuesta(metodo))
  });
  await t.vista({ type: 'recargar' });
  assert.deepEqual(t.llamadas.map((l) => l[0]), ['grafo', 'grafoEntidad', 'grafo', 'grafoEntidad']);
  assert.deepEqual(t.enviados.map((m) => m.type), ['cargando', 'datos', 'cargando', 'datos', 'entidad']);
});

test('si la revisión caduca sin parar, se avisa en lugar de girar', async () => {
  const t = montar({ admin: (metodo) => (metodo === 'grafoEntidad' ? { caducado: true } : ejemplo.grafo) });
  await t.vista({ type: 'listo' });
  assert.equal(t.llamadas.filter((l) => l[0] === 'grafo').length, 3);
  assert.equal(t.enviados.at(-1).type, 'error');
});

test('si el motor falla, la vista recibe el error (con la causa) y no queda en blanco', async () => {
  const t = montar({ admin: () => { throw new Error('sin_daemon'); } });
  await t.vista({ type: 'listo' });
  const ultimo = t.enviados.at(-1);
  assert.equal(ultimo.type, 'error');
  assert.match(ultimo.mensaje, /sin_daemon/);
});

test('«El motor no ha respondido» solo se antepone cuando no hubo respuesta', async () => {
  for (const [sinRespuesta, esperado] of [[true, 'El motor no ha respondido: roto'], [false, 'roto']]) {
    const t = montar({ admin: () => { throw Object.assign(new Error('roto'), { sinRespuesta }); } });
    await t.vista({ type: 'listo' });
    assert.equal(t.enviados.at(-1).mensaje, esperado);
  }
});

test('una respuesta que no tiene la forma esperada también es un error visible', async () => {
  const t = montar({ admin: () => ({ nada: true }) });
  await t.vista({ type: 'listo' });
  assert.equal(t.enviados.at(-1).type, 'error');
});

test('reintentar tras un error vuelve a pedir y entrega los datos', async () => {
  let falla = true;
  const t = montar({ admin: (metodo) => { if (falla) throw new Error('x'); return respuesta(metodo); } });
  await t.vista({ type: 'listo' });
  falla = false;
  await t.vista({ type: 'recargar' });
  assert.deepEqual(t.enviados.map((m) => m.type), ['cargando', 'error', 'cargando', 'datos', 'entidad']);
});

test('un fallo de la entidad no tumba el mapa ya dibujado', async () => {
  const t = montar({ admin: (metodo) => { if (metodo === 'grafoEntidad') throw new Error('x'); return ejemplo.grafo; } });
  await t.vista({ type: 'listo' });
  assert.deepEqual(t.enviados.map((m) => m.type), ['cargando', 'datos', 'sinEntidad']);
  assert.equal(t.enviados.at(-1).revision, ejemplo.grafo.revision);
});

test('pulsar un punto abre el detalle de ESE id', async () => {
  const t = montar({ admin: respuesta });
  await t.vista({ type: 'abrirDetalle', id: 142 });
  await t.vista({ type: 'abrirDetalle', id: 'no-es-un-numero' });
  assert.deepEqual(t.abiertos, [142]);
});

test('el HTML solo admite scripts del paquete y no lleva nada en línea', () => {
  const html = construirHtml({ cspSource: 'https://origen.invalido', scripts: ['a.js', 'b.js'], estilos: ['x.css'] });
  assert.match(html, /script-src https:\/\/origen\.invalido 'wasm-unsafe-eval';/);
  assert.match(html, /connect-src https:\/\/origen\.invalido;/);
  assert.match(html, /default-src 'none'/);
  assert.doesNotMatch(html, /unsafe-inline/);
  assert.doesNotMatch(html, /'unsafe-eval'/); // solo el de wasm: nada de eval de JavaScript
  assert.doesNotMatch(html, /connect-src[^;]*(\*|https?:\/\/(?!origen))/);
  assert.doesNotMatch(html, /<script>/);
  assert.doesNotMatch(html, /\son[a-z]+=/i);
  assert.doesNotMatch(html, /style=/);
});

test('el banco de pruebas carga los mismos scripts, en el mismo orden, que el panel', () => {
  const banco = fs.readFileSync(path.join(__dirname, 'grafo-banco', 'index.html'), 'utf8');
  const cargados = [...banco.matchAll(/src="\.\.\/\.\.\/src\/grafo\/vista\/([A-Za-z]+\.js)"/g)].map((m) => m[1]);
  // arranque.js es solo del anfitrión VS Code: el banco monta el mapa por su cuenta.
  assert.deepEqual(cargados, SCRIPTS_VISTA.filter((s) => s !== 'arranque.js'));
});
