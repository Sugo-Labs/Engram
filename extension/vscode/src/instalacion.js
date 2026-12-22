'use strict';
// Primera instalación de Engram desde la extensión: dueño de TODO el flujo (localizar la semilla,
// permiso de ejecución, carpeta, consentimiento, terminal, juicio al cerrar, ajuste y reinicio del
// núcleo). La extensión es la puerta, no el cerebro: el ejecutable semilla que viaja en la VSIX
// (`<extensión>/motor/engram[.exe]`) hace el trabajo con `instalar --en <carpeta> --apply`, que
// también cablea los clientes y baja el modelo. Las reglas de Rust (carpeta por defecto, qué es una
// raíz, no retroceder el ejecutable, códigos) se le PREGUNTAN a Rust; aquí no se recalculan.
//
// Si el usuario tiene una instalación 4.x (Node), antes de lanzar la instalación se la busca con
// `relevo --hallar` (proceso oculto) y se le PREGUNTA en un diálogo si se trasladan sus memorias; su
// respuesta viaja en los argumentos y el motor no vuelve a preguntar. El criterio de qué es una 4.x
// y de si se puede trasladar es de Rust: aquí solo se muestra lo que dice.
//
// Lo puro (argumentos, juicio, textos) vive en instalacionPlan.js; este fichero solo toca la
// ventana, el disco y la terminal.
const vscode = require('vscode');
const fs = require('fs');
const { abrirTerminal } = require('./terminal');
const { textoOrden } = require('./terminalEntrada');
const { modeloFalta } = require('./saludPlan');
const { leerAjustes, guardarRaiz, esRutaLocal } = require('./ajustes');
const {
  OPCION_TRASLADAR, OPCION_SIN_TRASLADAR, argumentosInstalar, elementosDelSelector, juzgarInstalacion, leerHallazgo,
  textoSinSemilla, textosConfirmacion, textosTraslado,
} = require('./instalacionPlan');

const OPCION_AQUI = 'Instalar aquí';
const OPCION_OTRA = 'Elegir otra carpeta';
const OPCION_REINTENTAR = 'Reintentar';
const OPCION_PREPARAR = 'Preparar el modelo';

// Una sola instalación a la vez: una segunda terminal sobre la misma carpeta competiría por el
// cerrojo de `data/` y por la copia del ejecutable. Se libera siempre al acabar (finally).
let enCurso = false;

/**
 * Selector de carpeta de la instalación.
 * @returns {Promise<(string|null)>} La carpeta elegida, o `null` si se canceló.
 */
async function elegirCarpeta() {
  const pick = await vscode.window.showOpenDialog({
    canSelectFiles: false,
    canSelectFolders: true,
    canSelectMany: false,
    openLabel: 'Instalar SUGO Engram aquí',
    title: 'Elige la carpeta donde instalar SUGO Engram (contendrá el motor, la base y los modelos)',
  });
  const carpeta = pick && pick.length ? pick[0].fsPath : null;
  // Una carpeta de red se instalaría y luego su ajuste se ignoraría.
  if (carpeta && !esRutaLocal(carpeta)) {
    vscode.window.showErrorMessage(`"${carpeta}" no es una carpeta de este equipo: elige una ruta local.`);
    return null;
  }
  return carpeta;
}

/**
 * Modal de consentimiento, con salida a «elegir otra carpeta» tantas veces como haga falta. Se
 * vuelve a mostrar con la carpeta nueva (y su aviso de espacios): elegir y confirmar son dos actos.
 * @param {?string} propuesta Carpeta sugerida por Rust, o `null` si no la dio.
 * @returns {Promise<(string|null)>} La carpeta confirmada, o `null` si el usuario cancela.
 */
async function confirmarCarpeta(propuesta) {
  let carpeta = propuesta;
  for (;;) {
    if (!carpeta) {
      carpeta = await elegirCarpeta();
      if (!carpeta) return null;
    }
    const t = textosConfirmacion(carpeta);
    const sel = await vscode.window.showInformationMessage(
      t.mensaje, { modal: true, detail: t.detalle }, OPCION_AQUI, OPCION_OTRA,
    );
    if (sel === OPCION_AQUI) return carpeta;
    if (sel !== OPCION_OTRA) return null;
    // Cancelar el selector deja la carpeta anterior (si la había) y vuelve a preguntar.
    carpeta = (await elegirCarpeta()) || carpeta;
  }
}

