//! La máquina de estados del flujo: estados en un `enum` cerrado, transiciones en un `match` sin
//! comodín y un tope de transiciones (un bucle sería un fallo de programación, no un reintento).
//!
//! Dos tramos:
//! - BAJO EL CERROJO (`Pasada::correr`): de «recuperar» a «confirmar» o a una vuelta. Termina en
//!   `Salida::Fin` o en `Salida::Instalar`.
//! - SIN EL CERROJO (`recorrer`): con `Salida::Instalar`, se suelta el cerrojo y se lanza
//!   `instalar --apply` con el ejecutable nuevo, que toma el cerrojo él mismo: lanzarlo
//!   con el cerrojo tomado lo haría fallar siempre.
//!
//! Regla de los cortes: cada efecto persistido va seguido de [`Puertos::hito`]; si el puerto corta,
//! la pasada se detiene en el acto, sin limpiar ni deshacer (la luz no avisa). Lo que quede lo
//! resuelve la recuperación de la pasada siguiente, que es la PRIMERA etapa de toda pasada.
//!
//! Puerta del módulo: `recorrer`; las vueltas viven en [`super::volver`].

use super::ilegible::Tratado;
use super::instalacion::Instalacion;
use super::puertos::{Corte, Hito, Puertos};
use super::{Desenlace, Modo};
use crate::actualizador::cache;
use crate::actualizador::cerrojo::{self, Testigo};
use crate::actualizador::diario::{CopiaBase, Diario, Fase, Lectura, Operacion};
use crate::actualizador::intercambio::{self, Politica};
use crate::actualizador::manifiesto::ManifiestoVerificado;
use crate::actualizador::restauracion;
use crate::actualizador::version::Version;
use crate::actualizador::vuelta::copia_obligatoria;
use crate::almacen::esquema::{esquema_de_fichero, hacer_copia_previa};
use crate::cifra::Huella;
use crate::instalador::orden_en_path::orden_del_proceso;
use std::path::{Path, PathBuf};

/// Tope de transiciones de una pasada. El recorrido más largo (reanudar una prueba que falla y
/// volver con restauración) da menos de veinte.
const MAX_TRANSICIONES: usize = 64;

/// Lo que se arrastra de una operación entre estados.
#[derive(Debug, Clone, Copy)]
pub(super) struct Curso {
    /// La operación anotada en el diario.
    pub(super) op: Operacion,
    /// ¿Cambia el protocolo del demonio? (desconocido al reanudar tras un corte: `false`).
    pub(super) proto_cambia: bool,
}

/// Los estados.
#[derive(Debug)]
pub(super) enum Estado {
    /// Recuperar cortes anteriores y decidir por la fase del diario.
    Recuperar,
    /// Consultar la release (la última o la pedida).
    Comprobar(Option<Version>),
    /// Anotar la operación, descargar el nuevo y verificar su versión.
    Preparar(ManifiestoVerificado),
    /// Confirmar con el usuario y parar el demonio antes de tocar la base.
    Parar {
        /// La operación.
        curso: Curso,
        /// Esquema que abre el nuevo.
        esquema_nuevo: u32,
    },
    /// Copia previa si el esquema sube, y lo de la base anotado.
    CopiarBase {
        /// La operación.
        curso: Curso,
        /// Esquema que abre el nuevo.
        esquema_nuevo: u32,
    },
    /// Colocar el nuevo conservando el anterior.
    Colocar(Curso),
    /// Tras un corte con el nuevo colocado y sin probar: parar el demonio y probar.
    Reanudar(Curso),
    /// Probar el nuevo colocado.
    Probar(Curso),
    /// Confirmar la operación probada.
    Confirmar(Curso),
    /// Volver solo tras un fallo desde «colocar», por este motivo (de [`super::volver`]).
    Volver(String),
    /// Volver a mano al conservado (de [`super::volver`]).
    VolverManual {
        /// ¿Aceptó perder lo escrito desde la copia?
        confirmada: bool,
    },
    /// Terminado el tramo bajo el cerrojo.
    Salir(Salida),
}

