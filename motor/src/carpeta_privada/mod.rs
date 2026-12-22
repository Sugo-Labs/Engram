//! Carpeta privada: único dueño de «en la carpeta de Engram solo entra su usuario».
//!
//! De ella se ejecuta `bin/engram` y se lee la memoria. Si otra cuenta del equipo puede escribir
//! ahí, ejecuta lo que quiera como el usuario; si puede leer, ve lo que recuerda.
//!
//! Qué se vigila lo dice un [`Ambito`]; las reglas, sin disco, están en `decision`; el dueño y los
//! permisos de verdad, en `windows` y `unix`. Dos operaciones:
//! - [`Ambito::examinar`] mira y no cambia nada.
//! - [`Ambito::asegurar`] cierra lo que esté abierto y, si algo es de otra cuenta, no toca nada y
//!   lo dice ([`Informe::negativa`]): quien llama se para.
//!
//! No protege de otro programa del mismo usuario ni de un administrador: ya pueden todo.
//!
//! Puerta pública: [`Ambito`], [`Esfuerzo`], [`Informe`], [`Hallazgo`], [`Que`] y [`crear`].

mod decision;
#[cfg(test)]
mod pruebas;
#[cfg(unix)]
pub(crate) mod unix;
#[cfg(windows)]
pub(crate) mod windows;

#[cfg(unix)]
use unix as sistema;
#[cfg(windows)]
use windows as sistema;

use crate::instalador::datos_producto;
use crate::reintento::con_reintento;
use crate::rutas::identidad::{dentro_de_con, resolver_real};
use crate::rutas::{instalacion, Rutas};
use decision::{decidir, decidir_dentro, Acceso, DeDentro, Decision, Dueno};
use sistema::Objeto;
use std::io;
use std::path::{Path, PathBuf};

/// Tope de carpetas anidadas que se recorren: una cadena más honda desbordaría la pila.
const PROFUNDIDAD_MAXIMA: usize = 128;

/// Lo que cierra una carpeta abierta sin permisos de administrador.
const INSTALAR: &str = "engram instalar --apply";

/// En Unix, con la raíz cerrada nadie llega a lo que hay dentro. En Windows sí: casi todas las
/// cuentas pueden atravesar una carpeta que no pueden abrir, y un permiso puesto en un fichero de
/// dentro vale por su ruta.
const LA_RAIZ_CUBRE_LO_DE_DENTRO: bool = cfg!(unix);

/// Qué es un objeto abierto.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tipo {
    /// Enlace simbólico o unión.
    Enlace,
    Carpeta,
    Fichero,
    /// Socket, tubería con nombre o dispositivo (en Windows no se da).
    Otro,
}

/// Con qué permisos queda lo que se cierra.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Forma {
    /// Los suyos, sin heredar de fuera: su carpeta puede estar abierta.
    Propia,
    /// Los de su carpeta, que ya está cerrada (en Unix no hay herencia: es igual que la otra).
    Heredada,
}

/// Cómo acabó un cierre que el sistema no rechazó.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cierre {
    Hecho,
    /// El disco no guarda permisos (en Windows se sabe antes de intentarlo).
    SinEfecto,
}

/// Qué papel tiene cada sitio vigilado.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Papel {
    /// La raíz de la instalación.
    Raiz,
    /// `bin/`, `data/` o lo que lee el agente, dentro de una raíz que también se vigila.
    Carpeta,
    /// `data/` de un clon, cuya raíz no es nuestra.
    CarpetaSuelta,
    /// Un fichero de dentro: el ejecutable o la base.
    Fichero,
    /// Un fichero que no se fía de su carpeta: el `.env`, y la base, su `-wal` y su `-shm` fuera
    /// de la instalación.
    FicheroSuelto,
    /// La carpeta de una base de fuera: es del usuario y solo se mira.
    CarpetaAjena,
}

impl Papel {
    fn forma(self) -> Forma {
        match self {
            Papel::Raiz | Papel::CarpetaSuelta | Papel::FicheroSuelto | Papel::CarpetaAjena => {
                Forma::Propia
            }
            Papel::Carpeta | Papel::Fichero => Forma::Heredada,
        }
    }

    /// ¿Se mira también lo que contiene?
    fn se_recorre(self) -> bool {
        matches!(self, Papel::Carpeta | Papel::CarpetaSuelta)
    }

