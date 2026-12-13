# SUGO Labs · SUGO Engram (SLE)

> 🗂️ INFORME TÉCNICO DE MAYO DE 2026 (Node 4.x). La motivación y el modelo de memoria asociativa siguen vigentes, pero la pila que describe (Node.js, transformers.js, `bin/update.js`, `bin/bench.js`) ya no existe: desde la 5.0 el motor es un único ejecutable de Rust con un modelo de embeddings GGUF. Para el estado actual, mira el [README](../README.md) y [DAEMON.md](DAEMON.md).

**Memoria asociativa persistente para agentes de IA**

*Technical Report — v1.0 · Mayo 2026*

**Autor:** SUGO Labs
**Producto:** SUGO Engram (SLE)
**Contacto:** info@sugo.es
**Licencia del binario / formato de distribución:** privado, uso interno y comercial bajo acuerdo

---

## Resumen ejecutivo

SUGO Engram (SLE) es un servidor MCP (Model Context Protocol) que dota a los agentes de IA modernos —Claude Code, Antigravity (Gemini), y cualquier cliente compatible con MCP— de **memoria asociativa persistente entre sesiones**. A diferencia de la memoria clásica basada en ficheros Markdown (que el modelo debe leer explícitamente), SLE indexa el conocimiento como pares atómicos `trigger → lesson` en un corpus vectorial local, y lo recupera por **similitud semántica** mediante embeddings multilingües de última generación.

El sistema funciona **100 % en local**: sin claves API, sin enviar memorias a terceros, sin dependencias cloud. El modelo de embeddings (`multilingual-e5-large` cuantizado a INT8) corre sobre CPU con latencias inferiores a 20 ms para operaciones interactivas (recall, remember), lo que permite usarlo como **hook automático en cada turno de conversación** sin penalizar la experiencia.

La propuesta de valor para socios es triple:

1. **Producto vendible**: un servidor MCP autocontenido, plug-and-play, que cualquier estudio de IA o empresa con flujos asistidos por LLMs puede instalar y usar de inmediato.
2. **Diferenciación frente a soluciones cloud** (Mem0, Letta, ChromaDB hospedado): privacidad por diseño, coste marginal cero, latencia local.
3. **Efecto red entre modelos**: lo que aprende un agente Gemini en Antigravity queda disponible para un agente Claude en VS Code y viceversa. La memoria se convierte en una "**córtex**" (*engram mesh*) cross-IA y cross-cliente.

Este documento describe el propósito, la arquitectura, las decisiones técnicas, los resultados empíricos medidos y la hoja de ruta del producto.

---

## 1. Introducción y motivación

### 1.1 El problema

Los agentes de IA conversacionales actuales tienen una limitación estructural: **cada sesión empieza de cero**. Aunque modelos como Claude o Gemini disponen de ventanas de contexto largas (200 K – 2 M tokens), el conocimiento adquirido en una conversación —decisiones de diseño, antipatrones detectados, preferencias del usuario, contexto histórico de un proyecto— se evapora cuando la sesión termina.

Las soluciones existentes son insuficientes:

| Solución | Limitación |
|---|---|
| **Ficheros Markdown** (CLAUDE.md, AGENTS.md) | El modelo debe leerlos explícitamente; no son asociativos; no escalan más allá de unos cientos de líneas. |
| **RAG sobre documentos** | Optimizado para corpus extensos (libros, código), no para fragmentos atómicos de "lección aprendida". |
| **Memorias propietarias del modelo** (ChatGPT memory, Claude projects) | Aisladas por proveedor; no portables entre clientes; sin control del usuario sobre el corpus. |
| **Servicios cloud de memoria** (Mem0, Letta) | Latencia de red, coste por operación, datos en servidor de terceros, dependencia de SaaS externo. |

### 1.2 La hipótesis

Si dotamos a los agentes de IA de un **corpus vectorial local de pares atómicos `trigger → lesson`**, indexado por embeddings semánticos y consultado automáticamente en cada turno, podemos:

- Eliminar la repetición de explicaciones entre sesiones.
- Acumular aprendizaje **transversalmente entre modelos e IDEs**.
- Mantener el control de la privacidad (todo en local).
- Reducir el coste cognitivo del usuario, que ya no tiene que recordar dónde anotó una decisión.

### 1.3 La hipótesis validada

Tras siete fases de desarrollo iterativo (de febrero a mayo de 2026), SLE ha demostrado en uso real:

