//! Servicio por usuario en Windows: clave `Run` de HKCU y lanzador VBS oculto (porte de
//! `ServicioWindows.js`).
//!
//! POR QUÉ NO `schtasks` (decisión firmada de Node, 2026-07-09): el requisito es arrancar SIN
//! administrador, y `schtasks /sc onlogon` no lo cumple: crear un desencadenador de inicio de
//! sesión es una operación privilegiada («Acceso denegado» en una cuenta estándar). El mecanismo
//! por usuario que arranca al iniciar sesión sin elevación es la clave de registro
//! `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.
//!
//! Ventana de consola OCULTA: el valor de `Run` es `<System32>\wscript.exe "<data>\daemon-launcher.vbs"`
//! y el VBS hace `WScript.Shell.Run(..., 0, False)` (ventana 0 = oculta, sin esperar). El VBS fija
//! `ENGRAM_WARMUP=1` en su entorno de PROCESO antes de lanzar la orden (un demonio 24/7 debe
//! precargar el modelo); el hijo lo hereda.
//!
//! LIMITACIÓN: `Run` NO relanza el proceso si el demonio muere a mitad de sesión. La red de
//! seguridad es el auto-arranque del cliente de la tubería, que lo relanza en la siguiente llamada.
//!
//! El registro se ESCRIBE y se BORRA con `reg add` y `reg delete`, los mismos programas que usaba
//! Node: argumentos fijos, sin shell, que viajan en UTF-16 hasta `reg.exe` (así una ruta con «é»
//! o «ñ» queda escrita íntegra), con el desenlace leído del código de salida y un valor idéntico
//! al de Node (importa, porque el servicio instalado por una versión lo desinstala la otra). Se
//! LEE con [`Sistema::leer_valor_registro`], que en producción usa la API en UTF-16: el texto de
//! `reg query` llega en la página de códigos de la consola y rompía esas rutas. Nunca PowerShell.
//!
//! El lanzador se escribe en UTF-16 LE con marca ([`Sistema::escribir_fichero_utf16`]): Windows
//! Script Host lee un `.vbs` sin marca con la página ANSI del sistema y la ruta de un perfil con
//! acento (la carpeta por defecto cuelga de `%LOCALAPPDATA%`) se convertía en otra.
//!
//! DIFERENCIA DELIBERADA CON NODE: el valor de `Run` y todo lo que se lanza llevan la ruta completa
//! del programa de Windows ([`Sistema::ruta_de_programa`]); Node ponía `wscript.exe` a secas, que se
//! busca por carpetas donde otro programa puede haber dejado el suyo. Una entrada propia con la forma
//! antigua se reescribe sola en el saneo ([`Servicio::sanear_entrada_huerfana`]), que corre al
//! instalar, al actualizar y al arrancar el demonio.
//!
//! Puerta pública: [`ServicioWindows`], [`artefactos`], [`Artefactos`].

use super::contrato::{Registro, Servicio};
use super::definicion::{unir, Definicion};
use super::mensaje::{Emisor, Mensaje};
use super::sistema::{pid_declarado, LecturaRegistro, Sistema};
use crate::demonio::modelos::{VALOR_PRECALENTAMIENTO, VARIABLE_PRECALENTAMIENTO};
use crate::error::ErrorServicio;
use crate::programas_sistema::{REG, WSCRIPT};
use std::path::Path;

/// Clave `Run` por usuario (arranque al iniciar sesión SIN administrador).
pub const CLAVE_RUN: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
/// Nombre del valor dentro de `Run` (identifica nuestra entrada).
pub const NOMBRE_VALOR: &str = "SUGO Engram Daemon";
/// Nombre del lanzador oculto que se genera en `data/`.
pub const NOMBRE_VBS: &str = "daemon-launcher.vbs";

/// Lo que `install` deja en el sistema, calculado sin tocar nada.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artefactos {
    /// Ruta del lanzador (`<raíz>\data\daemon-launcher.vbs`, junto a la base).
    pub ruta_vbs: String,
    /// Contenido del lanzador: líneas unidas por `\r\n`, con `\r\n` final.
    pub contenido_vbs: String,
    /// Dato del valor de `Run`: `<ruta de wscript.exe> "<vbs>"`.
    pub valor_run: String,
    /// Argumentos de `reg add`, para pasarlos como lista (sin shell).
    pub args_reg_add: Vec<String>,
}

