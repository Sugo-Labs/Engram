//! Aritmética de duraciones e instantes que no entra en pánico con valores de configuración.
//!
//! `Instant + Duration` y `Duration::{from_secs_f64, mul_f64}` entran en pánico (con
//! `overflow-checks` también en release) si el resultado no cabe o el número no es válido. Un plazo
//! que sale de un `.env` absurdo no debe tumbar un hilo ni el arranque (auditoría 09/12, M1-03 y
//! M2-10), así que la conversión vive aquí una vez y quien necesita un plazo o una escala se la pide.
//!
//! También es dueño de escribir ENTERO antes de un límite ([`escribir_antes_de`]): `write_all`
//! sobre un socket con plazo por llamada solo acota cada `write`, y un par que lee a goteo
//! (unos bytes por plazo) retenía al escritor sin tope total (auditoría 09/12, M7-04 y M9-16).
//!
//! Qué pasa por aquí: todo plazo cuya duración llega de fuera (configuración, parámetro de una
//! función pública, campo de unas opciones). Un `Instant::now() + CONSTANTE` de segundos no puede
//! desbordar y no se envuelve.
//!
//! También de vaciar acotado la entrada pendiente antes de cerrar un socket ([`vaciar_acotado`]).
//!
//! Puerta pública: [`TOPE_DE_PLAZO`], [`instante_tras`], [`limite_tras`], [`esperar_hasta`], [`escalar`],
//! [`restante_hasta`], [`escribir_antes_de`], [`vaciar_acotado`].

use std::io::{self, ErrorKind, Write};
use std::time::{Duration, Instant};

/// Techo de cualquier plazo configurable: 366 días. Más allá un plazo ya equivale a «nunca» para
/// un demonio, y el techo deja el instante resultante lejos del límite que admite el sistema
/// (en Linux y macOS el `Instant` guarda segundos en `i64`).
pub const TOPE_DE_PLAZO: Duration = Duration::from_secs(366 * 24 * 3600);

/// El instante `espera` después de `desde`, con `espera` recortada a [`TOPE_DE_PLAZO`].
///
/// Devuelve `None` si aun así no cabe en un `Instant`: quien arma un plazo lo trata como «nunca».
#[must_use]
pub fn instante_tras(desde: Instant, espera: Duration) -> Option<Instant> {
    desde.checked_add(espera.min(TOPE_DE_PLAZO))
}

/// El límite de una espera acotada que empieza en `desde` y dura `espera`, sin pánico.
///
/// Como [`instante_tras`] para quien necesita un `Instant` siempre. Si ni el techo cabe (el reloj
/// del sistema al final de su rango, que no ocurre en la práctica) devuelve `desde`, es decir,
/// «vencido ya»: para una espera es el lado seguro, porque vencer antes es un fallo controlado y
/// no vencer nunca colgaría a quien espera (rust.md B.3).
#[must_use]
pub fn limite_tras(desde: Instant, espera: Duration) -> Instant {
    instante_tras(desde, espera).unwrap_or(desde)
}

/// Lo que queda hasta `limite`, o cero si ya venció: única fuente del «cuánto falta» de las
/// esperas acotadas (`Instant` no resta en negativo y `-` entre instantes puede entrar en pánico).
#[must_use]
pub fn restante_hasta(limite: Instant) -> Duration {
    limite.saturating_duration_since(Instant::now())
}

/// Sondea `cumplida` cada `sondeo` hasta que sea cierta o pasen `tope`. `true` si se cumplió.
///
/// Única espera con sondeo del motor para «hasta que un proceso termine o responda»: la parada del
/// demonio, su arranque y la del relevo la usan, en vez de llevar cada una su bucle. La condición se
/// mira SIEMPRE antes de comprobar el plazo, así que un `tope` cero equivale a «¿ya?» (y una
/// condición cumplida a la última no se pierde por llegar justo al vencimiento). Cota: el plazo.
#[must_use]
pub fn esperar_hasta(tope: Duration, sondeo: Duration, mut cumplida: impl FnMut() -> bool) -> bool {
    let limite = limite_tras(Instant::now(), tope);
    loop {
        if cumplida() {
            return true;
        }
        if Instant::now() >= limite {
            return false;
        }
        std::thread::sleep(sondeo);
    }
}

