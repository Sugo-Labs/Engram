//! Pruebas de `engram almacen` sobre bases SINTÉTICAS en carpetas temporales propias.
//!
//! Aislamiento de la ruta por defecto (la de la instalación): todas las pruebas pasan `--db`, y el
//! entorno que reciben lleva una ruta por defecto que, si alguien la pidiera, anota la llamada y
//! falla; cada prueba comprueba que NO se pidió ([`Mundo::sin_ruta_por_defecto`]). La prueba de
//! binario real (`engram/tests/almacen_orden.rs`) cubre además la variable `MCP_MEMORY_DB`.
//!
//! Las bases salen de los volcados de `tests/datos/vec0_node.json` (Node real con sqlite-vec), el
//! mismo origen que las pruebas de la migración: una vieja con `vec0` (esquema 1) y, migrada con la
//! puerta, una del esquema 2.

use std::cell::Cell;
use std::path::{Path, PathBuf};

use super::{ejecutar_con, Entorno};
use crate::almacen::esquema::huella::huellas_de_tablas;
use crate::almacen::pruebas_comunes::{
    abrir as abrir_con, caso, construir, leer_referencia, Carpeta,
};
use crate::almacen::{Almacen, ModoAlmacen, Opciones};
use crate::cifra::{hex_codificar, sha256};
use crate::colores::Paleta;
use crate::json::{self, Valor};

/// Entorno de prueba y registro de lo que pidió.
struct Mundo {
    llamadas_ruta_por_defecto: Cell<usize>,
    demonio_vivo: bool,
}

struct Resultado {
    codigo: i32,
    out: String,
    err: String,
}

impl Mundo {
    fn nuevo(demonio_vivo: bool) -> Mundo {
        Mundo {
            llamadas_ruta_por_defecto: Cell::new(0),
            demonio_vivo,
        }
    }