    fn cuelga_de_la_raiz(self) -> bool {
        matches!(self, Papel::Carpeta | Papel::Fichero)
    }
}

/// Cuánto se mira al asegurar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Esfuerzo {
    /// Con todo ya cerrado, solo los pocos sitios vigilados (arranque del demonio).
    Arranque,
    /// Además, todo lo que hay dentro de esas carpetas (instalar y actualizar).
    Completo,
}

/// Los sitios que se vigilan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ambito {
    sitios: Vec<(Papel, PathBuf)>,
}

/// Algo que no está bien y qué hacer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hallazgo {
    /// Dónde.
    pub ruta: PathBuf,
    /// Qué pasa.
    pub que: Que,
}

/// Qué puede pasar con un sitio.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Que {
    /// Otras cuentas pueden entrar y se puede cerrar.
    Abierta,
    /// Dentro hay tantos ficheros o carpetas con permiso para otras cuentas.
    AbiertosDentro(usize),
    /// Dentro hay tantos ficheros o carpetas que son de otra cuenta.
    AjenosDentro(usize),
    /// Otras cuentas pueden entrar y el sistema no deja cerrarla (el motivo).
    NoSePudoCerrar(String),
    /// Es de otra cuenta que existe (cuál): no se ejecuta ni se escribe nada.
    DeOtraCuenta(String),
    /// El sistema no deja ni ver de quién es: su dueño ha dejado fuera al usuario. Vale lo mismo.
    PermisosNegados,
    /// Es de una cuenta que ya no existe (su identificador).
    Huerfana(String),
    /// El disco no guarda permisos.
    DiscoSinPermisos,
    /// La base está fuera de la instalación, en una carpeta en la que entran otras cuentas.
    CarpetaDeLaBaseAbierta,
    /// No se pudo mirar por algo que no es una negativa (el motivo).
    SinComprobar(String),
}

/// Lo que se encontró y lo que se cerró.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Informe {
    /// Los sitios que estaban abiertos y ya no lo están.
    pub cerradas: Vec<PathBuf>,
    /// Lo que queda por decir.
    pub hallazgos: Vec<Hallazgo>,
}

/// Un sitio ya mirado.
struct Vista<'a> {
    papel: Papel,
    ruta: &'a Path,
    objeto: Objeto,
    enlace: bool,
    dueno: Dueno,
    decision: Decision,
}

impl Ambito {
    /// Los de la instalación `raiz`: los de [`Ambito::de_la_carpeta`] y el `.env`. En un clon
    /// de desarrollo (o si la carpeta no lleva la marca de instalación), solo `data/` y el `.env`:
    /// la raíz es del usuario y puede contener cualquier otra cosa.
    pub fn de_la_instalacion(raiz: &Path) -> Self {
        let rutas = Rutas::desde_raiz(raiz);
        let mut ambito = if instalacion::es_raiz(raiz) && !rutas.es_repositorio() {
            Self::de_la_carpeta(raiz)
        } else {
            Self {
                sitios: vec![(Papel::CarpetaSuelta, rutas.datos())],
            }
        };
        // Lleva claves de API: es privado aunque lo que lo rodea ya lo proteja o no sea nuestro.
        ambito
            .sitios
            .push((Papel::FicheroSuelto, rutas.archivo_env()));
        ambito
    }

    /// Los de una carpeta que se va a dedicar a Engram, lleve ya la marca o no: ella, `bin/`, el
    /// ejecutable, `data/` y lo que lee el agente (el genoma y las skills), que son instrucciones
    /// que ejecuta en nombre del usuario.
    pub fn de_la_carpeta(raiz: &Path) -> Self {
        let bin = raiz.join("bin");
        let ejecutable = bin.join(format!("engram{}", std::env::consts::EXE_SUFFIX));
        let rutas = Rutas::desde_raiz(raiz);
        let mut sitios = vec![
            (Papel::Raiz, raiz.to_path_buf()),
            (Papel::Carpeta, bin),
            (Papel::Fichero, ejecutable),
            (Papel::Carpeta, rutas.datos()),
            (Papel::Carpeta, rutas.carpeta_de_skills()),
        ];
        sitios.extend(
            datos_producto::carpetas_del_motor(raiz)
                .into_iter()
                .map(|c| (Papel::Carpeta, c)),
        );
        Self { sitios }
    }

