//! Pruebas de la carga del controlador y de su envoltorio (§10 de la especificación).
//!
//! Sin GPU (siempre, también en la integración continua de los tres sistemas): la carga falla
//! limpia con una biblioteca inexistente, todos los tipos se pueden mover y compartir entre
//! hilos, la clasificación de errores pegajosos y la comprobación de argumentos contra la firma.
//!
//! Con GPU, solo con `ENGRAM_PRUEBAS_GPU=1`: sin la variable se omiten con aviso; con ella y sin
//! una NVIDIA apta FALLAN diciendo qué falta (saltarse en silencio dejaría sin verificar lo
//! prometido). Comparten un turno: las medidas de memoria de vídeo no admiten que otra prueba
//! reserve a la vez, y así el contexto primario se reinicia de verdad entre ciclos. La gráfica
//! puede estar compartida con otros programas: las medidas de memoria llevan holgura.

use super::controlador::{self, comprobar_firma, es_pegajoso, ERRORES_PEGAJOSOS};
use super::ptx::{self, Firma, ModuloPtx, TipoParam};
use super::{
    carga, fallos_al_liberar, sondear, Arg, AtributoFuncion, Bufer, Contexto, Elemento, Funcion,
    Modulo,
};
use crate::error::{ErrorCuda, ErrorGpu};
use crate::inferencia::cuantizacion::{f32_a_f16, BYTES_BLOQUE, VALORES_BLOQUE};
use crate::inferencia::dispositivo::{
    elegir, Eleccion, Fuente, Pedido, Plataforma, Preferencia, Variante, CONTROLADOR_MINIMO,
};
use crate::inferencia::matriz::MatQ8;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

const NUCLEO: &str = ptx::Epilogo::Sesgo.nombre();
const MB: usize = 1 << 20;
/// Elementos `f32` de la reserva grande de las pruebas de memoria (256 MB): una fuga se vería
/// muy por encima de lo que mueven los demás programas de la gráfica.
const RESERVA: usize = 64 * MB;
/// Lo que la memoria libre puede moverse por otros programas durante una medida.
const HOLGURA: usize = 64 * MB;

// ---- Sin GPU ----

#[test]
fn la_carga_falla_limpia_con_una_biblioteca_inexistente() {
    let nombre = "engram-biblioteca-que-no-existe";
    match carga::abrir(nombre) {
        Err(ErrorGpu::SinControlador { detalle }) => {
            assert!(detalle.contains(nombre), "{detalle}");
        }
        Err(otro) => panic!("se esperaba SinControlador, salió {otro:?}"),
        Ok(_) => panic!("abrió una biblioteca que no existe"),
    }
    // Un nombre con un carácter nulo no llega al sistema (lo truncaría).
    assert!(matches!(
        carga::abrir("nvcuda\0.dll"),
        Err(ErrorGpu::SinControlador { .. })
    ));
}

#[test]
fn los_tipos_del_envoltorio_se_mueven_y_comparten_entre_hilos() {
    fn mover_y_compartir<T: Send + Sync>() {}
    mover_y_compartir::<Contexto>();
    mover_y_compartir::<Modulo>();
    mover_y_compartir::<Funcion>();
    mover_y_compartir::<Bufer<f32>>();
    mover_y_compartir::<Bufer<i8>>();
}

#[test]
fn errores_pegajosos_por_codigo() {
    for (nombre, codigo) in ERRORES_PEGAJOSOS {
        assert!(es_pegajoso(codigo), "{nombre}");
    }
    // Los que solo afectan a una operación: valor inválido, sin memoria, sin inicializar, sin
    // dispositivo, imagen o contexto inválidos, PTX inválido o de otra versión, manejador
    // inválido, no encontrado, sin recursos para lanzar, primario ya activo.
    for codigo in [1, 2, 3, 100, 101, 200, 201, 218, 222, 400, 500, 701, 708] {
        assert!(!es_pegajoso(codigo), "{codigo}");
    }
    let cuda = |pegajoso| ErrorCuda {
        llamada: "cuLaunchKernel",
        codigo: 700,
        nombre: "CUDA_ERROR_ILLEGAL_ADDRESS".to_string(),
        descripcion: String::new(),
        pegajoso,
    };
    assert!(ErrorGpu::Cuda(cuda(true)).pegajoso());
    assert!(ErrorGpu::PtxRechazado {
        error: cuda(true),
        registro: String::new()
    }
    .pegajoso());
    assert!(!ErrorGpu::Cuda(cuda(false)).pegajoso());
    assert!(!ErrorGpu::Uso {
        detalle: String::new()
    }
    .pegajoso());
    assert!(ErrorGpu::Cuda(cuda(true))
        .to_string()
        .contains("inservible"));
}

