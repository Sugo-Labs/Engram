'use strict';
const vscode = require('vscode');
const plan = require('./pendientesPlan');

/**
 * Las órdenes de la vista «Pendientes». Todas acaban en `pending` por `tool.call`, y lo que responde
 * la herramienta (que nombra a los que esperaban por el que se cierra) se enseña tal cual; de un
 * rechazo, solo el motivo.
 *
 * @param {Object} deps
 * @param {(id: string, fn: Function) => void} deps.reg Registra una orden.
 * @param {(args: Object) => Promise<{isError: boolean, text: string}>} deps.pending Llama a `pending`.
 * @param {() => void} deps.refrescar Repinta la vista.
 */
function registrarOrdenes({ reg, pending, refrescar }) {
  const elegido = (item) => {
    if (item && item._pendiente) return item._pendiente;
    vscode.window.showErrorMessage('Elige un pendiente en la vista Pendientes de Engram.');
    return null;
  };

  const hacer = async (args) => {
    const r = await pending(args);
    if (r.isError) vscode.window.showErrorMessage(plan.motivo(r.text));
    else vscode.window.showInformationMessage(r.text);
    refrescar();
  };

  async function fechaEscrita() {
    const texto = await vscode.window.showInputBox({
      prompt: 'Posponer hasta (año-mes-día)',
      placeHolder: 'AAAA-MM-DD',
      validateInput: (t) => (plan.diaElegido(t) === null ? 'Escribe la fecha como AAAA-MM-DD.' : null),
    });
    return plan.diaElegido(texto);
  }

  reg('sugoEngram.pendHecho', async (item) => {
    const p = elegido(item);
    if (p) await hacer(plan.argsHecho(p.id));
  });

  reg('sugoEngram.pendPosponer', async (item) => {
    const p = elegido(item);
    if (!p) return;
    const opcion = await vscode.window.showQuickPick(plan.plazos(Date.now()), { placeHolder: `Posponer ${plan.ficha(p)}` });
    if (!opcion) return;
    const hasta = opcion.hasta === null ? await fechaEscrita() : opcion.hasta;
    if (hasta !== null) await hacer(plan.argsPosponer(p.id, hasta));
  });

  reg('sugoEngram.pendDescartar', async (item) => {
    const p = elegido(item);
    if (!p) return;
    const ok = await vscode.window.showWarningMessage(
      `¿Descartar este pendiente?\n\n${plan.ficha(p)}`, { modal: true }, 'Descartar');
    if (ok === 'Descartar') await hacer(plan.argsDescartar(p.id));
  });

  reg('sugoEngram.pendReabrir', async (item) => {
    const p = elegido(item);
    if (p) await hacer(plan.argsReabrir(p.id));
  });
}

module.exports = { registrarOrdenes };
