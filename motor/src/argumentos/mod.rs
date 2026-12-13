//! Único dueño de «cómo se leen los argumentos de una orden» de `engram`.
//!
//! Cada orden DECLARA su [`Gramatica`] (opciones con nombre largo, corto, alias, valor y texto de
//! ayuda; posicionales; subórdenes; combinaciones prohibidas) y recibe el resultado ya analizado
//! ([`Leidos`]). Nadie analiza argumentos a mano: antes había una veintena de bucles con su propia
//! gramática y la misma regla («`--help` no hace nada más», «lo desconocido se rechaza») repetida
//! y desincronizada.
//!
//! Contrato uniforme que da este módulo a TODAS las órdenes y subórdenes:
//!
//! - `--help`, `-h` y `--ayuda` imprimen la ayuda de la orden por stdout y salen con 0 sin hacer
//!   nada más (la lectura devuelve [`Lectura::Ayuda`] antes de que la orden mire el sistema).
//! - Opción o suborden desconocida, valor ausente o ambiguo, posicional de más o de menos y
//!   combinación contradictoria: mensaje por stderr con lo que falla y la línea «prueba `engram
//!   <orden> --help`», código 2 y nada hecho ([`Lectura::Uso`]).
//! - La ayuda se GENERA de la declaración ([`Gramatica::ayuda`]): no se escribe a mano aparte, así
//!   no puede desincronizarse de lo que la orden acepta.
//!
//! Gramática (la de `util.parseArgs` de Node, que ya usaban las órdenes portadas): `--x`,
//! `--x valor`, `--x=valor`, `-k valor`, `-kvalor`, `--` para cerrar las opciones y `-` como
//! posicional. Un valor separado que empieza por `-` es ambiguo (¿otra opción?) y se rechaza: para
//! uno así se pega (`--x=-1`).
//!
//! Subórdenes (`almacen estado`, `servicio status`, `colmena unir`): la primera palabra que no es
//! opción ni valor de opción es la suborden; las opciones del padre valen también en ella y las
//! propias de la suborden solo desde su nombre en adelante.
//!
//! Puerta pública: [`Opcion`], [`Lleva`], [`Gramatica`], [`Leidos`], [`Lectura`], [`indice`] e [`ids_de_argumentos`].

mod ayuda;
mod ids;
mod lectura;
#[cfg(test)]
pub(crate) mod pruebas;

use std::io::Write;

pub use ayuda::indice;
pub use ids::ids_de_argumentos;

/// Cómo lleva valor una opción.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lleva {
    /// Bandera: sin valor.
    Nada,
    /// Exactamente un valor (`--db <ruta>`); el texto es el nombre del valor en la ayuda.
    Uno(&'static str),
    /// Valor opcional: se toma el argumento siguiente solo si no empieza por `-` (o si va pegado
    /// con `=`).
    Opcional(&'static str),
    /// Uno o más operandos seguidos hasta la siguiente opción (`--aplicar 1 2 3`).
    Lista(&'static str),
    /// Exactamente estos operandos, tomados TAL CUAL aunque empiecen por `-` (`--fusionar <viejo>
    /// <nuevo>`: un topic puede empezar por guion y la orden decide si vale).
    Fijos(&'static [&'static str]),
}

/// Una opción declarada.
#[derive(Debug, Clone, Copy)]
pub struct Opcion {
    /// Nombre largo canónico, sin guiones: con él se consulta el resultado.
    pub largo: &'static str,
    /// Otros nombres largos que significan lo mismo y SÍ salen en la ayuda.
    pub alias: &'static [&'static str],
    /// Nombres largos antiguos que siguen valiendo pero NO salen en la ayuda: el oficial es
    /// `largo`. Existen para no romper guiones ni hábitos de quien usaba el nombre en español
    /// (`--aplicar`, `--seco`, `--si`) sin anunciar en la ayuda dos nombres para una idea.
    pub ocultos: &'static [&'static str],
    /// Letra de la forma corta, si la tiene.
    pub corto: Option<char>,
    /// Si lleva valor y de qué clase.
    pub lleva: Lleva,
    /// Una línea de ayuda.
    pub ayuda: &'static str,
}

