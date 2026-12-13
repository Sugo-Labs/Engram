//! La función pura de recuperación en tabla EXHAUSTIVA: cada estado del diario (ausente,
//! ilegible, las cinco fases de P5 y `restaurando` antes y después de `hecha`) por cada estado de `bin/engram` (no está, el anterior, el nuevo o
//! uno ajeno, arrancando o no) por cada estado del conservado (no está, intacto, otro) y por cada
//! estrategia, incluidos los estados que el protocolo no puede producir. Además, cada plan de
//! reparación se ejecuta sobre una carpeta real y se comprueba adónde lleva.

use super::pruebas_comunes::*;
use super::recuperacion::decidir;
use super::*;
use crate::almacen::pruebas_comunes::Carpeta;

/// Contenido de un ejecutable ajeno (ni el anterior ni el nuevo).
const AJENO: &str = "exe 9.9.9";

/// Estados de `bin/engram`: `-` no está; `a`/`A` el anterior que arranca / no; `n`/`N` el
/// nuevo; `x`/`X` uno ajeno.
const ESTADOS_E: [char; 7] = ['-', 'a', 'A', 'n', 'N', 'x', 'X'];
/// Estados del conservado anotado: `-` no está; `c` intacto; `o` otro contenido.
const ESTADOS_C: [char; 3] = ['-', 'c', 'o'];
const DIARIOS: [&str; 9] = [
    "ausente",
    "ilegible",
    "reposo",
    "preparando",
    "colocando",
    "colocado",
    "volviendo",
    "restaurando",
    "restaurado",
];

fn contenido_e(e: char) -> Option<&'static str> {
    match e {
        'a' | 'A' => Some(ANTERIOR),
        'n' | 'N' => Some(NUEVO),
        'x' | 'X' => Some(AJENO),
        _ => None,
    }
}

fn contenido_c(c: char) -> Option<&'static str> {
    match c {
        'c' => Some(ANTERIOR),
        'o' => Some(PREVIO),
        _ => None,
    }
}

/// El diario `nombre` (con la operación de las pruebas) escrito en `ruta`, y su lectura.
fn diario(nombre: &str, ruta: &Path) -> Lectura {
    let o = op(NUEVO);
    let camino: &[Fase] = match nombre {
        "ausente" => return Lectura::Ausente,
        "ilegible" => {
            std::fs::write(ruta, "{").unwrap();
            return Diario::abrir(ruta);
        }
        "reposo" => &[],
        "preparando" => &[Fase::Preparando(o)],
        "colocando" => &[Fase::Preparando(o), Fase::Colocando(o)],
        "colocado" => &[Fase::Preparando(o), Fase::Colocando(o), Fase::Colocado(o)],
        "volviendo" => &[
            Fase::Preparando(o),
            Fase::Colocando(o),
            Fase::Colocado(o),
            Fase::Volviendo(o),
        ],
        "restaurando" | "restaurado" => return restaurando(nombre == "restaurado", ruta),
        otro => panic!("{otro}"),
    };
    let mut d = Diario::vacio();
    d.guardar(ruta).unwrap();
    for f in camino {
        d.anotar(ruta, *f).unwrap();
    }
    Lectura::Valido(d)
}

/// Diario en `restaurando` (en `copiar`, o ya `hecha`): la base se está restaurando antes de
/// volver. La copia anotada no se mira aquí (`bin/` no la usa).
fn restaurando(hecha: bool, ruta: &Path) -> Lectura {
    use crate::actualizador::diario::{CopiaBase, Origen, PasoRestauracion, Restauracion};
    let o = op(NUEVO);
    let dir = ruta.parent().unwrap();
    let copia =
        CopiaBase::nueva(dir.join("memories.db"), dir.join("copia.db"), huella("c")).unwrap();
    let mut d = Diario::vacio();
    d.anotar(ruta, Fase::Preparando(o)).unwrap();
    d.anotar_base(ruta, 2, 3, Some(copia)).unwrap();
    d.anotar(ruta, Fase::Colocando(o)).unwrap();
    d.anotar(ruta, Fase::Colocado(o)).unwrap();
    let mut r = Restauracion {
        op: o,
        origen: Origen::Colocada,
        paso: PasoRestauracion::Copiar,
        apartado: 0,
    };
    d.anotar(ruta, Fase::Restaurando(r)).unwrap();
    while hecha && r.paso != PasoRestauracion::Hecha {
        r = r.siguiente().unwrap();
        d.anotar(ruta, Fase::Restaurando(r)).unwrap();
    }
    Lectura::Valido(d)
}

