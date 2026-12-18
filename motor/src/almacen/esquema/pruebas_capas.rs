//! Pruebas de la migración 3 (capas de preferencias): criterio 1 de la especificación 5.1.0.
//!
//! Se parte siempre de una base REAL en el esquema anterior (se lleva con `preparar_hasta` hasta su
//! tope, que existe para esto) y se comprueba lo que la 3 añade, que no toca nada de lo anterior,
//! que es idempotente y que hace UNA copia previa solo cuando hay algo que proteger.

use super::huella::{huella_esquema, huellas_de_tablas, TABLAS_DE_DATOS};
use super::*;
use crate::almacen::pruebas_comunes::{abrir, Carpeta};
use crate::error::{ClaseSqlite, TipoRestriccion};

const ALTA: &str = "INSERT INTO memories (trigger, lesson, content_hash, created_at, updated_at, type) VALUES (?1, ?2, ?3, 10, 20, ?4)";
/// Las columnas que YA existían antes de la 3, de cada fila, como una sola cadena por fila (la
/// huella de `memories` cambia con las columnas nuevas, así que se compara el contenido anterior).
const CONTENIDO_ANTERIOR: &str = "SELECT printf('%d|%s|%s|%s|%d|%d|%s|%f|%f', id, trigger, lesson, content_hash, created_at, updated_at, ifnull(type, '~'), importance, volatility) FROM memories ORDER BY id";

fn poblar(c: &Conexion) {
    for (i, tipo) in [
        "preference",
        "preference",
        "preference",
        "memory",
        "memory",
        "handoff",
    ]
    .iter()
    .enumerate()
    {
        c.preparar(ALTA)
            .unwrap()
            .ejecutar(&[
                &format!("trigger {i}"),
                &format!("lección {i}"),
                &format!("hash{i}"),
                tipo,
            ])
            .unwrap();
    }
}

fn contenido_anterior(c: &Conexion) -> Vec<String> {
    c.preparar(CONTENIDO_ANTERIOR)
        .unwrap()
        .filas(&[], |f| f.texto(0).map(str::to_owned))
        .unwrap()
}

fn columnas(c: &Conexion, tabla: &'static str) -> Vec<String> {
    base::columnas_de(c, tabla).unwrap()
}

fn carpetas_previas(dir: &Carpeta) -> Vec<String> {
    let mut nombres: Vec<String> = std::fs::read_dir(dir.ruta())
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("pre-"))
        .collect();
    nombres.sort();
    nombres
}

fn ficheros_de(carpeta: &std::path::Path) -> usize {
    std::fs::read_dir(carpeta).unwrap().count()
}

#[test]
fn una_base_del_esquema_2_con_preferencias_pasa_a_3_sin_perder_nada() {
    let dir = Carpeta::nueva();
    let c = abrir(&dir.fichero("t.db"));
    preparar_hasta(&c, &PERFIL_POR_DEFECTO, 2, true).unwrap();
    poblar(&c);
    assert_eq!(leer_version(&c).unwrap(), 2);
    let antes = contenido_anterior(&c);
    assert_eq!(antes.len(), 6);
    let tablas_antes: Vec<_> = huellas_de_tablas(&c)
        .unwrap()
        .into_iter()
        .filter(|h| h.tabla != "memories")
        .collect();
    assert!(!columnas(&c, "memories").iter().any(|n| n == "capa"));

    let informe = preparar(&c).unwrap();

    assert_eq!((informe.version_inicial, informe.version_final), (2, 3));
    assert_eq!(informe.migraciones.len(), 1);
    assert_eq!(informe.migraciones[0].0, 3);
    for tabla in capas::TABLAS {
        assert!(existe_tabla(&c, tabla).unwrap(), "falta {tabla}");
        assert!(informe.migraciones[0].2.tablas_creadas.contains(&tabla));
    }
    assert_eq!(
        informe.migraciones[0].2.columnas_anadidas,
        ["memories.capa", "memories.orden"]
    );
    let c_memories = columnas(&c, "memories");
    assert!(c_memories.iter().any(|n| n == "capa") && c_memories.iter().any(|n| n == "orden"));
    // Las preferencias y el resto de filas siguen igual en lo que ya tenían; las columnas nuevas, a
    // NULL (capa base, al final).
    assert_eq!(contenido_anterior(&c), antes);
    let nulos = c
        .preparar("SELECT COUNT(*) FROM memories WHERE capa IS NULL AND orden IS NULL")
        .unwrap()
        .una(&[], |f| f.entero(0))
        .unwrap();
    assert_eq!(nulos, Some(6));
    // Las demás tablas de datos, ni se han enterado.
    let tablas_despues: Vec<_> = huellas_de_tablas(&c)
        .unwrap()
        .into_iter()
        .filter(|h| h.tabla != "memories" && !capas::TABLAS.contains(&h.tabla))
        .collect();
    assert_eq!(tablas_despues, tablas_antes);
    // Las tablas nuevas empiezan vacías.
    for tabla in capas::TABLAS {
        assert_eq!(super::huella::huella_tabla(&c, tabla).unwrap().filas, 0);
    }
    // El fichero que migra hace UNA copia previa, en la carpeta de la versión que introdujo el 3.
    let copia = informe.copia_previa.expect("hay copia previa");
    assert!(copia.ruta.is_file());
    assert_eq!(carpetas_previas(&dir), ["pre-5.1.0"]);
    assert_eq!(ficheros_de(&dir.fichero("pre-5.1.0")), 1);
    assert!(
        informe.cierre.is_none(),
        "el cierre es solo de la migración 2"
    );
}

