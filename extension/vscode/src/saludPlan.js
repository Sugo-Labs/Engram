'use strict';
// Parte PURA de lo que la extensión hace con el informe de salud del motor (`health`): buscar una
// comprobación y decir qué contar al usuario. No decide qué está sano (eso es de Rust, que fija el
// `status` y el `detail` de cada comprobación); solo lee lo que dice.

/** Id de la comprobación de salud que dice si el modelo de embeddings está en disco (`salud/instalacion.rs`). */
const ID_MODELO = 'modelo';

/**
 * Busca una comprobación del informe por su id.
 * @param {?{checks?: Array<{id: string}>}} health Informe tal cual lo devuelve la herramienta `health`.
 * @param {string} id Id de la comprobación.
 * @returns {?Object} La comprobación, o `null` si no está (o el informe no se pudo leer).
 */
function buscarCheck(health, id) {
  const checks = health && Array.isArray(health.checks) ? health.checks : [];
  return checks.find((c) => c && c.id === id) || null;
}

/**
 * ¿El informe dice que falta el modelo de embeddings? Cualquier estado distinto de `ok` en esa
 * comprobación cuenta: un modelo ausente sale como aviso, y no se adivina lo que no se sabe (sin la
 * comprobación en el informe, no se afirma que falte).
 * @param {?Object} health Informe de `health`.
 * @returns {boolean}
 */
function modeloFalta(health) {
  const c = buscarCheck(health, ID_MODELO);
  return !!c && c.status !== 'ok';
}

/**
 * Texto para enseñar cuando una comprobación sigue sin estar bien tras lanzar su remedio.
 * @param {?Object} check Comprobación ya re-medida, o `null` si ya no aparece.
 * @param {string} etiquetaRemedio Rótulo del remedio que se lanzó.
 * @returns {?{nivel: 'aviso'|'error', mensaje: string}} `null` si está bien (o no consta): no hay nada que decir.
 */
function textoRemedioSinEfecto(check, etiquetaRemedio) {
  if (!check || check.status === 'ok') return null;
  const nivel = check.status === 'fail' ? 'error' : 'aviso';
  const que = check.label || check.id;
  return {
    nivel,
    mensaje: 'Se ejecutó «' + etiquetaRemedio + '», pero «' + que + '» sigue sin estar bien'
      + (check.detail ? ': ' + check.detail : '.'),
  };
}

module.exports = { ID_MODELO, buscarCheck, modeloFalta, textoRemedioSinEfecto };