/// Lo que dice la tabla de `decidir` (su documentación), fila a fila.
#[derive(Debug, PartialEq)]
enum Esperado {
    Nada(Situacion),
    Reparar(Desenlace),
    Informar(Anomalia),
}

fn esperado(diario: &str, e: char, c: char) -> Esperado {
    use Anomalia as An;
    use Desenlace as De;
    use Esperado::{Informar, Nada, Reparar};
    let intacto = c == 'c';
    let sin_op = |situacion| match e {
        'a' | 'n' | 'x' => Nada(situacion),
        '-' => Informar(An::SinEjecutable),
        _ => Informar(An::EjecutableNoArranca),
    };
    match diario {
        "ausente" | "reposo" => sin_op(Situacion::SinOperacion),
        "preparando" => sin_op(Situacion::EnPreparacion),
        "colocando" => match e {
            'a' | 'A' => Reparar(De::ColocacionDeshecha),
            '-' if intacto => Reparar(De::ColocacionDeshecha),
            '-' => Informar(An::SinEjecutable),
            'n' if intacto => Reparar(De::ColocacionCompletada),
            'N' if intacto => Reparar(De::ColocacionDeshecha),
            'n' | 'N' => Informar(An::ConservadoPerdido),
            _ => Informar(An::EjecutableAjeno),
        },
        "colocado" => match e {
            'n' if intacto => Nada(Situacion::PendienteDePrueba),
            'N' | '-' if intacto => Reparar(De::VueltaCompletada),
            'n' | 'N' => Informar(An::ConservadoPerdido),
            '-' => Informar(An::SinEjecutable),
            'a' | 'A' => Informar(An::Incoherente),
            _ => Informar(An::EjecutableAjeno),
        },
        "restaurando" => Nada(Situacion::BaseARestaurar),
        "restaurado" => match e {
            'n' | 'N' | '-' if intacto => Reparar(De::VueltaCompletada),
            'n' | 'N' => Informar(An::ConservadoPerdido),
            '-' => Informar(An::SinEjecutable),
            'a' | 'A' => Informar(An::Incoherente),
            _ => Informar(An::EjecutableAjeno),
        },
        "volviendo" => match e {
            'n' | 'N' | '-' if intacto => Reparar(De::VueltaCompletada),
            'n' | 'N' => Informar(An::ConservadoPerdido),
            '-' => Informar(An::SinEjecutable),
            'a' | 'A' => Reparar(De::VueltaCompletada),
            _ => Informar(An::EjecutableAjeno),
        },
        otro => panic!("{otro}"),
    }
}

/// Adónde debe llevar `bin/engram` cada desenlace.
fn ejecutable_tras(desenlace: Desenlace) -> &'static str {
    match desenlace {
        Desenlace::ColocacionDeshecha | Desenlace::VueltaCompletada => ANTERIOR,
        Desenlace::ColocacionCompletada => NUEVO,
    }
}

#[test]
fn tabla_exhaustiva() {
    let c = Carpeta::nueva();
    let mut filas = 0;
    for nombre in DIARIOS {
        let ruta = c.fichero(format!("{nombre}.json"));
        let lectura = diario(nombre, &ruta);
        for e in ESTADOS_E {
            for cons in ESTADOS_C {
                let obs = Observacion {
                    ejecutable: contenido_e(e).map(|t| Presente {
                        huella: huella(t),
                        arranca: e.is_ascii_lowercase(),
                    }),
                    conservado: contenido_c(cons).map(huella),
                    libre: 7,
                };
                for estrategia in [Estrategia::Apartar, Estrategia::Enlazar] {
                    let plan = decidir(&lectura, &obs, estrategia);
                    let obtenido = match plan {
                        Plan::Nada(s) => Esperado::Nada(s),
                        Plan::Reparar { desenlace, .. } => Esperado::Reparar(desenlace),
                        Plan::Informar(a) => Esperado::Informar(a),
                    };
                    let esperado = match nombre {
                        "ilegible" => match &lectura {
                            Lectura::Ilegible(err) => {
                                Esperado::Informar(Anomalia::DiarioIlegible(err.clone()))
                            }
                            otra => panic!("{otra:?}"),
                        },
                        _ => esperado(nombre, e, cons),
                    };
                    assert_eq!(obtenido, esperado, "{nombre} E={e} C={cons} {estrategia:?}");
                    filas += 1;
                }
            }
        }
    }
    assert_eq!(filas, 9 * 7 * 3 * 2);
}