impl Opcion {
    /// `--db <ruta>`: la base de datos. La declaran todas las órdenes con base, con el mismo texto.
    pub const DB: Opcion = Opcion::valor(
        "db",
        "ruta",
        "Base de datos (por defecto MCP_MEMORY_DB o la de la instalación).",
    );

    /// `--json`: salida de máquina.
    pub const JSON: Opcion = Opcion::bandera("json", "Salida en formato JSON.");

    /// `--apply` (`-a`): hacer de verdad lo que sin ella solo se enseña. Única declaración de la
    /// idea «escribir de verdad»: cada orden que la tiene la reutiliza (con sus nombres antiguos
    /// como [`Opcion::ocultos`]) para que nombre y texto no diverjan entre órdenes.
    pub const APPLY: Opcion = Opcion::bandera(
        "apply",
        "Lo hace de verdad. Sin ella la orden solo enseña el plan y no escribe nada.",
    )
    .corto('a');

    /// `--dry-run` (`-n`): simular sin escribir. Única declaración de la idea «simular».
    pub const DRY_RUN: Opcion = Opcion::bandera(
        "dry-run",
        "Simula: calcula y enseña lo que haría sin escribir nada.",
    )
    .corto('n');

    /// `--yes` (`-y`): no preguntar. Única declaración de la idea «confirmar sin preguntar».
    pub const YES: Opcion = Opcion::bandera(
        "yes",
        "No pregunta: da por aceptado lo que la orden consultaría.",
    )
    .corto('y');

    /// Bandera sin valor.
    pub const fn bandera(largo: &'static str, ayuda: &'static str) -> Opcion {
        Opcion::con(largo, Lleva::Nada, ayuda)
    }

    /// Opción con exactamente un valor.
    pub const fn valor(largo: &'static str, nombre: &'static str, ayuda: &'static str) -> Opcion {
        Opcion::con(largo, Lleva::Uno(nombre), ayuda)
    }

    /// Opción con valor opcional.
    pub const fn valor_opcional(
        largo: &'static str,
        nombre: &'static str,
        ayuda: &'static str,
    ) -> Opcion {
        Opcion::con(largo, Lleva::Opcional(nombre), ayuda)
    }

    /// Opción con uno o más operandos.
    pub const fn lista(largo: &'static str, nombre: &'static str, ayuda: &'static str) -> Opcion {
        Opcion::con(largo, Lleva::Lista(nombre), ayuda)
    }

    /// Opción con un número fijo de operandos que se toman sin mirar su forma.
    pub const fn operandos(
        largo: &'static str,
        nombres: &'static [&'static str],
        ayuda: &'static str,
    ) -> Opcion {
        Opcion::con(largo, Lleva::Fijos(nombres), ayuda)
    }

    const fn con(largo: &'static str, lleva: Lleva, ayuda: &'static str) -> Opcion {
        Opcion {
            largo,
            alias: &[],
            ocultos: &[],
            corto: None,
            lleva,
            ayuda,
        }
    }

    /// Añade la forma corta.
    pub const fn corto(self, c: char) -> Opcion {
        Opcion {
            corto: Some(c),
            ..self
        }
    }

    /// Añade nombres largos equivalentes que salen en la ayuda.
    pub const fn alias(self, alias: &'static [&'static str]) -> Opcion {
        Opcion { alias, ..self }
    }

    /// Añade nombres largos antiguos que valen pero no salen en la ayuda.
    pub const fn ocultos(self, ocultos: &'static [&'static str]) -> Opcion {
        Opcion { ocultos, ..self }
    }

    /// ¿Responde a este nombre largo (sin guiones)? El canónico, los alias y los ocultos: único
    /// sitio que sabe qué nombres tiene una opción.
    pub fn responde_a(&self, nombre: &str) -> bool {
        self.largo == nombre || self.alias.contains(&nombre) || self.ocultos.contains(&nombre)
    }
}

/// Los argumentos posicionales que admite una orden.
#[derive(Debug, Clone, Copy)]
pub struct Posicionales {
    /// Nombre en la línea de uso (`consulta`).
    pub nombre: &'static str,
    /// Cuántos exige como mínimo.
    pub minimo: usize,
    /// Cuántos admite como máximo (`None`: sin tope).
    pub maximo: Option<usize>,
    /// Qué son.
    pub ayuda: &'static str,
}

