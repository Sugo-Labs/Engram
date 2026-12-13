'use strict';
// Registro de resultados de la batería: dueño único del formato del fichero que lee el lanzador.
// Se reescribe ENTERO tras cada paso (escritura a temporal y renombrado): si el anfitrión se cuelga
// o muere a mitad de un caso, el lanzador aún lee todo lo anterior.
//
// Veredictos: OK (ocurrió lo esperado), HALLAZGO (se ejecutó pero el producto se aparta de lo
// esperado: lleva su reproducción), FALLA (el caso no pudo ejecutarse o una aserción de la propia
// batería saltó), SALTADO (no se intentó: falta una precondición de un caso anterior) y
// NO_AUTOMATIZADO (no hay forma de hacerlo desde dentro; se dice por qué).
const fs = require('fs');

class Resultados {
  /** @param {string} ruta Fichero de resultados. */
  constructor(ruta) {
    this.ruta = ruta;
    this.casos = [];
    this.inicio = new Date().toISOString();
  }

  /** Abre un caso y lo devuelve (ya registrado). */
  caso(id, titulo) {
    const c = {
      id, titulo, veredicto: 'FALLA', pasos: [], hallazgos: [], notas: [], error: null,
      paso(p) { this.pasos.push({ t: new Date().toISOString(), ...p }); },
      nota(texto) { this.notas.push(texto); },
      hallazgo(h) { this.hallazgos.push(h); },
    };
    this.casos.push(c);
    this.guardar();
    return c;
  }

  /** Cierra un caso con veredicto calculado: HALLAZGO si dejó alguno y no hubo error, si no el dado. */
  cerrar(c, veredicto, error) {
    c.veredicto = error ? 'FALLA' : (veredicto || (c.hallazgos.length ? 'HALLAZGO' : 'OK'));
    c.error = error ? String(error.stack || error) : null;
    this.guardar();
  }

  guardar() {
    const tmp = this.ruta + '.tmp';
    fs.writeFileSync(tmp, JSON.stringify({ inicio: this.inicio, casos: this.casos }, null, 2));
    fs.renameSync(tmp, this.ruta);
  }
}

module.exports = { Resultados };
