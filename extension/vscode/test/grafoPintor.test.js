'use strict';
// Pruebas de pintor.js (elección, respaldo y animación), de los dos adaptadores al contrato común
// (2D y GPU) y de las reglas que los unen. Todo con dobles: ni navegador ni tarjeta gráfica.
// Ejecutar: node --test extension/vscode/test/grafoPintor.test.js

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vista = path.join(__dirname, '..', 'src', 'grafo', 'vista');

// Lo mínimo del navegador que toca dibujo.js: Path2D y un lienzo auxiliar para los halos.
global.Path2D = class { moveTo() {} lineTo() {} arc() {} };
global.document = {
  createElement: () => ({
    width: 0, height: 0,
    getContext: () => ({ createRadialGradient: () => ({ addColorStop() {} }), fillRect() {}, set fillStyle(v) {}, set globalCompositeOperation(v) {} })
  })
};

const pintor = require(path.join(vista, 'pintor'));
const pintorGpu = require(path.join(vista, 'pintorGpu'));
const estilo = require(path.join(vista, 'estilo'));
const luces = require(path.join(vista, 'luces'));
const camaraMod = require(path.join(vista, 'camara'));
const { crearModelo } = require(path.join(vista, 'modelo'));
const ejemplo = require('./datos/grafo-ejemplo.json');

const temaDe = (oscuro) => estilo.leerTema({ getPropertyValue: (v) => (v === '--engram-luz-sumada' ? (oscuro ? '1' : '0') : '') });
const OSCURO = temaDe(true);
const CLARO = temaDe(false);
const tick = () => new Promise((r) => setImmediate(r));

/** Cámara encuadrada sobre los nodos del modelo (la que tendría mapa.js tras cargar los datos). */
function camaraDe(m) {
  return camaraMod.encuadrarYa(camaraMod.crear(m.xs, m.ys, m.zs, m.caja), 800 / 600);
}

/** Modelo con los datos congelados y su entidad. */
function modeloCargado() {
  const m = crearModelo();
  m.cargar(ejemplo.grafo);
  m.ponerEntidad(ejemplo.entidad.revision, ejemplo.entidad.entidad);
  return m;
}

// ── Dobles ──

/** Entorno del navegador controlable: reloj, cola de fotogramas, visibilidad, foco y «reducir movimiento». */
function entornoFalso() {
  const e = { visible: true, foco: true, reducir: false, t: 1000, cola: [], sig: 1, oyentes: [], puestos: [], retirados: [], mostrados: [], n: 0, temporizadores: [] };
  const entorno = {
    crearLienzo: () => Object.assign(lienzo2dFalso(), { id: ++e.n }),
    poner: (l, entrando) => e.puestos.push({ l, entrando }),
    mostrar: (l) => e.mostrados.push(l),
    retirar: (l, suave) => e.retirados.push({ l, suave }),
    visible: () => e.visible,
    enFoco: () => e.foco,
    reducirMovimiento: () => e.reducir,
    esperar: (fn, ms) => { const id = e.sig++; e.temporizadores.push({ id, vence: e.t + ms, fn }); return id; },
    cancelarEspera: (id) => { e.temporizadores = e.temporizadores.filter((x) => x.id !== id); },
    pedirFotograma: (fn) => { const id = e.sig++; e.cola.push({ id, fn }); return id; },
    cancelarFotograma: (id) => { e.cola = e.cola.filter((c) => c.id !== id); },
    ahora: () => e.t,
    alCambiarEntorno: (fn) => { e.oyentes.push(fn); return () => { e.oyentes = e.oyentes.filter((o) => o !== fn); }; }
  };
  /** Pasa `ms` de reloj y ejecuta los fotogramas que había pedidos (como un vsync). */
  e.avanzar = (ms) => {
    e.t += ms;
    const vencidos = e.temporizadores.filter((x) => x.vence <= e.t);
    e.temporizadores = e.temporizadores.filter((x) => x.vence > e.t);
    vencidos.forEach((x) => x.fn());
    const q = e.cola;
    e.cola = [];
    q.forEach((c) => c.fn());
  };
  /** Avisa de un cambio de visibilidad, foco o preferencia de movimiento. */
  e.cambiar = () => e.oyentes.slice().forEach((f) => f());
  return { e, entorno };
}

/** Adaptador de pintura falso con el contrato completo; registra lo que se le hace. */
function adaptadorFalso(nombre, e, { msPorFotograma = 0, falla = null } = {}) {
  const log = [];
  let perder;
  const perdida = new Promise((r) => { perder = r; });
  return {
    nombre, lienzo: { adaptador: nombre }, anima: nombre === 'gpu', log, perder,
    redimensionar: (...x) => log.push(['redimensionar', ...x]),
    cambiarTema: () => log.push(['tema']),
    cargarDatos: () => {
      if (falla === 'datos') { const err = new Error('tope'); err.name = 'TopeSuperado'; throw err; }
      log.push(['datos']);
    },
    cargarEntidad: () => log.push(['entidad']),
    cambiarLuces: () => log.push(['luces']),
    pintar: (f) => { if (falla === 'pintar') throw new Error('unreachable'); log.push(['pintar', f.segundos]); return true; },
    esperar: () => { e.t += msPorFotograma; return Promise.resolve(); },
    perdida: () => perdida,
    radios: () => ({ de: () => 1 }),
    cifras: () => ({}),
    liberar: () => log.push(['liberar'])
  };
}