/// Escribe `datos` enteros en `flujo` antes de `limite`.
///
/// Escribe por trozos y, antes de cada `write`, llama a `fijar_plazo` con lo que queda hasta
/// `limite` (nunca cero, que los sockets rechazan) para que quien la llama lo aplique a su socket
/// (`set_write_timeout`, recortado si quiere a su plazo por escritura). Así el total no pasa de
/// `limite` aunque el otro extremo lea a goteo. Cota del bucle: cada vuelta escribe al menos un
/// byte o sale; las interrupciones de señal se reintentan dentro del mismo límite.
///
/// # Errors
///
/// `TimedOut` si vence `limite` antes de terminar; `WriteZero` si el flujo no acepta más; el de
/// `fijar_plazo`, `write` o `flush`. Tras un error lo escrito puede haber quedado a medias: quien
/// llama desecha la conexión.
pub fn escribir_antes_de<W: Write>(
    flujo: &mut W,
    datos: &[u8],
    limite: Instant,
    mut fijar_plazo: impl FnMut(&W, Duration) -> io::Result<()>,
) -> io::Result<()> {
    let mut resto = datos;
    while !resto.is_empty() {
        let queda = restante_hasta(limite);
        if queda.is_zero() {
            return Err(io::Error::new(
                ErrorKind::TimedOut,
                "venció el plazo total de la escritura",
            ));
        }
        fijar_plazo(flujo, queda)?;
        match flujo.write(resto) {
            Ok(0) => return Err(ErrorKind::WriteZero.into()),
            Ok(n) => resto = resto.get(n..).unwrap_or_default(),
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    flujo.flush()
}

/// Tope de bytes que se descartan al despedir a un cliente tras un error (16 MiB): cubre el resto
/// de una línea o cuerpo desbordado que ya viaja, y no más, para que un cliente hostil no retenga
/// el hilo leyendo sin fin.
pub const TOPE_DE_VACIADO: usize = 16 * 1024 * 1024;

/// Plazo total del vaciado de [`vaciar_acotado`] (2 s): el hilo vuelve a estar libre pase lo que pase.
pub const PLAZO_DE_VACIADO: Duration = Duration::from_secs(2);

/// Silencio tras el cual el vaciado da por terminado lo que el cliente iba enviando (200 ms): un
/// cliente que ya no escribe ni cierra no retiene el hilo todo el [`PLAZO_DE_VACIADO`].
pub const OCIOSO_DE_VACIADO: Duration = Duration::from_millis(200);

/// Lee y descarta la entrada que un cliente aún tiene en vuelo, con tres cotas: `tope` bytes,
/// `limite` de tiempo total y [`OCIOSO_DE_VACIADO`] sin datos.
///
/// Por qué existe: cerrar un socket con datos recibidos sin leer hace que el sistema (macOS lo
/// hace; Linux no siempre) responda con un reinicio de la conexión y descarte lo ya enviado, de
/// modo que el cliente pierde el mensaje de error que acabamos de escribir y solo ve un corte
/// sin explicación. Vaciando antes de cerrar, el error llega.
///
/// `leer(buffer, espera)` lee con ese plazo y devuelve `Some(n)`, o `None` ante cualquier fallo o
/// plazo vencido; `Some(0)` es el fin de la entrada. Devuelve los bytes descartados.
pub fn vaciar_acotado(
    mut leer: impl FnMut(&mut [u8], Duration) -> Option<usize>,
    tope: usize,
    limite: Instant,
) -> usize {
    let mut buffer = [0u8; 8192];
    let mut descartados = 0usize;
    // Cota del bucle: cada vuelta consume al menos un byte, o sale; además lo limitan `tope` y el
    // tiempo.
    while descartados < tope {
        let espera = restante_hasta(limite).min(OCIOSO_DE_VACIADO);
        if espera.is_zero() {
            break;
        }
        match leer(&mut buffer, espera) {
            Some(n) if n > 0 => descartados = descartados.saturating_add(n),
            _ => break,
        }
    }
    descartados
}

/// `d` multiplicada por `factor`, sin pánico.
///
/// Un factor (o producto) negativo o `NaN` da cero; un producto que no cabe en un `Duration`
/// satura en [`Duration::MAX`].
#[must_use]
pub fn escalar(d: Duration, factor: f64) -> Duration {
    let segundos = d.as_secs_f64() * factor;
    Duration::try_from_secs_f64(segundos).unwrap_or(if segundos.is_nan() || segundos < 0.0 {
        Duration::ZERO
    } else {
        Duration::MAX
    })
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn esperar_hasta_corta_al_cumplirse_y_al_vencer() {
        let mut vueltas = 0;
        let cumplida = esperar_hasta(Duration::from_secs(5), Duration::from_millis(1), || {
            vueltas += 1;
            vueltas == 3
        });
        assert!(cumplida && vueltas == 3);
        // Con el plazo ya vencido la condición se mira una vez y se da por perdida.
        let mut miradas = 0;
        let cumplida = esperar_hasta(Duration::ZERO, Duration::from_millis(1), || {
            miradas += 1;
            false
        });
        assert!(!cumplida && miradas == 1);
    }

    #[test]
    fn el_instante_se_recorta_al_tope_y_no_entra_en_panico() {
        let ahora = Instant::now();
        assert_eq!(
            instante_tras(ahora, Duration::from_secs(5)),
            Some(ahora + Duration::from_secs(5))
        );
        // Un plazo absurdo (`Duration::MAX`) se recorta en lugar de desbordar el `Instant`.
        assert_eq!(
            instante_tras(ahora, Duration::MAX),
            Some(ahora + TOPE_DE_PLAZO)
        );
    }

    #[test]
    fn el_limite_nunca_entra_en_panico_y_respeta_el_tope() {
        let ahora = Instant::now();
        assert_eq!(
            limite_tras(ahora, Duration::from_secs(5)),
            ahora + Duration::from_secs(5)
        );
        assert_eq!(limite_tras(ahora, Duration::MAX), ahora + TOPE_DE_PLAZO);
    }

    #[test]
    fn el_vaciado_se_acota_por_bytes_por_fin_de_entrada_y_por_silencio() {
        let limite = Instant::now() + Duration::from_secs(5);
        // Una fuente sin fin se corta en el tope (al trozo de 8 KiB más próximo).
        let n = vaciar_acotado(|b, _| Some(b.len()), 20_000, limite);
        assert!((20_000..20_000 + 8192).contains(&n), "{n}");
        // El fin de la entrada termina el vaciado con lo leído.
        let mut restan = 3usize;
        let n = vaciar_acotado(
            |b, _| {
                let r = restan.min(b.len());
                restan -= r;
                Some(r)
            },
            1 << 20,
            limite,
        );
        assert_eq!(n, 3);
        // Un fallo o silencio (`None`) corta sin contar nada.
        assert_eq!(vaciar_acotado(|_, _| None, 1 << 20, limite), 0);
        // Un plazo ya vencido no lee ni una vez.
        let mut llamadas = 0;
        let vencido = Instant::now();
        std::thread::sleep(Duration::from_millis(2));
        vaciar_acotado(
            |b, _| {
                llamadas += 1;
                Some(b.len())
            },
            1 << 20,
            vencido,
        );
        assert_eq!(llamadas, 0);
    }

    /// Un flujo que acepta como mucho `por_vuelta` bytes en cada `write`.
    struct Goteo {
        escrito: Vec<u8>,
        por_vuelta: usize,
    }

    impl Write for Goteo {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            let n = b.len().min(self.por_vuelta);
            self.escrito.extend_from_slice(&b[..n]);
            Ok(n)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn escribe_entero_por_trozos_y_fija_el_plazo_antes_de_cada_uno() {
        let mut g = Goteo {
            escrito: Vec::new(),
            por_vuelta: 3,
        };
        let limite = Instant::now() + Duration::from_secs(60);
        let mut plazos = Vec::new();
        escribir_antes_de(&mut g, b"0123456789", limite, |_, d| {
            plazos.push(d);
            Ok(())
        })
        .unwrap();
        assert_eq!(g.escrito, b"0123456789");
        // 3 + 3 + 3 + 1: un plazo por escritura, ninguno mayor que lo que quedaba.
        assert_eq!(plazos.len(), 4);
        assert!(plazos
            .iter()
            .all(|d| !d.is_zero() && *d <= Duration::from_secs(60)));
    }

    #[test]
    fn un_limite_vencido_corta_sin_escribir() {
        let mut g = Goteo {
            escrito: Vec::new(),
            por_vuelta: 1,
        };
        let e = escribir_antes_de(&mut g, b"abc", Instant::now(), |_, _| Ok(())).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::TimedOut);
        assert!(g.escrito.is_empty());
    }

    #[test]
    fn escalar_satura_y_rechaza_lo_no_valido() {
        assert_eq!(
            escalar(Duration::from_secs(10), 0.5),
            Duration::from_secs(5)
        );
        assert_eq!(escalar(Duration::from_secs(10), -1.0), Duration::ZERO);
        assert_eq!(escalar(Duration::from_secs(10), f64::NAN), Duration::ZERO);
        assert_eq!(
            escalar(Duration::from_secs(10), f64::INFINITY),
            Duration::MAX
        );
        assert_eq!(escalar(Duration::MAX, 2.0), Duration::MAX);
    }
}