/**
 * Diálogo de una 4.x concreta: «Trasladar mis memorias» o «Instalar sin trasladar». Cerrar el
 * diálogo cancela (el modal ya trae su propio «Cancelar»).
 * @param {{raiz: string, version: string}} nodo
 * @returns {Promise<?{accion: ('trasladar'|'sin'), raiz: (string|undefined)}>} La decisión, o `null` si se cancela.
 */
async function preguntarPorUna(nodo) {
  const t = textosTraslado(nodo);
  const sel = await vscode.window.showInformationMessage(
    t.mensaje, { modal: true, detail: t.detalle }, OPCION_TRASLADAR, OPCION_SIN_TRASLADAR,
  );
  if (sel === OPCION_TRASLADAR) return { accion: 'trasladar', raiz: nodo.raiz };
  if (sel === OPCION_SIN_TRASLADAR) return { accion: 'sin' };
  return null;
}

/**
 * Busca una instalación 4.x y deja elegir al usuario qué hacer con ella. Si la búsqueda falla (el
 * ejecutable no la entiende, plazo, JSON ilegible) NO es un error de la instalación: se registra y se
 * sigue como si no hubiera 4.x, que es lo que se hacía antes de existir esta pregunta.
 * @param {Object} nucleo Módulo del núcleo (`hallarInstalacionesNode`).
 * @param {string} semilla Ejecutable semilla.
 * @param {(msg: string) => void} log Diario de la extensión.
 * @returns {Promise<{cancelado: boolean, traslado: ?Object}>} `traslado` es la decisión para
 *   {@link argumentosInstalar}, o `null` si no hay 4.x que decidir.
 */
async function decidirTraslado(nucleo, semilla, log) {
  let texto = null;
  try {
    texto = await nucleo.hallarInstalacionesNode(semilla);
  } catch (e) {
    log('no se pudo buscar una instalación 4.x: ' + (e.message || e));
    return { cancelado: false, traslado: null };
  }
  const hallazgo = leerHallazgo(texto);
  if (hallazgo.error) log('la búsqueda de una instalación 4.x no sirvió, se instala como siempre: ' + hallazgo.error);
  const { encontradas } = hallazgo;
  if (!encontradas.length) return { cancelado: false, traslado: null };
  let nodo = encontradas[0];
  if (encontradas.length > 1) {
    const elegido = await vscode.window.showQuickPick(elementosDelSelector(encontradas), {
      title: 'Hay varias instalaciones 4.x de Engram',
      placeHolder: 'Elige la que quieres trasladar, o instala sin trasladar',
      ignoreFocusOut: true,
    });
    if (!elegido) return { cancelado: true, traslado: null };
    if (!elegido.nodo) return { cancelado: false, traslado: { accion: 'sin' } };
    nodo = elegido.nodo;
  }
  const traslado = await preguntarPorUna(nodo);
  log('instalación 4.x en ' + nodo.raiz + ' (versión ' + nodo.version + '): ' + (traslado ? traslado.accion : 'cancelado'));
  return { cancelado: !traslado, traslado };
}

/**
 * Guarda `sugoEngram.projectRoot` (ajustes de usuario) y asegura que el núcleo se reinicializa SIN recargar la
 * ventana. El cambio de ajuste ya dispara la reinicialización por el oyente de configuración de
 * extension.js; si el valor YA era ese no hay evento y se reinicializa a mano. Hacer las dos cosas
 * siempre lanzaría dos reinicializaciones concurrentes (dos núcleos y dos sondeos, uno huérfano).
 * @param {string} carpeta Raíz recién instalada.
 * @param {() => Promise<void>} reinicializar Reinicializa el núcleo con la configuración vigente.
 */
async function fijarInstalacion(carpeta, reinicializar) {
  const cfg = vscode.workspace.getConfiguration('sugoEngram');
  const yaEra = leerAjustes(cfg).projectRoot === carpeta;
  await guardarRaiz(cfg, carpeta);
  if (yaEra) await reinicializar();
}