    /// Añade la base `ruta`. Fuera de lo que ya se vigila se protegen ella, su `-wal` y su
    /// `-shm`; su carpeta es del usuario y solo se mira.
    #[must_use]
    pub fn con_base(mut self, ruta: &Path) -> Self {
        let Some(carpeta) = ruta.parent().filter(|_| ruta != Path::new(":memory:")) else {
            return self;
        };
        let texto = ruta.to_string_lossy();
        let dentro = self.sitios.iter().any(|(p, s)| {
            matches!(p, Papel::Raiz | Papel::CarpetaSuelta)
                && dentro_de_con(&texto, &s.to_string_lossy(), resolver_real)
        });
        if dentro {
            self.sitios.push((Papel::Fichero, ruta.to_path_buf()));
            return self;
        }
        for sufijo in ["", "-wal", "-shm"] {
            let mut nombre = ruta.as_os_str().to_os_string();
            nombre.push(sufijo);
            self.sitios
                .push((Papel::FicheroSuelto, PathBuf::from(nombre)));
        }
        // Una ruta sin carpeta es relativa a la actual.
        let carpeta = if carpeta.as_os_str().is_empty() {
            Path::new(".")
        } else {
            carpeta
        };
        self.sitios
            .push((Papel::CarpetaAjena, carpeta.to_path_buf()));
        self
    }

    /// Mira todo sin cambiar nada. `a_fondo` incluye lo que hay dentro de las carpetas y
    /// distingue el disco sin permisos (en Unix, creando y borrando un fichero de prueba).
    pub fn examinar(&self, a_fondo: bool) -> Informe {
        let mut informe = Informe::default();
        let vistas = self.mirar(false, &mut informe);
        let cubierto = cubierto_por_la_raiz(&vistas);
        for v in &vistas {
            match v.decision {
                Decision::Cerrar if v.papel == Papel::CarpetaAjena => {
                    informe.anotar(v.ruta, Que::CarpetaDeLaBaseAbierta);
                }
                Decision::Cerrar if a_fondo && disco_sin_permisos(v) => {
                    informe.anotar(v.ruta, Que::DiscoSinPermisos);
                }
                Decision::Cerrar => informe.anotar(v.ruta, Que::Abierta),
                _ => informe.anotar_decision(v),
            }
            if a_fondo && v.decision == Decision::Nada && v.recorrible() && !cubierto {
                let mut dentro = Dentro::solo_mirar();
                dentro.recorrer(v.ruta, 0);
                if dentro.abiertos > 0 {
                    informe.anotar(v.ruta, Que::AbiertosDentro(dentro.abiertos));
                }
                if dentro.ajenos > 0 {
                    informe.anotar(v.ruta, Que::AjenosDentro(dentro.ajenos));
                }
            }
        }
        informe
    }

    /// Cierra lo que esté abierto a otras cuentas. Si algo es de otra cuenta no cambia nada y lo
    /// dice en [`Informe::negativa`]. Lo que no se pueda cerrar queda en los hallazgos.
    pub fn asegurar(&self, esfuerzo: Esfuerzo) -> Informe {
        let mut informe = Informe::default();
        let vistas = self.mirar(true, &mut informe);
        // Todo se mira antes de cambiar nada: con un dueño ajeno no se toca ni lo demás.
        if informe.negativa().is_some() || vistas.iter().any(|v| v.decision == Decision::Negarse) {
            for v in vistas.iter().filter(|v| v.decision == Decision::Negarse) {
                informe.anotar_decision(v);
            }
            return informe;
        }
        let alguna_abierta = vistas.iter().any(|v| {
            v.decision == Decision::Cerrar && (v.papel == Papel::Raiz || v.papel.se_recorre())
        });
        for v in &vistas {
            match v.decision {
                Decision::Cerrar if v.papel == Papel::CarpetaAjena => {
                    informe.anotar(v.ruta, Que::CarpetaDeLaBaseAbierta);
                }
                Decision::Cerrar => v.cerrar(&mut informe),
                _ => informe.anotar_decision(v),
            }
        }
        if (alguna_abierta || esfuerzo == Esfuerzo::Completo) && !cubierto_por_la_raiz(&vistas) {
            for v in vistas.iter().filter(|v| v.recorrible()) {
                if v.decision == Decision::AvisarDelDisco {
                    continue;
                }
                let mut dentro = Dentro::cerrar();
                dentro.recorrer(v.ruta, 0);
                // Con algo ajeno dentro, lo demás que falle se verá al repetirlo ya arreglado.
                if dentro.ajenos > 0 {
                    informe.anotar(v.ruta, Que::AjenosDentro(dentro.ajenos));
                } else if let Some((ruta, motivo)) = dentro.primer_fallo {
                    informe.anotar(&ruta, Que::NoSePudoCerrar(motivo));
                }
            }
        }
        informe
    }

