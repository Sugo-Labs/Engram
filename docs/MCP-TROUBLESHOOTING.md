# Problemas con el MCP: SUGO Engram

Diagnóstico rápido cuando las herramientas MCP (`recall`, `remember`, `get_adn`, etc.) no responden o se comportan raro. Todos los clientes hablan con el **demonio** (`engram demonio`) por una tubería local (tubería con nombre en Windows, socket Unix en macOS y Linux), en lugar de abrir cada uno la base y los modelos. El proceso que lanza el cliente, `engram mcp`, es un relé fino sin motor propio. Contrato completo en [daemon-ipc.md](daemon-ipc.md); operación del servicio en [DAEMON.md](DAEMON.md).

---

## Síntoma: «Las herramientas MCP no responden o están desactualizadas»

### 1. ¿Está vivo el demonio?

```bash
engram servicio status
```

Si no está registrado o no responde, arráncalo:

```bash
engram servicio start     # o, a mano y sin servicio: engram demonio
```

### 2. Autodiagnóstico de la instalación

```bash
engram verificar
engram doctor
```

`verificar` da un veredicto verde o rojo sobre la coherencia de la instalación. `doctor` inspecciona la versión, el embebedor activo y su modelo, la GPU NVIDIA y el dispositivo que se usaría, y el estado del corpus, sin modificar nada.

### 3. Salud del motor desde dentro de una sesión

Invoca la herramienta MCP `health` desde cualquier cliente conectado: valida la base, el almacén de vectores y el cableado de hooks por cliente (incluye los cuatro hooks de Antigravity: `SessionStart`, `PreInvocation`, `PostToolUse` y `Stop`).

### 4. Registro del demonio

```powershell
# Windows PowerShell
Get-Content data\daemon.log -Tail 50 -Wait
```

```bash
# macOS / Linux
tail -f data/daemon.log
```

---

## Síntoma: «Actualicé el ejecutable y el motor sigue haciendo lo de antes»

**El demonio mantiene en marcha el ejecutable con el que arrancó.** No hay recarga en caliente: una actualización a mano del ejecutable no se refleja hasta reiniciarlo.

```bash
engram servicio restart
```

(`engram actualizar` y `engram instalar` ya lo reinician al terminar.)

---

## Lista de comprobación

- [ ] `engram servicio status`: ¿registrado en el sistema y respondiendo?
- [ ] `engram verificar` y `engram doctor`: ¿entorno coherente?
- [ ] Herramienta `health`: ¿base, vectores y hooks del cliente en orden?
- [ ] `data/daemon.log`: ¿algún error reciente?
- [ ] ¿Cambiaste el ejecutable a mano? Reinicia con `engram servicio restart`.
- [ ] Si nada de esto lo resuelve, reinstala el servicio: `engram servicio uninstall` y luego `engram servicio install`.

---

## Por qué stdio puro, nunca TCP

`engram mcp` habla por entrada y salida estándar con el cliente y por la tubería local con el demonio; **jamás** abre un puerto TCP. Cada cliente lanza su propia instancia, que no escucha nada. Ver [daemon-ipc.md](daemon-ipc.md) para el contrato completo (framing NDJSON, instancia única por enlace al extremo).

---

## Referencias

- [DAEMON.md](DAEMON.md): instalación y operación del servicio por usuario.
- [daemon-ipc.md](daemon-ipc.md): contrato IPC.
- [HOOK-CONFIG-PROTOCOL.md](HOOK-CONFIG-PROTOCOL.md): protocolo de configuración de hooks.
- [MODELS-IDES-MATRIX.md](MODELS-IDES-MATRIX.md): qué carril (PUSH o PULL) usa cada cliente.
