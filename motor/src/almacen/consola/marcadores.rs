//! DUEÑO ÚNICO, en Rust, de los marcadores de ruta con que las pruebas comparan lo que produce
//! Rust con los oráculos versionados (solo `cargo test`).
//!
//! La otra mitad es `tests/datos/comun_rutas.mjs`: los generadores escriben el oráculo con la raíz,
//! el hogar y la carpeta temporal de SU máquina ya sustituidos por marcadores (`@@raiz`, `@@dir`,
//! `@@base`, `@@tmp`, `@@slug`). Aquí se aplica el MISMO algoritmo a lo que produce Rust, así
//! los dos lados llegan a la misma forma canónica en cualquier sistema (Windows o Linux): lo que
//! cuelga de un marcador se escribe con `/` y sin la extensión `.exe`. Si cambia una mitad, cambia
//! la otra.
//!
//! Solo se normalizan rutas de ENTORNO. Una ruta que el producto escribe y que no cuelga de un
//! marcador queda intacta: si una diferencia real quedara tapada, el defecto es de este módulo.

use std::path::Path;

use crate::transcripts::slug_de;

/// Ancho del rótulo de workspace de la sonda de demanda (`hooks::demanda::informe`).
const ANCHO_ROTULO: usize = 40;

/// Una forma de escribir una ruta (o un slug) en un texto, y el marcador que la sustituye.
struct Candidato {
    forma: String,
    marcador: String,
    /// Las rutas arrastran una cola canónica; el slug es un token suelto.
    con_cola: bool,
}

/// Conjunto de marcadores de una prueba. Se construye con [`Marcadores::nuevos`] y `con_*`.
#[derive(Default)]
pub(crate) struct Marcadores {
    /// Ordenados de más largo a más corto: la raíz (`…/raiz`) gana a la carpeta que la contiene.
    candidatos: Vec<Candidato>,
}

/// Caracteres que cortan un tramo de ruta (fin de la cola de un marcador).
fn corta_tramo(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '"' | '\'' | '\\' | '/' | ':' | ';' | ',' | '(' | ')' | '[' | ']' | '<' | '>'
        )
}

