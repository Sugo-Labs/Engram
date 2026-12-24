# SUGO Engram como demonio (servicio por usuario)

Guía práctica para instalar y operar el demonio de SUGO Engram como **servicio por usuario** en Windows, macOS y Linux. Es el proceso `engram demonio`, del mismo ejecutable único (`bin/engram`) que usas para todo lo demás.

> El demonio es el único dueño de la base SQLite y de los modelos (embebedor y reranker). Los clientes (servidor MCP de cada IDE, hooks, órdenes de consola) hablan con él por una tubería local. Contrato completo en [daemon-ipc.md](daemon-ipc.md).

---

## 1. Una sola orden

```bash
engram servicio install     # registra el servicio en el supervisor del sistema
engram servicio uninstall   # lo elimina (parándolo antes)
engram servicio start       # arranca el demonio ya
engram servicio stop        # lo detiene (limpio si se puede)
engram servicio restart     # stop + start
engram servicio status      # ¿registrado? ¿demonio respondiendo? (--json para máquinas)
```

La orden detecta el sistema operativo y usa el mecanismo nativo de cada uno. Es **por usuario**: nada de administrador ni root, porque la base y el corpus son datos tuyos.

Para arrancar el demonio **a mano** (sin servicio, por ejemplo para depurar): `engram demonio`. Corre en primer plano, no escribe nada por la salida estándar y deja su registro en `data/daemon.log` y en la salida de errores.

---

## 2. Mecanismo por sistema operativo

| SO | Mecanismo | Fichero / registro | ¿Relanza si muere? |
|----|-----------|--------------------|--------------------|
| **Windows** | Clave `Run` de HKCU + lanzador VBS oculto | `HKCU\...\Run`, valor «SUGO Engram Daemon», que apunta a `data\daemon-launcher.vbs` | **No** (ver §5) |
| **macOS** | LaunchAgent | `~/Library/LaunchAgents/es.sugo.engram.plist` | Sí (`KeepAlive`) |
| **Linux** | Unidad de usuario de systemd | `~/.config/systemd/user/engram.service` | Sí (`Restart=on-failure`) |

Los tres fijan `ENGRAM_WARMUP=1` en el entorno del servicio: un demonio que vive 24/7 conviene que precargue los modelos (el saludo de la tubería se contesta antes del precalentamiento, así que arrancar es instantáneo; los modelos se calientan en segundo plano).

### Windows (sin administrador)

```powershell
engram servicio install     # escribe data\daemon-launcher.vbs y el valor en HKCU\...\Run
engram servicio status
```

No necesita elevación. El arranque al iniciar sesión se registra en la clave `Run` del usuario, apuntando a un lanzador `.vbs` que arranca el demonio **con la ventana oculta** (sin parpadeo de consola) y sin esperar. `stop` apaga el demonio limpiamente por la tubería; `uninstall` borra el valor de `Run` y el `.vbs`.

> Por qué no una tarea programada «al iniciar sesión»: crear ese disparador exige privilegios en Windows («Acceso denegado» en una cuenta estándar). La clave `Run` es el mecanismo por usuario que arranca al iniciar sesión sin administrador.

### macOS

```bash
engram servicio install     # escribe el plist y lo carga en la sesión gráfica del usuario
engram servicio status
```

`stop` descarga el agente de la sesión actual (con `KeepAlive`, un simple SIGTERM lo relanzaría). El plist queda en disco, así que **vuelve a arrancar en el próximo inicio de sesión**. `uninstall` lo descarga y borra el plist.

### Linux

```bash
engram servicio install     # escribe la unidad, recarga systemd y la habilita y arranca
engram servicio status
```

Para mantener el demonio **24/7 sin sesión de escritorio abierta** (servidores):

```bash
loginctl enable-linger $USER    # opcional, lo decides tú; el instalador NO lo ejecuta
```

---

## 3. Cómo arranca y qué pasa si se cae

El servicio garantiza el **arranque inicial** (al iniciar sesión o al cargar el agente). A partir de ahí, los clientes se comportan así:

1. Un cliente (servidor MCP, hook, orden de consola) intenta conectar con la tubería local.
2. Si no hay demonio, lo **levanta** él mismo (lanza `<raíz>/bin/engram demonio` desligado, sin ventana) y reintenta durante unos 3 s.
3. Si aún no responde, no hay modo directo: el servidor MCP sigue vivo y contesta con un error claro (reintentará en la siguiente petición) y el hook calla con un aviso por la salida de errores. La memoria sigue intacta en la base: vuelve en cuanto el demonio responde.

