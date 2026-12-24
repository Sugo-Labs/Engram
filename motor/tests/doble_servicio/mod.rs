#![expect(
    clippy::panic,
    reason = "código de pruebas: un pánico es el fallo de la prueba"
)]
//! Doble de la frontera `Sistema` del servicio de arranque: anota lo que se le pide y contesta lo
//! que dicta el escenario. NO toca el disco, el registro, `systemctl`/`launchctl` ni el demonio.
//!
//! Lo usan `servicio_secuencias.rs` (expectativas fijas) y `servicio_diferencial.rs` (contra Node).
//! Es la razón de que ninguna prueba de esta pieza registre, pare o arranque el servicio real.
#![expect(
    dead_code,
    reason = "andamiaje de pruebas: cada prueba usa solo parte de sus ayudantes"
)]

use engram_motor::error::ErrorServicio;
use engram_motor::json::Valor;
use engram_motor::servicio::{pid_declarado, Ejecucion, Espera, Sistema};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};

/// Respuesta fijada para los programas cuya línea (`programa arg arg ...`) empieza por `prefijo`.
#[derive(Debug, Clone)]
pub struct RespuestaPrograma {
    pub prefijo: String,
    pub ejecucion: Ejecucion,
}

/// Lo que el mundo contesta en una prueba.
#[derive(Debug, Clone, Default)]
pub struct Escenario {
    /// Ruta del artefacto del servicio: `existe` solo es cierto para ella y solo si `existe_artefacto`.
    pub artefacto: PathBuf,
    /// ¿Existe el artefacto?
    pub existe_artefacto: bool,
    /// Contenido de ficheros que `leer_fichero` devuelve (la unidad o el plist ya registrados).
    pub contenidos: Vec<(PathBuf, String)>,
    /// Respuestas de los programas, la primera que case; sin ninguna, sale 0 sin texto.
    pub programas: Vec<RespuestaPrograma>,
    /// `admin.status` del demonio; `None` = no responde.
    pub demonio: Option<Valor>,
    /// ¿Acepta el apagado limpio?
    pub apagado_ok: bool,
    /// Cuántos sondeos, tras aceptar el cierre, ven AÚN vivo al demonio viejo (0: sale en el
    /// primero). Modela el cierre real, que rehace aristas y purga sesiones antes de soltar la base.
    pub sondeos_vivo_tras_cierre: u32,
    /// El demonio viejo no sale nunca tras aceptar el cierre.
    pub no_sale: bool,
    /// Cuántos sondeos tarda el demonio nuevo en responder (0: responde en el primero).
    pub sondeos_hasta_responder: u32,
    /// El demonio nuevo no llega a responder.
    pub no_responde: bool,
    /// Anota cada sondeo de las esperas. Apagado por defecto: Node no espera y su oráculo congelado
    /// no tiene esas llamadas, así que las secuencias comparadas con él no pueden llevarlas.
    pub anotar_esperas: bool,
    /// Qué contesta `reg query` DESPUÉS de un `reg delete` que salió bien. `None` = el valor ya no
    /// existe (código 1), que es lo que hace el registro de verdad; `Some` simula un valor que
    /// persiste o una relectura imposible.
    pub tras_borrar: Option<Ejecucion>,
}

/// Doble que anota cada petición como una lista de textos (`["ejecutar", "reg", "add", ...]`), el
/// mismo formato que anota el oráculo de Node.
pub struct SistemaDoble {
    escenario: Escenario,
    anotaciones: RefCell<Vec<Vec<String>>>,
    /// ¿Hubo ya un `reg delete` con éxito? Desde entonces `reg query` contesta `tras_borrar`.
    borrado: Cell<bool>,
}

impl SistemaDoble {
    pub fn nuevo(escenario: Escenario) -> Self {
        Self {
            escenario,
            anotaciones: RefCell::new(Vec::new()),
            borrado: Cell::new(false),
        }
    }

