'use strict';
// Prueba de la parte PURA de la primera instalación (instalacionPlan.js): sin stub de `vscode`, sin
// disco y sin procesos. El orquestador que toca la ventana se prueba en smoke.js.
// Ejecutar: node --test extension/vscode/test/instalacionPlan.test.js

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const {
  CODIGO_SIN_MODELO, OPCION_TRASLADAR, OPCION_SIN_TRASLADAR, argumentosInstalar, leerHallazgo, textosTraslado,
  elementosDelSelector, llevaEspacios, textosConfirmacion, juzgarInstalacion, textoSinSemilla,
} = require(path.join(__dirname, '..', 'src', 'instalacionPlan'));

test('argumentosInstalar: la carpeta viaja como UN argumento (sin shell, nada que entrecomillar)', () => {
  assert.deepEqual(argumentosInstalar('C:\\Users\\yo\\AppData\\Local\\Engram'),
    ['instalar', '--en', 'C:\\Users\\yo\\AppData\\Local\\Engram', '--apply']);
  assert.deepEqual(argumentosInstalar('/home/yo/mi carpeta'), ['instalar', '--en', '/home/yo/mi carpeta', '--apply']);
});

test('llevaEspacios: avisa de cualquier blanco, no de rutas limpias', () => {
  assert.equal(llevaEspacios('/home/yo/.local/share/engram'), false);
  assert.equal(llevaEspacios('/Users/yo/Library/Application Support/Engram'), true);
  assert.equal(llevaEspacios('C:\\Users\\Nombre Apellido\\AppData\\Local\\Engram'), true);
  assert.equal(llevaEspacios('/a\tb'), true);
});

test('textosConfirmacion: dice qué se toca y el aviso de espacios solo si procede', () => {
  const limpio = textosConfirmacion('/opt/engram');
  assert.match(limpio.mensaje, /\/opt\/engram$/);
  assert.match(limpio.detalle, /base de datos y los modelos/);
  assert.match(limpio.detalle, /modelo de embeddings/);
  assert.match(limpio.detalle, /Claude Code, Antigravity y VS Code/);
  assert.match(limpio.detalle, /No se añade ningún arranque al iniciar sesión/);
  assert.match(limpio.detalle, /el primer cliente que lo necesita/);
  assert.doesNotMatch(limpio.detalle, /AVISO/);
  const conEspacios = textosConfirmacion('/opt/mi engram');
  assert.match(conEspacios.detalle, /AVISO: la ruta lleva espacios/);
});

test('juzgarInstalacion: éxito SOLO con código 0 Y ejecutable presente', () => {
  assert.deepEqual(juzgarInstalacion({ codigo: 0, ejecutablePresente: true }), { ok: true, motivo: null, sinModelo: false });
});

test('juzgarInstalacion: código 0 sin ejecutable es una instalación fantasma, no un éxito', () => {
  const j = juzgarInstalacion({ codigo: 0, ejecutablePresente: false });
  assert.equal(j.ok, false);
  assert.match(j.motivo, /bin\/engram/);
});

test('juzgarInstalacion: cualquier código distinto de 0 falla aunque exista el ejecutable (instalación a medias)', () => {
  for (const codigo of [1, 2, 3, 5, 130, -1]) {
    const j = juzgarInstalacion({ codigo, ejecutablePresente: true });
    assert.equal(j.ok, false, 'código ' + codigo);
    assert.match(j.motivo, new RegExp('código ' + codigo));
  }
});

test('juzgarInstalacion: «instalado, falta el modelo» es éxito y lo dice; sin ejecutable sigue siendo fallo', () => {
  assert.equal(CODIGO_SIN_MODELO, 4);
  assert.deepEqual(juzgarInstalacion({ codigo: CODIGO_SIN_MODELO, ejecutablePresente: true }),
    { ok: true, motivo: null, sinModelo: true });
  const j = juzgarInstalacion({ codigo: CODIGO_SIN_MODELO, ejecutablePresente: false });
  assert.equal(j.ok, false);
  assert.equal(j.sinModelo, false);
});

test('juzgarInstalacion: sin código (cierre a mano o proceso que no se lanzó) jamás es éxito', () => {
  for (const presente of [true, false]) {
    const j = juzgarInstalacion({ codigo: undefined, ejecutablePresente: presente });
    assert.equal(j.ok, false);
    assert.match(j.motivo, /se cerró antes/);
  }
});

