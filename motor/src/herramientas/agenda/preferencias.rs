//! `get_preferences`: la LECTURA de las preferencias del usuario, en capas (spec §7.1).
//!
//! Una preferencia es el carril PUSH de reglas del usuario: vive SIN vector (no entra en el recall)
//! y llega por el espejo de fichero que importa el cliente; esta herramienta es el carril PULL, el
//! que cargan los clientes sin espejo y el que usa el modelo para pedir una capa por su nombre.
//! Cuatro formas, todas sobre el mismo conjunto leído de una vez y con el render de
//! [`crate::formato::preferencias`] (nadie compone ese texto por su cuenta):
//!
//! - sin parámetros: la capa base más el índice de las demás (lo mismo que el espejo);
//! - `capa`: esa capa entera (`"base"` incluida);
//! - `capa` con `repaso: true`: la capa precedida de la revisión vigente, la lista de capas con su
//!   tamaño y las instrucciones del repaso; anota en la sesión que esa capa se ha repasado en esa
//!   revisión (lo que `set_preference` exige después, ver [`super::propuesta`]);
//! - `historial: true`: las últimas revisiones (número, fecha, origen y resumen).
//!
//! Ninguna respuesta pasa del tope de capa ([`acotar_respuesta`]); una lectura en repaso que hubo
//! que recortar NO se anota como repasada, porque el modelo no vio la capa entera.
//!
//! Puerta pública: [`get_preferences`].

use super::super::contexto::{Base, Contexto};
use super::super::respuesta::Respuesta;
use crate::almacen::capas::NombreDeCapa;
use crate::almacen::preferencias::{
    capa_desde_texto, leer_conjunto, listar_revisiones, medida_de_capa, nombre_visible, Conjunto,
    TOPE_DE_CAPA,
};
use crate::compat_js::iso_desde_ms;
use crate::error::ErrorAlmacen;
use crate::formato::preferencias::{acotar_respuesta, render_base_e_indice, render_capa};
use crate::json::Valor;
use crate::recursos::instrucciones_de_repaso;

/// Revisiones que lista `historial: true`: de sobra para ver qué cambió y qué restaurar, y acotado
/// para que la respuesta quepa siempre bajo el tope.
const REVISIONES_EN_HISTORIAL: usize = 30;

/// Lo que pide una llamada, ya validado.
enum Pedido {
    /// `historial: true`.
    Historial,
    /// Una lectura del conjunto.
    Conjunto(Forma),
}

/// Qué parte del conjunto se lee.
enum Forma {
    /// Sin parámetros: base más índice.
    BaseEIndice,
    /// `capa` (y, con `repaso`, en modo repaso).
    Capa { capa: String, repaso: bool },
}

/// Un parámetro booleano opcional (`null` cuenta como ausente).
fn booleano(args: &Valor, campo: &str) -> Result<bool, String> {
    match args.campo(campo) {
        None | Some(Valor::Nulo) => Ok(false),
        Some(Valor::Booleano(b)) => Ok(*b),
        Some(_) => Err(format!("{campo} debe ser booleano (true o false)")),
    }
}

/// Interpreta los argumentos. Las combinaciones que no tienen sentido se rechazan con su razón en
/// vez de ignorar en silencio un parámetro (el modelo creería haber pedido otra cosa).
fn pedido_de(args: &Valor) -> Result<Pedido, String> {
    let capa = match args.campo("capa") {
        None | Some(Valor::Nulo) => None,
        Some(Valor::Texto(t)) => Some(t.clone()),
        Some(_) => return Err("capa debe ser texto (el nombre de la capa)".to_owned()),
    };
    let repaso = booleano(args, "repaso")?;
    let historial = booleano(args, "historial")?;
    match (capa, repaso, historial) {
        (None, false, false) => Ok(Pedido::Conjunto(Forma::BaseEIndice)),
        (Some(capa), repaso, false) => Ok(Pedido::Conjunto(Forma::Capa { capa, repaso })),
        (None, true, false) => {
            Err("repaso: true exige indicar la capa (capa: \"<nombre>\")".to_owned())
        }
        (None, false, true) => Ok(Pedido::Historial),
        (_, _, true) => Err("historial: true no se combina con capa ni con repaso".to_owned()),
    }
}

/// La capa pedida, que debe ser la base o estar en el registro; si no, el error nombra las que hay.
fn capa_existente(conjunto: &Conjunto, texto: &str) -> Result<Option<NombreDeCapa>, ErrorAlmacen> {
    let capa = capa_desde_texto(texto)?;
    if let Some(nombre) = &capa {
        if !conjunto.capas.iter().any(|c| &c.nombre == nombre) {
            let mut hay = vec!["base".to_owned()];
            hay.extend(
                conjunto
                    .capas
                    .iter()
                    .map(|c| nombre_visible(Some(&c.nombre)).to_owned()),
            );
            return Err(ErrorAlmacen::regla(format!(
                "no existe la capa «{texto}»; las capas son: {}",
                hay.join(", ")
            )));
        }
    }
    Ok(capa)
}

