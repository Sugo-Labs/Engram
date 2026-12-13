---
name: SLE-minar
description: "Minar experiencia ajena (web, docs, papers) con el corpus de SUGO Engram en el bucle: no produce un informe — busca, criba con respaldo y forja Sparks firmables (experiencia situada y avalada). Protocolo agnóstico de cliente/modelo."
category: sle
---

# /SLE-minar — Minar experiencia ajena para forjar Sparks

Este skill es un **protocolo agnóstico**. Lo ejecuta cualquier modelo conectado
a las herramientas MCP de SUGO Engram (Claude, Gemini, un Gemma local…). No
depende de ninguna capacidad propietaria: el núcleo se apoya SOLO en las tools
de SLE (`recall`, `remember`, `mark_useful`, `supersede`) y en búsqueda/lectura
web genérica. Si tu cliente tiene un orquestador de agentes, úsalo en §7; si no,
el protocolo funciona igual en secuencial.

> **ESTADO: BETA manual.** Orquestación a mano (sin enjambre de agentes); la
> automatización es opcional y vive en §7. Los criterios marcados
> `⟨BETA: …⟩` son knobs a tunear con la evidencia de las primeras rondas.

---

## 0. La idea en una frase

El deep-research es *commodity* (lo hace cualquiera). Lo valioso, y lo que hace
este skill, es **convertir lo investigado en Sparks**: no un informe, sino un
puñado de unidades de experiencia situadas a NUESTRO trabajo, avaladas, y
propuestas para que el usuario las firme. La web da *claims sobre el mundo*; un
Spark es *experiencia con respaldo que reemerge cuando me vuelva a hacer
falta*.

## 1. Cuándo usarlo y cuándo no

- **Úsalo** cuando quieras incorporar experiencia ajena (whitepapers, foros,
  docs, benchmarks) al corpus sin llenarlo de paja.
- **No lo uses** para lo que el corpus ya cubre: el Paso 0 lo detecta y te
  ahorra la búsqueda. Si el prior ya responde, no hay nada que investigar.
- **No lo uses** como buscador de respuestas de usar y tirar: si no vas a
  destilar Sparks, un deep-research normal te basta.

## 2. Invariantes (no negociables)

1. **Agnóstico de cliente/modelo.** El núcleo (§3-§6) usa solo tools MCP de SLE
   + web genérica. Nada propietario en la espina. *(Determinismo multimodal del
   ADN de SLE: mismo corpus = mismo comportamiento en cualquier cliente.)*
2. **El corpus es el FILTRO, no el destino del volcado.** Cada hallazgo pasa por
   el corpus antes de entrar. **Interesante ≠ señal.** *(Regla de la casa.)*
3. **Gate de coste.** Antes de cualquier fan-out caro (agentes en paralelo, N
   lecturas), MUESTRA alcance + coste estimado y PIDE OK explícito. Ofrece
   siempre la rama barata. El usuario marca el ritmo también con las
   herramientas caras. *(Preferencia del usuario.)*
4. **Respaldo obligatorio desde el origen.** Un Spark vicario nace avalado o
   no nace (ver §5). Que a posteriori resulte un error es legítimo; nacer sin
   aval, no.
5. **`origin='investigacion-externa'` siempre.** Lo pescado NO es experiencia
   vivida por nosotros: es razonamiento ajeno cacheado (vicario). Pero el VALOR
   del campo es `investigacion-externa`, NO `vicaria`: esa es la clave EXACTA por
   la que agrupa el juez del mecanismo (`getOriginUsefulness`, clase `Stats` en
   `src/Stats.js`, regla #471). Cualquier otro valor huérfana el Spark de su propia medición (§7, juez
   final). «Vicario/a» se queda SOLO en la prosa; el campo lleva
   `investigacion-externa`.
6. **Captura y supersede MANUALES.** El skill PROPONE; el usuario FIRMA. Nada se
   inserta ni se reemplaza sin su OK.

## 3. El flujo (paso 0 + 8 pasos)

El *qué* es fijo; el *cómo* del fan-out (pasos 4-5) es pluggable (§7).