    /// Vuelve a cerrar la base de fuera de la instalación, con el `-wal` y el `-shm` que haya
    /// ahora. Sin una base así no hace nada.
    pub fn proteger_la_base_de_fuera(&self) -> Informe {
        Self {
            sitios: self
                .sitios
                .iter()
                .filter(|(p, _)| *p == Papel::FicheroSuelto)
                .cloned()
                .collect(),
        }
        .asegurar(Esfuerzo::Arranque)
    }

    fn mirar<'a>(&'a self, cambiar: bool, informe: &mut Informe) -> Vec<Vista<'a>> {
        let mut vistas: Vec<Vista<'a>> = Vec::with_capacity(self.sitios.len());
        for (papel, ruta) in &self.sitios {
            // Con reintento: un fichero que se está borrando también da «acceso denegado».
            match con_reintento(|| mirar_uno(*papel, ruta, cambiar)) {
                Ok(Some(v)) => vistas.push(v),
                Ok(None) => {}
                Err(e)
                    if e.kind() == io::ErrorKind::PermissionDenied
                        && *papel != Papel::CarpetaAjena =>
                {
                    informe.anotar(ruta, Que::PermisosNegados);
                }
                Err(e) => informe.anotar(ruta, Que::SinComprobar(e.to_string())),
            }
        }
        if cubierto_por_la_raiz(&vistas) {
            for v in &mut vistas {
                if v.papel.cuelga_de_la_raiz() && !v.enlace && v.decision == Decision::Cerrar {
                    v.decision = Decision::Nada;
                }
            }
        }
        vistas
    }
}

fn cubierto_por_la_raiz(vistas: &[Vista<'_>]) -> bool {
    LA_RAIZ_CUBRE_LO_DE_DENTRO
        && vistas
            .iter()
            .any(|v| v.papel == Papel::Raiz && v.decision == Decision::Nada)
}

/// `None` si no existe: lo que falta nacerá cerrado.
fn mirar_uno(papel: Papel, ruta: &Path, cambiar: bool) -> io::Result<Option<Vista<'_>>> {
    let Some(mut objeto) = abrir(ruta, false, cambiar)? else {
        return Ok(None);
    };
    let enlace = objeto.tipo()? == Tipo::Enlace;
    if enlace {
        // Quien es dueño del enlace decide adónde lleva: vale tanto como ser dueño del destino.
        let dueno = objeto.dueno()?;
        if matches!(dueno, Dueno::OtraCuenta(_)) {
            return Ok(Some(Vista {
                papel,
                ruta,
                objeto,
                enlace,
                dueno,
                decision: Decision::Negarse,
            }));
        }
        let Some(destino) = abrir(ruta, true, cambiar)? else {
            return Ok(None);
        };
        objeto = destino;
    }
    let dueno = objeto.dueno()?;
    let mut decision = decidir(&dueno, objeto.acceso()?);
    // La carpeta de una base de fuera es del usuario: de quién sea no es asunto de Engram.
    if papel == Papel::CarpetaAjena && decision != Decision::Cerrar {
        decision = Decision::Nada;
    }
    Ok(Some(Vista {
        papel,
        ruta,
        objeto,
        enlace,
        dueno,
        decision,
    }))
}