/**
 * Lanza `instalar --en <carpeta> --apply` con la semilla en una terminal visible y juzga cómo acabó.
 * Terminal y no proceso oculto: `instalar` toca la configuración global del usuario, descarga el
 * modelo con progreso y, si se traslada una 4.x, el relevo para el demonio de Node y cuenta cada paso
 * (la terminal reenvía lo que el usuario teclea). Se deja abierta aunque salga bien: sin red el motor
 * sale con el código de «instalado, falta el modelo» (lo instalado sirve y la descarga se reanuda)
 * y el detalle del aviso solo está en esa salida.
 * @param {string} semilla Ejecutable semilla.
 * @param {string} carpeta Carpeta de la instalación.
 * @param {Object} nucleo Módulo del núcleo (`rutaEjecutable`, `lanzarInteractivo`).
 * @param {?Object} traslado Decisión sobre la 4.x (ver {@link argumentosInstalar}).
 * @returns {Promise<{ok: boolean, motivo: ?string, terminal: {cerrar: () => void}}>} `terminal` para
 *   que quien reintente pueda descartar la que quedó abierta con el fallo.
 */
async function lanzarYJuzgar(semilla, carpeta, nucleo, traslado) {
  const args = argumentosInstalar(carpeta, traslado);
  const terminal = abrirTerminal({
    nombre: 'Instalar SUGO Engram',
    orden: textoOrden(semilla, args),
    lanzar: (onSalida) => nucleo.lanzarInteractivo(semilla, args, { onSalida }),
  });
  const { codigo } = await terminal.terminado;
  return {
    ...juzgarInstalacion({ codigo, ejecutablePresente: fs.existsSync(nucleo.rutaEjecutable(carpeta)) }),
    terminal,
  };
}

/**
 * Aviso de «instalado, pero falta el modelo» con el botón que lo descarga en la terminal. No espera
 * al clic: el aviso no debe retener el resultado de la instalación.
 * @param {(o: {nombre: string, args: string[]}) => object} terminalDelMotor Abre una terminal con el motor instalado.
 */
function avisarFaltaModelo(terminalDelMotor) {
  vscode.window.showWarningMessage(
    'SUGO Engram: instalado, pero falta el modelo de embeddings (sin él no hay búsqueda semántica). '
    + 'Se descarga con «engram preparar» y se puede reanudar si se corta.',
    OPCION_PREPARAR,
  ).then((sel) => {
    if (sel === OPCION_PREPARAR) terminalDelMotor({ nombre: 'Engram: preparar el modelo', args: ['preparar'] });
  });
}

/**
 * Tras una instalación que salió con 0, pregunta al motor (no al disco) si falta el modelo de
 * embeddings y, si falta, lo avisa (ver {@link avisarFaltaModelo}). PORQUÉ: el código de salida
 * `instalar` ya dice «sin modelo» cuando `preparar` falla en la propia instalación; esta medida
 * cubre el resto (modelo descartado o borrado después) y la regla «qué cuenta como modelo
 * presente» sigue siendo de Rust (comprobación `modelo` de `health`).
 * @param {Object} deps
 * @param {() => Promise<?Object>} deps.salud Mide y devuelve el informe de `health` (`null` si no se pudo).
 * @param {(o: {nombre: string, args: string[]}) => object} deps.terminalDelMotor Abre una terminal con el motor instalado.
 * @param {(msg: string) => void} deps.log Diario de la extensión.
 * @returns {Promise<boolean>} `true` si avisó de que falta el modelo.
 */
async function avisarSiFaltaModelo({ salud, terminalDelMotor, log }) {
  let informe = null;
  try { informe = await salud(); } catch (e) { log('no se pudo medir la salud tras instalar: ' + (e.message || e)); }
  if (!modeloFalta(informe)) return false;
  avisarFaltaModelo(terminalDelMotor);
  return true;
}