/** Fábrica de GPU falsa: resuelve con un adaptador o rechaza con un error de nombre estable; `manual` deja decidir a mano. */
function fabricaFalsa(e, { rechazo = null, manual = false, adaptador = {} } = {}) {
  const f = { llamadas: [], adaptadores: [] };
  f.crear = (lienzo, ancho, alto, dpr) => {
    f.llamadas.push({ lienzo, ancho, alto, dpr });
    const hacer = () => {
      if (rechazo) { const err = new Error('detalle'); err.name = rechazo; return Promise.reject(err); }
      const a = adaptadorFalso('gpu', e, adaptador);
      f.adaptadores.push(a);
      return Promise.resolve(a);
    };
    if (!manual) return hacer();
    return new Promise((res, rej) => { f.resolver = () => hacer().then(res, rej); });
  };
  return f;
}

function montar({ tema = OSCURO, preferencia, rechazo, manual, adaptador, datos = true } = {}) {
  const { e, entorno } = entornoFalso();
  const gpu = fabricaFalsa(e, { rechazo, manual, adaptador });
  const modelo = modeloCargado();
  const avisos = [];
  const estado = { ancho: 800, alto: 600, dpr: 1, camara: camaraDe(modelo), clases: estilo.clasesPorDefecto(), hover: -1 };
  const animados = [];
  const p = pintor.crear({ modelo, tema, estado: () => estado, alCambiar: (c) => avisos.push(c), alAnimar: (dt) => animados.push(dt), entorno, gpu, preferencia });
  if (datos) {
    p.datos();
    e.avanzar(16); // el primer dibujo del 2D pide la GPU en el fotograma siguiente
  }
  return { e, p, gpu, avisos, modelo, estado, animados };
}

const pintadas = (a) => a.log.filter((x) => x[0] === 'pintar').length;

// ── Elección y respaldo (spec 17, puntos 1 a 5; criterio 37) ──

// Causa raíz medida con el corpus real en una ventana nueva: pedir la GPU ANTES del primer dibujo del
// 2D dejaba ese dibujo esperando ~2,2 s (el proceso de GPU está ocupado con el adaptador); pedirla
// después lo deja en 0,2 a 0,3 s desde abrir la pestaña y la GPU llega solo ~0,2 s más tarde.
test('tema oscuro: la GPU se pide justo después del primer dibujo del 2D, no antes', async () => {
  const t = montar({ datos: false, manual: true });
  assert.equal(t.gpu.llamadas.length, 0, 'al crear la vista todavía no');
  t.p.datos();
  assert.equal(t.p.nombre(), '2d', 'el primer dibujo es del 2D');
  assert.equal(t.gpu.llamadas.length, 0, 'ni en el mismo instante del dibujo');
  t.e.avanzar(16);
  assert.equal(t.gpu.llamadas.length, 1, 'en el fotograma siguiente');
  assert.deepEqual([t.gpu.llamadas[0].ancho, t.gpu.llamadas[0].alto, t.gpu.llamadas[0].dpr], [800, 600, 1]);
  assert.ok(t.e.temporizadores.length === 0, 'la salvaguarda se cancela');
});

test('si los datos no llegan, la GPU se pide igualmente a los 500 ms y, si llega antes que los datos, pinta ella sola', async () => {
  const t = montar({ datos: false });
  assert.equal(t.gpu.llamadas.length, 0);
  t.e.avanzar(499);
  assert.equal(t.gpu.llamadas.length, 0);
  t.e.avanzar(2);
  assert.equal(t.gpu.llamadas.length, 1);
  assert.equal(t.p.nombre(), null, 'sin datos y sin GPU todavía no hay pintor (no hay nada que pintar)');
  await tick();
  assert.equal(t.p.nombre(), 'gpu');
  assert.deepEqual(t.avisos.at(-1), { nombre: 'gpu', motivo: null });
  assert.equal(t.e.puestos.length, 1, 'no se creó ningún 2D');
});

test('un cambio de tema mientras se espera al primer dibujo no adelanta la petición de la GPU', () => {
  const t = montar({ datos: false });
  t.p.tema(OSCURO);
  assert.equal(t.gpu.llamadas.length, 0);
});

test('el mapa se pinta ya con el 2D y la GPU entra después, con fundido', async () => {
  const t = montar({ manual: true });
  assert.equal(t.p.nombre(), '2d', 'el mapa no espera a la tarjeta gráfica');
  t.e.avanzar(16);
  assert.equal(t.avisos.at(-1).motivo, null, 'tener la GPU pendiente no es un fallo que avisar');
  const lienzo2d = t.p.lienzo();
  t.gpu.resolver();
  await tick();
  assert.equal(t.p.nombre(), 'gpu');
  const g = t.gpu.adaptadores[0];
  assert.deepEqual(g.log.slice(0, 3).map((x) => x[0]), ['tema', 'redimensionar', 'datos'], 'recibe colores, tamaño y datos antes de pintar');
  assert.ok(t.e.retirados.some((r) => r.l === lienzo2d && r.suave === true), 'el 2D se retira con fundido');
  assert.ok(t.e.mostrados.includes(g.lienzo), 'el lienzo de la GPU entra tras su primer dibujo');
  assert.ok(pintadas(g) >= 1);
});

