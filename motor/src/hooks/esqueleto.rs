//! Esqueleto común de los hooks «adaptador fino» (familia de `{}` por defecto) y lectura del
//! evento de los hooks mudos.
//!
//! Los hooks de taps y de cosecha de subagente comparten la misma forma: entrada vacía
//! o que no es JSON dan `{}` sin más; un fallo interno da una línea de aviso en stderr
//! y `{}`; y en ningún caso el código de salida deja de ser 0. Centralizarlo evita
//! que cada hook decida por su cuenta qué hacer ante una entrada rara, que es justo
//! donde un hook no debe romper al cliente.
//!
//! Puerta pública: [`adaptador`], [`evento_recortado`], [`evento_crudo`].

use super::{entrada_vacia, Resultado};
use crate::compat_js::recortar_js;
use crate::error::ErrorHook;
use crate::json::{leer, Valor};

/// Aplica el esqueleto: `crudo` vacío (tras `trim` de JS) o no JSON válido dan `{}`;
/// si no, `cuerpo` recibe el valor y decide el resultado. Un `Err` de `cuerpo` sale como
/// `[<etiqueta>] <mensaje>` por stderr más `{}` y código 0.
///
/// `etiqueta` es el prefijo del aviso (`hook-pretooluse`...), el mismo que usaba el guion.
pub fn adaptador(
    etiqueta: &str,
    crudo: &str,
    cuerpo: impl FnOnce(&Valor) -> Result<Resultado, ErrorHook>,
) -> Resultado {
    if entrada_vacia(crudo) {
        return Resultado::vacio();
    }
    let Ok(evento) = leer(crudo) else {
        return Resultado::vacio();
    };
    match cuerpo(&evento) {
        Ok(resultado) => resultado,
        Err(e) => Resultado::vacio().con_aviso(&format!("[{etiqueta}] {e}")),
    }
}

/// Evento de un hook «mudo» cuyo guion HACE `JSON.parse(raw.trim())`: entrada vacía o que no
/// es JSON valen `null` y el hook SIGUE (no sale). Lo usan `stop` y la línea de estado.
///
/// Por qué recortar antes de parsear: el `trim` de JS quita espacios que el analizador de JSON
/// no admite (NBSP, FEFF), y el guion los parseaba ya recortados.
pub fn evento_recortado(crudo: &str) -> Valor {
    leer(recortar_js(crudo)).unwrap_or(Valor::Nulo)
}

/// Evento de un hook «mudo» cuyo guion comprueba `raw.trim()` pero parsea `raw` SIN recortar
/// (`precompact`, `session-end`): igual que [`evento_recortado`] salvo que un espacio no
/// JSON en los bordes (NBSP) invalida la lectura y el evento queda en `null`.
pub fn evento_crudo(crudo: &str) -> Valor {
    if entrada_vacia(crudo) {
        return Valor::Nulo;
    }
    leer(crudo).unwrap_or(Valor::Nulo)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn eventos_de_hooks_mudos() {
        assert_eq!(evento_recortado(""), Valor::Nulo);
        assert_eq!(evento_recortado("{bad"), Valor::Nulo);
        assert_eq!(evento_recortado("\u{A0}5\u{A0}"), Valor::Numero(5.0));
        assert_eq!(evento_crudo("\u{A0}5\u{A0}"), Valor::Nulo);
        assert_eq!(evento_crudo(" 5 \n"), Valor::Numero(5.0));
        assert_eq!(evento_crudo("  "), Valor::Nulo);
    }

    #[test]
    fn ramas_del_esqueleto() {
        let ok = |_: &Valor| Ok(Resultado::json(&Valor::Booleano(true)));
        assert_eq!(adaptador("x", "  \n", ok).stdout, "{}");
        assert_eq!(adaptador("x", "{bad", ok).stdout, "{}");
        assert_eq!(adaptador("x", "5", ok).stdout, "true");
        let r = adaptador("hook-x", "{}", |_| {
            Err(ErrorHook::EntradaNula { campo: "a" })
        });
        assert_eq!(r.stdout, "{}");
        assert_eq!(r.codigo, 0);
        assert!(r.stderr.starts_with("[hook-x] "));
        assert!(r.stderr.ends_with('\n'));
    }
}