/**
 * Primera instalación guiada. Nunca lanza por un fallo de la instalación: lo cuenta al usuario.
 * @param {Object} deps
 * @param {string} deps.extensionPath Carpeta de la extensión (`context.extensionPath`).
 * @param {Object} deps.nucleo Módulo del núcleo: `rutaSemilla`, `carpetaPorDefecto`,
 *   `hallarInstalacionesNode`, `rutaEjecutable`.
 * @param {() => Promise<void>} deps.reinicializar Reinicializa el núcleo con el ajuste vigente.
 * @param {() => Promise<?Object>} deps.salud Informe de salud del motor ya instalado (ver {@link avisarSiFaltaModelo}).
 * @param {(o: {nombre: string, args: string[]}) => object} deps.terminalDelMotor Terminal con el motor instalado.
 * @param {(msg: string) => void} deps.log Diario de la extensión.
 * @returns {Promise<{estado: 'instalado'|'cancelado'|'sin_semilla'|'en_curso'|'fallida', carpeta?: string}>}
 */
async function instalar({ extensionPath, nucleo, reinicializar, salud, terminalDelMotor, log }) {
  if (enCurso) {
    vscode.window.showInformationMessage('SUGO Engram: ya hay una instalación en curso (mira su terminal).');
    return { estado: 'en_curso' };
  }
  const semilla = nucleo.rutaSemilla(extensionPath);
  if (!fs.existsSync(semilla)) {
    vscode.window.showErrorMessage(textoSinSemilla(semilla));
    return { estado: 'sin_semilla' };
  }
  enCurso = true;
  try {
    // El zip de la VSIX no garantiza conservar el bit de ejecución (p. ej. si se empaquetó desde
    // Windows): sin él el primer lanzamiento en Linux/macOS falla con EACCES. Es idempotente e
    // inofensivo si ya lo tiene; si el directorio es de solo lectura se sigue y el fallo, si lo hay,
    // saldrá en la propia terminal con su causa.
    if (process.platform !== 'win32') {
      try { fs.chmodSync(semilla, 0o755); } catch (e) { log('chmod de la semilla falló: ' + (e.message || e)); }
    }

    let carpeta = await confirmarCarpeta(await nucleo.carpetaPorDefecto(semilla));
    // Una vez confirmada la carpeta y antes de tocar nada: la 4.x se pregunta una sola vez, y la
    // decisión se conserva si luego se reintenta o se cambia de carpeta.
    let traslado = null;
    if (carpeta) {
      const decision = await decidirTraslado(nucleo, semilla, log);
      if (decision.cancelado) return { estado: 'cancelado' };
      traslado = decision.traslado;
    }
    let fallida = null;
    while (carpeta) {
      // La terminal del intento anterior se quedó abierta con su fallo para poder leerlo; al
      // reintentar ya cumplió y se descarta para no apilar terminales.
      if (fallida) fallida.cerrar();
      const juicio = await lanzarYJuzgar(semilla, carpeta, nucleo, traslado);
      if (juicio.ok) {
        await fijarInstalacion(carpeta, reinicializar);
        vscode.window.showInformationMessage(
          'SUGO Engram instalado en ' + carpeta + '. Reinicia tu cliente MCP (Claude Code, VS Code…) '
          + 'para que use los hooks y el servidor nuevos.',
        );
        // El motor ya dijo que falta el modelo: no hace falta medirlo otra vez.
        if (juicio.sinModelo) avisarFaltaModelo(terminalDelMotor);
        else await avisarSiFaltaModelo({ salud, terminalDelMotor, log });
        return { estado: 'instalado', carpeta };
      }
      fallida = juicio.terminal;
      log('instalación fallida en ' + carpeta + ': ' + juicio.motivo);
      // La orden es idempotente (el marcador se escribe antes de copiar y un corte se retoma), así
      // que reintentar sobre la misma carpeta es seguro.
      const sel = await vscode.window.showErrorMessage(
        'SUGO Engram: ' + juicio.motivo + '. El motivo está en la terminal «Instalar SUGO Engram», que sigue abierta.',
        OPCION_REINTENTAR, OPCION_OTRA,
      );
      if (sel === OPCION_OTRA) carpeta = await confirmarCarpeta(null);
      else if (sel !== OPCION_REINTENTAR) return { estado: 'fallida', carpeta };
    }
    return { estado: 'cancelado' };
  } finally {
    enCurso = false;
  }
}

module.exports = { instalar };
