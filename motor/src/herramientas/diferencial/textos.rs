//! Tabla ÚNICA de textos que Rust dice distinto de Node a propósito (órdenes de `npm`/`node` que
//! Rust nombra con las de `engram`). Toda comparación diferencial con Node pasa los textos de Node
//! por [`a_texto_de_rust`]: así una divergencia declarada tiene UN sitio donde vivir, con su
//! número de decisión D, y no una lista propia por prueba.
//!
//! Solo usa `std`: las pruebas de integración (`tests/servicio_diferencial.rs`) la incluyen con
//! `#[path]`, porque este módulo es `cfg(test)` del motor y desde `tests/` no se ve.

/// (D, texto de Node, texto de Rust). Más específicos primero: se aplican en orden y un texto ya
/// sustituido no debe volver a casar con una fila posterior.
pub(crate) const TEXTOS_DIVERGENTES: [(&str, &str, &str); 48] = [
    // D-732: los dos textos del catálogo de variables que mandaban a `npm`, con su contexto (las
    // filas sueltas de D-585 dicen lo mismo, pero quien aplica solo las de D-732 las necesita).
    (
        "D-732",
        "(npm run use-qwen)",
        "(engram cambiar-embebedor qwen-gguf)",
    ),
    (
        "D-732",
        "(npm run migrate) que silenciar",
        "(engram instalar --apply) que silenciar",
    ),
    // D-597: el aviso de traspaso de Node manda a `npm run migrate` o `npm run upgrade`; Rust tiene
    // UNA orden para las dos cosas (`instalar --apply` migra y reinstala). Va antes de la fila
    // suelta de `npm run migrate`, que partiría el texto en dos órdenes de `engram`.
    (
        "D-597",
        "`npm run migrate` (o `npm run upgrade`)",
        "`engram instalar --apply`",
    ),
    // D-597: renovación del carnet de la colmena; el alta la hace `engram colmena unir`.
    (
        "D-597",
        "node bin/hive.js join <clave>",
        "`engram colmena unir <clave>`",
    ),
    // D-597: órdenes de mantenimiento que las pruebas de consola traducían cada una por su cuenta.
    // Las más largas antes que su prefijo (`pulse -- --create-aa` antes que `pulse`).
    (
        "D-597",
        "npm run pending-harvest -- --apply",
        "engram almacen cosecha --aplicar",
    ),
    (
        "D-597",
        "npm run pending-harvest -- --skip",
        "engram almacen cosecha --descartar",
    ),
    (
        "D-597",
        "npm run topics -- --merge ",
        "engram almacen topics --fusionar ",
    ),
    (
        "D-597",
        "npm run pulse -- --create-aa",
        "engram pulso --crear-aa",
    ),
    ("D-597", "npm run pulse", "engram pulso"),
    (
        "D-585",
        "npm run setup -- --warmup-only",
        "engram preparar --warmup-only",
    ),
    ("D-585", "npm run measure-anchors", "engram medir-anclajes"),
    (
        "D-585",
        "npm run use-qwen",
        "engram cambiar-embebedor qwen-gguf",
    ),
    ("D-585", "npm run reindex", "engram almacen reindexar"),
    ("D-585", "npm run repair", "engram almacen reparar"),
    ("D-585", "npm run migrate", "engram instalar --apply"),
    ("D-585", "src/adn.js", "recursos/adn.json"),
    // D-588: las órdenes de reinstalación y los avisos con scripts de Node dicen las de `engram`.
    (
        "D-588",
        "node bin/init-engram.js --apply",
        "engram instalar --apply",
    ),
    ("D-588", "server.js 0.7.0", "Engram 0.7.0"),
    (
        "D-585",
        "engram actualizar --recuperar",
        "engram actualizar --recuperar",
    ),
    // D-76 y D-588: servicio. El comentario del VBS (artefacto) y los mensajes de Node mandan
    // ejecutar `npm run service`; Rust dice `engram servicio` (D-588 retiró el último nombre de
    // Node de los artefactos, que antes se comparaban byte a byte con él).
    ("D-76", "npm run service -- ", "engram servicio "),
    ("D-76", "npm run service ", "engram servicio "),
    ("D-76", "npm run daemon", "engram demonio"),
    (
        "D-76",
        "Windows=tarea programada",
        "Windows=clave Run de HKCU",
    ),
    ("D-76", "engram service", "engram servicio"),
    // D-741: el demonio que no atiende el apagado limpio ya no se termina con `taskkill` sino por el
    // dueño único de los procesos; el aviso deja de nombrar la herramienta.
    (
        "D-741",
        "(taskkill; no respondió al apagado limpio)",
        "(no respondió al apagado limpio)",
    ),
    // D-726: el aviso de higiene de contexto manda guardar el estado de la sesión con `handoff
    // set` (Node decía `remember()`, que lo guardaba como lección).
    (
        "D-726",
        "Guarda YA un destello de handoff con `remember()`",
        "Guarda YA el handoff con `handoff set`",
    ),
    (
        "D-726",
        "cierra la sesión con un destello de handoff (`remember()`)",
        "cierra la sesión guardando el handoff con `handoff set`",
    ),
    // D-732: el diagnóstico de `instalar --detectar` mandaba copiar una plantilla PULL que no
    // existe (la genera el instalador) y la citaba entre los recursos; y el catálogo mandaba a los
    // informes de `npm run hook-stats`, que en Rust son `engram canario`.
    (
        "D-732",
        "   1. Copy docs/PULL-CLAUDE-TEMPLATE.md to .claude/CLAUDE.md",
        "   1. Run `engram instalar --apply` to generate .claude/CLAUDE.md (PULL strategy).",
    ),
    (
        "D-732",
        "   • docs/PULL-CLAUDE-TEMPLATE.md — Solo para clientes SIN hooks\n",
        "",
    ),
    ("D-732", "npm run hook-stats", "engram canario"),
    // D-732: la descripción de la herramienta `stats` (la lee el modelo) mandaba a `npm run stats`.
    (
        "D-732",
        "o en CLI\n(npm run stats).",
        "o en la\nterminal (`engram almacen estadisticas`).",
    ),
    // D-733: el catálogo prometía aceleración que esta versión no tiene (Vulkan, Metal, GPU
    // integrada, NPU): se aceptan y se quedan en el procesador (`inferencia::dispositivo::eleccion`).
    (
        "D-733",
        "Deja elegir a node-llama-cpp: usará la GPU que encuentre con el backend con el que se compiló su binario.",
        "La GPU NVIDIA dedicada si hay una utilizable; si no, el procesador.",
    ),
    (
        "D-733",
        "Cualquier GPU con controlador Vulkan, INTEGRADAS incluidas (esas usan memoria compartida del sistema en vez de memoria de vídeo). Su binario viene precompilado con node-llama-cpp; en un equipo con dedicada e integrada, el dispositivo se elige con GGML_VK_VISIBLE_DEVICES=<índice>.",
        "Se acepta, pero esta versión no tiene motor Vulkan: se queda en el procesador y lo dice (registro, admin.status y doctor).",
    ),
    (
        "D-733",
        "GPU de los Mac con Apple Silicon (macOS).",
        "Se acepta, pero esta versión no tiene motor Metal: se queda en el procesador y lo dice (registro, admin.status y doctor).",
    ),
    (
        "D-733",
        "Dónde corren el embebedor y el reranker. La GPU solo acelera el reranker (el embebedor corre siempre en el procesador) y necesita memoria de vídeo: unos 508 MiB medidos. Por defecto CPU a propósito: si tienes instalado el binario de GPU, la librería descargaría trabajo a la tarjeta por su cuenta y le robaría memoria de vídeo a cualquier modelo grande que tengas cargado. Un valor desconocido cae a CPU, nunca a GPU silenciosa.",
        "Dónde corren el embebedor y el reranker. La GPU solo acelera el reranker (el embebedor corre siempre en el procesador), necesita memoria de vídeo (unos 508 MiB medidos) y hoy solo hay motor para GPU NVIDIA (cuda o auto): vulkan y metal se aceptan y se quedan en el procesador. Por defecto procesador a propósito, para no robar memoria de vídeo a otros modelos grandes que tengas cargados. Un valor desconocido cae a CPU, nunca a GPU silenciosa.",
    ),
    (
        "D-733",
        "La GPU dedicada, localizada por detección (no por número de dispositivo). Si no hay ninguna, cae a CPU avisando.",
        "La GPU NVIDIA dedicada, localizada por detección (no por número de dispositivo). Si no hay ninguna utilizable, cae a CPU avisando.",
    ),
    (
        "D-733",
        "La GPU integrada, localizada por detección. Deja libre la dedicada y la CPU. Mide unas 3 veces más rápido que la CPU cargada. Si falla al cargar, cae a CPU solo y lo dice.",
        "Se acepta, pero esta versión no tiene motor para la GPU integrada: se queda en el procesador y lo dice (registro, admin.status y doctor).",
    ),
    (
        "D-733",
        "La NPU. HOY NO HAY backend de NPU en node-llama-cpp: cae a CPU avisando en el log, en admin.status y en doctor.",
        "Se acepta, pero esta versión no tiene motor de NPU: se queda en el procesador y lo dice (registro, admin.status y doctor).",
    ),
    (
        "D-733",
        "La GPU integrada si existe; si no, CPU. Nunca elige la dedicada: su memoria se reserva para modelos grandes.",
        "Tomaría la GPU integrada y nunca la dedicada; como esta versión no tiene motor de integrada, se queda en el procesador.",
    ),
    (
        "D-733",
        "Elige dónde corren el embebedor y el reranker (la GPU solo acelera el reranker y necesita memoria de vídeo, unos 508 MiB medidos), localizando el dispositivo por detección (el orden de las GPU cambia de un equipo a otro). Si se fija, manda sobre ENGRAM_GPU y GGML_VK_VISIBLE_DEVICES; si no, esas dos siguen funcionando igual que siempre.",
        "Elige dónde corren el embebedor y el reranker (la GPU solo acelera el reranker y necesita memoria de vídeo, unos 508 MiB medidos), localizando el dispositivo por detección (el orden de las GPU cambia de un equipo a otro). Hoy solo acelera una GPU NVIDIA dedicada (gpu); el resto de valores se acepta y se queda en el procesador. Si se fija, manda sobre ENGRAM_GPU.",
    ),
    (
        "D-733",
        "En un equipo con GPU integrada y una dedicada ocupada por un LLM, usa igpu. `engram doctor` enseña qué se detecta.",
        "Hoy solo «gpu» acelera, y solo con una NVIDIA dedicada. `engram doctor` enseña qué se detecta y, si se queda en el procesador, por qué.",
    ),
    // cosecha-arranque: la petición de aprendizajes de los subagentes viaja en su arranque, no al cierre.
    (
        "cosecha-arranque",
        "Desactiva el recordatorio que reciben los subagentes al terminar para que incluyan en su informe lo que han aprendido. Sin él, lo que descubre un subagente se pierde al cerrarse.",
        "Desactiva la petición que reciben los subagentes al arrancar para que incluyan en su informe lo que han aprendido. Sin ella, lo que descubre un subagente se pierde al cerrarse.",
    ),
    // colmena-textos: quién puede leer lo compartido y cómo retirarlo, que Node no decía.
    (
        "colmena-textos",
        "Interruptor maestro de la colmena: convierte tu nodo en parte de la red de tu círculo. Sin él no se carga ninguna dependencia de red ni sale una sola conexión. Lo que recibas NUNCA se guarda solo: la adopción es manual.",
        "Interruptor maestro de la Colmena: conecta tu nodo con los de tu empresa. Tus Sparks nacen compartidos: los puede leer cualquiera de tu empresa en la Colmena, salvo los bloqueos entre grupos que ponga su administrador. `engram colmena ocultar <id>` retira los que quieras, también con la Colmena apagada; no borra las copias que otros ya hayan recibido. Sin este ajuste no se carga ninguna dependencia de red ni sale una sola conexión. Lo que recibas NUNCA se guarda solo: la adopción es manual.",
    ),
    (
        "colmena-textos",
        "Enciéndela solo si vas a compartir experiencia con tu equipo.",
        "Enciéndela solo si vas a compartir experiencia con tu equipo, y oculta antes lo que no quieras compartir.",
    ),
    // pendientes: cerrar uno exige la prueba, y el aviso de cerrarlo la pide.
    (
        "pendientes",
        "al cumplirla: `pending done ",
        "al cumplirla, con la prueba en `proof`: `pending done ",
    ),
    (
        "pendientes",
        "(usa add|list|edit|done|cancel)",
        "(usa add|list|edit|done|cancel|snooze|reopen|review)",
    ),
    (
        "pendientes",
        r#"Solo se pueden gestionar acciones pendientes (type=\"prospective\")"#,
        "No hay ningún pendiente abierto con ese id; si ya se cerró, se ve entre los cerrados",
    ),
    // D-701: la unidad systemd no reinicia al demonio que sale por «base ocupada» (código 3).
    (
        "D-701",
        "RestartSec=5
StandardOutput",
        "RestartSec=5
RestartPreventExitStatus=3
StandardOutput",
    ),
];