/// Ruta del lanzador oculto de `def`.
fn ruta_vbs(def: &Definicion) -> String {
    unir(&def.raiz, &["data", NOMBRE_VBS])
}

/// Calcula los artefactos de Windows para `def`, con `wscript` como programa que ejecuta el lanzador
/// (la ruta que da [`Sistema::ruta_de_programa`]). Pura.
///
/// El comentario del VBS cita la orden de `engram` que lo genera (`engram servicio install`), no
/// la de Node: es la única divergencia con los artefactos de Node (la absorbe la comparación).
pub fn artefactos(def: &Definicion, wscript: &str) -> Artefactos {
    let ruta_vbs = ruta_vbs(def);
    // Literal VBS que representa en ejecución `"<programa>" "<arg>"...`: en VBS una comilla doble
    // dentro de un literal se DUPLICA, así cada elemento queda entrecomillado (rutas con espacios).
    let comando = format!(
        "\"\"\"{}\"\"\"",
        def.orden.elementos().collect::<Vec<_>>().join("\"\" \"\"")
    );
    let contenido_vbs = [
        "' Lanzador oculto de SUGO Engram (generado por: engram servicio install)",
        // Byte a byte como el de Node: el comentario nombra la variable y su valor.
        &format!(
            "' Ventana 0 = oculta; False = no espera. {VARIABLE_PRECALENTAMIENTO}={VALOR_PRECALENTAMIENTO}: precarga del modelo."
        ),
        "Set WshShell = CreateObject(\"WScript.Shell\")",
        &format!(
            "WshShell.Environment(\"PROCESS\")(\"{VARIABLE_PRECALENTAMIENTO}\") = \"{VALOR_PRECALENTAMIENTO}\""
        ),
        &format!("WshShell.Run {comando}, 0, False"),
        "",
    ]
    .join("\r\n");
    // wscript.exe (no cscript) no abre consola; la ruta va entre comillas por si la raíz tiene espacios.
    // El programa solo las lleva si las necesita: las versiones anteriores leen la raíz del primer
    // texto entrecomillado de este valor.
    let programa = if wscript.contains(' ') {
        format!("\"{wscript}\"")
    } else {
        wscript.to_string()
    };
    let valor_run = format!("{programa} \"{ruta_vbs}\"");
    let args_reg_add = args_reg_add(CLAVE_RUN, NOMBRE_VALOR, &valor_run);
    Artefactos {
        ruta_vbs,
        contenido_vbs,
        valor_run,
        args_reg_add,
    }
}

/// Argumentos de `reg add` que dejan `valor` como `REG_SZ` en el valor `nombre` de `clave`,
/// sustituyendo el que hubiera. Único dueño de esa forma: la usan la instalación y la prueba real
/// contra una clave propia, que comprueba que una ruta con comillas y «ñ» llega íntegra.
pub(super) fn args_reg_add(clave: &str, nombre: &str, valor: &str) -> Vec<String> {
    [
        "add", clave, "/v", nombre, "/t", "REG_SZ", "/d", valor, "/f",
    ]
    .map(String::from)
    .to_vec()
}

/// Rutas de Windows comparables: sin distinguir mayúsculas ni el sentido de la barra.
fn clave_de_ruta(ruta: &str) -> String {
    ruta.trim().replace('/', "\\").to_lowercase()
}

/// El lanzador que cita `dato` (lo registrado): su último texto entrecomillado, porque el programa
/// que va delante también puede llevar comillas. Sin comillas, el dato entero.
fn lanzador_citado(dato: &str) -> &str {
    dato.split('"').skip(1).step_by(2).last().unwrap_or(dato)
}

/// ¿Nombra `dato` el programa del lanzador sin su ruta (la forma de antes)?
fn con_nombre_suelto(dato: &str) -> bool {
    dato.split('"')
        .next()
        .is_some_and(|p| p.trim().eq_ignore_ascii_case(WSCRIPT))
}