/// Cabecera del modo repaso: revisión vigente, capas con su tamaño frente al tope y las
/// instrucciones. Es lo único que el modo repaso añade a la lectura de una capa.
fn cabecera_de_repaso(conjunto: &Conjunto) -> String {
    let mut lineas = vec![
        format!(
            "**🔎 Repaso de preferencias · revisión vigente {}**",
            conjunto.revision
        ),
        String::new(),
        "Capas del conjunto:".to_owned(),
    ];
    let nombres = std::iter::once(None).chain(conjunto.capas.iter().map(|c| Some(&c.nombre)));
    for capa in nombres {
        let n = conjunto
            .entradas
            .iter()
            .filter(|e| e.capa.as_ref() == capa)
            .count();
        lineas.push(format!(
            "- {} · {n} {} · {} de {TOPE_DE_CAPA} caracteres",
            nombre_visible(capa),
            if n == 1 { "entrada" } else { "entradas" },
            medida_de_capa(&conjunto.entradas, capa)
        ));
    }
    lineas.push(String::new());
    lineas.push(instrucciones_de_repaso().trim_end().to_owned());
    lineas.push(String::new());
    lineas.push("---".to_owned());
    lineas.push(String::new());
    lineas.join("\n")
}

/// `historial: true`: una línea por revisión, la más reciente primero.
fn render_historial<B: Base>(base: &B) -> Result<String, ErrorAlmacen> {
    let revisiones = base.con(|a| a.leer(|l| listar_revisiones(l, REVISIONES_EN_HISTORIAL)))?;
    if revisiones.is_empty() {
        return Ok("**🕘 Historial de preferencias**\n\n(todavía no hay revisiones: el conjunto no se ha cambiado desde que existen las capas)".to_owned());
    }
    let mut lineas = vec![
        format!(
            "**🕘 Historial de preferencias (últimas {})**",
            revisiones.len()
        ),
        String::new(),
    ];
    for r in revisiones {
        lineas.push(format!(
            "- revisión {} · {} · {} · {}",
            r.revision,
            iso_desde_ms(r.creada_en),
            r.origen.como_texto(),
            r.resumen
        ));
    }
    lineas.push(String::new());
    lineas.push(
        "Para volver a una revisión: propón un plan con la operación `restaurar` (va sola)."
            .to_owned(),
    );
    Ok(lineas.join("\n"))
}

/// `get_preferences`: ver la cabecera del módulo.
pub fn get_preferences<B: Base>(cx: &mut Contexto<'_, B>, args: &Valor) -> Respuesta {
    let fallo = |m: String| Respuesta::Error(format!("get_preferences: {m}"));
    let pedido = match pedido_de(args) {
        Ok(p) => p,
        Err(m) => return fallo(m),
    };
    let forma = match pedido {
        Pedido::Historial => {
            return match render_historial(cx.base) {
                Ok(t) => Respuesta::Texto(acotar_respuesta(t, TOPE_DE_CAPA).0),
                Err(e) => fallo(e.mensaje_cliente()),
            }
        }
        Pedido::Conjunto(forma) => forma,
    };
    let conjunto = match cx.base.con(|a| a.leer(leer_conjunto)) {
        Ok(c) => c,
        Err(e) => return fallo(e.mensaje_cliente()),
    };
    let (texto, repaso_de) = match forma {
        Forma::BaseEIndice => (render_base_e_indice(&conjunto), None),
        Forma::Capa { capa, repaso } => match capa_existente(&conjunto, &capa) {
            Err(e) => return fallo(e.mensaje_cliente()),
            Ok(c) if repaso => {
                let texto = format!(
                    "{}{}",
                    cabecera_de_repaso(&conjunto),
                    render_capa(&conjunto, c.as_ref())
                );
                (texto, Some(nombre_visible(c.as_ref()).to_owned()))
            }
            Ok(c) => (render_capa(&conjunto, c.as_ref()), None),
        },
    };
    let (texto, recortada) = acotar_respuesta(texto, TOPE_DE_CAPA);
    // Anotar SOLO lo que el modelo vio entero: un repaso recortado no puede habilitar una propuesta
    // sobre una capa que no leyó.
    if let (Some(capa), false) = (repaso_de, recortada) {
        cx.preferencias.anotar_repaso(&capa, conjunto.revision);
    }
    Respuesta::Texto(texto)
}
