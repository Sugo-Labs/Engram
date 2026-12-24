//! Cómo de cerca está un pendiente de la carpeta de la sesión. Único dueño de la regla: la usan
//! `pending` y los hooks.
//!
//! Por qué no basta con «mismo proyecto»: el proyecto de un pendiente es el nombre de una carpeta, y
//! se trabaja desde la carpeta que agrupa varios proyectos, desde una subcarpeta de uno o desde un
//! árbol de trabajo de git con otro nombre. Cada caso es un [`Nivel`] y un pendiente se queda con el
//! primero que cumpla. Los nombres se casan por clave de casado y con los proyectos unidos ya
//! traducidos ([`NombresDeProyecto`]).
//!
//! Lo que hay en el disco entra por [`Disco`]: el resto es puro. [`Lugar::nuevo`] lo mira UNA vez y
//! después [`Lugar::nivel`] contesta sin tocar nada, así que medir cientos de pendientes no cuesta
//! más lecturas. Las carpetas las manda otro proceso: una de red no se va a mirar nunca (ver
//! [`es_ruta_de_red`]).
//!
//! Puerta pública: [`Lugar`], [`Nivel`], [`Disco`] y [`DiscoReal`].

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::almacen::nombres_proyecto::NombresDeProyecto;
use crate::lectura_acotada::leer_acotado;
use crate::rutas::ajena::{es_ruta_de_red, subcarpetas, subcarpetas_del_proyecto};
use crate::rutas::identidad::{clave, dentro_de_con};
use crate::vocabulario::clave_de_ambito;

/// Entradas que se leen de la carpeta de la sesión: de sobra para una carpeta de proyectos y poco
/// para una descomunal.
const MAX_ENTRADAS: usize = 4_000;
/// Un puntero de árbol de trabajo es una línea con una ruta.
const MAX_BYTES_DEL_PUNTERO: u64 = 4_096;

/// Cercanía de un pendiente, de más a menos.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Nivel {
    /// Es del proyecto de la carpeta, o de ninguno.
    Propio,
    /// Su proyecto es una carpeta que está dentro de la de la sesión.
    Dentro,
    /// Su proyecto es una carpeta que contiene a la de la sesión.
    Encima,
    /// Se apuntó desde esta carpeta, o desde una de dentro, para otro proyecto.
    NacioAqui,
    /// Nada lo une a esta carpeta.
    Lejano,
}

impl Nivel {
    /// ¿Toca aquí por su proyecto, sin más condiciones?
    pub fn es_cercano(self) -> bool {
        self <= Nivel::Encima
    }
}

/// Lo que hace falta mirar en el disco.
pub trait Disco {
    /// Nombres de las carpetas que cuelgan directamente de `carpeta`.
    fn subcarpetas(&self, carpeta: &Path) -> Vec<String>;
    /// Contenido de `<carpeta>/.git` si es un FICHERO (así marca git un árbol de trabajo).
    fn puntero_de_git(&self, carpeta: &Path) -> Option<String>;
}

/// El disco de verdad, con sus topes.
#[derive(Debug, Clone, Copy, Default)]
pub struct DiscoReal;

impl Disco for DiscoReal {
    fn subcarpetas(&self, carpeta: &Path) -> Vec<String> {
        subcarpetas(carpeta, MAX_ENTRADAS).nombres
    }

    fn puntero_de_git(&self, carpeta: &Path) -> Option<String> {
        let ruta = carpeta.join(".git");
        // Sin seguir enlaces: el puntero lo escribe git como fichero normal.
        if !std::fs::symlink_metadata(&ruta).ok()?.is_file() {
            return None;
        }
        String::from_utf8(leer_acotado(&ruta, MAX_BYTES_DEL_PUNTERO).ok()?).ok()
    }
}

/// La carpeta de una sesión y los nombres de proyecto que hay a su alrededor.
#[derive(Debug, Clone, Default)]
pub struct Lugar {
    carpeta: Option<String>,
    propios: HashSet<String>,
    dentro: HashSet<String>,
    encima: HashSet<String>,
}