/// Abre para cambiar y, si el sistema no lo permite, solo para mirar.
fn abrir(ruta: &Path, seguir: bool, cambiar: bool) -> io::Result<Option<Objeto>> {
    let r = match Objeto::abrir(ruta, seguir, cambiar) {
        Err(e) if cambiar && e.kind() == io::ErrorKind::PermissionDenied => {
            Objeto::abrir(ruta, seguir, false)
        }
        otro => otro,
    };
    match r {
        Ok(o) => Ok(Some(o)),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

/// Cierra `objeto` y comprueba que quedó cerrado.
fn cerrar_y_comprobar(ruta: &Path, objeto: &Objeto, forma: Forma) -> io::Result<Cierre> {
    if objeto.cerrar(forma)? == Cierre::SinEfecto {
        return Ok(Cierre::SinEfecto);
    }
    let sigue_abierto = |o: &Objeto| Ok::<_, io::Error>(o.acceso()? == Acceso::Abierto);
    // Heredar no basta si la carpeta sigue abierta (un `data/` que lleva a otro disco).
    if forma == Forma::Heredada && cfg!(windows) && sigue_abierto(objeto)? {
        objeto.cerrar(Forma::Propia)?;
    }
    if cfg!(windows) && sigue_abierto(objeto)? {
        return Err(io::Error::other(format!(
            "{} sigue abierta tras cerrarla",
            ruta.display()
        )));
    }
    Ok(Cierre::Hecho)
}

impl Vista<'_> {
    /// Una carpeta de verdad: a través de un enlace no se recorre nada.
    fn recorrible(&self) -> bool {
        self.papel.se_recorre() && !self.enlace
    }

    fn cerrar(&self, informe: &mut Informe) {
        // Al cerrar la raíz de Windows, lo que heredaba de ella ya quedó cerrado.
        if cfg!(windows) && matches!(self.objeto.acceso(), Ok(Acceso::Cerrado)) {
            return;
        }
        match cerrar_y_comprobar(self.ruta, &self.objeto, self.papel.forma()) {
            Ok(Cierre::Hecho) => informe.cerradas.push(self.ruta.to_path_buf()),
            Ok(Cierre::SinEfecto) => {
                // El disco es el mismo para todos: con decirlo una vez basta.
                if !informe
                    .hallazgos
                    .iter()
                    .any(|h| h.que == Que::DiscoSinPermisos)
                {
                    informe.anotar(self.ruta, Que::DiscoSinPermisos);
                }
            }
            Err(e) => informe.anotar(self.ruta, Que::NoSePudoCerrar(e.to_string())),
        }
    }
}

/// El recorrido de lo que hay dentro de una carpeta vigilada, sin seguir enlaces ni uniones.
struct Dentro {
    cambiar: bool,
    abiertos: usize,
    ajenos: usize,
    primer_fallo: Option<(PathBuf, String)>,
}

impl Dentro {
    fn solo_mirar() -> Self {
        Self {
            cambiar: false,
            abiertos: 0,
            ajenos: 0,
            primer_fallo: None,
        }
    }

    fn cerrar() -> Self {
        Self {
            cambiar: true,
            ..Self::solo_mirar()
        }
    }

    fn recorrer(&mut self, carpeta: &Path, profundidad: usize) {
        if profundidad >= PROFUNDIDAD_MAXIMA {
            self.fallo(carpeta, "hay demasiadas carpetas anidadas".to_string());
            return;
        }
        let entradas = match std::fs::read_dir(carpeta) {
            Ok(e) => e,
            Err(e) => {
                self.fallo(carpeta, e.to_string());
                return;
            }
        };
        for entrada in entradas.flatten() {
            let ruta = entrada.path();
            match self.uno(&ruta) {
                Ok(Tipo::Carpeta) => self.recorrer(&ruta, profundidad.saturating_add(1)),
                Ok(_) => {}
                Err(e) => self.fallo(&ruta, e.to_string()),
            }
        }
    }

    fn uno(&mut self, ruta: &Path) -> io::Result<Tipo> {
        let objeto = match abrir(ruta, false, self.cambiar) {
            Ok(Some(o)) => o,
            Ok(None) => return Ok(Tipo::Otro),
            // A su dueño el sistema siempre le deja ver los permisos.
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                self.ajenos = self.ajenos.saturating_add(1);
                return Ok(Tipo::Otro);
            }
            Err(e) => return Err(e),
        };
        let tipo = objeto.tipo()?;
        if matches!(tipo, Tipo::Enlace | Tipo::Otro) {
            return Ok(tipo);
        }
        let acceso = objeto.acceso()?;
        match decidir_dentro(&objeto.dueno()?, acceso) {
            DeDentro::Nada => {}
            DeDentro::Cerrar => {
                self.abiertos = self.abiertos.saturating_add(1);
                if self.cambiar {
                    cerrar_y_comprobar(ruta, &objeto, Forma::Heredada)?;
                }
            }
            DeDentro::Ajeno => {
                self.ajenos = self.ajenos.saturating_add(1);
                if self.cambiar && acceso == Acceso::Abierto {
                    // Mejor cerrado mientras tanto; si no se deja, ya se dice que es ajeno.
                    let _ = cerrar_y_comprobar(ruta, &objeto, Forma::Heredada);
                }
            }
        }
        Ok(tipo)
    }

    fn fallo(&mut self, ruta: &Path, motivo: String) {
        if self.primer_fallo.is_none() {
            self.primer_fallo = Some((ruta.to_path_buf(), motivo));
        }
    }
}

