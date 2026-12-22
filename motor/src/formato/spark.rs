//! Render de Sparks para el contexto del agente (porte de `src/formatters/SparkFormatter.js`,
//! la parte de Sparks; las secciones de puentes y de la Colmena viven en [`super::colmena`]).
//!
//! Es la salida del recall: el bloque Markdown que el hook inyecta al arrancar un turno y el que
//! devuelve la herramienta `recall`. Todo es texto determinista, así que se verifica byte a byte
//! contra Node.
//!
//! Render adaptativo de DOS modos, sin estados intermedios:
//! - FULL: lecciones enteras. Aplica si el bloque cabe en `bytes_objetivo`.
//! - INDEX: índice navegable con cabecera y trigger ÍNTEGRO de cada Spark.
//!
//! GARANTÍA DE CERO PÉRDIDA: ningún nivel trunca texto. `full` lleva todo; `index` y `stub` llevan
//! el trigger ÍNTEGRO, que es la llave para recuperar la lección entera bajo demanda
//! (`recall(query=<trigger>, top_k=1)` da similitud ~1,0 porque el trigger es lo que se embebe).
//!
//! El reloj NO se lee aquí: quien llama pasa `ahora_ms`. Node llamaba a `Date.now()` dentro de
//! cada render, lo que hacía imposible probar la frescura sin falsear el reloj.
//!
//! Divergencias aceptadas: (1) las funciones de HORA LOCAL de Node (`fechaCortaLocal` y
//! `horaLocal`) no viven aquí sino en `compat_js::hora_local`, con la zona explícita. (2) El recorte del trigger de la cadena de supersede cuenta
//! unidades UTF-16 como `slice` pero nunca parte una pareja de sustitutos (decisión D-6). (3)
//! Donde Node lanzaría un `TypeError` (un Spark con `score` y sin `similarity`) se pinta `—`.
//!
//! Puerta pública: [`Spark`], [`ParametrosFormato`], [`OpcionesRender`], [`render_bloque`],
//! [`render_completo`], [`render_indice`], [`planificar_niveles`], [`fecha_corta`],
//! [`construir_cabecera`], [`pie_de_pendiente`], [`linea_de_supersede`], [`icono_de_frescura`],
//! [`huele_a_podrido`], [`detectar_pares_de_refinamiento`], [`desempate_por_fecha`].

use super::agenda::{linea_de_condicion, orden_de_cierre};
use crate::almacen::modelo::TIPO_PENDIENTE;
use crate::almacen::IdMemoria;
use crate::compat_js::{a_fijo_js, cortar_utf16, iso_desde_ms, longitud_utf16};
use crate::config::Config;
use std::collections::HashSet;

const MS_POR_DIA: f64 = 1000.0 * 60.0 * 60.0 * 24.0;

/// Una entrada de la cadena de supersede de un Spark.
#[derive(Debug, Clone, PartialEq)]
pub struct NodoDeCadena {
    /// Id del Spark.
    pub id: IdMemoria,
    /// ¿Es el Spark que apareció en el recall?
    pub es_el_resultado: bool,
    /// ¿Es la cabeza viva de la cadena?
    pub es_cabeza: bool,
}

/// Cadena de supersede a la que pertenece un Spark.
#[derive(Debug, Clone, PartialEq)]
pub struct CadenaDeSupersede {
    /// Eslabones, del más antiguo al más nuevo.
    pub cadena: Vec<NodoDeCadena>,
    /// Trigger de la cabeza viva.
    pub trigger_de_cabeza: Option<String>,
    /// ¿Este Spark está sustituido por otro?
    pub esta_superado: bool,
    /// Id de la cabeza viva.
    pub id_de_cabeza: Option<IdMemoria>,
}

/// Un resultado del recall tal como lo necesita el render.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Spark {
    /// Id de la memoria (ausente en resultados que no son del corpus local).
    pub id: Option<IdMemoria>,
    /// Trigger íntegro.
    pub trigger: String,
    /// Lección entera.
    pub leccion: String,
    /// Evidencia.
    pub evidencia: Option<String>,
    /// Topic.
    pub topic: Option<String>,
    /// Ámbito de proyecto.
    pub ambito: Option<String>,
    /// Similitud con la consulta.
    pub similitud: Option<f64>,
    /// Puntuación combinada.
    pub puntuacion: Option<f64>,
    /// Creación en milisegundos desde la época.
    pub creado_en: f64,
    /// Creación como texto ISO-8601.
    pub creado_en_iso: String,
    /// Última vez que salió en un recall.
    pub ultimo_recall: Option<f64>,
    /// Última vez que se marcó útil.
    pub ultimo_util: Option<f64>,
    /// Volatilidad (0 atemporal, 1 estado puro).
    pub volatilidad: Option<f64>,
    /// Canal por el que llegó (`entity_expansion`, `semantic_expansion` o el primario).
    pub alcanzado_por: Option<String>,
    /// Entidad puente de una expansión por grafo.
    pub entidad_puente: Option<String>,
    /// Similitud de la arista de una expansión semántica.
    pub similitud_puente: Option<f64>,
    /// Tipo de memoria (`prospective` = pendiente).
    pub tipo: Option<String>,
    /// Vencimiento de una pendiente, en milisegundos desde la época.
    pub vence_en: Option<f64>,
    /// Condición con la que toca una pendiente.
    pub condicion: Option<String>,
    /// Pendiente que tiene que cerrarse antes que esta.
    pub esperando_a: Option<IdMemoria>,
    /// Cadena de supersede.
    pub supersede: Option<CadenaDeSupersede>,
}

