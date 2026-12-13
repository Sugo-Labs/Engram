'use strict';
// Prueba de la parte PURA de la actualización (actualizarPlan.js): sin stub de `vscode`, sin disco y
// sin procesos. La coherencia de versiones y la tabla desenlace → qué mostrar se prueban aquí, sin
// stub; el orquestador que toca la ventana se prueba en smoke.js.
// Ejecutar: node --test extension/vscode/test/actualizarPlan.test.js

const test = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');
const {
  decidirCoherencia, parsearOrdenRecuperacion, planDesenlaceMotor, planExtension,
  textoExtensionAdelantada, textoExtensionInstalada, textoFalloInstalacion, componerResumen,
} = require(path.join(__dirname, '..', 'src', 'actualizarPlan'));

/** Desenlace normalizado con los valores por defecto del núcleo, con lo que cambie `o`. */
const desenlace = (o) => {
  const d = {
    desenlace: 'al_dia', codigo: 0, exito: true, instalada: '5.0.0', anterior: null, nueva: null,
    protoCambia: false, avisos: [], motivo: null, orden: null, cola: '', ...o,
  };
  // `quedo` lo da el núcleo (nueva, o instalada sin ella); salvo que el caso lo fije, se calcula igual.
  return { quedo: d.nueva || d.instalada, ...d };
};

test('decidirCoherencia: igual, extensión por detrás y extensión por delante', () => {
  assert.equal(decidirCoherencia('5.1.0', '5.1.0'), 'igual');
  assert.equal(decidirCoherencia('5.1.0', '5.0.9'), 'actualizar_extension');
  assert.equal(decidirCoherencia('5.1.0', '0.9.1'), 'actualizar_extension');
  assert.equal(decidirCoherencia('5.1.0', '5.1.1'), 'actualizar_motor');
  assert.equal(decidirCoherencia('5.1.0', '6.0.0'), 'actualizar_motor');
  // Comparación numérica, no de texto: 5.10.0 > 5.9.0.
  assert.equal(decidirCoherencia('5.10.0', '5.9.0'), 'actualizar_extension');
});

test('decidirCoherencia: ignora el pre-lanzamiento y NO afirma nada con versiones ilegibles', () => {
  assert.equal(decidirCoherencia('5.1.0', '5.1.0-rc.1'), 'igual');
  for (const malo of [null, undefined, '', 'x', '5', '5.1', 'v5.1.0', 0]) {
    assert.equal(decidirCoherencia(malo, '5.1.0'), 'desconocida', 'motor ' + String(malo));
    assert.equal(decidirCoherencia('5.1.0', malo), 'desconocida', 'extensión ' + String(malo));
  }
});

test('parsearOrdenRecuperacion: solo la forma exacta de Rust, y como proceso (sin shell)', () => {
  assert.deepEqual(parsearOrdenRecuperacion('"C:\\Raíz con espacios\\bin\\engram.exe" actualizar --recuperar'),
    { ejecutable: 'C:\\Raíz con espacios\\bin\\engram.exe', args: ['actualizar', '--recuperar'] });
  assert.deepEqual(parsearOrdenRecuperacion('"/r/bin/engram-anterior-5.0.0" actualizar --recuperar'),
    { ejecutable: '/r/bin/engram-anterior-5.0.0', args: ['actualizar', '--recuperar'] });
  // Cualquier añadido, otra orden o forma distinta NO se ejecuta.
  for (const mala of [
    '"x" actualizar --recuperar && calc', '"x" actualizar --recuperar; rm -rf /', 'x actualizar --recuperar',
    '"x" actualizar --volver', '"x" actualizar --recuperar --si', 'node "x" actualizar --recuperar',
    '""  actualizar --recuperar', '"a"b" actualizar --recuperar', '"x\ny" actualizar --recuperar', '"x" actualizar --recuperar\n',
    '', null, undefined, 7,
  ]) {
    assert.equal(parsearOrdenRecuperacion(mala), null, JSON.stringify(mala));
  }
});

// Una fila por desenlace de la tabla 2.3 de la especificación.
test('planDesenlaceMotor: actualizada (código 0) informa de vA a vN y encadena la extensión', () => {
  const p = planDesenlaceMotor(desenlace({ desenlace: 'actualizada', anterior: '5.0.0', nueva: '5.1.0', instalada: '5.1.0' }));
  assert.equal(p.nivel, 'info');
  assert.match(p.mensaje, /actualizado de v5\.0\.0 a v5\.1\.0/);
  assert.match(p.mensaje, /Reinicia tu cliente MCP/);
  assert.doesNotMatch(p.mensaje, /IMPRESCINDIBLE/);
  assert.equal(p.encadenar, true);
  assert.equal(p.modal, false);
});