impl Lugar {
    /// Mira alrededor de `carpeta` (ya validada con [`crate::rutas::ajena::carpeta_ajena`]).
    /// `ambito` es el proyecto de la sesión, `personal` el directorio personal del usuario y
    /// `nombres` las uniones, leídas antes: aquí no se toca el almacén.
    ///
    /// Sin carpeta solo se sabe el proyecto: todo lo demás queda lejano.
    pub fn nuevo(
        nombres: &NombresDeProyecto,
        ambito: Option<&str>,
        carpeta: Option<&str>,
        personal: Option<&str>,
        disco: &dyn Disco,
    ) -> Self {
        let mut lugar = Lugar {
            carpeta: carpeta.map(str::to_owned),
            propios: nombres.clave_vigente(ambito).into_iter().collect(),
            ..Lugar::default()
        };
        let Some(carpeta) = carpeta else {
            return lugar;
        };
        let ruta = Path::new(carpeta);
        let es_personal = personal.is_some_and(|p| clave(p) == clave(carpeta));
        if !es_ruta_de_red(carpeta) {
            let repositorio = disco
                .puntero_de_git(ruta)
                .and_then(|p| repositorio_principal(&p));
            lugar
                .propios
                .extend(nombres.clave_vigente(repositorio.as_deref()));
            // En la carpeta personal y en la raíz de un disco cuelga de todo: no agrupan proyectos.
            if !es_personal && ruta.parent().is_some() {
                let dentro = subcarpetas_del_proyecto(
                    ruta,
                    |c| disco.subcarpetas(c),
                    |n| {
                        nombres
                            .clave_vigente(Some(n))
                            .is_some_and(|k| lugar.propios.contains(&k))
                    },
                );
                lugar.dentro = claves(nombres, dentro);
            }
        }
        lugar.encima = claves(
            nombres,
            ruta.ancestors()
                .skip(1)
                .take_while(|a| !personal.is_some_and(|p| contiene(&a.to_string_lossy(), p)))
                .filter_map(|a| Some(a.file_name()?.to_string_lossy().into_owned())),
        );
        lugar
    }

    /// Nivel de un pendiente de `proyecto` que se apuntó desde la carpeta `origen`.
    pub fn nivel(&self, proyecto: Option<&str>, origen: Option<&str>) -> Nivel {
        let Some(clave) = clave_de_ambito(proyecto) else {
            return Nivel::Propio;
        };
        if self.propios.contains(&clave) {
            Nivel::Propio
        } else if self.dentro.contains(&clave) {
            Nivel::Dentro
        } else if self.encima.contains(&clave) {
            Nivel::Encima
        } else if self
            .carpeta
            .as_deref()
            .zip(origen)
            .is_some_and(|(aqui, origen)| contiene(aqui, origen))
        {
            Nivel::NacioAqui
        } else {
            Nivel::Lejano
        }
    }
}

fn claves(
    nombres: &NombresDeProyecto,
    carpetas: impl IntoIterator<Item = String>,
) -> HashSet<String> {
    carpetas
        .into_iter()
        .filter_map(|n| nombres.clave_vigente(Some(&n)))
        .collect()
}

/// ¿Está `dentro` en `fuera` (o es ella)? Por texto, sin resolver las rutas: la de origen puede ser de
/// red o no existir ya, y resolverla iría a buscarla.
fn contiene(fuera: &str, dentro: &str) -> bool {
    let sin_mirar = |_: &Path| -> std::io::Result<PathBuf> {
        Err(std::io::Error::from(std::io::ErrorKind::Unsupported))
    };
    dentro_de_con(dentro, fuera, sin_mirar)
}