/// La raíz de la OTRA instalación si `dato` (lo registrado) no lanza `propio` (el lanzador de esta);
/// `None` si lo lanza, con el programa escrito por su nombre o por su ruta. La raíz sale del lanzador
/// citado (`<raíz>\data\daemon-launcher.vbs`); si no tiene esa forma se da tal cual.
fn instalacion_ajena(dato: &str, propio: &str) -> Option<String> {
    let lanzador = lanzador_citado(dato);
    if clave_de_ruta(lanzador) == clave_de_ruta(propio) {
        return None;
    }
    let lanzador = lanzador.replace('/', "\\");
    let sufijo = format!("\\data\\{NOMBRE_VBS}");
    let corte = lanzador.len().checked_sub(sufijo.len());
    let raiz = corte
        .filter(|&c| lanzador.is_char_boundary(c) && lanzador[c..].eq_ignore_ascii_case(&sufijo))
        .map_or(lanzador.as_str(), |c| &lanzador[..c]);
    Some(raiz.to_string())
}

/// Rechaza una definición cuyas rutas llevan `%` (M7-08).
///
/// Causa raíz: `WScript.Shell.Run` expande `%nombre%` como variable de entorno al ejecutar, y el
/// valor de `Run` también lo hace al iniciar sesión, así que una raíz con `%` lanzaría otra ruta o
/// ninguna. No se intenta escapar: `Run` no ofrece un escape fiable (`%%` no lo es), y rechazarla al
/// instalar con un error accionable es mejor que un servicio que falla sin causa legible.
fn rechazar_porcentajes(def: &Definicion) -> Result<(), ErrorServicio> {
    match std::iter::once(def.raiz.as_str())
        .chain(def.orden.elementos())
        .find(|t| t.contains('%'))
    {
        Some(ruta) => Err(ErrorServicio::RutaConPorcentaje {
            ruta: ruta.to_string(),
        }),
        None => Ok(()),
    }
}

/// Servicio de Windows.
#[derive(Debug, Clone)]
pub struct ServicioWindows {
    def: Definicion,
}

impl ServicioWindows {
    /// Servicio sobre una definición ya resuelta.
    pub fn nuevo(def: Definicion) -> Self {
        Self { def }
    }
}

impl Servicio for ServicioWindows {
    fn definicion(&self) -> &Definicion {
        &self.def
    }

