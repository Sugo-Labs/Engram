//! Catálogo de las variables de configuración del `.env` (porte de `src/env-catalog.js`).
//!
//! FUENTE ÚNICA de «qué se puede configurar en SUGO Engram»: lo consumen el instalador (siembra
//! del `.env`), el panel y la extensión (leer estado real, editar) y el cerrojo de completitud.
//! Causa raíz de que exista (2026-07-29): el reranker y la expansión semántica llevaban semanas
//! apagados en silencio en una máquina porque ninguna superficie enseñaba que faltaban del
//! `.env`; el catálogo hace VISIBLE el estado real de cada variable.
//!
//! DÓNDE VIVEN LOS DATOS: las entradas, los 13 grupos, los tipos y los niveles de edición
//! son dato común a Node y a Rust en `recursos/env-catalog.json` (el campo `_nota` de algunas
//! entradas guarda el porqué que antes eran comentarios del código). Se INCRUSTAN al compilar
//! ([`crate::recursos`], decisión D-23): el ejecutable debe funcionar suelto y el catálogo cambia
//! con la versión del producto, no con el gusto del usuario. Una sola copia de la tabla; lo que
//! queda duplicado en código en los dos lados es solo la lógica (normalizar, validar,
//! proyectar), que no es dato.
//!
//! DRY con los diales del hook: las entradas cuya clave está en [`diales::esquema`] NO declaran
//! tipo, default, rango ni valores admitidos: se DERIVAN de él al cargar. Este fichero solo
//! aporta lo que los diales no tienen (texto cara al usuario, grupo, recomendación, reinicio).
//!
//! El `default` es el del CÓDIGO (qué hace el motor si la clave falta del `.env`), no el
//! sembrado: para las funciones que el instalador deja encendidas el default es apagado y el
//! sembrado es `1`; por eso el valor sembrado viaja aparte.
//!
//! Divergencia aceptada con Node: una entrada con nivel, tipo o reinicio desconocidos se
//! rechaza al cargar (Node la tomaba como solo lectura); el cerrojo de completitud de Node ya
//! prohíbe esos datos, así que no hay diferencia observable con datos válidos.
//!
//! Puerta pública: [`catalogo`], [`Catalogo`], [`Entrada`], [`FueraDeRango`], [`buscar_entrada`],
//! [`es_editable`]; submódulos [`diales`], [`valores`] y [`servicio`].

pub mod diales;
#[cfg(any(test, feature = "volcados-de-pruebas"))]
pub mod entorno_de_node;
#[cfg(any(test, feature = "volcados-de-pruebas"))]
pub mod retiradas;
pub mod servicio;
pub mod valores;

use crate::error::ErrorRecursos;
use crate::json::{Objeto, Valor};
use crate::recursos::{datos, forma, Fichero};
use std::sync::OnceLock;

/// Nivel de edición (quién puede tocar la variable y desde dónde).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edicion {
    /// Interruptores e infraestructura que no degradan el recall; lo que se ve al abrir Config.
    Libre,
    /// Editable con criterio, con efecto fuerte en conducta, coste o memoria.
    Avanzada,
    /// Autorregulada o calibrada por el canary: solo lectura (el servidor responde 403).
    Motor,
}

/// Tipo de una variable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tipo {
    /// Interruptor.
    Bool,
    /// Entero.
    Int,
    /// Decimal.
    Float,
    /// Lista cerrada de valores.
    Enum,
    /// Texto libre.
    Texto,
    /// Ruta de fichero o carpeta.
    Ruta,
    /// Credencial: el GET la enmascara y el PUT la rechaza.
    Secreto,
}

/// Cuándo surte efecto un cambio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reinicio {
    /// Al reiniciar el demonio (carga el `.env` una sola vez al arrancar).
    Demonio,
    /// Al relanzar el proceso del cliente MCP.
    Cliente,
    /// En el acto (lo lee un proceso fresco por turno).
    No,
}

