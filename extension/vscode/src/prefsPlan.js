'use strict';
// Parte PURA de la escritura de preferencias desde la extensión (sin `vscode`, sin core): cómo se
// traduce lo que el usuario hace en persona (crear, retocar, borrar) al PLAN que entiende la puerta
// humana del demonio (`admin.preferenciasAplicar`, origen «extension»). Vive aparte de extension.js
// para poder probarla sin stub.
//
// Por qué existe: la extensión llamaba a las herramientas del modelo (`set_preference`,
// `edit_preference`, `delete_preference`). Desde la 5.1.0 esas herramientas piden repaso de todas
// las capas y confirmación, y `edit_preference`/`delete_preference` ya no existen; una acción
// humana no puede pasar por ese embudo ni hacerse pasar por el modelo. La validación (textos,
// duplicados, tope de capa) NO se repite aquí: es del dueño del conjunto en el motor; esto solo
// arma las operaciones y evita mandar un «retocar» que no cambia nada.

/** Origen con el que el demonio anota la revisión. */
const ORIGEN = 'extension';

/** Motivos que quedan en el historial (el usuario no los escribe: es una acción directa). */
const MOTIVO_RETOQUE = 'retoque hecho a mano desde la extensión';
const MOTIVO_BORRADO = 'borrado a mano desde la extensión';

/** Las preferencias nuevas nacen en la base: crear o mover capas no se gestiona desde aquí. */
const CAPA_DE_ALTA = 'base';

/** Parámetros de `admin.preferenciasAplicar` para un plan (sin `revision`: se aplica sobre la vigente). */
function paramsDe(plan) {
  return { origen: ORIGEN, plan };
}

/** Plan de crear una preferencia en la base. */
function planCrear(trigger, lesson) {
  return paramsDe([{ op: 'crear', capa: CAPA_DE_ALTA, trigger, lesson }]);
}

/**
 * Plan de retocar la preferencia `id` con el texto nuevo, mandando SOLO lo que cambia respecto de
 * `prefs` (la lista vigente que ve el usuario). `null` si no hay nada que cambiar o si la
 * preferencia ya no está: quien llama no escribe en ese caso.
 */
function planRetocar(prefs, id, trigger, lesson) {
  const actual = (prefs || []).find((p) => p && p.id === id);
  if (!actual) return null;
  const op = { op: 'retocar', id, motivo: MOTIVO_RETOQUE };
  if (typeof trigger === 'string' && trigger !== actual.trigger) op.trigger = trigger;
  if (typeof lesson === 'string' && lesson !== actual.lesson) op.lesson = lesson;
  if (op.trigger === undefined && op.lesson === undefined) return null;
  return paramsDe([op]);
}

/** Plan de borrar (retirar) la preferencia `id`. Queda en el historial y se puede restaurar. */
function planBorrar(id) {
  return paramsDe([{ op: 'retirar', id, motivo: MOTIVO_BORRADO }]);
}

/** Nombre de la capa de una preferencia tal como la manda el snapshot (`base` si no trae). */
function capaDe(pref) {
  return pref && typeof pref.capa === 'string' && pref.capa ? pref.capa : 'base';
}

module.exports = { ORIGEN, planCrear, planRetocar, planBorrar, capaDe };
