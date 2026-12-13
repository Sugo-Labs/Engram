//! Los efectos del flujo que no son ficheros de la instalación: red, procesos hijos (la prueba del
//! nuevo, `instalar --apply`), el demonio, el reloj, la pregunta al usuario y el aviso de cada
//! hito. Van detrás de un puerto para que las pruebas recorran el orden ENTERO sin red ni procesos,
//! y para poder simular un corte de luz justo después de cada efecto ([`Puertos::hito`]).
//!
//! Lo que SÍ toca el flujo directamente (diario, `bin/`, copia y restauración de la base, caché)
//! son ficheros de la propia instalación con sus dueños ya probados contra cortes: falsearlos
//! dejaría sin probar justo lo que la máquina de estados encadena.
//!
//! Puerta pública: [`Puertos`], [`Hito`], [`Corte`].

use crate::actualizador::manifiesto::ManifiestoVerificado;
use crate::actualizador::objetivo::Objetivo;
use crate::actualizador::version::Version;
use std::path::Path;

/// Un punto del recorrido ya cumplido: el efecto anterior está hecho y persistido. Es a la vez el
/// progreso que se le cuenta al usuario y el sitio donde las pruebas cortan la luz.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hito {
    /// Cortes anteriores recuperados (diario fuera de pasos intermedios).
    Recuperado,
    /// Release consultada y verificada; vista anotada en el diario.
    Consultado,
    /// Operación anotada en `preparando`.
    Preparando,
    /// Ejecutable nuevo descargado en `bin/` con su huella y longitud, y asentado.
    Descargado,
    /// El nuevo arranca y dice exactamente la versión del manifiesto.
    Verificado,
    /// Demonio parado y terminado.
    DemonioParado,
    /// Copia previa hecha (si tocaba) y anotada en el diario.
    BaseAnotada,
    /// Nuevo colocado como `bin/engram`; anterior conservado; diario en `colocado`.
    Colocado,
    /// La base, migrada por el nuevo (o no había base).
    Migrada,
    /// Demonio arrancado por el camino de siempre y con la versión nueva.
    DemonioArrancado,
    /// Actualización confirmada en el diario (`reposo`) y en la caché.
    Confirmado,
    /// Basura y conservados sobrantes limpiados.
    Limpiado,
    /// Cerrojo de la instalación soltado.
    CerrojoSoltado,
    /// `instalar --apply` ejecutado con el nuevo (o fallado sin consecuencia).
    Instalado,
    /// Vuelta: demonio parado.
    VueltaParado,
    /// Vuelta: copia previa de la base restaurada.
    BaseRestaurada,
    /// Vuelta: el ejecutable anterior vuelve a ser `bin/engram`; diario en `reposo`.
    Vuelto,
    /// Vuelta: demonio arrancado con el ejecutable anterior.
    DemonioAnteriorArrancado,
}

impl Hito {
    /// Frase llana para el usuario.
    pub fn texto(self) -> &'static str {
        match self {
            Self::Recuperado => "estado de la instalación revisado",
            Self::Consultado => "release consultada y firma comprobada",
            Self::Preparando => "actualización anotada",
            Self::Descargado => "ejecutable nuevo descargado y comprobado",
            Self::Verificado => "el ejecutable nuevo arranca y dice su versión",
            Self::DemonioParado => "demonio parado",
            Self::BaseAnotada => "base de datos protegida",
            Self::Colocado => "ejecutable nuevo colocado (el anterior queda conservado)",
            Self::Migrada => "base de datos al día con el ejecutable nuevo",
            Self::DemonioArrancado => "demonio arrancado con la versión nueva",
            Self::Confirmado => "actualización confirmada",
            Self::Limpiado => "restos limpiados",
            Self::CerrojoSoltado => "instalación liberada",
            Self::Instalado => "integración con los clientes revisada",
            Self::VueltaParado => "vuelta atrás: demonio parado",
            Self::BaseRestaurada => "vuelta atrás: copia de la base restaurada",
            Self::Vuelto => "vuelta atrás: ejecutable anterior en su sitio",
            Self::DemonioAnteriorArrancado => "vuelta atrás: demonio arrancado",
        }
    }
}

/// Corte simulado (solo lo producen los puertos de prueba): el flujo se detiene en el acto, sin
/// limpiar ni deshacer nada, como si se fuera la luz. Lo que quede lo arregla la pasada siguiente.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Corte;

/// Los efectos que el flujo pide fuera de los ficheros de la instalación. Cada método dice su
/// contrato; ninguno decide el orden (eso es del flujo).
pub trait Puertos {
    /// El manifiesto verificado de la última release (`None`) o de la versión pedida. Con la
    /// última, la consulta deja constancia en la caché como cualquier comprobación.
    ///
    /// # Errors
    /// El motivo legible (red, firma, llavero, versión distinta de la pedida...).
    fn consultar(&mut self, version: Option<Version>) -> Result<ManifiestoVerificado, String>;

    /// Baja a `destino` el ejecutable de `objetivo` de la release, comprobado contra la huella y
    /// la longitud firmadas.
    ///
    /// # Errors
    /// El motivo legible; un fichero a medias ya no está.
    fn bajar(
        &mut self,
        manifiesto: &ManifiestoVerificado,
        objetivo: Objetivo,
        destino: &Path,
    ) -> Result<(), String>;

    /// Lanza `ejecutable --version` y devuelve la versión que dice, si arranca. Es también la
    /// comprobación «arranca» del intercambio y de la regla de oro de la limpieza.
    fn version_de(&self, ejecutable: &Path) -> Option<Version>;

    /// Que `ejecutable` abra y migre la base `base` (idempotente; se niega con un demonio vivo).
    ///
    /// # Errors
    /// El motivo legible.
    fn migrar(&mut self, ejecutable: &Path, base: &Path) -> Result<(), String>;

    /// Para el demonio de la instalación (servicio o tubería) y ESPERA a que su proceso termine,
    /// con tope. Sin demonio vivo no hace nada.
    ///
    /// # Errors
    /// El motivo si no se pudo pedir la parada o no terminó a tiempo.
    fn parar_demonio(&mut self) -> Result<(), String>;

    /// Arranca el demonio por el camino de siempre (el ejecutable en `bin/`) y devuelve la versión
    /// con la que contesta.
    ///
    /// # Errors
    /// El motivo si no arranca o no contesta.
    fn arrancar_demonio(&mut self) -> Result<Version, String>;

    /// `ejecutable instalar --apply` como proceso hijo (sin el cerrojo, que ya se soltó).
    ///
    /// # Errors
    /// El motivo legible; el flujo lo convierte en aviso.
    fn instalar(&mut self, ejecutable: &Path) -> Result<(), String>;

    /// Instante actual en milisegundos (la única fuente de tiempo del flujo).
    fn ahora_ms(&self) -> i64;

    /// Pregunta de sí o no al usuario antes de parar el demonio. Los puertos de producción
    /// contestan sí sin preguntar con `--yes` o sin terminal.
    fn confirmar(&mut self, pregunta: &str) -> bool;

    /// Hito cumplido: se cuenta al usuario. Producción nunca corta.
    ///
    /// # Errors
    /// [`Corte`] solo en pruebas: el flujo se detiene en el acto.
    fn hito(&mut self, hito: Hito) -> Result<(), Corte>;
}
