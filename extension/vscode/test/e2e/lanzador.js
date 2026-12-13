'use strict';
// Lanzador de la batería de punta a punta de la extensión de VS Code (ver README.md).
// Prepara el cajón, construye lo que hace falta de verdad (ejecutables de pruebas, VSIX, release
// local firmada), lanza UN VS Code real y aislado con la VSIX extraída como extensión en desarrollo
// y el ejecutor como script de pruebas, recoge el resultado y limpia.
//
// Uso:
//   node test/e2e/lanzador.js --cajon <carpeta nueva> [--target-dir <cargo>] [--code <Code.exe>]
//                             [--informe <fichero.json>] [--conservar] [--solo 1,2,...]
//   node test/e2e/lanzador.js --cajon <carpeta> --limpiar-solo
//
// Salida: 0 si todos los casos ejecutados dan veredicto OK u HALLAZGO documentado y las fechas de los
// ficheros reales protegidos no han cambiado; 1 en cualquier otro caso.
const fs = require('fs');
const path = require('path');
const { spawn } = require('child_process');
const cajonLib = require('./lib/cajon');
const comp = require('./lib/compilar');
const { servirCanal } = require('./lib/canal');
const { RAIZ_REPO } = require('../../scripts/lib/motor');

/** Tope de toda la ejecución de VS Code: el ejecutor lleva sus propios plazos por paso. */
const TOPE_VSCODE_MS = 20 * 60 * 1000;

function argumento(nombre) {
  const i = process.argv.indexOf(nombre);
  return i >= 0 ? process.argv[i + 1] : undefined;
}

/**
 * `Code.exe` del VS Code instalado, hallado como hermano de `bin/code.cmd` en el PATH. Se lanza el
 * ejecutable de la aplicación y no el script `code.cmd`: el script reenvía a una instancia ya
 * abierta (la del usuario) en vez de abrir una aparte.
 * @returns {string}
 */
function localizarCode() {
  for (const d of (process.env.PATH || '').split(path.delimiter)) {
    if (d && fs.existsSync(path.join(d, 'code.cmd'))) {
      const exe = path.join(d, '..', 'Code.exe');
      if (fs.existsSync(exe)) return path.resolve(exe);
    }
  }
  throw new Error('no se encontró Code.exe (usa --code <ruta>)');
}

/** Ajustes del perfil aislado: sin red ni ruido que cambien el resultado de los casos. */
function escribirAjustesDelPerfil(r) {
  const dir = path.join(r.perfil, 'User');
  fs.mkdirSync(dir, { recursive: true });
  fs.writeFileSync(path.join(dir, 'settings.json'), JSON.stringify({
    'update.mode': 'none',
    'extensions.autoUpdate': false,
    'extensions.autoCheckUpdates': false,
    'telemetry.telemetryLevel': 'off',
    'workbench.startupEditor': 'none',
    'workbench.tips.enabled': false,
    'security.workspace.trust.enabled': false,
    'terminal.integrated.showExitAlert': true,
  }, null, 2));
}

/** Lanza VS Code y espera a que salga (o vence el tope). Devuelve su código de salida. */
function lanzarVsCode(codeExe, args, env) {
  return new Promise((resolver) => {
    const hijo = spawn(codeExe, args, { env, stdio: 'ignore', windowsHide: false });
    let vencido = false;
    // Último recurso: se cierra el hijo que lanzamos nosotros (por su manejador, no por nombre ni
    // por PID suelto). El ejecutor tiene plazos por paso y cierra la ventana al acabar.
    const reloj = setTimeout(() => { vencido = true; hijo.kill(); }, TOPE_VSCODE_MS);
    hijo.on('exit', (codigo) => { clearTimeout(reloj); resolver(vencido ? 'tope' : codigo); });
    hijo.on('error', (e) => { clearTimeout(reloj); resolver('error: ' + e.message); });
  });
}

function leerResultados(ruta) {
  try { return JSON.parse(fs.readFileSync(ruta, 'utf8')); } catch { return null; }
}

function imprimirResumen(res) {
  console.log('\n=== Resultado de la batería e2e ===');
  if (!res) { console.log('(no hay fichero de resultados: el ejecutor no llegó a escribir)'); return; }
  for (const c of res.casos) console.log(String(c.id).padEnd(4) + c.veredicto.padEnd(16) + c.titulo);
  for (const c of res.casos) for (const h of c.hallazgos || []) console.log('HALLAZGO [' + h.gravedad + '] ' + c.id + ': ' + h.titulo);
}