/// Qué siembra el instalador en el `.env`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sembrar {
    /// Nada.
    No,
    /// Siempre.
    Si,
    /// Solo si el instalador dispone de la clave de API.
    ConClaveApi,
}

/// Textos de un booleano de tres estados.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Triestado {
    /// Texto de «sin decidir».
    pub sin_decidir: String,
    /// Texto de «sí».
    pub si: String,
    /// Texto de «no».
    pub no: String,
}

/// Una variable catalogada, ya normalizada.
#[derive(Debug, Clone, PartialEq)]
pub struct Entrada {
    /// Nombre de la variable de entorno.
    pub clave: String,
    /// Nivel de edición.
    pub edicion: Edicion,
    /// Grupo de la interfaz.
    pub grupo: String,
    /// Tipo.
    pub tipo: Tipo,
    /// Valores admitidos (solo enumerados).
    pub valores_enum: Option<Vec<String>>,
    /// Qué hace cada valor de un enumerado, en orden.
    pub descripciones_enum: Option<Vec<(String, String)>>,
    /// Valor efectivo al faltar la clave (el del código).
    pub por_defecto: Valor,
    /// Texto del default cuando no es un valor fijo.
    pub texto_por_defecto: Option<String>,
    /// Mínimo (numéricos).
    pub minimo: Option<f64>,
    /// Máximo (numéricos).
    pub maximo: Option<f64>,
    /// Nombre corto y legible.
    pub etiqueta: String,
    /// Qué hace y cuándo tocarla.
    pub descripcion: String,
    /// Qué conviene hacer con ella.
    pub recomendacion: String,
    /// Cuándo surte efecto un cambio.
    pub reinicio: Reinicio,
    /// ¿Secreto?
    pub sensible: bool,
    /// Qué siembra el instalador.
    pub sembrar: Sembrar,
    /// Valor que siembra el instalador, tal cual va al fichero.
    pub valor_sembrado: Option<String>,
    /// Textos de las tres opciones si el booleano distingue «sin decidir».
    pub triestado: Option<Triestado>,
    /// Si el tipo, default y rango se derivaron de los diales del hook.
    pub deriva_de_diales: bool,
    /// Qué hace el lector con un número fuera de `[minimo, maximo]` (D-731).
    pub fuera_de_rango: FueraDeRango,
}

/// Qué hace el lector único ([`crate::config::Config::numero`]) con un número fuera del rango del
/// catálogo. Es DATO de cada entrada (`fueraDeRango` en `recursos/env-catalog.json`), no elección
/// de quien lee: recortar tiene sentido en un dial de magnitud (un tope, un plazo) y ninguno en un
/// puerto o un identificador.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FueraDeRango {
    /// Se descarta: rige el valor por defecto y se avisa (lo de siempre si la entrada no dice nada).
    Descartar,
    /// Se recorta al extremo del rango y se avisa (diales de la Colmena, D-713).
    Recortar,
}

/// El catálogo completo en orden de grupo y, dentro de cada grupo, de declaración.
#[derive(Debug, Clone, PartialEq)]
pub struct Catalogo {
    /// Orden de presentación de los grupos.
    pub grupos: Vec<String>,
    /// Tipos admitidos, en el orden del fichero.
    pub tipos: Vec<String>,
    /// Niveles de edición, en el orden del fichero.
    pub niveles_edicion: Vec<String>,
    /// Entradas normalizadas.
    pub entradas: Vec<Entrada>,
}

/// El catálogo, interpretado una sola vez por proceso.
///
/// # Errors
///
/// [`ErrorRecursos`] si el catálogo incrustado no tiene la forma esperada.
pub fn catalogo() -> Result<&'static Catalogo, ErrorRecursos> {
    static C: OnceLock<Result<Catalogo, ErrorRecursos>> = OnceLock::new();
    C.get_or_init(|| cargar(datos(Fichero::CatalogoEnv)?))
        .as_ref()
        .map_err(Clone::clone)
}

