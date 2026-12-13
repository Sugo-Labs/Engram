'use strict';
// Lector mínimo de zip (solo directorio central, métodos «almacenado» y «deflate») para la
// verificación previa a publicar: una VSIX es un zip y Node no trae lector propio. Existe aquí y no
// como dependencia porque solo hace falta listar y leer, y porque la verificación no debe fiarse
// del mismo empaquetador que se verifica. Sin zip64: una VSIX con este motor está muy por debajo de
// 4 GiB y un fichero así de grande se rechaza con un error claro, no se lee mal.
const zlib = require('zlib');

const SIG_EOCD = 0x06054b50;
const SIG_CENTRAL = 0x02014b50;
const SIG_LOCAL = 0x04034b50;

/**
 * Lista las entradas de un zip.
 * @param {Buffer} buf Contenido completo del zip.
 * @returns {Array<{nombre:string, metodo:number, tamComprimido:number, tamReal:number, desplazamiento:number}>}
 * @throws {Error} Si no es un zip legible o usa zip64.
 */
function listar(buf) {
  // El EOCD cierra el fichero; puede llevar un comentario de hasta 64 KiB, de ahí la ventana.
  let eocd = -1;
  for (let i = buf.length - 22; i >= Math.max(0, buf.length - 22 - 0xffff); i--) {
    if (buf.readUInt32LE(i) === SIG_EOCD) { eocd = i; break; }
  }
  if (eocd < 0) throw new Error('no es un zip: falta el directorio central');
  const total = buf.readUInt16LE(eocd + 10);
  let pos = buf.readUInt32LE(eocd + 16);
  if (total === 0xffff || pos === 0xffffffff) throw new Error('zip64 no soportado');
  const entradas = [];
  for (let n = 0; n < total; n++) {
    if (pos + 46 > buf.length || buf.readUInt32LE(pos) !== SIG_CENTRAL) {
      throw new Error('directorio central corrupto');
    }
    const nlen = buf.readUInt16LE(pos + 28);
    const elen = buf.readUInt16LE(pos + 30);
    const clen = buf.readUInt16LE(pos + 32);
    entradas.push({
      metodo: buf.readUInt16LE(pos + 10),
      tamComprimido: buf.readUInt32LE(pos + 20),
      tamReal: buf.readUInt32LE(pos + 24),
      desplazamiento: buf.readUInt32LE(pos + 42),
      nombre: buf.toString('utf8', pos + 46, pos + 46 + nlen),
    });
    pos += 46 + nlen + elen + clen;
  }
  return entradas;
}

/**
 * Descomprime una entrada.
 * @param {Buffer} buf Contenido completo del zip.
 * @param {{metodo:number, tamComprimido:number, tamReal:number, desplazamiento:number, nombre:string}} e Entrada de {@link listar}.
 * @returns {Buffer} Datos de la entrada.
 * @throws {Error} Método desconocido o tamaño que no cuadra con el declarado.
 */
function leer(buf, e) {
  const o = e.desplazamiento;
  if (buf.readUInt32LE(o) !== SIG_LOCAL) throw new Error('cabecera local corrupta: ' + e.nombre);
  const ini = o + 30 + buf.readUInt16LE(o + 26) + buf.readUInt16LE(o + 28);
  const crudo = buf.subarray(ini, ini + e.tamComprimido);
  let datos;
  if (e.metodo === 0) datos = crudo;
  else if (e.metodo === 8) datos = zlib.inflateRawSync(crudo);
  else throw new Error('método de compresión ' + e.metodo + ' no soportado: ' + e.nombre);
  if (datos.length !== e.tamReal) throw new Error('tamaño distinto del declarado: ' + e.nombre);
  return datos;
}

module.exports = { listar, leer };