/// Nombre de la carpeta del repositorio al que pertenece un árbol de trabajo, según su `.git`:
/// `gitdir: …/<repo>/.git/worktrees/<árbol>`. Cualquier otra forma (un submódulo, un fichero
/// cualquiera) no dice nada.
fn repositorio_principal(puntero: &str) -> Option<String> {
    let ruta = puntero.lines().next()?.strip_prefix("gitdir:")?.trim();
    let mut partes = ruta.trim_end_matches(['/', '\\']).rsplit(['/', '\\']);
    let _arbol = partes.next()?;
    if partes.next()? != "worktrees" || partes.next()? != ".git" {
        return None;
    }
    partes
        .next()
        .filter(|r| !matches!(*r, "" | "." | ".."))
        .map(str::to_owned)
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::pruebas_comunes::Carpeta;
    use std::cell::RefCell;

    /// Disco de mentira que apunta qué carpetas se le piden.
    #[derive(Default)]
    struct Falso {
        hijas: Vec<String>,
        puntero: Option<String>,
        miradas: RefCell<Vec<PathBuf>>,
    }

    impl Falso {
        fn con_hijas(hijas: &[&str]) -> Self {
            Falso {
                hijas: hijas.iter().map(|h| (*h).to_string()).collect(),
                ..Falso::default()
            }
        }
        fn listadas(&self) -> usize {
            self.miradas.borrow().len()
        }
    }

    impl Disco for Falso {
        fn subcarpetas(&self, carpeta: &Path) -> Vec<String> {
            self.miradas.borrow_mut().push(carpeta.to_path_buf());
            self.hijas.clone()
        }
        fn puntero_de_git(&self, _: &Path) -> Option<String> {
            self.puntero.clone()
        }
    }

    /// `/u/ana/...` escrita como ruta absoluta de la plataforma.
    fn r(ruta: &str) -> String {
        if cfg!(windows) {
            format!("C:{}", ruta.replace('/', "\\"))
        } else {
            ruta.to_string()
        }
    }

    fn lugar(ambito: &str, carpeta: &str, disco: &Falso) -> Lugar {
        Lugar::nuevo(
            &NombresDeProyecto::default(),
            Some(ambito),
            Some(&r(carpeta)),
            Some(&r("/u/ana")),
            disco,
        )
    }

    #[test]
    fn cada_pendiente_se_queda_con_el_primer_nivel_que_cumple() {
        let disco = Falso::con_hijas(&["Motor", "Panel"]);
        let l = lugar("Taller", "/u/ana/Obras/Taller", &disco);
        let aqui = r("/u/ana/Obras/Taller/Motor/src");
        assert_eq!(l.nivel(None, None), Nivel::Propio);
        assert_eq!(l.nivel(Some("  "), None), Nivel::Propio);
        assert_eq!(l.nivel(Some("TÁLLER"), None), Nivel::Propio);
        assert_eq!(l.nivel(Some("motor"), Some(&aqui)), Nivel::Dentro);
        assert_eq!(l.nivel(Some("obras"), Some(&aqui)), Nivel::Encima);
        assert_eq!(l.nivel(Some("web"), Some(&aqui)), Nivel::NacioAqui);
        assert_eq!(
            l.nivel(Some("web"), Some(&r("/u/ana/Obras/Taller"))),
            Nivel::NacioAqui
        );
        // Un nombre que empieza igual no es estar dentro.
        assert_eq!(
            l.nivel(Some("web"), Some(&r("/u/ana/Obras/Taller2"))),
            Nivel::Lejano
        );
        assert_eq!(l.nivel(Some("web"), None), Nivel::Lejano);
    }

    #[test]
    fn solo_los_tres_primeros_niveles_son_cercanos() {
        let cercanos = [Nivel::Propio, Nivel::Dentro, Nivel::Encima];
        assert!(cercanos.iter().all(|n| n.es_cercano()));
        assert!(!Nivel::NacioAqui.es_cercano() && !Nivel::Lejano.es_cercano());
    }

    #[test]
    fn la_carpeta_personal_y_las_de_mas_arriba_no_dan_nombre_a_nada() {
        let vacio = Falso::default();
        let l = lugar("x", "/u/ana/Obras/Taller", &vacio);
        assert_eq!(l.nivel(Some("obras"), None), Nivel::Encima);
        for arriba in ["ana", "u"] {
            assert_eq!(l.nivel(Some(arriba), None), Nivel::Lejano, "{arriba}");
        }
        // Desde la propia carpeta personal, lo que cuelga de ella no está «dentro».
        let disco = Falso::con_hijas(&["Obras"]);
        let personal = lugar("x", "/u/ana", &disco);
        assert_eq!(personal.nivel(Some("obras"), None), Nivel::Lejano);
        assert_eq!(disco.listadas(), 0, "la personal no se lista");
        // Fuera de la personal cuentan todas las de encima.
        let fuera = lugar("x", "/datos/Obras/Taller", &vacio);
        assert_eq!(fuera.nivel(Some("datos"), None), Nivel::Encima);
    }

    #[test]
    fn ni_la_raiz_de_un_disco_ni_una_carpeta_de_red_se_listan() {
        let disco = Falso {
            puntero: Some("gitdir: /x/Repo/.git/worktrees/a".into()),
            ..Falso::con_hijas(&["Motor"])
        };
        let raiz = lugar("x", "/", &disco);
        assert_eq!(raiz.nivel(Some("motor"), None), Nivel::Lejano);
        let red = Lugar::nuevo(
            &NombresDeProyecto::default(),
            Some("x"),
            Some(r"\\servidor\obras\Taller"),
            None,
            &disco,
        );
        assert_eq!(red.nivel(Some("motor"), None), Nivel::Lejano);
        assert_eq!(red.nivel(Some("repo"), None), Nivel::Lejano);
        assert_eq!(disco.listadas(), 0);
    }

    #[test]
    fn sin_carpeta_solo_se_sabe_el_proyecto() {
        let disco = Falso::con_hijas(&["Motor"]);
        let l = Lugar::nuevo(
            &NombresDeProyecto::default(),
            Some("Taller"),
            None,
            None,
            &disco,
        );
        assert_eq!(l.nivel(Some("taller"), None), Nivel::Propio);
        assert_eq!(l.nivel(Some("motor"), Some(&r("/u"))), Nivel::Lejano);
        assert_eq!(disco.listadas(), 0);
    }

    #[test]
    fn un_arbol_de_trabajo_vale_tambien_por_su_repositorio() {
        let disco = Falso {
            puntero: Some("gitdir: C:/obras/Taller/.git/worktrees/taller-5.2\n".into()),
            ..Falso::default()
        };
        let l = lugar("taller-5.2", "/u/ana/arboles/taller-5.2", &disco);
        assert_eq!(l.nivel(Some("taller"), None), Nivel::Propio);
        assert_eq!(l.nivel(Some("taller-5.2"), None), Nivel::Propio);

        for (puntero, esperado) in [
            (r"gitdir: C:\o\Repo\.git\worktrees\a", Some("Repo")),
            ("gitdir: ../Repo/.git/worktrees/a/", Some("Repo")),
            // Un submódulo, un puntero sin repositorio y basura.
            ("gitdir: ../.git/modules/lib", None),
            ("gitdir: ../.git/worktrees/a", None),
            ("gitdir: /.git/worktrees/a", None),
            ("gitdir:", None),
            ("Repo/.git/worktrees/a", None),
            ("", None),
        ] {
            assert_eq!(
                repositorio_principal(puntero).as_deref(),
                esperado,
                "{puntero}"
            );
        }
    }

    #[test]
    fn el_disco_real_lista_un_nivel_y_acota_el_puntero() {
        let dir = Carpeta::nueva();
        std::fs::create_dir_all(dir.fichero("Motor/Nieta")).unwrap();
        std::fs::write(dir.fichero("suelto.txt"), "x").unwrap();
        let raiz = dir.fichero("");
        assert_eq!(DiscoReal.subcarpetas(&raiz), ["Motor"]);
        assert_eq!(DiscoReal.puntero_de_git(&raiz), None);
        let git = dir.fichero(".git");
        std::fs::write(&git, "gitdir: /x/R/.git/worktrees/a").unwrap();
        assert!(DiscoReal.puntero_de_git(&raiz).is_some());
        std::fs::write(&git, "a".repeat(5_000)).unwrap();
        assert_eq!(DiscoReal.puntero_de_git(&raiz), None, "pasa del tope");
        std::fs::remove_file(&git).unwrap();
        std::fs::create_dir(&git).unwrap();
        assert_eq!(DiscoReal.puntero_de_git(&raiz), None, "un repo normal");
    }
}

