# Batería de punta a punta de la extensión de VS Code

Maneja la extensión DE VERDAD, dentro de un VS Code real pero aislado: comandos con sus diálogos,
terminal propia de la extensión (pseudoterminal: se lee su salida, la orden de su primera línea y el código), `workbench.extensions.installExtension`, árbol de Estado y
reconexión del núcleo. Complementa a `test/smoke.js` (que usa un stub de `vscode`) y NO está en la CI:
abre una ventana, compila Rust y tarda unos minutos.

## Cómo lanzarla

Desde `extension/vscode`:

```
node test/e2e/lanzador.js --cajon <carpeta que NO exista> [--target-dir <destino de cargo>] [--conservar]
```

- `--cajon`: carpeta desechable (obligatoria; debe estar vacía o no existir). Se borra al acabar salvo con
  `--conservar`; `--cajon <ruta> --limpiar-solo` la borra después.
- `--target-dir`: destino de Cargo propio (por defecto, `e2e-target` junto al cajón). El ejecutable con la
  característica `canal-de-pruebas` no debe pisar el `target/` del repositorio.
- `--solo 1,2,3`: ejecuta solo esos casos (ids: `1`, `2`, `3`, `6b`, `5`, `4+6a`).
- `--informe`: dónde dejar el JSON completo (por defecto `informe-e2e.json` junto al cajón).
- Requisitos: `cargo`, el VS Code instalado (`code.cmd` en el PATH) y `@vscode/vsce` ya instalado en
  `node_modules`. No instala ni descarga nada. Hoy solo Windows (usa `engram.exe`).

Qué hace: compila el ejecutable de pruebas, lo parchea a una versión vecina (N+1), construye DOS VSIX con
`scripts/construir-vsix.js`, extrae la VSIX N como extensión en desarrollo (se prueba lo empaquetado, con su
`motor/engram.exe`), emite y firma con la clave de pruebas una release local (`emitir_manifiesto` +
`engram/examples/firmar_release_pruebas.rs`), sirve el canal en el bucle local y lanza `Code.exe` con
`--extensionDevelopmentPath` y `--extensionTestsPath=ejecutor/index.js`. Resultado: `resultados.json` en el
cajón (copiado a `--informe`), código de salida del lanzador y resumen por consola.

## ADVERTENCIA DE AISLAMIENTO

La máquina de desarrollo tiene una instalación real de Engram en uso. Todo lo que toca la batería vive en el
cajón: VS Code se lanza desde un entorno VACÍO con `USERPROFILE`, `HOME`, `LOCALAPPDATA`, `APPDATA`, `TEMP` y
`TMP` dentro del cajón, PATH solo del sistema y sin `ENGRAM_*`, `MCP_*` ni `CLAUDE_*` heredados. Antes de
instalar nada, el ejecutor comprueba que la carpeta por defecto de la semilla cae dentro del cajón y ABORTA si
no. El lanzador compara al final las fechas de `~/.claude/settings.json` y de la carpeta de la instalación real.

Lo que NO está aislado: las entradas de arranque al iniciar sesión que dejaron versiones anteriores de Engram
son únicas por usuario. El motor solo quita la que apunta a su propia instalación; no añadas casos que
las escriban ni las borren a mano.

## Cómo se contestan los diálogos (sin ganchos en el producto)

El anfitrión da a cada extensión su propio objeto `vscode`. `ejecutor/banco.js` obtiene el de la extensión con
`Module.createRequire(<carpeta de la extensión>/src/extension.js)('vscode')` y sustituye ahí
`window.showInformationMessage|WarningMessage|ErrorMessage|showOpenDialog`, registrando lo mostrado; terminal (se envuelve el `onDidWrite` de su pty),
progreso y canal de salida se envuelven (observan y delegan en lo real). El árbol de Estado se lee envolviendo
`EstadoTreeProvider.prototype.refresh` en la copia de la clase que cargó el anfitrión (se busca en la caché de
`require` sin distinguir mayúsculas: la ruta del anfitrión lleva la unidad en minúscula).

## Casos

`1` activación en perfil limpio · `2` instalar (cancelar, otra carpeta, fallo, éxito) · `3` estado, salud y
remedio `orden` · `6b` actualizar con todo al día (silencio) · `5` actualización interrumpida y recuperación ·
`4+6a` actualizar motor y extensión con un segundo clic en curso. El orden de ejecución está razonado en
`ejecutor/index.js`. Veredictos: OK, HALLAZGO (el producto se aparta de lo esperado; lleva su reproducción),
FALLA, SALTADO.