#[test]
fn una_segunda_pasada_no_cambia_nada() {
    let dir = Carpeta::nueva();
    let c = abrir(&dir.fichero("t.db"));
    preparar_hasta(&c, &PERFIL_POR_DEFECTO, 2, true).unwrap();
    poblar(&c);
    preparar(&c).unwrap();

    let huellas = huellas_de_tablas(&c).unwrap();
    let esquema = huella_esquema(&c).unwrap();
    let segunda = preparar(&c).unwrap();

    assert_eq!((segunda.version_inicial, segunda.version_final), (3, 3));
    assert!(segunda.migraciones.is_empty());
    assert!(segunda.completado.is_none());
    assert!(segunda.copia_previa.is_none(), "no hay una segunda copia");
    assert_eq!(huellas_de_tablas(&c).unwrap(), huellas);
    assert_eq!(huella_esquema(&c).unwrap(), esquema);
    assert_eq!(ficheros_de(&dir.fichero("pre-5.1.0")), 1);

    // La propia función de la migración también es idempotente: aplicarla a mano otra vez no
    // cambia nada (informe vacío).
    let repetida = en_transaccion_inmediata(&c, capas::migracion_3).unwrap();
    assert!(repetida.es_vacio(), "{repetida:?}");
    assert_eq!(huella_esquema(&c).unwrap(), esquema);
}

#[test]
fn una_base_nueva_queda_en_3_sin_copia_previa() {
    let dir = Carpeta::nueva();
    let c = abrir(&dir.fichero("t.db"));
    let informe = preparar(&c).unwrap();
    assert_eq!((informe.version_inicial, informe.version_final), (0, 3));
    assert!(informe.copia_previa.is_none());
    assert!(informe.cierre.is_none());
    assert!(carpetas_previas(&dir).is_empty());
    for tabla in capas::TABLAS {
        assert!(existe_tabla(&c, tabla).unwrap(), "falta {tabla}");
    }
    assert!(columnas(&c, "memories").iter().any(|n| n == "capa"));
}

#[test]
fn una_base_del_esquema_1_con_datos_hace_una_sola_copia_y_llega_a_3() {
    let dir = Carpeta::nueva();
    let c = abrir(&dir.fichero("t.db"));
    preparar_hasta(&c, &PERFIL_POR_DEFECTO, 1, true).unwrap();
    poblar(&c);
    let informe = preparar(&c).unwrap();
    assert_eq!((informe.version_inicial, informe.version_final), (1, 3));
    assert_eq!(informe.migraciones.len(), 2);
    assert!(informe.copia_previa.is_some());
    // Una copia, en la carpeta de siempre de la migración 2, y ninguna segunda para la 3.
    assert_eq!(carpetas_previas(&dir), ["pre-5.0.0"]);
    assert!(
        informe.cierre.is_some(),
        "el cierre de la 2 sigue haciéndose"
    );
}

#[test]
fn migrar_solo_hasta_el_2_no_crea_nada_de_las_capas() {
    let dir = Carpeta::nueva();
    let c = abrir(&dir.fichero("t.db"));
    preparar_hasta(&c, &PERFIL_POR_DEFECTO, 2, true).unwrap();
    assert_eq!(leer_version(&c).unwrap(), 2);
    for tabla in capas::TABLAS {
        assert!(
            !existe_tabla(&c, tabla).unwrap(),
            "{tabla} no debe existir aún"
        );
    }
    assert!(!columnas(&c, "memories").iter().any(|n| n == "capa"));
}

#[test]
fn un_esquema_4_es_futuro_y_no_se_toca() {
    let dir = Carpeta::nueva();
    let c = abrir(&dir.fichero("t.db"));
    preparar(&c).unwrap();
    c.ejecutar("PRAGMA user_version = 4").unwrap();
    let antes = huella_esquema(&c).unwrap();
    assert_eq!(
        preparar(&c),
        Err(ErrorAlmacen::EsquemaFuturo {
            version: 4,
            maxima: 3
        })
    );
    assert_eq!(huella_esquema(&c).unwrap(), antes);
    assert_eq!(leer_version(&c).unwrap(), 4);
}

