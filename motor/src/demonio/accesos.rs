//! Quién puede entrar en la API del panel local: vales de apertura y sesiones.
//!
//! La dirección con la que se abre el panel acaba en la línea de órdenes del navegador y en su
//! historial, sitios que otros pueden leer. Por eso no lleva nunca la llave del demonio, sino un
//! VALE: vale para una sola apertura y caduca a los dos minutos ([`VIDA_DEL_VALE`]). El panel lo
//! cambia nada más cargar por la clave de una SESIÓN, que ya no sale de la memoria del navegador.
//!
//! Reglas, todas de este módulo:
//!
//! - Gastar un vale y abrir su sesión es un solo paso bajo el cerrojo: dos canjes simultáneos del
//!   mismo vale no abren dos sesiones.
//! - Un vale gastado se recuerda hasta que caduca. Quien vigila las líneas de órdenes puede gastarlo
//!   antes que el navegador; cuando llega el segundo canje no se sabe cuál de los dos era el dueño,
//!   así que la sesión que abrió el primero se revoca y nadie se queda dentro.
//! - Una sesión caduca por inactividad ([`INACTIVIDAD_DE_SESION`]) y por edad ([`VIDA_DE_SESION`]).
//!   El plazo vive aquí y no solo en el panel: quien roba una clave no ejecuta el bloqueo del panel.
//! - Las dos tablas tienen tope; al llenarse cae el vale más antiguo o la sesión que lleva más
//!   tiempo sin usarse.
//! - Todo está solo en memoria: al apagar el demonio no queda ningún acceso vivo.
//!
//! Puerta pública: [`AccesosDelPanel`], [`ClaveDeAcceso`], [`Canje`], [`VIDA_DEL_VALE`],
//! [`INACTIVIDAD_DE_SESION`], [`VIDA_DE_SESION`].

use crate::cifra::{
    bytes_aleatorios_fijos, comparar_tiempo_constante, hex_canonico_en, hex_codificar,
};
use crate::error::ErrorCifra;
use crate::sincro::bloquear;
use std::fmt;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Lo que vale un vale sin gastar, y lo que se recuerda uno gastado.
pub const VIDA_DEL_VALE: Duration = Duration::from_secs(2 * 60);

/// Caducidad de una sesión sin peticiones. Cubre los 30 minutos de inactividad del panel más los 5
/// que puede tardar su latido en contar la última actividad: si fuera menor, el demonio echaría a
/// quien está usando el mapa, que no pide datos.
pub const INACTIVIDAD_DE_SESION: Duration = Duration::from_secs(35 * 60);

/// Vida máxima de una sesión por mucho que se use.
pub const VIDA_DE_SESION: Duration = Duration::from_secs(12 * 60 * 60);

/// Vales que se recuerdan a la vez (vigentes y gastados).
const TOPE_DE_VALES: usize = 8;

/// Sesiones abiertas a la vez.
const TOPE_DE_SESIONES: usize = 16;

/// Bytes de un vale o de una clave de sesión (256 bits).
const BYTES_DE_CLAVE: usize = 32;

/// Un vale de apertura o la clave de una sesión: 256 bits aleatorios, escritos en hexadecimal.
///
/// Tipo propio y no un texto para que no acabe en un registro ni en un mensaje de error (`Debug` no
/// la enseña) y para que toda comparación sea en tiempo constante.
#[derive(Clone)]
pub struct ClaveDeAcceso([u8; BYTES_DE_CLAVE]);

impl ClaveDeAcceso {
    fn nueva() -> Result<ClaveDeAcceso, ErrorCifra> {
        bytes_aleatorios_fijos().map(ClaveDeAcceso)
    }

    /// La clave que escribe `texto`, o `None` si no son 64 dígitos hexadecimales en minúscula.
    pub fn leer(texto: &str) -> Option<ClaveDeAcceso> {
        let mut bytes = [0u8; BYTES_DE_CLAVE];
        hex_canonico_en(texto.as_bytes(), &mut bytes).ok()?;
        Some(ClaveDeAcceso(bytes))
    }

    /// La clave en claro. Nunca debe ir a un registro ni a un mensaje de error.
    pub fn texto(&self) -> String {
        hex_codificar(&self.0)
    }
}

impl fmt::Debug for ClaveDeAcceso {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ClaveDeAcceso(oculta)")
    }
}

impl PartialEq for ClaveDeAcceso {
    fn eq(&self, otra: &Self) -> bool {
        comparar_tiempo_constante(&self.0, &otra.0)
    }
}

impl Eq for ClaveDeAcceso {}