#[cfg(test)]
mod pruebas_de_uniones {
    use super::*;
    use crate::almacen::nombres_proyecto::{leer_nombres, unir};
    use crate::almacen::pruebas_comunes::{almacen_vacio, Carpeta};

    fn unidos(pares: &[(&str, &str)]) -> NombresDeProyecto {
        let c = Carpeta::nueva();
        let mut a = almacen_vacio(&c);
        for (viejo, nuevo) in pares {
            a.escribir(|t| unir(t, viejo, nuevo)).unwrap();
        }
        a.leer(leer_nombres).unwrap()
    }

    /// Una carpeta «Cajón» con «Suite» (que tiene dos piezas, y una nieta) y «Otra».
    fn obra() -> Carpeta {
        let dir = Carpeta::nueva();
        for d in [
            "Cajón/Suite/Pieza A/Nieta",
            "Cajón/Suite/Pieza B",
            "Cajón/Otra/Ajena",
        ] {
            std::fs::create_dir_all(dir.fichero(d)).unwrap();
        }
        dir
    }

    fn lugar(nombres: &NombresDeProyecto, ambito: &str, carpeta: &Path) -> Lugar {
        let carpeta = carpeta.to_string_lossy();
        Lugar::nuevo(nombres, Some(ambito), Some(&carpeta), None, &DiscoReal)
    }

