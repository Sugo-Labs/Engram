# El demonio de SUGO Engram

Guía práctica para operar el demonio de SUGO Engram en Windows, macOS y Linux. Es el proceso `engram demonio`, del mismo ejecutable único (`bin/engram`) que usas para todo lo demás.

> El demonio es el único dueño de la base SQLite y de los modelos (embebedor y reranker). Los clientes (servidor MCP de cada IDE, hooks, órdenes de consola) hablan con él por una tubería local. Contrato completo en [daemon-ipc.md](daemon-ipc.md).

---

## 1. Las órdenes

```bash
engram servicio start       # arranca el demonio ya
engram servicio stop        # lo detiene (limpio si se puede)
engram servicio restart     # stop + start
engram servicio status      # ¿demonio respondiendo? (--json para máquinas)
```

Funcionan igual en los tres sistemas, por la tubería local, y son **por usuario**: nada de administrador ni root, porque la base y el corpus son datos tuyos.

Para arrancar el demonio **a mano** en primer plano (por ejemplo para depurar): `engram demonio`. No escribe nada por la salida estándar y deja su registro en `data/daemon.log` y en la salida de errores.

---

## 2. No arranca al iniciar sesión

Engram arranca solo: **lo arranca cualquier cliente MCP o gancho al usarlo, y la extensión al abrir VS Code**. No registra nada en el arranque del sistema, así que un día sin usarlo no hay ningún proceso en marcha. La primera llamada tras encender el equipo tarda uno o dos segundos más.

Una consecuencia: **un nodo de la Colmena solo contesta a sus compañeros mientras el demonio está en marcha**.

**Si vienes de una versión anterior**, que sí registraba un arranque automático (clave `Run` de Windows, unidad `engram.service` de systemd o agente `es.sugo.engram` de launchd), Engram lo quita solo al instalar o actualizar, y te lo dice. Solo quita el de su propia instalación: el de otra carpeta no lo toca. En Linux y macOS, como el sistema supervisaba el demonio, quitarlo lo para y el instalador lo vuelve a lanzar.

### Un servidor siempre encendido

Si una máquina tiene que contestar sin que nadie abra un cliente (un nodo de la Colmena en un servidor), crea un servicio propio que ejecute `engram demonio`, con dos condiciones:

- **Otro nombre** que `engram.service` y `es.sugo.engram`: con esos, la siguiente actualización lo quitaría.
- **Sin relanzarlo tras una salida limpia** (`Restart=on-failure` en systemd; `KeepAlive` con `SuccessfulExit` a `false` en launchd), para que `engram servicio stop` y las actualizaciones puedan pararlo.

Por ejemplo, en `~/.config/systemd/user/engram-servidor.service` (con tu ruta):

```ini
[Service]
ExecStart=%h/.local/share/engram/bin/engram demonio
Environment=ENGRAM_WARMUP=1
Restart=on-failure
RestartPreventExitStatus=3

[Install]
WantedBy=default.target
```

```bash
systemctl --user enable --now engram-servidor
loginctl enable-linger $USER    # para que siga en marcha sin sesión abierta
```

Tras actualizar, el demonio en marcha lo ha lanzado el actualizador, no tu servicio. Devuélveselo parando el que hay y arrancando el tuyo: `engram servicio stop` y `systemctl --user restart engram-servidor`.

---

## 3. Cómo arranca y qué pasa si se cae

1. Un cliente (servidor MCP, hook, orden de consola) intenta conectar con la tubería local.
2. Si no hay demonio, lo **levanta** él mismo (lanza `<raíz>/bin/engram demonio` desligado, sin ventana) y reintenta durante unos 3 s.
3. Si aún no responde, no hay modo directo: el servidor MCP sigue vivo y contesta con un error claro (reintentará en la siguiente petición) y el hook calla con un aviso por la salida de errores. La memoria sigue intacta en la base: vuelve en cuanto el demonio responde.

En la práctica: si el demonio se ha caído o lo has parado, la siguiente llamada de cualquier cliente lo revive.

**Sesiones abiertas tras una actualización.** El proceso MCP de cada sesión de IDE sobrevive al reinicio del demonio y reconecta solo. Como el IDE conserva la lista de herramientas que leyó al abrir, tras cada caída no voluntaria de la conexión el servidor MCP avisa al IDE (`notifications/tools/list_changed`, una vez por caída) para que la relea cuando vuelva a haber demonio.

