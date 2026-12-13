//! Cuadrilla de hilos con reparto dinámico por unidades.
//!
//! Por qué una cuadrilla viva durante TODA la pasada y no hilos nuevos por producto: una
//! pasada son decenas de capas × varios productos, y crear y unir hilos en cada uno
//! superaba al cálculo (medido en el prototipo: 687 ms frente a 568 ms con 6 hilos).
//!
//! Por qué reparto DINÁMICO (cada hilo toma la siguiente unidad libre) y no tramos iguales
//! por hilo: en una CPU híbrida (núcleos rápidos y lentos) el tramo del núcleo lento marca
//! el final de cada producto y los rápidos esperan; medido con tramos estáticos, pasar de 6
//! a 14 hilos solo aceleraba 1,5×. Con unidades pequeñas cada hilo trabaja a su ritmo y
//! la espera final es, como mucho, una unidad.
//!
//! Por qué la sincronización es «girar y luego dormir»: entre dos productos seguidos solo
//! pasan unas decenas de microsegundos, menos de lo que cuesta despertar un hilo dormido;
//! los ayudantes giran un instante esperando el siguiente trabajo y, si tarda, duermen en
//! una variable de condición para no quemar CPU (con otros procesos compitiendo, girar sin
//! fin penalizaría a todos).
//!
//! Un trabajo es una función `Fn(unidad)` que PRESTA datos del llamante (activaciones,
//! búferes de salida): por eso hay un único `unsafe` en este módulo, que borra el plazo
//! del préstamo; ver el comentario `SAFETY` de [`Cuadrilla::ejecutar`] para el argumento.

#![expect(
    unsafe_code,
    reason = "frontera de concurrencia: borra el tiempo de vida del cierre repartido al grupo de hilos"
)]

use crate::error::{ErrorInferencia, ErrorModelo};
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Hilos máximos que se eligen por defecto: más allá de esto los hilos lógicos extra no
/// aceleran (la sincronización por operación pesa más que el cálculo) y compiten con el
/// resto del sistema. Un único valor para embebedor y reranker: que sus defectos no
/// diverjan.
const HILOS_POR_DEFECTO_MAXIMOS: usize = 16;

/// Cuánto gira un ayudante (o el llamante, al esperar el final) antes de dormir. Cubre el
/// hueco típico entre dos productos consecutivos de una misma capa sin pagar el despertar
/// del sistema operativo, y es lo bastante corto para no robar CPU a otros procesos.
const ESPERA_GIRANDO: Duration = Duration::from_micros(60);

/// Iteraciones de giro entre dos lecturas del reloj: el reloj cuesta ~20 ns y no hace
/// falta consultarlo en cada vuelta.
const VUELTAS_POR_LECTURA: u32 = 64;

/// Hilos por defecto de una carga: los disponibles, acotados a `1..=16`.
pub fn hilos_por_defecto() -> usize {
    std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .clamp(1, HILOS_POR_DEFECTO_MAXIMOS)
}

/// Ayudantes que el sistema no dejó crear en este proceso (ver [`con_cuadrilla`]).
static AYUDANTES_NO_CREADOS: AtomicU64 = AtomicU64::new(0);

/// Ayudantes de cálculo que el sistema no dejó crear en este proceso (lo enseña `health`).
pub fn ayudantes_no_creados() -> u64 {
    AYUDANTES_NO_CREADOS.load(Ordering::Relaxed)
}

/// Rango de hilos admitido en las opciones de carga (embebedor y reranker).
pub const HILOS_ADMITIDOS: std::ops::RangeInclusive<usize> = 1..=1024;

/// Comprueba que `hilos` esté en [`HILOS_ADMITIDOS`]: la validación de las opciones de carga
/// que comparten el embebedor y el reranker, en un solo sitio para que sus mensajes y su
/// rango no diverjan.
///
/// # Errors
///
/// [`ErrorModelo`] de opción inválida si `hilos` no está en [`HILOS_ADMITIDOS`].
pub fn validar_hilos(hilos: usize) -> Result<(), ErrorModelo> {
    if HILOS_ADMITIDOS.contains(&hilos) {
        Ok(())
    } else {
        Err(ErrorModelo::opcion_invalida(format!(
            "hilos debe estar entre {} y {} (llegó {hilos})",
            HILOS_ADMITIDOS.start(),
            HILOS_ADMITIDOS.end()
        )))
    }
}