    fn plataforma(&self) -> &'static str {
        "windows"
    }

    fn instalar(&self, sistema: &dyn Sistema, emitir: Emisor<'_>) -> Result<(), ErrorServicio> {
        rechazar_porcentajes(&self.def)?;
        let a = artefactos(&self.def, &sistema.ruta_de_programa(WSCRIPT)?);
        // 1) El lanzador oculto en `data/` (existe por estar versionado: no se crea la carpeta), en
        //    UTF-16 con marca: sin ella WSH lo lee con la página ANSI y rompe una ruta con acento.
        sistema.escribir_fichero_utf16(Path::new(&a.ruta_vbs), &a.contenido_vbs)?;
        // 2) El valor en HKCU\...\Run (por usuario, sin elevación).
        Self::registrar_valor(sistema, &a)?;
        emitir(Mensaje::exito(format!(
            "registrado en el arranque de sesión (HKCU\\…\\Run «{NOMBRE_VALOR}», sin admin)."
        )));
        emitir(Mensaje::detalle(format!("Lanzador oculto: {}", a.ruta_vbs)));
        emitir(Mensaje::detalle(
            "Arráncalo ahora sin reiniciar sesión: engram servicio start",
        ));
        emitir(Mensaje::detalle(
            "Nota: la clave Run NO relanza el daemon si muere; en Windows lo revive",
        ));
        emitir(Mensaje::detalle(
            "el auto-arranque del cliente en la siguiente llamada (memoria/hook/tool).",
        ));
        Ok(())
    }

    fn desinstalar(&self, sistema: &dyn Sistema, emitir: Emisor<'_>) -> Result<(), ErrorServicio> {
        // Paramos el demonio vivo (limpio) para no dejar el proceso huérfano.
        self.parar(sistema, emitir)?;
        self.quitar_entrada(sistema, emitir)
    }

    fn quitar_entrada(
        &self,
        sistema: &dyn Sistema,
        emitir: Emisor<'_>,
    ) -> Result<(), ErrorServicio> {
        // La ausencia se detecta con `reg query` ANTES de borrar: parsear el mensaje de error de
        // `reg delete` dependería del IDIOMA de Windows («no se encontró», «unable to find»...) y
        // un doble desinstalar en otro idioma daría un error falso.
        // Causa raíz: con el registro ilegible se trataba como «sin entrada» y se anunciaba
        // «eliminada» sin haber borrado nada. Sin lectura no se sabe si la entrada existe ni de
        // quién es (la clave es global por usuario), así que no se toca y se dice la verdad.
        let lectura = sistema.leer_valor_registro(CLAVE_RUN, NOMBRE_VALOR);
        if let LecturaRegistro::SinLeer(causa) = &lectura {
            return Err(ErrorServicio::RegistroSinLeer {
                causa: causa.clone(),
                clave: CLAVE_RUN.to_string(),
                valor: NOMBRE_VALOR.to_string(),
            });
        }
        if self.registro_de(lectura).registrado {
            Self::borrar_valor_confirmado(sistema)?;
        }
        // Invariante: el lanzador solo se borra con la entrada ya confirmada como ausente (arriba
        // por `NoExiste` o por la relectura). Borrarlo con el valor aún vivo dejaba a Windows Script
        // Host quejándose de un fichero inexistente en cada inicio de sesión. Que el borrado del
        // fichero falle es de cortesía: sin entrada, un `.vbs` suelto no se ejecuta.
        let _ = sistema.borrar_fichero(Path::new(&ruta_vbs(&self.def)));
        emitir(Mensaje::exito(format!(
            "entrada de arranque «{NOMBRE_VALOR}» eliminada (registro + lanzador)."
        )));
        Ok(())
    }

    /// Autorreparación de la entrada de arranque rota (ver [`Servicio::sanear_entrada_huerfana`]).
    /// Solo actúa si el dato del valor es legible y es el lanzador de ESTA instalación (la regla
    /// de «propia» es [`instalacion_ajena`], la misma de `status` y de las guardas: una entrada
    /// ajena jamás se retira) y ese fichero no existe. Si existe y la entrada nombra el programa sin
    /// su ruta, la reescribe con ella.
    fn sanear_entrada_huerfana(
        &self,
        sistema: &dyn Sistema,
        emitir: Emisor<'_>,
    ) -> Result<(), ErrorServicio> {
        let vbs = ruta_vbs(&self.def);
        // Sin dato legible no se sabe a qué lanzador apunta: ante la duda no se toca.
        let LecturaRegistro::Existe(Some(dato)) =
            sistema.leer_valor_registro(CLAVE_RUN, NOMBRE_VALOR)
        else {
            return Ok(());
        };
        if instalacion_ajena(&dato, &vbs).is_some() {
            return Ok(());
        }
        if sistema.existe(Path::new(&vbs)) {
            return self.completar_programa(sistema, &dato, emitir);
        }
        Self::borrar_valor_confirmado(sistema)?;
        emitir(Mensaje::aviso(format!(
            "se ha retirado la entrada de arranque «{NOMBRE_VALOR}», que estaba rota (apuntaba a {} y ese lanzador ya no existe). Para volver a registrarla: engram servicio install",
            vbs
        )));
        Ok(())
    }

    fn pedir_arranque(&self, sistema: &dyn Sistema) -> Result<Mensaje, ErrorServicio> {
        // Se lanza el MISMO `.vbs` que el inicio de sesión: si estuviera mal se descubre AQUÍ y no
        // en el próximo login. El VBS hace Run(..., 0, False), así que `wscript` vuelve en cuanto
        // lanza la orden: que el demonio llegue a responder lo comprueba `Servicio::arrancar`.
        let vbs = ruta_vbs(&self.def);
        if !sistema.existe(Path::new(&vbs)) {
            return Err(ErrorServicio::SinLanzador { ruta: vbs });
        }
        let r = sistema.ejecutar(WSCRIPT, std::slice::from_ref(&vbs));
        if !r.ok() {
            return Err(ErrorServicio::LanzadorFallido {
                codigo: r.status,
                detalle: r.detalle(),
            });
        }
        Ok(Mensaje::exito(format!(
            "daemon lanzado (oculto) vía {NOMBRE_VBS}."
        )))
    }

    fn pedir_parada(&self, sistema: &dyn Sistema) -> Result<Mensaje, ErrorServicio> {
        // Apagado LIMPIO por la tubería. No hay supervisor que relance en Windows, así que basta
        // y es lo preferible a matar el proceso. Que el demonio haya SALIDO lo espera quien llama.
        if sistema.apagar_demonio("service stop") {
            return Ok(Mensaje::exito(
                "daemon apagado limpiamente (admin.shutdown).",
            ));
        }
        // Si no respondió al apagado pero `admin.status` da su PID, se termina por PID. (Node lo
        // dejaba como defensivo porque creía que `admin.status` no traía pid: R-10, hoy lo trae.)
        // Cómo se termina un proceso lo decide `crate::proceso` (antes había aquí un `taskkill`
        // propio: D-741); un PID que no cabe en un `u32` no es de ningún proceso.
        let pid = sistema.consultar_demonio().as_ref().and_then(pid_declarado);
        if let Some(pid) = pid {
            if sistema.terminar_proceso(pid) {
                return Ok(Mensaje::aviso(format!(
                    "daemon terminado por PID {pid} (no respondió al apagado limpio)."
                )));
            }
        }
        Ok(Mensaje::aviso(
            "no había daemon en marcha que detener (o no respondió por IPC).",
        ))
    }

    fn esta_registrado(&self, sistema: &dyn Sistema) -> Registro {
        self.registro_de(sistema.leer_valor_registro(CLAVE_RUN, NOMBRE_VALOR))
    }
}

