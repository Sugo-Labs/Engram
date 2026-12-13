'use strict';
// Caso 6 (mitad «al día»). Con todo al día (el canal publica la release de la versión YA instalada y
// la extensión coincide con el motor) la extensión debe guardar SILENCIO: la comprobación silenciosa
// que corre al (re)inicializar el núcleo no muestra nada, y «Actualizar Engram» dice que ya está en
// la última sin tocar el ejecutable ni abrir terminal.
const assert = require('node:assert/strict');
const fs = require('fs');
const path = require('path');
const disco = require('../disco');

module.exports = async function alDia({ banco, caso, cfg, estado }) {
  const sha0 = disco.sha256(estado.exe);
  banco.publicarRelease(cfg.rutas.releaseActual);
  const peticiones0 = banco.peticionesAlCanal().length;

  // --- comprobación SILENCIOSA: se provoca la reinicialización del núcleo cambiando un ajuste ---
  let marca = banco.marca();
  await banco.fijarAjuste('pollIntervalMs', 15001);
  await banco.esperar(() => banco.peticionesAlCanal().length > peticiones0, { ms: 60000, que: 'que el motor consulte el canal tras reinicializar' });
  await banco.pausa(4000); // margen para que, si fuera a avisar, avise
  assert.equal(banco.mostrados.length - marca, 0, 'la comprobación silenciosa con todo al día mostró algo: ' + banco.mostradoDesde(marca));
  const instalacion = banco.arbol().find((n) => n.label === 'Instalación');
  assert.ok(instalacion && !/disponible/.test(instalacion.descripcion || ''), 'el nodo Instalación no debe ofrecer nada: ' + JSON.stringify(instalacion));
  caso.paso({
    pulsado: 'Cambiar un ajuste de la extensión (reinicializa el núcleo y dispara la comprobación silenciosa) con el canal sirviendo la versión ya instalada',
    mostrado: ['diálogos mostrados: ' + (banco.mostrados.length - marca) + ' (silencio)', 'peticiones del motor al canal: ' + banco.peticionesAlCanal().slice(peticiones0).join(' ; ')]
      .concat(['nodo Instalación: ' + instalacion.descripcion]),
    disco: ['data/update-check.json: ' + fs.readFileSync(path.join(estado.raiz, 'data', 'update-check.json'), 'utf8').replace(/\s+/g, ' ')],
  });
  await banco.fijarAjuste('pollIntervalMs', undefined); // se deja el ajuste como estaba
  await banco.pausa(3000);

  // --- comprobación FORZADA: sí informa ---
  marca = banco.marca();
  await banco.ejecutar('sugoEngram.buscarActualizacionMotor');
  const forzada = banco.mostrados.slice(marca);
  assert.equal(forzada.length, 1, 'la comprobación forzada debía mostrar un solo mensaje: ' + banco.mostradoDesde(marca));
  assert.match(forzada[0].mensaje, /el motor y la extensión están al día \(v\d+\.\d+\.\d+\)/);
  caso.paso({ pulsado: 'Comando «Buscar actualizaciones»', mostrado: banco.mostradoDesde(marca), disco: [] });

  // --- Actualizar Engram con todo al día ---
  marca = banco.marca();
  const terminales0 = banco.terminales.length;
  const progresos0 = banco.progresos.length;
  banco.guionar((e) => e.modal && e.mensaje.startsWith('Se actualizará Engram'), 'Actualizar');
  await banco.ejecutar('sugoEngram.actualizarMotor');
  const finales = banco.mostrados.slice(marca).filter((e) => !e.modal);
  assert.equal(finales.length, 1, 'esperaba un solo aviso final: ' + banco.mostradoDesde(marca));
  assert.match(finales[0].mensaje, /^Engram ya está en la última versión \(v\d+\.\d+\.\d+\)\.$/);
  assert.equal(finales[0].botones.length, 0, 'sin novedad no debe ofrecer recargar');
  assert.equal(banco.terminales.length, terminales0, 'actualizar no usa terminal');
  assert.equal(disco.sha256(estado.exe), sha0, 'con todo al día el ejecutable no debe cambiar');
  // El núcleo debe seguir conectado tras cerrar el puente y reinicializar.
  await banco.esperar(() => (banco.arbol() || []).some((n) => n.label === 'Instalación'), { ms: 60000, que: 'que el núcleo vuelva a conectar' });
  caso.paso({
    pulsado: 'Comando «Actualizar Engram» -> «Actualizar» en el modal, con todo al día',
    mostrado: banco.mostradoDesde(marca).concat(
      banco.progresos.slice(progresos0).map((p) => 'progreso «' + p.titulo + '»: ' + p.mensajes.join(' | ')),
      ['peticiones al canal desde el inicio de este caso: ' + banco.peticionesAlCanal().slice(peticiones0).join(' ; ')],
    ),
    disco: ['sha256 de bin/engram.exe sin cambios: ' + (disco.sha256(estado.exe) === sha0), 'diario: ' + (fs.existsSync(path.join(estado.raiz, 'data', 'actualizador.json')) ? fs.readFileSync(path.join(estado.raiz, 'data', 'actualizador.json'), 'utf8').replace(/\s+/g, ' ').slice(0, 300) : '(sin diario)')],
  });
  banco.retirarRelease();
};