    fn correr(&self, args: &[&str]) -> Resultado {
        let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
        let por_defecto = || {
            self.llamadas_ruta_por_defecto
                .set(self.llamadas_ruta_por_defecto.get() + 1);
            Err("la ruta por defecto no debe usarse en las pruebas".to_owned())
        };
        let vivo = |_: &Path| self.demonio_vivo;
        let entorno = Entorno {
            config: &crate::config::Config::desde_pares::<[(&str, &str); 0], &str, &str>([]),
            paleta: Paleta::SIN_COLOR,
            ruta_por_defecto: &por_defecto,
            demonio_vivo: &vivo,
            dir_datos: &|| None,
            reloj: crate::compat_js::ahora_ms,
            zona: crate::compat_js::ZonaHoraria::Fija { minutos: 120 },
            umbrales_organicos: &|| None,
            documentos: &crate::herramientas::diferencial::dobles::EmbebedorSintetico,
            consultas: &crate::herramientas::SinEmbebedor,
            ttl_handoff_ms: 14.0 * 86_400_000.0,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let codigo = ejecutar_con(&args, &entorno, &mut out, &mut err);
        Resultado {
            codigo,
            out: String::from_utf8(out).unwrap(),
            err: String::from_utf8(err).unwrap(),
        }
    }

    /// La ruta por defecto (la de la instalación) no se pidió nunca.
    fn sin_ruta_por_defecto(&self) {
        assert_eq!(self.llamadas_ruta_por_defecto.get(), 0);
    }
}

fn texto(p: &Path) -> String {
    p.to_str().unwrap().to_owned()
}

fn json_de(r: &Resultado) -> Valor {
    assert_eq!(
        r.out.trim_end().lines().count(),
        1,
        "una sola línea JSON: {}",
        r.out
    );
    json::leer(r.out.trim_end()).unwrap()
}

fn campo_num(v: &Valor, c: &str) -> f64 {
    v.campo(c).unwrap().como_numero().unwrap()
}

fn hash_fichero(p: &Path) -> String {
    hex_codificar(&sha256(&std::fs::read(p).unwrap()))
}

/// Base del esquema 1 con `vec0` (la que deja Node), reconstruida del volcado «basica».
fn base_vieja(dir: &Carpeta) -> PathBuf {
    let referencia = leer_referencia("vec0_node.json");
    drop(construir(dir, caso(&referencia, "basica")));
    dir.fichero("t.db")
}

/// Base del esquema 2 con datos: la anterior migrada con la puerta de mantenimiento.
fn base_migrada(dir: &Carpeta) -> PathBuf {
    let ruta = base_vieja(dir);
    let mut o = Opciones::nuevas(&ruta);
    o.modo = ModoAlmacen::Mantenimiento;
    drop(Almacen::abrir(o).unwrap());
    ruta
}

fn version_de(ruta: &Path) -> i64 {
    let c = abrir_con(ruta);
    crate::almacen::esquema::leer_version(&c).unwrap()
}

fn contar(ruta: &Path, sql: &'static str) -> i64 {
    abrir_con(ruta)
        .preparar(sql)
        .unwrap()
        .una(&[], |f| f.entero(0))
        .unwrap()
        .unwrap()
}

// ── uso ─────────────────────────────────────────────────────────────────────────────────

#[test]
fn la_ayuda_y_los_errores_de_uso_dan_los_codigos_de_servicio() {
    let m = Mundo::nuevo(false);
    let sin = m.correr(&[]);
    assert_eq!(sin.codigo, 2);
    assert!(
        sin.out.is_empty() && sin.err.contains("falta la suborden"),
        "{}",
        sin.err
    );
    let ayuda = m.correr(&["--help"]);
    assert!(
        ayuda.out.contains("Subórdenes:") && ayuda.out.contains("estado") && ayuda.err.is_empty()
    );
    assert_eq!(m.correr(&["--help"]).codigo, 0);
    for args in [
        vec!["nada"],
        vec!["estado", "--no-existe"],
        vec!["copia"],
        vec!["estado", "--simular"],
        vec!["estado", "sobra"],
        vec!["estado", "--db"],
        vec!["--json"],
    ] {
        let r = m.correr(&args);
        assert_eq!(r.codigo, 2, "{args:?}");
        assert!(!r.err.is_empty(), "{args:?}");
    }
    m.sin_ruta_por_defecto();
}

#[test]
fn un_fichero_que_no_existe_se_niega_sin_crearlo() {
    let dir = Carpeta::nueva();
    let ruta = dir.fichero("no-existe.db");
    let m = Mundo::nuevo(false);
    for sub in ["estado", "verificar", "migrar", "reparar"] {
        let r = m.correr(&[sub, "--db", &texto(&ruta)]);
        assert_eq!(r.codigo, 1, "{sub}");
        assert!(r.err.contains("no existe la base"), "{sub}: {}", r.err);
    }
    assert!(!ruta.exists(), "una orden de mantenimiento no crea la base");
    m.sin_ruta_por_defecto();
}

#[test]
fn sin_db_se_usa_la_ruta_por_defecto_inyectada_y_su_error_se_cuenta() {
    // Es la contraprueba del aislamiento: la ruta por defecto SOLO se pide sin `--db`.
    let m = Mundo::nuevo(false);
    let r = m.correr(&["estado"]);
    assert_eq!(r.codigo, 1);
    assert!(r.err.contains("no se pudo resolver la base"));
    assert_eq!(m.llamadas_ruta_por_defecto.get(), 1);
}

// ── estado ──────────────────────────────────────────────────────────────────────────────

#[test]
fn estado_de_una_base_nueva_y_de_una_migrada() {
    let dir = Carpeta::nueva();
    let nueva = dir.fichero("nueva.db");
    drop(Almacen::abrir(Opciones::nuevas(&nueva)).unwrap());
    let m = Mundo::nuevo(false);
    let r = m.correr(&["estado", "--db", &texto(&nueva)]);
    assert_eq!(r.codigo, 0, "{}", r.err);
    assert!(
        r.out.contains("al día") && r.out.contains("esquema: 4"),
        "{}",
        r.out
    );
    let j = m.correr(&["estado", "--db", &texto(&nueva), "--json"]);
    assert_eq!(j.codigo, 0, "{}", j.err);
    let v = json_de(&j);
    assert_eq!(campo_num(&v, "version_esquema"), 4.0);
    assert_eq!(
        v.campo("necesita_migracion").unwrap().como_booleano(),
        Some(false)
    );
    assert_eq!(
        v.campo("demonio_vivo").unwrap().como_booleano(),
        Some(false)
    );

    let dir2 = Carpeta::nueva();
    let migrada = base_migrada(&dir2);
    let v = json_de(&m.correr(&["estado", "--db", &texto(&migrada), "--json"]));
    assert!(campo_num(&v, "memorias") > 0.0);
    assert_eq!(
        v.campo("origen_vectores").unwrap().como_texto(),
        Some("tablas")
    );
    m.sin_ruta_por_defecto();
}

#[test]
fn estado_de_una_base_vieja_no_la_toca_y_dice_que_falta_migrar() {
    let dir = Carpeta::nueva();
    let ruta = base_vieja(&dir);
    let antes = hash_fichero(&ruta);
    let m = Mundo::nuevo(true);
    let v = json_de(&m.correr(&["estado", "--db", &texto(&ruta), "--json"]));
    assert_eq!(campo_num(&v, "version_esquema"), 1.0);
    assert_eq!(
        v.campo("necesita_migracion").unwrap().como_booleano(),
        Some(true)
    );
    assert_eq!(
        v.campo("origen_vectores").unwrap().como_texto(),
        Some("vec0")
    );
    assert_eq!(v.campo("demonio_vivo").unwrap().como_booleano(), Some(true));
    assert_eq!(hash_fichero(&ruta), antes, "estado es de solo lectura");
    assert!(!dir.fichero("pre-5.0.0").exists());
    m.sin_ruta_por_defecto();
}

// ── verificar ───────────────────────────────────────────────────────────────────────────

#[test]
fn verificar_da_correcto_en_una_base_sana_vieja_o_migrada() {
    let m = Mundo::nuevo(false);
    let (dir_vieja, dir_migrada) = (Carpeta::nueva(), Carpeta::nueva());
    for ruta in [base_vieja(&dir_vieja), base_migrada(&dir_migrada)] {
        let r = m.correr(&["verificar", "--db", &texto(&ruta), "--json"]);
        assert_eq!(r.codigo, 0, "{}{}", r.out, r.err);
        let v = json_de(&r);
        assert_eq!(
            v.campo("correcto").unwrap().como_booleano(),
            Some(true),
            "{}",
            r.out
        );
        assert!(!v.campo("huellas").unwrap().como_lista().unwrap().is_empty());
    }
    m.sin_ruta_por_defecto();
}

#[test]
fn verificar_no_escribe_y_es_repetible() {
    let dir = Carpeta::nueva();
    let ruta = base_migrada(&dir);
    let m = Mundo::nuevo(false);
    let a = m.correr(&["verificar", "--db", &texto(&ruta), "--json"]);
    let b = m.correr(&["verificar", "--db", &texto(&ruta), "--json"]);
    let (va, vb) = (json_de(&a), json_de(&b));
    // Las huellas de las tablas de datos no cambian entre dos verificaciones.
    assert_eq!(va.campo("huellas"), vb.campo("huellas"));
}

#[test]
fn verificar_con_una_pagina_danada_falla_con_codigo_1() {
    let dir = Carpeta::nueva();
    let ruta = base_migrada(&dir);
    // La migración dejó el WAL consolidado: se machaca la cabecera de la página raíz de `memories`.
    let raiz = contar(
        &ruta,
        "SELECT rootpage FROM sqlite_schema WHERE name = 'memories'",
    ) as usize;
    let mut bytes = std::fs::read(&ruta).unwrap();
    let inicio = (raiz - 1) * 4096;
    for b in &mut bytes[inicio..inicio + 64] {
        *b = 0xFF;
    }
    std::fs::write(&ruta, bytes).unwrap();
    let m = Mundo::nuevo(false);
    let r = m.correr(&["verificar", "--db", &texto(&ruta)]);
    assert_eq!(r.codigo, 1, "{}{}", r.out, r.err);
    assert!(!r.out.is_empty() || !r.err.is_empty());
}

#[test]
fn un_fichero_que_no_es_sqlite_falla_sin_modificarse() {
    let dir = Carpeta::nueva();
    let ruta = dir.fichero("basura.db");
    std::fs::write(
        &ruta,
        b"esto no es una base de datos de SQLite, ni de lejos",
    )
    .unwrap();
    let antes = hash_fichero(&ruta);
    let m = Mundo::nuevo(false);
    for sub in ["estado", "verificar", "migrar", "reparar"] {
        assert_eq!(m.correr(&[sub, "--db", &texto(&ruta)]).codigo, 1, "{sub}");
    }
    assert_eq!(hash_fichero(&ruta), antes);
}

// ── copia ───────────────────────────────────────────────────────────────────────────────

#[test]
fn copia_verificada_con_las_mismas_huellas_y_sin_pisar_un_destino() {
    let dir = Carpeta::nueva();
    let ruta = base_migrada(&dir);
    let destino = dir.fichero("copias").join("c.db");
    let m = Mundo::nuevo(true);
    let r = m.correr(&["copia", &texto(&destino), "--db", &texto(&ruta), "--json"]);
    assert_eq!(r.codigo, 0, "{}", r.err);
    let v = json_de(&r);
    assert_eq!(v.campo("sha256").unwrap().como_texto().unwrap().len(), 64);
    assert!(destino.is_file());
    assert_eq!(
        huellas_de_tablas(&abrir_con(&destino)).unwrap(),
        huellas_de_tablas(&abrir_con(&ruta)).unwrap()
    );
    // Segunda vez al mismo destino: se niega y deja la copia como estaba.
    let antes = hash_fichero(&destino);
    let r = m.correr(&["copia", &texto(&destino), "--db", &texto(&ruta)]);
    assert_eq!(r.codigo, 1);
    assert!(r.err.contains("no se pisa"), "{}", r.err);
    assert_eq!(hash_fichero(&destino), antes);
    // Tampoco puede pisar la propia base.
    assert_eq!(
        m.correr(&["copia", &texto(&ruta), "--db", &texto(&ruta)])
            .codigo,
        1
    );
    m.sin_ruta_por_defecto();
}

#[test]
fn copia_de_una_base_vieja_funciona_en_solo_lectura() {
    let dir = Carpeta::nueva();
    let ruta = base_vieja(&dir);
    let destino = dir.fichero("c.db");
    let r = Mundo::nuevo(false).correr(&["copia", &texto(&destino), "--db", &texto(&ruta)]);
    assert_eq!(r.codigo, 0, "{}", r.err);
    assert_eq!(version_de(&destino), 1, "la copia no migra");
    assert_eq!(version_de(&ruta), 1);
}

// ── migrar ──────────────────────────────────────────────────────────────────────────────

#[test]
fn migrar_deja_copia_previa_y_es_idempotente() {
    let dir = Carpeta::nueva();
    let ruta = base_vieja(&dir);
    let m = Mundo::nuevo(false);
    let r = m.correr(&["migrar", "--db", &texto(&ruta), "--json"]);
    assert_eq!(r.codigo, 0, "{}", r.err);
    let v = json_de(&r);
    assert_eq!(campo_num(&v, "version_inicial"), 1.0);
    assert_eq!(campo_num(&v, "version_final"), 4.0);
    assert_eq!(v.campo("sin_cambios").unwrap().como_booleano(), Some(false));
    assert_eq!(version_de(&ruta), 4);
    let carpeta = dir.fichero("pre-5.0.0");
    let copias = |c: &Path| std::fs::read_dir(c).unwrap().count();
    let antes = copias(&carpeta);
    assert!(carpeta.join("t.db").is_file() && carpeta.join("migracion.json").is_file());
    let huellas = huellas_de_tablas(&abrir_con(&ruta)).unwrap();

    // Segunda pasada: no cambia nada, no duplica copias ni informes.
    let r = m.correr(&["migrar", "--db", &texto(&ruta), "--json"]);
    assert_eq!(r.codigo, 0, "{}", r.err);
    assert_eq!(
        json_de(&r).campo("sin_cambios").unwrap().como_booleano(),
        Some(true)
    );
    assert_eq!(copias(&carpeta), antes);
    assert_eq!(huellas_de_tablas(&abrir_con(&ruta)).unwrap(), huellas);
    let texto_humano = m.correr(&["migrar", "--db", &texto(&ruta)]);
    assert!(
        texto_humano.out.contains("no hay nada que hacer"),
        "{}",
        texto_humano.out
    );
    m.sin_ruta_por_defecto();
}

#[test]
fn migrar_se_niega_con_el_demonio_vivo_y_no_toca_nada() {
    let dir = Carpeta::nueva();
    let ruta = base_vieja(&dir);
    let antes = hash_fichero(&ruta);
    let r = Mundo::nuevo(true).correr(&["migrar", "--db", &texto(&ruta)]);
    assert_eq!(r.codigo, 1);
    assert!(r.err.contains("demonio"), "{}", r.err);
    assert_eq!(hash_fichero(&ruta), antes);
    assert!(!dir.fichero("pre-5.0.0").exists());
}

/// Base de SQLite que NO es de Engram, con el diario por defecto (no WAL).
fn base_ajena(dir: &Carpeta) -> PathBuf {
    let ruta = dir.fichero("ajena.db");
    let c = crate::almacen::sqlite::Conexion::abrir(
        &ruta,
        crate::almacen::sqlite::ModoApertura::LecturaEscritura,
        crate::almacen::sqlite::Sincronizacion::Normal,
    )
    .unwrap();
    c.ejecutar("CREATE TABLE otra_cosa (id INTEGER PRIMARY KEY, dato TEXT)")
        .unwrap();
    c.ejecutar("PRAGMA journal_mode = DELETE").unwrap_or(());
    drop(c);
    ruta
}

#[test]
fn migrar_y_reparar_se_niegan_ante_un_fichero_ajeno_sin_tocarlo_dap10() {
    let dir = Carpeta::nueva();
    let ruta = base_ajena(&dir);
    let antes = hash_fichero(&ruta);
    let m = Mundo::nuevo(false);
    for sub in ["migrar", "reparar", "estado", "verificar"] {
        let r = m.correr(&[sub, "--db", &texto(&ruta)]);
        assert_eq!(r.codigo, 1, "{sub}: {}{}", r.out, r.err);
    }
    assert_eq!(
        hash_fichero(&ruta),
        antes,
        "el fichero ajeno queda byte a byte igual"
    );
    let nombres: Vec<String> = std::fs::read_dir(dir.fichero(""))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        nombres,
        ["ajena.db"],
        "sin -wal, -shm ni pre-5.0.0: {nombres:?}"
    );
}