/// Cómo termina el tramo bajo el cerrojo.
#[derive(Debug)]
pub(super) enum Salida {
    /// Desenlace final.
    Fin(Desenlace),
    /// Soltar el cerrojo y lanzar `instalar --apply` con el nuevo; después, este desenlace.
    Instalar(Desenlace),
}

/// Una pasada bajo el cerrojo: la instalación, los puertos y el diario en memoria (siempre igual
/// al de disco: sus anotaciones guardan antes de cambiar la memoria).
pub(super) struct Pasada<'a> {
    pub(super) inst: &'a Instalacion,
    pub(super) puertos: &'a mut dyn Puertos,
    pub(super) cerrojo: &'a Testigo,
    pub(super) ruta_diario: PathBuf,
    pub(super) diario: Diario,
    /// ¿Lo paró esta pasada? Al abandonar sin colocar hay que volver a arrancarlo.
    pub(super) demonio_parado: bool,
    /// Dónde quedó el diario ilegible apartado por esta pasada, si lo apartó.
    pub(super) apartado: Option<PathBuf>,
}

/// Recorre el flujo de `modo` entero: precondiciones, cerrojo, tramo bajo el cerrojo y, si toca,
/// `instalar --apply` sin él.
pub(super) fn recorrer(inst: &Instalacion, modo: Modo, puertos: &mut dyn Puertos) -> Desenlace {
    if let Err(motivo) = inst.comprobar(modo) {
        return Desenlace::SinTocar(motivo);
    }
    let testigo = match cerrojo::tomar(&inst.datos) {
        Ok(t) => t,
        Err(e) => return Desenlace::SinTocar(e.to_string()),
    };
    let salida = {
        let mut pasada = Pasada {
            inst,
            puertos: &mut *puertos,
            cerrojo: &testigo,
            ruta_diario: inst.ruta_diario(),
            diario: Diario::vacio(),
            demonio_parado: false,
            apartado: None,
        };
        pasada.correr(modo)
    };
    let salida = match salida {
        Ok(s) => s,
        Err(Corte) => return Desenlace::Cortada,
    };
    match salida {
        Salida::Fin(d) => d,
        Salida::Instalar(d) => {
            drop(testigo);
            instalar_sin_cerrojo(inst, puertos, d).unwrap_or(Desenlace::Cortada)
        }
    }
}

/// El tramo sin cerrojo: `instalar --apply` con el ejecutable nuevo. No es fatal: la versión
/// nueva ya está probada y confirmada; si falla, se dice cómo terminarlo a mano.
fn instalar_sin_cerrojo(
    inst: &Instalacion,
    puertos: &mut dyn Puertos,
    mut desenlace: Desenlace,
) -> Result<Desenlace, Corte> {
    puertos.hito(Hito::CerrojoSoltado)?;
    if let Err(e) = puertos.instalar(inst.bin.ejecutable()) {
        let aviso = format!(
            "no se pudo revisar la integración con los clientes ({e}); ejecuta `{}`",
            orden_del_proceso(&inst.raiz, "instalar --apply")
        );
        if let Desenlace::Actualizada { avisos, .. } = &mut desenlace {
            avisos.push(aviso);
        }
    }
    puertos.hito(Hito::Instalado)?;
    Ok(desenlace)
}