#[test]
fn los_argumentos_se_comprueban_contra_la_firma_antes_de_lanzar() {
    let firma = ptx::modulo(Variante::Tensores).unwrap().firmas.remove(0);
    let ctx = std::ptr::null_mut();
    let detalle = |r: Result<(), ErrorGpu>| match r {
        Err(ErrorGpu::Uso { detalle }) => detalle,
        otro => panic!("se esperaba un error de uso, salió {otro:?}"),
    };

    let d = detalle(comprobar_firma(&firma, ctx, &[Arg::u32(1); 3]));
    assert!(
        d.contains("9 argumentos") && d.contains("se le pasan 3"),
        "{d}"
    );
    // Un entero donde la firma pide un búfer (el primero, las activaciones).
    let d = detalle(comprobar_firma(&firma, ctx, &[Arg::u32(0); 9]));
    assert!(
        d.contains("argumento 0 (`act`)") && d.contains("debe ser un búfer"),
        "{d}"
    );

    let enteros = Firma {
        nombre: "k".to_string(),
        parametros: vec![
            ("m".to_string(), TipoParam::U32),
            ("n".to_string(), TipoParam::U32),
        ],
    };
    assert!(comprobar_firma(&enteros, ctx, &[Arg::u32(1), Arg::u32(2)]).is_ok());
}

// ---- Con GPU (`ENGRAM_PRUEBAS_GPU=1`) ----

/// Gráfica elegida para las pruebas, con el turno tomado mientras viva (también la usan las
/// pruebas de la vía GPU del reranker).
pub(crate) struct Gpu {
    _turno: MutexGuard<'static, ()>,
    pub(crate) indice: i32,
    pub(crate) variante: Variante,
}

/// El turno de las pruebas con GPU, también para las que no la necesitan pero tocan estado del
/// proceso que las demás leen (el marcador de avería).
pub(crate) fn turno() -> MutexGuard<'static, ()> {
    static TURNO: Mutex<()> = Mutex::new(());
    TURNO.lock().unwrap_or_else(PoisonError::into_inner)
}

/// La gráfica que elegiría el motor si se pidiera, o `None` (prueba omitida con aviso) sin la
/// variable. Con la variable y sin gráfica apta, falla con el motivo.
pub(crate) fn gpu(prueba: &str) -> Option<Gpu> {
    if std::env::var("ENGRAM_PRUEBAS_GPU").as_deref() != Ok("1") {
        eprintln!("AVISO: prueba con GPU `{prueba}` OMITIDA: se activa con ENGRAM_PRUEBAS_GPU=1");
        return None;
    }
    let turno = turno();
    let pedida = Preferencia {
        pedido: Pedido::Nvidia,
        fuente: Fuente::EngramGpu,
        avisos: Vec::new(),
    };
    let sondeo = sondear();
    match elegir(&pedida, Plataforma::actual(), &sondeo, false) {
        Eleccion::Gpu { indice, variante } => Some(Gpu {
            _turno: turno,
            indice,
            variante,
        }),
        Eleccion::Procesador { motivo } => panic!(
            "ENGRAM_PRUEBAS_GPU=1 pero no hay una NVIDIA apta: {motivo} (sondeo: {sondeo:?})"
        ),
    }
}

pub(super) fn modulo_ptx(g: &Gpu) -> ModuloPtx {
    ptx::modulo(g.variante).expect("la variante elegida tiene núcleos emitidos")
}

pub(super) fn subido<T: Elemento>(ctx: &Arc<Contexto>, datos: &[T]) -> Bufer<T> {
    Bufer::desde_datos(ctx, datos).unwrap()
}

fn mb(bytes: usize) -> usize {
    bytes / MB
}

#[test]
fn gpu_el_sondeo_real_rellena_el_sondeo() {
    let Some(g) = gpu("sondeo") else { return };
    let s = sondear();
    println!("{s:?}");
    assert_eq!(s.error, None);
    assert!(s.version_controlador.unwrap() >= CONTROLADOR_MINIMO);
    let d = s
        .dispositivos
        .iter()
        .find(|d| d.indice == g.indice)
        .unwrap();
    assert!(!d.nombre.is_empty());
    assert!(d.multiprocesadores > 0 && d.memoria_total > 0);
    assert!(d.capacidad >= (6, 1) && !d.integrada);
}

