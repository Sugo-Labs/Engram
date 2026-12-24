'use strict';
// Parte PURA de la primera instalación (sin `vscode`, sin disco, sin procesos): qué se le pide al
// ejecutable semilla, cómo se juzga su resultado y qué se le dice al usuario. Vive aparte de
// instalacion.js (que habla con la ventana) para poder probarla sin stub.
//
// Lo que NO está aquí a propósito, porque lo decide Rust y la extensión solo lo pregunta o lo lee de
// su salida: la carpeta por defecto (`instalar --ruta-por-defecto`), qué es una raíz, si se retrocede
// el ejecutable, si se baja el modelo, qué es una instalación 4.x (`relevo --hallar`) y cada código
// de salida de `instalar`.
// La única excepción es
// el número de «instalado, falta el modelo» (CODIGO_SIN_MODELO), que hay que reconocer para no
// tratarlo como fallo: su dueño es `motor::instalador::primera::SALIDA_SIN_MODELO` y su prueba de
// proceso fija el mismo valor.

/** Código con el que `instalar --en` dice «instalado, pero `engram preparar` no terminó». */
const CODIGO_SIN_MODELO = 4;

/** Botón del modal de traslado: traslada la 4.x hallada. */
const OPCION_TRASLADAR = 'Trasladar mis memorias';

/** Botón (y elemento del selector) que instala sin trasladar. */
const OPCION_SIN_TRASLADAR = 'Instalar sin trasladar';

/**
 * Argumentos de la primera instalación: `instalar --en <carpeta> --apply`. Sin `--apply` el
 * ejecutable solo cuenta lo que haría; sin `--sin-modelo` encadena la descarga del modelo, que es la
 * decisión del dueño (una orden deja una instalación funcional). La carpeta viaja como UN argumento:
 * al no haber shell, no hay nada que entrecomillar.
 *
 * Con `traslado` la orden lleva ya la decisión del usuario, y el motor no vuelve a preguntar (en una
 * terminal lo haría, y dos preguntas por lo mismo serían una): `{accion: 'trasladar', raiz}` añade
 * `--trasladar-desde <raiz>` y `{accion: 'sin'}` añade `--sin-trasladar`. Sin `traslado` es la orden
 * de siempre (no se halló ninguna 4.x).
 * @param {string} carpeta Carpeta de la instalación.
 * @param {?{accion: ('trasladar'|'sin'), raiz: (string|undefined)}} [traslado] Decisión sobre la 4.x.
 * @returns {string[]}
 */
function argumentosInstalar(carpeta, traslado) {
  const args = ['instalar', '--en', carpeta, '--apply'];
  if (traslado && traslado.accion === 'trasladar') args.push('--trasladar-desde', traslado.raiz);
  else if (traslado && traslado.accion === 'sin') args.push('--sin-trasladar');
  return args;
}

/**
 * Lee, con tolerancia, la salida de `relevo --hallar` (`{encontradas, descartadas}`). Toda 4.x
 * hallada es trasladable (el motor no pone suelo de versión), así que solo se leen raíz y versión;
 * lo que no se entiende se descarta, y un texto que no es el JSON esperado da una lista vacía con
 * el `error` para el registro: ante la duda se instala como siempre, que es lo que había antes y
 * nunca es peor que no preguntar.
 * @param {?string} texto Salida estándar del motor; `null` si la orden falló.
 * @returns {{encontradas: Array<{raiz: string, version: string}>, error: ?string}}
 */
function leerHallazgo(texto) {
  if (typeof texto !== 'string') return { encontradas: [], error: 'la búsqueda no devolvió nada' };
  let j;
  try { j = JSON.parse(texto); } catch (e) { return { encontradas: [], error: 'la salida no es JSON: ' + e.message }; }
  if (!j || typeof j !== 'object' || !Array.isArray(j.encontradas)) {
    return { encontradas: [], error: 'el JSON no tiene la forma esperada (falta «encontradas»)' };
  }
  const encontradas = [];
  for (const n of j.encontradas) {
    if (!n || typeof n.raiz !== 'string' || !n.raiz) continue;
    encontradas.push({
      raiz: n.raiz,
      version: typeof n.version === 'string' && n.version ? n.version : '?',
    });
  }
  return { encontradas, error: null };
}

/**
 * Textos del modal de una 4.x. Mismo sentido que la pregunta del motor (`LA_4X_QUEDA` en
 * `motor/src/relevo/mod.rs`, su única redacción): qué se traslada, que los datos de la 4.x se copian
 * sin borrarse ni cambiarse y que lo único que se le hace es cerrar su demonio, pasar sus clientes a la instalación nueva
 * y quitar su arranque automático. No puede afirmar más: la carpeta SÍ cambia en eso.
 * @param {{raiz: string, version: string}} nodo
 * @returns {{mensaje: string, detalle: string}}
 */
function textosTraslado(nodo) {
  const donde = 'He encontrado tu Engram 4.x en ' + nodo.raiz + ' (versión ' + nodo.version + ').';
  return {
    mensaje: donde + ' ¿Traslado tus memorias, modelos y configuración a la instalación nueva?',
    detalle: 'Tus memorias, modelos y ficheros de la 4.x no se borran ni se cambian: se copian. Lo que sí se le hace a la 4.x: si su demonio está en marcha se le pide un cierre limpio y, si los hay, se cierran sus procesos que quedan a la escucha (nunca se mata nada); se deja en su carpeta de datos una marca temporal que se retira al terminar; y sus clientes pasan a usar la instalación nueva; su arranque automático (si lo tenía) se quita y no se pone otro.',
  };
}