/// ¿Está el sitio en un disco que no guarda permisos? En Windows ya lo dijo el acceso; en Unix
/// solo se sabe creando un fichero privado y viendo si lo es.
fn disco_sin_permisos(v: &Vista<'_>) -> bool {
    if cfg!(windows) || !v.papel.se_recorre() && v.papel != Papel::Raiz {
        return false;
    }
    let sonda = v
        .ruta
        .join(format!(".engram-permisos-{}", std::process::id()));
    if crate::escritura_atomica::crear_privado(&sonda).is_err() {
        return false;
    }
    let abierto = Objeto::abrir(&sonda, false, false)
        .and_then(|o| o.acceso())
        .is_ok_and(|a| a == Acceso::Abierto);
    let _ = std::fs::remove_file(&sonda);
    abierto
}

impl Informe {
    fn anotar(&mut self, ruta: &Path, que: Que) {
        self.hallazgos.push(Hallazgo {
            ruta: ruta.to_path_buf(),
            que,
        });
    }

    fn anotar_decision(&mut self, v: &Vista<'_>) {
        let que = match (&v.decision, &v.dueno) {
            (Decision::Negarse, Dueno::OtraCuenta(quien)) => Que::DeOtraCuenta(quien.clone()),
            (Decision::AvisarDelHuerfano, Dueno::Huerfano(quien)) => Que::Huerfana(quien.clone()),
            (Decision::AvisarDelDisco, _) => {
                if self
                    .hallazgos
                    .iter()
                    .any(|h| h.que == Que::DiscoSinPermisos)
                {
                    return;
                }
                Que::DiscoSinPermisos
            }
            _ => return,
        };
        self.anotar(v.ruta, que);
    }

    /// Por qué no se puede ejecutar ni escribir nada, si algo es de otra cuenta o esa cuenta no
    /// deja ni mirarlo.
    pub fn negativa(&self) -> Option<String> {
        self.hallazgos
            .iter()
            .find(|h| matches!(h.que, Que::DeOtraCuenta(_) | Que::PermisosNegados))
            .map(Hallazgo::texto)
    }

    /// ¿Estaba todo cerrado, comprobado y a nombre de alguien de confianza?
    pub fn de_fiar(&self) -> bool {
        self.cerradas.is_empty()
            && !self
                .hallazgos
                .iter()
                .any(|h| h.que != Que::CarpetaDeLaBaseAbierta)
    }

    /// Lo que hay que contar, en orden: lo que se cerró y lo que queda.
    pub fn lineas(&self) -> Vec<String> {
        self.cerradas
            .iter()
            // Con la carpeta ya nombrada, lo de dentro sobra.
            .filter(|r| {
                !self
                    .cerradas
                    .iter()
                    .any(|otra| otra != *r && r.starts_with(otra))
            })
            .map(|r| {
                format!(
                    "Otras cuentas de este equipo podían entrar en {}: ahora solo entras tú.",
                    r.display()
                )
            })
            .chain(self.hallazgos.iter().map(Hallazgo::texto))
            .collect()
    }
}

impl Hallazgo {
    /// ¿Es un fallo que hay que arreglar, o un aviso con el que Engram puede vivir?
    pub fn es_fallo(&self) -> bool {
        match self.que {
            Que::Abierta
            | Que::AbiertosDentro(_)
            | Que::AjenosDentro(_)
            | Que::NoSePudoCerrar(_)
            | Que::DeOtraCuenta(_)
            | Que::PermisosNegados => true,
            Que::Huerfana(_)
            | Que::DiscoSinPermisos
            | Que::CarpetaDeLaBaseAbierta
            | Que::SinComprobar(_) => false,
        }
    }