#[test]
fn gpu_el_controlador_da_los_nombres_de_los_errores_pegajosos() {
    let Some(_g) = gpu("nombres de errores") else {
        return;
    };
    let api = controlador::api().unwrap();
    for (nombre, codigo) in ERRORES_PEGAJOSOS {
        let e = controlador::error_cuda(api, codigo, "prueba");
        assert_eq!(e.nombre, nombre, "código {codigo}");
        assert!(e.pegajoso && !e.descripcion.is_empty(), "{e}");
    }
    let e = controlador::error_cuda(api, 2, "prueba");
    assert_eq!(
        (e.nombre.as_str(), e.pegajoso),
        ("CUDA_ERROR_OUT_OF_MEMORY", false)
    );
    // Un código que el controlador no sabe nombrar: pegajoso por prudencia.
    let e = controlador::error_cuda(api, 123_456, "prueba");
    assert!(e.pegajoso && e.nombre == "CUresult 123456", "{e}");
}

/// Prueba 1 de §10.2: abrir, cargar el módulo, reservar, subir y bajar; registros y derrame.
#[test]
fn gpu_abrir_cargar_reservar_subir_y_bajar() {
    let Some(g) = gpu("abrir, cargar, reservar, subir y bajar") else {
        return;
    };
    let ctx = Contexto::abrir(g.indice).unwrap();
    let (libre, total) = ctx.memoria().unwrap();
    assert!(libre <= total && total > 0);

    let modulo = Modulo::cargar(&ctx, &modulo_ptx(&g)).unwrap();
    let f = modulo.funcion(NUCLEO).unwrap();
    let registros = f.atributo(AtributoFuncion::Registros).unwrap();
    let derrame = f.atributo(AtributoFuncion::MemoriaLocal).unwrap();
    println!("{NUCLEO}: {registros} registros por hilo, {derrame} B de memoria local por hilo");
    // 128 o menos es lo que da 2 bloques por multiprocesador (`.minnctapersm 2`).
    assert!((1..=128).contains(&registros), "{registros} registros");
    assert_eq!(derrame, 0, "el núcleo derrama registros a memoria local");
    // Ningún núcleo del módulo derrama (un derrame es memoria local lenta en cada hilo).
    for firma in &modulo_ptx(&g).firmas {
        let f = modulo.funcion(&firma.nombre).unwrap();
        let registros = f.atributo(AtributoFuncion::Registros).unwrap();
        let derrame = f.atributo(AtributoFuncion::MemoriaLocal).unwrap();
        println!(
            "{}: {registros} registros por hilo, {derrame} B de memoria local",
            firma.nombre
        );
        assert_eq!(derrame, 0, "{} derrama registros", firma.nombre);
    }
    f.permitir_compartida_dinamica(32 * 1024).unwrap();
    assert_eq!(
        f.atributo(AtributoFuncion::CompartidaDinamicaMaxima)
            .unwrap(),
        32 * 1024
    );
    assert!(matches!(
        modulo.funcion("no_existe"),
        Err(ErrorGpu::Uso { .. })
    ));

    // Puesta a cero al reservar y copias exactas bit a bit (NaN, -0, subnormales e infinitos
    // incluidos: el patrón recorre bits arbitrarios).
    let n = 4099;
    let mut b = Bufer::<f32>::reservar(&ctx, n).unwrap();
    let mut leido = vec![1.0f32; n];
    b.bajar(0, &mut leido).unwrap();
    assert!(leido.iter().all(|v| v.to_bits() == 0));
    let datos: Vec<f32> = (0..n as u32)
        .map(|i| f32::from_bits(i.wrapping_mul(2_654_435_761)))
        .collect();
    b.subir(0, &datos).unwrap();
    b.bajar(0, &mut leido).unwrap();
    assert!(leido
        .iter()
        .zip(&datos)
        .all(|(a, b)| a.to_bits() == b.to_bits()));
    // Tramo con desplazamiento: solo cambia lo que se sube.
    b.subir(100, &[7.5; 3]).unwrap();
    let mut tramo = [0f32; 5];
    b.bajar(99, &mut tramo).unwrap();
    let esperado = [datos[99], 7.5, 7.5, 7.5, datos[103]];
    assert!(tramo
        .iter()
        .zip(&esperado)
        .all(|(a, b)| a.to_bits() == b.to_bits()));
    // Fuera de límites: error tipado, sin llegar al controlador.
    assert!(matches!(
        b.subir(n - 1, &[0.0; 2]),
        Err(ErrorGpu::Uso { .. })
    ));
    assert!(matches!(
        b.bajar(usize::MAX, &mut [0.0; 1]),
        Err(ErrorGpu::Uso { .. })
    ));

    let todos: Vec<i8> = (0..=255u8).map(|v| v as i8).collect();
    let c = subido(&ctx, &todos);
    let mut l = vec![0i8; 256];
    c.bajar(0, &mut l).unwrap();
    assert_eq!(l, todos);

    // Longitud 0: reserva válida, ninguna copia no vacía.
    let mut vacio = Bufer::<f32>::reservar(&ctx, 0).unwrap();
    vacio.subir(0, &[]).unwrap();
    assert!(matches!(vacio.subir(0, &[1.0]), Err(ErrorGpu::Uso { .. })));
    // Tamaños imposibles: desborde (uso) y reserva que no cabe (error del controlador, que no
    // deja el proceso inservible).
    assert!(matches!(
        Bufer::<f32>::reservar(&ctx, usize::MAX),
        Err(ErrorGpu::Uso { .. })
    ));
    match Bufer::<f32>::reservar(&ctx, 1 << 50) {
        Err(ErrorGpu::Cuda(e)) => assert!(!e.pegajoso && e.llamada == "cuMemAlloc_v2", "{e}"),
        Err(otro) => panic!("se esperaba un error del controlador, salió {otro:?}"),
        Ok(_) => panic!("reservó 4 PB"),
    }
    ctx.sincronizar().unwrap();
}

