'use strict';
// Actualización de Engram desde la extensión: dueño de TODO el flujo del lado de la ventana (confirmar,
// cerrar el puente, lanzar la actualización del motor, interpretar su desenlace, ponerse a la versión
// del motor, instalar la VSIX y ofrecer recargar). La extensión es la puerta, no el cerebro: quien
// actualiza el motor, baja la VSIX y VERIFICA su firma y su huella es el ejecutable (`engram actualizar`
// y `engram actualizar --extension`); aquí solo se dispara, se interpreta lo que cuenta y se instala
// la ruta que Rust entrega, sin recalcular nada. La única regla propia de este lado es la API de VS
// Code (instalar una VSIX, recargar la ventana).
//
// Lo puro (la tabla desenlace → qué mostrar, la coherencia de versiones, la orden de recuperación)
// vive en actualizarPlan.js, probado sin stub; este fichero solo toca la ventana y el disco.
const vscode = require('vscode');
const fs = require('fs');
const plan = require('./actualizarPlan');

const BOTON_ACTUALIZAR = 'Actualizar';
const BOTON_RECUPERAR = 'Recuperar';
const BOTON_RECARGAR = 'Recargar ventana';
const BOTON_TERMINAL = 'Abrir terminal con la orden';

// Una sola actualización a la vez. Una segunda con la primera en vuelo competiría por el cerrojo del
// flujo de Rust (que la rechazaría con «sin tocar», pero tras haber cerrado ya el puente propio).
// Se libera siempre al acabar el trabajo (finally) y ANTES de enseñar el resultado: una notificación
// abierta no es una actualización en curso.
let enCurso = false;

// Tras instalar la VSIX nueva, la extensión vieja sigue activa hasta recargar la ventana. Mientras
// tanto no se vuelve a ofrecer ni a actualizar nada: el resultado ya está en disco y lo único que
// falta es recargar (el riesgo propio de instalar una extensión sobre sí misma).
let recargaPendiente = false;

/**
 * ¿Hay una actualización en curso o una recarga pendiente? La comprobación silenciosa y el botón de
 * actualizar lo consultan para no ofrecer lo que ya está hecho ni competir con lo que corre.
 * @returns {boolean}
 */
function ocupada() {
  return enCurso || recargaPendiente;
}

/**
 * Instala la VSIX que entregó Rust con la API de la propia ventana (no el CLI `code`, que en Cursor,
 * Antigravity o VSCodium se llama distinto o no está en el PATH) y, si instaló, BORRA el fichero: es
 * un residuo propio de la descarga. Si la instalación falla se deja el fichero ya verificado para que
 * el usuario pueda instalarlo a mano (la ruta se le dice en el mensaje).
 * @param {string} ruta Ruta de la VSIX ya verificada por Rust.
 * @param {(msg: string) => void} log Diario de la extensión.
 * @returns {Promise<boolean>} `true` si la ventana la instaló.
 */
async function instalarVsix(ruta, log) {
  try {
    await vscode.commands.executeCommand('workbench.extensions.installExtension', vscode.Uri.file(ruta));
  } catch (e) {
    log('instalar la VSIX falló: ' + (e && e.message ? e.message : e));
    return false;
  }
  try {
    fs.rmSync(ruta, { force: true });
  } catch (e) {
    log('no se pudo borrar la VSIX descargada: ' + (e && e.message ? e.message : e));
  }
  return true;
}

/**
 * Paso de la extensión: si no coincide con el motor, baja y instala la VSIX de la versión del motor.
 * Se hace con el núcleo REINICIALIZADO, o sea con el ejecutable ya vigente en `bin/`.
 * @param {Object} o
 * @param {?Object} o.nucleo Núcleo vigente (puede no estar instalado si la reinicialización falló).
 * @param {?string} o.versionMotor Versión que dijo el motor tras actualizar.
 * @param {string} o.versionExtension Versión de esta extensión.
 * @param {(msg: string) => void} o.log Diario de la extensión.
 * @returns {Promise<?{nivel: string, mensaje: string, recargar: boolean}>} `null` si no hay nada que
 *          decir (coinciden o no se sabe comparar).
 */