/// Parámetros de formato que Node leía del entorno al cargar el módulo.
///
/// Son `f64` (el `Number` de JavaScript) a propósito: una variable con basura da `NaN` y con
/// `NaN` las comparaciones de frescura caen en la rama «vieja», igual que en Node.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParametrosFormato {
    /// Tamaño en bytes a partir del cual el bloque pasa a índice.
    pub bytes_objetivo: f64,
    /// Días por debajo de los cuales un Spark es «fresco» (✓).
    pub dias_frescos: f64,
    /// Días a partir de los cuales un Spark es «viejo» (⚠).
    pub dias_viejos: f64,
    /// Diferencia máxima de similitud para sospechar de un refinamiento no enlazado.
    pub delta_sim_refinamiento: f64,
    /// Días mínimos entre dos Sparks para sospechar de un refinamiento.
    pub dias_min_refinamiento: f64,
    /// Diferencia de puntuación por debajo de la cual desempata la fecha.
    pub delta_desempate: f64,
    /// Días sin confirmar a partir de los cuales un Spark de estado huele (🦨).
    pub dias_de_olor: f64,
    /// Volatilidad mínima para que un Spark sea «de estado».
    pub volatilidad_de_olor: f64,
}

impl ParametrosFormato {
    /// Lee los parámetros del entorno por el lector único ([`Config::numero`]): cada uno es el valor
    /// del `.env` si el catálogo lo admite (tipo y rango de los diales del hook) o, ausente o no
    /// válido, su valor por defecto, con aviso. Node leía con `parseX(env || 'defecto')`, así que
    /// `"30abc"` valía 30 y un valor fuera de rango se obedecía (D-731).
    pub fn desde_config(config: &Config) -> Self {
        let n = |clave: &str, defecto: f64| config.numero(clave).unwrap_or(defecto);
        ParametrosFormato {
            bytes_objetivo: n("MCP_MEMORY_HOOK_TARGET_BYTES", 9000.0),
            dias_frescos: n("MCP_MEMORY_HOOK_FRESH_DAYS", 30.0),
            dias_viejos: n("MCP_MEMORY_HOOK_STALE_DAYS", 180.0),
            delta_sim_refinamiento: n("MCP_MEMORY_HOOK_REFINE_SIM_DELTA", 0.05),
            dias_min_refinamiento: n("MCP_MEMORY_HOOK_REFINE_DAYS_MIN", 1.0),
            delta_desempate: n("MCP_MEMORY_HOOK_TIEBREAK_SCORE_DELTA", 0.01),
            dias_de_olor: n("MCP_MEMORY_HOOK_STALE_SMELL_DAYS", 90.0),
            volatilidad_de_olor: n("MCP_MEMORY_HOOK_STALE_SMELL_VOLATILITY", 0.5),
        }
    }
}

/// Nota explicativa del 🦨 (una sola vez: la pintan el render completo y el de índice).
const NOTA_DE_OLOR: &str = "> **🦨 Estado sin confirmar vigente**: los Sparks con 🦨 son de ESTADO (volatility alta) y llevan tiempo sin que se confirme su vigencia (`mark_useful`). El corpus es una caché que se pudre: VERIFICA contra código/CHANGELOG/realidad antes de fiarte (adn-034). Si sigue vigente, `mark_useful` lo refresca y deja de oler; si caducó, propón `supersede`.";

/// Nivel de render de un Spark dentro del lote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nivel {
    /// Trigger, lección (y evidencia en modo agente).
    Completo,
    /// Solo cabecera y trigger íntegro.
    Indice,
    /// Ya servido completo antes en esta sesión: cabecera y trigger.
    Servido,
}

impl Nivel {
    /// El nombre del nivel en el plan de Node (`planTiers`), el que viaja al canario.
    pub fn nombre(self) -> &'static str {
        match self {
            Nivel::Completo => "full",
            Nivel::Indice => "index",
            Nivel::Servido => "stub",
        }
    }
}

/// Banda de similitud anclada al primer resultado que limita los Sparks completos.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Banda {
    /// Ancho de la banda (una diferencia).
    pub delta: f64,
    /// Suelo absoluto; `None` = sin suelo.
    pub suelo: Option<f64>,
}