/// Resultado de presentar un vale.
#[derive(Debug, PartialEq, Eq)]
pub enum Canje {
    /// Vale bueno: queda gastado y esta es la clave de la sesión que abre.
    Abierta(ClaveDeAcceso),
    /// El vale no existe o ha caducado.
    NoVale,
    /// El vale ya estaba gastado: la sesión que abrió acaba de revocarse.
    Repetido,
}

struct Vale {
    clave: ClaveDeAcceso,
    nace: Instant,
    /// La sesión que abrió, si ya se gastó.
    gastado_en: Option<ClaveDeAcceso>,
}

struct Sesion {
    clave: ClaveDeAcceso,
    nace: Instant,
    ultimo_uso: Instant,
}

#[derive(Default)]
struct Tablas {
    /// Del más antiguo al más reciente.
    vales: Vec<Vale>,
    sesiones: Vec<Sesion>,
}

impl Tablas {
    fn purgar(&mut self, ahora: Instant) {
        let edad = |nace: Instant| ahora.saturating_duration_since(nace);
        self.vales.retain(|v| edad(v.nace) < VIDA_DEL_VALE);
        self.sesiones.retain(|s| {
            edad(s.ultimo_uso) < INACTIVIDAD_DE_SESION && edad(s.nace) < VIDA_DE_SESION
        });
    }

    fn abrir_sesion(&mut self, clave: ClaveDeAcceso, ahora: Instant) {
        if self.sesiones.len() >= TOPE_DE_SESIONES {
            let en_desuso = (0..self.sesiones.len()).min_by_key(|&i| self.sesiones[i].ultimo_uso);
            if let Some(i) = en_desuso {
                self.sesiones.remove(i);
            }
        }
        self.sesiones.push(Sesion {
            clave,
            nace: ahora,
            ultimo_uso: ahora,
        });
    }
}

/// De dónde sale la hora: el reloj monotónico, o el de una prueba que no puede esperar 12 horas.
type Reloj = Box<dyn Fn() -> Instant + Send + Sync>;

/// Los vales y las sesiones del panel de un demonio.
pub struct AccesosDelPanel {
    tablas: Mutex<Tablas>,
    reloj: Reloj,
}

impl Default for AccesosDelPanel {
    fn default() -> Self {
        AccesosDelPanel::con_reloj(Box::new(Instant::now))
    }
}

impl AccesosDelPanel {
    fn con_reloj(reloj: Reloj) -> AccesosDelPanel {
        AccesosDelPanel {
            tablas: Mutex::new(Tablas::default()),
            reloj,
        }
    }

    /// Emite un vale de apertura. Quien lo pide ya ha probado que conoce la llave del demonio (llega
    /// por la tubería).
    ///
    /// # Errors
    ///
    /// [`ErrorCifra`] si el sistema no da aleatorio.
    pub fn emitir_vale(&self) -> Result<ClaveDeAcceso, ErrorCifra> {
        let clave = ClaveDeAcceso::nueva()?;
        let ahora = (self.reloj)();
        let mut t = bloquear(&self.tablas);
        t.purgar(ahora);
        if t.vales.len() >= TOPE_DE_VALES {
            t.vales.remove(0);
        }
        t.vales.push(Vale {
            clave: clave.clone(),
            nace: ahora,
            gastado_en: None,
        });
        Ok(clave)
    }

    /// ¿Es un vale emitido por este demonio, gastado o no, que aún no ha caducado? Ni lo gasta ni
    /// revoca nada: es para no trabajar por uno inventado. Un gastado cuenta porque volver a
    /// presentarlo sí hace algo.
    pub fn conoce(&self, vale: &ClaveDeAcceso) -> bool {
        let ahora = (self.reloj)();
        let mut t = bloquear(&self.tablas);
        t.purgar(ahora);
        t.vales.iter().any(|v| v.clave == *vale)
    }

    /// Cambia un vale por una sesión, o revoca la que abrió si el vale ya estaba gastado.
    ///
    /// # Errors
    ///
    /// [`ErrorCifra`] si el sistema no da aleatorio para la clave de la sesión (el vale no se gasta).
    pub fn canjear(&self, vale: &ClaveDeAcceso) -> Result<Canje, ErrorCifra> {
        let clave = ClaveDeAcceso::nueva()?;
        let ahora = (self.reloj)();
        let mut t = bloquear(&self.tablas);
        t.purgar(ahora);
        let Some(v) = t.vales.iter_mut().find(|v| v.clave == *vale) else {
            return Ok(Canje::NoVale);
        };
        if let Some(abierta) = v.gastado_en.clone() {
            t.sesiones.retain(|s| s.clave != abierta);
            return Ok(Canje::Repetido);
        }
        v.gastado_en = Some(clave.clone());
        t.abrir_sesion(clave.clone(), ahora);
        Ok(Canje::Abierta(clave))
    }