/// Trabajo con el plazo del préstamo ya borrado (ver [`Cuadrilla::ejecutar`]).
type TrabajoBorrado = &'static (dyn Fn(usize) + Sync);

/// Trabajo vigente: su época, la función y cuántas unidades tiene.
struct Ranura {
    epoca: u64,
    trabajo: Option<TrabajoBorrado>,
    unidades: usize,
}

/// Estado compartido entre el llamante y los ayudantes.
struct Comun {
    ranura: Mutex<Ranura>,
    /// Despierta a los ayudantes dormidos cuando se publica un trabajo o se cierra.
    nuevo_trabajo: Condvar,
    /// Sube con cada trabajo publicado. Los ayudantes giran sobre ella sin tomar el candado.
    epoca: AtomicU64,
    /// Próxima unidad por reclamar del trabajo vigente.
    siguiente: AtomicUsize,
    /// Ayudantes que han tomado el trabajo vigente y aún no han terminado.
    activos: AtomicUsize,
    /// Candado y condición para que el llamante duerma esperando a los ayudantes activos.
    fin: Mutex<()>,
    fin_cond: Condvar,
    cerrada: AtomicBool,
    /// Algún ayudante entró en pánico dentro de una unidad.
    caido: AtomicBool,
}

/// Toma un candado aunque otro hilo haya entrado en pánico con él: aquí protegen datos
/// que no quedan a medias (un estado de turno, o unidades ya escritas por completo).
fn tomar<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Comun {
    /// Reclama y ejecuta unidades hasta agotarlas. Un pánico dentro de una unidad se anota
    /// y se deja de reclamar en ese hilo: el resultado ya no es válido, pero ningún hilo
    /// se queda esperando a otro que no va a volver.
    fn trabajar(&self, trabajo: TrabajoBorrado, unidades: usize) {
        loop {
            let u = self.siguiente.fetch_add(1, Ordering::Relaxed);
            if u >= unidades {
                return;
            }
            if catch_unwind(AssertUnwindSafe(|| trabajo(u))).is_err() {
                self.caido.store(true, Ordering::Relaxed);
                return;
            }
        }
    }
}

/// Gira hasta que `listo()` sea cierto o pase [`ESPERA_GIRANDO`]; devuelve si lo logró.
fn girar(mut listo: impl FnMut() -> bool) -> bool {
    let inicio = Instant::now();
    loop {
        for _ in 0..VUELTAS_POR_LECTURA {
            if listo() {
                return true;
            }
            std::hint::spin_loop();
        }
        if inicio.elapsed() >= ESPERA_GIRANDO {
            return listo();
        }
    }
}

/// Bucle de un ayudante: espera trabajos nuevos y colabora en ellos hasta el cierre.
fn ayudante(comun: &Comun) {
    let mut vista = 0u64;
    loop {
        let nueva = girar(|| comun.epoca.load(Ordering::Acquire) != vista);
        let (trabajo, unidades) = {
            let mut r = tomar(&comun.ranura);
            if !nueva {
                while r.epoca == vista && !comun.cerrada.load(Ordering::Relaxed) {
                    r = comun
                        .nuevo_trabajo
                        .wait(r)
                        .unwrap_or_else(PoisonError::into_inner);
                }
            }
            if comun.cerrada.load(Ordering::Relaxed) {
                return;
            }
            vista = r.epoca;
            match r.trabajo {
                Some(t) => {
                    // Se anota como activo DENTRO del candado: quien publica retira el
                    // trabajo bajo este mismo candado y luego espera a `activos == 0`, así
                    // que ningún ayudante puede quedarse con el trabajo sin que se cuente.
                    comun.activos.fetch_add(1, Ordering::AcqRel);
                    (t, r.unidades)
                }
                None => continue,
            }
        };
        comun.trabajar(trabajo, unidades);
        if comun.activos.fetch_sub(1, Ordering::AcqRel) == 1 {
            // Último en salir: despierta al llamante si se durmió esperándole. Tomar el
            // candado antes de avisar evita el aviso perdido.
            drop(tomar(&comun.fin));
            comun.fin_cond.notify_all();
        }
    }
}