#[test]
fn gpu_un_ptx_invalido_se_rechaza_con_el_registro_del_compilador() {
    let Some(g) = gpu("PTX inválido") else {
        return;
    };
    let ctx = Contexto::abrir(g.indice).unwrap();
    let malo = ModuloPtx {
        texto: ".version 7.0\n.target sm_80\n.address_size 64\n.visible .entry k()\n{\n\testo no es ptx;\n}\n"
            .to_string(),
        firmas: Vec::new(),
    };
    match Modulo::cargar(&ctx, &malo) {
        Err(ErrorGpu::PtxRechazado { error, registro }) => {
            println!("{error}\n{registro}");
            assert!(!error.pegajoso, "{error}");
            assert!(!registro.is_empty());
        }
        Err(otro) => panic!("se esperaba PtxRechazado, salió {otro:?}"),
        Ok(_) => panic!("el controlador aceptó un PTX inválido"),
    }
    // El contexto sigue sirviendo tras un fallo no pegajoso.
    let mut b = Bufer::<f32>::reservar(&ctx, 4).unwrap();
    b.subir(0, &[1.0; 4]).unwrap();
    ctx.sincronizar().unwrap();
}

/// Siguiente número de un LCG (constantes de Numerical Recipes): datos reproducibles.
pub(super) fn siguiente(estado: &mut u32) -> u32 {
    *estado = estado.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    *estado
}

/// Real al azar en `(-escala, escala)`, con los dos signos.
pub(super) fn real(estado: &mut u32, escala: f32) -> f32 {
    let a = siguiente(estado);
    let v = (a >> 8) as f32 / (1u32 << 24) as f32 * escala;
    if a & 1 == 1 {
        -v
    } else {
        v
    }
}

/// Matriz Q8_0 determinista de `filas` x `cols` en el formato del GGUF (bloques de 34 bytes), con
/// enteros en todo el rango de i8 (-128 incluido) y escalas distintas por bloque.
pub(super) fn matriz(filas: usize, cols: usize, semilla: usize) -> MatQ8 {
    let mut w = vec![0u8; filas * cols / VALORES_BLOQUE * BYTES_BLOQUE];
    for (i, b) in w.as_chunks_mut::<BYTES_BLOQUE>().0.iter_mut().enumerate() {
        let escala = 0.002 + ((i * 7 + semilla) % 11) as f32 * 0.0013;
        b[..2].copy_from_slice(&f32_a_f16(escala).to_le_bytes());
        for (j, q) in b[2..].iter_mut().enumerate() {
            *q = ((i * 29 + j * 13 + semilla * 5) % 256) as u8;
        }
    }
    MatQ8::nueva(Arc::new(w), 0, filas, cols).unwrap()
}