/// `texto` de Node con los sustitutos de [`TEXTOS_DIVERGENTES`] aplicados.
pub(crate) fn a_texto_de_rust(texto: &str) -> String {
    TEXTOS_DIVERGENTES
        .iter()
        .fold(texto.to_string(), |acc, (_, nodo, rust)| {
            acc.replace(nodo, rust)
        })
}

/// Los textos del catálogo de variables de Node llevados a la forma de Rust: las filas de cada
/// divergencia que el catálogo toca. Dueño único de esa lista para las pruebas que lo comparan.
pub(crate) fn a_texto_de_catalogo(texto: &str) -> String {
    ["D-732", "D-733", "cosecha-arranque", "colmena-textos"]
        .iter()
        .fold(texto.to_string(), |acc, d| a_texto_de_rust_de(d, &acc))
}

/// [`a_texto_de_rust`] con SOLO las filas de la divergencia `d`: para quien lleva a la forma de
/// Rust una respuesta entera (todos sus textos) y no debe tocar textos que el resto de filas, de
/// otros contextos, cambiaría.
pub(crate) fn a_texto_de_rust_de(d: &str, texto: &str) -> String {
    TEXTOS_DIVERGENTES
        .iter()
        .filter(|(fila, _, _)| *fila == d)
        .fold(texto.to_string(), |acc, (_, nodo, rust)| {
            acc.replace(nodo, rust)
        })
}
