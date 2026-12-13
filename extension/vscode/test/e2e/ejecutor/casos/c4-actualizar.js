'use strict';
// Caso 4 (con la reentrada del caso 6a dentro). `Actualizar Engram` de punta a punta contra una
// release local FIRMADA con la clave de pruebas que trae ejecutable y VSIX de la versión N+1:
// comprobar -> modal -> actualizar el motor -> reconexión -> descarga de la VSIX por Rust ->
// `workbench.extensions.installExtension` REAL -> oferta de recarga (no se recarga). Mientras corre,
// un SEGUNDO clic en «Actualizar» (6a): debe decir «ya hay una actualización en curso» sin lanzar
// otra. Después se mira la «recarga pendiente» y que recuperar no depende de ella.
const assert = require('node:assert/strict');
const fs = require('fs');
const path = require('path');
const { spawnSync } = require('child_process');
const disco = require('../disco');

const ID = 'sugo-labs.sugo-engram';

module.exports = async function actualizar({ banco, caso, cfg, estado }) {
  banco.publicarRelease(cfg.rutas.release);
  const sha0 = disco.sha256(estado.exe);

  // --- 1. comprobar: la extensión avisa y el árbol ofrece actualizar ---
  let marca = banco.marca();
  await banco.ejecutar('sugoEngram.buscarActualizacionMotor');
  const aviso = banco.mostrados[marca];
  assert.ok(aviso, 'la comprobación forzada no mostró nada');
  assert.match(aviso.mensaje, new RegExp('hay una versión nueva del motor \\(v' + cfg.versionN1.replace(/\./g, '\\.') + ', tienes v' + cfg.versionN.replace(/\./g, '\\.') + '\\)'));
  assert.deepEqual(aviso.botones, ['Actualizar Engram…']);
  const nodo = banco.arbol().find((n) => n.label === 'Instalación');
  assert.equal(nodo.ctx, 'engramInstalacion.actualizable');
  assert.equal(nodo.comando, 'sugoEngram.actualizarMotor');
  caso.paso({
    pulsado: 'Comando «Buscar actualizaciones» con la release N+1 publicada (se descarta el aviso)',
    mostrado: banco.mostradoDesde(marca).concat(['nodo Instalación: ' + nodo.descripcion + ' {' + nodo.ctx + '} => ' + nodo.comando]),
    disco: ['peticiones del motor al canal: ' + banco.peticionesAlCanal().slice(-3).join(' ; ')],
  });

  // --- 2. actualizar, con un segundo clic mientras corre ---
  marca = banco.marca();
  const progresos0 = banco.progresos.length;
  const peticiones0 = banco.peticionesAlCanal().length;
  let segundoClic = null;
  banco.guionar((e) => e.modal && e.mensaje.startsWith('Se actualizará Engram'), () => {
    // El segundo clic llega ~1,5 s después de aceptar el modal, con la actualización en vuelo.
    setTimeout(() => { segundoClic = banco.ejecutar('sugoEngram.actualizarMotor'); }, 1500);
    return 'Actualizar';
  });
  banco.guionar((e) => !e.modal && e.mensaje.startsWith('Engram actualizado de v'), undefined); // no se recarga
  const t0 = Date.now();
  await banco.ejecutar('sugoEngram.actualizarMotor');
  const segundos = Math.round((Date.now() - t0) / 1000);
  assert.ok(segundoClic, 'el segundo clic no llegó a producirse');
  await segundoClic;
  const dialogos = banco.mostrados.slice(marca);
  const enCurso = dialogos.filter((e) => e.mensaje.includes('ya hay una actualización en curso'));
  const finales = dialogos.filter((e) => !e.modal && e.mensaje.startsWith('Engram actualizado de v'));
  const modales = dialogos.filter((e) => e.modal);
  caso.paso({
    pulsado: '4. «Actualizar Engram» -> «Actualizar» (modal); 6a. a los 1,5 s, SEGUNDO clic en «Actualizar Engram»',
    mostrado: banco.mostradoDesde(marca).concat(
      banco.progresos.slice(progresos0).map((p) => 'progreso «' + p.titulo + '»: ' + p.mensajes.join(' | ')),
      ['duración total: ' + segundos + ' s']),
    disco: ['peticiones del motor al canal: ' + banco.peticionesAlCanal().slice(peticiones0).join(' ; ')],
  });
  // 6a: el segundo clic dice «en curso» y NO abre un segundo modal ni una segunda actualización.
  if (enCurso.length !== 1 || modales.length !== 1) {
    caso.hallazgo({
      gravedad: 'molesto', titulo: 'El segundo clic con una actualización en curso no se comporta como se espera',
      reproduccion: 'Actualizar Engram, aceptar el modal y volver a pulsar a los 1,5 s.', esperado: 'un solo aviso «ya hay una actualización en curso» y un solo modal',
      observado: 'avisos «en curso»: ' + enCurso.length + '; modales: ' + modales.length + '; segundos: ' + segundos, causa: 'ver diálogos del paso',
    });
  }
  assert.equal(finales.length, 1, 'esperaba un aviso final de «Engram actualizado»: ' + banco.mostradoDesde(marca));
  caso.nota('aviso final: «' + finales[0].mensaje.replace(/\n/g, ' / ') + '» botones: ' + finales[0].botones.join(' | '));

  // --- 3. qué quedó: motor, demonio, VSIX descargada, extensión instalada ---
  const version = spawnSync(estado.exe, ['--version'], { encoding: 'utf8', timeout: 30000 }).stdout.trim();
  assert.equal(version, 'engram ' + cfg.versionN1, 'bin/engram.exe debía quedar en la versión nueva');
  assert.notEqual(disco.sha256(estado.exe), sha0, 'el ejecutable no cambió');
  const nuevoYaInstalado = path.join(estado.raiz, 'bin', 'engram-anterior-' + cfg.versionN + '.exe');
  const descargas = disco.ficheros(path.join(estado.raiz, 'data', 'extension'));
  assert.deepEqual(descargas.filter((f) => f.endsWith('.vsix')), [], 'la VSIX descargada debía borrarse: ' + descargas);
  const instaladas = fs.readdirSync(cfg.rutas.extensiones).filter((n) => n.startsWith(ID));
  const enListado = fs.existsSync(path.join(cfg.rutas.extensiones, 'extensions.json'))
    ? fs.readFileSync(path.join(cfg.rutas.extensiones, 'extensions.json'), 'utf8') : '';
  assert.ok(instaladas.length, 'installExtension no dejó la extensión en el extensions-dir del cajón: ' + fs.readdirSync(cfg.rutas.extensiones));
  assert.ok(instaladas.some((n) => n.includes(cfg.versionN1)), 'la extensión instalada no es la ' + cfg.versionN1 + ': ' + instaladas);
  const carpetaInstalada = path.join(cfg.rutas.extensiones, instaladas.find((n) => n.includes(cfg.versionN1)));
  const exeDeLaVsix = path.join(carpetaInstalada, 'motor', 'engram.exe');
  const todas = banco.api.extensions.all.filter((e) => e.id.toLowerCase() === ID).map((e) => e.id + ' v' + e.packageJSON.version + ' en ' + e.extensionPath);
  await banco.esperar(() => (banco.arbol() || []).some((n) => n.label === 'Daemon' && /vivo|caído/.test(n.descripcion)) && (banco.arbol() || []).some((n) => n.label === 'Instalación'),
    { ms: 60000, que: 'que el árbol vuelva a pintarse tras reinicializar el núcleo' });
  caso.paso({
    pulsado: '(se mira el disco y el árbol tras la actualización)',
    mostrado: ['árbol de Estado:'].concat(banco.arbolComoTexto().slice(0, 6), ['extensiones con id ' + ID + ' vistas por la API: ' + todas.join(' ; ')]),
    disco: [
      'bin/engram.exe --version: ' + version,
      'ejecutable anterior conservado (' + path.basename(nuevoYaInstalado) + '): ' + fs.existsSync(nuevoYaInstalado),
      'data/extension tras instalar la VSIX (debe estar vacía): ' + JSON.stringify(descargas),
      'extensions-dir del cajón: ' + JSON.stringify(fs.readdirSync(cfg.rutas.extensiones)),
      'extensions.json menciona ' + cfg.versionN1 + ': ' + enListado.includes(cfg.versionN1),
      'la extensión instalada trae su motor (motor/engram.exe): ' + fs.existsSync(exeDeLaVsix),
      'versión de la extensión EN MARCHA (desarrollo, sin recargar): ' + banco.api.extensions.getExtension(ID).packageJSON.version,
    ],
  });
  // Con la actualización hecha el aviso «disponible» del nodo Instalación debe haber desaparecido (la propia
  // actualización lo repinta: la comprobación silenciosa de la reinicialización se salta con ella en curso).
  const tras0 = banco.arbol().find((n) => n.label === 'Instalación');
  assert.ok(!/disponible/.test(tras0.descripcion || ''), 'tras actualizar el nodo «Instalación» sigue anunciando una versión disponible: ' + tras0.descripcion);
  assert.notEqual(tras0.ctx, 'engramInstalacion.actualizable', 'tras actualizar el nodo «Instalación» sigue siendo accionable como «actualizable»');
  // El demonio quedó con la versión nueva: lo dice el mismo estado de solo lectura que usa el árbol.
  const demonioNuevo = await banco.esperar(() => {
    const r = spawnSync(estado.exe, ['servicio', 'status', '--json'], { encoding: 'utf8', timeout: 30000 });
    try { const j = JSON.parse(r.stdout); return j.daemon_status && j.daemon_status.version; } catch { return null; }
  }, { ms: 60000, que: 'que el demonio responda con su versión' });
  assert.equal(demonioNuevo, cfg.versionN1, 'el demonio debía quedar en la versión nueva');
  caso.paso({
    pulsado: '(se pregunta la versión del demonio en marcha: engram servicio status --json, solo lectura)',
    mostrado: ['versión del demonio: ' + demonioNuevo, 'nodo Instalación en el árbol: ' + tras0.descripcion],
    disco: [],
  });

  // --- 4. recarga pendiente: otro clic no vuelve a actualizar ---
  marca = banco.marca();
  const terminales0 = banco.terminales.length;
  await banco.ejecutar('sugoEngram.actualizarMotor');
  const tras = banco.mostrados.slice(marca);
  assert.equal(banco.terminales.length, terminales0);
  caso.paso({
    pulsado: 'Otro clic en «Actualizar Engram» con la VSIX ya instalada y sin recargar',
    mostrado: banco.mostradoDesde(marca),
    disco: [],
  });
  assert.ok(tras.some((e) => e.mensaje.includes('la extensión ya se actualizó') && e.botones.includes('Recargar ventana')),
    'con la recarga pendiente debía recordarla: ' + banco.mostradoDesde(marca));
  // No se pulsa «Recargar ventana»: la batería termina sin recargar (ver README).

  // --- 5. recuperar una actualización NO depende de la recarga pendiente ---
  marca = banco.marca();
  banco.guionar((e) => e.modal && e.mensaje.startsWith('Una actualización anterior quedó a medias'), 'Recuperar');
  await banco.ejecutar('sugoEngram.recuperarActualizacion');
  const recuperar = banco.mostrados.slice(marca);
  caso.paso({
    pulsado: 'Comando «Recuperar actualización» con la VSIX ya instalada y sin recargar',
    mostrado: banco.mostradoDesde(marca),
    disco: [],
  });
  assert.ok(recuperar.some((e) => e.modal && e.mensaje.startsWith('Una actualización anterior quedó a medias')),
    'con la recarga pendiente, recuperar debía seguir ofreciendo la recuperación: ' + banco.mostradoDesde(marca));
  assert.ok(!recuperar.some((e) => e.mensaje.includes('la extensión ya se actualizó')),
    'recuperar no debe contestar «recarga la ventana»: ' + banco.mostradoDesde(marca));
  banco.retirarRelease();
};