    /// ¿Es la clave de una sesión viva? Si lo es, la petición cuenta como uso.
    pub fn autorizar(&self, clave: &ClaveDeAcceso) -> bool {
        let ahora = (self.reloj)();
        let mut t = bloquear(&self.tablas);
        t.purgar(ahora);
        match t.sesiones.iter_mut().find(|s| s.clave == *clave) {
            Some(s) => {
                s.ultimo_uso = ahora;
                true
            }
            None => false,
        }
    }

    /// Olvida una sesión (el panel se ha bloqueado). Una que no existe no es un error.
    pub fn cerrar(&self, clave: &ClaveDeAcceso) {
        bloquear(&self.tablas)
            .sesiones
            .retain(|s| s.clave != *clave);
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Barrier};

    const SEGUNDO: Duration = Duration::from_secs(1);

    /// Accesos con un reloj que solo avanza cuando la prueba lo dice.
    struct ConReloj {
        accesos: AccesosDelPanel,
        segundos: Arc<AtomicU64>,
    }

    impl ConReloj {
        fn nuevo() -> ConReloj {
            let segundos = Arc::new(AtomicU64::new(0));
            let (origen, leidos) = (Instant::now(), Arc::clone(&segundos));
            ConReloj {
                accesos: AccesosDelPanel::con_reloj(Box::new(move || {
                    origen + Duration::from_secs(leidos.load(Ordering::SeqCst))
                })),
                segundos,
            }
        }

        fn avanzar(&self, cuanto: Duration) {
            self.segundos.fetch_add(cuanto.as_secs(), Ordering::SeqCst);
        }

        fn sesion(&self) -> ClaveDeAcceso {
            let vale = self.accesos.emitir_vale().unwrap();
            abierta(self.accesos.canjear(&vale).unwrap())
        }
    }

    fn abierta(canje: Canje) -> ClaveDeAcceso {
        match canje {
            Canje::Abierta(clave) => clave,
            otro => panic!("se esperaba una sesión: {otro:?}"),
        }
    }

    #[test]
    fn un_vale_abre_una_sesion_distinta_de_el() {
        let a = AccesosDelPanel::default();
        let vale = a.emitir_vale().unwrap();
        let sesion = abierta(a.canjear(&vale).unwrap());
        assert_ne!(vale, sesion);
        assert!(a.autorizar(&sesion));
        assert!(!a.autorizar(&vale), "el vale no es una clave de sesión");
        assert_eq!(vale.texto().len(), 64);
        assert_eq!(ClaveDeAcceso::leer(&vale.texto()), Some(vale));
    }

    #[test]
    fn un_vale_inventado_no_abre_nada() {
        let a = AccesosDelPanel::default();
        let real = a.emitir_vale().unwrap();
        let inventado = ClaveDeAcceso::leer(&"0".repeat(64)).unwrap();
        assert_eq!(a.canjear(&inventado).unwrap(), Canje::NoVale);
        // El intento no gasta el bueno.
        abierta(a.canjear(&real).unwrap());
    }

    #[test]
    fn conocer_un_vale_ni_lo_gasta_ni_revoca_su_sesion() {
        let r = ConReloj::nuevo();
        let vale = r.accesos.emitir_vale().unwrap();
        let inventado = ClaveDeAcceso::leer(&"0".repeat(64)).unwrap();
        assert!(r.accesos.conoce(&vale) && r.accesos.conoce(&vale));
        assert!(!r.accesos.conoce(&inventado));
        let sesion = abierta(r.accesos.canjear(&vale).unwrap());
        assert!(r.accesos.conoce(&vale), "gastado, aún se recuerda");
        assert!(!r.accesos.conoce(&sesion), "una sesión no es un vale");
        assert!(r.accesos.autorizar(&sesion));
        r.avanzar(VIDA_DEL_VALE);
        assert!(!r.accesos.conoce(&vale));
    }

    #[test]
    fn el_segundo_canje_revoca_la_sesion_que_abrio_el_primero() {
        let a = AccesosDelPanel::default();
        let otra = abierta(a.canjear(&a.emitir_vale().unwrap()).unwrap());
        let vale = a.emitir_vale().unwrap();
        let sesion = abierta(a.canjear(&vale).unwrap());
        assert!(a.autorizar(&sesion));
        assert_eq!(a.canjear(&vale).unwrap(), Canje::Repetido);
        assert!(!a.autorizar(&sesion), "la sesión sigue viva");
        assert_eq!(a.canjear(&vale).unwrap(), Canje::Repetido);
        assert!(a.autorizar(&otra), "solo cae la sesión de ese vale");
    }

