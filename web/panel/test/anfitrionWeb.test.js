'use strict';
// Pruebas del anfitrión web del mapa (criterios 9, 11 y 13). Se prueba con dobles, sin navegador, y
// CONTRA GrafoPanel (el anfitrión de la extensión): los mismos escenarios se pasan por los dos y las
// secuencias de mensajes que reciben la vista y las peticiones que hacen deben coincidir. Si alguien
// cambia el protocolo en un lado y no en el otro, esta prueba salta (riesgo «dos anfitriones para
// una vista» de la especificación).
// Ejecutar: node --test web/panel/test/*.test.js

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const { RAIZ_PANEL } = require('./arnes');

const EXT = path.join(RAIZ_PANEL, '..', '..', 'extension', 'vscode');
const { GrafoPanel, CLAVE_CLASES } = require(path.join(EXT, 'src', 'grafo', 'grafoPanel'));
const { normalizarClases } = require(path.join(EXT, 'src', 'grafo', 'vista', 'estilo'));
const ejemplo = require(path.join(EXT, 'test', 'datos', 'grafo-ejemplo.json'));
const { crearAnfitrion, TIPOS_ATENDIDOS, CLAVE_CLASES_WEB } = require(path.join(RAIZ_PANEL, 'mapa', 'anfitrion-web.js'));

const respuesta = (metodo) => (metodo === 'grafo' ? ejemplo.grafo : ejemplo.entidad);
/** Qué método de `admin` equivale a cada ruta REST (el mapeo que el anfitrión web hace). */
const RUTA_A_METODO = { '/api/mapa': 'grafo', '/api/mapa/entidad': 'grafoEntidad' };

/** Monta el anfitrión de la extensión con dobles; devuelve lo que ve la vista y lo que pide al motor. */
function montarExtension({ admin, guardado }) {
  const enviados = [];
  const llamadas = [];
  const abiertos = [];
  const guardados = new Map(guardado ? [[CLAVE_CLASES, guardado]] : []);
  let alMensaje;
  const panel = {
    webview: { postMessage: (m) => { enviados.push(m); return Promise.resolve(true); }, onDidReceiveMessage: (f) => { alMensaje = f; } },
    onDidDispose: () => {}
  };
  new GrafoPanel(panel, {
    animacion: () => true,
    context: { globalState: { get: (k) => guardados.get(k), update: async (k, v) => { guardados.set(k, v); } } },
    admin: async (metodo, params) => { llamadas.push([metodo, params]); return admin(metodo, params); },
    carpetas: () => ['/ruta/uno'],
    abrirDetalle: async (id) => { abiertos.push(id); }
  });
  return { enviados, llamadas, abiertos, clases: () => guardados.get(CLAVE_CLASES), vista: (m) => alMensaje(m) };
}

/** Monta el anfitrión web con dobles equivalentes. */
function montarWeb({ admin, guardado }) {
  const enviados = [];
  const llamadas = [];
  const abiertos = [];
  let clases = guardado;
  const a = crearAnfitrion({
    pedir: async (ruta, cuerpo) => {
      const metodo = RUTA_A_METODO[ruta];
      assert.ok(metodo, 'ruta desconocida ' + ruta);
      llamadas.push([metodo, cuerpo]);
      return admin(metodo, cuerpo);
    },
    carpetas: () => ['/ruta/uno'],
    emitir: (m) => { enviados.push(m); },
    abrirSpark: (id) => { abiertos.push(id); },
    leerClases: () => clases,
    guardarClases: (c) => { clases = c; },
    normalizarClases
  });
  return { enviados, llamadas, abiertos, clases: () => clases, vista: (m) => a.alMensaje(m) };
}

/** El `admin` doble del escenario; los que llevan estado lo declaran como fábrica (`nuevoAdmin`) para que cada anfitrión parta de cero. */
const adminDe = (e) => (e.nuevoAdmin ? e.nuevoAdmin() : e.admin);

