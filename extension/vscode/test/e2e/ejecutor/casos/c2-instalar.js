'use strict';
// Caso 2. `sugoEngram.instalar` con diálogos y terminal REALES: cancelar, «Elegir otra carpeta»,
// fallo de la instalación (la terminal NO se cierra sola y muestra el motivo) y éxito (terminal que
// enseña su salida, ajuste `projectRoot` guardado, estado «instalado» y núcleo conectado SIN recargar;
// sin red, aviso de que falta el modelo con botón que lanza `engram preparar`).
const assert = require('node:assert/strict');
const fs = require('fs');
const path = require('path');
const { spawnSync } = require('child_process');
const disco = require('../disco');

// Sin distinguir mayúsculas en las rutas: el Uri del selector y el de la API traen la unidad en minúscula (c:\...).
const minus = (t) => String(t).toLowerCase();
const exe = (carpeta) => path.join(carpeta, 'bin', 'engram.exe');
// Sin distinguir mayúsculas: el Uri que devuelve el selector trae la letra de unidad en minúscula (c:\...).
const esModalDe = (carpeta) => (e) => e.modal && e.tipo === 'Information'
  && e.mensaje.toLowerCase() === ('Instalar SUGO Engram en: ' + carpeta).toLowerCase();

module.exports = async function instalar({ banco, caso, cfg, estado }) {
  const defecto = path.join(cfg.rutas.local, 'Engram');
  const otra = path.join(cfg.rutas.raiz, 'otra carpeta con espacios');
  const ocupado = path.join(cfg.rutas.raiz, 'ocupado.txt');
  fs.writeFileSync(ocupado, 'esto es un fichero, no una carpeta');
  const sinTerminales = banco.terminales.length;

  // ---------- 2a. Cancelar el modal ----------
  let marca = banco.marca();
  banco.guionar(esModalDe(defecto), undefined);
  await banco.ejecutar('sugoEngram.instalar');
  const modal = banco.mostrados[marca];
  assert.ok(modal, 'no se mostró el modal de confirmación');
  assert.deepEqual(modal.botones, ['Instalar aquí', 'Elegir otra carpeta']);
  assert.ok(String(modal.detalle).includes('cientos de MB'), 'el modal no avisa del peso');
  assert.equal(banco.terminales.length, sinTerminales, 'cancelar no debe abrir terminal');
  assert.ok(!fs.existsSync(defecto), 'cancelar no debe crear la carpeta');
  assert.ok(!banco.ajuste('projectRoot'), 'cancelar no debe guardar el ajuste');
  caso.paso({
    pulsado: '2a. Comando «Instalar SUGO Engram…» y se descarta el modal (Escape/cancelar)',
    mostrado: banco.mostradoDesde(marca),
    disco: ['carpeta por defecto creada: ' + fs.existsSync(defecto), 'projectRoot: ' + JSON.stringify(banco.ajuste('projectRoot')), 'terminales abiertas: 0'],
  });

  // ---------- 2b. «Elegir otra carpeta» y cancelar el segundo modal ----------
  marca = banco.marca();
  banco.guionar(esModalDe(defecto), 'Elegir otra carpeta');
  banco.guionar((e) => e.tipo === 'OpenDialog', [banco.uri(otra)]);
  banco.guionar(esModalDe(otra), undefined);
  await banco.ejecutar('sugoEngram.instalar');
  const mostrados = banco.mostrados.slice(marca);
  assert.equal(mostrados.length, 3, 'esperaba modal, selector y segundo modal: ' + banco.mostradoDesde(marca));
  assert.ok(String(mostrados[2].detalle).includes('AVISO: la ruta lleva espacios'), 'el modal de una ruta con espacios no avisa');
  assert.ok(!fs.existsSync(otra));
  assert.equal(banco.terminales.length, sinTerminales);
  caso.paso({
    pulsado: '2b. «Elegir otra carpeta» -> selector (se contesta una ruta con espacios) -> nuevo modal -> cancelar',
    mostrado: banco.mostradoDesde(marca),
    disco: ['carpeta elegida creada: ' + fs.existsSync(otra), 'terminales abiertas: 0'],
  });

  // ---------- 2c. Fallo de la instalación: la carpeta elegida es un FICHERO ----------
  const semilla = path.join(cfg.rutas.extDev, 'motor', 'engram.exe');
  const aparte = spawnSync(semilla, ['instalar', '--en', ocupado, '--apply'], { encoding: 'utf8', timeout: 60000 });
  marca = banco.marca();
  const desde = banco.terminales.length;
  banco.guionar(esModalDe(defecto), 'Elegir otra carpeta');
  banco.guionar((e) => e.tipo === 'OpenDialog', [banco.uri(ocupado)]);
  banco.guionar(esModalDe(ocupado), 'Instalar aquí');
  banco.guionar((e) => e.tipo === 'Error', undefined); // el aviso de fallo se descarta
  const promesa = banco.ejecutar('sugoEngram.instalar');
  const reg = await banco.esperarProcesoDeTerminal(desde, 60000);
  const codigoProceso = reg.codigo();
  await banco.pausa(4000); // ¿se queda abierta para leer el motivo?
  const seQuedaAbierta = !reg.cerrada;
  const salidaMostrada = reg.salida;
  await Promise.race([promesa, banco.pausa(30000).then(() => { throw new Error('el comando no terminó tras el fallo'); })]);
  if (seQuedaAbierta) reg.term.dispose(); // el usuario la cierra tras leerla
  assert.equal(codigoProceso, 1, 'el proceso debía salir con código 1 y salió con ' + codigoProceso);
  const errores = banco.mostrados.slice(marca).filter((e) => e.tipo === 'Error');
  assert.equal(errores.length, 1, 'esperaba un aviso de error: ' + banco.mostradoDesde(marca));
  const textoDelMotor = (aparte.stdout + aparte.stderr).trim().split(/\r?\n/).map((l) => l.trim()).find(Boolean);
  caso.paso({
    pulsado: '2c. Instalar con «Elegir otra carpeta» señalando un FICHERO (ocupado.txt); se acepta el modal',
    mostrado: [
      'terminal «' + reg.nombre + '»; lo que muestra:',
      ...salidaMostrada.split(/\r?\n/).map((l) => '  | ' + l),
      'proceso terminado con código ' + codigoProceso + '; terminal ' + (seQuedaAbierta ? 'SE QUEDA ABIERTA tras salir (el usuario puede leer el motivo)' : 'se cerró sola'),
      'lo que imprime el motor (mismo comando, aparte): ' + (aparte.stdout + aparte.stderr).trim().replace(/\n+/g, ' / ').slice(0, 400),
      ...banco.mostradoDesde(marca),
    ],
    disco: ['ocupado.txt intacto: ' + (fs.readFileSync(ocupado, 'utf8').startsWith('esto es un fichero'))],
  });
  assert.equal(aparte.status, 1, 'el mismo comando por consola debía dar código 1');
  assert.ok(seQuedaAbierta, 'la terminal de una instalación fallida debe seguir abierta para leer el motivo');
  assert.ok(minus(salidaMostrada).startsWith(minus('> ' + semilla + ' instalar --en')), 'la primera línea de la terminal debe enseñar la orden: ' + salidaMostrada.slice(0, 120));
  assert.ok(textoDelMotor && minus(salidaMostrada).includes(minus(textoDelMotor)), 'la terminal debe mostrar el motivo del motor («' + textoDelMotor + '»): ' + salidaMostrada);
  assert.ok(/terminó con código 1/.test(salidaMostrada), 'la terminal debe decir el código de salida');
  assert.ok(String(errores[0].mensaje).includes('código 1'), 'el aviso debe decir el código real: ' + errores[0].mensaje);
  assert.ok(String(errores[0].mensaje).includes('sigue abierta'), 'el aviso debe remitir a una terminal que de verdad sigue abierta: ' + errores[0].mensaje);
  assert.deepEqual(errores[0].botones, ['Reintentar', 'Elegir otra carpeta']);

  // ---------- 2d. Éxito, en la carpeta por defecto ----------
  marca = banco.marca();
  const d0 = banco.terminales.length;
  banco.guionar(esModalDe(defecto), 'Instalar aquí');
  banco.guionar((e) => e.tipo === 'Information' && e.mensaje.startsWith('SUGO Engram instalado en'), undefined);
  // Sin red el modelo no se baja y `instalar` sale con 0 a propósito (la instalación es válida y
  // `preparar` es reanudable): la extensión debe preguntar al motor y AVISAR, con un botón que lance
  // `engram preparar`. Se pulsa el botón para comprobar que lo lanza.
  banco.guionar((e) => e.tipo === 'Warning' && /falta el modelo/.test(e.mensaje), 'Preparar el modelo');
  const t0 = Date.now();
  const p2 = banco.ejecutar('sugoEngram.instalar');
  const reg2 = await banco.esperarProcesoDeTerminal(d0, 300000);
  const codigo2 = reg2.codigo();
  const tProceso = Date.now() - t0;
  // El éxito NO cierra la terminal: su salida puede traer el aviso del motor y es lo que el usuario lee.
  await banco.pausa(3000);
  const sigueAbierta2 = !reg2.cerrada;
  const salida2 = reg2.salida;
  await Promise.race([p2, banco.pausa(120000).then(() => { throw new Error('el comando de instalar no terminó'); })]);
  if (sigueAbierta2) reg2.term.dispose();
  assert.equal(codigo2, 0, 'la instalación debía salir con 0 y salió con ' + codigo2);
  assert.ok(sigueAbierta2, 'la terminal de la instalación correcta debe quedar abierta (su salida puede traer avisos)');
  assert.ok(minus(salida2).startsWith(minus('> ' + semilla + ' instalar --en ' + defecto + ' --apply')), 'la primera línea debe enseñar la orden: ' + salida2.slice(0, 160));
  assert.equal(banco.ajuste('projectRoot'), defecto, 'projectRoot debía quedar en la carpeta instalada');
  assert.ok(fs.existsSync(exe(defecto)), 'falta bin/engram.exe tras instalar');
  assert.ok(fs.existsSync(path.join(defecto, 'data', 'engram-raiz.json')), 'falta el marcador de raíz');
  // Estado «instalado» sin recargar la ventana: el árbol ya muestra «Instalación» y el núcleo conectó.
  await banco.esperar(() => (banco.arbol() || []).some((n) => n.label === 'Instalación'), { ms: 60000, que: 'que el árbol pase a «instalado» sin recargar' });
  estado.raiz = defecto;
  estado.exe = exe(defecto);
  const modelos = disco.ficheros(path.join(defecto, 'data', 'models'));
  const avisosModelo = banco.mostrados.slice(marca).filter((e) => e.tipo === 'Warning' && /falta el modelo/.test(e.mensaje));
  let preparar = null;
  if (!modelos.length) {
    assert.equal(avisosModelo.length, 1, 'sin modelo debía avisar UNA vez de que falta: ' + banco.mostradoDesde(marca));
    assert.deepEqual(avisosModelo[0].botones, ['Preparar el modelo']);
    // El clic se atiende tras devolver la instalación: se espera a que abra su terminal.
    preparar = await banco.esperar(() => banco.terminales[d0 + 1], { ms: 30000, que: 'que el botón «Preparar el modelo» abra una terminal' });
    await banco.esperar(() => preparar.acabado(), { ms: 300000, que: 'que acabe «engram preparar»' });
    assert.ok(minus(preparar.salida).startsWith(minus('> ' + exe(defecto) + ' preparar')), 'la terminal debía lanzar «engram preparar» con el ejecutable instalado: ' + preparar.salida.slice(0, 160));
    if (!preparar.cerrada) preparar.term.dispose();
  } else {
    assert.equal(avisosModelo.length, 0, 'con el modelo en disco no debía avisar');
  }
  const cuando = Date.now() - t0;
  caso.paso({
    pulsado: '2d. Instalar en la carpeta por defecto -> «Instalar aquí»' + (preparar ? ' y, al avisar de que falta el modelo, «Preparar el modelo»' : ''),
    mostrado: [
      'terminal «' + reg2.nombre + '»; lo que muestra:',
      ...salida2.split(/\r?\n/).map((l) => '  | ' + l),
      'proceso terminó con código ' + codigo2 + ' a los ' + Math.round(tProceso / 1000) + ' s; terminal ' + (sigueAbierta2 ? 'sigue abierta' : 'cerrada'),
      ...banco.mostradoDesde(marca),
      ...(preparar ? ['terminal «' + preparar.nombre + '» (preparar); lo que muestra:', ...preparar.salida.split(/\r?\n/).map((l) => '  | ' + l)] : []),
      'árbol de Estado a los ' + Math.round(cuando / 1000) + ' s:',
    ].concat(banco.arbolComoTexto()),
    disco: [
      'projectRoot (global) = ' + banco.ajuste('projectRoot'),
      'instalación en ' + defecto + ':', ...disco.listar(defecto, 2).map((l) => '  ' + l),
      'hogar aislado:', ...disco.listar(cfg.rutas.hogar, 3).map((l) => '  ' + l),
      'datos de aplicación (roaming):', ...disco.listar(cfg.rutas.roaming, 3).map((l) => '  ' + l),
    ],
  });
};