impl ServicioWindows {
    /// Escribe el valor de `Run` de `a`, sustituyendo el que hubiera.
    fn registrar_valor(sistema: &dyn Sistema, a: &Artefactos) -> Result<(), ErrorServicio> {
        let r = sistema.ejecutar(REG, &a.args_reg_add);
        if r.ok() {
            return Ok(());
        }
        Err(ErrorServicio::Comando {
            orden: "reg add".to_string(),
            codigo: r.status,
            detalle: r.detalle(),
        })
    }

    /// Reescribe la entrada propia y sana `dato` si nombra el programa sin su ruta: así la dejaron las
    /// versiones anteriores, y Windows lo buscaría al iniciar sesión por carpetas que no son la suya.
    fn completar_programa(
        &self,
        sistema: &dyn Sistema,
        dato: &str,
        emitir: Emisor<'_>,
    ) -> Result<(), ErrorServicio> {
        let a = artefactos(&self.def, &sistema.ruta_de_programa(WSCRIPT)?);
        if !con_nombre_suelto(dato) || con_nombre_suelto(&a.valor_run) {
            return Ok(());
        }
        Self::registrar_valor(sistema, &a)?;
        emitir(Mensaje::aviso(format!(
            "la entrada de arranque «{NOMBRE_VALOR}» lanza ahora {WSCRIPT} por su ruta completa, para que ningún otro programa con ese nombre ocupe su sitio."
        )));
        Ok(())
    }