/// Busca una entrada por su variable de entorno.
pub fn buscar_entrada(clave: &str) -> Option<&'static Entrada> {
    catalogo().ok()?.entradas.iter().find(|e| e.clave == clave)
}

/// Variables del catálogo que son una ruta del sistema de ficheros (`Tipo::Ruta`), en orden de
/// catálogo. Dueño único de «qué variables guardan una ruta»: el traslado del `.env` y la depuración
/// del `env` heredado de un cliente la consultan aquí y no llevan cada uno su lista, porque una
/// variable de ruta nueva tiene que tratarse igual en los dos sitios.
pub fn claves_de_ruta() -> Vec<&'static str> {
    catalogo()
        .map(|c| {
            c.entradas
                .iter()
                .filter(|e| e.tipo == Tipo::Ruta)
                .map(|e| e.clave.as_str())
                .collect()
        })
        .unwrap_or_default()
}

/// Entradas que el instalador siembra en el `.env`, en orden de catálogo.
pub fn entradas_sembradas() -> Vec<&'static Entrada> {
    catalogo()
        .map(|c| {
            c.entradas
                .iter()
                .filter(|e| e.sembrar != Sembrar::No)
                .collect()
        })
        .unwrap_or_default()
}

/// ¿Se puede escribir esta variable desde el panel por su nivel de edición?
///
/// LISTA BLANCA a propósito (no lista negra de `Motor`): una entrada nueva a la que se le
/// olvide el nivel cae del lado SEGURO (solo lectura) en vez de quedar editable por descuido.
/// No mira `sensible`: los secretos se rechazan aparte, con otro mensaje.
pub fn es_editable(entrada: &Entrada) -> bool {
    matches!(entrada.edicion, Edicion::Libre | Edicion::Avanzada)
}

impl Entrada {
    /// Forma que consumen las interfaces (el objeto que serializa Node): mismas claves y mismo
    /// significado y, desde el demonio de Rust, el mismo orden.
    pub fn a_valor(&self) -> Valor {
        let texto = |s: &str| Valor::Texto(s.to_string());
        let opcion = |o: &Option<String>| o.as_deref().map_or(Valor::Nulo, texto);
        let numero = |o: Option<f64>| o.map_or(Valor::Nulo, Valor::Numero);
        let mut o = Objeto::new();
        // El orden es el de Node (el del objeto normalizado de `env-catalog.js`): no es contractual
        // para quien lee JSON, pero hace que la respuesta de `admin.env` coincida BYTE A BYTE entre
        // los dos demonios y que el diferencial de protocolo compare texto sin normalizar claves.
        o.insertar(
            "type",
            texto(match self.tipo {
                Tipo::Bool => "bool",
                Tipo::Int => "int",
                Tipo::Float => "float",
                Tipo::Enum => "enum",
                Tipo::Texto => "string",
                Tipo::Ruta => "path",
                Tipo::Secreto => "secret",
            }),
        );
        o.insertar(
            "enumValues",
            self.valores_enum.as_ref().map_or(Valor::Nulo, |l| {
                Valor::Lista(l.iter().map(|s| texto(s)).collect())
            }),
        );
        o.insertar(
            "enumDescripciones",
            self.descripciones_enum.as_ref().map_or(Valor::Nulo, |l| {
                Valor::Objeto(Objeto::desde_pares(
                    l.iter().map(|(k, v)| (k.clone(), texto(v))).collect(),
                ))
            }),
        );
        o.insertar("default", self.por_defecto.clone());
        o.insertar("defaultTexto", opcion(&self.texto_por_defecto));
        o.insertar("min", numero(self.minimo));
        o.insertar("max", numero(self.maximo));
        o.insertar("sensible", Valor::Booleano(self.sensible));
        o.insertar(
            "sembrar",
            match self.sembrar {
                Sembrar::No => Valor::Booleano(false),
                Sembrar::Si => Valor::Booleano(true),
                Sembrar::ConClaveApi => texto("apiKey"),
            },
        );
        o.insertar("sembrarValor", opcion(&self.valor_sembrado));
        o.insertar(
            "triestado",
            self.triestado.as_ref().map_or(Valor::Nulo, |t| {
                let mut x = Objeto::new();
                x.insertar("sinDecidir", texto(&t.sin_decidir));
                x.insertar("si", texto(&t.si));
                x.insertar("no", texto(&t.no));
                Valor::Objeto(x)
            }),
        );
        o.insertar("key", texto(&self.clave));
        o.insertar(
            "edicion",
            texto(match self.edicion {
                Edicion::Libre => "libre",
                Edicion::Avanzada => "avanzada",
                Edicion::Motor => "motor",
            }),
        );
        o.insertar("group", texto(&self.grupo));
        o.insertar("label", texto(&self.etiqueta));
        o.insertar("descripcion", texto(&self.descripcion));
        o.insertar("recomendacion", texto(&self.recomendacion));
        o.insertar(
            "requiereReinicio",
            texto(match self.reinicio {
                Reinicio::Demonio => "daemon",
                Reinicio::Cliente => "cliente",
                Reinicio::No => "no",
            }),
        );
        if self.deriva_de_diales {
            // Marca de procedencia: la interfaz explica de dónde sale el default.
            o.insertar("origenDefault", texto("HookConfig"));
        }
        Valor::Objeto(o)
    }
}