test('planDesenlaceMotor: actualizada con cambio de protocolo refuerza el aviso y muestra los avisos de Rust', () => {
  const p = planDesenlaceMotor(desenlace({
    desenlace: 'actualizada', anterior: '5.0.0', nueva: '5.1.0', instalada: '5.1.0', protoCambia: true,
    avisos: ['el cableado posterior falló: ejecuta «engram instalar --apply»'],
  }));
  assert.match(p.mensaje, /IMPRESCINDIBLE reiniciar el cliente MCP/);
  assert.match(p.mensaje, /el cableado posterior falló/);
});

test('planDesenlaceMotor: al_dia, recuperada y vuelta_manual son info; solo al_dia encadena', () => {
  const alDia = planDesenlaceMotor(desenlace({ desenlace: 'al_dia' }));
  assert.deepEqual([alDia.nivel, alDia.encadenar], ['info', true]);
  assert.match(alDia.mensaje, /ya está en la última versión \(v5\.0\.0\)/);
  const rec = planDesenlaceMotor(desenlace({ desenlace: 'recuperada' }));
  assert.deepEqual([rec.nivel, rec.encadenar], ['info', false]);
  assert.match(rec.mensaje, /recuperado/);
  const vm = planDesenlaceMotor(desenlace({ desenlace: 'vuelta_manual', motivo: 'se restauró a mano' }));
  assert.deepEqual([vm.nivel, vm.encadenar], ['info', false]);
  assert.match(vm.mensaje, /se restauró a mano/);
});

test('planDesenlaceMotor: cita la versión en que QUEDÓ el motor (quedo), no la del proceso que corrió la orden', () => {
  // Forma real de Rust: `instalada` es el ejecutable que corrió (el viejo) y `nueva` la colocada.
  const act = planDesenlaceMotor(desenlace({ desenlace: 'actualizada', anterior: '5.0.0', nueva: '5.1.0', instalada: '5.0.0', quedo: '5.1.0' }));
  assert.match(act.mensaje, /actualizado de v5\.0\.0 a v5\.1\.0/);
  const vm = planDesenlaceMotor(desenlace({ desenlace: 'vuelta_manual', anterior: '5.1.0', nueva: '5.0.0', instalada: '5.1.0', quedo: '5.0.0' }));
  assert.match(vm.mensaje, /versión anterior \(v5\.0\.0\)/);
});

test('planDesenlaceMotor: vuelta (código 1) es un aviso con el motivo y los avisos, y no encadena', () => {
  const p = planDesenlaceMotor(desenlace({ desenlace: 'vuelta', codigo: 1, exito: false, motivo: 'la base no migró', avisos: ['aviso uno'] }));
  assert.equal(p.nivel, 'aviso');
  assert.match(p.mensaje, /volvió a la versión anterior: la base no migró/);
  assert.match(p.mensaje, /aviso uno/);
  assert.equal(p.encadenar, false);
});

test('planDesenlaceMotor: manual (código 2) es un modal con la orden copiable y su forma lanzable', () => {
  const orden = '"/r/bin/engram" actualizar --recuperar';
  const p = planDesenlaceMotor(desenlace({ desenlace: 'manual', codigo: 2, exito: false, motivo: 'diario ilegible', orden }));
  assert.deepEqual([p.nivel, p.modal, p.encadenar], ['error', true, false]);
  assert.match(p.mensaje, /necesita que intervengas: diario ilegible/);
  assert.equal(p.orden, orden);
  assert.deepEqual(p.terminal, { ejecutable: '/r/bin/engram', args: ['actualizar', '--recuperar'] });
});

test('planDesenlaceMotor: manual con una orden que no casa se enseña pero NO se ofrece ejecutar', () => {
  const orden = '"/r/bin/engram" actualizar --recuperar && calc';
  const p = planDesenlaceMotor(desenlace({ desenlace: 'manual', codigo: 2, exito: false, motivo: 'm', orden }));
  assert.equal(p.orden, orden);
  assert.equal(p.terminal, null);
  const sinOrden = planDesenlaceMotor(desenlace({ desenlace: 'cortada', codigo: 2, exito: false, motivo: 'se cortó', orden: null }));
  assert.deepEqual([sinOrden.nivel, sinOrden.modal, sinOrden.terminal, sinOrden.orden], ['error', true, null, null]);
  assert.match(sinOrden.mensaje, /se cortó a medias: se cortó/);
});

test('planDesenlaceMotor: sin_tocar (código 3) es un aviso con el motivo, nada que recuperar', () => {
  const p = planDesenlaceMotor(desenlace({ desenlace: 'sin_tocar', codigo: 3, exito: false, motivo: 'ya hay otra actualización en curso' }));
  assert.deepEqual([p.nivel, p.modal, p.encadenar, p.orden, p.terminal], ['aviso', false, false, null, null]);
  assert.match(p.mensaje, /No se ha tocado nada: ya hay otra actualización en curso/);
});