test('textoSinSemilla: nombra la ruta, remite al ejecutable suelto y no inventa ninguna URL', () => {
  const t = textoSinSemilla('/ext/motor/engram');
  assert.match(t, /\/ext\/motor\/engram/);
  assert.match(t, /ejecutable suelto de la release/);
  assert.match(t, /instalar --en <carpeta> --apply/);
  assert.doesNotMatch(t, /https?:\/\//);
});

test('argumentosInstalar: cada elección sobre la 4.x añade su opción y la raíz viaja como UN argumento', () => {
  assert.deepEqual(argumentosInstalar('/opt/e', null), ['instalar', '--en', '/opt/e', '--apply']);
  assert.deepEqual(argumentosInstalar('/opt/e', undefined), ['instalar', '--en', '/opt/e', '--apply']);
  assert.deepEqual(argumentosInstalar('/opt/e', { accion: 'trasladar', raiz: 'C:\\Mis Cosas\\Engram 4' }),
    ['instalar', '--en', '/opt/e', '--apply', '--trasladar-desde', 'C:\\Mis Cosas\\Engram 4']);
  assert.deepEqual(argumentosInstalar('/opt/e', { accion: 'sin' }),
    ['instalar', '--en', '/opt/e', '--apply', '--sin-trasladar']);
});

test('leerHallazgo: lee lo que dijo el motor, de cualquier 4.x', () => {
  const salida = JSON.stringify({
    encontradas: [
      { raiz: '/n/a', version: '4.23.1' },
      { raiz: '/n/b', version: '4.22.0' },
    ],
    descartadas: [{ raiz: '/n/c', motivo: 'es la 5.0.0' }],
  });
  const h = leerHallazgo(salida + '\n');
  assert.equal(h.error, null);
  assert.deepEqual(h.encontradas, [
    { raiz: '/n/a', version: '4.23.1' },
    { raiz: '/n/b', version: '4.22.0' },
  ]);
  assert.deepEqual(leerHallazgo('{"encontradas":[],"descartadas":[]}'), { encontradas: [], error: null });
});

test('leerHallazgo: tolerante, lo ilegible da lista vacía con el motivo', () => {
  for (const malo of [null, undefined, '', 'esto no es json', '[1,2]', 'null', '{"encontradas":"no"}', '{"otra":1}']) {
    const h = leerHallazgo(malo);
    assert.deepEqual(h.encontradas, [], String(malo));
    assert.equal(typeof h.error, 'string', String(malo));
  }
  // Entradas rotas se descartan; las buenas se conservan (sin versión legible, `?`).
  const h = leerHallazgo(JSON.stringify({ encontradas: [
    null, { version: '4.1.0' }, { raiz: 5 }, { raiz: '/n/x' }, { raiz: '/n/y', version: 7 },
  ] }));
  assert.deepEqual(h.encontradas.map((n) => [n.raiz, n.version]), [['/n/x', '?'], ['/n/y', '?']]);
});

test('textosTraslado: pregunta con el mismo sentido que el motor, también para una 4.x antigua', () => {
  const ok = textosTraslado({ raiz: '/n/a', version: '4.23.0' });
  assert.match(ok.mensaje, /Engram 4\.x en \/n\/a \(versión 4\.23\.0\)/);
  assert.match(ok.mensaje, /¿Traslado tus memorias, modelos y configuración a la instalación nueva\?/);
  // La frase veraz del motor (`LA_4X_QUEDA`): los datos se copian, y al demonio, los clientes y el
  // arranque de la 4.x sí se les hace algo; no puede decir que la carpeta «no se modifica».
  assert.match(ok.detalle, /no se borran ni se cambian: se copian/);
  assert.match(ok.detalle, /su demonio está en marcha se le pide un cierre limpio/);
  assert.match(ok.detalle, /pasan a usar la instalación nueva/);
  assert.doesNotMatch(ok.detalle, /no se modifica/);
  const vieja = textosTraslado({ raiz: '/n/b', version: '4.22.0' });
  assert.equal(vieja.detalle, ok.detalle);
  assert.match(vieja.mensaje, /\/n\/b \(versión 4\.22\.0\)\. ¿Traslado tus memorias/);
});

// Causa raíz: la frase de lo que se le hace a la 4.x estaba escrita dos veces (Rust y JS) y la copia de
// JS se quedó corta (sin los procesos a la escucha ni la marca temporal). Su única redacción es el
// macro `la_4x_queda!` del motor; esta prueba la lee del fuente y falla si el modal dice otra cosa.
test('textosTraslado: el detalle es EXACTAMENTE la frase LA_4X_QUEDA del motor', () => {
  const fuente = fs.readFileSync(path.join(__dirname, '..', '..', '..', 'motor', 'src', 'relevo', 'mod.rs'), 'utf8');
  const m = /macro_rules! la_4x_queda \{\s*\(\) => \{\s*"((?:[^"\\]|\\.)*)"/.exec(fuente);
  assert.ok(m, 'no se encuentra el macro la_4x_queda! en motor/src/relevo/mod.rs');
  // El literal de Rust no lleva escapes en esta frase; si algún día los lleva, hay que decodificarlos aquí.
  assert.ok(!m[1].includes('\\'), 'la frase de Rust lleva escapes: decodificarlos antes de comparar');
  assert.equal(textosTraslado({ raiz: '/n/a', version: '4.23.0' }).detalle, m[1]);
});

test('elementosDelSelector: cada raíz con su versión y, al final, instalar sin trasladar', () => {
  const items = elementosDelSelector([
    { raiz: '/n/a', version: '4.23.0' },
    { raiz: '/n/b', version: '4.22.0' },
  ]);
  assert.equal(items.length, 3);
  assert.deepEqual([items[0].label, items[0].description, items[0].nodo.raiz], ['/n/a', 'versión 4.23.0', '/n/a']);
  assert.equal(items[1].description, 'versión 4.22.0');
  assert.deepEqual([items[2].label, items[2].nodo], [OPCION_SIN_TRASLADAR, null]);
  assert.equal(OPCION_TRASLADAR, 'Trasladar mis memorias');
});
