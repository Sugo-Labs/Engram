//! Calcula el mapa del corpus sobre UN fichero `memories.db` sin demonio y mide cuánto tarda.
//! Herramienta interna para ajustar el aspecto del mapa con datos de verdad (extensión 5.1.0).
//!
//! Uso: `mapa_de_un_fichero [--tibio] <base.db> <carpeta de salida> [carpeta de trabajo...]`
//!
//! - Pide el mapa EN FRÍO (la copia no trae posiciones guardadas), después 20 veces SIN cambios
//!   (debe reutilizar lo guardado) y por último los pares por entidad con la revisión vigente.
//! - Escribe en la carpeta de salida `grafo.json`, `entidad.json` y `datos.js` (este deja los dos
//!   en `self.DATOS_MAPA`, para cargarlo desde `file://` con `<script src>`, donde `fetch` no vale).
//! - `--tibio`: además, quita de lo guardado la posición de los tres nodos de id más alto y vuelve
//!   a pedir el mapa: la puerta los ve como nuevos y recoloca EN TIBIO. Mide el tiempo y cuánto se
//!   mueven los demás respecto a la diagonal de la caja.
//!
//! SEGURIDAD: la base se abre con permiso de escritura (el mapa guarda sus posiciones en ella),
//! así que se usa SIEMPRE sobre una copia. Por eso SE NIEGA si junto al fichero existe
//! `<fichero>.engram-lock`, la marca de una base con demonio vivo. Solo imprime agregados: nunca
//! disparadores ni contenido de memorias (aunque `grafo.json` los lleve, vive fuera del repo).

use engram_motor::almacen::grafo::{
    guardar_posiciones, leer_posiciones, Posicion, PosicionesGuardadas,
};
use engram_motor::almacen::{Almacen, Opciones};
use engram_motor::config::Config;
use engram_motor::json::{self, Valor};
use engram_motor::mapa::{obtener_mapa, pares_entidad};
use engram_motor::rutas::Rutas;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Mutex;
use std::time::Instant;

/// Peticiones repetidas sin cambios.
const REPETICIONES: usize = 20;

fn main() -> ExitCode {
    match ejecutar() {
        Ok(()) => ExitCode::SUCCESS,
        Err(m) => {
            eprintln!("error: {m}");
            ExitCode::from(1)
        }
    }
}

/// Milisegundos desde `t`, con decimales.
fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

/// Percentil `p` (0..1) de `v` por posición ordenada; `v` no puede estar vacío.
fn percentil(v: &mut [f64], p: f64) -> f64 {
    v.sort_by(f64::total_cmp);
    v[((v.len() as f64 * p) as usize).min(v.len() - 1)]
}

fn ejecutar() -> Result<(), String> {
    let mut tibio = false;
    let mut posicionales: Vec<String> = Vec::new();
    for a in std::env::args().skip(1) {
        if a == "--tibio" {
            tibio = true;
        } else {
            posicionales.push(a);
        }
    }
    if posicionales.len() < 2 {
        return Err("uso: mapa_de_un_fichero [--tibio] <base.db> <carpeta de salida> [carpeta de trabajo...]".into());
    }
    let ruta = PathBuf::from(&posicionales[0]);
    let salida = PathBuf::from(&posicionales[1]);
    let carpetas: Vec<String> = posicionales[2..].to_vec();

    // Una base con demonio tiene su cerrojo al lado: abrirla para escribir la dañaría.
    let cerrojo = Rutas::cerrojo_de_base(&ruta);
    if cerrojo.exists() {
        return Err(format!(
            "existe {}: la base tiene demonio; trabaja sobre una copia",
            cerrojo.display()
        ));
    }
    if !ruta.is_file() {
        return Err(format!("no existe el fichero {}", ruta.display()));
    }
    std::fs::create_dir_all(&salida).map_err(|e| format!("carpeta de salida: {e}"))?;

    let config = Config::desde_proceso();
    let (almacen, _) = Almacen::abrir(Opciones::nuevas(&ruta).segun_config(&config))
        .map_err(|e| format!("abrir la base: {e}"))?;
    let base = Mutex::new(almacen);

    // Frío.
    let t = Instant::now();
    let mapa = obtener_mapa(&base, &config, &carpetas).map_err(|e| format!("mapa en frío: {e}"))?;
    let frio = ms(t);
    let bytes_mapa = json::escribir(&mapa).map_err(|e| e.to_string())?.len();

    // Sin cambios: debe reutilizar lo guardado.
    let mut reps = Vec::with_capacity(REPETICIONES);
    for _ in 0..REPETICIONES {
        let t = Instant::now();
        obtener_mapa(&base, &config, &carpetas).map_err(|e| format!("mapa repetido: {e}"))?;
        reps.push(ms(t));
    }
    let maximo = reps.iter().copied().fold(0.0, f64::max);
    let mediana = percentil(&mut reps, 0.5);

    // Pares por entidad con la revisión vigente.
    let revision = mapa
        .campo("revision")
        .and_then(Valor::como_texto)
        .ok_or("el mapa no trae revision")?
        .to_owned();
    let t = Instant::now();
    let entidad = pares_entidad(&base, &revision).map_err(|e| format!("entidad: {e}"))?;
    let t_entidad = ms(t);
    let bytes_entidad = json::escribir(&entidad).map_err(|e| e.to_string())?.len();

    // Ficheros de salida. `datos.js` deja el envoltorio {grafo, entidad} que el banco entiende.
    let texto_grafo = json::escribir(&mapa).map_err(|e| e.to_string())?;
    let texto_entidad = json::escribir(&entidad).map_err(|e| e.to_string())?;
    let escribir = |nombre: &str, contenido: String| {
        std::fs::write(salida.join(nombre), contenido).map_err(|e| format!("{nombre}: {e}"))
    };
    escribir(
        "datos.js",
        format!("self.DATOS_MAPA = {{\"grafo\": {texto_grafo}, \"entidad\": {texto_entidad}}};\n"),
    )?;
    escribir("grafo.json", texto_grafo)?;
    escribir("entidad.json", texto_entidad)?;

    informar(&mapa, &entidad);
    println!("bytes: mapa {bytes_mapa}, entidad {bytes_entidad}");
    println!(
        "tiempos ms: frio {frio:.1}, sin cambios mediana {mediana:.2} maximo {maximo:.2}, entidad {t_entidad:.1}"
    );

    if tibio {
        medir_tibio(&base, &config, &carpetas, &mapa)?;
    }
    Ok(())
}