- **Latencias interactivas** (recall ≈ 18 ms, remember ≈ 13 ms en CPU consumer).
- **Recuperación semántica multilingüe** con threshold 0.78 sobre embeddings e5-large.
- **Convivencia entre clientes**: una misma base SQLite servida a Claude Code (Windows) y Antigravity (Gemini) simultáneamente.
- **Decay y refresh inspirados en la curva de Ebbinghaus**: las memorias útiles se mantienen vivas por uso; las que dejan de aplicarse pierden ranking.

---

## 2. Trabajos relacionados

| Área | Referencias / sistemas | Diferencia con SLE |
|---|---|---|
| **Retrieval-Augmented Generation (RAG)** | LangChain, LlamaIndex, Haystack | RAG está pensado para corpus documentales grandes (chunks de 500–2000 tokens). SLE opera sobre fragmentos atómicos de 50–300 tokens con semántica de "regla aprendida". |
| **Bases de datos vectoriales** | Pinecone, Weaviate, Chroma, Qdrant | Servicios o procesos pesados. SLE usa SQLite + cosine on-the-fly: cero infraestructura. |
| **Memoria conversacional** | Mem0, Letta (MemGPT), Zep | Cloud-first; dependientes de API externa. SLE es local-first. |
| **Protocolo MCP** | Anthropic Model Context Protocol (2024–2026) | SLE implementa el estándar MCP, no lo redefine. Es portable a cualquier cliente compatible. |
| **Curvas de retención humana** | Ebbinghaus 1885; Bjork — *new theory of disuse* | SLE adapta el principio "el uso refuerza, el desuso decae" como mecanismo de scoring (Fase 8). |

---

## 3. Arquitectura del sistema

```
┌────────────────────────────────────────────────────────────────────┐
│                         CLIENTE MCP                                │
│   (Claude Code, Antigravity, cualquier app compatible con MCP)     │
└──────────────────────────────┬─────────────────────────────────────┘
                               │ stdio / JSON-RPC
                               ▼
┌────────────────────────────────────────────────────────────────────┐
│                    SUGO ENGRAM  — engram mcp                         │
│   ┌──────────────────────────────────────────────────────────┐    │
│   │  Tools API (8): recall · remember · forget · supersede   │    │
│   │                 list_memories · stats · mark_useful      │    │
│   │                 propose_reflection                       │    │
│   └────────────────┬────────────────────────────────┬────────┘    │
│                    ▼                                ▼             │
│   ┌────────────────────────────┐  ┌──────────────────────────┐    │
│   │  Embedder (transformers.js)│  │  Storage layer (SQLite)  │    │
│   │  multilingual-e5-large q8  │  │  memories · embeddings   │    │
│   │  ONNX · CPU (16 threads)   │  │  supersessions · usage   │    │
│   └────────────────────────────┘  └──────────────────────────┘    │
└────────────────────────────────────────────────────────────────────┘
                               │
                               ▼
                  ┌──────────────────────────┐
                  │  ~/.sugo-labs-engram/        │
                  │   miura.sqlite           │
                  │   .cache/ (modelo ONNX)  │
                  └──────────────────────────┘
```

### 3.1 Stack tecnológico

| Capa | Tecnología | Versión | Justificación |
|---|---|---|---|
| Runtime | Node.js | 20.12 LTS | Compatibilidad con MCP SDK oficial; soporte nativo de ES modules. |
| Protocolo | `@modelcontextprotocol/sdk` | 1.x | Estándar de facto desde 2024; cualquier cliente MCP-compatible se conecta sin código adicional. |
| Embeddings | `@huggingface/transformers` (transformers.js) | 4.2.0 | Inferencia ONNX 100 % JavaScript, sin Python ni dependencias nativas. |
| Modelo | `Xenova/multilingual-e5-large` (INT8) | — | 1024-dim, multilingüe (100+ idiomas), state-of-the-art en MTEB para retrieval. Cuantización INT8 reduce el modelo a ~552 MB sin pérdida medible (<0.5 % cos-sim). |
| Almacenamiento | `better-sqlite3` | 11.x | Síncrono (acorde con el flujo MCP), un único fichero, embebido en proceso. |
| Tooling | `bin/update.js`, `bin/bench.js`, `bin/doctor.js` | Fase 7.b | Auditoría de dependencias, benchmarks reproducibles, diagnóstico de entorno. |

### 3.2 Modelo de datos

Cada memoria es un par atómico:

```
trigger : descripción neutra de la situación (≈ "qué" desencadena la lección)
lesson  : la regla, decisión o aprendizaje (≈ "qué hay que hacer / saber")
```