/**
 * Elementos del selector cuando hay VARIAS 4.x: cada raíz con su versión y, al final, instalar sin
 * trasladar. `nodo` es la 4.x que representa (`null` en el de instalar sin trasladar).
 * @param {Array<{raiz: string, version: string}>} encontradas
 * @returns {Array<{label: string, description: string, nodo: ?Object}>}
 */
function elementosDelSelector(encontradas) {
  const items = encontradas.map((n) => ({
    label: n.raiz,
    description: 'versión ' + n.version,
    nodo: n,
  }));
  items.push({ label: OPCION_SIN_TRASLADAR, description: 'no se traslada nada', nodo: null });
  return items;
}

/**
 * ¿La ruta lleva espacios u otro blanco? Antigravity no admite comillas en la orden de un hook, así
 * que una carpeta con espacios rompería el cableado con él. No la prohíbe (el perfil de Windows puede
 * tenerlos y el sistema por defecto de macOS los lleva): solo se avisa.
 * @param {string} carpeta
 * @returns {boolean}
 */
function llevaEspacios(carpeta) {
  return /\s/.test(carpeta);
}

/**
 * Textos del modal de confirmación para una carpeta. El modal es el consentimiento: tiene que decir
 * qué se va a tocar fuera de la carpeta (la configuración de los clientes) y cuánto pesa.
 * @param {string} carpeta Carpeta propuesta.
 * @returns {{mensaje: string, detalle: string}}
 */
function textosConfirmacion(carpeta) {
  const lineas = [
    'Esa carpeta contendrá el motor, la base de datos y los modelos (cientos de MB).',
    'Se descargará el modelo de embeddings en el acto y se cablearán Claude Code, Antigravity y VS Code (configuración global del usuario).',
    'No se añade ningún arranque al iniciar sesión: Engram lo arranca solo el primer cliente que lo necesita.',
  ];
  if (llevaEspacios(carpeta)) {
    lineas.push(
      'AVISO: la ruta lleva espacios. Antigravity no admite comillas en la orden de sus hooks y la '
      + 'integración con él podría fallar. Te recomendamos elegir otra carpeta.',
    );
  }
  return { mensaje: 'Instalar SUGO Engram en: ' + carpeta, detalle: lineas.join('\n\n') };
}

/**
 * Juicio sobre la terminal de instalación al cerrarse: ÉXITO solo si el proceso salió con código 0
 * (o el de «instalado, falta el modelo») Y existe el ejecutable instalado. Las dos condiciones a la
 * vez porque ninguna basta sola: el código 0 sin ejecutable sería una instalación fantasma (se
 * guardaría un ajuste apuntando a la nada), y el ejecutable sin código 0 puede ser una instalación
 * a medias (la orden es idempotente: se reintenta). Sin modelo sigue siendo éxito, pero lo dice
 * (`sinModelo`): lo instalado sirve y repetir la instalación no baja el modelo, así que quien
 * llama avisa con la orden `engram preparar` en vez de reintentar.
 * @param {Object} o
 * @param {(number|undefined)} o.codigo Código de salida; `undefined` si no hubo (cierre a mano).
 * @param {boolean} o.ejecutablePresente Si existe `<carpeta>/bin/engram[.exe]`.
 * @returns {{ok: boolean, motivo: ?string, sinModelo: boolean}} `motivo` solo si `ok` es false.
 */
function juzgarInstalacion({ codigo, ejecutablePresente }) {
  if (codigo === undefined) {
    return { ok: false, motivo: 'la terminal se cerró antes de que la instalación terminara', sinModelo: false };
  }
  if (codigo !== 0 && codigo !== CODIGO_SIN_MODELO) {
    return { ok: false, motivo: 'la instalación terminó con código ' + codigo, sinModelo: false };
  }
  if (!ejecutablePresente) {
    return { ok: false, motivo: 'la instalación terminó sin error pero no dejó el ejecutable (bin/engram) en la carpeta', sinModelo: false };
  }
  return { ok: true, motivo: null, sinModelo: codigo === CODIGO_SIN_MODELO };
}

/**
 * Texto cuando la VSIX no trae el ejecutable semilla (extensión instalada desde un mercado o fork
 * que descartó el binario, o construida sin él). Remite al ejecutable suelto de la release, cuya
 * primera instalación es la misma orden que lanza la extensión.
 * @param {string} semilla Ruta donde se esperaba el ejecutable.
 * @returns {string}
 */
function textoSinSemilla(semilla) {
  return 'Esta extensión no trae el motor de Engram (no se encontró ' + semilla + '). '
    + 'Descarga el ejecutable suelto de la release de SUGO Engram para tu sistema y ejecútalo con '
    + '«instalar --en <carpeta> --apply» (con «instalar --ruta-por-defecto» te dice la carpeta que '
    + 'sugiere). Después usa «Engram: Ubicar instalación existente…» y señala esa carpeta.';
}

module.exports = {
  CODIGO_SIN_MODELO, OPCION_TRASLADAR, OPCION_SIN_TRASLADAR, argumentosInstalar, leerHallazgo, textosTraslado,
  elementosDelSelector, llevaEspacios, textosConfirmacion, juzgarInstalacion, textoSinSemilla,
};