/** Pasa un escenario por los dos anfitriones y devuelve lo observado en cada uno. */
async function ambos(escenario) {
  const resultado = [];
  for (const montar of [montarExtension, montarWeb]) {
    const t = montar({ admin: adminDe(escenario), guardado: escenario.guardado });
    for (const m of escenario.mensajes) await t.vista(m);
    resultado.push(t);
  }
  return resultado;
}

const ESCENARIOS = [
  { nombre: 'carga normal', admin: respuesta, mensajes: [{ type: 'listo' }] },
  { nombre: 'recarga', admin: respuesta, mensajes: [{ type: 'listo' }, { type: 'recargar' }] },
  { nombre: 'leyenda recordada', admin: respuesta, guardado: { entidad: true, parecido: false }, mensajes: [{ type: 'listo' }] },
  { nombre: 'motor caído', admin: () => { throw Object.assign(new Error('sin_daemon'), { sinRespuesta: true }); }, mensajes: [{ type: 'listo' }] },
  { nombre: 'el motor contesta con un error', admin: () => { throw new Error('Este enlace ya se ha usado o ha caducado.'); }, mensajes: [{ type: 'listo' }] },
  { nombre: 'respuesta rara', admin: () => ({ nada: true }), mensajes: [{ type: 'listo' }] },
  { nombre: 'entidad con una forma que no se entiende', admin: (m) => (m === 'grafoEntidad' ? {} : ejemplo.grafo), mensajes: [{ type: 'listo' }] },
  { nombre: 'fallo solo de la entidad', admin: (m) => { if (m === 'grafoEntidad') throw new Error('x'); return ejemplo.grafo; }, mensajes: [{ type: 'listo' }] },
  {
    nombre: 'revisión caducada una vez',
    nuevoAdmin: () => { let c = 1; return (m) => (m === 'grafoEntidad' && c-- > 0 ? { caducado: true } : respuesta(m)); },
    mensajes: [{ type: 'recargar' }]
  },
  { nombre: 'caducidad sin fin', admin: (m) => (m === 'grafoEntidad' ? { caducado: true } : ejemplo.grafo), mensajes: [{ type: 'listo' }] }
];

for (const e of ESCENARIOS) {
  test('criterio 9: el anfitrión web y GrafoPanel responden igual · ' + e.nombre, async () => {
    const [ext, web] = await ambos(e);
    assert.deepEqual(web.enviados, ext.enviados);
    assert.deepEqual(web.llamadas, ext.llamadas);
  });
}

test('criterio 9: carga = admin.grafo con las carpetas, luego grafoEntidad con la revisión, y ajustes antes de los datos', async () => {
  const t = montarWeb({ admin: respuesta });
  await t.vista({ type: 'listo' });
  assert.deepEqual(t.llamadas, [['grafo', { carpetas: ['/ruta/uno'] }], ['grafoEntidad', { revision: ejemplo.grafo.revision }]]);
  assert.deepEqual(t.enviados.map((m) => m.type), ['ajustes', 'cargando', 'datos', 'entidad']);
  assert.equal(t.enviados[0].animacion, true);
});

test('criterio 9: «clases» guarda la leyenda normalizada, igual que globalState en la extensión', async () => {
  const sucio = { parecido: true, hermanas: false, juntas: true, entidad: true, basura: 1 };
  const [ext, web] = await ambos({ admin: respuesta, mensajes: [{ type: 'clases', clases: sucio }] });
  assert.deepEqual(web.clases(), ext.clases());
  assert.deepEqual(web.clases(), { parecido: true, hermanas: false, juntas: true, entidad: true });
});

test('criterio 9: «abrirDetalle» avisa con el id solo si es un entero, como en la extensión', async () => {
  const [ext, web] = await ambos({
    admin: respuesta,
    mensajes: [{ type: 'abrirDetalle', id: 12 }, { type: 'abrirDetalle', id: '13' }, { type: 'abrirDetalle', id: 1.5 }, { type: 'abrirDetalle' }, null, { type: 'desconocido' }]
  });
  assert.deepEqual(web.abiertos, [12]);
  assert.deepEqual(web.abiertos, ext.abiertos);
});