/// Declaración completa de una orden o suborden.
#[derive(Debug)]
pub struct Gramatica {
    /// Nombre con el que se invoca tras `engram` (`buscar`, `almacen cosecha`). La última palabra
    /// es el nombre de la suborden.
    pub nombre: &'static str,
    /// Una línea para el índice de `engram --help` y la cabecera de la ayuda.
    pub resumen: &'static str,
    /// Texto libre tras la cabecera (qué hace, modos, advertencias).
    pub detalle: &'static str,
    /// Opciones propias.
    pub opciones: &'static [Opcion],
    /// Posicionales, si los admite.
    pub posicionales: Option<Posicionales>,
    /// Subórdenes, si es una orden con subórdenes.
    pub subordenes: &'static [&'static Gramatica],
    /// Grupos de opciones de los que solo puede darse una (`[apply, dry-run]` no, si se declara
    /// ahí): dar dos es un error de uso.
    pub excluyentes: &'static [&'static [&'static str]],
    /// `(opción, alguna de)`: la opción solo vale acompañada de alguna de las otras.
    pub requiere: &'static [(&'static str, &'static [&'static str])],
    /// Texto libre al final (ejemplos, códigos de salida).
    pub pie: &'static str,
    /// Código de salida del uso erróneo: 2 salvo que la orden ya ocupe el 2 con otro significado
    /// (`actualizar` lo usa para «intervención manual» y consume el 4 la extensión de VS Code).
    pub codigo_de_uso: i32,
}

impl Gramatica {
    /// Gramática sin opciones ni posicionales: se rellena con los métodos `con_*`.
    pub const fn nueva(nombre: &'static str, resumen: &'static str) -> Gramatica {
        Gramatica {
            nombre,
            resumen,
            detalle: "",
            opciones: &[],
            posicionales: None,
            subordenes: &[],
            excluyentes: &[],
            requiere: &[],
            pie: "",
            codigo_de_uso: 2,
        }
    }

    /// Texto libre bajo la cabecera de la ayuda.
    pub const fn con_detalle(self, detalle: &'static str) -> Gramatica {
        Gramatica { detalle, ..self }
    }

    /// Opciones propias.
    pub const fn con_opciones(self, opciones: &'static [Opcion]) -> Gramatica {
        Gramatica { opciones, ..self }
    }

    /// Posicionales admitidos.
    pub const fn con_posicionales(
        self,
        nombre: &'static str,
        minimo: usize,
        maximo: Option<usize>,
        ayuda: &'static str,
    ) -> Gramatica {
        Gramatica {
            posicionales: Some(Posicionales {
                nombre,
                minimo,
                maximo,
                ayuda,
            }),
            ..self
        }
    }

