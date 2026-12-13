#![expect(
    clippy::panic,
    reason = "código de pruebas: un pánico es el fallo de la prueba"
)]
//! Sesión CRUDA contra un demonio: habla la tubería línea a línea sin pasar por el cliente de
//! `motor::tuberia`, para poder provocar lo que un cliente correcto jamás enviaría (HMAC malo,
//! líneas mal formadas, escalares, saludos repetidos...) y observar la respuesta exacta.
//!
//! Reutiliza del motor lo que ya existe (el transporte, el marco de líneas y las pruebas del
//! saludo): lo único propio es el ritmo de lectura con tiempo máximo.

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]
#![expect(
    dead_code,
    reason = "andamiaje de pruebas: cada prueba usa solo parte de sus ayudantes"
)]

use engram_motor::json::{escribir, leer, objeto, Valor};
use engram_motor::tuberia::marco::{codificar_linea, decodificar_linea, LectorLineas};
use engram_motor::tuberia::saludo::{nuevo_nonce, prueba_cliente, prueba_servidor};
use engram_motor::tuberia::transporte::Conexion;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Qué ocurrió al esperar un mensaje.
#[derive(Debug, PartialEq)]
pub enum Lectura {
    /// Un mensaje completo.
    Mensaje(Valor),
    /// El otro extremo cerró la conexión (fin de datos o error de lectura).
    Cierre,
    /// No llegó nada dentro del tiempo dado.
    Silencio,
}

/// Una conexión cruda. La conexión es compartible porque `Conexion` admite un lector y un escritor a
/// la vez: el lado servidor de un demonio falso contesta desde otros hilos mientras éste lee.
pub struct Cruda {
    pub conexion: Arc<Conexion>,
    lector: LectorLineas,
}

impl Cruda {
    /// Conecta con el extremo. Reintenta unos instantes: el demonio puede estar arrancando.
    pub fn conectar(extremo: &str) -> Result<Self, String> {
        Self::conectar_con_tope(extremo, Duration::from_secs(5))
    }

    /// Como [`Cruda::conectar`] con el tiempo de reintento dado. El apagado de un demonio que puede
    /// no existir (testigo huérfano) usa un tope corto: esperar 5 s por caso multiplicaba la
    /// batería por el número de casos.
    pub fn conectar_con_tope(extremo: &str, tope: Duration) -> Result<Self, String> {
        let limite = Instant::now() + tope;
        loop {
            match Conexion::abrir(extremo, Instant::now() + Duration::from_secs(1)) {
                Ok(conexion) => return Ok(Self::desde(conexion)),
                Err(e) if Instant::now() >= limite => return Err(e.to_string()),
                Err(_) => std::thread::sleep(Duration::from_millis(20)),
            }
        }
    }

    /// Envuelve una conexión ya abierta, también una aceptada por una `Escucha` (el lado servidor de
    /// los demonios falsos de las pruebas habla con el mismo ritmo de lectura).
    pub fn desde(conexion: Conexion) -> Self {
        Self {
            conexion: Arc::new(conexion),
            lector: LectorLineas::new(),
        }
    }

    /// Escribe bytes tal cual. Devuelve si se pudieron escribir enteros.
    pub fn enviar_bytes(&self, bytes: &[u8]) -> bool {
        Self::enviar_bytes_por(&self.conexion, bytes)
    }

    /// Como [`Cruda::enviar_bytes`] por una conexión compartida (la de [`Cruda::conexion`], desde otro
    /// hilo).
    pub fn enviar_bytes_por(conexion: &Conexion, bytes: &[u8]) -> bool {
        conexion
            .escribir(bytes, Some(Instant::now() + Duration::from_secs(10)))
            .is_ok()
    }

    /// Escribe una línea de texto (añade el salto).
    pub fn enviar_texto(&self, texto: &str) -> bool {
        self.enviar_bytes(format!("{texto}\n").as_bytes())
    }

    /// Escribe un valor como línea JSON.
    pub fn enviar(&self, v: &Valor) -> bool {
        Self::enviar_por(&self.conexion, v)
    }

    /// Como [`Cruda::enviar`] por una conexión compartida (desde otro hilo).
    pub fn enviar_por(conexion: &Conexion, v: &Valor) -> bool {
        Self::enviar_bytes_por(conexion, &codificar_linea(v).unwrap())
    }

    /// Espera el siguiente mensaje hasta `tope`.
    pub fn leer(&mut self, tope: Duration) -> Lectura {
        let limite = Instant::now() + tope;
        let mut buffer = vec![0u8; 64 * 1024];
        loop {
            while let Ok(Some(linea)) = self.lector.siguiente() {
                if let Ok(Some(v)) = decodificar_linea(&linea) {
                    return Lectura::Mensaje(v);
                }
            }
            match self.conexion.leer(&mut buffer, Some(limite)) {
                Ok(0) => return Lectura::Cierre,
                Ok(n) => self.lector.empujar(&buffer[..n]),
                Err(engram_motor::error::ErrorTuberia::Timeout(_)) => return Lectura::Silencio,
                Err(_) => return Lectura::Cierre,
            }
        }
    }

