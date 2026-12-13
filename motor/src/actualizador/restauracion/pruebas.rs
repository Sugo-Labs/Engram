//! Pruebas de la restauración: la tabla exhaustiva de la recuperación pura, el caso real de
//! esquema (base migrada que el «anterior» no abre y que abre tras restaurar), la vuelta manual
//! con y sin confirmación, y la verificación que caza una copia truncada o dañada. Los cortes tras
//! cada paso están en `pruebas_cortes.rs`. Bases reales en carpetas temporales de la prueba.

use super::recuperacion::decidir;
use super::*;
use crate::actualizador::vuelta::Negativa;
use crate::almacen::esquema::pruebas_copia_previa::{alta, memorias, v, Banco as BancoBase};
use crate::almacen::esquema::restauracion::{apartada, temporal, Observacion};
use crate::almacen::esquema::{fijar_version, hacer_copia_previa, VERSION_MAXIMA};
use crate::almacen::{Almacen, ModoAlmacen, Opciones};
use std::path::PathBuf;

/// Memorias de la base antes de la copia (las que la copia contiene).
pub(super) const EN_LA_COPIA: i64 = 5;
/// Memorias tras la prueba del «nuevo» (lo que se pierde al restaurar).
pub(super) const TRAS_LA_PRUEBA: i64 = 8;

/// La operación de las pruebas: de 5.0.0 a 5.1.0.
pub(super) fn op() -> Operacion {
    Operacion::nueva(
        v("5.0.0"),
        Huella::de_contenido(b"exe 5.0.0"),
        v("5.1.0"),
        Huella::de_contenido(b"exe 5.1.0"),
    )
    .unwrap()
}

/// Una instalación con la colocación hecha y la base ya migrada por el «nuevo»: la base tenía
/// [`EN_LA_COPIA`] memorias y esquema [`VERSION_MAXIMA`] al hacer la copia previa; la prueba del
/// nuevo la sube a `VERSION_MAXIMA + 1` (simula un ejecutable posterior con una migración más) y
/// escribe hasta [`TRAS_LA_PRUEBA`]. Con `con_wal`, la base queda como tras un corte: lo último
/// escrito, incluido el cambio de esquema, sigue en su `-wal` (con su `-shm`).
pub(super) struct Banco {
    pub(super) b: BancoBase,
    pub(super) ruta_diario: PathBuf,
    pub(super) diario: Diario,
    pub(super) copia: CopiaBase,
}

impl Banco {
    pub(super) fn colocado(con_wal: bool) -> Banco {
        let b = BancoBase::nuevo();
        let base = b.base();
        let ruta_diario = crate::actualizador::diario::ruta_en(&b.carpeta.fichero("data"));
        let mut a = b.abrir();
        alta(&mut a, 1..=EN_LA_COPIA);
        let mut d = Diario::vacio();
        d.anotar(&ruta_diario, Fase::Preparando(op())).unwrap();
        let hecha = hacer_copia_previa(&b.testigo, &base, v("5.0.0")).unwrap();
        let copia = CopiaBase::nueva(
            base.clone(),
            hecha.ruta.clone(),
            Huella::leer(&hecha.sha256).unwrap(),
        )
        .unwrap();
        d.anotar_base(
            &ruta_diario,
            VERSION_MAXIMA,
            VERSION_MAXIMA + 1,
            Some(copia.clone()),
        )
        .unwrap();
        d.anotar(&ruta_diario, Fase::Colocando(op())).unwrap();
        d.anotar(&ruta_diario, Fase::Colocado(op())).unwrap();

        // La prueba del «nuevo»: migra y escribe.
        alta(&mut a, EN_LA_COPIA + 1..=TRAS_LA_PRUEBA);
        {
            let c = crate::almacen::pruebas_comunes::abrir(&base);
            fijar_version(&c, VERSION_MAXIMA + 1).unwrap();
        }
        if con_wal {
            // Foto de la base con la conexión viva (estado de un corte) y se pone en su sitio.
            let foto = b.carpeta.fichero("foto.db");
            for s in ["", "-wal", "-shm"] {
                std::fs::copy(lado(&base, s), lado(&foto, s)).unwrap();
            }
            drop(a);
            for s in ["", "-wal", "-shm"] {
                let _ = std::fs::remove_file(lado(&base, s));
                std::fs::rename(lado(&foto, s), lado(&base, s)).unwrap();
            }
            assert!(std::fs::metadata(lado(&base, "-wal")).unwrap().len() > 0);
        } else {
            drop(a);
            assert!(!lado(&base, "-wal").exists());
        }
        Banco {
            b,
            ruta_diario,
            diario: d,
            copia,
        }
    }