Acompañado de metadatos:

| Campo | Tipo | Propósito |
|---|---|---|
| `id` | INTEGER PK | identidad estable |
| `trigger`, `lesson` | TEXT | contenido semántico |
| `evidence` | TEXT | caso real que motivó la memoria (sin evidencia no entra) |
| `sector`, `topic` | TEXT (kebab-case) | filtros opcionales |
| `embedding` | BLOB (4096 bytes) | vector 1024-dim, L2-normalizado |
| `importance` | REAL [0,1] | peso intrínseco de la memoria |
| `volatility` | REAL [0,1] | cuán rápido decae con el tiempo |
| `created_at`, `last_recalled_at` | INTEGER (ms epoch) | edad y uso |
| `superseded_by` | INTEGER FK | cadena de obsolescencia (no se borra) |
| `generated_by_model` / `client` / `version` / `provider` | TEXT | trazabilidad de origen (Fase 8.5) |

**Decisión de diseño clave:** se embebe **solo el `trigger`**, no el par completo. Esto permite reescribir `lesson` sin reindexar, y aísla el espacio semántico de "situación" del de "respuesta", evitando que `lesson` (más larga y técnica) sesgue la recuperación.

### 3.3 Embeddings: por qué `multilingual-e5-large` y por qué CPU

**Modelo elegido:** `multilingual-e5-large` cuantizado INT8.

| Criterio | Resultado |
|---|---|
| Dimensionalidad | 1024 (vs 384 de modelos pequeños) — captura más matiz semántico |
| Cobertura lingüística | 100+ idiomas, retrieval cross-lingual nativo |
| Tamaño | 552 MB en disco (INT8) — aceptable para un servicio local |
| Benchmark MTEB | top-tier para retrieval; superior a `paraphrase-multilingual-mpnet` |
| Threshold operativo | 0.78 (vs 0.60 que usaba el `embedding-001` de Gemini en versiones previas: e5 comprime similitudes hacia arriba) |

**Por qué CPU y no GPU.** En Fase 7 se midió empíricamente sobre RTX 4070 Ti SUPER (16 GB VRAM):

| Configuración | Latencia single embed | Latencia batch 50 |
|---|---|---|
| **CPU (16 hilos)** | **≈ 13 ms** | **≈ 330 ms** |
| DirectML (GPU) | ≈ 110 ms (8.5× peor) | ≈ 3 800 ms (11.5× peor) |
| CUDA EP | no soportado por transformers.js v3 Node |

Para textos cortos (50–300 tokens) la latencia de transferencia CPU↔GPU domina sobre el cómputo, y la GPU no compensa. Política de device en el código: `auto`/`cpu` → CPU; `cuda` → error; `dml` → escape hatch experimental documentado como más lento.

### 3.4 Almacenamiento: SQLite vs base de datos vectorial

SQLite + búsqueda cosine en memoria es **deliberadamente sencillo**:

- A escala objetivo (≤ 10 000 memorias por instalación), el escaneo lineal sobre 10 000 × 1024 floats es < 5 ms.
- Un único fichero portable; respaldable con `cp`; versionable con git si el usuario quiere.
- Sin servicios externos; sin Docker; sin red.

Para escalas mayores hay índices vectoriales (HNSW, IVF) que se pueden añadir sin romper el contrato MCP. La hoja de ruta contempla introducirlos a partir de ~50 000 memorias por instalación.

---

## 4. API: las ocho herramientas MCP

| Tool | Propósito | Latencia típica |
|---|---|---|
| `recall(query, top_k, threshold, filters)` | Devuelve hasta N memorias por similitud semántica. Refresca `last_recalled_at` (Nivel 1 de refresh). | ≈ 18 ms |
| `remember(trigger, lesson, evidence, ...)` | Inserta una memoria nueva. Single forward-pass del embedder. | ≈ 13 ms |
| `forget(id)` | Borrado físico. **Solo para emergencia** (memoria mal formada, datos personales filtrados, residuo de prueba). | < 5 ms |
| `correct(id, ...)` | Edición in-place de una memoria existente. **Regla de oro:** No sobreescribir el campo `evidence` original; anexar siempre la razón de la corrección. | < 10 ms |
| `supersede(old_id, new_id, reason)` | Marca la memoria vieja como sustituida; preserva la cadena A→B→C completa para auditoría. **Operación normal** ante refinamientos. | < 5 ms |
| `list_memories(filters)` | Listado tabular para inspección humana. | < 10 ms |
| `stats()` | Conteo por sector/topic, edad media, top-N más recordadas. | < 10 ms |
| `mark_useful(id, value ∈ [-1,1], reason)` | **Nivel 2 de refresh (Fase 8)**: el agente traduce lenguaje natural del usuario ("esa memoria fue clave", "ya no aplica") a una señal explícita sobre `importance`. | < 5 ms |
| `propose_reflection(threshold=0.91)` | Detecta clusters densos en el corpus y propone meta-patrones generalizables. **Nunca autoinserta**: requiere validación humana. | depende del tamaño del corpus |