```
   ╔═══════════════════════════════════════════════════════╗
   ║  CORPUS SLE — en el bucle DOS veces:                   ║
   ║   (1) PRIOR (Paso 0): da el norte, dimensiona la carga ║
   ║   (2) FILTRO (Pasos 6-7): criba cada claim (#471)      ║
   ╚═══════════════════════════════════════════════════════╝

   Paso 0  recall(effort=max) ........ el barreno: ¿qué falta?
      │
   Paso 1  Acotar ................... pregunta concreta
      │
   Paso 2  Huecos + CLASIFICAR ...... por sim del prior:
      │                                ≥0.85 CONFIRMAR (0 red)
      │                                0.78  REFRESCAR (1 fuente)
      │                                <0.78 ABRIR (1-2 fuentes/saltos)
      │                                + LEER TERRENO: ¿dónde está el oro de la veta?
      │
   Paso 3  CALIBRE + GATE ⛔ ......... carga = Σ(ABRIR+REFRESCAR)
      │                                → cuánta cuadrilla montar
      │                                → coste estimado → PIDE OK
      │   ───────────── (montas la cuadrilla §7) ─────────────
      ▼
   Pasos 4-5  Buscar + Leer ......... Prospector → Extractor (ancla)
      │
   Paso 6  Verificar (barra §5) ..... Ensayador refuta → pasa el corpus
      │
   Paso 7  Minar + rutear (#471) .... Forjador: molde §4, origin=invest…
      │
   Paso 8  Crítico completitud ...... ¿gaps? → ↺ ronda corta (vuelve a Paso 4)
      │                                parar: sin gaps · 2-3 rondas · k secas
      ▼
   Cierre  FIRMA .................... el usuario; nada se aplica solo
```

**Paso 0 — Pre-vuelo `recall` (gratis, sin red).**
Llama `recall(query="<tema>", effort=max)` (`effort=max` ya enciende
`expand_entities` + render completo: no lo dupliques). Esto fija el
**prior**: qué sabe ya el corpus, con qué Sparks (anota sus ids) y dónde
están los huecos. Es lo que poda el plan y ahorra tokens de red.

**Paso 0-bis — GROUND-TRUTH si el tema toca el MOTOR (cero red, OBLIGATORIO).**
El corpus es una CACHÉ de razonamiento que se PUDRE cuando el código cambia sin
invalidar la entrada: un Spark «X está roto / pendiente / no existe» sobrevive como
verdad mucho después de arreglar X. Por eso, ANTES de clasificar algo como hueco/ABRIR
sobre una capacidad del motor (grafo, recall, decay, schema, hook, instalador…),
reconcilia contra el **TERRENO PROPIO**: grep del código + `CHANGELOG.md` + el roadmap
de pendientes. Si un Spark-prior afirma un defecto o un pendiente del motor, trátalo como
**SOSPECHOSO** hasta verlo en el código vivo. Corolario de disciplina: al shipear un fix,
`supersede` en el mismo acto los Sparks que describían el estado roto. *(Antipatrón #549:
una noche entera de minería + plan para llegar a co-recall «como hueco» cuando ya estaba
construido y acumulando —6ª mesa P0.2—; los Sparks #382/#417 no se habían supersedido al
shipear el fix.)*

**Paso 1 — Acotar.**
Reformula el tema en una pregunta concreta. Si es ambiguo, acláralo con el
usuario antes de seguir.