No hay recarga en caliente: para que el demonio use un ejecutable nuevo hay que reiniciarlo. `engram actualizar` y `engram instalar` lo hacen por ti si había uno en marcha; si cambias el ejecutable a mano, `engram servicio restart`.

---

## 4. Seguridad local

- **Canal**: tubería con nombre (Windows) o socket de dominio Unix con permisos `0600` (macOS y Linux). **Nunca TCP**, ni siquiera en el bucle local (el panel REST es una pieza aparte y opcional).
- **Saludo mutuo por reto-respuesta (HMAC-SHA256): el token no viaja nunca.** Al arrancar, el demonio escribe 32 bytes aleatorios en `data/daemon.token` (solo legible por su dueño, junto a la base) y los regenera en cada arranque. El servidor saluda primero con un nonce fresco, el cliente responde con una prueba HMAC y **verifica la prueba del servidor antes de enviar nada sensible**. Así, un impostor que ocupe la tubería ni roba el token ni cosecha llamadas. Quien puede leer el token ya puede leer la base: no hay secretos nuevos que gestionar.
- **Aislamiento**: el nombre de la tubería se deriva de `(usuario, ruta de la base)`; dos corpus distintos son dos demonios que no se pisan. En macOS y Linux la carpeta del socket (dónde va, en [daemon-ipc.md](daemon-ipc.md)) tiene que ser **tuya y estar cerrada a los demás**, y se **rechaza si es un enlace simbólico**.
- **Carpeta privada**: en la carpeta de Engram solo entráis tú y los administradores del equipo. Al instalar, al actualizar y al arrancar el demonio se cierra si estaba abierta a otras cuentas; si es de otra cuenta, o lo es algo de lo que hay en `bin/`, `data/`, `skills/` o `recursos/`, Engram no la usa y te da la orden para ponerlo a tu nombre. Si no se deja cerrar, sigue y te lo dice al empezar cada sesión. `engram verificar` lo enseña como fallo. En un clon de desarrollo solo se cierran `data/` y el `.env`. Un disco que no guarda permisos (exFAT, FAT32) no se puede proteger: se avisa y se sigue.
- **REST local con sesión**: si activas el panel (`ENGRAM_HTTP=1`), el REST escucha solo en `127.0.0.1` y toda petición que no sea un fichero estático del panel exige una sesión. El token del demonio **no abre el REST**: `engram panel` pide por la tubería un vale de un solo uso (2 minutos), lo pone en el fragmento de la dirección que abre y la página lo canjea por la sesión. Un vale canjeado dos veces revoca la sesión que abrió y queda apuntado en el registro. La sesión caduca tras 35 minutos sin uso, a las 12 horas como mucho, al bloquear el panel y al reiniciar el demonio.
- **Páginas del panel cerradas**: se sirven con una política de contenido que solo deja cargar lo del propio panel (nada en línea ni de fuera), no mandan `Referer`, no guardan relación con la ventana que las abre y solo se pueden enmarcar desde el propio panel y desde VS Code.
- **Mismo usuario**: en Linux y en macOS, el demonio rechaza abrir el panel a otro usuario de la máquina, y también a quien no puede comprobar; las dos cosas quedan en el registro. Solo hay una excepción, en WSL: si el núcleo no enseña la conexión, como puede pasar con la red en modo espejo, se admite y se apunta. Si te rechaza siendo tú, `ENGRAM_PANEL_SIN_COMPROBAR_DUENO=1` abre el panel también cuando no se puede comprobar de quién es el navegador; a otro usuario se le rechaza igual. En Windows no la hay: protegen el vale y la sesión.
- **Bibliotecas y programas de Windows**: Engram los toma siempre de la carpeta del sistema; uno con el mismo nombre puesto junto a `engram.exe` no se carga ni se ejecuta.
- **Modelo de amenazas**: protege de otras cuentas sin permisos de administrador, de las webs que visitas y de los repositorios que abres. No protege de un administrador ni de otro programa que ya se ejecute con tu usuario: los dos pueden leer la base directamente. Quedan aceptados los residuales conocidos (por ejemplo, la ACL de la tubería con nombre en Windows permite una denegación de servicio local, no una fuga).

---

## 5. Resolución de problemas

**`start` no parece hacer nada visible.**
Correcto: el demonio se abre sin ventana. Compruébalo con `engram servicio status` (debe decir que responde); el proceso `engram` aparece en el Administrador de tareas.

**El demonio dice «ya corriendo».**
Es la instancia única: el propio enlace a la tubería es el candado. Ya hay un demonio vivo para ese corpus; no arranques otro. Compruébalo con `engram servicio status`.

