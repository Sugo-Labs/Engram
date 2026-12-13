'use strict';
// Caso 1. Activación en perfil limpio: sin instalación de Engram en el hogar aislado, la extensión
// se activa, registra TODOS los comandos que declara su package.json y el árbol de Estado muestra
// «no instalado» con las dos acciones (instalar, ubicar) enlazadas a su comando.
const assert = require('node:assert/strict');

module.exports = async function activacion({ banco, caso }) {
  const ext = banco.api.extensions.getExtension('sugo-labs.sugo-engram');
  assert.ok(ext, 'la extensión sugo-labs.sugo-engram no está cargada en el anfitrión');
  caso.nota('extensionPath: ' + ext.extensionPath + '; versión: ' + ext.packageJSON.version
    + '; activa antes de que el probador la active: ' + ext.isActive);
  caso.nota('el objeto vscode de la extensión es distinto del del probador (sustitución de diálogos viable): '
    + !banco.mismoObjetoQueElProbador);
  assert.ok(!banco.mismoObjetoQueElProbador, 'el objeto vscode de la extensión ES el del probador: la sustitución no distinguiría');

  const marca = banco.marca();
  await ext.activate();
  banco.capturarArbol();
  // Si la extensión ya estaba activa, el banco aún no ha visto su `refresh`: se provoca uno inocuo
  // (quitar el filtro del árbol) para capturar el proveedor.
  if (!banco.proveedorEstado) await banco.ejecutar('sugoEngram.limpiarFiltroEstado');
  await banco.esperar(() => {
    const a = banco.arbol();
    return a && a.length && !a.some((n) => n.label.startsWith('Cargando'));
  }, { ms: 60000, que: 'que el árbol de Estado deje de decir «Cargando estado…»' });

  // --- comandos registrados ---
  const declarados = ext.packageJSON.contributes.commands.map((c) => c.command);
  const registrados = new Set(await banco.api.commands.getCommands(true));
  const faltan = declarados.filter((c) => !registrados.has(c));
  assert.deepEqual(faltan, [], 'comandos declarados y no registrados: ' + faltan.join(', '));
  caso.paso({
    pulsado: 'activar la extensión (VS Code recién abierto, perfil y hogar vacíos)',
    mostrado: ['comandos declarados en package.json: ' + declarados.length + '; todos registrados en el anfitrión'],
    disco: ['ajuste sugoEngram.projectRoot (global): ' + JSON.stringify(banco.ajuste('projectRoot'))],
  });

  // --- árbol «no instalado» ---
  const raices = banco.arbol();
  const por = (etiqueta) => raices.find((n) => n.label === etiqueta);
  assert.ok(por('SUGO Engram no detectado'), 'falta el nodo «SUGO Engram no detectado»: ' + raices.map((n) => n.label));
  assert.equal(por('Instalar SUGO Engram…') && por('Instalar SUGO Engram…').comando, 'sugoEngram.instalar');
  assert.equal(por('Ubicar instalación existente…') && por('Ubicar instalación existente…').comando, 'sugoEngram.ubicarInstalacion');
  assert.ok(!banco.ajuste('projectRoot'), 'el ajuste projectRoot no debería existir en un perfil limpio');

  const salida = (banco.canales.get('SUGO Engram') || []).join('\n');
  caso.paso({
    pulsado: '(nada: se mira el árbol de Estado tal como lo pinta la extensión)',
    mostrado: banco.arbolComoTexto().concat(banco.mostradoDesde(marca).map((d) => 'DIÁLOGO durante la activación: ' + d)),
    disco: ['canal de salida «SUGO Engram»: ' + (salida.includes('instalación no detectada') ? 'dice que no detectó instalación' : '(sin línea de detección: ' + salida.slice(0, 200) + ')')],
  });
  assert.equal(banco.mostrados.length - marca, 0, 'la activación en frío no debería mostrar diálogos');
};