/// Reparto «entero o índice» por la nota del reordenador (cross-encoder) en vez de por posición.
///
/// El reordenador NO descarta nada: solo decide la FORMA. Un resultado llega entero si es el
/// primero (el primero que no esté ya servido en la sesión) o su nota alcanza `umbral`; el que no tiene nota (cola que el reordenador no lee,
/// expansiones por el grafo) llega como índice. La regla vive en el planificador de niveles y la
/// nota se la da quien la tiene (el reordenador): nadie la recalcula.
#[derive(Debug, Clone, Copy)]
pub struct RepartoPorNota<'a> {
    /// Nota del reordenador de cada Spark, en su orden (`None` = sin puntuar). Si es más corta que
    /// los Sparks, los que faltan cuentan como sin nota.
    pub notas: &'a [Option<f64>],
    /// Nota mínima, en [0, 1], para llegar entero sin ser el primero.
    pub umbral: f64,
}

/// Opciones de render.
#[derive(Debug, Clone, Copy, Default)]
pub struct OpcionesRender<'a> {
    /// Modo agente (`recall()` manual): añade `#id`, la línea `E:` y el ámbito, y FUERZA el modo
    /// completo. El hook no lo pasa y su salida no cambia.
    pub detallado: bool,
    /// Solo con `detallado`: render ESCALONADO, los primeros N Sparks no servidos van completos y
    /// la cola en índice. `None` o 0 = sin escalonado.
    pub limite_completos: Option<u32>,
    /// Solo con `detallado`: ids ya servidos completos antes en esta sesión; llegan como stub.
    pub servidos: Option<&'a HashSet<IdMemoria>>,
    /// Solo con `detallado`: omite el párrafo explicativo fijo (ya enviado en un recall previo).
    pub cabecera_compacta: bool,
    /// Plan precalculado con [`planificar_niveles`] (evita divergencias cuando quien llama
    /// necesita el plan para registrar qué ids viajaron completos).
    pub niveles: Option<&'a [Nivel]>,
    /// Corte adaptativo por banda de similitud.
    pub banda: Option<Banda>,
    /// Solo con `limite_completos` > 0: reparto por nota del reordenador. Con él, el límite pasa de
    /// cuota posicional a TECHO de completos y la banda no se aplica (una sola regla decide la
    /// forma). `None` = reparto por posición de siempre.
    pub reparto: Option<RepartoPorNota<'a>>,
}

/// Renderiza el bloque que se inyecta al contexto: modo completo y, si no cabe en
/// `bytes_objetivo` (solo en el camino del hook), índice navegable. El modo agente fuerza el
/// completo: pidió el recall a propósito y quiere lección y evidencia enteras.
pub fn render_bloque(
    sparks: &[Spark],
    opciones: &OpcionesRender,
    p: &ParametrosFormato,
    ahora_ms: f64,
) -> String {
    if opciones.detallado {
        return render_completo(sparks, opciones, p, ahora_ms);
    }
    let completo = render_completo(sparks, &OpcionesRender::default(), p, ahora_ms);
    if completo.len() as f64 <= p.bytes_objetivo {
        return completo;
    }
    render_indice(sparks, &OpcionesRender::default(), p, ahora_ms)
}

/// Asigna nivel de render a cada Spark del lote (pura, sin estado).
///
/// En orden de decisión por Spark: `Servido` si su id está en `servidos`; `Completo` si quedan
/// huecos del cupo `limite_completos` (los stubs no lo consumen, así el cupo se gasta solo en
/// Sparks frescos) Y, si hay banda, su similitud entra en ella; `Indice` en otro caso.
///
/// Render ADAPTATIVO: con banda, el cupo pasa de CUOTA posicional a TECHO, y viaja completo solo
/// quien cumple `sim >= max(sim_top1 - delta, suelo)`. Consulta con ganador claro y cola plana:
/// 1-2 completos; consulta ambigua con candidatos pegados: el cupo entero. La banda es RELATIVA al
/// primer resultado, nunca buckets de origen fijo (bajo la anisotropía de e5 los buckets fijos
/// parten vecinos casi idénticos). Un resultado sin similitud numérica no califica para la banda.
///
/// Reparto POR NOTA (`opciones.reparto`): completo ⇔ primero no servido o nota >= umbral, y el límite es techo
/// (nunca más completos que él). Sustituye a la banda: dos reglas de forma sobre el mismo resultado
/// serían una bifurcación. El orden de los Sparks no cambia, solo su forma.
pub fn planificar_niveles(sparks: &[Spark], opciones: &OpcionesRender) -> Vec<Nivel> {
    let limite = opciones
        .limite_completos
        .filter(|l| *l > 0)
        .map_or(usize::MAX, |l| l as usize);
    let banda_min = opciones.banda.filter(|b| b.delta.is_finite()).map(|b| {
        let mut sim_top = f64::NEG_INFINITY;
        for s in sparks {
            if let Some(x) = s.similitud {
                if x > sim_top {
                    sim_top = x;
                }
            }
        }
        let suelo = b
            .suelo
            .filter(|f| f.is_finite())
            .unwrap_or(f64::NEG_INFINITY);
        (sim_top - b.delta).max(suelo)
    });
    let mut usados = 0usize;
    // «El primero llega siempre entero» se aplica al primer resultado que NO esté ya servido: uno
    // servido vuelve como recordatorio corto y no es lo que el cliente va a leer entero; si
    // gastara la garantía en la posición 1, el primer resultado fresco tendría que ganarse su
    // nota como cualquier otro y podría no llegar ninguno entero.
    let mut primero_fresco_visto = false;
    sparks
        .iter()
        .enumerate()
        .map(|(i, s)| {
            if let (Some(servidos), Some(id)) = (opciones.servidos, s.id) {
                if servidos.contains(&id) {
                    return Nivel::Servido;
                }
            }
            let es_primero_fresco = !std::mem::replace(&mut primero_fresco_visto, true);
            let en_banda = match (opciones.reparto, banda_min) {
                // `>=` con NaN da falso: una nota rota nunca promueve a entero.
                (Some(r), _) => {
                    es_primero_fresco
                        || r.notas
                            .get(i)
                            .copied()
                            .flatten()
                            .is_some_and(|n| n >= r.umbral)
                }
                (None, None) => true,
                (None, Some(min)) => s.similitud.is_some_and(|x| x >= min),
            };
            if usados < limite && en_banda {
                usados += 1;
                Nivel::Completo
            } else {
                Nivel::Indice
            }
        })
        .collect()
}

