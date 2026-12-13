//! Reemplazo y división sobre una [`Regex`]: `String.prototype.replace` y `split`.
//!
//! Por qué viven aparte de la búsqueda: son composiciones de `buscar_desde`, sin acceso
//! al ejecutor, y juntas harían de `mod.rs` un fichero que mezcla dos cometidos.
//!
//! Puerta pública: los métodos [`Regex::reemplazar`], [`Regex::reemplazar_con`],
//! [`Regex::dividir`] y [`Regex::dividir_sin_grupos`].

use super::{Coincidencia, Regex};
use crate::error::ErrorRegex;

/// Expande una plantilla de `replace` (`GetSubstitution` de ECMAScript) sobre `m`.
///
/// `$$`, `$&`, `` $` ``, `$'`, `$n` y `$nn`; cualquier otro `$x` es texto literal.
/// `$<nombre>` es literal porque el motor no admite grupos con nombre (con ellos ausentes,
/// JavaScript también lo deja literal). Un `$n` que apunta a un grupo inexistente se deja
/// tal cual; uno que apunta a un grupo que no participó se sustituye por la cadena vacía.
fn expandir(plantilla: &str, m: &Coincidencia<'_>, salida: &mut String) {
    let b = plantilla.as_bytes();
    let total = m.num_grupos();
    let mut i = 0;
    let mut desde = 0; // inicio del tramo literal pendiente de copiar
    while i < b.len() {
        if b[i] != b'$' || i + 1 >= b.len() {
            i += 1;
            continue;
        }
        let siguiente = b[i + 1];
        let consumidos = match siguiente {
            b'$' => {
                salida.push_str(&plantilla[desde..i]);
                salida.push('$');
                2
            }
            b'&' => {
                salida.push_str(&plantilla[desde..i]);
                salida.push_str(m.texto());
                2
            }
            b'`' => {
                salida.push_str(&plantilla[desde..i]);
                salida.push_str(m.antes());
                2
            }
            b'\'' => {
                salida.push_str(&plantilla[desde..i]);
                salida.push_str(m.despues());
                2
            }
            d if d.is_ascii_digit() => {
                let d1 = (d - b'0') as usize;
                let dos_digitos = b.get(i + 2).copied().filter(u8::is_ascii_digit);
                let (mut cuenta, mut indice) = match dos_digitos {
                    Some(d2) => (2, d1 * 10 + (d2 - b'0') as usize),
                    None => (1, d1),
                };
                // `$12` con menos de 12 grupos se lee como `$1` seguido de un `2`.
                if cuenta == 2 && indice > total {
                    cuenta = 1;
                    indice = d1;
                }
                if (1..=total).contains(&indice) {
                    salida.push_str(&plantilla[desde..i]);
                    salida.push_str(m.grupo(indice).unwrap_or(""));
                    1 + cuenta
                } else {
                    // Referencia a un grupo inexistente: JavaScript la deja literal.
                    // Se consumen los dígitos para que `$00` no se reinterprete.
                    i += 1 + cuenta;
                    continue;
                }
            }
            _ => {
                i += 1;
                continue;
            }
        };
        i += consumidos;
        desde = i;
    }
    salida.push_str(&plantilla[desde..]);
}

impl Regex {
    /// Equivale a `texto.replace(re, plantilla)`: sustituye la primera coincidencia, o todas
    /// si el patrón lleva la bandera `g`. La plantilla admite `$$`, `$&`, `` $` ``, `$'`,
    /// `$1`..`$99`.
    ///
    /// # Errors
    ///
    /// [`ErrorRegex::LimitePasos`] si la búsqueda agota su presupuesto de pasos.
    pub fn reemplazar(&self, texto: &str, plantilla: &str) -> Result<String, ErrorRegex> {
        self.reemplazar_por(texto, |m, salida| expandir(plantilla, m, salida))
    }