    #[test]
    fn dos_canjes_simultaneos_no_dejan_ninguna_sesion() {
        const HILOS: usize = 8;
        for _ in 0..50 {
            let a = Arc::new(AccesosDelPanel::default());
            let vale = a.emitir_vale().unwrap();
            let salida = Arc::new(Barrier::new(HILOS));
            let hilos: Vec<_> = (0..HILOS)
                .map(|_| {
                    let (a, vale, salida) = (Arc::clone(&a), vale.clone(), Arc::clone(&salida));
                    std::thread::spawn(move || {
                        salida.wait();
                        a.canjear(&vale).unwrap()
                    })
                })
                .collect();
            let abiertas: Vec<ClaveDeAcceso> = hilos
                .into_iter()
                .filter_map(|h| match h.join().unwrap() {
                    Canje::Abierta(clave) => Some(clave),
                    Canje::Repetido => None,
                    Canje::NoVale => panic!("el vale estaba vigente"),
                })
                .collect();
            assert_eq!(abiertas.len(), 1, "un vale abre una sola sesión");
            assert!(!a.autorizar(&abiertas[0]), "los demás canjes la revocan");
        }
    }

    #[test]
    fn el_vale_caduca_a_los_dos_minutos() {
        let r = ConReloj::nuevo();
        let vale = r.accesos.emitir_vale().unwrap();
        r.avanzar(VIDA_DEL_VALE - SEGUNDO);
        let justo = r.accesos.emitir_vale().unwrap();
        r.avanzar(SEGUNDO);
        assert_eq!(r.accesos.canjear(&vale).unwrap(), Canje::NoVale);
        abierta(r.accesos.canjear(&justo).unwrap());
    }

    #[test]
    fn la_sesion_caduca_sin_uso_y_cada_peticion_la_renueva() {
        let r = ConReloj::nuevo();
        let sesion = r.sesion();
        for _ in 0..3 {
            r.avanzar(INACTIVIDAD_DE_SESION - SEGUNDO);
            assert!(r.accesos.autorizar(&sesion));
        }
        r.avanzar(INACTIVIDAD_DE_SESION);
        assert!(!r.accesos.autorizar(&sesion));
    }

    #[test]
    fn la_sesion_tiene_una_vida_maxima_aunque_se_use_sin_parar() {
        let r = ConReloj::nuevo();
        let sesion = r.sesion();
        let paso = Duration::from_secs(30 * 60);
        for _ in 0..23 {
            r.avanzar(paso);
            assert!(r.accesos.autorizar(&sesion));
        }
        r.avanzar(paso);
        assert!(!r.accesos.autorizar(&sesion), "12 horas cumplidas");
    }

    #[test]
    fn una_sesion_cerrada_deja_de_valer_y_las_demas_siguen() {
        let r = ConReloj::nuevo();
        let (una, otra) = (r.sesion(), r.sesion());
        r.accesos.cerrar(&una);
        r.accesos.cerrar(&una);
        assert!(!r.accesos.autorizar(&una));
        assert!(r.accesos.autorizar(&otra));
    }

    #[test]
    fn las_tablas_tienen_tope_y_cae_lo_mas_viejo() {
        let r = ConReloj::nuevo();
        let vales: Vec<_> = (0..=TOPE_DE_VALES)
            .map(|_| {
                r.avanzar(SEGUNDO);
                r.accesos.emitir_vale().unwrap()
            })
            .collect();
        assert_eq!(r.accesos.canjear(&vales[0]).unwrap(), Canje::NoVale);
        abierta(r.accesos.canjear(&vales[1]).unwrap());

        let r = ConReloj::nuevo();
        let sesiones: Vec<_> = (0..TOPE_DE_SESIONES)
            .map(|_| {
                r.avanzar(SEGUNDO);
                r.sesion()
            })
            .collect();
        r.avanzar(SEGUNDO);
        // La primera se usa: la que lleva más tiempo parada pasa a ser la segunda.
        assert!(r.accesos.autorizar(&sesiones[0]));
        let nueva = r.sesion();
        assert!(!r.accesos.autorizar(&sesiones[1]));
        assert!(r.accesos.autorizar(&sesiones[0]) && r.accesos.autorizar(&nueva));
    }

    #[test]
    fn la_clave_no_se_ve_en_debug_y_solo_se_lee_en_su_forma_exacta() {
        let clave = ClaveDeAcceso::nueva().unwrap();
        assert!(!format!("{clave:?}").contains(&clave.texto()));
        for malo in ["", "ab", &"g".repeat(64), &"A".repeat(64), &"0".repeat(66)] {
            assert_eq!(ClaveDeAcceso::leer(malo), None, "{malo}");
        }
    }
}