/// ¿Alguna puntuación combinada difiere de la similitud? (cambia la leyenda de la cabecera y el
/// formato de cada línea).
fn usa_puntuacion(sparks: &[Spark]) -> bool {
    sparks.iter().any(|s| match (s.puntuacion, s.similitud) {
        (Some(p), Some(x)) => (p - x).abs() > 1e-6,
        _ => false,
    })
}

fn plural(n: usize, singular: &str, plural: &str) -> String {
    (if n == 1 { singular } else { plural }).to_string()
}

/// Modo COMPLETO: cabecera y, por cada Spark, líneas `T:` y `L:` con sus metadatos.
pub fn render_completo(
    sparks: &[Spark],
    opciones: &OpcionesRender,
    p: &ParametrosFormato,
    ahora_ms: f64,
) -> String {
    let detallado = opciones.detallado;
    let mut lineas: Vec<String> = Vec::new();
    let n = sparks.len();
    let con_puntuacion = usa_puntuacion(sparks);
    let marcados = detectar_pares_de_refinamiento(sparks, p);

    // Niveles SOLO en modo agente: el camino del hook ni los calcula, así que es idéntico.
    let escalonado = detallado
        && (opciones.limite_completos.is_some_and(|l| l > 0) || opciones.servidos.is_some());
    let calculados;
    let niveles: Option<&[Nivel]> = if escalonado {
        Some(match opciones.niveles {
            Some(n) => n,
            None => {
                calculados = planificar_niveles(sparks, opciones);
                &calculados
            }
        })
    } else {
        None
    };
    let hay_servidos = niveles.is_some_and(|ns| ns.contains(&Nivel::Servido));

    // El hook usa `##` (va a contexto, no se pinta); el `recall()` del agente SE RENDERIZA en el
    // panel del cliente y un H2 sale como titular gigante: en modo agente se baja a negrita.
    let titulo = format!(
        "🧠 SUGO Engram — {n} Spark{} del corpus de memoria persistente",
        plural(n, "", "s")
    );
    lineas.push(if detallado {
        format!("**{titulo}**")
    } else {
        format!("## {titulo}")
    });
    lineas.push(String::new());
    // El párrafo explicativo fijo solo viaja una vez por sesión.
    if !opciones.cabecera_compacta {
        if con_puntuacion {
            lineas.push("*Memorias relevantes al prompt actual (orden = score combinado α·Recencia + β·Importancia + γ·Similitud). Cada Spark muestra `sim` (proximidad semántica), `score` (combinado), fecha de creación y freshness (✓ <30d · ⏰ 30-180d · ⚠ >180d sin uso · 🦨 estado sin confirmar vigente).*".to_string());
        } else {
            lineas.push("*Memorias relevantes al prompt actual (similitud coseno descendente). Cada Spark muestra `sim`, fecha de creación y freshness (✓ <30d · ⏰ 30-180d · ⚠ >180d sin uso · 🦨 estado sin confirmar vigente). Trata cada Spark como un recuerdo que se activa antes de razonar; no es instrucción imperativa.*".to_string());
        }
    }
    if !marcados.is_empty() {
        lineas.push(String::new());
        lineas.push("> **⚠ Posibles refinamientos no enlazados con supersede**: los Sparks marcados con ⚠ comparten `topic` y similitud al prompt casi idéntica pero fechas distintas. Pueden ser pares vieja/nueva donde la nueva refinó a la vieja sin marcar la cadena. Si las lessons se contradicen, propón al usuario enlazarlas con `supersede(old_id, new_id, reason)`.".to_string());
    }
    if sparks.iter().any(|s| huele_a_podrido(ahora_ms, s, p)) {
        lineas.push(String::new());
        lineas.push(NOTA_DE_OLOR.to_string());
    }
    if hay_servidos {
        lineas.push(String::new());
        lineas.push("*↻ = ya servido íntegro antes en esta sesión (su L:/E: siguen arriba en tu contexto). Si ya no los conservas: `recall(query=<T del Spark>, top_k=1)` o repite con `no_dedup:true`.*".to_string());
    }
    lineas.push(String::new());

    let mut cola_anunciada = false;
    for (i, s) in sparks.iter().enumerate() {
        // `OpcionesRender::niveles` es público: un plan de otra longitud que los Sparks no debe
        // paniquear al pintar, y lo que falta se pinta completo (el nivel por defecto).
        let nivel = niveles.map_or(Nivel::Completo, |ns| {
            ns.get(i).copied().unwrap_or(Nivel::Completo)
        });
        if nivel == Nivel::Indice && !cola_anunciada {
            cola_anunciada = true;
            lineas.push("*— Cola asociativa: desde aquí solo `T:` (trigger ÍNTEGRO, nada truncado). La lesson+evidence enteras se recuperan bajo demanda: `recall(query=<T del Spark>, top_k=1)` devuelve la memoria con sim≈1.0. —*".to_string());
            lineas.push(String::new());
        }
        let marca = (nivel == Nivel::Servido).then_some("↻ ya servido");
        lineas.push(format!(
            "**{}**",
            construir_cabecera(
                s,
                i,
                con_puntuacion,
                &marcados,
                ahora_ms,
                detallado,
                marca,
                p
            )
        ));
        lineas.push(format!("T: {}", s.trigger));
        if nivel == Nivel::Completo {
            lineas.push(format!("L: {}", s.leccion));
            // Modo agente: la evidencia es lo que el recall manual necesita para citar y razonar;
            // el hook la omite por bytes (de ahí la puerta del modo detallado).
            if detallado {
                if let Some(e) = s.evidencia.as_deref().filter(|e| !e.is_empty()) {
                    lineas.push(format!("E: {e}"));
                }
            }
        }
        if let Some(sup) = linea_de_supersede(s) {
            lineas.push(sup);
        }
        if let Some(pend) = pie_de_pendiente(s) {
            lineas.push(pend);
        }
        lineas.push(String::new());
    }
    lineas.join("\n")
}

