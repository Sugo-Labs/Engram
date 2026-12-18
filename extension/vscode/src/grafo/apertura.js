'use strict';

/**
 * Dueño ÚNICO de «¿se abre sola la pestaña del mapa ahora?». Máquina de estados pura: sin `vscode`
 * y con el tiempo como parámetro, para probarla sin reloj ni ventana.
 *
 * Regla (spec del mapa, apartado 10): se abre sola la PRIMERA vez, por ventana, que el contenedor
 * de Engram pasa de oculto a visible, si el ajuste lo permite. Si al arrancar ya estaba a la vista,
 * no.
 *
 * POR QUÉ SE DEDUCE Y NO SE ESCUCHA: VS Code no da un evento del contenedor, solo la visibilidad de
 * cada una de sus tres vistas. La señal es «alguna pasa a visible estando todas ocultas».
 *
 * POR QUÉ LA VENTANA DE GRACIA: al registrar una vista que ya estaba a la vista, VS Code lanza el
 * aviso de «visible» justo DESPUÉS del registro. Indistinguible de un usuario que acaba de pulsar el
 * icono, salvo por el tiempo: todo «visible» que llegue dentro de la gracia tras el registro cuenta
 * como «ya estaba» y no abre. Uno posterior, con todas ocultas, es el usuario.
 */

/** Gracia (ms) tras el registro durante la que un «visible» se toma por «ya estaba a la vista». */
const GRACIA_MS = 2000;

class Apertura {
  /**
   * @param {number} [graciaMs=GRACIA_MS] Ventana de gracia tras el registro.
   */
  constructor(graciaMs = GRACIA_MS) {
    this._gracia = graciaMs;
    this._registradaEn = null;
    this._visibles = new Set();
    this._yaAbrio = false;
  }

  /**
   * Hecho: las vistas del contenedor quedaron registradas. Se llama una vez por ventana, al
   * activar la extensión; si se llamase varias veces, cuenta la última.
   * @param {number} t Instante (ms).
   */
  registrada(t) {
    this._registradaEn = t;
  }

  /**
   * Hecho: una vista cambió de visibilidad.
   *
   * @param {string} vista Identificador de la vista (una de las tres del contenedor).
   * @param {boolean} visible Nueva visibilidad.
   * @param {number} t Instante (ms).
   * @param {boolean} ajuste Valor VIGENTE de `sugoEngram.grafo.abrirAlEntrar` en este momento. Si
   *        está desactivado no abre y TAMPOCO consume la única oportunidad: quien lo active después
   *        la conserva.
   * @returns {boolean} true si hay que abrir la pestaña ahora.
   */
  visibilidad(vista, visible, t, ajuste) {
    if (!visible) {
      this._visibles.delete(vista);
      return false;
    }
    const yaHabiaVisibles = this._visibles.size > 0;
    this._visibles.add(vista);
    // Otra vista ya estaba a la vista: el contenedor no acaba de aparecer, solo se mueve dentro.
    if (yaHabiaVisibles) return false;
    // Antes del registro, o dentro de la gracia: el contenedor ya estaba a la vista al arrancar.
    if (this._registradaEn === null || t - this._registradaEn <= this._gracia) return false;
    if (this._yaAbrio || ajuste !== true) return false;
    this._yaAbrio = true;
    return true;
  }
}

module.exports = { Apertura, GRACIA_MS };