**Linux/WSL: «Failed to connect to bus» al quitar el arranque automático antiguo.**
No hay systemd de usuario en esa sesión (típico en WSL sin systemd, contenedores o sesiones ssh mínimas). Engram no lo necesita para funcionar; el aviso dice cómo quitar la entrada a mano.

**«Esta base ya la sirve otro demonio de Engram».**
Un corpus lo sirve un solo demonio. Otro lo tiene abierto: con otro usuario, por otra ruta o desde el otro sistema, si usas Engram a la vez en Windows y en WSL con la misma base. Windows y Linux no ven los cerrojos el uno del otro y escribir desde los dos pierde memorias, así que el segundo se niega. Usa la base desde uno solo, o dale a WSL la suya, dentro de Linux, con `MCP_MEMORY_DB`. Actualiza Engram en los dos lados: la 5.2.0 y las anteriores no ven al otro sistema y abren la base igual.

**Socket huérfano tras un cierre sucio (macOS y Linux).**
Si el proceso murió sin limpiar su `.sock`, el siguiente arranque detecta que el fichero existe pero nadie contesta, lo borra y reintenta el enlace una vez. No hay que tocar nada a mano.

**El demonio corre con un ejecutable viejo.**
`engram actualizar` y `engram instalar` ya lo reinician; si no pueden, lo avisan y dicen qué orden repetir. Si cambiaste el ejecutable a mano: `engram servicio restart`.

**¿Está vivo? ¿Qué versión?**
`engram servicio status` dice, si el demonio responde, su versión, tiempo en marcha, sesiones y estado del embebedor, de la Colmena y del panel. Si queda un arranque automático de una versión anterior, lo avisa. Cierra siempre con la ficha del **registro** (ruta, tamaño y última línea), que es lo primero que hace falta cuando el demonio NO responde (ver §6).

---

## 6. Registros

**`data/daemon.log`**: lo escribe el propio demonio y es el que interesa. Vive **junto a la base** (no en la instalación): si tu corpus está en otra carpeta (`MCP_MEMORY_DB`), el registro se va con él. `engram servicio status` canta la ruta, el tamaño y la última línea.

Escriben ahí todas las piezas: arranque y cierre, precalentamiento del embebedor y del reranker, panel REST, descargas por inactividad, fallos y los eventos del nodo de la Colmena. Una línea por evento: `<marca ISO> <mensaje>`.

**Rotación**: al pasar de **5 MiB**, `daemon.log` se renombra a `daemon.log.1` (se conserva **una** generación). No hay nada que configurar ni limpiar. Si el fichero no se puede escribir (permisos, disco lleno) el demonio **no se cae**: sigue solo por la salida de errores.

Para seguirlo en vivo:

```powershell
# Windows (PowerShell)
Get-Content data\daemon.log -Wait -Tail 20
```

```bash
# macOS / Linux
tail -f data/daemon.log
```

---

## 7. Toque en el hombro (reloj de toques y oídos)

Contrato de los mensajes en [daemon-ipc.md §4.4](daemon-ipc.md). Aquí, el comportamiento del demonio.

- **Reloj de toques**: un solo temporizador, armado a la próxima hora de toque; no hay sondeo periódico. Al arrancar, el demonio lo rearma desde la base (las pendientes con `wake` y las señales de reposición de límite viven ahí), así que un reinicio no pierde ningún toque.
- **Oídos**: cada sesión abierta de Claude Code deja un proceso «oído» (`engram hook oido`) conectado y registrado por `session_id`. El reloj entrega el toque por esa conexión como mensaje empujado; sin oído vivo no se pierde nada, la pendiente aflora en el siguiente prompt.
- **Conexiones pasivas**: la conexión de un oído no cuenta como cliente activo, así que no impide la descarga de modelos por inactividad (`ENGRAM_UNLOAD_IDLE`): con todos los IDEs cerrados salvo oídos dormidos, los modelos se siguen soltando.
- **Tope de conexiones**: cada sesión abierta ocupa una conexión más contra el máximo de 64 del servidor.
- **Espera de reconexión del oído**: si el demonio cae, el oído reintenta con espera creciente y aleatoria, empezando entre 10 y 20 s (tope 60 s). Es deliberadamente larga: al final de una actualización el instalador para el demonio y lo vuelve a lanzar, y un oído que reconectase al instante ganaría esa carrera.
- **Interruptores**: `ENGRAM_WAKE=0` y `ENGRAM_WAKE_ON_LIMIT=0`.
