//! El informe de `health`: cada comprobación, su remedio accionable y el veredicto. Es la forma
//! JSON que devolvía `runHealthCheck` (`{ok, summary, fails, warns, checks}`) y que leen la
//! herramienta MCP, el panel y el instalador; las claves van en inglés porque son ese contrato.
//!
//! Puerta pública (del módulo padre): [`Estado`], [`Remedio`], [`Comprobacion`], [`Informe`].

use crate::json::{objeto, Objeto, Valor};

/// Gravedad de una comprobación.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Estado {
    /// Todo bien.
    Ok,
    /// Mejora o integración incompleta: el motor funciona.
    Aviso,
    /// Algo que rompe la integración (el veredicto sale «FALTA»).
    Fallo,
}

impl Estado {
    /// Nombre en el contrato JSON (`ok`, `warn`, `fail`).
    pub fn nombre(self) -> &'static str {
        match self {
            Estado::Ok => "ok",
            Estado::Aviso => "warn",
            Estado::Fallo => "fail",
        }
    }
}

/// Remedio accionable de una comprobación que no está en verde: lo que un clic de la interfaz
/// puede DISPARAR. Solo lo llevan las comprobaciones cuyo detalle ya nombra ese remedio.
///
/// Es el único dueño de qué remedios existen y de su forma en el contrato JSON (`fix`). Una orden
/// viaja como lista de argumentos de `engram`, NUNCA como texto de shell: quien la lanza (la
/// extensión) pone el ejecutable y abre el proceso sin intérprete, así que no hay nada que
/// escapar ni un texto remoto que teclear en una terminal. Por eso ningún remedio nombra `npm` ni
/// `node`: lo que aún no tenga una orden de `engram` equivalente se queda en el texto del detalle
/// y no lleva remedio ejecutable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Remedio {
    /// Llamar a la herramienta MCP de ese nombre (`kind: 'tool'`).
    Herramienta {
        /// Nombre de la herramienta.
        valor: &'static str,
        /// Rótulo del botón.
        etiqueta: String,
    },
    /// Lanzar el propio ejecutable con esos argumentos (`kind: 'orden'`).
    Orden {
        /// Argumentos que siguen a `engram` (la primera es la suborden).
        args: Vec<String>,
        /// Rótulo del botón.
        etiqueta: String,
    },
}

impl Remedio {
    /// Re-cablear los hooks: lo hace el instalador (`engram instalar --apply`).
    pub fn hooks() -> Remedio {
        Remedio::orden(&["instalar", "--apply"])
    }

    /// Dejar en orden una actualización cortada (`engram actualizar --recuperar`).
    pub fn recuperar_actualizacion() -> Remedio {
        Remedio::orden(&["actualizar", "--recuperar"])
    }

    /// Dejar el embebedor activo asegurado y el corpus reindexado a él (`engram cambiar-embebedor
    /// qwen-gguf`, el porte de `use-embedder.js`: baja el modelo si falta y reindexa).
    pub fn usar_qwen() -> Remedio {
        Remedio::orden(&[
            "cambiar-embebedor",
            crate::recall::anclajes::BACKEND_POR_DEFECTO,
        ])
    }

    /// Reindexar el corpus al embebedor activo (`engram almacen reindexar`, el porte de
    /// `reindex.js`).
    pub fn reindexar() -> Remedio {
        Remedio::orden(&["almacen", "reindexar"])
    }

    /// La herramienta `repair`.
    pub fn reparar() -> Remedio {
        Remedio::Herramienta {
            valor: "repair",
            etiqueta: "Reparar (tool repair)".to_string(),
        }
    }

    /// La orden que el usuario teclearía en una terminal para hacer lo mismo que este remedio, para
    /// los textos de los detalles: así el texto y el botón no pueden discrepar. La herramienta
    /// `repair` es la única de tipo herramienta y su equivalente de consola es `almacen reparar`.
    pub fn orden_manual(&self) -> String {
        match self {
            Remedio::Orden { args, .. } => format!("engram {}", args.join(" ")),
            Remedio::Herramienta { .. } => "engram almacen reparar".to_string(),
        }
    }

    /// Una orden de `engram` con esos argumentos, rotulada «Ejecutar engram <args>». Privada: las
    /// órdenes que existen son las de arriba, así la lista de remedios tiene un solo sitio.
    fn orden(args: &[&str]) -> Remedio {
        Remedio::Orden {
            etiqueta: format!("Ejecutar engram {}", args.join(" ")),
            args: args.iter().map(|a| (*a).to_string()).collect(),
        }
    }

