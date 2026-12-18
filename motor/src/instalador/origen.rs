//! Qué instalación 4.x (Node) se trasladó a esta raíz: el «origen» del traslado.
//!
//! Por qué existe: tras el relevo pueden quedar clientes que siguen arrancando la 4.x y guardando
//! en su base vieja. El instalador solo cambia por su cuenta lo que apunta a ESA 4.x (la que el
//! usuario decidió trasladar); una entrada de otra 4.x puede ser de otra instalación que sigue en
//! uso y no es nuestra para tocarla. Cuál es el origen lo dice el sello del traslado
//! ([`crate::relevo::sello`]); este módulo es el único del instalador que lo lee, así que un
//! cambio de su formato se absorbe aquí.
//!
//! Dueño también de la regla de CONTENCIÓN de rutas («¿está esta ruta dentro de la 4.x?»): por
//! texto normalizado y con la barra como frontera, para que `/v2/x` no cuente como dentro de `/v`.
//! La usan la depuración del `env` heredado y la política de rastros (una carpeta de proyecto
//! dentro de la 4.x no se toca).
//!
//! Puerta pública: [`Origen`].

use super::estilo_ruta::{norm_path, unir};
use crate::relevo::sello;
use crate::tuberia::Plataforma;
use std::path::Path;

/// La raíz de una instalación 4.x vista como origen de un traslado.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origen {
    raiz: String,
}

impl Origen {
    /// El origen registrado en el sello de la instalación `raiz` (la nueva). `None` si no tiene
    /// sello o no se puede leer: sin certeza de qué 4.x se trasladó, nada se cambia solo (todo
    /// queda como aviso) en vez de arriesgarse a tocar la 4.x que el usuario sigue usando.
    pub fn de_la_instalacion(raiz: &str) -> Option<Origen> {
        sello::leer(Path::new(raiz))
            .ok()
            .flatten()
            .map(|s| Origen::de_raiz(&s.raiz_origen.to_string_lossy()))
    }

    /// El origen cuya raíz es `raiz` (la salud lo construye con lo que le da su costura y las
    /// pruebas, a mano).
    pub fn de_raiz(raiz: &str) -> Origen {
        Origen {
            raiz: raiz.to_string(),
        }
    }

    /// ¿Es `raiz` la carpeta del origen (misma ruta normalizada)?
    pub fn es(&self, raiz: &str) -> bool {
        norm_path(raiz) == norm_path(&self.raiz)
    }

    /// ¿Está `ruta` dentro del origen (o es él)? Prefijo de texto normalizado con la barra como
    /// frontera: un prefijo de texto no es contención (`/v2/x` no está en `/v`). Una raíz vacía no
    /// contiene nada.
    pub fn contiene(&self, ruta: &str) -> bool {
        let raiz = norm_path(&self.raiz);
        let ruta = norm_path(ruta.trim());
        !raiz.is_empty()
            && ruta
                .strip_prefix(&raiz)
                .is_some_and(|resto| resto.is_empty() || resto.starts_with('/'))
    }

    /// La raíz tal como se registró.
    pub fn raiz(&self) -> &str {
        &self.raiz
    }

    /// La carpeta `bin/` del origen, donde viven sus guiones de hook (`hook-*.js`).
    pub fn bin(&self, plataforma: Plataforma) -> String {
        unir(plataforma, &[&self.raiz, "bin"])
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::relevo::sello::{escribir, Sello};
    use std::path::PathBuf;

    #[test]
    fn la_contencion_tiene_la_barra_como_frontera() {
        let o = Origen::de_raiz("/v");
        assert!(o.contiene("/v") && o.contiene("/v/data/m.gguf") && o.contiene(" /v/x "));
        assert!(!o.contiene("/v2/x") && !o.contiene("/otro"));
        assert!(!Origen::de_raiz("").contiene("/v"));
        let w = Origen::de_raiz("C:\\Viejo\\Engram");
        assert!(w.contiene("c:/viejo/engram/data/m.gguf") && w.es("c:/viejo/engram/"));
    }

    #[test]
    fn el_origen_sale_del_sello_y_sin_sello_no_hay() {
        let d = std::env::temp_dir().join(format!("engram-origen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let raiz = d.to_string_lossy().into_owned();
        assert_eq!(Origen::de_la_instalacion(&raiz), None);
        escribir(
            &d,
            &Sello {
                raiz_origen: PathBuf::from("/n/o"),
                base_origen: PathBuf::from("/n/o/data/memories.db"),
                copiada_ms: 1,
                foto: None,
                huella_destino: None,
            },
        )
        .unwrap();
        let o = Origen::de_la_instalacion(&raiz).unwrap();
        assert!(o.es("/n/o") && o.raiz() == "/n/o");
        assert_eq!(o.bin(Plataforma::Posix), "/n/o/bin");
        let _ = std::fs::remove_dir_all(&d);
    }
}