test('criterio 9: los tipos de mensaje que atiende son EXACTAMENTE los que atiende GrafoPanel', () => {
  const fuente = fs.readFileSync(path.join(EXT, 'src', 'grafo', 'grafoPanel.js'), 'utf8');
  const atendidos = new Set([...fuente.matchAll(/msg\.type === '(\w+)'/g)].map((m) => m[1]));
  assert.ok(atendidos.size >= 4, 'no se leyeron los tipos de GrafoPanel');
  assert.deepEqual([...TIPOS_ATENDIDOS].sort(), [...atendidos].sort());
});

test('criterio 9: lo que manda a la vista son tipos que el protocolo de puente.js declara', () => {
  const puente = fs.readFileSync(path.join(EXT, 'src', 'grafo', 'vista', 'puente.js'), 'utf8');
  const declarados = new Set([...puente.matchAll(/\{type:'(\w+)'/g)].map((m) => m[1]));
  for (const t of ['cargando', 'ajustes', 'datos', 'entidad', 'sinEntidad', 'error', 'listo', 'recargar', 'clases', 'abrirDetalle']) {
    assert.ok(declarados.has(t), 'puente.js ya no declara ' + t);
  }
  return Promise.all(ESCENARIOS.map(async (e) => {
    const t = montarWeb({ admin: adminDe(e), guardado: e.guardado });
    for (const m of e.mensajes) await t.vista(m);
    for (const m of t.enviados) assert.ok(declarados.has(m.type), 'tipo no declarado: ' + m.type);
  }));
});

test('criterio 13: si la API falla, la vista recibe el error con la causa y reintentar vuelve a pedir', async () => {
  let falla = true;
  const t = montarWeb({ admin: (m) => { if (falla) throw new Error('HTTP 500'); return respuesta(m); } });
  await t.vista({ type: 'listo' });
  const ultimo = t.enviados.at(-1);
  assert.equal(ultimo.type, 'error');
  assert.match(ultimo.mensaje, /HTTP 500/);
  falla = false;
  await t.vista({ type: 'recargar' });
  assert.deepEqual(t.enviados.slice(-3).map((m) => m.type), ['cargando', 'datos', 'entidad']);
});

test('«El motor no ha respondido» solo se antepone cuando no hubo respuesta', async () => {
  for (const [sinRespuesta, esperado] of [
    [true, 'El motor no ha respondido: Failed to fetch'],
    [undefined, 'Failed to fetch']
  ]) {
    const t = montarWeb({ admin: () => { throw Object.assign(new Error('Failed to fetch'), { sinRespuesta }); } });
    await t.vista({ type: 'listo' });
    assert.equal(t.enviados.at(-1).mensaje, esperado);
  }
});

test('criterio 13: sin la API del panel (página abierta suelta) la vista lo dice, no se queda en blanco', async () => {
  const enviados = [];
  const a = crearAnfitrion({
    pedir: null, carpetas: () => [], emitir: (m) => enviados.push(m), abrirSpark: () => {},
    leerClases: () => undefined, guardarClases: () => {}, normalizarClases
  });
  await a.alMensaje({ type: 'listo' });
  assert.equal(enviados.at(-1).type, 'error');
  assert.match(enviados.at(-1).mensaje, /Panel local/);
});

test('criterio 11: la leyenda elegida se recuerda al volver a abrir el panel (almacén local)', async () => {
  const llavero = new Map();
  const almacen = {
    getItem: (k) => (llavero.has(k) ? llavero.get(k) : null),
    setItem: (k, v) => { llavero.set(k, v); }
  };
  const { almacenDeClases } = require(path.join(RAIZ_PANEL, 'mapa', 'anfitrion-web.js'));
  const uno = almacenDeClases(almacen);
  uno.guardar({ parecido: false, hermanas: true, juntas: true, entidad: false });
  assert.ok(llavero.has(CLAVE_CLASES_WEB));
  // «Otra apertura» del panel: un almacén nuevo sobre el mismo almacenamiento.
  assert.deepEqual(almacenDeClases(almacen).leer(), { parecido: false, hermanas: true, juntas: true, entidad: false });
  // Y llega a la vista dentro del mensaje de datos.
  const enviados = [];
  const a = crearAnfitrion({
    pedir: async (ruta) => respuesta(RUTA_A_METODO[ruta]), carpetas: () => [], emitir: (m) => enviados.push(m),
    abrirSpark: () => {}, leerClases: almacenDeClases(almacen).leer, guardarClases: () => {}, normalizarClases
  });
  await a.alMensaje({ type: 'listo' });
  assert.deepEqual(enviados.find((m) => m.type === 'datos').clases, { parecido: false, hermanas: true, juntas: true, entidad: false });
});

test('criterio 11: un almacén bloqueado o con basura no tumba el mapa (se queda en memoria / valores de fábrica)', () => {
  const { almacenDeClases } = require(path.join(RAIZ_PANEL, 'mapa', 'anfitrion-web.js'));
  const bloqueado = { getItem() { throw new Error('bloqueado'); }, setItem() { throw new Error('bloqueado'); } };
  const a = almacenDeClases(bloqueado);
  a.guardar({ parecido: true });
  assert.deepEqual(a.leer(), { parecido: true }, 'en memoria');
  const roto = { getItem: () => '{no es json', setItem() {} };
  assert.equal(almacenDeClases(roto).leer(), undefined);
});

test('instalar: la página del mapa pide al panel que vigile su actividad (contrato marco-página)', () => {
  const { instalar } = require(path.join(RAIZ_PANEL, 'mapa', 'anfitrion-web.js'));
  const vigiladas = [];
  const panel = {
    fetchJSON: () => Promise.resolve({}),
    carpetas: () => [],
    abrirSpark: () => {},
    vigilarActividad: (v) => { vigiladas.push(v); }
  };
  const ventana = { parent: { EngramPanelApi: panel }, localStorage: null };
  ventana.parent.parent = ventana.parent;
  instalar(ventana);
  assert.deepEqual(vigiladas, [ventana]);
  assert.equal(typeof ventana.acquireVsCodeApi, 'function');
});

test('la vista recibe lo del anfitrión por llamada directa y la página no atiende eventos message', async () => {
  const oyentes = [];
  const errores = [];
  const g = {
    localStorage: null,
    addEventListener: (tipo) => { oyentes.push(tipo); },
    console: { error: (e) => { errores.push(e.message); } }
  };
  g.self = g.parent = g;
  vm.createContext(g);
  // Los dos ficheros de verdad y en el orden de la página: el contrato entre ellos es este cruce.
  for (const f of [path.join(RAIZ_PANEL, 'mapa', 'anfitrion-web.js'), path.join(EXT, 'src', 'grafo', 'vista', 'puente.js')]) {
    vm.runInContext(fs.readFileSync(f, 'utf8'), g, { filename: f });
  }
  const recibidos = [];
  g.GrafoVista.puente.escuchar((m) => { recibidos.push(m.type); if (m.type === 'ajustes') throw new Error('fallo de la vista'); });
  g.GrafoVista.puente.enviar({ type: 'listo' });
  assert.deepEqual(recibidos, [], 'en el turno siguiente, como en VS Code');
  await new Promise((r) => setImmediate(r));
  // Un fallo de la vista al recibir uno no corta la carga del anfitrión, y queda en la consola.
  assert.deepEqual(recibidos, ['ajustes', 'cargando', 'error']);
  assert.deepEqual(errores, ['fallo de la vista']);
  assert.equal(oyentes.includes('message'), false);
});

test('instalar: un panel sin vigilarActividad (página suelta o panel antiguo) no rompe el anfitrión', () => {
  const { instalar } = require(path.join(RAIZ_PANEL, 'mapa', 'anfitrion-web.js'));
  const ventana = { parent: null, localStorage: null };
  instalar(ventana);
  assert.equal(typeof ventana.acquireVsCodeApi, 'function');
  const conPanelViejo = { parent: { EngramPanelApi: { fetchJSON() {}, carpetas: () => [], abrirSpark() {} } }, localStorage: null };
  instalar(conPanelViejo);
  assert.equal(typeof conPanelViejo.acquireVsCodeApi, 'function');
});