/// Si el texto sigue con una letra, cifra, guion o subrayado, el candidato era solo el prefijo de
/// otro nombre y no se marca.
fn es_de_palabra(c: Option<char>) -> bool {
    c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

impl Marcadores {
    /// Conjunto vacío.
    pub(crate) fn nuevos() -> Marcadores {
        Marcadores::default()
    }

    /// Marca `ruta` (tal cual, escapada para JSON y con barras normales) como `marcador`.
    #[must_use]
    pub(crate) fn con_ruta(mut self, marcador: &str, ruta: &Path) -> Marcadores {
        let ruta = ruta.display().to_string();
        let mut formas = vec![
            ruta.clone(),
            ruta.replace('\\', "\\\\"),
            ruta.replace('\\', "/"),
        ];
        formas.dedup();
        for forma in formas {
            self.candidatos.push(Candidato {
                forma,
                marcador: marcador.to_owned(),
                con_cola: true,
            });
        }
        self.ordenar()
    }

    /// Marca el slug que Claude Code da a la carpeta de transcripts de `cwd`.
    #[must_use]
    pub(crate) fn con_slug_de(mut self, marcador: &str, cwd: &Path) -> Marcadores {
        let slug = slug_de(&cwd.display().to_string());
        // La sonda de demanda rotula cada workspace (= slug) con `…` y sus últimos 39 caracteres
        // si pasa de 40; esa cola aún lleva trozos de la ruta de la máquina (el slug es ASCII en
        // las rutas de prueba, así que contar bytes cuenta unidades UTF-16).
        if slug.is_ascii() && slug.len() > ANCHO_ROTULO {
            self.candidatos.push(Candidato {
                forma: format!("…{}", &slug[slug.len() - (ANCHO_ROTULO - 1)..]),
                marcador: format!("{marcador}-cortado"),
                con_cola: false,
            });
        }
        self.candidatos.push(Candidato {
            forma: slug,
            marcador: marcador.to_owned(),
            con_cola: false,
        });
        self.ordenar()
    }

    fn ordenar(mut self) -> Marcadores {
        self.candidatos.retain(|c| !c.forma.is_empty());
        // Estable: a igual longitud manda el orden en que se declararon.
        self.candidatos
            .sort_by_key(|c| std::cmp::Reverse(c.forma.len()));
        self
    }

    fn candidato_en(&self, resto: &str) -> Option<&Candidato> {
        self.candidatos.iter().find(|c| {
            resto.starts_with(&c.forma) && !es_de_palabra(resto[c.forma.len()..].chars().next())
        })
    }

    /// Largo del separador (`\\`, `\` o `/`) con que empieza `resto`; 0 si no hay.
    fn separador(resto: &str) -> usize {
        if resto.starts_with("\\\\") {
            2
        } else if resto.starts_with(['\\', '/']) {
            1
        } else {
            0
        }
    }

    /// Consume la cola de un marcador y la devuelve canónica junto con lo que quedó sin consumir.
    fn cola<'a>(&self, mut resto: &'a str) -> (String, &'a str) {
        let mut salida = String::new();
        loop {
            let largo = Self::separador(resto);
            if largo == 0 {
                break;
            }
            let tras = &resto[largo..];
            // Un candidato (el slug de un cwd) que cuelga de la ruta se marca por su cuenta.
            if self.candidato_en(tras).is_some() {
                salida.push('/');
                resto = tras;
                break;
            }
            let fin = tras.find(corta_tramo).unwrap_or(tras.len());
            // Un separador sin tramo detrás (el `\` de un `\"`) no es de la ruta.
            if fin == 0 {
                break;
            }
            salida.push('/');
            salida.push_str(&tras[..fin]);
            resto = &tras[fin..];
        }
        if salida.len() >= 4 && salida[salida.len() - 4..].eq_ignore_ascii_case(".exe") {
            salida.truncate(salida.len() - 4);
        }
        (salida, resto)
    }

    /// Devuelve `texto` con las rutas de entorno sustituidas por sus marcadores y la cola de cada
    /// una en forma canónica.
    pub(crate) fn marcar(&self, texto: &str) -> String {
        let mut salida = String::with_capacity(texto.len());
        let mut resto = texto;
        while let Some(c) = resto.chars().next() {
            match self.candidato_en(resto) {
                Some(cand) => {
                    salida.push_str(&cand.marcador);
                    resto = &resto[cand.forma.len()..];
                    if cand.con_cola {
                        let (cola, sigue) = self.cola(resto);
                        salida.push_str(&cola);
                        resto = sigue;
                    }
                }
                None => {
                    salida.push(c);
                    resto = &resto[c.len_utf8()..];
                }
            }
        }
        salida
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn de_prueba() -> Marcadores {
        Marcadores::nuevos()
            .con_ruta("@@tmp", Path::new(r"C:\Users\x\Temp\gen-ABC"))
            .con_ruta("@@dir", Path::new(r"C:\Users\x\Temp\gen-ABC\dir-caso"))
            .con_ruta("@@raiz", Path::new(r"C:\Users\x\Temp\gen-ABC\raiz"))
            .con_slug_de(
                "@@slug",
                Path::new(r"C:\Users\x\Temp\gen-ABC\dir-caso\trabajo.x"),
            )
    }

    #[test]
    fn marca_las_tres_formas_y_deja_la_cola_canonica() {
        let m = de_prueba();
        let esperado = "a @@raiz/bin/engram b";
        assert_eq!(
            m.marcar(r"a C:\Users\x\Temp\gen-ABC\raiz\bin\engram.exe b"),
            esperado
        );
        assert_eq!(
            m.marcar(r"a C:\\Users\\x\\Temp\\gen-ABC\\raiz\\bin\\engram.exe b"),
            esperado
        );
        assert_eq!(
            m.marcar("a C:/Users/x/Temp/gen-ABC/raiz/bin/engram.exe b"),
            esperado
        );
        // Linux: la misma ruta sin extensión.
        let linux = Marcadores::nuevos().con_ruta("@@raiz", Path::new("/tmp/gen-Q/raiz"));
        assert_eq!(linux.marcar("a /tmp/gen-Q/raiz/bin/engram b"), esperado);
    }

    #[test]
    fn la_raiz_gana_a_la_carpeta_que_la_contiene() {
        let m = de_prueba();
        assert_eq!(m.marcar(r"C:\Users\x\Temp\gen-ABC\raiz"), "@@raiz");
        assert_eq!(
            m.marcar(r"C:\Users\x\Temp\gen-ABC\dir-caso\hogar"),
            "@@dir/hogar"
        );
        assert_eq!(
            m.marcar(r"C:\Users\x\Temp\gen-ABC\base-datos.db"),
            "@@tmp/base-datos.db"
        );
    }

    #[test]
    fn el_slug_y_el_escape_de_comillas_no_se_comen_la_cola() {
        let m = de_prueba();
        assert_eq!(
            m.marcar(r"C:\Users\x\Temp\gen-ABC\dir-caso\hogar\.claude\projects\C--Users-x-Temp-gen-ABC-dir-caso-trabajo-x."),
            "@@dir/hogar/.claude/projects/@@slug."
        );
        assert_eq!(
            m.marcar(r#"\"C:/Users/x/Temp/gen-ABC/raiz/bin/engram.exe\" --a"#),
            r#"\"@@raiz/bin/engram\" --a"#
        );
        assert_eq!(
            m.marcar("falta C:\\Users\\x\\Temp\\gen-ABC\\raiz\\bin\\engram.exe: no existe"),
            "falta @@raiz/bin/engram: no existe"
        );
    }

    #[test]
    fn no_marca_un_nombre_que_solo_empieza_igual() {
        let m = Marcadores::nuevos().con_ruta("@@dir", Path::new("/tmp/caso-1"));
        assert_eq!(m.marcar("/tmp/caso-12/x"), "/tmp/caso-12/x");
        assert_eq!(m.marcar("/tmp/caso-1/x"), "@@dir/x");
    }

    /// Fallo inyectado (a): si el normalizador tapara una diferencia real, esta prueba caería.
    #[test]
    fn no_toca_lo_que_es_del_producto() {
        let m = de_prueba();
        // Una ruta del producto que no cuelga de ningún marcador, con barras y `.exe` propios.
        let propio = r"usa C:\otra\cosa\herramienta.exe y C:/otra/cosa/x.dll";
        assert_eq!(m.marcar(propio), propio);
        // Bajo un marcador solo cambian el separador y el `.exe` final: el resto del nombre y el
        // contenido siguen distinguiendo una salida de otra.
        assert_ne!(
            m.marcar(r"C:\Users\x\Temp\gen-ABC\raiz\bin\engram.exe"),
            m.marcar(r"C:\Users\x\Temp\gen-ABC\raiz\bin\otro.exe")
        );
        assert_ne!(
            m.marcar(r"C:\Users\x\Temp\gen-ABC\raiz\bin\engram.exe"),
            m.marcar(r"C:\Users\x\Temp\gen-ABC\raiz\bin\engram.dll")
        );
        assert_ne!(m.marcar("modelo=qwen"), m.marcar("modelo=e5"));
    }
}