impl Pasada<'_> {
    /// El bucle de transiciones.
    fn correr(&mut self, modo: Modo) -> Result<Salida, Corte> {
        let mut estado = Estado::Recuperar;
        for _ in 0..MAX_TRANSICIONES {
            estado = match estado {
                Estado::Recuperar => self.recuperar(modo)?,
                Estado::Comprobar(pedida) => self.comprobar(pedida)?,
                Estado::Preparar(m) => self.preparar(&m)?,
                Estado::Parar {
                    curso,
                    esquema_nuevo,
                } => self.parar(curso, esquema_nuevo)?,
                Estado::CopiarBase {
                    curso,
                    esquema_nuevo,
                } => self.copiar_base(curso, esquema_nuevo)?,
                Estado::Colocar(curso) => self.colocar(curso)?,
                Estado::Reanudar(curso) => self.reanudar(curso)?,
                Estado::Probar(curso) => self.probar(curso)?,
                Estado::Confirmar(curso) => self.confirmar(curso)?,
                Estado::Volver(motivo) => self.volver(motivo)?,
                Estado::VolverManual { confirmada } => self.volver_a_mano(confirmada)?,
                Estado::Salir(salida) => return Ok(salida),
            };
        }
        Ok(Salida::Fin(self.manual(
            "el flujo no terminó en el número de pasos previsto (fallo interno)".to_string(),
        )))
    }

    /// La comprobación «arranca y dice su versión» de los puertos, con la forma del intercambio.
    pub(super) fn version_de(&self, ruta: &Path) -> Option<Version> {
        self.puertos.version_de(ruta)
    }

    /// Recuperación de cortes: restauración de la base primero (deja la base completa) y `bin/`
    /// después. Lo que ninguna de las dos sabe resolver se informa con la orden manual.
    fn recuperar(&mut self, modo: Modo) -> Result<Estado, Corte> {
        let ruta = self.ruta_diario.clone();
        let mut lectura = Diario::abrir(&ruta);
        // Un diario ilegible se trata ANTES de las dos recuperaciones: ninguna sabe qué hacer con
        // «no sé» y ambas lo devolverían como una anomalía sin salida.
        if let Lectura::Ilegible(e) = &lectura {
            match self.tratar_diario_ilegible(modo, &e.to_string()) {
                Tratado::Apartado => lectura = Diario::abrir(&ruta),
                Tratado::Salir(estado) => return Ok(estado),
            }
        }
        match restauracion::recuperar(self.cerrojo, &mut lectura, &ruta) {
            Ok(restauracion::Plan::Informar(a)) => {
                return Ok(self.salir_manual(format!("no se puede recuperar sola: {a}")))
            }
            Err(e) => return Ok(self.salir_manual(format!("no se pudo recuperar la base: {e}"))),
            Ok(restauracion::Plan::Nada | restauracion::Plan::Reparar { .. }) => {}
        }
        let plan = {
            let comprobar = |r: &Path| self.version_de(r);
            intercambio::recuperar(
                self.cerrojo,
                &self.inst.bin,
                &mut lectura,
                &ruta,
                &comprobar,
            )
        };
        match plan {
            Ok(intercambio::Plan::Informar(a)) => {
                return Ok(self.salir_manual(format!("no se puede recuperar sola: {a}")))
            }
            Err(e) => return Ok(self.salir_manual(format!("no se pudo recuperar bin/: {e}"))),
            Ok(intercambio::Plan::Nada(_) | intercambio::Plan::Reparar { .. }) => {}
        }
        self.diario = match lectura {
            Lectura::Valido(d) => d,
            Lectura::Ausente => Diario::vacio(),
            Lectura::Ilegible(e) => {
                return Ok(
                    self.salir_manual(format!("el diario de actualización no se entiende ({e})"))
                )
            }
        };
        self.puertos.hito(Hito::Recuperado)?;
        let fase = *self.diario.fase();
        Ok(match fase {
            Fase::Reposo => self.tras_recuperar(modo),
            // Una preparación cortada no colocó nada: se abandona (el nuevo a medias es basura).
            Fase::Preparando(_) => match self.abandonar("") {
                Ok(_) => self.tras_recuperar(modo),
                Err(manual) => Estado::Salir(Salida::Fin(manual)),
            },
            Fase::Colocado(op) => Estado::Reanudar(Curso {
                op,
                proto_cambia: false,
            }),
            Fase::Colocando(_) | Fase::Restaurando(_) | Fase::Volviendo(_) => {
                self.salir_manual(format!(
                    "la operación sigue a medias tras recuperar (fase «{}»)",
                    fase.nombre()
                ))
            }
        })
    }

    /// Con el diario en reposo, lo que pide el modo.
    fn tras_recuperar(&mut self, modo: Modo) -> Estado {
        match modo {
            Modo::Actualizar(pedida) => Estado::Comprobar(pedida),
            Modo::Volver { confirmada } => Estado::VolverManual { confirmada },
            Modo::Recuperar => {
                // `Recuperada` no tiene canal de avisos y la basura que quede se retira en la
                // pasada siguiente (la limpieza es idempotente): se descarta a propósito.
                let _ = self.limpiar(Politica::SoloBasura);
                Estado::Salir(Salida::Fin(match self.apartado.take() {
                    Some(diario) => Desenlace::RecuperadaSinDiario { diario },
                    None => Desenlace::Recuperada,
                }))
            }
        }
    }

    /// Consulta y decide si hay algo que instalar.
    fn comprobar(&mut self, pedida: Option<Version>) -> Result<Estado, Corte> {
        let actual = self.inst.actual;
        let m = match self.puertos.consultar(pedida) {
            Ok(m) => m,
            Err(e) => return Ok(sin_tocar(format!("no se pudo comprobar la versión: {e}"))),
        };
        let publicada = m.manifiesto().version();
        // Retroceso ANTES de anotar la vista: una release vieja servida otra vez (repetición) no
        // debe rebajar la mayor vista. Solo con «la última»: una versión pedida expresamente es
        // decisión del usuario y la firma ya garantiza que es nuestra.
        if pedida.is_none() && self.diario.es_retroceso(publicada) {
            return Ok(sin_tocar(format!(
                "la release publicada (v{publicada}) es anterior a otra ya vista; no se instala \
                 una versión más vieja por la vía automática"
            )));
        }
        self.diario.registrar_vista(publicada);
        if let Err(e) = self.diario.guardar(&self.ruta_diario) {
            return Ok(sin_tocar(format!("no se pudo anotar el diario: {e}")));
        }
        self.puertos.hito(Hito::Consultado)?;
        if publicada <= actual {
            return Ok(match pedida {
                None => Estado::Salir(Salida::Fin(Desenlace::AlDia(actual))),
                Some(_) => sin_tocar(format!(
                    "la versión pedida (v{publicada}) no es mayor que la instalada (v{actual}); \
                     para volver atrás usa `{}`",
                    orden_del_proceso(&self.inst.raiz, "actualizar --volver")
                )),
            });
        }
        Ok(Estado::Preparar(m))
    }

    /// Anota la operación, descarga el nuevo a `bin/` y exige que diga su versión exacta.
    fn preparar(&mut self, m: &ManifiestoVerificado) -> Result<Estado, Corte> {
        let manifiesto = m.manifiesto();
        let nueva = manifiesto.version();
        let Some(objetivo) = self.inst.objetivo else {
            return Ok(sin_tocar(
                "no hay ejecutables publicados para esta plataforma".to_string(),
            ));
        };
        let huella_nueva = match manifiesto.activo_para(objetivo) {
            Ok(a) => a.sha256,
            Err(e) => return Ok(sin_tocar(e.to_string())),
        };
        let huella_actual = match Huella::de_fichero(self.inst.bin.ejecutable()) {
            Ok(h) => h,
            Err(e) => return Ok(sin_tocar(format!("no se pudo leer bin/engram: {e}"))),
        };
        let op = match Operacion::nueva(self.inst.actual, huella_actual, nueva, huella_nueva) {
            Ok(op) => op,
            Err(e) => return Ok(sin_tocar(e.to_string())),
        };
        // Se anota ANTES de descargar: con el diario en `preparando` la limpieza no borra el
        // nuevo a medio bajar, y tras un corte la recuperación sabe que hay que abandonarlo.
        if let Err(e) = self.diario.anotar(&self.ruta_diario, Fase::Preparando(op)) {
            return Ok(sin_tocar(format!("no se pudo anotar el diario: {e}")));
        }
        self.puertos.hito(Hito::Preparando)?;
        let destino = self.inst.bin.nuevo(nueva);
        if let Err(e) = self.puertos.bajar(m, objetivo, &destino) {
            return Ok(self.salir_abandonando(&format!("no se pudo descargar: {e}")));
        }
        if let Err(e) = intercambio::asentar_descargado(self.cerrojo, &self.inst.bin, nueva) {
            return Ok(self.salir_abandonando(&format!("no se pudo preparar el ejecutable: {e}")));
        }
        self.puertos.hito(Hito::Descargado)?;
        let dice = self.version_de(&destino);
        if dice != Some(nueva) {
            let dice = dice.map_or("nada (no arranca)".to_string(), |v| format!("v{v}"));
            return Ok(self.salir_abandonando(&format!(
                "el ejecutable descargado dice {dice} y el manifiesto firmado, v{nueva}"
            )));
        }
        self.puertos.hito(Hito::Verificado)?;
        Ok(Estado::Parar {
            curso: Curso {
                op,
                proto_cambia: u64::from(manifiesto.proto()) != crate::demonio::PROTO,
            },
            esquema_nuevo: manifiesto.esquema(),
        })
    }

    /// Una confirmación (si el puerto pregunta) y la parada del demonio.
    ///
    /// # Errors
    /// El motivo si el usuario no confirma o el demonio no para.
    pub(super) fn parar_con_confirmacion(&mut self, pregunta: &str) -> Result<(), String> {
        if !self.puertos.confirmar(pregunta) {
            return Err("cancelado por el usuario".to_string());
        }
        self.puertos
            .parar_demonio()
            .map_err(|e| format!("no se pudo parar el demonio: {e}"))?;
        self.demonio_parado = true;
        Ok(())
    }

    fn parar(&mut self, curso: Curso, esquema_nuevo: u32) -> Result<Estado, Corte> {
        let pregunta = format!(
            "Se va a parar el demonio de Engram para instalar la v{}. ¿Seguir?",
            curso.op.nueva_version()
        );
        if let Err(motivo) = self.parar_con_confirmacion(&pregunta) {
            return Ok(self.salir_abandonando(&motivo));
        }
        self.puertos.hito(Hito::DemonioParado)?;
        Ok(Estado::CopiarBase {
            curso,
            esquema_nuevo,
        })
    }

    /// Si el nuevo sube el esquema, copia previa OBLIGATORIA antes de colocar; sin ella se
    /// abandona sin haber tocado el ejecutable. La regla es de [`copia_obligatoria`] y el diario la
    /// hace cumplir otra vez al anotar.
    fn copiar_base(&mut self, curso: Curso, esquema_nuevo: u32) -> Result<Estado, Corte> {
        let base = &self.inst.base;
        let maximo = self.inst.esquema_max;
        let anotado = match esquema_de_fichero(base) {
            Err(e) => Err(format!("no se pudo leer la base: {e}")),
            Ok(None) => self
                .diario
                .anotar_base_ausente(&self.ruta_diario, maximo)
                .map_err(|e| e.to_string()),
            Ok(Some(_)) if copia_obligatoria(esquema_nuevo, maximo) => {
                self.copia_previa().and_then(|copia| {
                    self.diario
                        .anotar_base(&self.ruta_diario, maximo, esquema_nuevo, Some(copia))
                        .map_err(|e| e.to_string())
                })
            }
            Ok(Some(_)) => self
                .diario
                .anotar_base(&self.ruta_diario, maximo, esquema_nuevo, None)
                .map_err(|e| e.to_string()),
        };
        if let Err(e) = anotado {
            return Ok(self.salir_abandonando(&format!(
                "sin copia previa de la base no se instala una versión que la migra: {e}"
            )));
        }
        self.puertos.hito(Hito::BaseAnotada)?;
        Ok(Estado::Colocar(curso))
    }

    /// La copia previa de la base, lista para anotar.
    fn copia_previa(&self) -> Result<CopiaBase, String> {
        let copia = hacer_copia_previa(self.cerrojo, &self.inst.base, self.inst.actual)
            .map_err(|e| e.to_string())?;
        let huella = Huella::leer(&copia.sha256).map_err(|e| e.to_string())?;
        CopiaBase::nueva(self.inst.base.clone(), copia.ruta, huella).map_err(|e| e.to_string())
    }

    /// Coloca conservando. Un fallo a mitad lo recupera el intercambio en el acto; lo que quede
    /// se lee en la fase del diario, que es la verdad de lo que hay en disco.
    fn colocar(&mut self, curso: Curso) -> Result<Estado, Corte> {
        let resultado = {
            let p = &*self.puertos;
            let comprobar = |r: &Path| p.version_de(r);
            intercambio::colocar_conservando(
                self.cerrojo,
                &self.inst.bin,
                &mut self.diario,
                &self.ruta_diario,
                &comprobar,
            )
        };
        let Err(e) = resultado else {
            self.puertos.hito(Hito::Colocado)?;
            return Ok(Estado::Probar(curso));
        };
        let motivo = format!("no se pudo colocar el ejecutable nuevo: {e}");
        Ok(match *self.diario.fase() {
            // Colocado igualmente (la recuperación lo completó): se prueba como siempre.
            Fase::Colocado(_) => Estado::Probar(curso),
            // Nada movido o deshecho: el anterior está en su sitio. Es una vuelta (código 1) y no
            // «nada tocado»: el demonio se paró y la base pudo copiarse.
            Fase::Preparando(_) | Fase::Reposo => {
                Estado::Salir(Salida::Fin(self.abandonar(&motivo).map_or_else(
                    |manual| manual,
                    |texto| Desenlace::Vuelta {
                        motivo: texto,
                        avisos: Vec::new(),
                    },
                )))
            }
            Fase::Colocando(_) | Fase::Restaurando(_) | Fase::Volviendo(_) => {
                self.salir_manual(motivo)
            }
        })
    }

    /// Tras un corte con el nuevo colocado: se para el demonio (puede haberlo arrancado un hook
    /// con el nuevo) y se prueba. Sin poder parar no se prueba: se deja para otra pasada.
    fn reanudar(&mut self, curso: Curso) -> Result<Estado, Corte> {
        let pregunta = format!(
            "Hay una actualización a la v{} sin terminar de probar; se va a parar el demonio \
             para probarla. ¿Seguir?",
            curso.op.nueva_version()
        );
        if let Err(motivo) = self.parar_con_confirmacion(&pregunta) {
            return Ok(sin_tocar(format!(
                "{motivo}; la actualización sigue pendiente de prueba: `{}`",
                orden_del_proceso(&self.inst.raiz, "actualizar --recuperar")
            )));
        }
        self.puertos.hito(Hito::DemonioParado)?;
        Ok(Estado::Probar(curso))
    }

    /// Prueba completa del nuevo colocado; cualquier fallo vuelve.
    fn probar(&mut self, curso: Curso) -> Result<Estado, Corte> {
        let nueva = curso.op.nueva_version();
        let exe = self.inst.bin.ejecutable().to_path_buf();
        let volver = |motivo: String| Ok(Estado::Volver(motivo));
        if self.version_de(&exe) != Some(nueva) {
            return volver(format!("el ejecutable colocado no dice ser la v{nueva}"));
        }
        match esquema_de_fichero(&self.inst.base) {
            Ok(None) => {}
            Ok(Some(_)) => {
                if let Err(e) = self.puertos.migrar(&exe, &self.inst.base) {
                    return volver(format!("la v{nueva} no pudo abrir la base: {e}"));
                }
            }
            Err(e) => return volver(format!("no se pudo leer la base: {e}")),
        }
        self.puertos.hito(Hito::Migrada)?;
        match self.puertos.arrancar_demonio() {
            Ok(v) if v == nueva => {}
            Ok(v) => {
                return volver(format!(
                    "el demonio arrancó con la v{v} y no con la v{nueva}"
                ))
            }
            Err(e) => return volver(format!("el demonio no arrancó con la v{nueva}: {e}")),
        }
        self.demonio_parado = false;
        self.puertos.hito(Hito::DemonioArrancado)?;
        Ok(Estado::Confirmar(curso))
    }

    /// Confirma lo PROBADO: diario a reposo (el anterior queda conservado), caché, limpieza.
    fn confirmar(&mut self, curso: Curso) -> Result<Estado, Corte> {
        if let Err(e) = self.diario.anotar(&self.ruta_diario, Fase::Reposo) {
            return Ok(Estado::Volver(format!(
                "no se pudo confirmar en el diario: {e}"
            )));
        }
        let nueva = curso.op.nueva_version();
        // La caché es una optimización: su fallo no cambia nada (ver `cache`).
        let _ = cache::registrar_instalada(&self.inst.cache, self.puertos.ahora_ms(), nueva);
        self.puertos.hito(Hito::Confirmado)?;
        // Se guarda un conservado: el caso útil es «la última versión funcionaba».
        self.limpiar(Politica::ConservarUltimos(1));
        self.puertos.hito(Hito::Limpiado)?;
        Ok(Estado::Salir(Salida::Instalar(Desenlace::Actualizada {
            anterior: curso.op.anterior(),
            nueva,
            proto_cambia: curso.proto_cambia,
            avisos: Vec::new(),
        })))
    }

    /// Limpia `bin/` con la política dada (regla de oro y fases: de [`intercambio::limpiar`]).
    /// Devuelve el aviso de [`Limpieza::aviso`] si quedó incompleta: la limpieza es de cortesía y
    /// nunca deshace la operación, pero lo que no se pudo borrar se cuenta, no se traga.
    pub(super) fn limpiar(&mut self, politica: Politica) -> Option<String> {
        let mut lectura = Lectura::Valido(self.diario.clone());
        let limpieza;
        {
            let comprobar = |r: &Path| self.version_de(r);
            limpieza = intercambio::limpiar(
                self.cerrojo,
                &self.inst.bin,
                &mut lectura,
                &self.ruta_diario,
                politica,
                &comprobar,
            );
        }
        if let Lectura::Valido(d) = lectura {
            self.diario = d;
        }
        limpieza.aviso()
    }

    /// Abandona una operación SIN colocar: diario a reposo, el nuevo a la basura y el demonio de
    /// vuelta si esta pasada lo paró. Devuelve `motivo` con lo que haya que añadirle.
    ///
    /// # Errors
    /// [`Desenlace::Manual`] si ni siquiera el diario se puede devolver a reposo.
    pub(super) fn abandonar(&mut self, motivo: &str) -> Result<String, Desenlace> {
        if let Err(e) = self.diario.anotar(&self.ruta_diario, Fase::Reposo) {
            return Err(self.manual(format!("{motivo}; y no se pudo cerrar el diario: {e}")));
        }
        let mut texto = motivo.to_string();
        if let Some(aviso) = self.limpiar(Politica::SoloBasura) {
            texto.push_str(&format!(" (además, {aviso})"));
        }
        if self.demonio_parado {
            match self.puertos.arrancar_demonio() {
                Ok(_) => self.demonio_parado = false,
                Err(e) => texto.push_str(&format!(
                    " (además, el demonio no volvió a arrancar: {e}; se arrancará con el \
                     siguiente uso)"
                )),
            }
        }
        Ok(texto)
    }

    /// [`Pasada::abandonar`] como final: nada tocado (o intervención manual).
    pub(super) fn salir_abandonando(&mut self, motivo: &str) -> Estado {
        let d = self
            .abandonar(motivo)
            .map_or_else(|manual| manual, Desenlace::SinTocar);
        Estado::Salir(Salida::Fin(d))
    }

    /// Intervención manual con la orden exacta: `engram actualizar --recuperar` con el ejecutable
    /// que haya (si falta `bin/engram`, el conservado más alto).
    pub(super) fn manual(&self, motivo: String) -> Desenlace {
        let bin = &self.inst.bin;
        // Un `bin/engram` que no arranca no sirve para recuperar nada.
        let exe = if self.version_de(bin.ejecutable()).is_some() {
            bin.ejecutable().to_path_buf()
        } else {
            self.diario
                .conservados()
                .iter()
                .map(|c| c.version)
                .max()
                .map_or_else(|| bin.ejecutable().to_path_buf(), |v| bin.conservado(v))
        };
        Desenlace::Manual {
            motivo,
            orden: format!("\"{}\" actualizar --recuperar", exe.display()),
        }
    }

    pub(super) fn salir_manual(&self, motivo: String) -> Estado {
        Estado::Salir(Salida::Fin(self.manual(motivo)))
    }
}

/// Fin sin haber tocado nada.
fn sin_tocar(motivo: String) -> Estado {
    Estado::Salir(Salida::Fin(Desenlace::SinTocar(motivo)))
}
