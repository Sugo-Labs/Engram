'use strict';
// Parte PURA de la elección de la raíz de instalación (sin `vscode`, sin disco, sin procesos): qué
// raíz usa la sesión cuando el ajuste `sugoEngram.projectRoot` está relleno pero no vale. Vive
// aparte de extension.js (que habla con la ventana y el disco) para poder probarla sin stub.
//
// Causa raíz que cierra (pendiente 3050): `inicializarCore` era ESTRICTO con el ajuste relleno, y
// quien instaló la 4.x desde la extensión lo tiene apuntando a la carpeta 4.x. Tras el relevo la
// 5.0 está bien instalada en otra carpeta, pero la extensión nueva se quedaba en «SUGO Engram no
// instalado» sin probar siquiera la detección de siempre.
//
// Lo que NO está aquí a propósito: qué es una raíz válida y cómo se detecta una. Su dueño es el
// core (`esInstalacionValida`, `detectarInstalacion`); esto solo decide con sus respuestas.

/** Botón del aviso que reescribe el ajuste con la raíz detectada. */
const OPCION_ACTUALIZAR = 'Actualizar ajuste';

/** Botón del aviso que lo deja como está. */
const OPCION_AHORA_NO = 'Ahora no';

/**
 * Decide la raíz de la sesión. Regla:
 *  - ajuste vacío: la detectada, si la hay (el comportamiento de siempre);
 *  - ajuste válido: manda sobre la detección, como hoy;
 *  - ajuste inválido y hay una detectada: se usa la detectada Y se avisa (`avisar`);
 *  - ajuste inválido y no hay ninguna: se queda con el ajuste, que el core rechazará con su
 *    mensaje de siempre (comportamiento actual).
 * Nunca se escribe el ajuste aquí: eso solo lo hace el usuario con el botón del aviso.
 * @param {{configurada: string, configuradaValida: boolean, detectada: ?string}} datos
 *   `configurada`: valor del ajuste (`''` si no está); `configuradaValida`: respuesta del core
 *   sobre ella; `detectada`: raíz que halló la detección, o `null` (solo hace falta calcularla si
 *   el ajuste no vale).
 * @returns {{raiz: ?string, origen: ('configurada'|'detectada'|null), avisar: boolean}}
 */
function decidirRaiz(datos) {
  const configurada = datos.configurada || '';
  const detectada = datos.detectada || null;
  if (configurada && datos.configuradaValida) return { raiz: configurada, origen: 'configurada', avisar: false };
  if (!configurada) {
    return detectada ? { raiz: detectada, origen: 'detectada', avisar: false } : { raiz: null, origen: null, avisar: false };
  }
  if (detectada) return { raiz: detectada, origen: 'detectada', avisar: true };
  return { raiz: configurada, origen: 'configurada', avisar: false };
}

/**
 * Texto del aviso informativo de «el ajuste no vale y se usa la detectada».
 * @param {string} configurada Ruta del ajuste.
 * @param {string} detectada Ruta que se usa.
 * @returns {string}
 */
function textoAviso(configurada, detectada) {
  return 'La carpeta configurada (' + configurada + ') no es una instalación de Engram 5; se usa la detectada en ' + detectada + '.';
}

/**
 * Ámbito en el que escribir el ajuste: el MISMO donde estaba definido, para no crear un valor en
 * otro sitio que lo tape o lo deje a medias. De más a menos específico, como resuelve VS Code.
 * @param {?{workspaceFolderValue: *, workspaceValue: *, globalValue: *}} inspeccion Resultado de
 *   `configuration.inspect('projectRoot')`.
 * @returns {('workspaceFolder'|'workspace'|'global')}
 */
function ambitoDelAjuste(inspeccion) {
  const i = inspeccion || {};
  const definido = (v) => v !== undefined && v !== null && v !== '';
  if (definido(i.workspaceFolderValue)) return 'workspaceFolder';
  if (definido(i.workspaceValue)) return 'workspace';
  return 'global';
}

module.exports = { OPCION_ACTUALIZAR, OPCION_AHORA_NO, decidirRaiz, textoAviso, ambitoDelAjuste };