#[test]
fn gpu_ciclos_de_abrir_reservar_liberar_y_cerrar_sin_que_crezca_la_memoria() {
    let Some(g) = gpu("ciclos de memoria") else {
        return;
    };
    const CICLOS: usize = 20;
    let ptx = modulo_ptx(&g);
    let fallos = fallos_al_liberar();
    let mut libre_al_abrir = Vec::with_capacity(CICLOS);
    for ciclo in 0..CICLOS {
        let ctx = Contexto::abrir(g.indice).unwrap();
        let (libre_inicio, _) = ctx.memoria().unwrap();
        {
            let modulo = Modulo::cargar(&ctx, &ptx).unwrap();
            let _f = modulo.funcion(NUCLEO).unwrap();
            let mut b = Bufer::<f32>::reservar(&ctx, RESERVA).unwrap();
            b.subir(RESERVA - 4, &[1.0; 4]).unwrap();
            let (libre_lleno, _) = ctx.memoria().unwrap();
            // La medida ve la reserva de 256 MB (si no, la prueba no probaría nada).
            assert!(
                libre_lleno + 3 * RESERVA <= libre_inicio,
                "ciclo {ciclo}: la reserva no se ve ({} MB libres antes, {} MB después)",
                mb(libre_inicio),
                mb(libre_lleno)
            );
        }
        let (libre_fin, _) = ctx.memoria().unwrap();
        assert!(
            libre_fin + HOLGURA >= libre_inicio,
            "ciclo {ciclo}: {} MB libres al abrir y {} MB tras liberar",
            mb(libre_inicio),
            mb(libre_fin)
        );
        libre_al_abrir.push(libre_inicio);
    }
    println!(
        "memoria libre al abrir cada ciclo (MB): {:?}",
        libre_al_abrir.iter().map(|&b| mb(b)).collect::<Vec<_>>()
    );
    assert!(
        libre_al_abrir[CICLOS - 1] + HOLGURA >= libre_al_abrir[0],
        "la memoria libre baja de ciclo en ciclo"
    );
    assert_eq!(fallos_al_liberar(), fallos);
}

#[test]
fn gpu_los_recursos_se_usan_y_se_sueltan_desde_otro_hilo() {
    let Some(g) = gpu("soltar desde otro hilo") else {
        return;
    };
    let fallos = fallos_al_liberar();
    let ctx = Contexto::abrir(g.indice).unwrap();
    let (libre_inicio, _) = ctx.memoria().unwrap();
    let modulo = Modulo::cargar(&ctx, &modulo_ptx(&g)).unwrap();
    let f = modulo.funcion(NUCLEO).unwrap();
    let mut b = Bufer::<f32>::reservar(&ctx, RESERVA).unwrap();
    b.subir(0, &[1.5, -2.0]).unwrap();
    let (libre_lleno, _) = ctx.memoria().unwrap();
    assert!(libre_lleno + 3 * RESERVA <= libre_inicio);

    // Se usan desde otro hilo y vuelven.
    let (b, f) = std::thread::spawn(move || {
        let mut v = [0f32; 2];
        b.bajar(0, &mut v).unwrap();
        assert_eq!(v, [1.5, -2.0]);
        assert_eq!(f.atributo(AtributoFuncion::MemoriaLocal).unwrap(), 0);
        (b, f)
    })
    .join()
    .unwrap();
    // Y se sueltan en un hilo recién creado que nunca ha tocado la GPU, así que no tiene
    // contexto actual: el caso en que el prototipo liberaba sin contexto y perdía la memoria.
    let otro = Arc::clone(&ctx);
    std::thread::spawn(move || {
        drop(b);
        drop(f);
        drop(modulo);
        drop(otro);
    })
    .join()
    .unwrap();
    let (libre_fin, _) = ctx.memoria().unwrap();
    assert!(
        libre_fin + HOLGURA >= libre_inicio,
        "{} MB libres al empezar y {} MB tras soltar en otro hilo",
        mb(libre_inicio),
        mb(libre_fin)
    );
    // La última referencia al contexto también se suelta en otro hilo.
    std::thread::spawn(move || drop(ctx)).join().unwrap();
    assert_eq!(fallos_al_liberar(), fallos);
}