    /// Lo anotado hasta ahora.
    pub fn anotaciones(&self) -> Vec<Vec<String>> {
        self.anotaciones.borrow().clone()
    }

    fn anotar(&self, partes: Vec<String>) {
        self.anotaciones.borrow_mut().push(partes);
    }

    /// Simula en tiempo VIRTUAL (sin dormir) los sondeos de una espera: el sondeo `n` (desde 1) da
    /// `listo(n)`. Respeta el tope y el intervalo que pide el llamador, así que una espera sin tope
    /// razonable también se ve aquí.
    fn simular_espera(&self, espera: Espera, que: &str, listo: impl Fn(u32) -> bool) -> bool {
        let sondeo = espera.sondeo.as_millis().max(1);
        let sondeos = u32::try_from(espera.tope.as_millis() / sondeo).unwrap_or(u32::MAX);
        for n in 1..=sondeos.saturating_add(1) {
            let ok = listo(n);
            if self.escenario.anotar_esperas {
                let estado = if ok { "listo" } else { "pendiente" };
                self.anotar(vec!["sondear".into(), que.into(), estado.into()]);
            }
            if ok {
                return true;
            }
        }
        false
    }
}

fn texto(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

impl Sistema for SistemaDoble {
    fn ejecutar(&self, programa: &str, args: &[String]) -> Ejecucion {
        let mut nota = vec!["ejecutar".to_string(), programa.to_string()];
        nota.extend(args.iter().cloned());
        let linea = nota[1..].join(" ");
        self.anotar(nota);
        // La relectura que hace el servicio tras borrar el valor: el registro de verdad ya no lo
        // tiene, así que no puede seguir contestando lo mismo que antes del borrado.
        if self.borrado.get() && linea.starts_with("reg query") {
            return self.escenario.tras_borrar.clone().unwrap_or(Ejecucion {
                status: Some(1),
                ..Default::default()
            });
        }
        let respuesta = self
            .escenario
            .programas
            .iter()
            .find(|r| linea.starts_with(&r.prefijo))
            .map(|r| r.ejecucion.clone())
            .unwrap_or(Ejecucion {
                status: Some(0),
                ..Default::default()
            });
        if linea.starts_with("reg delete") && respuesta.ok() {
            self.borrado.set(true);
        }
        respuesta
    }

    fn escribir_fichero(&self, ruta: &Path, contenido: &str) -> Result<(), ErrorServicio> {
        self.anotar(vec!["escribir".into(), texto(ruta), contenido.to_string()]);
        Ok(())
    }

    fn crear_carpetas(&self, ruta: &Path) -> Result<(), ErrorServicio> {
        self.anotar(vec!["crear_carpetas".into(), texto(ruta)]);
        Ok(())
    }

    fn borrar_fichero(&self, ruta: &Path) -> Result<(), ErrorServicio> {
        self.anotar(vec!["borrar".into(), texto(ruta)]);
        Ok(())
    }

    fn existe(&self, ruta: &Path) -> bool {
        self.anotar(vec!["existe".into(), texto(ruta)]);
        self.escenario.existe_artefacto && ruta == self.escenario.artefacto
    }

    fn leer_fichero(&self, ruta: &Path) -> Option<String> {
        // Sin anotar: es una consulta que Node no hace y las secuencias se comparan con las suyas.
        self.escenario
            .contenidos
            .iter()
            .find(|(r, _)| r == ruta)
            .map(|(_, c)| c.clone())
    }

    fn uid(&self) -> Result<u32, ErrorServicio> {
        self.anotar(vec!["uid".into()]);
        Ok(501)
    }

    fn consultar_demonio(&self) -> Option<Valor> {
        self.anotar(vec!["consultar_demonio".into()]);
        self.escenario.demonio.clone()
    }

    fn apagar_demonio(&self, motivo: &str) -> bool {
        self.anotar(vec!["apagar_demonio".into(), motivo.to_string()]);
        self.escenario.apagado_ok
    }

    fn lanzar_demonio(&self) -> Result<(), ErrorServicio> {
        self.anotar(vec!["lanzar_demonio".into()]);
        Ok(())
    }

    /// Sin anotar: Node no consulta el PID antes de pedir el cierre.
    fn pid_del_demonio(&self) -> Option<u32> {
        self.escenario.demonio.as_ref().and_then(pid_declarado)
    }

    /// Espera VIRTUAL: sin demonio sale al primer sondeo; con él, tras los sondeos del escenario o
    /// nunca (`no_sale`).
    fn esperar_salida_del_demonio(&self, _pid: Option<u32>, espera: Espera) -> bool {
        let e = &self.escenario;
        self.simular_espera(espera, "salida", |n| {
            e.demonio.is_none() || (!e.no_sale && n > e.sondeos_vivo_tras_cierre)
        })
    }

    /// Espera VIRTUAL: el demonio nuevo responde tras los sondeos del escenario o nunca.
    fn esperar_respuesta_del_demonio(&self, espera: Espera) -> bool {
        let e = &self.escenario;
        self.simular_espera(espera, "respuesta", |n| {
            !e.no_responde && n > e.sondeos_hasta_responder
        })
    }

    /// Node terminaba el proceso con `taskkill` y sus escenarios declaran ese fallo como el de ese
    /// programa: un `taskkill` que falla en el escenario es una terminación que falla.
    fn terminar_proceso(&self, pid: u32) -> bool {
        self.anotar(vec!["terminar_proceso".into(), pid.to_string()]);
        !self
            .escenario
            .programas
            .iter()
            .any(|r| r.prefijo.starts_with("taskkill") && !r.ejecucion.ok())
    }
}

use engram_motor::colores::Paleta;
use engram_motor::instalador::orden_en_path::orden_del_proceso;
use engram_motor::servicio::informe::pintar_estado;
use engram_motor::servicio::{Definicion, Mensaje, OrdenLanzada, Servicio};

/// Cómo dicta el producto `engram <resto>` para la instalación `raiz`: se compara contra el mismo
/// dueño, nunca contra el PATH de quien corre la prueba.
pub fn orden_en_esta_maquina(raiz: &str, resto: &str) -> String {
    orden_del_proceso(std::path::Path::new(raiz), resto)
}

/// Definición de prueba con rutas y orden dadas (home siempre presente).
pub fn definicion(
    raiz: &str,
    home: &str,
    xdg: Option<&str>,
    orden: OrdenLanzada,
    log: &str,
) -> Definicion {
    Definicion {
        raiz: raiz.to_string(),
        orden,
        home: Some(home.to_string()),
        xdg_config: xdg.map(str::to_string),
        log_demonio: log.to_string(),
    }
}

/// Ejecuta `orden` (`install`, `uninstall`, `start`, `stop`, `restart`, `status`) y devuelve lo que
/// habría impreso (sin color) y el error, si lo hubo.
pub fn correr(
    servicio: &dyn Servicio,
    orden: &str,
    doble: &SistemaDoble,
) -> (String, Option<String>) {
    let p = Paleta::SIN_COLOR;
    let mut salida = String::new();
    let mut emitir = |m: Mensaje| salida.push_str(&m.pintar(&p));
    let resultado = match orden {
        "install" => servicio.instalar(doble, &mut emitir),
        "uninstall" => servicio.desinstalar(doble, &mut emitir),
        "start" => servicio.arrancar(doble, &mut emitir),
        "stop" => servicio.parar(doble, &mut emitir),
        "restart" => servicio.reiniciar(doble, &mut emitir),
        "status" => {
            let estado = servicio.estado(doble);
            let texto = pintar_estado(
                &p,
                servicio.plataforma(),
                &estado,
                servicio.recordatorio_estado(),
                &orden_en_esta_maquina(&servicio.definicion().raiz, "servicio start"),
            );
            return (texto, None);
        }
        otro => panic!("orden desconocida en la prueba: {otro}"),
    };
    (salida, resultado.err().map(|e| e.to_string()))
}