    /// ¿Lo arregla el propio instalador, sin permisos de administrador?
    pub fn lo_arregla_instalar(&self) -> bool {
        matches!(self.que, Que::Abierta | Que::AbiertosDentro(_))
    }

    /// Qué pasa y la orden exacta para arreglarlo.
    pub fn texto(&self) -> String {
        let ruta = self.ruta.display();
        match &self.que {
            Que::Abierta => format!(
                "Otras cuentas de este equipo pueden entrar en {ruta}. Para cerrarla, ejecuta `{INSTALAR}`."
            ),
            Que::AbiertosDentro(n) => format!(
                "Dentro de {ruta} hay {n} fichero(s) o carpeta(s) a los que pueden entrar otras cuentas de este equipo. Para cerrarlos, ejecuta `{INSTALAR}`."
            ),
            Que::AjenosDentro(n) => format!(
                "Dentro de {ruta} hay {n} fichero(s) o carpeta(s) de otra cuenta de este equipo, que puede cambiarlos aunque se cierren. Engram funciona igual. {}",
                tomar_posesion(&self.ruta)
            ),
            Que::NoSePudoCerrar(motivo) => format!(
                "Otras cuentas de este equipo pueden entrar en {ruta} y no se ha podido cerrar ({motivo}). Suele pasar cuando la creó un administrador. {}",
                tomar_posesion(&self.ruta)
            ),
            Que::DeOtraCuenta(quien) => format!(
                "{ruta} es de otra cuenta de este equipo ({quien}), que podría cambiar lo que Engram ejecuta y lo que recuerda: Engram no la usa hasta que sea tuya. {} Si no reconoces esa carpeta, instala Engram en otra con `engram instalar --en <carpeta> --apply`.",
                tomar_posesion(&self.ruta)
            ),
            Que::PermisosNegados => format!(
                "El sistema no te deja ver de quién es {ruta}: su dueño te ha dejado fuera y podría cambiar lo que Engram ejecuta y lo que recuerda, así que Engram no la usa hasta que sea tuya. {} Si no reconoces esa carpeta, instala Engram en otra con `engram instalar --en <carpeta> --apply`.",
                tomar_posesion(&self.ruta)
            ),
            Que::Huerfana(quien) => format!(
                "{ruta} es de una cuenta que ya no existe en este equipo ({quien}). Engram funciona igual. {}",
                tomar_posesion(&self.ruta)
            ),
            Que::DiscoSinPermisos => format!(
                "El disco de {ruta} no guarda permisos (exFAT, FAT32 o similar): cualquier cuenta de este equipo puede leer y cambiar tu memoria. Engram funciona igual. Para protegerla, instala Engram en el disco del sistema con `engram instalar --en <carpeta> --apply`."
            ),
            Que::CarpetaDeLaBaseAbierta => format!(
                "Tu memoria está en {ruta}, una carpeta en la que entran otras cuentas de este equipo. Los ficheros de la memoria quedan cerrados, pero la carpeta es tuya y Engram no la cambia. Si la quieres solo para ti, ejecuta `{}`.",
                sistema::orden_de_cierre(&self.ruta)
            ),
            Que::SinComprobar(motivo) => {
                format!("No se han podido leer los permisos de {ruta} ({motivo}).")
            }
        }
    }
}

fn tomar_posesion(ruta: &Path) -> String {
    let orden = sistema::orden_de_posesion(ruta);
    if cfg!(windows) {
        format!("Para ponerla a tu nombre, abre una consola como administrador y ejecuta `{orden}`. Después, en tu consola normal, `{INSTALAR}`.")
    } else {
        format!("Para ponerla a tu nombre, ejecuta `{orden}`. Después, `{INSTALAR}`.")
    }
}

/// Crea la carpeta `ruta`, cerrada desde la propia creación, si no existe. Las que falten por
/// encima nacen también cerradas en Unix y con los permisos normales en Windows. Devuelve si la ha
/// creado.
///
/// # Errors
/// El `io::Error` del sistema, también si el sitio lo ocupa algo que no es una carpeta.
pub fn crear(ruta: &Path) -> io::Result<bool> {
    if let Some(padre) = ruta.parent().filter(|p| !p.as_os_str().is_empty()) {
        sistema::crear_padres(padre)?;
    }
    match sistema::crear_carpeta(ruta) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists && ruta.is_dir() => Ok(false),
        Err(e) => Err(e),
    }
}
