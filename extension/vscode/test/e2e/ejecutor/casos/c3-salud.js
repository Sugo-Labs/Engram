'use strict';
// Caso 3. Estado y salud tras instalar: arrancar el demonio desde la interfaz, árbol de Estado,
// comprobaciones (health) y un remedio `kind:"orden"` disparado desde la interfaz: abre una terminal
// propia con el ejecutable de la instalación y los argumentos que mandó Rust, y luego re-mide la salud
// y enseña lo que ve (el aviso con el detalle del motor si la comprobación sigue en fallo).
const assert = require('node:assert/strict');
const { spawnSync } = require('child_process');

/** Lista legible de las comprobaciones del árbol (las que lleva el nodo `Health checks`). */
function comprobaciones(banco) {
  return banco.nodosReales().filter((n) => n._check).map((n) => n._check);
}

module.exports = async function salud({ banco, caso, estado }) {
  // --- arrancar el demonio con el comando y ver el árbol ---
  let marca = banco.marca();
  await banco.ejecutar('sugoEngram.daemonStart');
  await banco.esperar(() => (banco.arbol() || []).some((n) => n.label === 'Daemon' && n.descripcion === 'vivo'),
    { ms: 90000, que: 'que el árbol muestre el daemon vivo' });
  await banco.ejecutar('sugoEngram.refrescar');
  await banco.esperar(() => (banco.arbol() || []).some((n) => n.label === 'Health checks' && n.hijos.length),
    { ms: 90000, que: 'que el nodo «Health checks» tenga comprobaciones' });
  caso.paso({
    pulsado: 'Comando «Arrancar daemon» y «Refrescar»',
    mostrado: banco.mostradoDesde(marca).concat(['árbol de Estado:'], banco.arbolComoTexto()),
    disco: ['daemon de la instalación del cajón vivo (visto por la interfaz)'],
  });
  const arbol = banco.arbol();
  const instalacion = arbol.find((n) => n.label === 'Instalación');
  assert.ok(instalacion && /^v\d+\.\d+\.\d+/.test(instalacion.descripcion), 'el nodo Instalación debe dar la versión con el daemon vivo: ' + JSON.stringify(instalacion));

  // --- comando Doctor: lo que cuenta en el canal de salida ---
  marca = banco.marca();
  const lineasAntes = (banco.canales.get('SUGO Engram') || []).length;
  await banco.ejecutar('sugoEngram.doctor');
  const salida = (banco.canales.get('SUGO Engram') || []).slice(lineasAntes);
  caso.paso({
    pulsado: 'Comando «Doctor (checks de salud)»',
    mostrado: ['canal de salida «SUGO Engram» (primeras 40 líneas):'].concat(salida.join('\n').split('\n').slice(0, 40)),
    disco: [],
  });
  assert.ok(salida.some((l) => l.includes('Engram Health')), 'el doctor no escribió la sección de salud');

  // --- comprobaciones y remedios ---
  const checks = comprobaciones(banco);
  caso.paso({
    pulsado: '(se leen las comprobaciones de salud del árbol)',
    mostrado: checks.map((c) => '[' + c.status + '] ' + (c.label || c.id) + ' · ' + String(c.detail || '').slice(0, 140)
      + (c.fix ? '  FIX=' + JSON.stringify(c.fix) : '')),
    disco: [],
  });
  const conOrden = checks.filter((c) => c.fix && c.fix.kind === 'orden');
  const conScript = checks.filter((c) => c.fix && c.fix.kind === 'script');
  if (conScript.length) {
    caso.hallazgo({
      gravedad: 'molesto', titulo: 'El motor 5.0 aún manda remedios kind:"script" (texto para un shell) que la extensión no ejecuta',
      reproduccion: 'Instalar y arrancar; mirar health.', esperado: 'ningún remedio accionable con npm/node (E5)',
      observado: conScript.map((c) => c.fix.value).join(' | '), causa: 'E5 solo cubre los remedios accionables; el resto sigue en F5 punto 7 (hipótesis)',
    });
  }
  if (!conOrden.length) {
    caso.nota('NINGÚN check del motor trae un remedio kind:"orden" con el motor instalado así: no se pudo disparar el remedio desde la interfaz (ver el paso anterior con la lista de checks)');
    caso.hallazgo({
      gravedad: 'cosmético', titulo: 'No hay un remedio kind:"orden" disponible en una instalación limpia sin red: la rama no se ejercita',
      reproduccion: 'Instalar sin Claude Code ni red, arrancar y mirar health.', esperado: 'al menos el cableado de hooks pendiente con su orden',
      observado: 'checks sin fix de tipo orden', causa: 'sin cliente (Claude Code) detectado no hay hooks que reparar; el modelo falta pero su remedio no es una orden (hipótesis)',
    });
    return;
  }
  const elegido = conOrden.find((c) => c.fix.args.includes('instalar')) || conOrden[0];
  const nodo = banco.nodosReales().find((n) => n._check === elegido);
  assert.ok(nodo, 'no se halló el nodo del check elegido');
  const estadoAntes = elegido.status;
  const resumenAntes = (arbol.find((n) => n.label === 'Health checks') || {}).descripcion;

  marca = banco.marca();
  const desde = banco.terminales.length;
  // La extensión espera a que acabe la terminal del remedio, re-mide la salud y cuenta lo que ve: no
  // hay botón «Re-chequear» que pulsar. Los avisos no guionados se descartan.
  const promesa = banco.ejecutar('sugoEngram.repararCheck', nodo);
  const reg = await banco.esperarProcesoDeTerminal(desde, 180000);
  await Promise.race([promesa, banco.pausa(120000).then(() => { throw new Error('repararCheck no terminó tras re-medir la salud'); })]);
  const salidaRemedio = reg.salida;
  const codigoRemedio = reg.codigo();
  const abiertaTrasRemedio = !reg.cerrada;
  if (abiertaTrasRemedio) reg.term.dispose(); // el usuario la cierra tras leerla
  assert.ok(salidaRemedio.toLowerCase().startsWith(('> ' + estado.exe + ' ' + elegido.fix.args.join(' ')).toLowerCase()),
    'la terminal del remedio debe enseñar que ejecuta el ejecutable de la instalación con los args del motor: ' + salidaRemedio.slice(0, 160));
  assert.ok(abiertaTrasRemedio, 'la terminal del remedio debe quedar abierta para leer su salida');
  const despues = comprobaciones(banco).find((c) => (c.id || c.label) === (elegido.id || elegido.label));
  const finales = banco.mostrados.slice(marca);
  caso.paso({
    pulsado: 'Reparar el check «' + (elegido.label || elegido.id) + '» (remedio orden: engram ' + elegido.fix.args.join(' ') + ')',
    mostrado: [
      'terminal «' + reg.nombre + '»; lo que muestra:',
      ...salidaRemedio.split(/\r?\n/).map((l) => '  | ' + l),
      'proceso con código ' + codigoRemedio,
      ...banco.mostradoDesde(marca),
      'estado del check antes: ' + estadoAntes + '; después: ' + (despues ? despues.status : '(ya no aparece)'),
      'resumen del nodo Health checks antes: ' + resumenAntes,
      'resumen después: ' + ((banco.arbol().find((n) => n.label === 'Health checks') || {}).descripcion),
    ],
    disco: [],
  });
  // Lo que el usuario debe ver al terminar el remedio: si la comprobación SIGUE en fallo, el aviso con
  // el detalle del motor; si se arregló, la confirmación. Nunca silencio.
  if (despues && despues.status !== 'ok') {
    const aviso = finales.find((e) => (e.tipo === 'Warning' || e.tipo === 'Error') && e.mensaje.includes('sigue sin estar bien'));
    assert.ok(aviso, 'el remedio no arregló el check y no se dijo nada: ' + banco.mostradoDesde(marca));
    assert.ok(despues.detail && aviso.mensaje.includes(String(despues.detail)), 'el aviso debe llevar el detalle del motor («' + despues.detail + '»): ' + aviso.mensaje);
  } else {
    assert.ok(finales.some((e) => e.tipo === 'Information' && e.mensaje.includes('Reparación aplicada')), 'el remedio arregló el check y no se confirmó: ' + banco.mostradoDesde(marca));
  }
  // El árbol dice «Servicio del SO · instalado» en un perfil y un hogar aislados donde nadie lo instaló.
  const servicio = spawnSync(estado.exe, ['servicio', 'status', '--json'], { encoding: 'utf8', timeout: 30000 });
  caso.paso({
    pulsado: '(consulta de solo lectura: engram servicio status --json, el mismo que usa el árbol)',
    mostrado: [String(servicio.stdout).trim().slice(0, 400)],
    disco: [],
  });
  if (/"installed"s*:s*true/.test(servicio.stdout)) {
    caso.hallazgo({
      gravedad: 'cosmético',
      titulo: 'El estado del servicio del SO no se aísla con la raíz: un cajón recién creado dice «instalado»',
      reproduccion: 'Instalar en una carpeta nueva con hogar y datos de aplicación aislados y mirar el nodo «Servicio del SO».',
      esperado: '«no instalado» para una raíz que nunca lo instaló',
      observado: 'servicio status --json: installed=true, detail «arranque al logon (HKCU\…\Run «SUGO Engram Daemon»)»',
      causa: 'hipótesis: el arranque al inicio de sesión es una entrada única por usuario (HKCU Run, nombre fijo) y el estado la lee del registro real, no de la raíz. Consecuencia para esta batería: NUNCA ejecutar servicio install/restart/uninstall aquí (actuaría sobre el servicio real)',
    });
  }
};