// ── reparar ─────────────────────────────────────────────────────────────────────────────

const VECTORES_TRIGGER: &str = "SELECT COUNT(*) FROM memory_vectors_trigger";
const VECTORES_LESSON: &str = "SELECT COUNT(*) FROM memory_vectors_lesson";
/// Vectores de lesson de pendientes: la migración los copia tal como vienen de Node y `reparar` los
/// retira como ajenos, porque las pendientes no llevan lesson.
const LESSON_DE_PENDIENTES: &str = concat!(
    "SELECT COUNT(*) FROM memory_vectors_lesson v JOIN memories m ON m.id = v.memory_id WHERE m.type = '",
    crate::almacen::modelo::tipo_pendiente!(),
    "'"
);

/// Deja en la base migrada un vector sin memoria en cada espacio y un vector de longitud corta en
/// una memoria real (lo que un visor externo sin claves ajenas o un fallo podrían dejar).
fn ensuciar(ruta: &Path) {
    let c = abrir_con(ruta);
    c.ejecutar("PRAGMA foreign_keys = OFF").unwrap();
    for tabla in ["memory_vectors_trigger", "memory_vectors_lesson"] {
        c.preparar_sin_cache(&format!(
            "INSERT INTO {tabla}(memory_id, embedding) VALUES (987654, zeroblob(4096))"
        ))
        .unwrap()
        .ejecutar(&[])
        .unwrap();
    }
    c.ejecutar(
        "UPDATE memory_vectors_trigger SET embedding = x'0102' WHERE memory_id = (SELECT MIN(memory_id) FROM memory_vectors_trigger)",
    )
    .unwrap();
}