    fn a_json(&self) -> Valor {
        match self {
            Remedio::Herramienta { valor, etiqueta } => objeto([
                ("kind", Valor::Texto("tool".to_string())),
                ("value", Valor::Texto((*valor).to_string())),
                ("label", Valor::Texto(etiqueta.clone())),
            ]),
            Remedio::Orden { args, etiqueta } => objeto([
                ("kind", Valor::Texto("orden".to_string())),
                (
                    "args",
                    Valor::Lista(args.iter().map(|a| Valor::Texto(a.clone())).collect()),
                ),
                ("label", Valor::Texto(etiqueta.clone())),
            ]),
        }
    }
}

/// Una comprobación del informe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comprobacion {
    /// Identificador estable (`bd`, `hook_stop`...): lo usan la interfaz y el instalador.
    pub id: String,
    /// Rótulo legible.
    pub etiqueta: String,
    /// Gravedad.
    pub estado: Estado,
    /// Qué se vio y, si no está en verde, qué hacer.
    pub detalle: String,
    /// Remedio accionable (nunca en una comprobación en verde).
    pub remedio: Option<Remedio>,
    /// Un fallo que NO es una validación rota sino algo que queda por hacer a mano mientras Engram
    /// funciona (hoy: clientes que siguen arrancando la 4.x). Lo declara la comprobación que lo
    /// añade ([`Informe::anadir_por_hacer`]); quien presenta el informe (el cierre del instalador)
    /// pregunta aquí en vez de comparar textos. No viaja en el JSON: el contrato de `health` no cambia.
    pub por_hacer: bool,
}

/// El informe completo, en el orden en que se comprobó.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Informe {
    /// Las comprobaciones.
    pub comprobaciones: Vec<Comprobacion>,
}

impl Informe {
    /// Añade una comprobación (el `add` de Node).
    pub fn anadir(
        &mut self,
        id: &str,
        etiqueta: &str,
        estado: Estado,
        detalle: String,
        remedio: Option<Remedio>,
    ) {
        self.comprobaciones.push(Comprobacion {
            id: id.to_string(),
            etiqueta: etiqueta.to_string(),
            estado,
            detalle,
            remedio,
            por_hacer: false,
        });
    }

    /// Añade un FALLO que es «queda esto por hacer a mano» ([`Comprobacion::por_hacer`]): rompe
    /// [`Informe::ok`] (`verificar` sale con error) pero no es una validación fallida.
    pub fn anadir_por_hacer(
        &mut self,
        id: &str,
        etiqueta: &str,
        detalle: String,
        remedio: Option<Remedio>,
    ) {
        self.anadir(id, etiqueta, Estado::Fallo, detalle, remedio);
        if let Some(c) = self.comprobaciones.last_mut() {
            c.por_hacer = true;
        }
    }

    /// Los fallos que son «queda esto por hacer» (en el orden del informe).
    pub fn por_hacer(&self) -> Vec<&Comprobacion> {
        self.con_estado(Estado::Fallo)
            .filter(|c| c.por_hacer)
            .collect()
    }

    /// Los fallos que SÍ son una validación rota (lo de siempre).
    pub fn fallos_de_validacion(&self) -> Vec<&Comprobacion> {
        self.con_estado(Estado::Fallo)
            .filter(|c| !c.por_hacer)
            .collect()
    }

    fn con_estado(&self, estado: Estado) -> impl Iterator<Item = &Comprobacion> {
        self.comprobaciones
            .iter()
            .filter(move |c| c.estado == estado)
    }

    /// ¿Hay un aviso de la comprobación `id`? (`report.warns.includes(id)` de Node).
    pub fn avisa(&self, id: &str) -> bool {
        self.con_estado(Estado::Aviso).any(|c| c.id == id)
    }

    /// ¿Integración completa? (ningún fallo; los avisos no la rompen)
    pub fn ok(&self) -> bool {
        self.con_estado(Estado::Fallo).next().is_none()
    }

    /// Resumen de una línea: los rótulos de lo que falta o de los avisos, con su icono (paridad
    /// con Node: lo usan `health`, `verificar` y la preparación tal cual).
    pub fn resumen(&self) -> String {
        let texto = self.resumen_sin_icono();
        if !self.ok() {
            format!("❌ {texto}")
        } else if self.con_estado(Estado::Aviso).next().is_none() {
            format!("✅ {texto}")
        } else {
            texto
        }
    }

    /// El texto de [`Informe::resumen`] sin su icono. Quien imprime con un nivel que ya antepone
    /// el suyo (el instalador, vía `Consola::log`) usa este, para que salga un solo icono; el
    /// texto lo decide solo este método, así que ambas formas no pueden divergir.
    pub fn resumen_sin_icono(&self) -> String {
        let rotulos = |e: Estado| {
            self.con_estado(e)
                .map(|c| c.etiqueta.as_str())
                .collect::<Vec<_>>()
        };
        let fallos = rotulos(Estado::Fallo);
        if !fallos.is_empty() {
            return format!("FALTA: {}", fallos.join("; "));
        }
        let avisos = rotulos(Estado::Aviso);
        if avisos.is_empty() {
            "TODO EN VERDE".to_string()
        } else {
            format!(
                "OK con {} aviso(s) menor(es): {}",
                avisos.len(),
                avisos.join("; ")
            )
        }
    }