    /// Borra el valor de `Run` y lo RELEE: `Ok` solo si la lectura confirma que ya no existe.
    /// Único dueño de «dar de baja la entrada» (lo usan `quitar_entrada` y la autorreparación).
    ///
    /// Causa raíz: el éxito de `reg delete` se daba por bueno y el lanzador se borraba después; si
    /// el valor seguía vivo (otro proceso lo reescribió, antivirus, permiso), quedaba una entrada
    /// que apunta a un `.vbs` inexistente y Windows Script Host avisa en cada inicio de sesión. Un
    /// valor que persiste o una relectura imposible son error veraz y el lanzador se conserva.
    fn borrar_valor_confirmado(sistema: &dyn Sistema) -> Result<(), ErrorServicio> {
        let r = sistema.ejecutar(
            REG,
            &[
                "delete".to_string(),
                CLAVE_RUN.to_string(),
                "/v".to_string(),
                NOMBRE_VALOR.to_string(),
                "/f".to_string(),
            ],
        );
        if !r.ok() {
            return Err(ErrorServicio::Comando {
                orden: "reg delete".to_string(),
                codigo: r.status,
                detalle: r.detalle(),
            });
        }
        let motivo = match sistema.leer_valor_registro(CLAVE_RUN, NOMBRE_VALOR) {
            LecturaRegistro::NoExiste => return Ok(()),
            LecturaRegistro::Existe(_) => "el valor sigue presente tras borrarlo".to_string(),
            LecturaRegistro::SinLeer(causa) => {
                format!("no se pudo volver a leer el registro: {causa}")
            }
        };
        Err(ErrorServicio::BajaSinConfirmar {
            motivo,
            clave: CLAVE_RUN.to_string(),
            valor: NOMBRE_VALOR.to_string(),
        })
    }