/// Hilo llamante más sus ayudantes, listos para recibir trabajos.
///
/// Una cuadrilla ejecuta un trabajo a la vez y no admite que dos hilos la usen a la vez
/// ni que un trabajo lance otro: quien la comparte debe serializar (el embebedor y el
/// reranker lo hacen con su turno).
pub struct Cuadrilla {
    comun: Arc<Comun>,
    hilos: usize,
}

/// Cierra la cuadrilla al salir de [`con_cuadrilla`], también si `cuerpo` entra en pánico
/// (sin esto el `scope` esperaría eternamente a ayudantes dormidos).
struct Cierre(Arc<Comun>);

impl Drop for Cierre {
    fn drop(&mut self) {
        let _r = tomar(&self.0.ranura);
        self.0.cerrada.store(true, Ordering::Relaxed);
        self.0.nuevo_trabajo.notify_all();
    }
}

/// Ejecuta `cuerpo` con `hilos - 1` ayudantes vivos (el hilo llamante cuenta como uno).
/// Al salir se cierra la cuadrilla, los ayudantes terminan y el `scope` los une.
///
/// Con `hilos <= 1` no se crea ningún hilo: todo corre en el llamante. Si el sistema no deja
/// crear algún ayudante, la cuadrilla sigue con los que nacieron ([`Cuadrilla::partes`] dice los
/// reales) y la falta se cuenta en [`ayudantes_no_creados`]: `Scope::spawn` entraba en pánico en
/// ese caso, y en cada petición de inferencia (auditoría 09/12, M6-04). El reparto es dinámico, así
/// que el resultado no depende de cuántos hilos colaboren.
pub fn con_cuadrilla<R>(hilos: usize, cuerpo: impl FnOnce(&Cuadrilla) -> R) -> R {
    let comun = Arc::new(Comun {
        ranura: Mutex::new(Ranura {
            epoca: 0,
            trabajo: None,
            unidades: 0,
        }),
        nuevo_trabajo: Condvar::new(),
        epoca: AtomicU64::new(0),
        siguiente: AtomicUsize::new(0),
        activos: AtomicUsize::new(0),
        fin: Mutex::new(()),
        fin_cond: Condvar::new(),
        cerrada: AtomicBool::new(false),
        caido: AtomicBool::new(false),
    });
    std::thread::scope(|s| {
        let _cierre = Cierre(Arc::clone(&comun));
        let pedidos = hilos.max(1) - 1;
        let mut creados = 0;
        for _ in 0..pedidos {
            let c = Arc::clone(&comun);
            if std::thread::Builder::new()
                .spawn_scoped(s, move || ayudante(&c))
                .is_err()
            {
                // Si no nace uno, tampoco nacerán los siguientes: no se insiste.
                break;
            }
            creados += 1;
        }
        if creados < pedidos {
            AYUDANTES_NO_CREADOS.fetch_add((pedidos - creados) as u64, Ordering::Relaxed);
        }
        cuerpo(&Cuadrilla {
            comun: Arc::clone(&comun),
            hilos: creados + 1,
        })
    })
}

impl Cuadrilla {
    /// Número de hilos que colaboran en un trabajo (el llamante incluido).
    pub fn partes(&self) -> usize {
        self.hilos
    }