    /// Equivale a `texto.replace(re, función)`: `cierre` recibe cada coincidencia (con sus
    /// grupos) y devuelve el texto de reemplazo, que se inserta TAL CUAL (sin `$`).
    ///
    /// # Errors
    ///
    /// [`ErrorRegex::LimitePasos`] si la búsqueda agota su presupuesto de pasos.
    pub fn reemplazar_con<F>(&self, texto: &str, mut cierre: F) -> Result<String, ErrorRegex>
    where
        F: FnMut(&Coincidencia<'_>) -> String,
    {
        self.reemplazar_por(texto, |m, salida| salida.push_str(&cierre(m)))
    }

    fn reemplazar_por<F>(&self, texto: &str, mut escribir: F) -> Result<String, ErrorRegex>
    where
        F: FnMut(&Coincidencia<'_>, &mut String),
    {
        let coincidencias = if self.es_global() {
            self.todas(texto)?
        } else {
            self.buscar(texto)?.into_iter().collect()
        };
        let mut salida = String::with_capacity(texto.len());
        let mut ultimo = 0;
        for m in &coincidencias {
            salida.push_str(&texto[ultimo..m.inicio()]);
            escribir(m, &mut salida);
            ultimo = m.fin();
        }
        salida.push_str(&texto[ultimo..]);
        Ok(salida)
    }

    /// Rangos de las partes de `String.prototype.split(re)` (`None` = grupo que no participó).
    fn partes_de_division(
        &self,
        texto: &str,
    ) -> Result<Vec<Option<std::ops::Range<usize>>>, ErrorRegex> {
        let tamano = texto.len();
        if tamano == 0 {
            // Cadena vacía: [] si el patrón la casa entera, [""] si no.
            return Ok(if self.buscar_desde(texto, 0)?.is_some() {
                Vec::new()
            } else {
                vec![Some(0..0)]
            });
        }
        let mut partes = Vec::new();
        let mut p = 0; // inicio de la parte en curso
        let mut q = 0; // posición desde la que se busca
        while q < tamano {
            // `split` prueba cada posición con una coincidencia pegajosa; buscar desde `q`
            // da la misma primera posición que casa, sin reintentarlas una a una.
            let Some(m) = self.buscar_desde(texto, q)? else {
                break;
            };
            if m.inicio() >= tamano {
                break;
            }
            if m.fin() == p {
                // Coincidencia vacía pegada al final de la parte anterior: no divide.
                q = m.inicio() + texto[m.inicio()..].chars().next().map_or(1, char::len_utf8);
                continue;
            }
            partes.push(Some(p..m.inicio()));
            for i in 1..=m.num_grupos() {
                partes.push(m.rango_grupo(i));
            }
            p = m.fin();
            q = p;
        }
        partes.push(Some(p..tamano));
        Ok(partes)
    }

    /// Equivale a `texto.split(re)`. Los grupos de captura se intercalan entre las partes
    /// (como en JavaScript) y uno que no participó aparece como `None`.
    ///
    /// # Errors
    ///
    /// [`ErrorRegex::LimitePasos`] si la búsqueda agota su presupuesto de pasos.
    pub fn dividir(&self, texto: &str) -> Result<Vec<Option<String>>, ErrorRegex> {
        Ok(self
            .partes_de_division(texto)?
            .into_iter()
            .map(|r| r.map(|r| texto[r].to_string()))
            .collect())
    }

    /// `split` para patrones SIN grupos de captura: devuelve las partes como trozos del
    /// texto original, sin copiar. Con grupos devuelve [`ErrorRegex::NoSoportado`] en lugar
    /// de descartar en silencio lo que JavaScript intercalaría.
    ///
    /// # Errors
    ///
    /// [`ErrorRegex::NoSoportado`] si el patrón tiene grupos de captura, en lugar de descartar en
    /// silencio lo que JavaScript intercalaría; [`ErrorRegex::LimitePasos`] si la búsqueda agota su
    /// presupuesto de pasos.
    pub fn dividir_sin_grupos<'t>(&self, texto: &'t str) -> Result<Vec<&'t str>, ErrorRegex> {
        if self.num_grupos() > 0 {
            return Err(ErrorRegex::NoSoportado {
                posicion: 0,
                detalle:
                    "dividir_sin_grupos con un patrón que tiene grupos de captura; usa dividir"
                        .to_string(),
            });
        }
        Ok(self
            .partes_de_division(texto)?
            .into_iter()
            .flatten()
            .map(|r| &texto[r])
            .collect())
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn re(p: &str, b: &str) -> Regex {
        Regex::nueva(p, b).unwrap()
    }

    #[test]
    fn plantillas() {
        let r = re("(b)(x)?", "");
        assert_eq!(r.reemplazar("abc", "[$1|$2|$&|$$]").unwrap(), "a[b||b|$]c");
        assert_eq!(r.reemplazar("abc", "<$`>").unwrap(), "a<a>c");
        assert_eq!(r.reemplazar("abc", "<$'>").unwrap(), "a<c>c");
        assert_eq!(
            r.reemplazar("abc", "$0 $3 $<n> $").unwrap(),
            "a$0 $3 $<n> $c"
        );
        assert_eq!(r.reemplazar("abc", "$10").unwrap(), "ab0c");
        assert_eq!(r.reemplazar("abc", "$01").unwrap(), "abc");
    }

    #[test]
    fn global_y_no_global() {
        assert_eq!(re("a", "").reemplazar("aaa", "b").unwrap(), "baa");
        assert_eq!(re("a", "g").reemplazar("aaa", "b").unwrap(), "bbb");
        assert_eq!(re("", "g").reemplazar("ab", "-").unwrap(), "-a-b-");
    }

    #[test]
    fn con_cierre() {
        let r = re(r"\d+", "g");
        let s = r
            .reemplazar_con("a1b22", |m| format!("<{}>", m.texto().len()))
            .unwrap();
        assert_eq!(s, "a<1>b<2>");
    }

    #[test]
    fn division() {
        fn d<'t>(p: &str, t: &'t str) -> Vec<&'t str> {
            re(p, "").dividir_sin_grupos(t).unwrap()
        }
        assert_eq!(d(r"\r?\n", "a\r\nb\nc"), vec!["a", "b", "c"]);
        assert_eq!(d("", "abc"), vec!["a", "b", "c"]);
        assert_eq!(d(",", ",a,"), vec!["", "a", ""]);
        assert_eq!(d(",", ""), vec![""]);
        assert_eq!(d("", ""), Vec::<&str>::new());
        assert_eq!(
            d(r"(?<=[.!?])\s+", "Hola. Que tal? Bien"),
            vec!["Hola.", "Que tal?", "Bien"]
        );
    }

    #[test]
    fn division_con_grupos() {
        let v = re("(,)|(;)", "").dividir("a,b;c").unwrap();
        let esperado: Vec<Option<String>> = vec![
            Some("a".into()),
            Some(",".into()),
            None,
            Some("b".into()),
            None,
            Some(";".into()),
            Some("c".into()),
        ];
        assert_eq!(v, esperado);
        assert!(re("(,)", "").dividir_sin_grupos("a,b").is_err());
    }
}