test('si la GPU llega antes que los datos (los de verdad tardaron más de 500 ms) no se llega a crear ningún 2D', async () => {
  const t = montar({ datos: false });
  t.e.avanzar(600);
  await tick();
  t.p.datos();
  t.e.avanzar(16);
  assert.equal(t.p.nombre(), 'gpu');
  assert.equal(t.e.puestos.length, 1, 'solo el lienzo de la GPU');
  assert.ok(pintadas(t.gpu.adaptadores[0]) >= 1);
});

for (const [codigo, motivo] of [
  ['SinWebGpu', /no ofrece WebGPU/], ['SinAdaptador', /tarjeta gráfica utilizable/],
  ['SinDispositivo', /no ha concedido un dispositivo/], ['Superficie', /superficie de dibujo/], ['Modulo', /./]
]) {
  test('sin GPU (' + codigo + '): el mapa se ve con el 2D y la vista dice el motivo', async () => {
    const t = montar({ rechazo: codigo });
    await tick();
    assert.equal(t.p.nombre(), '2d');
    const ultimo = t.avisos.at(-1);
    assert.equal(ultimo.nombre, '2d');
    assert.match(ultimo.motivo, motivo);
    t.e.avanzar(16);
    assert.ok(t.p.repintarAhora() >= 0, 'se pinta');
    assert.ok(t.e.retirados.some((r) => r.l === t.gpu.llamadas[0].lienzo && r.suave === false), 'el lienzo de la GPU fallida se retira');
  });
}

test('tema claro: 2D sin ni tocar la GPU y sin aviso (no es un fallo)', async () => {
  const t = montar({ tema: CLARO });
  await tick();
  assert.equal(t.gpu.llamadas.length, 0);
  assert.equal(t.p.nombre(), '2d');
  assert.equal(t.p.motivo(), null);
  assert.ok(t.avisos.every((a) => a.motivo === null));
});

test('preferencia «2d» fuerza el 2D sin aviso y «gpu» pide la GPU aunque el tema sea claro', async () => {
  const dos = montar({ preferencia: '2d' });
  await tick();
  assert.equal(dos.gpu.llamadas.length, 0);
  assert.equal(dos.p.nombre(), '2d');
  const gpu = montar({ preferencia: 'gpu', tema: CLARO });
  await tick();
  assert.equal(gpu.gpu.llamadas.length, 1);
  assert.equal(gpu.p.nombre(), 'gpu');
});

test('cambio de tema en caliente: oscuro pasa a 2D sin aviso y claro vuelve a pedir la GPU', async () => {
  const t = montar();
  await tick();
  const g1 = t.gpu.adaptadores[0];
  t.p.tema(CLARO);
  assert.equal(t.p.nombre(), '2d');
  assert.equal(t.p.motivo(), null, 'es el tema, no un fallo');
  assert.ok(g1.log.some((x) => x[0] === 'liberar'), 'la GPU se libera');
  t.p.tema(OSCURO);
  await tick();
  assert.equal(t.gpu.llamadas.length, 2);
  assert.equal(t.p.nombre(), 'gpu');
});

test('una GPU que llega tarde, cuando el tema ya es claro, se libera y no se usa', async () => {
  const t = montar({ manual: true });
  t.p.tema(CLARO);
  t.gpu.resolver();
  await tick();
  assert.equal(t.p.nombre(), '2d');
  assert.ok(t.gpu.adaptadores[0].log.some((x) => x[0] === 'liberar'));
});

test('pérdida del dispositivo con el mapa abierto: pasa al 2D sin recargar, dice el motivo y no reintenta', async () => {
  const t = montar();
  await tick();
  t.gpu.adaptadores[0].perder({ reason: 'unknown', message: 'x' });
  await tick();
  assert.equal(t.p.nombre(), '2d');
  assert.match(t.p.motivo(), /se ha perdido el dispositivo gráfico/);
  t.p.tema(CLARO);
  t.p.tema(OSCURO);
  await tick();
  assert.equal(t.gpu.llamadas.length, 1, 'tras perder la GPU no se vuelve a pedir en esta vista');
  assert.equal(t.p.nombre(), '2d');
});

test('liberar el pintor GPU uno mismo (reason destroyed) no se toma por una pérdida', async () => {
  const t = montar();
  await tick();
  const g = t.gpu.adaptadores[0];
  t.p.tema(CLARO); // libera la GPU a propósito
  g.perder({ reason: 'destroyed', message: '' });
  await tick();
  assert.equal(t.p.motivo(), null);
});

