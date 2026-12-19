//! Las guardas de las capas por el camino REAL del hook: la función del hook de Claude Code
//! (`pretooluse`, `posttooluse`, `subagent-stop`), la tubería y un demonio de Rust en el mismo
//! proceso con una base en disco que ya trae la capa `rust`. Es lo que une el proceso del hook con
//! el demonio; las decisiones de cada caso las prueban las del propio módulo (`hooks::guardas`).
//!
//! También mide el criterio 19 (el freno añade menos de 50 ms por escritura en el peor caso de 100
//! llamadas) y comprueba que `health` enseña los dos contadores.

mod comun;

use comun::armado::Armado;
use comun::guardas::{base_con_capas, entrada_real};
use comun::herramientas::{con_variables, herramienta};
use engram_motor::hooks::{adaptador_taps, subagent_stop, Contexto};
use engram_motor::rutas::Rutas;
use std::time::{Duration, Instant};

/// Capa con varios patrones, como la de las reglas de un lenguaje.
const PATRONES: &[&str] = &[
    "*.rs",
    "Cargo.toml",
    "Cargo.lock",
    "**/src/**/*.rs",
    "*.toml",
];

/// Demonio con la base ya con la capa `rust`, y un contexto de hook que lo encuentra.
fn montar(nombre: &str) -> (Armado, Contexto) {
    let mut a = Armado::nuevo(nombre);
    base_con_capas(&a.bd, &[("rust", PATRONES)]);
    let bd = a.bd.to_string_lossy().into_owned();
    a.config = con_variables(&a.config, &[("MCP_MEMORY_DB", &bd)]);
    a.arrancar();
    let ctx = Contexto::nuevo(a.config.clone(), Rutas::desde_raiz(comun::raiz_repo()));
    (a, ctx)
}

fn sin_demonio(ctx: &Contexto, vars: &[(&str, &str)]) -> Contexto {
    let mut c = ctx.clone();
    c.config = con_variables(&c.config, vars);
    c
}

fn deniega(stdout: &str) -> bool {
    stdout.contains("\"permissionDecision\":\"deny\"")
}

