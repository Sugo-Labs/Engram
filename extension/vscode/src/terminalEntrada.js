'use strict';
// Edición de línea MÍNIMA de lo que el usuario teclea en la terminal propia de la extensión (parte
// PURA: sin `vscode`, sin procesos; probada en terminalEntrada.test.js). PORQUÉ existe: una terminal
// de extensión (`Pseudoterminal`) recibe las teclas crudas y no hay shell que haga eco, borre ni
// envíe líneas; si no se hace aquí, el usuario teclea a ciegas y el instalador (que puede pedir
// confirmaciones escritas) no recibe nada hasta un salto de línea que nadie ha formado.

/** Secuencias de escape (flechas, Supr, etc.): no se editan, se descartan enteras. */
const RE_ESCAPE = /\u001b(?:\[[0-9;?]*[ -/]*[@-~]|O.|.)/g;

/**
 * Procesa lo tecleado (un trozo puede traer varias teclas: pegar texto) sobre la línea en curso.
 * @param {string} linea Texto de la línea que el usuario lleva escrito y aún no ha enviado.
 * @param {string} datos Teclas recibidas de la terminal.
 * @returns {{linea: string, eco: string, enviar: string[], interrumpir: boolean}} `linea` es la nueva línea
 *   en curso; `eco` lo que hay que pintar en la terminal; `enviar` las líneas completas (con su salto) que
 *   hay que escribir en la entrada del proceso; `interrumpir` pide parar el proceso (Ctrl+C).
 */
function procesarTecleo(linea, datos) {
  let actual = linea;
  let eco = '';
  const enviar = [];
  let interrumpir = false;
  const teclas = Array.from(String(datos).replace(RE_ESCAPE, ''));
  for (let i = 0; i < teclas.length; i++) {
    const t = teclas[i];
    if (t === '\r' || t === '\n') {
      // «\r\n» de un pegado es UN salto, no dos líneas.
      if (t === '\r' && teclas[i + 1] === '\n') i++;
      eco += '\r\n';
      enviar.push(actual + '\n');
      actual = '';
    } else if (t === '\u007f' || t === '\b') {
      const letras = Array.from(actual);
      if (letras.length) {
        letras.pop();
        actual = letras.join('');
        eco += '\b \b';
      }
    } else if (t === '\u0003') {
      interrumpir = true;
      actual = '';
      eco += '^C\r\n';
    } else if (t >= ' ') {
      actual += t;
      eco += t;
    }
    // Resto de caracteres de control: se ignoran.
  }
  return { linea: actual, eco, enviar, interrumpir };
}

/**
 * Salida del proceso lista para una terminal de extensión: esta exige «\r\n» y los programas de
 * consola escriben «\n» a secas (sin él, cada línea empieza donde acabó la anterior). Un «\r» suelto
 * (barras de progreso) se respeta.
 * @param {string} texto Trozo de salida.
 * @returns {string}
 */
function paraTerminal(texto) {
  return String(texto).replace(/\r?\n/g, '\r\n');
}

/**
 * Orden tal como se la enseñamos al usuario en la primera línea de la terminal: ejecutable y
 * argumentos, con comillas solo en lo que lleva blancos (rutas con espacios). Es solo para LEER: el
 * proceso se lanza sin shell, con los argumentos separados, así que aquí no hay nada que escapar.
 * @param {string} ejecutable Ruta del ejecutable.
 * @param {string[]} args Argumentos.
 * @returns {string}
 */
function textoOrden(ejecutable, args) {
  return [ejecutable].concat(args).map((p) => (/\s/.test(p) ? '"' + p + '"' : p)).join(' ');
}

module.exports = { procesarTecleo, paraTerminal, textoOrden };