    /// Espera un mensaje y falla si no llega.
    pub fn mensaje(&mut self) -> Valor {
        match self.leer(Duration::from_secs(10)) {
            Lectura::Mensaje(v) => v,
            otro => panic!("se esperaba un mensaje y llegó {otro:?}"),
        }
    }

    /// Cierto si el siguiente evento es el cierre de la conexión (sin más mensajes).
    pub fn cierra(&mut self, tope: Duration) -> bool {
        matches!(self.leer(tope), Lectura::Cierre)
    }

    /// Lee el `server_hello` y devuelve `(nonce_s, mensaje)`.
    pub fn hola(&mut self) -> (String, Valor) {
        let m = self.mensaje();
        let nonce = m
            .campo("params")
            .and_then(|p| p.campo("nonce_s"))
            .and_then(Valor::como_texto)
            .expect("server_hello sin nonce_s")
            .to_string();
        (nonce, m)
    }

    /// Saludo completo con el testigo dado. Devuelve el mensaje con que contesta al `auth`.
    pub fn saludar(&mut self, testigo: &str, cliente: &str) -> Valor {
        let (nonce_s, _) = self.hola();
        let nonce_c = nuevo_nonce().unwrap();
        let prueba = prueba_cliente(testigo, &nonce_s, &nonce_c);
        self.enviar(&mensaje_auth(&nonce_c, cliente, &prueba));
        self.mensaje()
    }

    /// Como [`Cruda::saludar`] pero sin fallar si el demonio aún no está listo (Node cierra las
    /// conexiones que llegan entre el enlace y el final del arranque): `None` si la conexión se
    /// cierra o calla antes de completar el saludo. Es lo que usa la espera de «demonio listo».
    pub fn saludar_si_puede(&mut self, testigo: &str, cliente: &str) -> Option<Valor> {
        let Lectura::Mensaje(hola) = self.leer(Duration::from_secs(3)) else {
            return None;
        };
        let nonce_s = hola
            .campo("params")?
            .campo("nonce_s")?
            .como_texto()?
            .to_string();
        let nonce_c = nuevo_nonce().ok()?;
        let prueba = prueba_cliente(testigo, &nonce_s, &nonce_c);
        self.enviar(&mensaje_auth(&nonce_c, cliente, &prueba));
        match self.leer(Duration::from_secs(3)) {
            Lectura::Mensaje(r) => Some(r),
            _ => None,
        }
    }

    /// Saludo que además VERIFICA `proof_s` del servidor y devuelve el resultado.
    pub fn saludar_y_verificar(&mut self, testigo: &str) -> Valor {
        let (nonce_s, _) = self.hola();
        let nonce_c = nuevo_nonce().unwrap();
        let prueba = prueba_cliente(testigo, &nonce_s, &nonce_c);
        self.enviar(&mensaje_auth(&nonce_c, "test", &prueba));
        let r = self.mensaje();
        let proof_s = r
            .campo("result")
            .and_then(|r| r.campo("proof_s"))
            .and_then(Valor::como_texto)
            .expect("auth sin proof_s");
        assert_eq!(proof_s, prueba_servidor(testigo, &nonce_s, &nonce_c));
        r
    }

    /// Petición `{id, method, params}` y su respuesta (salta empujes sin `id`).
    pub fn llamar(&mut self, id: f64, metodo: &str, params: Valor) -> Valor {
        self.enviar(&peticion(id, metodo, params));
        loop {
            let m = self.mensaje();
            if m.campo("id").is_some() {
                return m;
            }
        }
    }
}

/// Un valor como línea lista para enviar (JSON y salto de línea).
pub fn linea(v: &Valor) -> Vec<u8> {
    codificar_linea(v).unwrap()
}

/// `{id, method, params}`.
pub fn peticion(id: f64, metodo: &str, params: Valor) -> Valor {
    objeto([
        ("id", Valor::Numero(id)),
        ("method", Valor::Texto(metodo.to_string())),
        ("params", params),
    ])
}

/// `auth` con el orden de claves de Node.
pub fn mensaje_auth(nonce_c: &str, cliente: &str, proof_c: &str) -> Valor {
    objeto([
        ("id", Valor::Numero(0.0)),
        ("method", Valor::Texto("auth".to_string())),
        (
            "params",
            objeto([
                ("nonce_c", Valor::Texto(nonce_c.to_string())),
                ("client", Valor::Texto(cliente.to_string())),
                ("pid", Valor::Numero(1234.0)),
                ("proof_c", Valor::Texto(proof_c.to_string())),
            ]),
        ),
    ])
}

/// Valor JSON desde texto (atajo de las pruebas).
pub fn json(texto: &str) -> Valor {
    leer(texto).unwrap()
}

/// Texto compacto de un valor (para comparar y para los mensajes de fallo).
pub fn texto(v: &Valor) -> String {
    escribir(v).unwrap()
}