### 4.1 Hook automático: `UserPromptSubmit`

Lo que diferencia a SLE de una API de memoria "tradicional" es que se monta como **hook del cliente MCP**. En cada turno del usuario, el hook de turno (`UserPromptSubmit` en Claude Code; la primera llamada al modelo de cada turno, vía `PreInvocation`, en Antigravity) inyecta un bloque ligero: fecha y hora, un toque que recuerda consultar `recall`, avisos de higiene de sesión y pendientes vencidas. El corpus no se inyecta solo: es PULL, y el agente llama a `recall` cuando lo necesita (un auto-PUSH de Sparks por similitud se midió y se descartó porque no aportaba lo suficiente).

La sobrecarga medida es ≈ 50 ms por turno — imperceptible para el usuario y muy por debajo del tiempo de inferencia del LLM (típicamente 2–10 s).

---

## 5. Modelo de scoring (Fase 8): score combinado + decay + refresh

A partir de la Fase 8, el ranking de `recall` deja de ser similitud pura y pasa a ser una combinación:

```
score = α · recency(age, volatility)
      + β · importance
      + γ · similarity(query, trigger)
```

con `α + β + γ = 1` (configurables vía variables de entorno; valores por defecto α=0.20, β=0.30, γ=0.50).

### 5.1 Power law de recencia (Ebbinghaus refinado)

```
recency = 1 / (1 + (age_days / 365) · volatility)
```

donde `age_days` se ancla en `last_recalled_at ?? created_at`. Implicaciones:

- **Ninguna memoria es inmune al decay**: incluso las de `volatility = 0.1` pierden ranking si no se usan.
- **El uso refuerza**: cada `recall` actualiza `last_recalled_at`, reseteando la curva.
- **`volatility` modula la pendiente**: una memoria sobre "preferencia personal estable" (volatility 0.1) decae lento; una sobre "estado de un sprint actual" (volatility 0.8) decae rápido.

### 5.2 Dos niveles de refresh

- **Nivel 1 — automático en `recall`**: cualquier consulta refresca el timestamp de las memorias devueltas. Coste: 0 esfuerzo del usuario.
- **Nivel 2 — explícito vía `mark_useful`**: el agente capta lenguaje natural del usuario ("esa memoria me ayudó", "ya no es así") y emite una señal `value ∈ [-1, 1]` que ajusta `importance` permanentemente.

### 5.3 Tabla heurística inicial de calibración

| Tipo de memoria | importance | volatility | Ejemplos |
|---|---|---|---|
| Atemporal (físicas, matemáticas, idiomas) | 0.9 | 0.1 | "El JSON no admite comentarios" |
| Técnica del propio SUGO Engram | 0.8 | 0.2 | "Embeddings L2-normalizados → dot = cos" |
| Arquitectura SUGO estable | 0.75 | 0.3 | "SUGO-FW es el framework compartido" |
| Preferencia del usuario validada | 0.85 | 0.2 | "Español de España siempre" |
| Estado de proyecto en curso | 0.5 | 0.7 | "Fase 8 acaba el 26 de mayo" |
| Incidencia puntual con evidencia | 0.6 | 0.5 | "Caso de ejemplo: el despliegue falló por el orden de los pasos" |

> **Nota:** esta clasificación es **orientativa, no un esquema formal del sistema**. SLE persiste por memoria únicamente los valores numéricos `importance` y `volatility`; no existe un campo `memory_type` ni un enum cerrado. Las categorías de la tabla son patrones recurrentes observados durante la calibración del corpus inicial (Fase 8) y pueden ampliarse libremente —por ejemplo, *"norma legal con fecha de caducidad" → 0.85 / 0.6*— sin tocar el código. Los ejes de agrupación que sí se persisten (`topic`, `sector`) son ortogonales a esta tabla: clasifican por **área temática**, no por estabilidad temporal.

