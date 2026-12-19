//! Prueba DIFERENCIAL de `engram instalar --detectar` contra `bin/detect-ide.js` de Node: casos de
//! `tests/datos/gen_consola.mjs` (una por señal de la cascada, con y sin `--json`). El PATH del
//! script de Node va sin `curl`, así que su sonda de MCP da `not detected`, igual que Rust.

use super::diagnostico::ejecutar_con as diagnosticar_con;
use super::opciones::GRAMATICA;
use crate::argumentos::Lectura;

/// Lectura de argumentos y diagnóstico como en producción: `Err` es el código de salida de la
/// lectura (uso erróneo).
fn ejecutar_con(args: &[String], entorno: &Entorno, out: &mut Vec<u8>, err: &mut Vec<u8>) -> i32 {
    match GRAMATICA.analizar(args) {
        Lectura::Leidos(l) => diagnosticar_con(&l, entorno, out, err),
        Lectura::Uso { gramatica, motivo } => gramatica.rechazar(err, &motivo),
        Lectura::Ayuda(t) => {
            out.extend_from_slice(t.as_bytes());
            0
        }
    }
}
use super::entorno::{Entorno, Reloj};
use crate::almacen::consola::banco::{igual, Banco};
use crate::almacen::pruebas_comunes::Carpeta;
use crate::tuberia::Plataforma;

/// Escribe los ficheros del caso: `cwd/...` en el directorio de trabajo y `hogar/...` en el personal.
fn escribir(cwd: &std::path::Path, hogar: &std::path::Path, archivos: &[(String, String, i64)]) {
    for (ruta, contenido, _) in archivos {
        let destino = match (ruta.strip_prefix("cwd/"), ruta.strip_prefix("hogar/")) {
            (Some(r), _) => cwd.join(r),
            (_, Some(r)) => hogar.join(r),
            _ => panic!("los casos de detectar solo usan cwd/ y hogar/: {ruta}"),
        };
        std::fs::create_dir_all(destino.parent().unwrap()).unwrap();
        std::fs::write(destino, contenido).unwrap();
    }
}

#[test]
fn detectar_da_lo_mismo_que_detect_ide() {
    let banco = Banco::cargar();
    for c in banco.casos("detectar") {
        let dir = Carpeta::nueva();
        let (cwd, hogar) = (dir.fichero("cwd"), dir.fichero("hogar"));
        std::fs::create_dir_all(&cwd).unwrap();
        std::fs::create_dir_all(&hogar).unwrap();
        escribir(&cwd, &hogar, &c.archivos);
        let entorno = Entorno {
            plataforma: Plataforma::actual(),
            home: hogar.display().to_string(),
            cwd: cwd.display().to_string(),
            cwd_origen: cwd.display().to_string(),
            raiz: dir.fichero("raiz").display().to_string(),
            variables: c.env.iter().filter(|(k, _)| k != "PATH").cloned().collect(),
            reloj: Reloj::Sistema,
            ejecutor_claude: Box::new(|_| None),
            sonda_gpu: Box::new(crate::inferencia::dispositivo::Sondeo::default),
            nombre_corto: Box::new(|_| None),
            editores: crate::instalador::extension_editor::MundoEditores::de_prueba(),
            path_usuario: crate::instalador::orden_en_path::MundoPath::de_prueba(),
            exe_actual: String::new(),
            version: "0".into(),
        };
        let mut args = vec!["--detectar".to_owned()];
        args.extend(c.args.iter().cloned());
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let codigo = ejecutar_con(&args, &entorno, &mut out, &mut err);
        assert_eq!(codigo, c.codigo, "{}", c.nombre);
        // El único texto que cambia es el nombre de la orden que se recomienda cablear.
        let esperado = crate::herramientas::diferencial::textos::a_texto_de_rust(&c.stdout);
        igual(&c.nombre, &String::from_utf8(out).unwrap(), &esperado);
    }
}

#[test]
fn detectar_rechaza_argumentos_desconocidos() {
    let dir = Carpeta::nueva();
    let entorno = Entorno {
        plataforma: Plataforma::actual(),
        home: dir.fichero("h").display().to_string(),
        cwd: dir.fichero("c").display().to_string(),
        cwd_origen: dir.fichero("c").display().to_string(),
        raiz: String::new(),
        variables: Default::default(),
        reloj: Reloj::Sistema,
        ejecutor_claude: Box::new(|_| None),
        sonda_gpu: Box::new(crate::inferencia::dispositivo::Sondeo::default),
        nombre_corto: Box::new(|_| None),
        editores: crate::instalador::extension_editor::MundoEditores::de_prueba(),
        path_usuario: crate::instalador::orden_en_path::MundoPath::de_prueba(),
        exe_actual: String::new(),
        version: "0".into(),
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let args = ["--detectar".to_owned(), "--rara".to_owned()];
    assert_eq!(ejecutar_con(&args, &entorno, &mut out, &mut err), 2);
    assert!(out.is_empty());
}