/// Modo ÍNDICE: cuando el modo completo excedería el límite. Cada entrada lleva su cabecera y el
/// trigger ÍNTEGRO, sin la lección.
pub fn render_indice(
    sparks: &[Spark],
    opciones: &OpcionesRender,
    p: &ParametrosFormato,
    ahora_ms: f64,
) -> String {
    let detallado = opciones.detallado;
    let mut lineas: Vec<String> = Vec::new();
    let n = sparks.len();
    let con_puntuacion = usa_puntuacion(sparks);
    let marcados = detectar_pares_de_refinamiento(sparks, p);

    lineas.push(format!(
        "## 🧠 SUGO Engram — {n} Sparks relevantes (índice navegable)"
    ));
    lineas.push(String::new());
    lineas.push("*El batch completo excede el tamaño que cabe automáticamente en el contexto del cliente. En lugar de truncar o descartar, este índice presenta el `trigger` ÍNTEGRO de cada Spark como llave de acceso. La `lesson` se recupera bajo demanda — para leer la entera de cualquier Spark, llama `recall(query=<trigger del Spark N>, top_k=1)`. El trigger es lo que el indexer embebe en el corpus, así que el match devuelve la memoria con sim≈1.0.*".to_string());
    if !marcados.is_empty() {
        lineas.push(String::new());
        lineas.push("> **⚠ Posibles refinamientos no enlazados con supersede**: los Sparks marcados con ⚠ comparten `topic` y similitud al prompt casi idéntica pero fechas distintas. Si al expandir las lessons resultan contradictorias, propón al usuario enlazarlas con `supersede(old_id, new_id, reason)`.".to_string());
    }
    if sparks.iter().any(|s| huele_a_podrido(ahora_ms, s, p)) {
        lineas.push(String::new());
        lineas.push(NOTA_DE_OLOR.to_string());
    }
    lineas.push(String::new());
    for (i, s) in sparks.iter().enumerate() {
        lineas.push(format!(
            "**{}**",
            construir_cabecera(
                s,
                i,
                con_puntuacion,
                &marcados,
                ahora_ms,
                detallado,
                None,
                p
            )
        ));
        lineas.push(format!("T: {}", s.trigger));
        if let Some(sup) = linea_de_supersede(s) {
            lineas.push(sup);
        }
        if let Some(pend) = pie_de_pendiente(s) {
            lineas.push(pend);
        }
        lineas.push(String::new());
    }
    lineas.join("\n")
}

/// Fecha corta `YYYY-MM-DD HH:MM` (UTC) de un instante en milisegundos desde la época.
///
/// Fuente ÚNICA del formato corto de fecha en UTC (`fechaCorta`): renders de Sparks e índice de
/// slots de handoff. UTC a propósito, como el resto de renders (mezclar zonas en el mismo bloque
/// haría incomparables las fechas). El texto de agenda que el usuario compara con su reloj
/// (pendientes, avisos) va en hora local: `compat_js::fecha_corta_local`.
pub fn fecha_corta(ms: i64) -> String {
    iso_desde_ms(ms)
        .chars()
        .take(16)
        .collect::<String>()
        .replacen('T', " ", 1)
}

