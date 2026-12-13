//! Prueba DIFERENCIAL de `Reloj::programar_limite` contra el `RelojToques.programarLimite` real de
//! Node (`tests/datos/gen_reloj_limite.mjs`).
//!
//! Oráculo CONGELADO: `tests/datos/reloj_limite_node.json`, grabado el 2026-12-10 con
//! `congelar_oraculo.mjs` a partir de `gen_reloj_limite.mjs` y ya sin Node en la prueba. Tras borrar Node se
//! mantiene como los vectores del instalador (D-369): se edita a propósito revisando el diff.
//!
//! Se compara, paso a paso, el resultado (programado o el motivo de
//! ignorarlo, con la hora de despertar) y el estado COMPLETO de las tablas (incluido el vector del
//! trigger de la señal), incluyendo los interruptores, los parámetros inválidos, el horizonte y la
//! cuota de programaciones nuevas por sesión.

use super::{Ignorada, Programacion, Reloj, SenalDeLimite};
use crate::almacen::diferencial::estado::{diferencias, Diferencia, Estado};
use crate::almacen::diferencial::jugador::{fijar_reloj, reloj_del_arnes};
use crate::almacen::memorias::borrar;
use crate::almacen::pendientes::limite_de_sesion;
use crate::almacen::pruebas_comunes::Carpeta;
use crate::almacen::{Almacen, ModoAlmacen, Opciones, Sincronizacion, PERFIL_POR_DEFECTO};
use crate::config::Config;
use crate::herramientas::diferencial::congelado::cargar;
use crate::herramientas::diferencial::dobles::EmbebedorSintetico;
use crate::herramientas::diferencial::texto;
use crate::json::Valor;
use crate::sincro::bloquear;
use std::sync::Mutex;

/// Traduce el motivo de Node al de Rust.
fn motivo(m: &str) -> Ignorada {
    match m {
        "wake_apagado" => Ignorada::RelojApagado,
        "limite_apagado" => Ignorada::LimiteApagado,
        "parametros_invalidos" => Ignorada::ParametrosInvalidos,
        "reposicion_lejana" => Ignorada::ReposicionLejana,
        "cuota_excedida" => Ignorada::CuotaExcedida,
        otro => panic!("motivo desconocido en la referencia: {otro}"),
    }
}

#[test]
fn programar_limite_es_el_de_node() {
    let carpeta = Carpeta::nueva();
    let dir = carpeta.fichero("limite");
    std::fs::create_dir_all(&dir).unwrap();
    let referencia = cargar("reloj_limite_node.json", &dir);
    let caso = &referencia
        .campo("casos")
        .and_then(Valor::como_lista)
        .unwrap()[0];
    fijar_reloj(1_780_000_000_000);
    let (almacen, _) = Almacen::abrir(Opciones {
        ruta: dir.join("limite-inicial.db"),
        perfil: PERFIL_POR_DEFECTO,
        estricto: false,
        sincronizacion: Sincronizacion::Normal,
        modo: ModoAlmacen::Demonio,
        reloj: reloj_del_arnes,
    })
    .unwrap();
    let base = Mutex::new(almacen);
    let estado_rust = |b: &Mutex<Almacen>| Estado::de_almacen(&bloquear(b)).unwrap();
    let mut node = Estado::de_json(caso.campo("inicial").unwrap()).unwrap();
    // Un solo reloj de toques vive entre pasos (la cuota está en su memoria).
    let reloj = Reloj::new();
    let (mut programadas, mut ignoradas, mut borradas) = (0, 0, 0);
    for (i, paso) in caso
        .campo("pasos")
        .and_then(Valor::como_lista)
        .unwrap()
        .iter()
        .enumerate()
    {
        let lugar = format!("paso {}", i + 1);
        let ahora = paso.campo("reloj").and_then(Valor::como_numero).unwrap() as i64;
        fijar_reloj(ahora);
        if let Some(sesion) = paso.campo("borrar").and_then(Valor::como_texto) {
            let id = bloquear(&base)
                .leer(|l| limite_de_sesion(l, sesion))
                .unwrap()
                .map(|v| v.id);
            if let Some(id) = id {
                bloquear(&base).escribir(|t| borrar(t, id)).unwrap();
            }
            borradas += 1;
        } else {
            let env = paso.campo("env").and_then(Valor::como_objeto).unwrap();
            let config = Config::desde_pares(
                env.iter()
                    .map(|(k, v)| (k.to_string(), v.como_texto().unwrap().to_string())),
            );
            let sesion = paso
                .campo("sesion")
                .and_then(Valor::como_texto)
                .unwrap_or("");
            // Una reposición que Node ve como no finita (NaN, texto, null, Infinity) llega como texto.
            let reposicion = paso
                .campo("reposicion")
                .and_then(Valor::como_numero)
                .unwrap_or(f64::NAN);
            let ambito = paso.campo("ambito").and_then(Valor::como_texto);
            let r = reloj
                .programar_limite(
                    &base,
                    &config,
                    &EmbebedorSintetico,
                    &SenalDeLimite {
                        sesion,
                        reposicion_ms: reposicion,
                        ambito,
                    },
                    ahora,
                )
                .unwrap();
            let esperado = paso.campo("resultado").unwrap();
            match texto(esperado, "estado") {
                "programado" => {
                    let due = esperado
                        .campo("dueAt")
                        .and_then(Valor::como_numero)
                        .unwrap() as i64;
                    assert_eq!(r, Programacion::Programada { due_at: due }, "{lugar}");
                    programadas += 1;
                }
                _ => {
                    assert_eq!(
                        r,
                        Programacion::Ignorada(motivo(texto(esperado, "motivo"))),
                        "{lugar}"
                    );
                    ignoradas += 1;
                }
            }
        }
        node.aplicar_delta(paso.campo("estado").unwrap()).unwrap();
        let resto: Vec<Diferencia> = diferencias(&node, &estado_rust(&base));
        assert!(
            resto.is_empty(),
            "estado tras {lugar}:\n{}",
            resto
                .iter()
                .map(Diferencia::describir)
                .collect::<Vec<_>>()
                .join("\n")
        );
    }
    assert!(
        programadas >= 8 && ignoradas >= 10 && borradas == 3,
        "{programadas} {ignoradas} {borradas}"
    );
}