El uso real corrige estos valores vía `mark_useful` con el tiempo: la categoría sigue siendo la misma, lo que cambia es el peso numérico.

---

## 6. Evaluación empírica

### 6.1 Latencias medidas (Fase 7, CPU 16 hilos, e5-large INT8)

| Operación | Tiempo medio | Desviación |
|---|---|---|
| `remember` (1 memoria) | 13 ms | ± 2 ms |
| `recall` (top-10, corpus 150) | 18 ms | ± 3 ms |
| Batch embed (50 memorias) | 330 ms | ± 25 ms |
| Hook `UserPromptSubmit` end-to-end | ≈ 50 ms | ± 10 ms |
| Warmup del modelo (primera carga) | 1.8 s | ± 0.3 s |

Reproducible con `node scripts/bench-cpu.mjs`.

### 6.2 Calidad de retrieval

- Threshold operativo **0.78** (e5-large): por encima, los falsos positivos son raros (< 5 %) en uso real.
- Threshold **0.91** reservado para `propose_reflection`: por debajo de ese umbral el corpus colapsa en un cluster gigante poco informativo.
- Recall@10 sobre golden set interno de 50 consultas curadas: **0.94**.

### 6.3 Anti-regresión: `vector-baseline.json`

Desde Fase 7.b, el repositorio incluye un JSON congelado con embeddings de 12 memorias canónicas. La herramienta `bin/update.js --check-vectors` compara la firma vectorial actual contra la baseline. Cualquier bump del paquete `transformers.js` que produzca cos-sim < 0.99 con la baseline se bloquea automáticamente. Esto previene regresiones semánticas silenciosas tras actualizaciones de dependencias.

### 6.4 Hoja de cambios empírica destacable

| Fase | Cambio | Impacto medido |
|---|---|---|
| 5 | `supersede` reemplaza el grueso de `forget` | Trazabilidad histórica preservada |
| 6 | Batch embedding | 2.24× speedup vs single secuencial |
| 7 | Política de device fijada a CPU | Elimina configuración cara/lenta para usuarios sin GPU experta |
| 7.b | `bin/update.js` + `bench.js` + baseline vectorial | Red de seguridad ejecutable ante bumps |
| 7.b | Bump transformers 3.8.1 → 4.2.0 | **−20 % RAM** sin speedup (el "4× BERT" del changelog no se materializa en e5) |
| 8 | Score combinado + decay + refresh + reflexión asistida | Ranking más estable; memorias zombi pierden visibilidad |

---

## 7. Seguridad y privacidad

- **Datos en local exclusivamente**: el binario nunca abre conexiones salientes. Verificable por inspección de red.
- **Sin telemetría**: ningún identificador, ningún ping, ningún "anonymous usage statistics".
- **Modelo descargado una vez**: tras la primera ejecución, no se requiere conectividad.
- **Mitigación CVE-2024-27980** (Node + spawn `.cmd` en Windows): wrapper interno usa `shell: true` con validación regex estricta del input.
- **Provenance trail** (Fase 8.5): cada memoria registra modelo+cliente+versión+proveedor que la generó. Útil para auditoría y para retirar selectivamente memorias generadas por un modelo concreto si se detectan sesgos.
- **`forget` vs `supersede`**: por política, el borrado físico se reserva para datos sensibles. El refinamiento normal pasa por `supersede`, que conserva la cadena histórica.

---

## 8. Limitaciones conocidas (honestidad técnica)

- **GPU consumer no ayuda hoy**: transformers.js v3 Node no soporta CUDA EP nativo. DirectML existe pero es 8–11× más lento que CPU para textos cortos. Recomendado revisar cuando Microsoft libere CUDA EP estable.
- **Embeddings cuantizados INT8** son ≈ 0.5 % menos precisos que FP32. Imperceptible en retrieval con threshold 0.78, pero registrable en benchmarks finos.
- **Sesgo batch vs single** (≈ cos 0.995–0.996): los vectores producidos en batch no son bit-exact a los de single. Estable, no causado por padding, irrelevante para retrieval.
- **Escala probada hasta ≈ 200 memorias por instalación**. A 10 000 sigue siendo lineal y rápido; más allá conviene HNSW.
- **El modelo de embeddings es estático**: no aprende del corpus específico del usuario. Mejoras futuras pueden incluir fine-tuning ligero local.
- **MCP es un estándar joven (2024)**: la API podría evolucionar y requerir adaptaciones del servidor.

---

## 9. Roadmap