#[test]
fn reparar_simula_sin_escribir_retira_y_es_idempotente() {
    let dir = Carpeta::nueva();
    let ruta = base_migrada(&dir);
    let limpios = (
        contar(&ruta, VECTORES_TRIGGER),
        contar(&ruta, VECTORES_LESSON),
    );
    // Los de pendientes que trae la base heredada también son ajenos: se suman a lo que ensucia la
    // prueba.
    let heredados = contar(&ruta, LESSON_DE_PENDIENTES);
    assert!(heredados > 0, "la base de partida debe traer alguno");
    ensuciar(&ruta);
    let sucios = (
        contar(&ruta, VECTORES_TRIGGER),
        contar(&ruta, VECTORES_LESSON),
    );
    assert_eq!((sucios.0, sucios.1), (limpios.0 + 1, limpios.1 + 1));
    let m = Mundo::nuevo(true);

    // Simulación: cuenta y no toca.
    let r = m.correr(&["reparar", "--simular", "--json", "--db", &texto(&ruta)]);
    assert_eq!(r.codigo, 0, "{}", r.err);
    let v = json_de(&r);
    assert_eq!(v.campo("simulado").unwrap().como_booleano(), Some(true));
    let heredados = heredados as f64;
    assert_eq!(campo_num(&v, "total_retirado"), 3.0 + heredados);
    assert_eq!(campo_num(v.campo("trigger").unwrap(), "ajenos"), 1.0);
    assert_eq!(campo_num(v.campo("trigger").unwrap(), "malformados"), 1.0);
    assert_eq!(
        campo_num(v.campo("lesson").unwrap(), "ajenos"),
        1.0 + heredados
    );
    // Las memorias que ya no tenían vector (la migración descartó uno nulo del volcado).
    let ya_sin_vector = campo_num(&v, "sin_vector");
    assert_eq!(
        (
            contar(&ruta, VECTORES_TRIGGER),
            contar(&ruta, VECTORES_LESSON)
        ),
        sucios
    );

    // Reparación real (con el demonio vivo está permitida).
    let r = m.correr(&["reparar", "--json", "--db", &texto(&ruta)]);
    assert_eq!(r.codigo, 0, "{}", r.err);
    let v = json_de(&r);
    assert_eq!(v.campo("simulado").unwrap().como_booleano(), Some(false));
    assert_eq!(campo_num(&v, "total_retirado"), 3.0 + heredados);
    // El malformado retirado pasa a «sin vector», igual que los que ya lo estaban: la fase del
    // corpus los re-embebe (con el embebedor del entorno) y el de trigger vuelve a tener uno por
    // cada memoria que lo lleva.
    assert_eq!(campo_num(&v, "sin_vector"), ya_sin_vector + 1.0);
    assert_eq!(
        contar(&ruta, VECTORES_LESSON) as f64,
        limpios.1 as f64 - heredados
    );
    assert_eq!(contar(&ruta, LESSON_DE_PENDIENTES), 0);
    assert_eq!(
        contar(&ruta, VECTORES_TRIGGER) as f64,
        limpios.0 as f64 - 1.0 + ya_sin_vector + 1.0
    );

    // Segunda pasada: nada que retirar y la base verifica.
    let v = json_de(&m.correr(&["reparar", "--json", "--db", &texto(&ruta)]));
    assert_eq!(campo_num(&v, "total_retirado"), 0.0);
    let r = m.correr(&["verificar", "--db", &texto(&ruta)]);
    assert_eq!(r.codigo, 0, "{}{}", r.out, r.err);
    m.sin_ruta_por_defecto();
}