#[test]
fn el_freno_por_el_hook_y_el_demonio() {
    let (_a, mut ctx) = montar("gu-freno");
    let escribir = entrada_real("pretooluse-write-principal", &[]);
    let r = adaptador_taps::pretooluse(&mut ctx, &escribir);
    assert!(deniega(&r.stdout), "{}", r.stdout);
    assert_eq!(r.codigo, 0);

    // Cargar la capa: el PostToolUse real de la herramienta MCP, con `capa`.
    let carga = entrada_real(
        "posttooluse-mcp-engram-principal",
        &[
            ("tool_name", "\"mcp__engram__get_preferences\""),
            ("tool_input", r#"{"capa":"rust"}"#),
        ],
    );
    let r = adaptador_taps::posttooluse(&mut ctx, &carga);
    assert!(!deniega(&r.stdout));
    let r = adaptador_taps::pretooluse(&mut ctx, &escribir);
    assert!(!deniega(&r.stdout), "{}", r.stdout);

    // El peón no hereda: su escritura se deniega; su SubagentStop (real) no toca al principal.
    let peon = entrada_real("pretooluse-write-subagente", &[]);
    assert!(deniega(&adaptador_taps::pretooluse(&mut ctx, &peon).stdout));
    let cierre = entrada_real("subagent-stop", &[]);
    let r = subagent_stop::ejecutar(&mut ctx, &cierre);
    assert!(!deniega(&r.stdout));
    assert!(!deniega(
        &adaptador_taps::pretooluse(&mut ctx, &escribir).stdout
    ));

    // Interruptor apagado en el entorno del hook: ni se pregunta al demonio.
    let mut apagado = sin_demonio(&ctx, &[("ENGRAM_FRENO_CAPAS", "0")]);
    assert!(!deniega(
        &adaptador_taps::pretooluse(&mut apagado, &peon).stdout
    ));
}

#[test]
fn sin_demonio_la_escritura_pasa_sin_arrancar_ninguno() {
    // Base sin demonio: el hook no debe arrancar uno ni retrasarse.
    let a = Armado::nuevo("gu-sin");
    let bd = a.bd.to_string_lossy().into_owned();
    let config = con_variables(&a.config, &[("MCP_MEMORY_DB", &bd)]);
    let mut ctx = Contexto::nuevo(config, Rutas::desde_raiz(comun::raiz_repo()));
    let inicio = Instant::now();
    let r = adaptador_taps::pretooluse(&mut ctx, &entrada_real("pretooluse-write-principal", &[]));
    assert!(!deniega(&r.stdout), "{}", r.stdout);
    assert!(r.stderr.is_empty(), "sin ruido por stderr: {}", r.stderr);
    assert!(inicio.elapsed() < Duration::from_secs(2));
}

/// Criterio 19. Cifras (peor y mediana) por el camino real del hook y el demonio; el umbral de la
/// prueba es holgado (10 veces el criterio) para que no dependa de la carga de la máquina: la cifra
/// que importa es la que imprime y se da en el informe de la fase.
#[test]
fn el_freno_cuesta_poco_por_escritura() {
    let (_a, mut ctx) = montar("gu-medida");
    let escribir = entrada_real("pretooluse-write-principal", &[]);
    let medir = |ctx: &mut Contexto, esperado: bool| -> Vec<Duration> {
        (0..100)
            .map(|_| {
                let t = Instant::now();
                let r = adaptador_taps::pretooluse(ctx, &escribir);
                let d = t.elapsed();
                assert_eq!(deniega(&r.stdout), esperado, "{}", r.stdout);
                d
            })
            .collect()
    };
    let resumen = |mut v: Vec<Duration>| {
        v.sort();
        (*v.last().unwrap(), v[v.len() / 2])
    };
    // Primera llamada aparte: abre la conexión de la tubería por primera vez.
    let _ = adaptador_taps::pretooluse(&mut ctx, &escribir);
    let (peor_d, mediana_d) = resumen(medir(&mut ctx, true));
    let carga = entrada_real(
        "posttooluse-mcp-engram-principal",
        &[
            ("tool_name", "\"mcp__engram__get_preferences\""),
            ("tool_input", r#"{"capa":"rust"}"#),
        ],
    );
    let _ = adaptador_taps::posttooluse(&mut ctx, &carga);
    let (peor_p, mediana_p) = resumen(medir(&mut ctx, false));
    eprintln!(
        "CRITERIO 19 (hook + tubería + demonio, 100 llamadas): denegadas peor {peor_d:?} mediana {mediana_d:?}; pasan peor {peor_p:?} mediana {mediana_p:?}"
    );
    assert!(peor_d < Duration::from_millis(500), "{peor_d:?}");
    assert!(peor_p < Duration::from_millis(500), "{peor_p:?}");
}

/// Criterio 17 de punta a punta: lo que el freno cuenta en el demonio lo enseña `health`.
#[test]
fn health_enseña_las_denegaciones_y_los_fallos() {
    let (a, mut ctx) = montar("gu-salud");
    let mut c = a.cruda_autenticada();
    // Denegación (por el camino del hook).
    let escribir = entrada_real("pretooluse-write-principal", &[]);
    assert!(deniega(
        &adaptador_taps::pretooluse(&mut ctx, &escribir).stdout
    ));
    // Fallo interno: una escritura de `Write` sin `tool_input` utilizable llega al demonio, que la
    // deja pasar y la cuenta.
    let malformada = entrada_real("pretooluse-write-principal", &[("tool_input", "null")]);
    assert!(!deniega(
        &adaptador_taps::pretooluse(&mut ctx, &malformada).stdout
    ));
    let (t, error) = herramienta(&mut c, 1.0, "S1", "health", "{}");
    assert!(!error, "{t}");
    assert!(t.contains("Freno de capas de preferencias"), "{t}");
    // Los contadores son del proceso (aquí lo comparten todos los casos del binario): solo importa que
    // los dos aparezcan, con su recuento.
    assert!(t.contains("herramientas frenadas"), "{t}");
    assert!(t.contains("fallos internos del freno"), "{t}");
    // Y el fallo dejó su causa en el registro del demonio.
    assert!(
        a.log().contains("[engram guardas] fallo interno"),
        "{}",
        a.log()
    );
}