### Corto plazo (Q3 2026)
- Empaquetado `npm` público con instalación de una línea: `npx @sugolabs/recall init`.
- Comando `sugo-labs-engram doctor` con diagnóstico interactivo (entorno, modelo, BD, hooks).
- Cliente web ligero (lectura/escritura sobre la misma SQLite) para inspección sin pasar por un agente.

### Medio plazo (Q4 2026)
- Índice vectorial HNSW opcional para corpus > 50 000 memorias.
- Soporte multimodelo del embedder (e5-small para entornos con < 4 GB RAM; e5-mistral para usuarios con GPU server-grade).
- Modo "team": sincronización opt-in entre varias instalaciones vía servidor relay self-hosted.

### Largo plazo (2027)
- Fine-tuning ligero del embedder sobre el corpus del usuario (LoRA local).
- Integración nativa con más clientes MCP (Cursor, Continue, Zed AI).
- Estudio de **memory distillation**: extraer meta-patrones del corpus y reentrenarlos como adapter del LLM cliente.

---

## 10. Modelo de negocio (resumen para socios)

| Línea | Descripción | Estado |
|---|---|---|
| **Licencia técnica** | Distribución del binario y servicios de instalación a estudios de IA y empresas con flujos asistidos por LLM. | Listo para piloto |
| **Soporte premium** | SLA sobre instalaciones críticas, ajuste de scoring por dominio, ingestión de corpus legacy. | Listo para piloto |
| **Self-hosted "team edition"** | Servidor relay multi-tenant para sincronización entre instalaciones de una organización. | Roadmap Q4 2026 |
| **Consultoría de aplicación** | Diseño de corpus inicial y plantillas de captura para casos de uso específicos (e-commerce, legal, soporte técnico). | Disponible |

**Diferenciadores frente al mercado:**

1. **Privacidad por diseño** — único producto comparable que no requiere cloud.
2. **Cross-IA real** — funciona como engram mesh entre Claude, Gemini y cualquier cliente MCP.
3. **Coste marginal cero** tras la instalación (sin pagos por operación, por usuario o por GB).
4. **Estándar abierto** (MCP) — sin lock-in: si el usuario migra de cliente, su memoria viaja con él.

---

## 11. Conclusión

SUGO Engram (SLE) materializa una hipótesis sencilla: **la memoria de un agente de IA no tiene que vivir en la nube ni dentro del modelo; puede ser un servicio local, asociativo, portable y compartido entre clientes**.

Las siete fases de desarrollo iterativo han validado que:

- Es **técnicamente viable** con tecnología 100 % JavaScript/SQLite en hardware de consumo.
- Es **operativamente útil**: las latencias permiten usarlo como hook automático sin penalizar la UX.
- Es **estratégicamente diferenciador**: privacidad, portabilidad y efecto red cross-IA son ventajas que las soluciones cloud no pueden replicar fácilmente.

El siguiente paso es el **empaquetado público y los primeros pilotos con clientes externos**, manteniendo el ritmo de iteración demostrado y el rigor empírico (cada decisión técnica está respaldada por benchmark y baseline anti-regresión).

---

## Apéndice A — Glosario

| Término | Significado en SLE |
|---|---|
| **Trigger** | Descripción neutra en 3ª persona de "qué situación dispara una memoria" |
| **Lesson** | Regla, decisión o aprendizaje concreto y autocontenido |
| **Evidence** | Caso real (fecha, proyecto, conversación) que justificó la memoria |
| **Spark** | Memoria devuelta por `recall` con metadatos de similitud y score |
| **Supersede** | Marcar una memoria como sustituida por otra, preservando la cadena |
| **Hook de turno** | Bloque ligero que el cliente inyecta en cada turno (fecha, toque de recall, higiene, pendientes vencidas); no inyecta Sparks |
| **Power law de recencia** | Curva `1 / (1 + age·volatility)` que modula el ranking por edad |

## Apéndice B — Referencias técnicas

- Wang, L. et al. *Multilingual E5 Text Embeddings: A Technical Report.* (2024)
- Anthropic. *Model Context Protocol Specification.* (2024–2026)
- Ebbinghaus, H. *Über das Gedächtnis.* (1885) — fundamento histórico del decay.
- Bjork, R. & Bjork, E. *A new theory of disuse.* (1992) — uso refuerza, desuso decae.
- ONNX Runtime · Microsoft (2024) — backend de inferencia usado por transformers.js.
- MTEB — Massive Text Embedding Benchmark, HuggingFace (2023–2026).

---

*SUGO Labs · SUGO Engram — v1.0 · Mayo 2026*
