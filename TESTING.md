# Probar SUGO Engram

Guía para comprobar que Engram está conectado y funciona, y para depurar un hook o el servidor MCP cuando algo falla. Las pruebas del código (`cargo test`) están en [docs/TESTING.md](docs/TESTING.md).

---

## Inicio rápido: ¿estoy conectado?

**En el chat de tu cliente (Claude Code, Cursor, Gemini CLI, VS Code, Antigravity...):**

> «¿Puedes probar que estás conectado a SUGO Engram?»

El modelo invoca directamente las herramientas MCP disponibles, sin script intermedio:

- `stats()`: estado de la base.
- `recall(query)`: búsqueda semántica.
- `remember(trigger, lesson)`: captura de aprendizajes.
- `mark_useful(id)`: evaluación de memorias.
- `list_memories()`: exploración.
- `health()`: valida la base, el almacén de vectores y el cableado de hooks por cliente.

**Resultado:**

- Verde: las herramientas devuelven datos, así que estás conectado.
- Rojo: las herramientas fallan, así que hay un problema de conexión MCP (ver [docs/MCP-TROUBLESHOOTING.md](docs/MCP-TROUBLESHOOTING.md)).

Esto funciona igual en cualquier cliente.

---

## Desde la terminal

```bash
engram verificar        # autodiagnóstico de coherencia de la instalación (veredicto verde o rojo)
engram doctor           # versión, embebedor y modelo, GPU NVIDIA, dispositivo y estado del corpus
engram servicio status  # ¿está el demonio registrado y respondiendo?
engram almacen estado   # esquema, tamaños, memorias, vectores y demonio (solo lectura)
engram buscar "algo que sepas que guardaste"   # recall desde la terminal
```

`verificar` sale con 0 en verde (o solo avisos), 1 si hay un fallo duro, 2 si los argumentos son erróneos y 3 si la base no existe.

### Calidad del recall

```bash
engram evaluar          # banco de calidad del recall (--help para modos, intervalos de confianza y reranker)
engram metamorficas     # propiedades invariantes del recall, sobre una copia de la base
```

---

## Depurar un hook

Cada hook es la orden `engram hook <nombre>`: lee JSON por la entrada estándar y escribe JSON por la salida estándar. Se puede lanzar a mano con una entrada de ejemplo:

```bash
echo '{"hook_event_name":"UserPromptSubmit","prompt":"hola"}' | engram hook user-prompt
echo $?
```

- Un hook jamás rompe al cliente: ante un fallo interno calla (o avisa por la salida de errores) y sale con 0. El único código distinto de 0 es el de un nombre de hook desconocido (sale con 1 y lista los disponibles).
- Si el demonio no responde, el hook calla con un aviso por la salida de errores. Comprueba `engram servicio status` y `data/daemon.log`.
- `ENGRAM_DAEMON=0` apaga todo el circuito (los hooks no contactan con el demonio).

### Qué significa cada salida

| Salida del hook | Significado |
|-----------------|-------------|
| Texto o JSON con contexto (ADN, preferencias, Sparks) | El arranque o el bloque de turno se inyectó correctamente |
| `{}` en el turno 2 o posterior | Correcto: el arranque se inyecta una sola vez por sesión |
| `{"decision":"block","reason":"[SUGO Engram - cierre de turno]..."}` en `stop` | Correcto: hay materia que evaluar (`mark_useful` y `remember`) |
| `{}` en `stop` con `"stop_hook_active":true` | Correcto: es la continuación forzada, cierre libre (anti-bucle) |

### Qué sale mal

| Síntoma | Causa probable | Qué hacer |
|---------|----------------|-----------|
| Código de salida 1 | Nombre de hook desconocido | `engram hook` sin nombre lista los disponibles |
| Salida vacía cuando debería inyectar | El demonio no responde, o es un turno posterior al primero | `engram servicio status` y `data/daemon.log` |
| Aviso por la salida de errores | Informativo, no es un error | Ignorarlo, salvo que acompañe a un fallo |
| Timeout del cliente | El hook o el demonio tardan más que el plazo del cliente | `engram doctor` y el registro del demonio |

---

## Depurar el servidor MCP

`engram mcp` habla JSON-RPC por entrada y salida estándar y reenvía al demonio. Para probarlo de punta a punta sin un cliente real:

```bash
cargo test --release -p engram --test paridad_mcp
```

Esa prueba arranca el servidor MCP contra un demonio de pruebas, ejecuta el protocolo (`initialize`, herramientas, cancelación, caída y vuelta del demonio) y falla si algo no coincide con lo esperado. Úsala solo si sospechas del servidor; para el día a día basta con la prueba en el chat.

---

## Ejemplos en el chat

**Verificar la conexión.** Tú: «¿Estás conectado a SUGO Engram?». El asistente invoca `stats()` y responde con el número de memorias y la última actualización.

**Buscar una memoria.** Tú: «¿Tienes algo sobre el patrón adaptador?». El asistente invoca `recall(query="adapter pattern")` y resume lo que encuentra.

**Guardar un aprendizaje.** Tú: «Recuerda que MCP es el protocolo agnóstico entre IDEs». El asistente invoca `remember(trigger=..., lesson=..., evidence=...)` y devuelve el id de la memoria nueva.

---

## Arquitectura de la prueba

```text
Tú (en el chat) ── «¿conectado?» ──> Cliente (modelo + herramientas MCP)
                                        │  JSON-RPC (MCP, entrada y salida estándar)
                                        ▼
                                 engram mcp  (relé fino, sin motor propio)
                                        │  tubería local
                                        ▼
                                 Demonio (engram demonio): recall, base SQLite, modelos
```

Los hooks no aparecen en esta cadena: son otro camino de entrada al mismo demonio (`engram hook <nombre>`), que inyecta contexto en el cliente. Qué hook usa cada cliente: [ADAPTERS.md](ADAPTERS.md) y [docs/MODELS-IDES-MATRIX.md](docs/MODELS-IDES-MATRIX.md).

---

## Depuración rápida

| Síntoma | Causa | Qué hacer |
|---------|-------|-----------|
| Herramienta MCP no disponible | El servidor MCP no está registrado en el cliente | Revisa la configuración MCP del cliente (`engram instalar --detectar`, y `~/.claude/settings.json` o el `.mcp.json` del workspace) |
| `stats()` devuelve error | El demonio o la base no arrancan | `engram servicio status`, `engram verificar`, `data/daemon.log` |
| Un hook concreto no inyecta | Problema de cableado o del demonio | `engram verificar`, la herramienta `health` y la prueba a mano de arriba |