/// Línea de cabecera (entre corchetes) de un Spark: similitud o puntuación, fecha, icono de
/// frescura, marca de refinamiento, topic y marca de pendiente.
///
/// `sector` salió del meta en la 3.18.0 de Node (etiqueta sin papel en el motor que quemaba
/// contexto en cada render). En modo agente el ámbito sí entra (el hook lo omite por bytes).
#[expect(
    clippy::too_many_arguments,
    reason = "cada argumento es un dato independiente del render; agruparlos solo movería la lista a una estructura de un único uso"
)]
pub fn construir_cabecera(
    s: &Spark,
    indice: usize,
    con_puntuacion: bool,
    marcados: &HashSet<Option<IdMemoria>>,
    ahora_ms: f64,
    detallado: bool,
    marca: Option<&str>,
    p: &ParametrosFormato,
) -> String {
    let meta = [
        s.topic.as_deref(),
        if detallado { s.ambito.as_deref() } else { None },
    ]
    .iter()
    .flatten()
    .filter(|t| !t.is_empty())
    .copied()
    .collect::<Vec<_>>()
    .join(" · ");
    let sim3 = |x: Option<f64>| x.map_or_else(|| "—".to_string(), |v| a_fijo_js(v, 3));
    let parte_de_puntuacion = match s.alcanzado_por.as_deref() {
        Some("entity_expansion") => {
            let pista = s
                .similitud
                .map_or_else(String::new, |v| format!(" · sim {}", a_fijo_js(v, 3)));
            let entidad = s
                .entidad_puente
                .as_deref()
                .filter(|e| !e.is_empty())
                .unwrap_or("entidad");
            format!(" · ↳ vía {entidad}{pista}")
        }
        // Rama gemela (4.1.0): el puente no es una entidad compartida sino la similitud
        // trigger-trigger de la arista semántica; se pinta con 2 decimales.
        Some("semantic_expansion") => format!(
            " · ↳ vía similitud {}",
            s.similitud_puente
                .map_or_else(|| "—".to_string(), |v| a_fijo_js(v, 2))
        ),
        _ => match (con_puntuacion, s.puntuacion) {
            (true, Some(pu)) => {
                format!(" · sim {} · score {}", sim3(s.similitud), a_fijo_js(pu, 3))
            }
            _ => format!(" · sim {}", sim3(s.similitud)),
        },
    };
    let fecha: String = {
        let recortada = cortar_utf16(&s.creado_en_iso, 0, 19);
        recortada.replacen('T', " ", 1)
    };
    let parte_de_fecha = format!(" · {fecha} {}", icono_de_frescura(ahora_ms, s, p));
    let marca_de_refinamiento = if marcados.contains(&s.id) { " ⚠" } else { "" };
    // `#id` solo en modo agente: lo necesita para citar, `mark_useful` y `supersede`.
    let parte_de_id = match (detallado, s.id) {
        (true, Some(id)) => format!(" · #{id}"),
        _ => String::new(),
    };
    let parte_de_marca = marca.map_or_else(String::new, |m| format!(" · {m}"));
    // Memoria prospectiva: una pendiente que aflora en recall no es un recuerdo de experiencia
    // sino una intención diferida; se marca 📋 PENDIENTE y, si vence en el pasado, ⏰ vencida.
    let parte_de_pendiente = if s.tipo.as_deref() == Some(TIPO_PENDIENTE) {
        let vencida = s.vence_en.is_some_and(|v| v <= ahora_ms);
        format!(
            " · 📋 PENDIENTE{}",
            if vencida { " ⏰ vencida" } else { "" }
        )
    } else {
        String::new()
    };
    let meta_texto = if meta.is_empty() {
        String::new()
    } else {
        format!(" · {meta}")
    };
    format!(
        "[{}{parte_de_id}{parte_de_puntuacion}{parte_de_fecha}{marca_de_refinamiento}{meta_texto}{parte_de_marca}{parte_de_pendiente}]",
        indice + 1
    )
}

/// Pie de una pendiente que aflora en recall: al cumplirla debe cerrarse EN EL MISMO TURNO (una
/// pendiente cumplida sin cerrar es un error de comisión: el siguiente agente la re-ejecuta). Delante
/// va lo que falta para que toque.
pub fn pie_de_pendiente(s: &Spark) -> Option<String> {
    match (s.tipo.as_deref(), s.id) {
        (Some(TIPO_PENDIENTE), Some(id)) => {
            let condicion = s.condicion.as_deref().map(linea_de_condicion);
            let espera = s.esperando_a.map(|a| format!("después de #{a}"));
            let partes: Vec<String> = [condicion, espera, Some(orden_de_cierre(id))]
                .into_iter()
                .flatten()
                .collect();
            Some(format!("→ {}", partes.join(" · ")))
        }
        _ => None,
    }
}