fn cargar(d: &Valor) -> Result<Catalogo, ErrorRecursos> {
    let f = Fichero::CatalogoEnv;
    let lista_texto = |c: &str| -> Result<Vec<String>, ErrorRecursos> {
        d.campo(c)
            .and_then(Valor::como_lista)
            .and_then(|l| {
                l.iter()
                    .map(|x| x.como_texto().map(str::to_string))
                    .collect::<Option<Vec<_>>>()
            })
            .ok_or_else(|| forma(f, format!("falta la lista de textos `{c}`")))
    };
    let grupos = lista_texto("grupos")?;
    let declaradas = d
        .campo("entradas")
        .and_then(Valor::como_lista)
        .ok_or_else(|| forma(f, "falta la lista `entradas`"))?;
    let esquema = diales::esquema()?;
    let mut entradas = declaradas
        .iter()
        .map(|v| normalizar(v, esquema))
        .collect::<Result<Vec<_>, _>>()?;
    // Un grupo desconocido cae al final en vez de a la cabeza. `sort_by_key` es estable, como
    // el `sort` de JavaScript: dentro de cada grupo se conserva el orden de declaración.
    entradas.sort_by_key(|e| {
        grupos
            .iter()
            .position(|g| *g == e.grupo)
            .unwrap_or(grupos.len())
    });
    Ok(Catalogo {
        tipos: lista_texto("tipos")?,
        niveles_edicion: lista_texto("niveles_edicion")?,
        grupos,
        entradas,
    })
}

