# Refresco del grafo PMI

El grafo de co-ocurrencia (PMI) se refresca **solo**: el demonio lo recalcula al apagarse, junto con la poda del co-recall, el retejido de las aristas semánticas, la purga de sesiones y el barrido de handoffs caducados. No necesitas configurar ningún cron.

Los pasos se ejecutan en ese orden a propósito: la poda va antes del refresco para que el PMI se recalcule ya sin las marcas provisionales, y las aristas semánticas van después para que la tabla llegue fresca a la siguiente sesión.

---

## Refresco manual

Si quieres refrescar el grafo sin esperar a que se apague el demonio:

```bash
engram almacen grafo pmi --dry-run   # simula: enseña lo que haría sin escribir
engram almacen grafo pmi             # refresca el PMI
engram almacen grafo semantico       # reteje solo las aristas semánticas
engram almacen grafo                 # las dos partes
```

Opciones útiles: `--silencio` (sin salida de progreso), `--json`, `--umbral <N>` y `--max-por-nodo <N>` (aristas semánticas) y `--db <ruta>` (otra base). `engram almacen grafo --help` las lista todas.

---

## Opcional: refresco periódico externo

Solo hace falta si dejas el demonio vivo durante semanas sin apagarlo nunca y quieres que el grafo no envejezca.

### Windows (Programador de tareas)

1. Abre el Programador de tareas y elige *Crear tarea básica*.
2. Nombre: «SUGO Engram refresco del grafo». Desencadenador: semanal (por ejemplo, domingo a las 00:00).
3. Acción: *Iniciar un programa*.
   - Programa o script: la ruta completa a `bin\engram.exe` de tu instalación.
   - Argumentos: `almacen grafo pmi --silencio`.
4. Acepta.

Prueba a mano:

```powershell
& "<carpeta>\bin\engram.exe" almacen grafo pmi --dry-run
& "<carpeta>\bin\engram.exe" almacen grafo pmi
```

### Linux y macOS (crontab)

```bash
crontab -e

# Domingo a las 00:00:
0 0 * * 0 <carpeta>/bin/engram almacen grafo pmi --silencio >> /tmp/engram-pmi.log 2>&1
```

---

## Verificación

Tras un refresco, el grafo de co-ocurrencia y la tasa de utilidad por canal se ven con:

```bash
engram canario --grafo
```

Necesita el registro del hook (`ENGRAM_HOOK_LOG`, o `--log <ruta>`) con turnos acumulados: si no ves datos, el hook aún no ha registrado turnos suficientes.