/// Línea de supersede si el Spark pertenece a una cadena evolutiva: el historial hacia atrás y la
/// versión viva actual.
pub fn linea_de_supersede(s: &Spark) -> Option<String> {
    let sc = s.supersede.as_ref().filter(|c| c.cadena.len() >= 2)?;
    let camino = sc
        .cadena
        .iter()
        .map(|n| {
            format!(
                "#{}{}{}",
                n.id,
                if n.es_el_resultado { "(aquí)" } else { "" },
                if n.es_cabeza { "✦" } else { "" }
            )
        })
        .collect::<Vec<_>>()
        .join(" → ");
    let ht = sc
        .trigger_de_cabeza
        .as_deref()
        .filter(|t| !t.is_empty())
        .map(|t| {
            format!(
                "{}{}",
                cortar_utf16(t, 0, 70),
                if longitud_utf16(t) > 70 { "…" } else { "" }
            )
        })
        .unwrap_or_default();
    if sc.esta_superado {
        let id_cabeza = sc
            .id_de_cabeza
            .map_or_else(|| "undefined".to_string(), |i| i.to_string());
        let actual = if ht.is_empty() {
            String::new()
        } else {
            format!(" «{ht}»")
        };
        return Some(format!(
            "↳ ⚠ no es la última palabra · {camino} · ACTUAL #{id_cabeza}{actual}"
        ));
    }
    Some(format!("↳ cabeza viva · historia: {camino}"))
}

/// Icono de frescura (✓, ⏰, ⚠, 🦨) por la antigüedad del último uso: avisa de memorias que llevan
/// demasiado tiempo inactivas. El olor de pudrición tiene PRIORIDAD: un Spark de estado sin
/// confirmar vigente reemerge con 🦨 aunque su último recall sea reciente (salir en recalls NO es
/// verificarlo).
pub fn icono_de_frescura(ahora_ms: f64, s: &Spark, p: &ParametrosFormato) -> &'static str {
    if huele_a_podrido(ahora_ms, s, p) {
        return "🦨";
    }
    let ancla = s.ultimo_recall.unwrap_or(s.creado_en);
    let edad_dias = (ahora_ms - ancla) / MS_POR_DIA;
    if edad_dias < p.dias_frescos {
        "✓"
    } else if edad_dias < p.dias_viejos {
        "⏰"
    } else {
        "⚠"
    }
}

/// Olor al recall: ¿este Spark «huele a podrido» al reemerger? Es el dolor de los Sparks de ESTADO
/// que se pudren sin reemplazante (la afirmación «X roto/pendiente» caducó pero nadie la invalidó
/// y miente en una sesión futura).
///
/// Criterio sin LLM (campos de la propia fila, sin KNN, coste nulo en el camino caliente):
/// volatilidad mayor o igual que el mínimo (solo el ESTADO huele; las reglas atemporales
/// envejecen bien y NUNCA huelen) y `ultimo_util` (NO `ultimo_recall`) como ancla de «verificado
/// vigente»: aparecer en recalls no cuenta, solo `mark_useful` confirma. NO rebaja el ranking
/// («solo marca, no penaliza»: así no esconde Sparks legítimos por viejos).
pub fn huele_a_podrido(ahora_ms: f64, s: &Spark, p: &ParametrosFormato) -> bool {
    let vol = s.volatilidad.unwrap_or(0.3);
    if vol < p.volatilidad_de_olor {
        return false;
    }
    let ancla = s.ultimo_util.unwrap_or(s.creado_en);
    let dias_sin_verificar = (ahora_ms - ancla) / MS_POR_DIA;
    dias_sin_verificar >= p.dias_de_olor
}

/// Pares de memorias del resultado que comparten topic y tienen similitud muy cercana pero fechas
/// distintas: sospechosos de ser refinamientos no enlazados por supersede. Devuelve los ids
/// marcados (un id ausente también se marca, como el `undefined` de un `Set` de JavaScript).
pub fn detectar_pares_de_refinamiento(
    sparks: &[Spark],
    p: &ParametrosFormato,
) -> HashSet<Option<IdMemoria>> {
    let mut marcados = HashSet::new();
    for i in 0..sparks.len() {
        for j in (i + 1)..sparks.len() {
            let (a, b) = (&sparks[i], &sparks[j]);
            let (Some(ta), Some(tb)) = (a.topic.as_deref(), b.topic.as_deref()) else {
                continue;
            };
            if ta.is_empty() || ta != tb {
                continue;
            }
            let (Some(sa), Some(sb)) = (a.similitud, b.similitud) else {
                continue;
            };
            if (sa - sb).abs() >= p.delta_sim_refinamiento {
                continue;
            }
            let dias = (a.creado_en - b.creado_en).abs() / MS_POR_DIA;
            if dias < p.dias_min_refinamiento {
                continue;
            }
            marcados.insert(a.id);
            marcados.insert(b.id);
        }
    }
    marcados
}

