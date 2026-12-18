//! Qué instalación 4.x (Node) se trasladó a esta raíz: el «origen» del traslado.
//!
//! Por qué existe: tras el relevo pueden quedar clientes que siguen arrancando la 4.x y guardando
//! en su base vieja. El instalador solo cambia por su cuenta lo que apunta a ESA 4.x (la que el
//! usuario decidió trasladar); una entrada de otra 4.x puede ser de otra instalación que sigue en
//! uso y no es nuestra para tocarla. Cuál es el origen lo dice el sello del traslado
//! ([`crate::relevo::sello`]); este módulo es el único del instalador que lo lee, así que un
//! cambio de su formato se absorbe aquí.
//!
//! «Es el origen» y «está dentro del origen» se deciden con la identidad real de las rutas
//! ([`crate::rutas::identidad`], la misma regla del relevo), no con su texto. Causa raíz: el sello
//! guarda la raíz canónica y una 4.x en una unidad de red, en una ruta UNC, en una unidad de
//! `subst` o con nombre corto aparece escrita de otra forma en los clientes; comparada como texto,
//! ningún rastro «era» el origen y no se migraba ni se bloqueaba nada. La barra es la frontera de la
//! contención, para que `/v2/x` no cuente como dentro de `/v`. La usan la depuración del `env`
//! heredado y la política de rastros (una carpeta de proyecto dentro de la 4.x no se toca).
//!
//! Puerta pública: [`Origen`].

use super::estilo_ruta::unir;
use super::ordenes_propias::raiz_node_de_orden;
use crate::relevo::sello;
use crate::rutas::identidad::{dentro_de_con, misma_ruta_con, resolver_real, Resolutor};
use crate::tuberia::Plataforma;
use std::path::Path;

/// La raíz de una instalación 4.x vista como origen de un traslado.
#[derive(Debug, Clone)]
pub struct Origen {
    raiz: String,
    /// Cómo se resuelve una ruta a su identidad real: el sistema de ficheros, salvo en las pruebas.
    resolutor: Resolutor,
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
            resolutor: resolver_real,
        }
    }

    /// El mismo origen resolviendo las rutas con `resolutor` (pruebas de unidades de red y `subst`
    /// sin montarlas).
    #[cfg(test)]
    pub(crate) fn con_resolutor(self, resolutor: Resolutor) -> Origen {
        Origen { resolutor, ..self }
    }

    /// ¿Es `raiz` la carpeta del origen (la misma identidad real)?
    pub fn es(&self, raiz: &str) -> bool {
        misma_ruta_con(
            Path::new(raiz.trim()),
            Path::new(self.raiz.trim()),
            self.resolutor,
        )
    }

    /// ¿Está `ruta` dentro del origen (o es él)? Una raíz vacía no contiene nada; una ruta sin raíz
    /// (la de un `.env`) nunca está dentro (ver [`dentro_de_con`]).
    pub fn contiene(&self, ruta: &str) -> bool {
        dentro_de_con(ruta, &self.raiz, self.resolutor)
    }

    /// ¿Es `orden` (la de un hook o de la línea de estado) una orden de Node que arranca ESTE
    /// origen? Por la raíz que lleva la orden y con la identidad de [`Self::es`]: comparar el texto
    /// de su carpeta `bin/` fallaba con la misma 4.x escrita de otra forma (unidad de red, `subst`),
    /// y la política daba el hook por del origen mientras la retirada no lo encontraba.
    pub fn es_su_orden(&self, orden: &str) -> bool {
        raiz_node_de_orden(orden).is_some_and(|r| self.es(&r))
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

    /// Resolutor que no toca el disco: cada ruta es ella misma.
    fn identica(ruta: &Path) -> std::io::Result<PathBuf> {
        Ok(ruta.to_path_buf())
    }

    #[test]
    fn la_contencion_tiene_la_barra_como_frontera() {
        let o = Origen::de_raiz("/v").con_resolutor(identica);
        assert!(o.contiene("/v") && o.contiene("/v/data/m.gguf") && o.contiene(" /v/x "));
        assert!(!o.contiene("/v2/x") && !o.contiene("/otro") && !o.contiene("v/x"));
        assert!(!Origen::de_raiz("").contiene("/v"));
        if cfg!(windows) {
            let w = Origen::de_raiz("C:\\Viejo\\Engram").con_resolutor(identica);
            assert!(w.contiene("c:/viejo/engram/data/m.gguf") && w.es("c:/viejo/engram/"));
        }
    }

    /// 5: el sello guarda la raíz canónica y el cliente la escribe por la unidad de red o la de
    /// `subst`: con la identidad real son la misma carpeta (antes, por texto, ninguna lo era).
    #[cfg(windows)]
    #[test]
    fn el_origen_se_reconoce_por_unidad_de_red_y_por_subst() {
        fn unidades(ruta: &Path) -> std::io::Result<PathBuf> {
            let t = ruta.to_string_lossy().to_lowercase();
            for (de, a) in [
                ("z:", r"\\?\UNC\srv\comun"),
                ("s:", r"\\?\C:\Real"),
                (r"\\?\unc\srv\comun", r"\\?\UNC\srv\comun"),
                (r"c:\real", r"\\?\C:\Real"),
            ] {
                if let Some(resto) = t.strip_prefix(de) {
                    return Ok(PathBuf::from(format!("{a}{resto}")));
                }
            }
            Err(std::io::ErrorKind::NotFound.into())
        }
        let red = Origen::de_raiz(r"\\?\UNC\srv\comun\Engram").con_resolutor(unidades);
        assert!(red.es(r"Z:\Engram") && red.contiene(r"Z:\Engram\proyecto\.mcp.json"));
        assert!(!red.es(r"Z:\Engram2"));
        // Y sus órdenes de hook escritas por la unidad de red son suyas (la retirada las encuentra).
        assert!(red.es_su_orden(r#"node "Z:\Engram\bin\hook-stop.js""#));
        assert!(!red.es_su_orden(r#"node "Z:\Otra\bin\hook-stop.js""#));
        let subst = Origen::de_raiz(r"C:\Real\Engram").con_resolutor(unidades);
        assert!(subst.es(r"S:\Engram") && subst.contiene(r"S:\Engram\bin"));
    }

    #[test]
    fn el_origen_sale_del_sello_y_sin_sello_no_hay() {
        let d = std::env::temp_dir().join(format!("engram-origen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let raiz = d.to_string_lossy().into_owned();
        assert!(Origen::de_la_instalacion(&raiz).is_none());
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