test('lentitud: si los primeros 30 fotogramas tardan de media más de 33 ms, pasa al 2D con el motivo', async () => {
  const t = montar({ adaptador: { msPorFotograma: 40 } });
  await tick();
  for (let i = 0; i < pintor.SONDEO_FOTOGRAMAS; i++) { t.p.repintarAhora(); await tick(); }
  assert.equal(t.p.nombre(), '2d');
  assert.match(t.p.motivo(), /va lenta \(40 ms por fotograma/);
});

test('lentitud: una GPU que cumple (20 ms de media) se queda', async () => {
  const t = montar({ adaptador: { msPorFotograma: 20 } });
  await tick();
  for (let i = 0; i < pintor.SONDEO_FOTOGRAMAS + 5; i++) { t.p.repintarAhora(); await tick(); }
  assert.equal(t.p.nombre(), 'gpu');
  assert.equal(t.p.motivo(), null);
});

test('lentitud: la media se juzga a los 30 fotogramas, no antes', async () => {
  const t = montar({ adaptador: { msPorFotograma: 90 } });
  await tick();
  for (let i = 0; i < pintor.SONDEO_FOTOGRAMAS - 2; i++) { t.p.repintarAhora(); await tick(); }
  assert.equal(t.p.nombre(), 'gpu', 'aún no hay 30 fotogramas');
});

test('una excepción del módulo al pintar (trampa de wasm) también cae al 2D', async () => {
  const t = montar({ adaptador: { falla: 'pintar' } });
  await tick();
  t.p.repintarAhora();
  assert.equal(t.p.nombre(), '2d');
  assert.match(t.p.motivo(), /el pintor con GPU ha fallado \(unreachable\)/);
});

test('si la GPU no admite los datos (tope superado) cae al 2D y el mapa se sigue viendo', async () => {
  const t = montar({ adaptador: { falla: 'datos' } });
  await tick();
  assert.equal(t.p.nombre(), '2d');
  assert.equal(t.avisos.at(-1).nombre, '2d');
  assert.ok(t.avisos.at(-1).motivo);
});

test('los avisos solo se emiten cuando algo cambia', async () => {
  const t = montar({ datos: false });
  t.e.avanzar(600);
  await tick();
  const n = t.avisos.length;
  t.p.datos();
  t.p.entidad();
  t.p.luces();
  assert.equal(t.avisos.length, n);
});

test('el motivo de cada fallo con nombre estable sale en español y el desconocido enseña su mensaje', () => {
  assert.match(pintor.motivoDe({ name: 'SinWebGpu', message: 'x' }), /WebGPU/);
  assert.match(pintor.motivoDe({ name: 'Rara', message: 'boom' }), /ha fallado \(boom\)/);
  assert.equal(pintor.motivoDe({ name: 'Modulo', message: 'no se pudo cargar' }), 'no se pudo cargar');
});

// ── Notificaciones a la GPU activa ──

test('los cambios de entidad, luces, tema y tamaño llegan al pintor activo sin recargar los datos', async () => {
  const t = montar();
  await tick();
  const g = t.gpu.adaptadores[0];
  const antes = g.log.filter((x) => x[0] === 'datos').length;
  t.p.entidad();
  t.p.luces();
  t.p.tema(OSCURO);
  t.p.tamano(500, 400, 2);
  assert.deepEqual(g.log.slice(-4).map((x) => x[0]), ['entidad', 'luces', 'tema', 'redimensionar']);
  assert.deepEqual(g.log.at(-1), ['redimensionar', 500, 400, 2]);
  assert.equal(g.log.filter((x) => x[0] === 'datos').length, antes);
});

// ── Animación (spec 17; criterio 40) ──

/** Pasa `segundos` de reloj a `hz` fotogramas por segundo y devuelve lo pintado por el adaptador. */
function correr(t, g, segundos, hz = 60) {
  const antes = pintadas(g);
  for (let i = 0; i < segundos * hz; i++) t.e.avanzar(1000 / hz);
  return pintadas(g) - antes;
}

test('animación: con GPU, pestaña visible y en primer plano se pinta a un máximo de 30 fotogramas por segundo', async () => {
  const t = montar();
  await tick();
  const g = t.gpu.adaptadores[0];
  const a60 = correr(t, g, 2, 60);
  assert.ok(a60 >= 55 && a60 <= 62, 'a 60 Hz salen unos 30 por segundo: ' + a60);
  const a144 = correr(t, g, 2, 144);
  assert.ok(a144 >= 55 && a144 <= 62, 'a 144 Hz también: ' + a144);
});

test('animación: el reloj avanza mientras se anima, y el tope entre fotogramas evita saltos', async () => {
  const t = montar();
  await tick();
  const g = t.gpu.adaptadores[0];
  correr(t, g, 1, 60);
  const instantes = g.log.filter((x) => x[0] === 'pintar').map((x) => x[1]);
  assert.ok(instantes.at(-1) > instantes[0] + 0.8, 'avanza');
  t.e.visible = false; t.e.cambiar();
  t.e.t += 60000;
  t.e.visible = true; t.e.cambiar();
  t.e.avanzar(16);
  const ultimos = g.log.filter((x) => x[0] === 'pintar').map((x) => x[1]);
  assert.ok(ultimos.at(-1) - ultimos.at(-2) <= 0.1 + 1e-9, 'tras una pausa larga el salto se acota');
});

// Criterio 40: con la pestaña oculta o la ventana en segundo plano NO se pinta ningún fotograma.
for (const [causa, aplicar] of [
  ['la pestaña oculta', (e) => { e.visible = false; }],
  ['la ventana en segundo plano', (e) => { e.foco = false; }],
  ['«reducir movimiento» del sistema', (e) => { e.reducir = true; }]
]) {
  test('animación parada con ' + causa + ': cero fotogramas pintados y ni un fotograma pedido', async () => {
    const t = montar();
    await tick();
    const g = t.gpu.adaptadores[0];
    assert.ok(correr(t, g, 1) > 0, 'antes de parar sí se anima');
    aplicar(t.e);
    t.e.cambiar();
    assert.equal(t.e.cola.length, 0, 'no queda ninguna petición de fotograma');
    assert.equal(correr(t, g, 3), 0);
  });
}

test('animación: se reanuda al volver la pestaña', async () => {
  const t = montar();
  await tick();
  const g = t.gpu.adaptadores[0];
  t.e.visible = false; t.e.cambiar();
  assert.equal(correr(t, g, 1), 0);
  t.e.visible = true; t.e.cambiar();
  assert.ok(correr(t, g, 1) > 20);
});

test('animación desactivada con el ajuste: imagen fija, y el ajuste se puede cambiar en caliente', async () => {
  const t = montar();
  await tick();
  const g = t.gpu.adaptadores[0];
  t.p.animacion(false);
  assert.equal(t.e.cola.length, 0);
  assert.equal(correr(t, g, 2), 0);
  t.p.animacion(true);
  assert.ok(correr(t, g, 1) > 20);
});

test('sin animación solo se pinta cuando algo cambia, y el instante es siempre el mismo (imagen fija)', async () => {
  const t = montar();
  await tick();
  const g = t.gpu.adaptadores[0];
  t.p.animacion(false);
  const antes = pintadas(g);
  t.e.avanzar(500);
  assert.equal(pintadas(g), antes, 'nadie pidió pintar');
  t.p.pedirRepintado(); t.p.pedirRepintado(); // se funden en un solo fotograma
  t.e.avanzar(16);
  t.e.avanzar(5000);
  t.p.pedirRepintado();
  t.e.avanzar(16);
  assert.equal(pintadas(g), antes + 2);
  const instantes = g.log.filter((x) => x[0] === 'pintar').map((x) => x[1]);
  assert.equal(new Set(instantes.slice(-3)).size, 1, 'el reloj no corre sin animación');
});

test('el 2D nunca se anima: no hay bucle de fotogramas', async () => {
  const t = montar({ tema: CLARO });
  t.e.avanzar(16);
  t.e.avanzar(1000);
  assert.equal(t.e.cola.length, 0);
});

test('un cambio pedido con la pestaña oculta se pinta al volver a verse, no antes', async () => {
  const t = montar();
  await tick();
  const g = t.gpu.adaptadores[0];
  t.p.animacion(false);
  t.e.visible = false; t.e.cambiar();
  const antes = pintadas(g);
  t.p.pedirRepintado();
  t.e.avanzar(16);
  assert.equal(pintadas(g), antes, 'oculta: nada');
  t.e.visible = true; t.e.cambiar();
  t.e.avanzar(16);
  assert.equal(pintadas(g), antes + 1);
});

test('liberar cancela todo: sin fotogramas, sin escuchar el entorno y con el lienzo retirado', async () => {
  const t = montar();
  await tick();
  const g = t.gpu.adaptadores[0];
  t.p.liberar();
  assert.equal(t.e.cola.length, 0);
  assert.equal(t.e.oyentes.length, 0);
  assert.ok(g.log.some((x) => x[0] === 'liberar'));
  assert.ok(t.e.retirados.some((r) => r.l === g.lienzo));
});

// ── Los dos adaptadores cumplen el MISMO contrato (criterio 38) ──

/** Lienzo y contexto 2D que registran lo pintado. */
function lienzo2dFalso() {
  const reg = [];
  const ctx = {
    reg, globalCompositeOperation: 'source-over', globalAlpha: 1, strokeStyle: '', fillStyle: '', lineWidth: 1,
    setTransform() {}, clearRect() {}, beginPath() {}, arc() {}, drawImage() {}, getImageData() { return {}; },
    stroke(p) { if (p) reg.push({ tipo: 'linea', op: ctx.globalCompositeOperation, color: ctx.strokeStyle }); },
    fill() { reg.push({ tipo: 'punto', color: ctx.fillStyle }); }
  };
  return { width: 0, height: 0, getContext: () => ctx, ctx };
}

/** Pintor de wasm falso (la puerta del crate) que registra cada llamada. */
function wasmFalso() {
  const llamadas = [];
  const rec = (n, r) => (...args) => { llamadas.push([n, ...args]); return r; };
  return {
    llamadas,
    redimensionar: rec('redimensionar'), fijarColores: rec('fijarColores'), cargarNodos: rec('cargarNodos'),
    actualizarLuces: rec('actualizarLuces'), cargarPares: rec('cargarPares'), fijarClases: rec('fijarClases'),
    fijarSenalado: rec('fijarSenalado'), fijarCamara: rec('fijarCamara'), pintar: rec('pintar', true),
    esperarGpu: () => Promise.resolve(), perdida: () => new Promise(() => {}), cifras: () => ({ nodos: 0 }), liberar: rec('liberar')
  };
}

/** Fotograma como lo arma pintor.js: la cámara y su proyección calculada una vez. */
function fotograma(modelo, extra) {
  const camara = camaraDe(modelo);
  return Object.assign({
    ancho: 800, alto: 600, dpr: 1, modelo, camara, proy: camaraMod.proyeccion(camara, 800, 600),
    clases: estilo.clasesPorDefecto(), hover: -1, tema: OSCURO, segundos: 3
  }, extra);
}

test('los dos adaptadores traen todo el contrato y lo ejecutan sin fallar con la misma escena', async () => {
  const m = modeloCargado();
  const a2 = pintor.crearAdaptador2d(lienzo2dFalso());
  const ag = pintorGpu.adaptar(wasmFalso(), { gpu: true });
  for (const a of [a2, ag]) {
    assert.deepEqual(pintor.faltasDeContrato(a), [], a.nombre);
    a.redimensionar(800, 600, 2);
    a.cambiarTema(OSCURO);
    a.cargarDatos(m);
    a.cargarEntidad(m);
    a.cambiarLuces(m);
    assert.equal(a.pintar(fotograma(m)), true);
    assert.equal(typeof a.cifras(), 'object');
    await a.esperar();
    assert.equal(typeof a.perdida().then, 'function');
    const r = a.radios(m);
    assert.equal(typeof r.de, 'function');
    for (let i = 0; i < m.n; i++) {
      assert.ok(r.de(i, 1) > 0 && r.de(i, 2) === 2 * r.de(i, 1), a.nombre + ' radio ' + i + ': proporcional a la escala por distancia');
    }
    a.liberar();
  }
  assert.deepEqual([a2.nombre, ag.nombre], ['2d', 'gpu']);
  assert.deepEqual([a2.anima, ag.anima], [false, true]);
});

test('la lista del contrato detecta lo que le falta a un adaptador', () => {
  assert.equal(pintor.faltasDeContrato({ nombre: 'x', lienzo: {}, anima: false }).length, pintor.CONTRATO.metodos.length);
  assert.ok(pintor.faltasDeContrato({}).includes('nombre'));
});

test('2D: el color de cada punto es el neutro o el del proyecto que decidió el modelo (un solo dueño)', () => {
  const m = modeloCargado();
  const l = lienzo2dFalso();
  pintor.crearAdaptador2d(l).pintar(fotograma(m, { tema: CLARO }));
  const colores = new Set(l.ctx.reg.filter((r) => r.tipo === 'punto').map((r) => r.color));
  assert.deepEqual(colores, new Set([CLARO.neutro, CLARO.paleta[0]]), 'solo hay un proyecto encendido: su color y el neutro');
  m.alternarProyecto(1);
  const l2 = lienzo2dFalso();
  pintor.crearAdaptador2d(l2).pintar(fotograma(m, { tema: CLARO }));
  const c2 = new Set(l2.ctx.reg.filter((r) => r.tipo === 'punto').map((r) => r.color));
  assert.ok(c2.has(CLARO.paleta[0]) && c2.has(CLARO.paleta[1]), 'el segundo proyecto toma el SEGUNDO color, no el de su posición');
});

test('2D oscuro: luz sumada en las tres clases fuertes y las líneas de ENTIDAD se pintan sin sumar', () => {
  const m = modeloCargado();
  const l = lienzo2dFalso();
  pintor.crearAdaptador2d(l).pintar(fotograma(m, { clases: { parecido: true, hermanas: true, juntas: true, entidad: true } }));
  const operacion = (clave) => new Set(l.ctx.reg.filter((r) => r.tipo === 'linea' && r.color === OSCURO.clases[clave]).map((r) => r.op));
  for (const fuerte of ['parecido', 'hermanas', 'juntas']) assert.deepEqual(operacion(fuerte), new Set(['lighter']), fuerte);
  assert.deepEqual(operacion('entidad'), new Set(['source-over']));
});

test('2D claro: nada se suma (ni siquiera las clases fuertes)', () => {
  const m = modeloCargado();
  const l = lienzo2dFalso();
  pintor.crearAdaptador2d(l).pintar(fotograma(m, { tema: CLARO, clases: { parecido: true, hermanas: true, juntas: true, entidad: true } }));
  assert.ok(l.ctx.reg.length > 0);
  assert.ok(l.ctx.reg.filter((r) => r.tipo === 'linea').every((r) => r.op === 'source-over'));
});

test('2D: redimensionar fija los píxeles del lienzo con la densidad y radios usa el del modelo por la escala de profundidad', () => {
  const l = lienzo2dFalso();
  const a = pintor.crearAdaptador2d(l);
  a.redimensionar(300, 200, 1.5);
  assert.deepEqual([l.width, l.height], [450, 300]);
  a.redimensionar(0, 0, 1);
  assert.deepEqual([l.width, l.height], [1, 1]);
  const m = modeloCargado();
  const r = a.radios(m);
  assert.equal(r.de(0, 1), m.radios[0]);
  assert.equal(r.de(0, 1.5), m.radios[0] * 1.5);
});

// ── Adaptador GPU: qué le pasa a la puerta del crate ──

test('GPU: colores, nodos y pares por clase (hermanas con peso 1) en el orden del contrato del crate', () => {
  const m = modeloCargado();
  const w = wasmFalso();
  const a = pintorGpu.adaptar(w, {});
  a.cambiarTema(OSCURO);
  a.cargarDatos(m);
  const nombres = w.llamadas.map((c) => c[0]);
  assert.deepEqual(nombres, ['fijarColores', 'cargarNodos', 'cargarPares', 'cargarPares', 'cargarPares', 'cargarPares']);
  const colores = w.llamadas[0];
  assert.deepEqual([colores[1].length, colores[2].length, colores[3].length, colores[4].length], [12, 3, 3, 3 * (1 + estilo.NUM_COLORES_PROYECTO)]);
  const nodos = w.llamadas[1];
  assert.equal(nodos[1], m.ids);
  assert.equal(nodos[2], m.xs);
  assert.equal(nodos[3], m.ys);
  assert.equal(nodos[4], m.zs, 'tres coordenadas por nodo');
  assert.equal(nodos[5], m.importancias);
  assert.equal(nodos[6], m.niveles);
  assert.equal(nodos[7], m.colorDeNodo);
  const pares = w.llamadas.filter((c) => c[0] === 'cargarPares');
  assert.deepEqual(pares.map((c) => c[1]), [0, 1, 2, 3], 'código de clase = posición en CLASES');
  assert.ok(Array.from(pares[1][4]).every((p) => p === 1), 'hermanas: peso 1');
  assert.equal(pares[3][2], m.relaciones.entidad.a);
});

test('GPU: la entidad que llega después se carga sola, como clase 3, sin recargar los nodos', () => {
  const m = crearModelo();
  m.cargar(ejemplo.grafo);
  const w = wasmFalso();
  const a = pintorGpu.adaptar(w, {});
  a.cargarDatos(m);
  assert.equal(w.llamadas.filter((c) => c[0] === 'cargarPares').length, 3, 'sin entidad todavía');
  w.llamadas.length = 0;
  m.ponerEntidad(ejemplo.entidad.revision, ejemplo.entidad.entidad);
  a.cargarEntidad(m);
  assert.deepEqual(w.llamadas.map((c) => [c[0], c[1]]), [['cargarPares', 3]]);
});

test('GPU: encender un proyecto solo cambia luces y colores de nodo (no la geometría)', () => {
  const m = modeloCargado();
  const w = wasmFalso();
  const a = pintorGpu.adaptar(w, {});
  a.cargarDatos(m);
  w.llamadas.length = 0;
  m.alternarProyecto(1);
  a.cambiarLuces(m);
  assert.deepEqual(w.llamadas.map((c) => c[0]), ['actualizarLuces']);
  assert.equal(w.llamadas[0][1], m.niveles);
  assert.equal(w.llamadas[0][2], m.colorDeNodo);
});

test('GPU: por fotograma solo viaja la cámara; la máscara de clases y el señalado, solo si cambian', () => {
  const m = modeloCargado();
  const w = wasmFalso();
  const a = pintorGpu.adaptar(w, {});
  const c1 = { parecido: true, hermanas: false, juntas: true, entidad: false };
  const f = fotograma(m, { clases: c1, hover: 4 });
  a.pintar(f);
  assert.deepEqual(w.llamadas.map((c) => c[0]), ['fijarClases', 'fijarSenalado', 'fijarCamara', 'pintar']);
  assert.equal(w.llamadas[0][1], 0b0101, 'bit 1 << código de clase');
  assert.equal(w.llamadas[1][1], 4);
  assert.deepEqual(w.llamadas[2].slice(1), [f.proy.m, f.proy.dist, f.proy.radio], 'la matriz de camara.js, sin recalcularla');
  w.llamadas.length = 0;
  a.pintar(fotograma(m, { clases: c1, hover: 4 }));
  assert.deepEqual(w.llamadas.map((c) => c[0]), ['fijarCamara', 'pintar']);
  w.llamadas.length = 0;
  a.pintar(fotograma(m, { clases: estilo.clasesPorDefecto(), hover: -1 }));
  assert.deepEqual(w.llamadas.map((c) => c[0]), ['fijarClases', 'fijarSenalado', 'fijarCamara', 'pintar']);
  assert.equal(w.llamadas[0][1], 0b0111);
  assert.equal(w.llamadas[1][1], -1);
});

test('GPU: tras recargar los nodos el crate olvida el señalado y el adaptador lo vuelve a mandar', () => {
  const m = modeloCargado();
  const w = wasmFalso();
  const a = pintorGpu.adaptar(w, {});
  a.pintar(fotograma(m, { hover: 3 }));
  a.cargarDatos(m);
  w.llamadas.length = 0;
  a.pintar(fotograma(m, { hover: 3 }));
  assert.ok(w.llamadas.some((c) => c[0] === 'fijarSenalado' && c[1] === 3));
});

test('GPU: el tamaño del lienzo va en píxeles de dispositivo y nunca es 0', () => {
  const w = wasmFalso();
  const a = pintorGpu.adaptar(w, {});
  a.redimensionar(300, 200, 1.5);
  a.redimensionar(0, 0, 2);
  assert.deepEqual(w.llamadas[0], ['redimensionar', 450, 300, 1.5]);
  assert.deepEqual(w.llamadas[1], ['redimensionar', 1, 1, 2]);
});

test('GPU: crear falla con un error de nombre estable si no hay WebGPU, y no descarga el módulo', async () => {
  let cargas = 0;
  await assert.rejects(pintorGpu.crear({}, 800, 600, 1, { hayGpu: () => false, cargarModulo: () => { cargas++; } }), (e) => e.name === 'SinWebGpu');
  assert.equal(cargas, 0);
  const err = new Error('sin adaptador');
  err.name = 'SinAdaptador';
  const sinAdaptador = { Pintor: { crear: () => Promise.reject(err) } };
  await assert.rejects(pintorGpu.crear({}, 800, 600, 1, { hayGpu: () => true, cargarModulo: () => Promise.resolve(sinAdaptador) }), (e) => e === err);
  let medida = null;
  const bueno = { Pintor: { crear: (l, w, h, d) => { medida = [w, h, d]; return Promise.resolve(wasmFalso()); } } };
  const a = await pintorGpu.crear({}, 800, 600, 2, { hayGpu: () => true, cargarModulo: () => Promise.resolve(bueno) });
  assert.equal(a.nombre, 'gpu');
  assert.deepEqual(medida, [1600, 1200, 2], 'el crate recibe píxeles de dispositivo');
});

// ── Radio de toque ──

/** Constante del crate por su nombre, leída del fuente de ajustes. */
function ajusteDelCrate(nombre) {
  const fuente = fs.readFileSync(path.join(__dirname, '..', 'pintor', 'src', 'ajustes.rs'), 'utf8');
  const m = new RegExp(nombre + ': f32 = ([0-9.]+);').exec(fuente);
  assert.ok(m, 'no está ' + nombre + ' en ajustes.rs');
  return Number(m[1]);
}

// Causa raíz: el cuerpo de GPU no se ve del tamaño del círculo del 2D, y la puerta del crate no
// expone su radio. Los números viven copiados en pintorGpu.js; si el aspecto se retoca en el crate
// (fase 6c) sin retocarlos aquí, tocar donde no se ve rompería el criterio 38. Esta prueba lo impide.
test('los radios de cuerpo que usa el toque coinciden con los ajustes del crate', () => {
  const c = pintorGpu.CUERPO;
  assert.equal(c.base, ajusteDelCrate('CUE_RADIO_BASE_PX'));
  assert.equal(c.importancia, ajusteDelCrate('CUE_RADIO_IMPORTANCIA_PX'));
  assert.equal(c.apagado, ajusteDelCrate('CUE_RADIO_APAGADO'));
});

test('GPU: el radio visible sigue a la escala por distancia y es menor si no está a plena luz', () => {
  const m = crearModelo();
  m.cargar({
    nodos: [[1, 0, 0, 0, 1, 0], [2, 1, 0, 0, 1, -1], [3, 2, 0, 0, 0, 0]], textos: [[], [], []],
    proyectos: [{ nombre: 'P', n: 2, encendido: true }], relaciones: {}, caja: [0, 0, 0, 2, 0, 0], revision: 'r'
  });
  const a = pintorGpu.adaptar(wasmFalso(), {});
  const r = a.radios(m);
  const c = pintorGpu.CUERPO;
  assert.equal(r.de(0, 1), c.base + c.importancia, 'importancia 1 a plena luz, a la distancia del centro');
  assert.equal(r.de(2, 1), c.base, 'importancia 0');
  assert.ok(Math.abs(r.de(1, 1) - (c.base + c.importancia) * c.apagado) < 1e-9, 'el que no está a plena luz es más pequeño');
  assert.ok(Math.abs(r.de(0, 2) - 2 * r.de(0, 1)) < 1e-9, 'proporcional a la escala por distancia');
  assert.equal(m.niveles[0], luces.PLENA);
});

// ── El giro automático lo permite pintor.js y solo en las condiciones de la animación (criterio 52) ──

test('giro automático: pintor.js avisa a la cámara solo mientras se anima (GPU, visible, con foco, ajuste y sin reducir)', async () => {
  const t = montar();
  await tick(); // la GPU entra
  for (let i = 0; i < 6; i++) t.e.avanzar(40);
  assert.ok(t.animados.length > 0, 'con GPU y la animación activa avisa');
  assert.ok(t.animados.every((dt) => dt >= 0 && dt <= 0.1) && t.animados.some((dt) => dt > 0), 'los segundos entre fotogramas, con tope');
});

for (const [causa, ajustar] of [
  ['la pestaña oculta', (e) => { e.visible = false; }],
  ['la ventana en segundo plano', (e) => { e.foco = false; }],
  ['«reducir movimiento»', (e) => { e.reducir = true; }]
]) {
  test('giro automático: con ' + causa + ' la cámara no recibe ningún aviso', async () => {
    const t = montar();
    await tick();
    for (let i = 0; i < 3; i++) t.e.avanzar(40);
    assert.ok(t.animados.length > 0, 'antes de la causa sí se anima');
    t.animados.length = 0;
    ajustar(t.e);
    t.e.cambiar();
    for (let i = 0; i < 6; i++) t.e.avanzar(40);
    assert.equal(t.animados.length, 0);
  });
}

test('giro automático: con el ajuste desactivado o con el pintor 2D la cámara no gira', async () => {
  const a = montar();
  await tick();
  a.e.avanzar(40);
  a.p.animacion(false);
  a.animados.length = 0;
  for (let i = 0; i < 6; i++) a.e.avanzar(40);
  assert.equal(a.animados.length, 0, 'ajuste desactivado');
  const b = montar({ tema: CLARO });
  b.e.avanzar(40);
  for (let i = 0; i < 6; i++) b.e.avanzar(40);
  assert.equal(b.animados.length, 0, 'el 2D nunca se anima');
});

// ── Solo pintor.js y pintorGpu.js saben de la GPU ──

test('ningún otro fichero de la vista menciona wasm ni WebGPU', () => {
  const permitidos = new Set(['pintor.js', 'pintorGpu.js']);
  const culpables = fs.readdirSync(vista)
    .filter((f) => f.endsWith('.js') && !permitidos.has(f))
    .filter((f) => /wasm|navigator\.gpu|webgpu|requestAdapter/i.test(fs.readFileSync(path.join(vista, f), 'utf8')));
  assert.deepEqual(culpables, []);
});

test('mapa.js solo llama al pintor por su fachada: no usa dibujo ni toca lienzos', () => {
  const fuente = fs.readFileSync(path.join(vista, 'mapa.js'), 'utf8');
  assert.doesNotMatch(fuente, /dibujo\.|getContext|GrafoVista\.pintorGpu/);
});