async function pasoExtension({ nucleo, versionMotor, versionExtension, log }) {
  const coherencia = plan.decidirCoherencia(versionMotor, versionExtension);
  if (coherencia === 'actualizar_motor') {
    return { nivel: 'aviso', mensaje: plan.textoExtensionAdelantada(versionMotor, versionExtension), recargar: false };
  }
  if (coherencia !== 'actualizar_extension') return null;
  if (!nucleo || !nucleo.instalado) {
    return { nivel: 'aviso', mensaje: 'No se pudo comprobar la instalación tras actualizar; la extensión se actualizará en el próximo intento.', recargar: false };
  }
  // La versión pedida es la del motor, no «la última»: así la extensión queda igual que el motor
  // aunque ya haya una release más nueva.
  const descarga = await nucleo.descargarExtension({ version: versionMotor });
  const p = plan.planExtension(descarga);
  if (!p.instalar) return { nivel: p.nivel, mensaje: p.mensaje, recargar: false };
  if (!(await instalarVsix(p.instalar, log))) {
    return { nivel: 'aviso', mensaje: plan.textoFalloInstalacion(p.instalar), recargar: false };
  }
  recargaPendiente = true;
  return { nivel: 'info', mensaje: plan.textoExtensionInstalada(p.version), recargar: true };
}

/**
 * Enseña el resumen final en UNA notificación (modal si hay que intervenir) y ejecuta el botón que
 * pulse el usuario. Va siempre DESPUÉS de que `actualizar` haya terminado: recargar la ventana antes
 * mataría el proceso a mitad y dejaría el diario en una fase intermedia.
 * @param {Object} r Resumen de `componerResumen`.
 * @param {Object} deps Dependencias de la extensión (`terminalDelMotor`, ver {@link actualizar}).
 * @returns {Promise<void>}
 */
async function presentar(r, deps) {
  const botones = [];
  if (r.terminal) botones.push(BOTON_TERMINAL);
  if (r.recargar) botones.push(BOTON_RECARGAR);
  const mostrar = r.nivel === 'error' ? vscode.window.showErrorMessage
    : (r.nivel === 'aviso' ? vscode.window.showWarningMessage : vscode.window.showInformationMessage);
  const sel = r.modal
    ? await mostrar(r.mensaje, { modal: true, detail: r.orden ? 'Orden de recuperación (cópiala si la necesitas):\n' + r.orden : undefined }, ...botones)
    : await mostrar(r.mensaje, ...botones);
  if (sel === BOTON_TERMINAL && r.terminal) {
    // Sin shell: la orden se lanza como proceso, con el ejecutable que dijo Rust y argumentos fijos.
    // Se deja abierta aunque salga bien: es el resultado de una recuperación y merece leerse.
    deps.terminalDelMotor({ nombre: 'Engram: recuperar actualización', ejecutable: r.terminal.ejecutable, args: r.terminal.args });
  } else if (sel === BOTON_RECARGAR) {
    await vscode.commands.executeCommand('workbench.action.reloadWindow');
  }
}

/**
 * Actualiza Engram (motor y, si no coincide, extensión) o recupera una actualización interrumpida.
 * Con clic y modal siempre: actualizar para el demonio, copia la base y puede pedir reiniciar el
 * cliente MCP, y hacerlo sin que el usuario lo pida rompería una sesión en marcha.
 *
 * Orden: cerrar el puente propio (en Windows mantiene abierto el ejecutable que el flujo aparta),
 * lanzar la actualización, REINICIALIZAR el núcleo sea cual sea el desenlace (el puente ya estaba
 * cerrado: dejarlo así mataría la extensión; con el ejecutable vigente es lo correcto en todos los
 * casos, incluido el código de uso 4 en que no se tocó nada), y solo si el desenlace lo pide revisar
 * la coherencia con la extensión.
 * @param {Object} o
 * @param {Object} o.deps Dependencias de la extensión (no se importan: extension.js importa este módulo).
 * @param {() => ?Object} o.deps.nucleo Devuelve el núcleo vigente.
 * @param {() => Promise<void>} o.deps.reinicializar Cierra y vuelve a inicializar el núcleo.
 * @param {string} o.deps.versionExtension Versión de esta extensión (`package.json`).
 * @param {() => Promise<void>} o.deps.repintarAviso Vuelve a preguntar al motor por «actualización disponible» y
 *        repinta el árbol (sin ofrecer nada: solo el estado).
 * @param {(o: {nombre: string, args: string[], ejecutable?: string}) => object} o.deps.terminalDelMotor Abre una
 *        terminal propia con el motor instalado (para la orden de recuperación manual).
 * @param {(msg: string) => void} o.deps.log Diario de la extensión.
 * @param {boolean} [o.recuperar=false] Recuperar una actualización cortada en vez de actualizar.
 * @returns {Promise<{estado: 'hecha'|'cancelada'|'en_curso'|'recarga_pendiente'|'sin_instalacion'}>}
 */