    /// Subórdenes.
    pub const fn con_subordenes(self, subordenes: &'static [&'static Gramatica]) -> Gramatica {
        Gramatica { subordenes, ..self }
    }

    /// Grupos de opciones mutuamente excluyentes.
    pub const fn con_excluyentes(
        self,
        excluyentes: &'static [&'static [&'static str]],
    ) -> Gramatica {
        Gramatica {
            excluyentes,
            ..self
        }
    }

    /// Opciones que solo valen junto a otras.
    pub const fn con_requiere(
        self,
        requiere: &'static [(&'static str, &'static [&'static str])],
    ) -> Gramatica {
        Gramatica { requiere, ..self }
    }

    /// Código de salida del uso erróneo, si no es el 2 de siempre.
    pub const fn con_codigo_de_uso(self, codigo_de_uso: i32) -> Gramatica {
        Gramatica {
            codigo_de_uso,
            ..self
        }
    }

    /// Texto libre al final de la ayuda.
    pub const fn con_pie(self, pie: &'static str) -> Gramatica {
        Gramatica { pie, ..self }
    }

    /// Nombre corto de la suborden (la última palabra de [`Gramatica::nombre`]).
    pub fn nombre_corto(&self) -> &'static str {
        self.nombre.rsplit(' ').next().unwrap_or(self.nombre)
    }

    /// Lee `args` y, si no hay que ejecutar nada, deja dicho por `out`/`err` lo que toca. `Err` es
    /// el código de salida: 0 tras imprimir la ayuda pedida, el de uso (2) tras un error de uso. Con `Ok` la
    /// orden sigue con los argumentos ya analizados.
    ///
    /// # Errors
    /// El código de salida con el que la orden debe terminar sin hacer nada más.
    pub fn leer(
        &'static self,
        args: &[String],
        out: &mut dyn Write,
        err: &mut dyn Write,
    ) -> Result<Leidos, i32> {
        match self.analizar(args) {
            Lectura::Leidos(l) => Ok(l),
            Lectura::Ayuda(texto) => {
                let _ = out.write_all(texto.as_bytes());
                Err(0)
            }
            Lectura::Uso { gramatica, motivo } => Err(gramatica.rechazar(err, &motivo)),
        }
    }

    /// [`Gramatica::leer`] con la salida y los errores del proceso: lo que usan las entradas de las
    /// órdenes reales (las pruebas inyectan sus flujos con `leer`).
    ///
    /// # Errors
    /// El código de salida con el que la orden debe terminar sin hacer nada más.
    pub fn leer_en_proceso(&'static self, args: &[String]) -> Result<Leidos, i32> {
        self.leer(args, &mut std::io::stdout(), &mut std::io::stderr())
    }

    /// Dice por `err` que el uso es erróneo (`motivo` más la línea que remite a la ayuda) y
    /// devuelve el código de uso de la orden (2 salvo declaración en contra). Es también la salida de las validaciones de VALOR que la orden hace después de
    /// leer (un número fuera de rango): así todos los errores de uso tienen una sola forma.
    pub fn rechazar(&self, err: &mut dyn Write, motivo: &str) -> i32 {
        let _ = writeln!(
            err,
            "engram {}: {motivo}\nprueba `engram {} --help`",
            self.nombre, self.nombre
        );
        self.codigo_de_uso
    }
}

/// Lo analizado de una línea de órdenes.
#[derive(Debug, Clone, Default)]
pub struct Leidos {
    puestas: Vec<&'static str>,
    valores: Vec<(&'static str, String)>,
    posicionales: Vec<String>,
    suborden: Option<&'static str>,
}

impl Leidos {
    /// ¿Se dio la opción (con o sin valor)?
    pub fn hay(&self, largo: &str) -> bool {
        self.puestas.contains(&largo)
    }

    /// De las opciones nombradas, la última que se dio en la línea: «la última fuente gana» sin
    /// que la orden relea los argumentos en bruto.
    pub fn ultima(&self, entre: &[&str]) -> Option<&'static str> {
        self.puestas
            .iter()
            .rev()
            .copied()
            .find(|p| entre.contains(p))
    }

    /// Valor de una opción con valor: la última aparición manda, como en `parseArgs`.
    pub fn valor(&self, largo: &str) -> Option<&str> {
        self.valores
            .iter()
            .rev()
            .find(|(k, _)| *k == largo)
            .map(|(_, v)| v.as_str())
    }

    /// Todos los valores de una opción, en el orden en que vinieron (las de lista y las repetidas).
    pub fn valores<'a>(&'a self, largo: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        self.valores
            .iter()
            .filter(move |(k, _)| *k == largo)
            .map(|(_, v)| v.as_str())
    }

    /// Argumentos posicionales, en orden.
    pub fn posicionales(&self) -> &[String] {
        &self.posicionales
    }

    /// Nombre corto de la suborden elegida, si la gramática las tiene.
    pub fn suborden(&self) -> Option<&'static str> {
        self.suborden
    }
}

/// Resultado de analizar una línea de órdenes.
#[derive(Debug)]
pub enum Lectura {
    /// Todo en orden: la orden sigue.
    Leidos(Leidos),
    /// Se pidió la ayuda: este es su texto (el de la suborden si se pidió tras su nombre), que se
    /// imprime por stdout sin hacer nada más.
    Ayuda(String),
    /// Uso erróneo en esta (sub)orden.
    Uso {
        /// A quién remite la línea «prueba `engram … --help`».
        gramatica: &'static Gramatica,
        /// Qué falla, con la opción culpable.
        motivo: String,
    },
}