/// Cada plan de reparación de la tabla, ejecutado de verdad: lleva al ejecutable de su desenlace,
/// no pierde el anterior y deja un estado en el que otra recuperación no repara nada.
#[test]
fn cada_reparacion_lleva_a_su_desenlace() {
    let mut reparaciones = 0;
    for nombre in ["colocando", "colocado", "restaurado", "volviendo"] {
        for e in ESTADOS_E {
            for cons in ESTADOS_C {
                for estrategia in [Estrategia::Apartar, Estrategia::Enlazar] {
                    let Esperado::Reparar(desenlace) = esperado(nombre, e, cons) else {
                        continue;
                    };
                    let b = Banco::preparado(NUEVO, false);
                    std::fs::remove_file(b.bin.ruta(Fichero::Nuevo(v("5.1.0")))).unwrap();
                    let mut lectura = diario(nombre, &b.ruta_diario);
                    for (f, t) in [
                        (Fichero::Ejecutable, contenido_e(e)),
                        (Fichero::Conservado(v("5.0.0")), contenido_c(cons)),
                    ] {
                        let _ = std::fs::remove_file(b.bin.ruta(f));
                        if let Some(t) = t {
                            b.poner(f, t);
                        }
                    }
                    // «No arranca» = mayúscula: ese contenido no pasa la comprobación.
                    let roto = (!e.is_ascii_lowercase()).then(|| contenido_e(e)).flatten();
                    let comprobar = |p: &Path| {
                        let t = std::fs::read_to_string(p).ok()?;
                        if Some(t.as_str()) == roto {
                            None
                        } else {
                            falsa(p)
                        }
                    };
                    let que = format!("{nombre} E={e} C={cons} {estrategia:?}");
                    let plan = recuperar_con(
                        &b.testigo,
                        &b.bin,
                        &mut lectura,
                        &b.ruta_diario,
                        &comprobar,
                        estrategia,
                    )
                    .unwrap_or_else(|err| panic!("{que}: {err}"));
                    assert!(
                        matches!(plan, Plan::Reparar { desenlace: d, .. } if d == desenlace),
                        "{que}: {plan:?}"
                    );
                    assert_eq!(
                        b.ejecutable().as_deref(),
                        Some(ejecutable_tras(desenlace)),
                        "{que}"
                    );
                    assert!(b.hay(ANTERIOR), "{que}: se perdió el anterior");
                    let mut otra = Diario::abrir(&b.ruta_diario);
                    let segunda = recuperar_con(
                        &b.testigo,
                        &b.bin,
                        &mut otra,
                        &b.ruta_diario,
                        &comprobar,
                        estrategia,
                    )
                    .unwrap();
                    assert!(
                        !matches!(segunda, Plan::Reparar { .. }),
                        "{que}: {segunda:?}"
                    );
                    reparaciones += 1;
                }
            }
        }
    }
    assert!(reparaciones > 20, "{reparaciones}");
}

/// Aplicar el plan de una recuperación otra vez, de inmediato (p. ej. tras un fallo al informar),
/// no cambia nada: cada paso comprueba antes por huella y anotar la fase en la que ya se está no
/// hace nada.
#[test]
fn reaplicar_un_plan_de_una_sola_fase_no_cambia_nada() {
    for estrategia in [Estrategia::Apartar, Estrategia::Enlazar] {
        let b = Banco::preparado(NUEVO_ROTO, false);
        let mut d = b.diario();
        let pasos = planificar_colocar(&b.bin, &d, estrategia).unwrap();
        // Colocado en disco, sin anotar `colocado`: la recuperación deshace bajo `colocando`.
        ejecutar(
            &b.bin,
            Some((&mut d, &b.ruta_diario)),
            &pasos[..pasos.len() - 1],
        )
        .unwrap();
        let mut lectura = Diario::abrir(&b.ruta_diario);
        let plan = recuperar_con(
            &b.testigo,
            &b.bin,
            &mut lectura,
            &b.ruta_diario,
            &falsa,
            estrategia,
        )
        .unwrap();
        let Plan::Reparar {
            pasos: reparacion, ..
        } = plan
        else {
            panic!("{plan:?}");
        };
        let foto = b.foto();
        let mut d = b.diario();
        ejecutar(&b.bin, Some((&mut d, &b.ruta_diario)), &reparacion).unwrap();
        assert_eq!(b.foto(), foto, "{estrategia:?}");
    }
}
