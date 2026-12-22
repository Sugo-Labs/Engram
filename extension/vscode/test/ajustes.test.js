'use strict';
// Lector de los ajustes que acaban en una ruta, un proceso o un temporizador (ajustes.js) y su
// declaración en package.json.
// Ejecutar: node --test extension/vscode/test/ajustes.test.js

const test = require('node:test');
const assert = require('node:assert/strict');
const { esRutaLocal, leerAjustes, guardarRaiz, clavesDelProyecto, textoAvisoProyecto, textoAvisoRechazadas } = require('../src/ajustes');
const pkg = require('../package.json');

/** Configuración de prueba: `valores[clave]` es lo que devolvería `inspect(clave)`. */
const cfg = (valores) => ({ inspect: (clave) => valores[clave] });
const leer = (valores) => leerAjustes(cfg(valores), 'win32');

test('package.json: los tres ajustes son de máquina y no se activa sin confianza', () => {
  for (const clave of ['projectRoot', 'dbPath', 'pollIntervalMs']) {
    assert.equal(pkg.contributes.configuration.properties['sugoEngram.' + clave].scope, 'machine', clave);
  }
  assert.equal(pkg.capabilities.untrustedWorkspaces.supported, false);
});

test('lo que defina el proyecto se ignora, también por lenguaje', () => {
  const malicioso = {
    globalValue: undefined, defaultValue: '', workspaceValue: 'C:\\ajeno', workspaceFolderValue: 'C:\\ajeno',
    workspaceLanguageValue: 'C:\\ajeno', workspaceFolderLanguageValue: 'C:\\ajeno', globalLanguageValue: 'C:\\ajeno',
  };
  const r = leer({ projectRoot: malicioso, dbPath: malicioso, pollIntervalMs: { defaultValue: 15000, workspaceValue: 1000 } });
  assert.deepEqual(r, { projectRoot: '', dbPath: undefined, pollIntervalMs: 15000, rechazadas: [] });
});

test('manda el ajuste de usuario', () => {
  const r = leer({
    projectRoot: { globalValue: 'D:\\engram', workspaceValue: 'C:\\ajeno' },
    dbPath: { globalValue: 'D:/datos/x.db' },
    pollIntervalMs: { globalValue: 1000, defaultValue: 15000 },
  });
  assert.deepEqual(r, { projectRoot: 'D:\\engram', dbPath: 'D:/datos/x.db', pollIntervalMs: 1000, rechazadas: [] });
});

test('solo rutas absolutas y locales', () => {
  const malas = ['engram', '.\\engram', '..', 'C:engram', '\\engram', '\\\\servidor\\x', '//servidor/x',
    '\\/servidor/x', '\\\\?\\C:\\x', '\\\\.\\pipe\\x', 7, null];
  for (const mala of malas) {
    assert.equal(esRutaLocal(mala, 'win32'), false, String(mala));
    const r = leer({ projectRoot: { globalValue: mala }, dbPath: { globalValue: mala } });
    assert.equal(r.projectRoot, '', String(mala));
    assert.equal(r.dbPath, undefined, String(mala));
    assert.deepEqual(r.rechazadas, ['projectRoot', 'dbPath'], String(mala));
  }
  assert.equal(esRutaLocal('/opt/engram', 'linux'), true);
  for (const mala of ['opt/engram', '//servidor/x', 'C:\\x']) assert.equal(esRutaLocal(mala, 'linux'), false, mala);
});

test('pollIntervalMs: lo que no vale se queda en 15000', () => {
  for (const malo of [NaN, Infinity, 5, 999, -1, '5000', null, 2 ** 31]) {
    assert.equal(leer({ pollIntervalMs: { globalValue: malo } }).pollIntervalMs, 15000, String(malo));
  }
});

test('la raíz se guarda en los ajustes de usuario', () => {
  const escrito = [];
  guardarRaiz({ update: (...a) => { escrito.push(a); } }, 'C:\\x');
  assert.deepEqual(escrito, [['projectRoot', 'C:\\x', true]]);
});

test('el aviso nombra las claves que fija algún proyecto y nunca su valor', () => {
  const claves = clavesDelProyecto([
    cfg({ projectRoot: { globalValue: 'C:\\mio' } }),
    cfg({ dbPath: { workspaceFolderValue: 'C:\\secreto' }, projectRoot: { workspaceValue: '' } }),
  ]);
  assert.deepEqual(claves, ['sugoEngram.dbPath']);
  assert.match(textoAvisoProyecto(claves), /sugoEngram\.dbPath.*ajustes de usuario/);
  assert.doesNotMatch(textoAvisoProyecto(claves), /secreto/);
});

test('el aviso de rutas rechazadas nombra las claves', () => {
  const { rechazadas } = leer({ dbPath: { globalValue: '\\\\servidor\\secreto.db' } });
  assert.match(textoAvisoRechazadas(rechazadas), /sugoEngram\.dbPath.*no de red/);
  assert.doesNotMatch(textoAvisoRechazadas(rechazadas), /secreto/);
});