/// Desempate por fecha: para memorias consecutivas con puntuación casi idéntica, promueve la más
/// reciente. Ordena `sparks` (ya ordenados por puntuación) IN SITU con la misma burbuja que Node.
pub fn desempate_por_fecha(sparks: &mut [Spark], p: &ParametrosFormato) {
    let mut cambiado = true;
    while cambiado {
        cambiado = false;
        for i in 0..sparks.len().saturating_sub(1) {
            let (pa, pb) = (
                sparks[i].puntuacion.unwrap_or(f64::NAN),
                sparks[i + 1].puntuacion.unwrap_or(f64::NAN),
            );
            if (pa - pb).abs() < p.delta_desempate && sparks[i].creado_en < sparks[i + 1].creado_en
            {
                sparks.swap(i, i + 1);
                cambiado = true;
            }
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::id::idm;

    fn defecto() -> ParametrosFormato {
        ParametrosFormato::desde_config(&Config::desde_pares::<[(&str, &str); 0], &str, &str>([]))
    }

    fn spark(id: i64) -> Spark {
        Spark {
            id: Some(idm(id)),
            trigger: format!("trigger {id}"),
            leccion: format!("leccion {id}"),
            similitud: Some(0.8),
            creado_en: 1_700_000_000_000.0,
            creado_en_iso: "2023-11-14T22:13:20.000Z".to_string(),
            ..Spark::default()
        }
    }

    #[test]
    fn el_bloque_completo_lleva_titulo_y_lineas() {
        let r = render_bloque(
            &[spark(1)],
            &OpcionesRender::default(),
            &defecto(),
            1_700_000_000_000.0,
        );
        assert!(r.starts_with("## 🧠 SUGO Engram — 1 Spark del corpus de memoria persistente\n"));
        assert!(
            r.contains("**[1 · sim 0.800 · 2023-11-14 22:13:20 ✓]**\nT: trigger 1\nL: leccion 1\n")
        );
    }

    #[test]
    fn pasa_a_indice_si_no_cabe() {
        let p = ParametrosFormato {
            bytes_objetivo: 10.0,
            ..defecto()
        };
        let r = render_bloque(
            &[spark(1)],
            &OpcionesRender::default(),
            &p,
            1_700_000_000_000.0,
        );
        assert!(r.starts_with("## 🧠 SUGO Engram — 1 Sparks relevantes (índice navegable)"));
        assert!(!r.contains("L: "));
    }

    #[test]
    fn fecha_corta_en_utc() {
        assert_eq!(fecha_corta(1_700_000_000_000), "2023-11-14 22:13");
    }
}

#[cfg(test)]
mod pruebas_reparto {
    use super::*;
    use crate::almacen::id::idm;

    fn sparks(n: i64) -> Vec<Spark> {
        (1..=n)
            .map(|i| Spark {
                id: Some(idm(i)),
                trigger: format!("t{i}"),
                ..Spark::default()
            })
            .collect()
    }

    fn plan(
        n: i64,
        notas: &[Option<f64>],
        umbral: f64,
        limite: u32,
        con_reparto: bool,
    ) -> Vec<Nivel> {
        let o = OpcionesRender {
            limite_completos: Some(limite),
            reparto: con_reparto.then_some(RepartoPorNota { notas, umbral }),
            ..OpcionesRender::default()
        };
        planificar_niveles(&sparks(n), &o)
    }

    use Nivel::{Completo as C, Indice as I};

    #[test]
    fn entero_si_primero_o_nota_suficiente() {
        let notas = [Some(0.6), Some(0.003), Some(0.2), Some(0.0001)];
        assert_eq!(plan(4, &notas, 0.01, 5, true), [C, I, C, I]);
        // El primero va entero aunque su nota sea baja.
        let bajas = [Some(0.0001), Some(0.5)];
        assert_eq!(plan(2, &bajas, 0.01, 5, true), [C, C]);
        assert_eq!(
            plan(2, &[Some(0.0001), Some(0.0002)], 0.01, 5, true),
            [C, I]
        );
    }

    #[test]
    fn el_primero_entero_es_el_primero_no_servido() {
        let servidos: HashSet<IdMemoria> = [idm(1)].into_iter().collect();
        let notas = [Some(0.9), Some(0.0001), Some(0.0002)];
        let o = OpcionesRender {
            limite_completos: Some(5),
            servidos: Some(&servidos),
            reparto: Some(RepartoPorNota {
                notas: &notas,
                umbral: 0.01,
            }),
            ..OpcionesRender::default()
        };
        // El 1 ya viajó entero: vuelve como recordatorio y la garantía pasa al 2.
        assert_eq!(planificar_niveles(&sparks(3), &o), [Nivel::Servido, C, I]);
    }

    #[test]
    fn el_limite_es_techo_y_sin_nota_va_a_indice() {
        let notas = [Some(0.9), Some(0.8), Some(0.7), None, Some(f64::NAN)];
        assert_eq!(plan(5, &notas, 0.01, 2, true), [C, C, I, I, I]);
        // Notas más cortas que los Sparks: los que faltan, sin nota.
        assert_eq!(plan(3, &[Some(0.9)], 0.01, 5, true), [C, I, I]);
    }

    #[test]
    fn bordes_del_umbral() {
        let notas = [Some(0.5), Some(0.0), Some(1.0)];
        assert_eq!(plan(3, &notas, 0.0, 5, true), [C, C, C]);
        assert_eq!(plan(3, &notas, 1.0, 5, true), [C, I, C]);
    }

    #[test]
    fn sin_reparto_es_por_posicion() {
        let notas = [Some(0.6), Some(0.003), Some(0.2), Some(0.0001)];
        assert_eq!(plan(4, &notas, 0.01, 2, false), [C, C, I, I]);
    }
}