    pub(super) fn base(&self) -> PathBuf {
        self.b.base()
    }

    /// Huellas de la base, su `-wal` y su `-shm` (`None` si no está).
    pub(super) fn huellas(&self, ruta: &Path) -> [Option<Huella>; 3] {
        ["", "-wal", "-shm"].map(|s| Huella::de_fichero(&lado(ruta, s)).ok())
    }

    /// Huellas de los ficheros con datos del usuario: la base y su `-wal`. Tras abrir la base en
    /// solo lectura (lo hace [`evaluar`] para leer su esquema) SQLite puede crear `-wal` y `-shm`
    /// vacíos si no estaban y reescribe el `-shm`, que es su índice en memoria compartida, sin
    /// datos: donde ha habido una lectura se compara esto y no el `-shm`.
    pub(super) fn datos(&self, ruta: &Path) -> [Option<Huella>; 2] {
        let [b, w, _] = self.huellas(ruta);
        [b, w]
    }
}

/// `ruta` con `sufijo` pegado (los laterales de SQLite).
pub(super) fn lado(ruta: &Path, sufijo: &str) -> PathBuf {
    let mut s = ruta.as_os_str().to_owned();
    s.push(sufijo);
    PathBuf::from(s)
}

/// Abre la base con el almacén de verdad (como lo haría el ejecutable «anterior»).
fn abrir_almacen(base: &Path) -> Result<Almacen, crate::error::ErrorAlmacen> {
    let mut o = Opciones::nuevas(base.to_path_buf());
    o.modo = ModoAlmacen::Mantenimiento;
    Almacen::abrir(o).map(|(a, _)| a)
}

/// La tabla de [`decidir`] contra una transcripción independiente de su documentación, sobre
/// TODOS los estados observables (incluidos los que el protocolo no produce).
#[test]
fn tabla_exhaustiva_de_la_recuperacion() {
    use PasoRestauracion::{Apartar, Colocar, Copiar, Hecha};
    let pasos = [Copiar, Apartar, Colocar, Hecha];
    let opciones = [None, Some(false), Some(true)];
    let mut filas = 0;
    for origen in [Origen::Colocada, Origen::Manual] {
        let fase_origen = match origen {
            Origen::Colocada => Fase::Colocado(op()),
            Origen::Manual => Fase::Reposo,
        };
        for paso in pasos {
            let r = Restauracion {
                op: op(),
                origen,
                paso,
                apartado: 3,
            };
            let hecha = Fase::Restaurando(Restauracion { paso: Hecha, ..r });
            let deshacer = |devolver: bool| {
                let mut a = Vec::new();
                if devolver {
                    a.push(Accion::Devolver);
                }
                a.extend([Accion::BorrarTemporal, Accion::Anotar(fase_origen)]);
                Plan::Reparar {
                    acciones: a,
                    desenlace: Desenlace::Deshecha,
                }
            };
            for base in opciones {
                for tmp in opciones {
                    for apartada in [false, true] {
                        for laterales in [false, true] {
                            for conflicto in [false, true] {
                                let obs = Observacion {
                                    base,
                                    laterales,
                                    temporal: tmp,
                                    apartada,
                                    conflicto,
                                };
                                let devolver = || {
                                    if conflicto {
                                        Plan::Informar(Anomalia::Incoherente)
                                    } else {
                                        deshacer(true)
                                    }
                                };
                                let esperado = if paso == Hecha {
                                    Plan::Nada
                                } else {
                                    match paso {
                                        Copiar if base.is_none() => {
                                            Plan::Informar(Anomalia::SinBase)
                                        }
                                        Copiar if apartada => Plan::Informar(Anomalia::Incoherente),
                                        Copiar => deshacer(false),
                                        Apartar if base.is_some() && apartada => {
                                            Plan::Informar(Anomalia::Incoherente)
                                        }
                                        Apartar if base.is_none() && !apartada => {
                                            Plan::Informar(Anomalia::SinBase)
                                        }
                                        Apartar => devolver(),
                                        _ if !apartada => Plan::Informar(Anomalia::SinApartado),
                                        _ if base.is_none() && !laterales && tmp == Some(true) => {
                                            Plan::Reparar {
                                                acciones: vec![
                                                    Accion::Colocar,
                                                    Accion::Anotar(hecha),
                                                ],
                                                desenlace: Desenlace::Completada,
                                            }
                                        }
                                        _ if base.is_none() && !laterales => devolver(),
                                        _ if base == Some(true) && tmp.is_none() => Plan::Reparar {
                                            acciones: vec![Accion::Anotar(hecha)],
                                            desenlace: Desenlace::Completada,
                                        },
                                        _ => Plan::Informar(Anomalia::Incoherente),
                                    }
                                };
                                assert_eq!(decidir(&r, &obs), esperado, "{r:?} {obs:?}");
                                filas += 1;
                            }
                        }
                    }
                }
            }
        }
    }
    assert_eq!(filas, 2 * 4 * 3 * 3 * 2 * 2 * 2);
}