    /// La forma JSON de `runHealthCheck`.
    pub fn a_json(&self) -> Valor {
        let ids = |e: Estado| {
            Valor::Lista(
                self.con_estado(e)
                    .map(|c| Valor::Texto(c.id.clone()))
                    .collect(),
            )
        };
        let checks = self
            .comprobaciones
            .iter()
            .map(|c| {
                let mut o = Objeto::new();
                o.insertar("id", Valor::Texto(c.id.clone()));
                o.insertar("label", Valor::Texto(c.etiqueta.clone()));
                o.insertar("status", Valor::Texto(c.estado.nombre().to_string()));
                o.insertar("detail", Valor::Texto(c.detalle.clone()));
                if let Some(r) = &c.remedio {
                    o.insertar("fix", r.a_json());
                }
                Valor::Objeto(o)
            })
            .collect();
        objeto([
            ("ok", Valor::Booleano(self.ok())),
            ("summary", Valor::Texto(self.resumen())),
            ("fails", ids(Estado::Fallo)),
            ("warns", ids(Estado::Aviso)),
            ("checks", Valor::Lista(checks)),
        ])
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::json::escribir;

    fn json(r: &Remedio) -> String {
        escribir(&r.a_json()).unwrap()
    }

    /// Los remedios ejecutables son órdenes de `engram` en forma estructurada: lista de
    /// argumentos, nunca un texto para un shell.
    #[test]
    fn las_ordenes_viajan_como_argumentos_y_la_herramienta_no_cambia() {
        assert_eq!(
            json(&Remedio::hooks()),
            r#"{"kind":"orden","args":["instalar","--apply"],"label":"Ejecutar engram instalar --apply"}"#
        );
        assert_eq!(
            json(&Remedio::recuperar_actualizacion()),
            r#"{"kind":"orden","args":["actualizar","--recuperar"],"label":"Ejecutar engram actualizar --recuperar"}"#
        );
        assert_eq!(
            json(&Remedio::usar_qwen()),
            r#"{"kind":"orden","args":["cambiar-embebedor","qwen-gguf"],"label":"Ejecutar engram cambiar-embebedor qwen-gguf"}"#
        );
        assert_eq!(
            json(&Remedio::reindexar()),
            r#"{"kind":"orden","args":["almacen","reindexar"],"label":"Ejecutar engram almacen reindexar"}"#
        );
        assert_eq!(
            json(&Remedio::reparar()),
            r#"{"kind":"tool","value":"repair","label":"Reparar (tool repair)"}"#
        );
    }

    /// Ningún remedio accionable arrastra `npm` ni `node` (no existen sin repositorio de Node) ni
    /// el campo `value` de texto libre que la extensión tecleaba en una terminal.
    #[test]
    fn ningun_remedio_ejecutable_nombra_npm_ni_node() {
        let todos = [
            Remedio::hooks(),
            Remedio::recuperar_actualizacion(),
            Remedio::usar_qwen(),
            Remedio::reindexar(),
            Remedio::reparar(),
        ];
        for r in &todos {
            let texto = json(r);
            assert!(!texto.contains("npm") && !texto.contains("node"), "{texto}");
            if matches!(r, Remedio::Orden { .. }) {
                assert!(!texto.contains("\"value\""), "{texto}");
            }
        }
    }

    /// El remedio sigue colgando de su comprobación en `fix` y el resto de la forma de `health`
    /// no cambia.
    #[test]
    fn el_informe_conserva_su_forma_con_el_remedio_estructurado() {
        let mut informe = Informe::default();
        informe.anadir(
            "hook_stop",
            "Hook Stop",
            Estado::Aviso,
            "no cableado".to_string(),
            Some(Remedio::hooks()),
        );
        informe.anadir("bd", "BD", Estado::Ok, "ok".to_string(), None);
        let texto = escribir(&informe.a_json()).unwrap();
        assert_eq!(
            texto,
            r#"{"ok":true,"summary":"OK con 1 aviso(s) menor(es): Hook Stop","fails":[],"warns":["hook_stop"],"checks":[{"id":"hook_stop","label":"Hook Stop","status":"warn","detail":"no cableado","fix":{"kind":"orden","args":["instalar","--apply"],"label":"Ejecutar engram instalar --apply"}},{"id":"bd","label":"BD","status":"ok","detail":"ok"}]}"#
        );
    }
}
