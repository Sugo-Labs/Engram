'use strict';
// Caso 5. Actualización interrumpida: el diario del actualizador queda en una fase que niega la
// apertura de la base (`colocando`, el mismo estado que deja un corte a mitad de la sustitución del
// ejecutable), el demonio se niega a arrancar, el árbol de Estado muestra el banner «Actualización
// interrumpida» y «Recuperar» lo deja todo en orden. El diario se FABRICA a mano con el formato de
// `motor/src/actualizador/diario.rs` (anterior = el ejecutable instalado, nueva = la release de la
// batería); es lo que hacen las pruebas de `guarda.rs`, y cortar un `engram actualizar` real a
// mitad sería una carrera imposible de repetir.
const assert = require('node:assert/strict');
const fs = require('fs');
const path = require('path');
const disco = require('../disco');

module.exports = async function interrumpida({ banco, caso, cfg, estado }) {
  const rutaDiario = path.join(estado.raiz, 'data', 'actualizador.json');
  // El demonio se para con el comando de la extensión (lo que haría el usuario o el propio flujo).
  await banco.ejecutar('sugoEngram.daemonStop');
  await banco.esperar(() => (banco.arbol() || []).some((n) => n.label === 'Daemon' && n.descripcion === 'caído'),
    { ms: 60000, que: 'que el árbol muestre el daemon caído' });

  const diario = {
    formato: 1,
    fase: 'colocando',
    operacion: {
      anterior: cfg.versionN, sha256_anterior: disco.sha256(estado.exe),
      nueva: cfg.versionN1, sha256_nueva: disco.sha256(path.join(cfg.rutas.construccion, 'engram-n1.exe')),
    },
    restauracion: null,
    base: null,
    mayor_vista: null,
    conservados: [],
  };
  fs.writeFileSync(rutaDiario, JSON.stringify(diario, null, 2));

  // --- el demonio se niega a arrancar ---
  let marca = banco.marca();
  await banco.ejecutar('sugoEngram.daemonStart');
  caso.paso({
    pulsado: 'Comando «Arrancar daemon» con el diario en «colocando»',
    mostrado: banco.mostradoDesde(marca),
    disco: ['data/actualizador.json fase=colocando (fabricado)'],
  });

  // --- banner: el comando de arrancar ya refresca el árbol; si no aparece solo, se refresca a mano ---
  let apareceSolo = true;
  try {
    await banco.esperar(() => (banco.arbol() || []).some((n) => n.label === 'Actualización interrumpida'), { ms: 15000, que: 'el banner tras el arranque fallido' });
  } catch {
    apareceSolo = false;
    await banco.ejecutar('sugoEngram.refrescar');
    await banco.esperar(() => (banco.arbol() || []).some((n) => n.label === 'Actualización interrumpida'),
      { ms: 60000, que: 'que el árbol muestre el banner «Actualización interrumpida»' });
  }
  const arbol = banco.arbol();
  const banner = arbol[0];
  assert.equal(banner.label, 'Actualización interrumpida', 'el banner debe ser lo PRIMERO del árbol');
  assert.equal(banner.ctx, 'engramDiario.recuperable');
  assert.equal(banner.comando, 'sugoEngram.recuperarActualizacion');
  assert.match(banner.tooltip || '', /quedó a medias \(fase «colocando»\)/);
  caso.paso({
    pulsado: apareceSolo ? '(nada: el banner sale solo tras el arranque fallido; el árbol pregunta al ejecutable si el demonio puede abrir la base)' : 'Comando «Refrescar» (el banner NO salió solo tras el arranque fallido)',
    mostrado: ['banner: ' + banner.label + ' · ' + banner.descripcion, 'tooltip del banner (aviso de Rust): ' + banner.tooltip].concat(banco.arbolComoTexto().slice(0, 6)),
    disco: [],
  });

  // --- Recuperar ---
  marca = banco.marca();
  const progresos0 = banco.progresos.length;
  banco.guionar((e) => e.modal && e.mensaje.startsWith('Una actualización anterior quedó a medias'), 'Recuperar');
  await banco.ejecutar('sugoEngram.recuperarActualizacion');
  const resultado = banco.mostrados.slice(marca).filter((e) => !e.modal);
  assert.equal(resultado.length, 1, 'esperaba un aviso final de la recuperación: ' + banco.mostradoDesde(marca));
  assert.match(resultado[0].mensaje, /recuper/i, 'el aviso final no habla de recuperación: ' + resultado[0].mensaje);
  const despues = JSON.parse(fs.readFileSync(rutaDiario, 'utf8'));
  assert.equal(despues.fase, 'reposo', 'el diario debía volver a reposo');
  await banco.esperar(() => !(banco.arbol() || []).some((n) => n.label === 'Actualización interrumpida') && (banco.arbol() || []).some((n) => n.label === 'Instalación'),
    { ms: 60000, que: 'que el banner desaparezca y el núcleo reconecte' });
  caso.paso({
    pulsado: 'Clic en el banner (comando «Recuperar la actualización interrumpida») -> «Recuperar» en el modal',
    mostrado: banco.mostradoDesde(marca).concat(
      banco.progresos.slice(progresos0).map((p) => 'progreso «' + p.titulo + '»: ' + p.mensajes.join(' | ')),
      ['árbol tras recuperar:'], banco.arbolComoTexto().slice(0, 4)),
    disco: ['diario: fase=' + despues.fase, 'bin/engram.exe intacto (huella anterior): ' + (disco.sha256(estado.exe) === diario.operacion.sha256_anterior)],
  });

  // --- vuelve a la normalidad: el demonio arranca ---
  marca = banco.marca();
  await banco.ejecutar('sugoEngram.daemonStart');
  await banco.esperar(() => (banco.arbol() || []).some((n) => n.label === 'Daemon' && n.descripcion === 'vivo'),
    { ms: 90000, que: 'que el demonio arranque tras recuperar' });
  caso.paso({ pulsado: 'Comando «Arrancar daemon» tras recuperar', mostrado: banco.mostradoDesde(marca), disco: [] });
};