/// El caso real: la base migrada por el nuevo no la abre el «anterior» (`EsquemaFuturo`); la
/// vuelta automática restaura la copia, que abre con lo que tenía; lo de después queda apartado.
#[test]
fn base_migrada_el_anterior_no_la_abre_y_tras_restaurar_si() {
    for con_wal in [false, true] {
        let mut ban = Banco::colocado(con_wal);
        let base = ban.base();
        assert!(matches!(
            abrir_almacen(&base),
            Err(crate::error::ErrorAlmacen::EsquemaFuturo { .. })
        ));

        let ev = evaluar(&ban.diario, &base, Pedida::DeLaColocada).unwrap();
        assert_eq!(ev.esquema_base, Some(VERSION_MAXIMA + 1));
        assert_eq!(ev.esquema_max, Some(VERSION_MAXIMA));
        assert_eq!(ev.decision, Decision::RestaurarCopia);
        let antes = ban.datos(&base);

        restaurar(
            &ban.b.testigo,
            &mut ban.diario,
            &ban.ruta_diario,
            &base,
            Pedida::DeLaColocada,
        )
        .unwrap();
        let r = ban.diario.fase().restauracion().copied().unwrap();
        assert_eq!(r.paso, PasoRestauracion::Hecha);
        assert_eq!(
            Diario::abrir(&ban.ruta_diario),
            Lectura::Valido(ban.diario.clone())
        );
        // Antes de abrirla: la base es la copia, sin laterales viejos; lo de antes, apartado
        // byte a byte (también su -wal y su -shm) y sin temporal.
        assert_eq!(ban.huellas(&base), [Some(ban.copia.huella()), None, None]);
        assert_eq!(ban.datos(&apartada(&base, r.apartado)), antes);
        assert!(!temporal(&base).exists());

        drop(abrir_almacen(&base).unwrap());
        assert_eq!(memorias(&base), EN_LA_COPIA, "con_wal={con_wal}");
        assert_eq!(
            memorias(&apartada(&base, r.apartado)),
            TRAS_LA_PRUEBA,
            "lo apartado conserva todo, incluido lo del WAL"
        );
        // La vuelta del ejecutable sigue legal desde aquí.
        ban.diario
            .anotar(&ban.ruta_diario, Fase::Volviendo(op()))
            .unwrap();
    }
}

/// Vuelta manual días después: sin confirmación se niega sin tocar nada; confirmada, restaura.
#[test]
fn vuelta_manual_exige_confirmacion() {
    let mut ban = Banco::colocado(false);
    let base = ban.base();
    ban.diario.anotar(&ban.ruta_diario, Fase::Reposo).unwrap();
    let sin = Pedida::Manual {
        op: op(),
        confirmada: false,
    };
    let ev = evaluar(&ban.diario, &base, sin).unwrap();
    assert_eq!(ev.decision, Decision::Negarse(Negativa::FaltaConfirmacion));
    let antes = ban.datos(&base);
    let e = restaurar(
        &ban.b.testigo,
        &mut ban.diario,
        &ban.ruta_diario,
        &base,
        sin,
    )
    .unwrap_err();
    assert!(
        matches!(
            e,
            ErrorRestauracion::NoProcede(Decision::Negarse(Negativa::FaltaConfirmacion))
        ),
        "{e:?}"
    );
    assert_eq!(ban.datos(&base), antes, "nada tocado");
    assert_eq!(*ban.diario.fase(), Fase::Reposo);

    let con = Pedida::Manual {
        op: op(),
        confirmada: true,
    };
    restaurar(
        &ban.b.testigo,
        &mut ban.diario,
        &ban.ruta_diario,
        &base,
        con,
    )
    .unwrap();
    assert_eq!(
        ban.diario.fase().restauracion().map(|r| (r.origen, r.paso)),
        Some((Origen::Manual, PasoRestauracion::Hecha))
    );
    assert_eq!(memorias(&base), EN_LA_COPIA);
}