**Paso 2 — Descomponer en HUECOS del prior + CLASIFICAR.**
Parte la pregunta en 3-5 ángulos. Por cada uno, mira el mejor Spark-prior que lo
toca y clasifícalo por su `sim` (umbrales calibrados del propio corpus, #159/#157):
- **`sim ≥ 0.85` → CONFIRMAR**: el corpus YA lo domina (0.85 = «mismo concepto»).
  NO se investiga; se reserva para `mark_useful` en el Paso 6. ← evita la dinamita de más.
- **`0.78 ≤ sim < 0.85` → REFRESCAR**: relacionado pero no idéntico. 1 fuente, 0 saltos.
- **`sim < 0.78` → ABRIR**: hueco real (bajo el umbral de relevancia). 1-2 fuentes, 1-2 saltos.

Lista los ángulos con su estado explícito.

**Lectura del terreno (acto cero del Prospector, ANTES de buscar):** por cada ángulo
ABRIR/REFRESCAR, declara DÓNDE se deposita el oro de esa veta y por qué (el «olor a
información», *information foraging*). NO fijes la fuente por defecto (no caigas en
arXiv-siempre): léela por veta. El terreno decide dónde prospectar Y afina el calibre.

| Tipo de mena (la pregunta) | Terreno donde el oro es denso |
|---|---|
| Teoría asentada / fundamentos | surveys, papers canónicos |
| Frente de investigación / método nuevo | arXiv reciente, labs, actas de congreso |
| Recién shipeado / tooling | docs de framework, changelogs, releases, eng-blogs del vendor |
| **Experiencia operacional / gotchas** | **GH issues/discussions, post-mortems, HN/Reddit, write-ups «migramos X→Y»** |
| Contestado / en disputa | la disputa misma (donde los expertos discrepan hay oro) |
| Tácito | el nodo denso: la persona/repo/comunidad dueña de la veta → directo |

> **Regla de oro del terreno:** el oro se concentra donde la experiencia está OBLIGADA a
> ser honesta (post-mortems, benchmarks en disputa, migraciones, issues), no donde el
> método se PRESENTA idealizado (papers). Minar solo arXiv trae método, no experiencia.

**Paso 3 — CALIBRE + GATE DE COSTE.**
El calibre NO se echa a ojo: **se deriva del barreno**. La carga = suma SOLO de los
ángulos **ABRIR + REFRESCAR** (los CONFIRMAR no gastan red). Estimación medida, no
optimista — mata el 7× de sobre-coste de la 4ª ronda (#499).

| Calibre | Disparador (Paso 2) | Carga | Coste orden de magnitud |
|---|---|---|---|
| **Barreno seco** | todos los ángulos ≥0.85 | 0 lecturas, solo `mark_useful` | ~1 recall (~3-5k) |
| **Carga ligera** | 1-2 ABRIR/REFRESCAR | 1 fuente/ángulo, 0 saltos, secuencial | ~25-30k |
| **Carga media** | 3 ABRIR | 2 fuentes/ángulo, 1 salto | ~60-90k secuencial |
| **Voladura** | ≥4 ABRIR, multi-fuente, 2-3 saltos | orquestación §7 | ≈45k × nº agentes (#499) |

**Regla de oro (anti-dinamita, ambos sentidos):** el calibre lo fija el hueco medido,
NO la ambición. Si hay 4 huecos de verdad, no hagas «carga ligera» por miedo al coste:
muestra la voladura. Si el prior ya cubre todo, no montes cuadrilla: barreno seco.

**MUESTRA al usuario** el calibre derivado + su coste + la alternativa barata y **pide
OK explícito antes de buscar** *(Invariante 3)*. Regla de estimación (medida, #499): la
vía orquestada (§7) cuesta **~45k tokens POR AGENTE** (cada subagente carga su contexto
+ tools + lecturas); NO extrapolar de la vía secuencial «a ojo» (la 4ª ronda salió 7× —
840k reales / 19 agentes vs 80-120k estimados).

**Pasos 4-5 — Buscar y leer.**
Por cada ángulo: búsqueda web → selecciona las fuentes prometedoras → léelas.
Extrae cada claim con su **ancla**: `Fuente: <URL|path>#<sección/ancla>`. El
*cómo* (paralelo o secuencial) según §7. No encadenes más saltos de los fijados
en el Paso 3.

**Paso 6 — Verificar = barra de respaldo.**
Antes de proponer nada, cada claim debe SUPERAR la barra de §5. Aquí nace el
aval. Un claim que no la supera NO llega a candidato.

**Paso 7 — Minar Sparks + rutear por #471.**
Convierte cada claim avalado en un **candidato** con el molde de §4, y clasifícalo
en una de las tres salidas de §6. Lo que no encaje, **descártalo** (interesante ≠
señal).

**Paso 8 — Crítico de completitud + loop-back (gated).**
Antes de cerrar, audita la checklist del Paso 2 (patrón SEA de FAIR-RAG): ¿qué
ángulos ABRIR cerraron SIN claim que superara la barra, o qué hueco NUEVO destapó la
verificación? Si quedan «remaining gaps» Y el calibre tiene presupuesto → UNA ronda
acotada SOLO sobre ellos (vuelve al Paso 4 con la query reformulada). El crítico es el
AGENTE vía prompt, NUNCA un módulo entrenado (eso violaría cero-LLM; Self-RAG/Stop-RAG
son el antipatrón). **PARAR** cuando: no quedan gaps · 2-3 rondas (rendimientos
decrecientes, FAIR-RAG §5.2.2 + adn-033) · o *k* rondas «secas» (una sin claim nuevo
firmable). El loop-back NO reabre el gate si cabe en el calibre ya aprobado; si lo
excede, vuelve a pedir OK (Invariante 3).

**Cierre — Presentar para firma.**
Entrega la lista de candidatos + las marcas/superseden propuestas. **No apliques
nada solo.** El usuario revisa, ajusta y firma. (Informe largo = subproducto
opcional, no el entregable.)

## 4. El molde del Spark-candidato

Cada candidato se presenta con TODOS estos campos. *(En la versión automatizada
de §7 esto es el `schema` que fuerza la salida y no admite texto libre.)*

| Campo | Qué es | Regla |
|---|---|---|
| `trigger` | La **situación-llave NUESTRA** que lo hará reemerger (no el tema). Escríbelo como la **situación FUTURA en que lo necesitarás** (encoding specificity, Tulving: el cue debe solapar la recuperación futura); test de Matuschak: *«¿en qué contexto querré tropezarme con esto otra vez?»* (corpus #540). | ≤150 chars, atómico. Trocea por DISPARADOR, no por longitud: si no puedes escribir dos triggers genuinamente distintos, es UN Spark, no dos. |
| `lesson` | La regla **+ el antipatrón que evita**. | ≤500 ideal; 501-900 con aviso; >900 casi seguro compendio (trocear). |
| `evidence` | El aval re-visitable. | Formato `Fuente: <URL\|path>#<ancla>`. Obligatorio. |
| `origin` | Procedencia. | Siempre `'investigacion-externa'` — valor EXACTO que agrupa el juez del pulse (NO `vicaria`, que es solo término de prosa). |
| `relacion_471` | Encaje con el prior. | `confirma` \| `contradice` \| `hueco`. |
| `respaldo` | Qué lo avala (ver §5). | Lista de fuentes independientes y/o resultado de la refutación. |
| `topic` / `sector` | Metadatos sugeridos. | ⟨BETA⟩ **Heredar del Spark-prior** con el que casa (Paso 0); si es hueco nuevo, proponer y dejar que el usuario confirme. |

## 5. La barra de respaldo

Criterio mínimo para que un candidato vicario sea **proponible**. Propuesta
recomendada (knob de beta):

- **Hallazgo nuevo o que confirma** → basta UNA de:
  (a) **≥2 fuentes independientes** que coincidan en el claim, **o**
  (b) sobrevivir a **1 refutación adversarial** explícita (intentaste tumbarlo
  con una búsqueda en contra y no pudiste).
- **Hallazgo que CONTRADICE un Spark vivido** (propuesta de `supersede`) →
  **barra más alta: exige (a) Y (b)**. Tumbar experiencia que ya vivimos pesa
  más que añadir conocimiento nuevo.
- **La contra-evidencia de una refutación RE-ENTRA como claim nuevo.** Cuando
  el verificador tumba un claim por desactualización o sobre-alcance, lo que
  encontró para tumbarlo suele ser MEJOR señal que el claim muerto (dato más
  fresco, alcance corregido). Ese hallazgo vuelve al circuito como claim
  propio, con su propia verificación. NO tirar los refutados con su
  contra-evidencia dentro. *(Aprendido en la 4ª ronda: el Ensayador tumbó «Mem0
  no tiene decay» encontrando que Mem0 lanzó Memory Decay en mayo 2026 — el
  mejor Spark del hueco estaba en el ensayo, corpus #504.)*

> ⟨BETA: estos umbrales se tunean con la evidencia de las primeras rondas.
> Si pasan demasiados claims flojos, sube la barra; si se cae señal buena, bájala.⟩

## 6. Las tres salidas (#471)

Rutea cada candidato avalado:

- **Confirma** lo que ya sabemos (casa con un Spark-prior del Paso 0) →
  **NO crear Spark nuevo.** Propón `mark_useful(id_prior, +valor)` para
  reforzarlo. Duplicar es el pecado capital.
- **Contradice** un Spark-prior → Spark nuevo + **`supersede(old, new,
  razón)` PROPUESTO**. Requiere la barra alta de §5.
- **Llena un hueco** del roadmap/corpus (el prior no lo tenía) → Spark nuevo,
  con trigger situado a nuestro trabajo y ancla.
- **Lo demás → DESCARTAR.** Aunque sea interesante. No es señal para nosotros.

## 7. La cuadrilla: roles de ejecución + reglas de medición

Para ser agnóstico, el skill NO define agentes: define **ROLES con contrato
medible**. El "agente" es lo que cada cliente tenga (Claude Code: `Workflow`
con `agent({schema})`; Gemini: sus sub-tareas; un modelo local: él mismo
interpretando los roles en SECUENCIA con el sombrero cambiado). El protocolo
fija qué entrega cada rol y cómo se mide; el cliente decide el paralelismo.

| Rol | Entrada | Entrega | Regla de medición (mecánica, sin juicio LLM) |
|---|---|---|---|
| **Prospector** (1/ángulo) | Un hueco del Paso 2 + mandos del gate | **ACTO CERO: declara el TERRENO** (mena + dónde está densa + por qué, mapa §3) → luego fuentes candidatas: URL + 1 línea de por qué promete | Terreno declarado ANTES de buscar (no default a arXiv). Dentro del tope; fuente sin justificación no cuenta. Solo prospecta, no lee a fondo. |
| **Extractor** (1/fuente) | Una fuente | Claims, cada uno con ancla `Fuente: <URL\|path>#<sección>` | Claim sin ancla = inválido por LINT (regex, no juicio). |
| **Ensayador** (1/claim) | SOLO el claim + ancla — **NUNCA el contexto del Extractor** (independencia generador/verificador; en secuencial: turno limpio) | Refutado sí/no + contra-evidencia (o constancia de haberla buscado) | Debe BUSCAR en contra (≥1 búsqueda adversarial), no opinar. |
| **Forjador** (claims que superan el ensayo) | Claims avalados + el prior del Paso 0 (este rol SÍ ve el corpus) | Candidatos en el molde §4, ruteados por §6 | Lint del molde: trigger ≤150 situado, lesson en banda con antipatrón, `relacion_471` válida, respaldo declarado. Campo vacío = rechazo mecánico. En `Workflow`, el molde ES el `schema`. |
| **Crítico de completitud** (1/ronda, tras Paso 7) | La checklist del Paso 2 + los claims firmables de la ronda | «Remaining gaps» (ángulos ABRIR sin claim sobre la barra) + decisión seguir/parar | Mecánica: gap = ángulo ABRIR con 0 claims sobre la barra. Parar a 2-3 rondas o *k* secas. Es el AGENTE (prompt), no módulo entrenado. |
| **El usuario** | Candidatos | Firma / devuelve a revisión | NO automatizable. |

> **Dedup pre-chequeado por el Forjador (mensaje):** antes de presentar un
> candidato, `recall(query=<trigger propuesto>)`; si hay vecino ≥0.85 en el mismo
> topic, **pre-asigna** `related_to:<id>` (átomo distinto emparentado) o
> `supersedes:<id>` (si refina) en la ficha — no dejes que el aviso de
> casi-duplicado salte en plena firma. *(Regla de hoy 2026-06-13: C1/C2 rebotaron
> los dos en el detector mismo-topic y hubo que elegir `related_to` a mano; #446.)*

**Lo que el orquestador NUNCA delega**: el Paso 0 (prior), el gate de coste
(Invariante 3, ANTES de soltar la cuadrilla) y la presentación al usuario.

**Medición de la RONDA entera** (post-hoc, por ronda):

1. **Tasa de ensayo** = claims que superan la barra / claims extraídos. ~100% →
   el Ensayador no descarta nada (subir barra §5); ~0% → los Prospectores traen paja.
2. **Tasa de firma** = candidatos firmados / propuestos (precisión percibida).
3. **Juez final**: tasa-útil por `origin=investigacion-externa` en el pulse
   (cableada en 0.24.0). Si los Sparks vicarios no reemergen útiles, la
   cuadrilla trabaja bien pero no acierta.

## 8. Modo BETA y qué estamos midiendo

Esta primera versión corre **manual**: el modelo hace búsquedas y lecturas en
línea, sin enjambre. Config manual; automatizar (§7) cuando el molde esté
validado.

- **Tema de estreno auditable: RRF (Reciprocal Rank Fusion).** Lo dominamos
  (está en el corpus con números cerrados), así que SOMOS la verdad-terreno:
  podemos comprobar de un vistazo si el skill confirma lo que sabemos, intenta
  duplicarlo, o alucina.
- **Las 3 incógnitas a MEDIR en la primera ronda** (no afirmar de antemano):
  ¿el cuello de la calidad está en el **briefing+molde**, en el **respaldo**, o
  en la **proyección** claim genérico → trigger situado? La ronda lo dirá.

## 9. Pendientes / mejoras aparcadas

- **Fan-out multilingüe en el Paso 4** (aparcado 2026-06-12). Poder buscar en el
  idioma que más interese a la investigación, no solo en el de trabajo. Razón
  por la que importa: la búsqueda web (`WebSearch`) es léxica y **pondera el
  idioma de la query** — una sola query en inglés rara vez aflora fuentes en
  japonés/alemán, aunque sean más relevantes (a diferencia de la búsqueda
  semántica/vectorial, que SÍ es agnóstica de idioma, como el `recall` interno
  de SLE con e5-large). La leer/minar SÍ es agnóstica: el cuello es el
  DESCUBRIMIENTO, no la lectura. Diseño propuesto: una query POR idioma, en
  paralelo (mismo tiempo, más tokens), y unificar a es_ES. Coste real = nº de
  LECTURAS nuevas que superen la barra de respaldo, no nº de búsquedas. Entra en
  el gate de coste (Invariante 3). Regla de selección de idioma: lo elige el
  HUECO (dónde viven las mejores fuentes), no nuestro idioma de trabajo; los
  Sparks SIEMPRE se redactan en es_ES.
- **Bucle recursivo de re-minería** (Hilo 1, PRÓXIMA MINERÍA — apuntado 2026-06-13).
  El skill es de UNA pasada; falta *loop-back*: tras el Paso 7, un crítico de
  completitud mira ángulos ABRIR que volvieron finos o huecos nuevos que destapó la
  verificación y, si el calibre tiene presupuesto, lanza UNA ronda corta solo sobre
  ese hueco; parar tras *k* rondas secas (loop-until-dry). A MINAR ANTES de construir
  (evidencia-vs-profilaxis): ¿la literatura iterativa (ITER-RETGEN/FLARE/FAIR-RAG) da
  un bucle controlado compatible con cero-LLM y con el calibre, o es todo
  LLM-en-el-loop? Evidencia parcial: en la 1ª prueba (2026-06-13) el ángulo A volvió
  fino y no hubo 2ª ronda; el cuello fue COBERTURA, no molde/respaldo/proyección.
- **Mensaje adaptado al estado del ángulo** (Hilo 3, APARCADO 2026-06-13). El Ensayador
  de un CONFIRMAR como refutador más estricto; el Extractor de un ABRIR con red más
  ancha. NO entra todavía: es profilaxis — ninguna ronda ha fallado aún por mensaje
  uniforme. Disparador para activarlo: una regen donde el mensaje genérico deje pasar
  paja en un CONFIRMAR o estreche de más un ABRIR.