En la práctica: aunque no tengas el servicio instalado, o el demonio se haya caído, la siguiente llamada de cualquier cliente lo revive. El servicio solo añade el arranque automático al iniciar sesión y, en macOS y Linux, la supervisión.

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

**Windows: el demonio no se relanza si se cae a mitad de sesión.**
Es lo esperado: la clave `Run` no tiene supervisión. La red de seguridad es el arranque desde el cliente (§3): la siguiente llamada lo revive. Para forzarlo: `engram servicio start`.

**Windows: `start` no parece hacer nada visible.**
Correcto: el lanzador abre el demonio con la ventana **oculta**. Compruébalo con `engram servicio status` (debe decir que el demonio responde); el proceso `engram.exe` aparece en el Administrador de tareas.

**El demonio dice «ya corriendo».**
Es la instancia única: el propio enlace a la tubería es el candado. Ya hay un demonio vivo para ese corpus; no arranques otro. Compruébalo con `engram servicio status`.

**Linux/WSL: «Failed to connect to bus» o no existe `systemctl`.**
No hay systemd de usuario (típico en WSL sin systemd o en contenedores). Actívalo (`/etc/wsl.conf` con `[boot]` y `systemd=true`, y reinicia la distribución) o arranca el demonio a mano con `engram demonio` (o deja que lo levante el arranque desde el cliente).

**«Esta base ya la sirve otro demonio de Engram».**
Un corpus lo sirve un solo demonio. Otro lo tiene abierto: con otro usuario, por otra ruta o desde el otro sistema, si usas Engram a la vez en Windows y en WSL con la misma base. Windows y Linux no ven los cerrojos el uno del otro y escribir desde los dos pierde memorias, así que el segundo se niega. Usa la base desde uno solo, o dale a WSL la suya, dentro de Linux, con `MCP_MEMORY_DB`. Actualiza Engram en los dos lados: la 5.2.0 y las anteriores no ven al otro sistema y abren la base igual.

**Socket huérfano tras un cierre sucio (macOS y Linux).**
Si el proceso murió sin limpiar su `.sock`, el siguiente arranque detecta que el fichero existe pero nadie contesta, lo borra y reintenta el enlace una vez. No hay que tocar nada a mano.

**El demonio corre con un ejecutable viejo.**
`engram actualizar` y `engram instalar` ya lo reinician; si no pueden, lo avisan y dicen qué orden repetir. Si cambiaste el ejecutable a mano: `engram servicio restart`.

**¿Está vivo? ¿Qué versión?**
`engram servicio status` dice si el servicio está registrado y, si el demonio responde, su versión, tiempo en marcha, sesiones y estado del embebedor, de la Colmena y del panel. Cierra siempre con la ficha del **registro** (ruta, tamaño y última línea), que es lo primero que hace falta cuando el demonio NO responde (ver §6).

---

## 6. Registros

**`data/daemon.log`**: lo escribe el propio demonio y es el que interesa. Vive **junto a la base** (no en la instalación): si tu corpus está en otra carpeta (`MCP_MEMORY_DB`), el registro se va con él. `engram servicio status` canta la ruta, el tamaño y la última línea.

Escriben ahí todas las piezas: arranque y cierre, precalentamiento del embebedor y del reranker, panel REST, descargas por inactividad, fallos y los eventos del nodo de la Colmena. Una línea por evento: `<marca ISO> <mensaje>`.

**`data/daemon-service.log`**: aquí redirige el supervisor del sistema la salida del proceso en macOS y Linux. Es el sitio donde mirar si el demonio **no llega a arrancar**. En Windows el lanzador no redirige nada: usa `daemon.log`.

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
- **Espera de reconexión del oído**: si el demonio cae, el oído reintenta con espera creciente y aleatoria, empezando entre 10 y 20 s (tope 60 s). Es deliberadamente larga: al final de una actualización el instalador para el demonio y lo relanza por el servicio del sistema, y un oído que reconectase al instante ganaría esa carrera y dejaría un demonio colgado de un proceso de hook en lugar de su supervisor.
- **Interruptores**: `ENGRAM_WAKE=0` y `ENGRAM_WAKE_ON_LIMIT=0`.