    /// Interpreta una lectura ya hecha del valor `Run`. Aparte de `esta_registrado` para
    /// que `quitar_entrada` lea el registro UNA sola vez y conserve la causa si no pudo leerlo
    /// (el `Registro` solo guarda la frase para el usuario).
    fn registro_de(&self, lectura: LecturaRegistro) -> Registro {
        match lectura {
            // Causa raíz: la clave `Run` es global por usuario y su nombre no lleva la raíz, así
            // que con dos instalaciones la entrada puede ser de la otra; basta comparar el
            // lanzador que cita con el de ESTA instalación. Sin dato legible se trata como propia (ante
            // la duda no se acusa a otra instalación).
            LecturaRegistro::Existe(dato) => {
                let propio = ruta_vbs(&self.def);
                match dato.and_then(|d| instalacion_ajena(&d, &propio)) {
                    Some(ruta) => Registro::de_otra_instalacion(ruta),
                    None => Registro {
                        registrado: true,
                        detalle: format!("arranque al logon (HKCU\\…\\Run «{NOMBRE_VALOR}»)"),
                        ajeno: None,
                        sin_comprobar: false,
                    },
                }
            }
            // La consulta no llegó a hacerse (sin permiso, `reg` sin lanzar, tope vencido): no es
            // un «no». Node decía «sin entrada» (D-742: Rust dice la verdad, con la causa).
            LecturaRegistro::SinLeer(causa) => Registro {
                registrado: false,
                detalle: format!("no se pudo consultar el registro de Windows ({causa})"),
                ajeno: None,
                sin_comprobar: true,
            },
            LecturaRegistro::NoExiste => Registro {
                registrado: false,
                detalle: format!(
                    "sin entrada «{NOMBRE_VALOR}» en HKCU\\…\\Run (instálala: engram servicio install)"
                ),
                ajeno: None,
                sin_comprobar: false,
            },
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::servicio::definicion::OrdenLanzada;

    fn def(orden: OrdenLanzada) -> Definicion {
        Definicion {
            raiz: r"C:\Engram Raíz".to_string(),
            orden,
            home: None,
            xdg_config: None,
            log_demonio: r"C:\Engram Raíz\data\daemon.log".to_string(),
        }
    }

    /// Causa raíz del relevo que decía «Node no tenía arranque automático»: si `reg` no llega a
    /// ejecutarse, el registro NO dice «sin entrada» sino «sin comprobar»; con la entrada de Node
    /// delante se ve como ajena; sin ella (y con `reg` respondiendo 1) es un «no» de verdad.
    #[test]
    fn un_reg_que_no_se_lanza_no_es_un_no() {
        use crate::servicio::doble::SistemaFalso;
        let servicio = ServicioWindows::nuevo(def(OrdenLanzada::demonio_de_rust(
            r"C:\Engram\bin\engram.exe",
        )));
        let notas = std::rc::Rc::default();
        let roto = SistemaFalso::nuevo(None, std::rc::Rc::clone(&notas)).con_reg_sin_lanzar();
        let r = servicio.esta_registrado(&roto);
        assert!(
            r.sin_comprobar && !r.registrado && r.ajeno.is_none(),
            "{r:?}"
        );
        let sin_entrada = SistemaFalso::nuevo(None, std::rc::Rc::clone(&notas));
        assert!(!servicio.esta_registrado(&sin_entrada).sin_comprobar);
        let de_node =
            SistemaFalso::nuevo(Some(r"C:\Node\data\daemon-launcher.vbs".to_string()), notas);
        let r = servicio.esta_registrado(&de_node);
        assert_eq!(r.ajeno.as_deref(), Some(r"C:\Node"));
    }

    /// Causa raíz: con el registro ilegible `quitar_entrada` no borraba nada y aun así decía
    /// «eliminada». Ahora no se toca (ni el lanzador) y el error lo dice con la ruta a mano.
    #[test]
    fn quitar_la_entrada_con_el_registro_ilegible_no_miente() {
        use crate::servicio::doble::SistemaFalso;
        let servicio = ServicioWindows::nuevo(def(OrdenLanzada::demonio_de_rust(
            r"C:\Engram\bin\engram.exe",
        )));
        let notas = std::rc::Rc::default();
        let roto = SistemaFalso::nuevo(None, notas).con_reg_sin_lanzar();
        let mut avisos = Vec::new();
        let e = servicio
            .quitar_entrada(&roto, &mut |m| avisos.push(m))
            .unwrap_err();
        assert!(avisos.is_empty(), "no debe anunciar nada: {avisos:?}");
        let texto = e.to_string();
        assert!(
            texto.starts_with("No se pudo leer el registro de Windows (")
                && texto.contains("no se ha tocado la entrada de arranque")
                && texto.ends_with(&format!("{CLAVE_RUN}, valor «{NOMBRE_VALOR}».")),
            "{texto}"
        );
    }

    /// El lanzador se pide en UTF-16 con marca, y nada más: en una máquina con UTF-8 como página
    /// ANSI un `.vbs` en UTF-8 también funciona, así que solo esta prueba impide volver atrás.
    #[test]
    fn el_lanzador_se_escribe_en_utf16_con_marca() {
        use crate::servicio::doble::SistemaFalso;
        let servicio = ServicioWindows::nuevo(def(OrdenLanzada::demonio_de_rust(
            r"C:\Engram\bin\engram.exe",
        )));
        let notas = std::rc::Rc::default();
        let falso = SistemaFalso::nuevo(None, std::rc::Rc::clone(&notas));
        servicio.instalar(&falso, &mut |_| {}).unwrap();
        assert_eq!(falso.escrituras_utf16.get(), 1);
        let escrituras = notas
            .borrow()
            .iter()
            .filter(|n| n.starts_with("escribir "))
            .count();
        assert_eq!(escrituras, 1, "{:?}", notas.borrow());
    }

    /// Con el dato leído íntegro (la API del registro en producción), una entrada propia bajo un
    /// perfil con acentos es propia, no «de otra instalación».
    #[test]
    fn una_entrada_propia_con_acentos_no_es_ajena() {
        use crate::servicio::doble::SistemaFalso;
        if !cfg!(windows) {
            return; // `unir` usa las reglas del sistema anfitrión.
        }
        let mut d = def(OrdenLanzada::demonio_de_rust(
            r"C:\Users\José Peña\AppData\Local\Engram\bin\engram.exe",
        ));
        d.raiz = r"C:\Users\José Peña\AppData\Local\Engram".to_string();
        let propia = ruta_vbs(&d);
        let servicio = ServicioWindows::nuevo(d);
        let falso = SistemaFalso::nuevo(Some(propia), std::rc::Rc::default());
        let r = servicio.esta_registrado(&falso);
        assert!(r.es_propio() && !r.sin_comprobar, "{r:?}");
    }

    /// Una entrada propia con `wscript.exe` a secas (la de las versiones anteriores) se reescribe con
    /// la ruta completa y se cuenta; con la ruta ya puesta, o de otra instalación, no se toca.
    #[test]
    fn el_saneo_completa_el_programa_de_una_entrada_antigua() {
        use crate::servicio::doble::SistemaFalso;
        const COMPLETO: &str = r"C:\Windows\System32\wscript.exe";
        let d = def(OrdenLanzada::demonio_de_rust(r"C:\Engram\bin\engram.exe"));
        let vbs = ruta_vbs(&d);
        let servicio = ServicioWindows::nuevo(d);
        let sanear = |entrada: &str, programa: &'static str| {
            let notas: std::rc::Rc<std::cell::RefCell<Vec<String>>> = std::rc::Rc::default();
            let falso = SistemaFalso::nuevo(Some(entrada.to_string()), std::rc::Rc::clone(&notas))
                .con_wscript(COMPLETO, programa);
            let mut avisos = Vec::new();
            servicio
                .sanear_entrada_huerfana(&falso, &mut |m| avisos.push(m.texto))
                .unwrap();
            let escrituras: Vec<String> = notas
                .borrow()
                .iter()
                .filter(|n| n.starts_with("reg add"))
                .cloned()
                .collect();
            (escrituras, avisos)
        };
        let (escrituras, avisos) = sanear(&vbs, "WScript.exe");
        assert_eq!(escrituras.len(), 1);
        assert!(escrituras[0].contains(&format!("/d {COMPLETO} \"{vbs}\"")));
        assert!(avisos[0].contains("ruta completa"), "{avisos:?}");
        assert_eq!(sanear(&vbs, COMPLETO), (vec![], vec![]));
        let ajena = r"D:\Otra\data\daemon-launcher.vbs";
        assert_eq!(sanear(ajena, "wscript.exe"), (vec![], vec![]));
    }

    #[test]
    fn una_ruta_con_porcentaje_se_rechaza_al_instalar_con_error_accionable() {
        let mut d = def(OrdenLanzada::demonio_de_rust(r"C:\Engram\bin\engram.exe"));
        assert_eq!(rechazar_porcentajes(&d), Ok(()));
        d.raiz = r"C:\50%\Engram".to_string();
        let e = rechazar_porcentajes(&d).unwrap_err();
        assert_eq!(
            e,
            ErrorServicio::RutaConPorcentaje {
                ruta: r"C:\50%\Engram".to_string()
            }
        );
        assert!(e.to_string().contains("carpeta sin «%»"));
        let d = def(OrdenLanzada::demonio_de_rust(r"C:\%HOME%\engram.exe"));
        assert!(rechazar_porcentajes(&d).is_err());
    }

    #[test]
    fn el_vbs_de_la_forma_de_rust_entrecomilla_cada_elemento() {
        if !cfg!(windows) {
            return; // `unir` usa las reglas del sistema anfitrión; el diferencial cubre el resto.
        }
        let d = def(OrdenLanzada::demonio_de_rust(
            r"C:\Engram Raíz\bin\engram.exe",
        ));
        let a = artefactos(&d, r"C:\Windows\System32\wscript.exe");
        assert!(a.contenido_vbs.contains(
            "WshShell.Run \"\"\"C:\\Engram Raíz\\bin\\engram.exe\"\" \"\"demonio\"\"\", 0, False\r\n"
        ));
        assert!(a.contenido_vbs.ends_with("False\r\n"));
        assert_eq!(
            a.valor_run,
            r#"C:\Windows\System32\wscript.exe "C:\Engram Raíz\data\daemon-launcher.vbs""#
        );
        let con_espacios = artefactos(&d, r"D:\Mi Windows\wscript.exe").valor_run;
        assert!(con_espacios.starts_with(r#""D:\Mi Windows\wscript.exe" ""#));
        assert_eq!(instalacion_ajena(&con_espacios, &a.ruta_vbs), None);
        assert_eq!(a.args_reg_add[0], "add");
        assert_eq!(a.args_reg_add[7], a.valor_run);
    }
}