async function main() {
  const cajon = argumento('--cajon') && path.resolve(argumento('--cajon'));
  if (!cajon) throw new Error('falta --cajon <carpeta nueva dentro del scratchpad>');
  if (process.argv.includes('--limpiar-solo')) {
    console.log(cajonLib.limpiarCajon(cajon) ? 'cajón borrado' : 'el cajón no se pudo borrar del todo');
    return 0;
  }
  const targetDir = path.resolve(argumento('--target-dir') || path.join(path.dirname(cajon), 'e2e-target'));
  const informe = path.resolve(argumento('--informe') || path.join(path.dirname(cajon), 'informe-e2e.json'));
  const codeExe = argumento('--code') ? path.resolve(argumento('--code')) : localizarCode();
  const protegidas = cajonLib.rutasProtegidas(RAIZ_REPO);
  const fechasAntes = cajonLib.fechasDe(protegidas);

  const r = cajonLib.prepararCajon(cajon);
  let canal = null;
  let codigoVsCode = null;
  try {
    console.log('[e2e] compilando ejecutables de pruebas en ' + targetDir);
    const rust = comp.compilarRust(targetDir);
    // Nombres canónicos y versión: salen del ejecutable y de Rust (scripts/lib/motor.js).
    process.env.CARGO_TARGET_DIR = targetDir;
    const exeN = path.join(r.construccion, 'engram-n.exe');
    const exeN1 = path.join(r.construccion, 'engram-n1.exe');
    fs.copyFileSync(rust.exe, exeN);
    const versionN = comp.versionDelEjecutable(exeN);
    const versionN1 = comp.versionVecina(versionN);
    comp.ejecutableConVersion(exeN, exeN1, versionN, versionN1);

    console.log('[e2e] construyendo las VSIX ' + versionN + ' y ' + versionN1);
    const vsixN = comp.construirVsix(exeN, path.join(r.construccion, 'vsix-n'), targetDir);
    const vsixN1 = comp.construirVsix(exeN1, path.join(r.construccion, 'vsix-n1'), targetDir);
    comp.extraerVsix(vsixN, r.extDev);

    console.log('[e2e] emitiendo y firmando la release local ' + versionN1);
    const nombres = comp.prepararRelease({
      carpeta: r.release, exe: exeN1, vsix: vsixN1, version: versionN1, herramientas: rust,
    });
    // La release de la versión YA instalada: es lo que publica el canal cuando «todo está al día».
    comp.prepararRelease({ carpeta: r.releaseActual, exe: exeN, vsix: vsixN, version: versionN, herramientas: rust });
    const clavePublica = comp.ejecutar(rust.firmar, ['publica']).trim();

    const registroCanal = path.join(r.raiz, 'canal-peticiones.log');
    fs.writeFileSync(registroCanal, '');
    canal = await servirCanal(r.canal, registroCanal);

    escribirAjustesDelPerfil(r);
    const solo = argumento('--solo');
    fs.writeFileSync(r.config, JSON.stringify({
      rutas: r, versionN, versionN1, nombres, registroCanal, canalUrl: canal.url,
      carpetaDefectoEsperadaBajo: r.local, solo: solo ? solo.split(',') : null,
      vsixN1: path.basename(vsixN1),
    }, null, 2));

    const env = cajonLib.entornoAislado(r, {
      ENGRAM_CANAL_PRUEBAS: canal.url,
      ENGRAM_LLAVERO_PRUEBAS: clavePublica,
      E2E_CONFIG: r.config,
    });
    const args = [
      '--user-data-dir=' + r.perfil,
      '--extensions-dir=' + r.extensiones,
      '--extensionDevelopmentPath=' + r.extDev,
      '--extensionTestsPath=' + path.join(__dirname, 'ejecutor', 'index.js'),
      '--disable-workspace-trust', '--disable-telemetry', '--disable-updates',
      '--skip-welcome', '--skip-release-notes', '--disable-crash-reporter',
    ];
    console.log('[e2e] lanzando VS Code aislado (se abrirá una ventana aparte; se cierra sola)');
    codigoVsCode = await lanzarVsCode(codeExe, args, env);
    console.log('[e2e] VS Code terminó con ' + codigoVsCode);
  } finally {
    if (canal) await canal.cerrar();
  }

  const res = leerResultados(r.resultados);
  if (res) {
    res.codigoVsCode = codigoVsCode;
    res.peticionesAlCanal = fs.existsSync(path.join(r.raiz, 'canal-peticiones.log'))
      ? fs.readFileSync(path.join(r.raiz, 'canal-peticiones.log'), 'utf8').split('\n').filter(Boolean) : [];
    res.registroEjecutor = fs.existsSync(r.registro) ? fs.readFileSync(r.registro, 'utf8') : '';
    fs.writeFileSync(informe, JSON.stringify(res, null, 2));
    console.log('[e2e] informe completo en ' + informe);
  }
  imprimirResumen(res);

  // Las fechas de lo real no deben haber cambiado (solo se mira la fecha, nunca el contenido).
  const fechasDespues = cajonLib.fechasDe(protegidas);
  const cambiadas = protegidas.filter((p) => fechasAntes[p] !== fechasDespues[p]);
  console.log('\nFicheros reales protegidos (solo fechas): ' + (cambiadas.length ? 'CAMBIADOS ' + cambiadas.join(', ') : 'sin cambios'));
  for (const p of protegidas) console.log('  ' + p + ' -> ' + (fechasDespues[p] == null ? 'no existe' : new Date(fechasDespues[p]).toISOString()));

  if (!process.argv.includes('--conservar')) {
    console.log('[e2e] limpiando el cajón: ' + (cajonLib.limpiarCajon(cajon) ? 'hecho' : 'QUEDAN RESTOS en ' + cajon));
  }
  const falla = !res || res.casos.some((c) => c.veredicto === 'FALLA') || cambiadas.length || codigoVsCode !== 0;
  return falla ? 1 : 0;
}

main().then((c) => process.exit(c), (e) => { console.error('[e2e] ' + (e.stack || e)); process.exit(1); });