test('planDesenlaceMotor: código 4 (uso) va al canal y no se presenta como fallo de Engram', () => {
  const p = planDesenlaceMotor(desenlace({ desenlace: 'sin_informe', codigo: 4, exito: false, cola: 'argumento desconocido «--si»' }));
  assert.equal(p.nivel, 'aviso');
  assert.match(p.mensaje, /no entiende la orden de actualizar/);
  assert.match(p.registrar, /código de uso 4: argumento desconocido/);
  assert.equal(p.encadenar, false);
});

test('planDesenlaceMotor: otro código sin informe da el código y la cola de stderr', () => {
  const p = planDesenlaceMotor(desenlace({ desenlace: 'sin_informe', codigo: 7, exito: false, cola: 'se rompió algo' }));
  assert.equal(p.nivel, 'error');
  assert.match(p.mensaje, /código 7 sin informe/);
  assert.match(p.mensaje, /se rompió algo/);
  // Fallo de lanzamiento: sin código.
  assert.match(planDesenlaceMotor(desenlace({ desenlace: 'sin_informe', codigo: null, exito: false })).mensaje, /código null sin informe/);
});

test('planDesenlaceMotor: desconocido (o un desenlace futuro) jamás es éxito ni encadena', () => {
  for (const nombre of ['desconocido', 'inventado']) {
    const p = planDesenlaceMotor(desenlace({ desenlace: nombre, exito: false, motivo: 'respuesta no reconocida' }));
    assert.deepEqual([p.nivel, p.encadenar, p.modal], ['error', false, false], nombre);
    assert.match(p.mensaje, /no reconocida/);
  }
});

test('planExtension: solo descargada ofrece instalar, con la ruta que entregó Rust', () => {
  const ok = planExtension({ estado: 'descargada', codigo: 0, exito: true, version: '5.1.0', ruta: '/d/x.vsix', sha256: 'a', bytes: 1, motivo: null, cola: '' });
  assert.deepEqual([ok.instalar, ok.version, ok.nivel], ['/d/x.vsix', '5.1.0', 'info']);
  for (const e of [
    { estado: 'sin_tocar', motivo: 'no trae VSIX' }, { estado: 'no_se_pudo', motivo: 'sin red' },
    { estado: 'sin_informe', codigo: 4, cola: '' }, { estado: 'desconocido', motivo: 'raro' }, { estado: 'inventado' },
  ]) {
    assert.equal(planExtension(e).instalar, null, e.estado);
  }
  assert.equal(planExtension({ estado: 'sin_tocar', motivo: 'no trae VSIX' }).nivel, 'aviso');
  assert.match(planExtension({ estado: 'no_se_pudo', motivo: 'sin red' }).mensaje, /No se pudo bajar la extensión: sin red/);
  assert.equal(planExtension({ estado: 'desconocido', motivo: 'raro' }).nivel, 'error');
  assert.match(planExtension({ estado: 'sin_informe', codigo: 4, cola: 'uso' }).mensaje, /código 4 sin informe/);
});

test('textos de la extensión: adelantada, instalada y fallo de instalación (con la ruta)', () => {
  assert.match(textoExtensionAdelantada('5.0.0', '5.2.0'), /extensión \(v5\.2\.0\) es más nueva que el motor \(v5\.0\.0\)/);
  assert.match(textoExtensionInstalada('5.1.0'), /actualizado a v5\.1\.0.*Recarga la ventana/);
  assert.match(textoFalloInstalacion('/d/x.vsix'), /\/d\/x\.vsix.*Instalar desde VSIX/);
});

test('componerResumen: una sola notificación con la severidad más alta y recargar solo con VSIX instalada', () => {
  const motor = planDesenlaceMotor(desenlace({ desenlace: 'actualizada', anterior: '5.0.0', nueva: '5.1.0', instalada: '5.1.0' }));
  const sinExt = componerResumen(motor, null);
  assert.deepEqual([sinExt.nivel, sinExt.recargar, sinExt.mensaje], ['info', false, motor.mensaje]);

  const conExt = componerResumen(motor, { nivel: 'info', mensaje: textoExtensionInstalada('5.1.0'), recargar: true });
  assert.equal(conExt.recargar, true);
  assert.equal(conExt.nivel, 'info');
  assert.equal(conExt.mensaje.split('\n').length, motor.mensaje.split('\n').length + 1);

  // Un aviso de la extensión sube la severidad; un error no se rebaja por un info.
  assert.equal(componerResumen(motor, { nivel: 'aviso', mensaje: 'no se pudo bajar', recargar: false }).nivel, 'aviso');
  const err = planDesenlaceMotor(desenlace({ desenlace: 'manual', codigo: 2, exito: false, orden: '"x" actualizar --recuperar' }));
  const r = componerResumen(err, { nivel: 'info', mensaje: 'x', recargar: false });
  assert.deepEqual([r.nivel, r.modal, r.recargar, r.orden], ['error', true, false, err.orden]);
  // Extensión sin mensaje no añade línea.
  assert.equal(componerResumen(motor, { nivel: 'info', mensaje: '', recargar: false }).mensaje, motor.mensaje);
});