/// Completa una entrada declarada: aplica los valores por omisión de los campos opcionales y,
/// si la clave pertenece a los diales del hook, DERIVA de allí tipo, default, rango y valores
/// admitidos (fuente única: cero drift).
fn normalizar(v: &Valor, esquema: &[diales::Parametro]) -> Result<Entrada, ErrorRecursos> {
    let f = Fichero::CatalogoEnv;
    let texto = |c: &str| {
        v.campo(c)
            .and_then(Valor::como_texto)
            .map(str::to_string)
            .ok_or_else(|| forma(f, format!("entrada sin texto `{c}`")))
    };
    let opcional = |c: &str| v.campo(c).and_then(Valor::como_texto).map(str::to_string);
    let clave = texto("key")?;
    let en = |detalle: &str| forma(f, format!("{clave}: {detalle}"));

    let edicion = match texto("edicion")?.as_str() {
        "libre" => Edicion::Libre,
        "avanzada" => Edicion::Avanzada,
        "motor" => Edicion::Motor,
        otro => return Err(en(&format!("nivel de edición desconocido «{otro}»"))),
    };
    let reinicio = match texto("requiereReinicio")?.as_str() {
        "daemon" => Reinicio::Demonio,
        "cliente" => Reinicio::Cliente,
        "no" => Reinicio::No,
        otro => return Err(en(&format!("requiereReinicio desconocido «{otro}»"))),
    };
    let fuera_de_rango = match v.campo("fueraDeRango").and_then(Valor::como_texto) {
        None | Some("descartar") => FueraDeRango::Descartar,
        Some("recortar") => FueraDeRango::Recortar,
        Some(otro) => return Err(en(&format!("fueraDeRango desconocido «{otro}»"))),
    };
    let sembrar = match v.campo("sembrar") {
        None | Some(Valor::Nulo) | Some(Valor::Booleano(false)) => Sembrar::No,
        Some(Valor::Booleano(true)) => Sembrar::Si,
        Some(Valor::Texto(t)) if t == "apiKey" => Sembrar::ConClaveApi,
        Some(_) => return Err(en("valor de `sembrar` desconocido")),
    };
    let descripciones_enum = v
        .campo("enumDescripciones")
        .and_then(Valor::como_objeto)
        .map(|o| {
            o.iter()
                .map(|(k, x)| x.como_texto().map(|t| (k.to_string(), t.to_string())))
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| en("enumDescripciones solo admite textos"))
        })
        .transpose()?;
    let triestado = v
        .campo("triestado")
        .filter(|t| !t.es_nulo())
        .map(|t| {
            let c = |n: &str| t.campo(n).and_then(Valor::como_texto).map(str::to_string);
            match (c("sinDecidir"), c("si"), c("no")) {
                (Some(sin_decidir), Some(si), Some(no)) => Ok(Triestado {
                    sin_decidir,
                    si,
                    no,
                }),
                _ => Err(en("triestado necesita sinDecidir, si y no")),
            }
        })
        .transpose()?;

    // Lo que dice la entrada por sí misma (sin derivar).
    let tipo_declarado = match v.campo("type").and_then(Valor::como_texto) {
        None => None,
        Some("bool") => Some(Tipo::Bool),
        Some("int") => Some(Tipo::Int),
        Some("float") => Some(Tipo::Float),
        Some("enum") => Some(Tipo::Enum),
        Some("string") => Some(Tipo::Texto),
        Some("path") => Some(Tipo::Ruta),
        Some("secret") => Some(Tipo::Secreto),
        Some(otro) => return Err(en(&format!("tipo desconocido «{otro}»"))),
    };
    let propio_valores_enum = v
        .campo("enumValues")
        .and_then(Valor::como_lista)
        .map(|l| {
            l.iter()
                .map(|x| x.como_texto().map(str::to_string))
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| en("enumValues solo admite textos"))
        })
        .transpose()?;
    let numero = |c: &str| v.campo(c).and_then(Valor::como_numero);

    let spec = esquema.iter().find(|p| p.clave_env == clave);
    let (tipo, valores_enum, por_defecto, minimo, maximo, deriva) = match spec {
        Some(p) => (
            // 'boolean' pasa a 'bool' (nomenclatura del catálogo); un texto con lista cerrada
            // es 'enum'.
            match (p.tipo, &p.permitidos) {
                (diales::TipoDial::Booleano, _) => Tipo::Bool,
                (_, Some(_)) => Tipo::Enum,
                (diales::TipoDial::Int, None) => Tipo::Int,
                (diales::TipoDial::Float, None) => Tipo::Float,
                (diales::TipoDial::Texto, None) => Tipo::Texto,
            },
            p.permitidos.clone(),
            p.por_defecto.clone(),
            p.minimo,
            p.maximo,
            true,
        ),
        None => (
            tipo_declarado.ok_or_else(|| en("falta el tipo"))?,
            propio_valores_enum,
            v.campo("default").cloned().unwrap_or(Valor::Nulo),
            numero("min"),
            numero("max"),
            false,
        ),
    };

    Ok(Entrada {
        edicion,
        grupo: texto("group")?,
        tipo,
        valores_enum,
        descripciones_enum,
        por_defecto,
        texto_por_defecto: opcional("defaultTexto"),
        minimo,
        maximo,
        etiqueta: texto("label")?,
        descripcion: texto("descripcion")?,
        recomendacion: texto("recomendacion")?,
        reinicio,
        sensible: v.campo("sensible").and_then(Valor::como_booleano) == Some(true),
        sembrar,
        valor_sembrado: opcional("sembrarValor"),
        triestado,
        deriva_de_diales: deriva,
        fuera_de_rango,
        clave,
    })
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn el_catalogo_real_carga_y_deriva_los_diales() {
        let c = catalogo().unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(c.grupos.len(), 13);
        // 135 de Node menos las 9 sin lector retiradas en D-732, más las 8 de la decisión 27 y la del
        // freno de las capas (5.1.0).
        assert_eq!(c.entradas.len(), 135);
        let top_k = buscar_entrada("MCP_MEMORY_HOOK_TOP_K").map(|e| (e.tipo, e.deriva_de_diales));
        assert_eq!(top_k, Some((Tipo::Int, true)));
        let orden = buscar_entrada("MCP_MEMORY_HOOK_ORDER_BY").map(|e| e.tipo);
        assert_eq!(orden, Some(Tipo::Enum));
    }

    #[test]
    fn solo_libre_y_avanzada_se_editan() {
        let motor = c_entrada(Edicion::Motor);
        assert!(!es_editable(&motor));
        assert!(es_editable(&c_entrada(Edicion::Libre)));
        assert!(es_editable(&c_entrada(Edicion::Avanzada)));
    }

    /// Variables que el código nombra y el catálogo no, a propósito y con su motivo. Cada entrada
    /// es una excepción EXPLÍCITA: añadir una variable nueva al código sin catalogarla (o sin
    /// justificarla aquí) rompe la prueba, que es el cerrojo de completitud del lado Rust
    /// (auditoría 09/12, M9-09). Mismo criterio que la lista de excluidas de la prueba de Node, que
    /// comparte este catálogo.
    const FUERA_DEL_CATALOGO: &[(&str, &str)] = &[
        (
            "ENGRAM_EVAL_DUAL",
            "compatibilidad del banco de evaluación (`engram evaluar` sin --mode); no es del motor",
        ),
        (
            "ENGRAM_EVAL_LESSON_WEIGHT",
            "peso de la lección del banco de evaluación; no es configuración del motor",
        ),
        (
            "ENGRAM_ROOT",
            "la escribe el instalador en la entrada MCP de VS Code; no la lee nadie del producto",
        ),
        (
            "ENGRAM_SEMILLA_FIRMA",
            "semilla de las firmas de publicación (herramienta de release); no va al panel",
        ),
        (
            "ENGRAM_CANAL_PRUEBAS",
            "puerta de pruebas del canal de actualización",
        ),
        ("ENGRAM_DEMONIO_PRUEBAS", "puerta de pruebas del demonio"),
        ("ENGRAM_LLAVERO_PRUEBAS", "puerta de pruebas del llavero"),
        (
            "ENGRAM_PRUEBAS_GPU",
            "interruptor de las pruebas con GPU; no es configuración del motor",
        ),
        (
            "ENGRAM_PRUEBAS_GGUF_RERANKER",
            "ruta del modelo de las pruebas del reranker; no es configuración del motor",
        ),
        (
            "ENGRAM_PRUEBAS_PTX_NVCC",
            "interruptor de las pruebas de producto PTX; no es configuración del motor",
        ),
        (
            "ENGRAM_PRUEBAS_VSCODE_CAJA",
            "caja aislada de la prueba con un VS Code real; no es configuración del motor",
        ),
        (
            "ENGRAM_PRUEBAS_VSCODE_VSIX",
            "VSIX de la prueba con un VS Code real; no es configuración del motor",
        ),
        ("ENGRAM_C", "nombre inventado por una prueba de `config`"),
        ("ENGRAM_TOPK", "nombre inventado por una prueba de `config`"),
        ("ENGRAM_YA", "nombre inventado por una prueba de `config`"),
    ];

    /// Recorre `src/**/*.rs` y devuelve cada literal `"ENGRAM_*"` o `"MCP_MEMORY_*"` con su fichero.
    fn literales_de_variables(dir: &std::path::Path, hallados: &mut Vec<(String, String)>) {
        let Ok(lectura) = std::fs::read_dir(dir) else {
            return;
        };
        for entrada in lectura.flatten() {
            let ruta = entrada.path();
            if ruta.is_dir() {
                literales_de_variables(&ruta, hallados);
                continue;
            }
            if ruta.extension().is_none_or(|e| e != "rs") {
                continue;
            }
            let Ok(texto) = std::fs::read_to_string(&ruta) else {
                continue;
            };
            for prefijo in ["\"ENGRAM_", "\"MCP_MEMORY_"] {
                for (i, _) in texto.match_indices(prefijo) {
                    let resto = &texto[i + 1..];
                    let fin = resto
                        .find(|c: char| !(c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'))
                        .unwrap_or(resto.len());
                    // Solo literales completos: `"ENGRAM_{x}"` o el prefijo suelto no son variables.
                    if resto[fin..].starts_with('"') && resto[..fin].len() > prefijo.len() - 1 {
                        hallados.push((
                            resto[..fin].to_string(),
                            ruta.file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_default(),
                        ));
                    }
                }
            }
        }
    }

    #[test]
    fn toda_variable_del_codigo_esta_catalogada_o_excluida_a_proposito() {
        let mut hallados = Vec::new();
        literales_de_variables(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut hallados,
        );
        assert!(
            hallados.len() > 100,
            "el barrido apenas encuentra literales"
        );
        // `catalogo::retiradas` nombra a propósito las claves que D-732 sacó del catálogo.
        let mut sin_catalogar: Vec<String> = hallados
            .iter()
            .filter(|(_, f)| f != "retiradas.rs")
            .filter(|(v, _)| {
                buscar_entrada(v).is_none() && !FUERA_DEL_CATALOGO.iter().any(|(e, _)| e == v)
            })
            .map(|(v, f)| format!("{v} ({f})"))
            .collect();
        sin_catalogar.sort();
        sin_catalogar.dedup();
        assert!(
            sin_catalogar.is_empty(),
            "variables sin catalogar ni excluir: {sin_catalogar:?}"
        );
        // La lista blanca no puede pudrirse: una excluida que ya nadie nombra, o que ya está
        // catalogada, es ruido que tapa una catalogación pendiente.
        let sobrantes: Vec<&str> = FUERA_DEL_CATALOGO
            .iter()
            .map(|(e, _)| *e)
            .filter(|e| buscar_entrada(e).is_some() || !hallados.iter().any(|(v, _)| v == e))
            .collect();
        assert!(sobrantes.is_empty(), "excluidas que sobran: {sobrantes:?}");

        // Y al revés: toda entrada `ENGRAM_*`/`MCP_MEMORY_*` del catálogo tiene lector (las ajenas,
        // como `GEMINI_API_KEY`, son para los clientes: el instalador la pide y el motor no la lee).
        // Las que derivan de los diales del hook las lee `diales::resolver` por la clave del
        // esquema (dato, no literal de código).
        // Una entrada sin lector promete en el panel un ajuste que no hace nada (D-732 retiró
        // nueve así).
        // El ejecutable `engram` también lee alguna (sus órdenes), así que cuenta su fuente.
        let mut del_ejecutable = Vec::new();
        literales_de_variables(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../engram/src"),
            &mut del_ejecutable,
        );
        let sin_lector: Vec<&str> = catalogo()
            .unwrap()
            .entradas
            .iter()
            .filter(|e| e.clave.starts_with("ENGRAM_") || e.clave.starts_with("MCP_MEMORY_"))
            .filter(|e| {
                !e.deriva_de_diales
                    && !hallados
                        .iter()
                        .chain(&del_ejecutable)
                        .any(|(v, _)| *v == e.clave)
            })
            .map(|e| e.clave.as_str())
            .collect();
        assert!(
            sin_lector.is_empty(),
            "catalogadas sin lector: {sin_lector:?}"
        );
    }

    /// Recorre `dir` y devuelve (fichero, línea) de cada `.rs`.
    fn lineas_de_codigo(dir: &std::path::Path, lineas: &mut Vec<(String, String)>) {
        let Ok(lectura) = std::fs::read_dir(dir) else {
            return;
        };
        for entrada in lectura.flatten() {
            let ruta = entrada.path();
            if ruta.is_dir() {
                lineas_de_codigo(&ruta, lineas);
            } else if ruta.extension().is_some_and(|e| e == "rs") {
                let nombre = ruta.display().to_string();
                if let Ok(texto) = std::fs::read_to_string(&ruta) {
                    lineas.extend(texto.lines().map(|l| (nombre.clone(), l.to_string())));
                }
            }
        }
    }

    /// D-731, cerrojo del lector único: ninguna variable NUMÉRICA del catálogo se lee como texto
    /// (`.texto(…)` o `.definida(…)`, que es donde nacía cada `parse` propio); se piden a
    /// `Config::numero`, que aplica el tipo y el rango del catálogo. Mira el literal en la misma
    /// línea de la lectura y también las constantes que lo guardan.
    #[test]
    fn las_variables_numericas_solo_se_leen_con_config_numero() {
        let numericas: Vec<String> = catalogo()
            .unwrap()
            .entradas
            .iter()
            .filter(|e| matches!(e.tipo, Tipo::Int | Tipo::Float))
            .map(|e| e.clave.clone())
            .collect();
        let mut lineas = Vec::new();
        let raiz = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        lineas_de_codigo(&raiz.join("src"), &mut lineas);
        lineas_de_codigo(&raiz.join("../engram/src"), &mut lineas);
        // Nombres de constante que guardan una clave numérica (`const X: &str = "CLAVE";`).
        let mut nombres: Vec<String> = numericas.iter().map(|c| format!("\"{c}\"")).collect();
        for (_, l) in &lineas {
            let l = l.trim_start();
            if let Some(resto) = l
                .strip_prefix("const ")
                .or_else(|| l.strip_prefix("pub const "))
            {
                if numericas
                    .iter()
                    .any(|c| resto.ends_with(&format!("\"{c}\";")))
                {
                    if let Some(nombre) = resto.split(':').next() {
                        nombres.push(nombre.trim().to_string());
                    }
                }
            }
        }
        let lecturas_de_texto: Vec<String> = lineas
            .iter()
            .filter(|(_, l)| {
                ["texto(", "definida("].iter().any(|lectura| {
                    nombres.iter().any(|n| {
                        l.contains(&format!("{lectura}{n})"))
                            || l.contains(&format!("{lectura}{n},"))
                    })
                })
            })
            .map(|(f, l)| format!("{f}: {}", l.trim()))
            .collect();
        assert!(
            lecturas_de_texto.is_empty(),
            "numéricas leídas como texto: {lecturas_de_texto:?}"
        );
    }

    fn c_entrada(edicion: Edicion) -> Entrada {
        Entrada {
            clave: "X".into(),
            edicion,
            grupo: "g".into(),
            tipo: Tipo::Bool,
            valores_enum: None,
            descripciones_enum: None,
            por_defecto: Valor::Nulo,
            texto_por_defecto: None,
            minimo: None,
            maximo: None,
            etiqueta: String::new(),
            descripcion: String::new(),
            recomendacion: String::new(),
            reinicio: Reinicio::No,
            sensible: false,
            sembrar: Sembrar::No,
            valor_sembrado: None,
            triestado: None,
            deriva_de_diales: false,
            fuera_de_rango: FueraDeRango::Descartar,
        }
    }
}