    #[test]
    fn una_carpeta_unida_ve_tambien_lo_de_su_subcarpeta_transparente() {
        let dir = obra();
        let cajon = dir.fichero("Cajón");
        let sin = lugar(&NombresDeProyecto::default(), "Cajón", &cajon);
        assert_eq!(sin.nivel(Some("Suite"), None), Nivel::Dentro);
        assert_eq!(sin.nivel(Some("Pieza A"), None), Nivel::Lejano);

        let nombres = unidos(&[("Cajón", "Suite")]);
        let l = lugar(&nombres, "Cajón", &cajon);
        assert_eq!(l.nivel(Some("suite"), None), Nivel::Propio);
        for dentro in ["Pieza A", "Pieza B", "Otra"] {
            assert_eq!(l.nivel(Some(dentro), None), Nivel::Dentro, "{dentro}");
        }
        for fuera in ["Nieta", "Ajena"] {
            assert_eq!(l.nivel(Some(fuera), None), Nivel::Lejano, "{fuera}");
        }
    }

    #[test]
    fn los_nombres_de_dentro_de_encima_y_del_repositorio_se_traducen() {
        let dir = obra();
        let nombres = unidos(&[("Pieza A", "Motor"), ("Cajón", "Obra")]);
        let suite = lugar(&nombres, "Suite", &dir.fichero("Cajón/Suite"));
        assert_eq!(suite.nivel(Some("Motor"), None), Nivel::Dentro);
        assert_eq!(suite.nivel(Some("Obra"), None), Nivel::Encima);

        let arbol = dir.fichero("Cajón/Otra");
        std::fs::write(arbol.join(".git"), "gitdir: /x/Pieza A/.git/worktrees/a").unwrap();
        let l = lugar(&nombres, "Otra", &arbol);
        assert_eq!(l.nivel(Some("motor"), None), Nivel::Propio);
    }
}