#[test]
fn las_tablas_nuevas_estan_en_la_huella_y_el_esquema_impone_sus_claves() {
    for tabla in capas::TABLAS {
        assert!(
            TABLAS_DE_DATOS.contains(&tabla),
            "{tabla} falta en TABLAS_DE_DATOS"
        );
    }
    assert_eq!(TABLAS_DE_DATOS.len(), 15);

    let dir = Carpeta::nueva();
    let c = abrir(&dir.fichero("t.db"));
    preparar(&c).unwrap();
    // Una propuesta viva por sesión MCP: el segundo alta de la misma sesión viola el índice único.
    let propuesta = "INSERT INTO preferencias_propuestas (token, sesion_mcp, revision_base, plan, resumen, creada_en) VALUES (?1, ?2, 0, '[]', 'r', 1)";
    c.preparar(propuesta)
        .unwrap()
        .ejecutar(&[&"t1", &"sesion"])
        .unwrap();
    let e = c
        .preparar(propuesta)
        .unwrap()
        .ejecutar(&[&"t2", &"sesion"])
        .unwrap_err();
    assert_eq!(e.clase(), ClaseSqlite::Restriccion(TipoRestriccion::Unica));
    c.preparar(propuesta)
        .unwrap()
        .ejecutar(&[&"t3", &"otra"])
        .unwrap();
    // La clave de las marcas es (sesion, agente, marca).
    let marca = "INSERT INTO marcas_de_hook (sesion, agente, marca, valor, creada_en) VALUES ('s', ?1, 'm', 'v', 1)";
    c.preparar(marca)
        .unwrap()
        .ejecutar(&[&"principal"])
        .unwrap();
    c.preparar(marca).unwrap().ejecutar(&[&"peon"]).unwrap();
    assert!(c.preparar(marca).unwrap().ejecutar(&[&"peon"]).is_err());
}

/// Una base todavía en esquema 2 abierta en SOLO LECTURA (recién actualizada, antes de que el demonio
/// o una apertura de escritura la migren) se lee sin error: todas las preferencias están en la base,
/// el registro de capas está vacío, no hay historial ni marcas. Causa raíz que fija: las lecturas
/// pedían columnas y tablas que solo crea la migración 3.
#[test]
fn una_base_sin_migrar_se_lee_en_solo_lectura_como_sin_capas() {
    use crate::almacen::capas::{capas_que_delata, listar_capas, NombreDeCapa};
    use crate::almacen::marcas::{leer, listar, Agente, ContextoDeMarcas};
    use crate::almacen::preferencias::{
        leer_conjunto, leer_revision, listar_revisiones, revision_vigente, Revision,
    };
    use crate::almacen::{Almacen, ModoAlmacen, Opciones};

    let dir = Carpeta::nueva();
    let ruta = dir.fichero("t.db");
    {
        let c = abrir(&ruta);
        preparar_hasta(&c, &PERFIL_POR_DEFECTO, 2, true).unwrap();
        poblar(&c);
        assert_eq!(leer_version(&c).unwrap(), 2);
        assert!(!tiene_esquema_de_capas(&c).unwrap());
    }
    let mut o = Opciones::nuevas(&ruta);
    o.modo = ModoAlmacen::SoloLectura;
    let (mut a, _) = Almacen::abrir(o).unwrap();
    let contexto = ContextoDeMarcas::nuevo("s", Agente::Principal).unwrap();
    a.leer(|l| {
        let conjunto = leer_conjunto(l)?;
        assert_eq!(conjunto.revision, Revision::CERO);
        assert!(conjunto.capas.is_empty());
        assert_eq!(
            conjunto.entradas.len(),
            3,
            "las tres preferencias, todas en la base"
        );
        assert!(conjunto
            .entradas
            .iter()
            .all(|e| e.capa.is_none() && e.orden.is_none()));
        assert!(listar_capas(l)?.is_empty());
        assert!(capas_que_delata(l, "a/b.rs")?.is_empty());
        assert!(crate::almacen::capas::leer_capa(l, &NombreDeCapa::nuevo("rust")?)?.is_none());
        assert_eq!(revision_vigente(l)?, Revision::CERO);
        assert!(listar_revisiones(l, 10)?.is_empty());
        assert!(leer_revision(l, Revision::CERO)?.is_none());
        assert!(leer(l, &contexto, "m")?.is_none());
        assert!(listar(l, &contexto)?.is_empty());
        Ok(())
    })
    .unwrap();
}