    /// Ejecuta `f(u)` para cada `u` en `0..unidades`, repartidas dinámicamente entre todos
    /// los hilos, y vuelve cuando TODAS han terminado. El orden de ejecución no está
    /// definido: cada unidad debe escribir en un sitio que ninguna otra toque (por
    /// ejemplo con [`Bloques`]) y su resultado no puede depender de qué hilo la ejecuta.
    ///
    /// Con una sola unidad o un solo hilo corre en el llamante sin tocar la cuadrilla.
    /// Falla con [`ErrorInferencia::HiloCaido`] si una unidad entró en pánico en un
    /// ayudante (un pánico en el propio llamante se propaga tal cual).
    ///
    /// # Errors
    ///
    /// [`ErrorInferencia::HiloCaido`] si una unidad entró en pánico en un ayudante.
    pub fn ejecutar(
        &self,
        unidades: usize,
        f: &(dyn Fn(usize) + Sync),
    ) -> Result<(), ErrorInferencia> {
        if self.hilos == 1 || unidades <= 1 {
            (0..unidades).for_each(f);
            return Ok(());
        }
        // SAFETY: se borra el plazo del préstamo de `f` para guardarlo en la ranura que ven
        // los ayudantes. Es sólido porque ningún ayudante puede usar `f` después de que
        // este método vuelva: (1) `Retirada::drop` (se ejecuta al salir, también si el
        // llamante entra en pánico) quita `f` de la ranura bajo su candado y espera a que
        // `activos` sea 0; (2) un ayudante solo copia `f` bajo ese mismo candado y se anota
        // como activo en la misma sección crítica, de modo que o lo vio la espera de (1) o
        // llegó cuando la ranura ya estaba vacía; (3) los ayudantes no guardan `f` más allá
        // de su bucle de reclamo, que termina antes de restar de `activos`.
        let borrado: TrabajoBorrado =
            unsafe { std::mem::transmute::<&(dyn Fn(usize) + Sync), TrabajoBorrado>(f) };
        let comun = &*self.comun;
        {
            let mut r = tomar(&comun.ranura);
            comun.siguiente.store(0, Ordering::Relaxed);
            // Un pánico de un trabajo anterior que se propagó sin consultar esta marca no
            // debe convertir en error el trabajo siguiente.
            comun.caido.store(false, Ordering::Relaxed);
            r.epoca += 1;
            r.trabajo = Some(borrado);
            r.unidades = unidades;
            comun.epoca.store(r.epoca, Ordering::Release);
            comun.nuevo_trabajo.notify_all();
        }
        let retirada = Retirada(comun);
        // El llamante colabora: ningún hilo espera sin hacer nada mientras queden unidades.
        let propio = catch_unwind(AssertUnwindSafe(|| loop {
            let u = comun.siguiente.fetch_add(1, Ordering::Relaxed);
            if u >= unidades {
                break;
            }
            f(u);
        }));
        drop(retirada);
        if let Err(causa) = propio {
            resume_unwind(causa);
        }
        if comun.caido.swap(false, Ordering::Relaxed) {
            return Err(ErrorInferencia::HiloCaido);
        }
        Ok(())
    }
}

impl Cuadrilla {
    /// Reparte las filas de `buf` (de `ancho` valores) en bloques de `filas_por_unidad` y
    /// ejecuta `f(primera_fila, bloque)` sobre cada uno en paralelo. Es el molde de las
    /// operaciones que actúan fila a fila (normas, sumas con el residuo, redondeos): hechas
    /// en el hilo llamante mientras los demás esperaban, sumaban un 5 % de una puntuación.
    ///
    /// `f` recibe un bloque que solo ella toca; para operaciones que leen otro búfer de las
    /// mismas filas basta con indexarlo por `primera_fila`.
    ///
    /// # Errors
    ///
    /// [`ErrorInferencia`] si `buf` no es múltiplo de `ancho` o `filas_por_unidad` es cero, o si un
    /// ayudante de la cuadrilla cae.
    pub fn por_filas(
        &self,
        buf: &mut [f32],
        ancho: usize,
        filas_por_unidad: usize,
        f: &(dyn Fn(usize, &mut [f32]) + Sync),
    ) -> Result<(), ErrorInferencia> {
        let filas_por_unidad = filas_por_unidad.max(1);
        let bloques = Bloques::nuevo(buf, ancho, filas_por_unidad);
        self.ejecutar(bloques.bloques.len(), &|u| {
            if let Some(mut bloque) = bloques.tomar(u) {
                f(u * filas_por_unidad, &mut bloque);
            }
        })
    }
}