async function actualizar({ deps, recuperar = false }) {
  if (enCurso) {
    vscode.window.showInformationMessage('SUGO Engram: ya hay una actualización en curso.');
    return { estado: 'en_curso' };
  }
  // Causa raíz (hallada por la batería e2e): esta guarda bloqueaba TAMBIÉN la recuperación. Recargar
  // la ventana solo hace falta para activar la extensión nueva; recuperar una actualización cortada es
  // otra cosa (deja el motor en orden) y quien la pide tiene la base sin abrir: no puede esperar a la
  // recarga ni se le debe contestar «recarga» en su lugar.
  if (recargaPendiente && !recuperar) {
    const sel = await vscode.window.showInformationMessage(
      'SUGO Engram: la extensión ya se actualizó. Recarga la ventana para activarla.', BOTON_RECARGAR);
    if (sel === BOTON_RECARGAR) await vscode.commands.executeCommand('workbench.action.reloadWindow');
    return { estado: 'recarga_pendiente' };
  }
  const antes = deps.nucleo();
  if (!antes || !antes.instalado) {
    vscode.window.showErrorMessage('No hay una instalación del motor que actualizar.');
    return { estado: 'sin_instalacion' };
  }
  const boton = recuperar ? BOTON_RECUPERAR : BOTON_ACTUALIZAR;
  const ok = await vscode.window.showWarningMessage(
    recuperar
      ? 'Una actualización anterior quedó a medias. Se dejará Engram en orden con «engram actualizar --recuperar».'
      : 'Se actualizará Engram (el motor y, si no coincide con el motor, esta extensión). La actualización para el demonio y puede pedirte reiniciar tu cliente MCP.',
    { modal: true, detail: recuperar ? 'Recuperar la actualización interrumpida' : 'Actualizar Engram' },
    boton,
  );
  if (ok !== boton) return { estado: 'cancelada' };

  // Reentrada: tras el modal, que puede tardar y durante el cual otro clic habría pasado la guarda.
  if (enCurso) return { estado: 'en_curso' };
  enCurso = true;
  let resumen;
  try {
    await antes.cerrar();
    let d;
    try {
      d = await vscode.window.withProgress(
        { location: vscode.ProgressLocation.Notification, title: recuperar ? 'Engram: recuperando…' : 'Engram: actualizando…', cancellable: false },
        (progreso) => antes.actualizarMotor({
          recuperar,
          onLinea: (linea) => { deps.log(linea); progreso.report({ message: linea }); },
        }),
      );
    } finally {
      await deps.reinicializar();
    }
    const pm = plan.planDesenlaceMotor(d);
    if (pm.registrar) deps.log(pm.registrar);
    const ext = pm.encadenar
      // Causa raíz (hallada por la batería e2e): `instalada` del JSON de `engram actualizar` es la versión
      // del ejecutable que CORRE la orden, o sea la ANTERIOR tras una actualización; la que quedó
      // colocada es `nueva`. Con `instalada` la coherencia salía «igual» y la extensión no se
      // actualizaba nunca en el mismo clic. «Con qué versión quedó» lo da `quedo` (núcleo, formas.js),
      // un solo dueño: aquí ni en el plan se elige entre las dos.
      ? await pasoExtension({ nucleo: deps.nucleo(), versionMotor: d.quedo, versionExtension: deps.versionExtension, log: deps.log })
      : null;
    resumen = plan.componerResumen(pm, ext);
  } finally {
    enCurso = false;
  }
  // Causa raíz (hallada por la batería e2e): la comprobación silenciosa que dispara la reinicialización
  // del núcleo corre con `enCurso` aún activa y se salta, así que el aviso «vX → vY disponible» del
  // árbol nadie lo limpiaba al terminar. Se repinta aquí, ya libre y ANTES de presentar: la
  // notificación espera al usuario y el árbol no debe seguir anunciando lo ya instalado mientras tanto.
  await deps.repintarAviso();
  await presentar(resumen, deps);
  return { estado: 'hecha' };
}

module.exports = { actualizar, ocupada };
