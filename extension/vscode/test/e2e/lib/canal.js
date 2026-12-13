'use strict';
// Canal de releases LOCAL para la batería: un servidor HTTP del bucle local que sirve los ficheros
// de una carpeta y contesta 404 al resto. Equivale al `comun::canal_local` de las pruebas de proceso
// de Rust (que es código de prueba de Rust y no se puede reutilizar desde JS), con una diferencia
// que importa: lee del DISCO en cada petición. Así la batería «publica» una release copiándola a
// la carpeta del canal y la «retira» borrándola, sin hablar con el servidor.
const http = require('http');
const fs = require('fs');
const path = require('path');

/**
 * Arranca el servidor en un puerto libre del bucle local.
 * @param {string} carpeta Carpeta que se sirve (raíz del canal).
 * @param {string} registro Fichero al que se añade «método ruta -> estado» de cada petición: lo lee
 *        el ejecutor (otro proceso) para decir qué pidió el motor.
 * @returns {Promise<{url: string, cerrar: () => Promise<void>}>}
 */
function servirCanal(carpeta, registro) {
  const servidor = http.createServer((req, res) => {
    const ruta = path.normalize(decodeURIComponent((req.url || '/').split('?')[0]));
    const fichero = path.join(carpeta, ruta);
    // Nada fuera de la carpeta del canal (una ruta con `..`).
    const dentro = fichero.startsWith(carpeta + path.sep);
    let estado = 404;
    let cuerpo = null;
    if (dentro && fs.existsSync(fichero) && fs.statSync(fichero).isFile()) {
      cuerpo = fs.readFileSync(fichero);
      estado = 200;
    }
    fs.appendFileSync(registro, req.method + ' ' + req.url + ' -> ' + estado + '\n');
    res.writeHead(estado, { 'Content-Length': cuerpo ? cuerpo.length : 0, Connection: 'close' });
    res.end(cuerpo || undefined);
  });
  return new Promise((resolver, rechazar) => {
    servidor.once('error', rechazar);
    servidor.listen(0, '127.0.0.1', () => {
      resolver({
        url: 'http://127.0.0.1:' + servidor.address().port,
        cerrar: () => new Promise((ok) => { servidor.closeAllConnections(); servidor.close(() => ok()); }),
      });
    });
  });
}

module.exports = { servirCanal };