/// Al soltarse retira el trabajo de la ranura y espera a que los ayudantes lo suelten:
/// es lo que hace sólido el préstamo borrado de [`Cuadrilla::ejecutar`].
struct Retirada<'a>(&'a Comun);

impl Drop for Retirada<'_> {
    fn drop(&mut self) {
        let comun = self.0;
        tomar(&comun.ranura).trabajo = None;
        if girar(|| comun.activos.load(Ordering::Acquire) == 0) {
            return;
        }
        let mut g = tomar(&comun.fin);
        while comun.activos.load(Ordering::Acquire) != 0 {
            g = comun
                .fin_cond
                .wait(g)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

/// Búfer de filas repartido en bloques con un candado cada uno, para que varias unidades de
/// un trabajo escriban a la vez en zonas distintas de un mismo búfer (típicamente, cada una
/// en unas COLUMNAS de las mismas filas) sin `unsafe`.
///
/// Por qué candados y no escribir directamente: el compilador no puede ver que dos
/// unidades tocan columnas disjuntas de las mismas filas. Cada unidad escribe un trozo de
/// cientos de valores bajo un candado que casi nunca está tomado, lo que cuesta menos de
/// un 1 % de lo que tarda en calcularlo.
pub struct Bloques<'a, T> {
    ancho: usize,
    filas_por_bloque: usize,
    bloques: Vec<Mutex<&'a mut [T]>>,
}

impl<'a, T: Copy> Bloques<'a, T> {
    /// Reparte `buf` (filas de `ancho` valores) en bloques de `filas_por_bloque` filas.
    pub fn nuevo(buf: &'a mut [T], ancho: usize, filas_por_bloque: usize) -> Bloques<'a, T> {
        let (ancho, filas_por_bloque) = (ancho.max(1), filas_por_bloque.max(1));
        Bloques {
            ancho,
            filas_por_bloque,
            bloques: buf
                .chunks_mut(ancho * filas_por_bloque)
                .map(Mutex::new)
                .collect(),
        }
    }

    /// Toma el candado del bloque `i` (filas `i * filas_por_bloque..`) para escribirlo
    /// entero: es lo que usan las unidades que poseen filas completas. `None` si no existe.
    pub fn tomar(&self, i: usize) -> Option<MutexGuard<'_, &'a mut [T]>> {
        self.bloques.get(i).map(tomar)
    }

    /// Copia `origen` (filas consecutivas de `trozo` valores cada una) en las filas
    /// `fila0..` a partir de la columna `col0`. Ignora lo que se salga del búfer (no ocurre
    /// con unidades bien construidas, y un pánico aquí tumbaría toda la pasada).
    pub fn escribir(&self, fila0: usize, col0: usize, trozo: usize, origen: &[T]) {
        if trozo == 0 || col0 + trozo > self.ancho {
            return;
        }
        let mut actual: Option<(usize, MutexGuard<'_, &'a mut [T]>)> = None;
        for (i, datos) in origen.chunks_exact(trozo).enumerate() {
            let fila = fila0 + i;
            let bloque = fila / self.filas_por_bloque;
            if actual.as_ref().map(|(b, _)| *b) != Some(bloque) {
                // Se suelta el candado anterior ANTES de tomar el siguiente.
                drop(actual.take());
                actual = self.tomar(bloque).map(|g| (bloque, g));
            }
            if let Some((_, g)) = actual.as_mut() {
                let dentro = (fila % self.filas_por_bloque) * self.ancho + col0;
                if let Some(destino) = g.get_mut(dentro..dentro + trozo) {
                    destino.copy_from_slice(datos);
                }
            }
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn solo_se_admiten_hilos_de_1_a_1024() {
        assert!(validar_hilos(1).is_ok() && validar_hilos(1024).is_ok());
        for malo in [0usize, 1025] {
            let e = validar_hilos(malo).unwrap_err();
            assert!(matches!(e, ErrorModelo::OpcionInvalida { .. }));
            assert!(e.to_string().contains(&format!("llegó {malo}")));
        }
    }

    #[test]
    fn cada_unidad_se_ejecuta_exactamente_una_vez_con_cualquier_numero_de_hilos() {
        for hilos in [1usize, 2, 5, 20] {
            con_cuadrilla(hilos, |cuad| {
                // Rondas seguidas: la cuadrilla se reutiliza y no arrastra estado.
                for unidades in [0usize, 1, 2, 7, 1000] {
                    let cuentas: Vec<AtomicUsize> =
                        (0..unidades).map(|_| AtomicUsize::new(0)).collect();
                    cuad.ejecutar(unidades, &|u| {
                        cuentas[u].fetch_add(1, Ordering::Relaxed);
                    })
                    .unwrap();
                    assert!(cuentas.iter().all(|c| c.load(Ordering::Relaxed) == 1));
                }
            });
        }
    }

    #[test]
    fn los_bloques_admiten_escrituras_concurrentes_en_columnas_distintas() {
        let (filas, ancho) = (37usize, 12usize);
        for hilos in [1usize, 4] {
            let mut buf = vec![0f32; filas * ancho];
            {
                let bloques = Bloques::nuevo(&mut buf, ancho, 8);
                con_cuadrilla(hilos, |cuad| {
                    // 3 unidades por columnas (4 de ancho) x 5 por filas desiguales.
                    cuad.ejecutar(15, &|u| {
                        let (c, f) = (u % 3, u / 3);
                        let (f0, f1) = (f * 8, ((f + 1) * 8).min(filas));
                        let origen: Vec<f32> = (f0..f1)
                            .flat_map(|fila| (0..4).map(move |i| (fila * 100 + c * 4 + i) as f32))
                            .collect();
                        bloques.escribir(f0, c * 4, 4, &origen);
                    })
                    .unwrap();
                });
            }
            for fila in 0..filas {
                for col in 0..ancho {
                    assert_eq!(buf[fila * ancho + col], (fila * 100 + col) as f32);
                }
            }
        }
    }

    #[test]
    fn por_filas_cubre_todas_las_filas_con_su_primera_fila_correcta() {
        let (filas, ancho) = (53usize, 5usize);
        for hilos in [1usize, 4] {
            let mut buf = vec![0f32; filas * ancho];
            con_cuadrilla(hilos, |cuad| {
                cuad.por_filas(&mut buf, ancho, 8, &|fila0, trozo| {
                    for (i, fila) in trozo.chunks_exact_mut(ancho).enumerate() {
                        fila.fill((fila0 + i) as f32);
                    }
                })
                .unwrap();
            });
            for (i, fila) in buf.chunks_exact(ancho).enumerate() {
                assert!(fila.iter().all(|v| *v == i as f32), "fila {i}");
            }
        }
    }

    #[test]
    fn un_panico_en_una_unidad_es_error_y_la_cuadrilla_sigue_viva() {
        con_cuadrilla(4, |cuad| {
            // El pánico puede caer en el llamante (se propaga) o en un ayudante (error):
            // en ambos casos la cuadrilla no se cuelga y sirve para el trabajo siguiente.
            let r = catch_unwind(AssertUnwindSafe(|| {
                cuad.ejecutar(64, &|u| {
                    if u == 13 {
                        panic!("fallo de prueba");
                    }
                })
            }));
            assert!(matches!(r, Err(_) | Ok(Err(ErrorInferencia::HiloCaido))));
            let suma = AtomicUsize::new(0);
            cuad.ejecutar(10, &|u| {
                suma.fetch_add(u, Ordering::Relaxed);
            })
            .unwrap();
            assert_eq!(suma.load(Ordering::Relaxed), 45);
        });
    }
}
