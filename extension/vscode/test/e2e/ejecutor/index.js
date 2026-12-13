'use strict';
// Punto de entrada que VS Code carga con --extensionTestsPath: exporta `run()` y corre dentro del
// anfitrión de extensiones con el `vscode` real. Orquesta los casos de la batería sobre la extensión
// EMPAQUETADA (la VSIX extraída), con diálogos contestados por guion y terminales, árbol de estado y
// disco REALES. Cada caso es un módulo de `casos/`; aquí solo se decide el orden, el aislamiento y
// qué hacer cuando un caso falla (seguir con los demás, marcando SALTADO lo que dependía de él).
const fs = require('fs');
const path = require('path');
const { pathToFileURL } = require('url');
const { crearBanco } = require('./banco');
const { Resultados } = require('./resultados');

/**
 * Orden de ejecución. NO es el orden de la numeración del encargo, y no es casualidad:
 *  - 6b (al día) va antes de publicar la release nueva;
 *  - 5 (actualización interrumpida) va antes de 4: tras instalar la VSIX nueva la extensión queda con
 *    «recarga pendiente» y ya no atiende ni «Recuperar» (se documenta en 4);
 *  - 4 (actualizar, con la reentrada 6a dentro) va el último de los que cambian la instalación.
 */
const CASOS = [
  { id: '1', titulo: 'Activación en perfil limpio', modulo: './casos/c1-activacion', exige: [] },
  { id: '2', titulo: 'Instalar: cancelar, otra carpeta, fallo y éxito', modulo: './casos/c2-instalar', exige: ['1'] },
  { id: '3', titulo: 'Estado, salud y remedio «orden»', modulo: './casos/c3-salud', exige: ['2'] },
  { id: '6b', titulo: 'Actualizar con todo al día (silencio)', modulo: './casos/c6b-al-dia', exige: ['2'] },
  { id: '5', titulo: 'Actualización interrumpida y recuperación', modulo: './casos/c5-interrumpida', exige: ['2'] },
  { id: '4+6a', titulo: 'Actualizar motor y extensión; segundo clic en curso', modulo: './casos/c4-actualizar', exige: ['2'] },
];

/** ¿La carpeta por defecto que devuelve la semilla cae dentro del cajón? Si no, se aborta TODO. */
async function comprobarAislamiento(banco, cfg) {
  const nucleo = await import(pathToFileURL(path.join(cfg.rutas.extDev, 'dist-core', 'index.js')).href);
  const semilla = nucleo.rutaSemilla(cfg.rutas.extDev);
  const carpeta = await nucleo.carpetaPorDefecto(semilla);
  banco.log('carpeta por defecto de la semilla: ' + carpeta);
  const dentro = carpeta && path.resolve(carpeta).toLowerCase().startsWith(path.resolve(cfg.rutas.raiz).toLowerCase() + path.sep);
  return { carpeta, dentro };
}

async function run() {
  const cfg = JSON.parse(fs.readFileSync(process.env.E2E_CONFIG, 'utf8'));
  const resultados = new Resultados(cfg.rutas.resultados);
  const banco = await crearBanco(cfg);
  banco.log('ejecutor listo; objeto vscode de la extensión distinto del del probador: ' + !banco.mismoObjetoQueElProbador);
  const estado = { aislamientoOk: null, hogar: cfg.rutas.hogar };
  const veredictos = new Map();

  for (const def of CASOS) {
    if (cfg.solo && !cfg.solo.includes(def.id)) continue;
    const caso = resultados.caso(def.id, def.titulo);
    const faltan = def.exige.filter((id) => veredictos.get(id) !== 'OK' && veredictos.get(id) !== 'HALLAZGO');
    if (faltan.length && !(cfg.solo)) {
      caso.nota('saltado: depende de los casos ' + faltan.join(', ') + ' (sin veredicto válido)');
      resultados.cerrar(caso, 'SALTADO');
      veredictos.set(def.id, 'SALTADO');
      continue;
    }
    // Antes del PRIMER caso que instala se comprueba el aislamiento; si no se cumple, nada más corre.
    if (def.id === '2') {
      const a = await comprobarAislamiento(banco, cfg);
      estado.aislamientoOk = a.dentro;
      caso.nota('carpeta por defecto de la semilla: ' + a.carpeta + ' (dentro del cajón: ' + a.dentro + ')');
      if (!a.dentro) {
        resultados.cerrar(caso, null, new Error('ABORTADO: la carpeta por defecto cae FUERA del cajón (' + a.carpeta + '); no se instala nada'));
        veredictos.set(def.id, 'FALLA');
        break;
      }
    }
    banco.log('=== CASO ' + def.id + ': ' + def.titulo);
    banco.vaciarGuion();
    try {
      await require(def.modulo)({ banco, caso, cfg, estado });
      resultados.cerrar(caso);
    } catch (e) {
      banco.log('CASO ' + def.id + ' FALLA: ' + (e.stack || e));
      resultados.cerrar(caso, null, e);
    }
    // Cola del canal de salida de la extensión: lo que ella misma contó mientras corría el caso.
    caso.salidaExtension = (banco.canales.get('SUGO Engram') || []).slice(-60);
    resultados.guardar();
    veredictos.set(def.id, caso.veredicto);
  }

  // Cierre: el demonio de la instalación del cajón (si lo hay) se para por la vía de la extensión.
  try { await banco.ejecutar('sugoEngram.daemonStop'); } catch (e) { banco.log('daemonStop final: ' + e.message); }
  await banco.pausa(1500);
  banco.log('ejecutor terminado');
}

module.exports = { run };