/// Sin subir el esquema no se toca la base aunque haya copia; con la ruta de la base cambiada,
/// la copia no vale para otra base.
#[test]
fn sin_tocar_la_base_y_copia_de_otra_base() {
    let ban = Banco::colocado(false);
    let base = ban.base();
    {
        let c = crate::almacen::pruebas_comunes::abrir(&base);
        fijar_version(&c, VERSION_MAXIMA).unwrap();
    }
    let ev = evaluar(&ban.diario, &base, Pedida::DeLaColocada).unwrap();
    assert_eq!(ev.decision, Decision::SinTocarBase);
    {
        let c = crate::almacen::pruebas_comunes::abrir(&base);
        fijar_version(&c, VERSION_MAXIMA + 1).unwrap();
    }
    let otra = ban.b.carpeta.fichero("otra.db");
    std::fs::copy(&base, &otra).unwrap();
    let ev = evaluar(&ban.diario, &otra, Pedida::DeLaColocada).unwrap();
    assert_eq!(ev.decision, Decision::Negarse(Negativa::SinCopiaVerificada));
}

/// Trunca `ruta` a la mitad.
fn truncar(ruta: &Path) {
    let n = std::fs::metadata(ruta).unwrap().len();
    std::fs::OpenOptions::new()
        .write(true)
        .open(ruta)
        .unwrap()
        .set_len(n / 2)
        .unwrap();
}

/// La verificación caza una copia truncada: la evaluación ya no la da por buena (se niega sin
/// tocar nada) y, si se le pasa igualmente al almacén, el temporal no pasa y se borra.
#[test]
fn la_verificacion_caza_una_copia_truncada() {
    let mut ban = Banco::colocado(true);
    let base = ban.base();
    truncar(ban.copia.copia());
    let antes = ban.datos(&base);

    let e = restaurar(
        &ban.b.testigo,
        &mut ban.diario,
        &ban.ruta_diario,
        &base,
        Pedida::DeLaColocada,
    )
    .unwrap_err();
    assert!(
        matches!(
            e,
            ErrorRestauracion::NoProcede(Decision::Negarse(Negativa::SinCopiaVerificada))
        ),
        "{e:?}"
    );
    assert_eq!(ban.datos(&base), antes);
    assert_eq!(*ban.diario.fase(), Fase::Colocado(op()));

    let e =
        ficheros::copiar_a_temporal(&ban.b.testigo, ban.copia.copia(), ban.copia.huella(), &base)
            .unwrap_err();
    assert!(
        matches!(e, crate::error::ErrorAlmacen::Migracion { .. }),
        "{e:?}"
    );
    assert!(!temporal(&base).exists(), "el temporal fallido se borra");
    assert_eq!(ban.datos(&base), antes);
}

/// Una copia dañada por dentro cuya huella SÍ se anotó así (no la caza la huella): la caza la
/// comprobación de integridad.
#[test]
fn la_verificacion_caza_una_copia_danada_por_dentro() {
    let ban = Banco::colocado(false);
    let base = ban.base();
    let dañada = ban.b.carpeta.fichero("danada.db");
    let mut bytes = std::fs::read(ban.copia.copia()).unwrap();
    let pagina = 4096;
    // A partir de la segunda página, basura: las páginas de las tablas dejan de ser B-árboles.
    for b in bytes.iter_mut().skip(pagina).take(pagina * 4) {
        *b = 0xA5;
    }
    std::fs::write(&dañada, &bytes).unwrap();
    let huella = Huella::de_fichero(&dañada).unwrap();
    let r = ficheros::copiar_a_temporal(&ban.b.testigo, &dañada, huella, &base);
    assert!(
        r.is_err(),
        "una copia dañada no debía pasar la verificación"
    );
    assert!(!temporal(&base).exists());
}

/// En Windows, con la base abierta por otro (el demonio vivo), apartar falla y la restauración
/// se deshace en el acto: la base queda intacta y el diario en su origen.
#[cfg(windows)]
#[test]
fn con_la_base_en_uso_no_se_aparta_y_se_deshace() {
    let mut ban = Banco::colocado(false);
    let base = ban.base();
    let antes = ban.huellas(&base)[0];
    let viva = crate::almacen::pruebas_comunes::abrir(&base);
    let e = restaurar(
        &ban.b.testigo,
        &mut ban.diario,
        &ban.ruta_diario,
        &base,
        Pedida::DeLaColocada,
    )
    .unwrap_err();
    assert!(
        matches!(
            &e,
            ErrorRestauracion::Interrumpido {
                recuperacion: Ok(Plan::Reparar {
                    desenlace: Desenlace::Deshecha,
                    ..
                }),
                ..
            }
        ),
        "{e:?}"
    );
    drop(viva);
    assert_eq!(*ban.diario.fase(), Fase::Colocado(op()));
    assert_eq!(Huella::de_fichero(&base).ok(), antes);
    assert!(!apartada(&base, 0).exists());
    assert!(!temporal(&base).exists());
}