/// Imprime los recuentos del mapa (solo cifras y nombres de proyecto).
fn informar(mapa: &Valor, entidad: &Valor) {
    let lista = |v: &Valor, c: &str| {
        v.campo(c)
            .and_then(Valor::como_lista)
            .map_or(0, <[Valor]>::len)
    };
    println!("nodos: {}", lista(mapa, "nodos"));
    if let Some(r) = mapa.campo("relaciones") {
        for clase in ["parecido", "hermanas", "juntas"] {
            println!("pares {clase}: {}", lista(r, clase));
        }
    }
    println!("pares entidad: {}", lista(entidad, "entidad"));
    let proyectos = mapa
        .campo("proyectos")
        .and_then(Valor::como_lista)
        .unwrap_or(&[]);
    println!("proyectos: {}", proyectos.len());
    for p in proyectos {
        println!(
            "  {} | nodos {} | encendido {}",
            p.campo("nombre").and_then(Valor::como_texto).unwrap_or("?"),
            p.campo("n").and_then(Valor::como_numero).unwrap_or(0.0),
            p.campo("encendido")
                .and_then(Valor::como_booleano)
                .unwrap_or(false)
        );
    }
    println!(
        "caja: {:?}",
        mapa.campo("caja")
            .and_then(Valor::como_lista)
            .map(|c| { c.iter().filter_map(Valor::como_numero).collect::<Vec<_>>() })
    );
    println!(
        "recortado: {:?}",
        mapa.campo("recortado").and_then(Valor::como_booleano)
    );
    if let Some(i) = mapa.campo("incidencias") {
        println!("incidencias: {}", json::escribir(i).unwrap_or_default());
    }
}

/// `(id, x, y)` de cada nodo de la respuesta del mapa.
fn posiciones_de(mapa: &Valor) -> Vec<(f64, f64, f64)> {
    mapa.campo("nodos")
        .and_then(Valor::como_lista)
        .unwrap_or(&[])
        .iter()
        .filter_map(|n| {
            let f = n.como_lista()?;
            Some((
                f.first()?.como_numero()?,
                f.get(1)?.como_numero()?,
                f.get(2)?.como_numero()?,
            ))
        })
        .collect()
}

/// Recolocación en tibio: olvida las posiciones de los tres ids más altos, vuelve a pedir el mapa y
/// mide lo que se mueven los demás (respecto a la diagonal de la caja anterior).
fn medir_tibio(
    base: &Mutex<Almacen>,
    config: &Config,
    carpetas: &[String],
    antes: &Valor,
) -> Result<(), String> {
    use engram_motor::herramientas::Base;
    let guardado = base
        .con(|a| a.leer(leer_posiciones))
        .map_err(|e| format!("leer posiciones: {e}"))?;
    let PosicionesGuardadas::Valida {
        huella,
        mut posiciones,
    } = guardado
    else {
        return Err("no hay posiciones guardadas válidas para el modo tibio".into());
    };
    let quitadas: Vec<Posicion> = posiciones.split_off(posiciones.len().saturating_sub(3));
    base.con(|a| a.escribir(|t| guardar_posiciones(t, &huella, &posiciones)))
        .map_err(|e| format!("guardar posiciones: {e}"))?;

    let t = Instant::now();
    let despues =
        obtener_mapa(base, config, carpetas).map_err(|e| format!("mapa en tibio: {e}"))?;
    let t_tibio = ms(t);

    let caja: Vec<f64> = antes
        .campo("caja")
        .and_then(Valor::como_lista)
        .unwrap_or(&[])
        .iter()
        .filter_map(Valor::como_numero)
        .collect();
    let [x0, y0, x1, y1] = caja[..] else {
        return Err("caja inesperada".into());
    };
    let diagonal = ((x1 - x0).powi(2) + (y1 - y0).powi(2)).sqrt();
    let previas = posiciones_de(antes);
    let nuevas = posiciones_de(&despues);
    let mut movimientos: Vec<f64> = Vec::new();
    for (id, x, y) in &nuevas {
        if quitadas
            .iter()
            .any(|q| q.id.a_json().como_numero() == Some(*id))
        {
            continue;
        }
        if let Some((_, px, py)) = previas.iter().find(|(pid, _, _)| pid == id) {
            movimientos.push(((x - px).powi(2) + (y - py).powi(2)).sqrt() / diagonal * 100.0);
        }
    }
    if movimientos.is_empty() {
        return Err("no hay nodos comparables".into());
    }
    let mediana = percentil(&mut movimientos, 0.5);
    let p90 = percentil(&mut movimientos, 0.9);
    println!(
        "tibio: {t_tibio:.1} ms con {} nodos nuevos; el resto se mueve (% de la diagonal) mediana {mediana:.3}, p90 {p90:.3}, max {:.3}, sobre {} nodos",
        quitadas.len(),
        movimientos.iter().copied().fold(0.0, f64::max),
        movimientos.len()
    );
    Ok(())
}
