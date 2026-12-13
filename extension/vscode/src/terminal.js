'use strict';
// Terminal PROPIA de la extensión para las órdenes de Engram que el usuario tiene que ver (instalar,
// remedios de salud, servicio, recuperar). Dueño ÚNICO: nadie más llama a `createTerminal` ni
// teclea texto en un shell.
//
// PORQUÉ una `Pseudoterminal` y no una terminal con `shellPath`: con `shellPath` el proceso ES el de
// la terminal y VS Code la cierra en cuanto sale, también si falló; el motivo del fallo (lo único
// que el usuario necesitaba leer) desaparecía en menos de un segundo y el aviso «revisa la
// terminal» remitía a algo que ya no existía. Con un pty propio el ciclo de vida de la terminal es
// nuestro: se queda abierta si el proceso falla, y el código de salida se entrega directamente en
// vez de deducirlo de `onDidCloseTerminal` (que además no distingue un cierre a mano).
//
// El proceso lo lanza el núcleo (`lanzar`, de core/ejecutable.js): `child_process` solo existe allí.
// Aquí solo se pinta su salida y se le reenvía lo que el usuario teclea (terminalEntrada.js).
const vscode = require('vscode');
const { procesarTecleo, paraTerminal } = require('./terminalEntrada');

/**
 * Abre y muestra una terminal que ejecuta lo que arranque `lanzar` y enseña su salida en vivo.
 *
 * Al acabar el proceso: con código 0 y `cerrarAlAcabarBien` la terminal se cierra sola; en cualquier
 * otro caso (fallo, o éxito sin cierre automático) escribe cómo terminó y se queda abierta hasta que
 * el usuario la cierre. El código se entrega en `terminado` en cuanto el proceso sale, sin esperar a
 * ese cierre.
 * @param {Object} o
 * @param {string} o.nombre Título de la terminal.
 * @param {(onSalida: (texto: string) => void) => {escribir: (t: string) => void, matar: () => void,
 *   fin: Promise<{codigo: ?number, error: ?string}>}} o.lanzar Arranca el proceso (el núcleo, con su
 *   ejecutable, argumentos, carpeta y entorno). Se llama al abrirse la terminal, no antes: lo que el
 *   proceso escribiera antes de que VS Code conecte el pty se perdería.
 * @param {string} [o.orden] Orden a enseñar en la primera línea (ver `textoOrden`): el usuario ve QUÉ se
 *   está ejecutando, que ya no lo dice el título de un proceso de shell.
 * @param {boolean} [o.cerrarAlAcabarBien=false] Cerrar la terminal si el proceso sale con 0. Lo decide
 *   quien la pide: si su salida tiene algo que leer aunque todo vaya bien (un aviso), no se cierra.
 * @returns {{terminal: object, terminado: Promise<{codigo: (number|undefined)}>, cerrar: () => void}}
 *   `terminado` resuelve con `codigo` numérico, o `undefined` si el proceso no llegó a lanzarse, lo
 *   mató una señal o el usuario cerró la terminal antes de que acabara: quien juzga debe tratarlo
 *   como fallo, nunca como éxito. `cerrar` descarta la terminal (y mata el proceso si seguía vivo).
 */
function abrirTerminal({ nombre, lanzar, orden, cerrarAlAcabarBien = false }) {
  const escritura = new vscode.EventEmitter();
  const cierre = new vscode.EventEmitter();
  let proceso = null;
  let acabado = false;
  let linea = '';
  let resolverTerminado;
  const terminado = new Promise((r) => { resolverTerminado = r; });

  // Una sola salida del estado «vivo»: cierra el hueco entre el fin natural del proceso y el cierre
  // manual de la terminal (los dos llaman aquí y solo el primero cuenta).
  const acabar = (codigo) => {
    if (acabado) return false;
    acabado = true;
    resolverTerminado({ codigo });
    return true;
  };

  const pty = {
    onDidWrite: escritura.event,
    onDidClose: cierre.event,
    open() {
      if (orden) escritura.fire(paraTerminal('> ' + orden + '\n'));
      try {
        proceso = lanzar((texto) => escritura.fire(paraTerminal(texto)));
      } catch (e) {
        escritura.fire(paraTerminal('\nNo se pudo lanzar el proceso: ' + (e && e.message ? e.message : e) + '\n'));
        acabar(undefined);
        return;
      }
      proceso.fin.then(({ codigo, error }) => {
        const numerico = Number.isInteger(codigo) ? codigo : undefined;
        if (!acabar(numerico)) return;
        if (numerico === 0 && cerrarAlAcabarBien) {
          cierre.fire(0);
          return;
        }
        let aviso;
        if (error) aviso = 'No se pudo lanzar el proceso: ' + error;
        else if (numerico === undefined) aviso = 'El proceso se interrumpió sin código de salida.';
        else if (numerico === 0) aviso = 'El proceso terminó correctamente.';
        else aviso = 'El proceso terminó con código ' + numerico + '.';
        escritura.fire(paraTerminal('\n[' + aviso + ' Cierra esta terminal cuando hayas leído la salida.]\n'));
      });
    },
    // VS Code llama a close() cuando el usuario cierra la terminal (y también tras nuestro cierre
    // automático): si el proceso seguía vivo se interrumpe, y quien esperaba el código lo recibe
    // como «sin código» (fallo), no se queda colgado.
    close() {
      if (!acabado) {
        acabar(undefined);
        if (proceso) proceso.matar();
      }
      escritura.dispose();
      cierre.dispose();
    },
    handleInput(datos) {
      if (acabado || !proceso) return;
      const r = procesarTecleo(linea, datos);
      linea = r.linea;
      if (r.eco) escritura.fire(r.eco);
      for (const l of r.enviar) proceso.escribir(l);
      if (r.interrumpir) proceso.matar();
    },
  };

  const terminal = vscode.window.createTerminal({ name: nombre, pty });
  terminal.show();
  return { terminal, terminado, cerrar: () => terminal.dispose() };
}

module.exports = { abrirTerminal };