#[test]
fn reparar_en_una_base_sin_migrar_se_niega_y_no_la_migra() {
    let dir = Carpeta::nueva();
    let ruta = base_vieja(&dir);
    let m = Mundo::nuevo(false);
    let db = texto(&ruta);
    for args in [
        vec!["reparar", "--db", db.as_str()],
        vec!["reparar", "--simular", "--db", db.as_str()],
    ] {
        let r = m.correr(&args);
        assert_eq!(r.codigo, 1);
        assert!(r.err.contains("engram almacen migrar"), "{}", r.err);
    }
    assert_eq!(version_de(&ruta), 1);
    assert!(!dir.fichero("pre-5.0.0").exists());
}

#[test]
fn en_la_salida_humana_no_hay_json_y_en_la_json_no_hay_texto() {
    let dir = Carpeta::nueva();
    let ruta = base_migrada(&dir);
    let m = Mundo::nuevo(false);
    for sub in ["estado", "verificar"] {
        let humana = m.correr(&[sub, "--db", &texto(&ruta)]);
        assert!(
            json::leer(humana.out.trim_end()).is_err(),
            "{sub}: {}",
            humana.out
        );
        let maquina = m.correr(&[sub, "--db", &texto(&ruta), "--json"]);
        json_de(&maquina);
    }
}

#[test]
fn verificar_detecta_un_indice_fts5_danado() {
    // El índice se estropea sin tocar la tabla de contenido: es el caso que solo el
    // `integrity-check` de FTS5 ve.
    let dir = Carpeta::nueva();
    let ruta = base_migrada(&dir);
    {
        let c = abrir_con(&ruta);
        c.modo_defensivo(false).unwrap();
        // Los bloques de segmento del índice (ids por encima de los de estructura y promedios).
        c.ejecutar("DELETE FROM memories_fts_data WHERE id > 10")
            .unwrap();
    }
    let r = Mundo::nuevo(false).correr(&["verificar", "--db", &texto(&ruta), "--json"]);
    assert_eq!(r.codigo, 1, "{}{}", r.out, r.err);
    let v = json_de(&r);
    assert_eq!(
        v.campo("fts")
            .unwrap()
            .campo("correcta")
            .unwrap()
            .como_booleano(),
        Some(false),
        "{}",
        r.out
    );
}
