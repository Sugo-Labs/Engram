//! La vida de un pendiente de punta a punta sobre un almacén real, sin demonio: apuntar, revisar,
//! posponer, cerrar con prueba, reabrir y las cadenas de «después de». El reparto por el demonio (el
//! canal con la carpeta y el programa) lo prueba `tests/demonio_agenda.rs`.

use super::super::diferencial::dobles::EmbebedorSintetico;
use super::super::{
    ejecutar, Contexto, EntornoHerramientas, FuenteDeDocumento, Herramienta, RepasoEnMemoria,
    Respuesta, SinColmena,
};
use super::pruebas::{SesionVacia, SinTope};
use crate::almacen::consola::reindexar::reindexar_corpus;
use crate::almacen::diferencial::jugador::{fijar_reloj, reloj_del_arnes};
use crate::almacen::estadisticas::{listar_memorias, FiltrosListado};
use crate::almacen::modelo::{Pendiente, Situacion};
use crate::almacen::pendientes::cadena::relevos;
use crate::almacen::pendientes::cierre::{leer_cerrada, Cierre};
use crate::almacen::pendientes::estado::Espera;
use crate::almacen::pendientes::{fijar_limite, listar_pendientes, FijarLimite};
use crate::almacen::pruebas_comunes::{abrir, Carpeta};
use crate::almacen::recuperacion::candidatos_similares_entre;
use crate::almacen::{Almacen, IdMemoria, Opciones};
use crate::compat_js::ZonaHoraria;
use crate::config::Config;
use crate::demonio::sesiones::{Ambito, Origen};
use crate::json::{self, Valor};
use crate::reranker::proveedor::SinReranker;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::sync::Mutex;

const T0: i64 = 1_780_000_000_000;
const DIA: i64 = 86_400_000;

/// Un almacén con el reloj en la mano y una sesión de la que se elige proyecto, carpeta y programa.
struct Banco {
    base: Mutex<Almacen>,
    entorno: EntornoHerramientas,
    ahora: Cell<i64>,
    origen: RefCell<Origen>,
    ambito: RefCell<Ambito>,
    rearmado: Cell<bool>,
    carpeta: Carpeta,
}

impl Banco {
    fn nuevo() -> Banco {
        fijar_reloj(T0);
        let carpeta = Carpeta::nueva();
        let mut o = Opciones::nuevas(carpeta.fichero("memories.db"));
        o.reloj = reloj_del_arnes;
        let config = Config::desde_pares::<[(&str, &str); 0], &str, &str>([]);
        Banco {
            base: Mutex::new(Almacen::abrir(o).unwrap().0),
            entorno: EntornoHerramientas::nuevo(&config, None, None)
                .con_zona(ZonaHoraria::Fija { minutos: 0 }),
            ahora: Cell::new(T0),
            origen: RefCell::new(Origen {
                carpeta: None,
                cliente: Some("claude-code".into()),
            }),
            ambito: RefCell::new(Ambito::Proyecto("Taller".into())),
            rearmado: Cell::new(false),
            carpeta,
        }
    }

    fn a_las(&self, ms: i64) {
        fijar_reloj(ms);
        self.ahora.set(ms);
    }

    fn soy(&self, cliente: &str) {
        self.origen.borrow_mut().cliente = Some(cliente.into());
    }

    fn llamar(&self, h: Herramienta, args: &str) -> Respuesta {
        let existe = |_: &str| false;
        let mut cx = Contexto {
            base: &self.base,
            documentos: &EmbebedorSintetico,
            consultas: &EmbebedorSintetico,
            reranker: &SinReranker,
            colmena: &SinColmena,
            sesion: &SesionVacia,
            preferencias: &RepasoEnMemoria::nueva("S"),
            entorno: &self.entorno,
            ambito: &self.ambito.borrow(),
            origen: &self.origen.borrow(),
            presupuesto: &SinTope,
            existe: &existe,
            ahora: self.ahora.get(),
            efectos: Default::default(),
        };
        let r = ejecutar(h, &mut cx, Some(&json::leer(args).unwrap()));
        self.rearmado.set(cx.efectos.rearmar_reloj);
        r
    }

    /// La respuesta de una llamada que tiene que ir bien.
    fn bien(&self, args: &str) -> String {
        match self.llamar(Herramienta::Pending, args) {
            Respuesta::Texto(t) => t,
            Respuesta::Json(v) => json::escribir(&v).unwrap(),
            Respuesta::Error(e) => panic!("{args}: {e}"),
        }
    }

    /// El mensaje de una llamada que tiene que fallar.
    fn mal(&self, args: &str) -> String {
        match self.llamar(Herramienta::Pending, args) {
            Respuesta::Error(e) => e,
            r => panic!("{args}: no falló: {}", texto(r)),
        }
    }

    /// Apunta un pendiente (`resto`: más campos JSON) y da su id.
    fn apuntar(&self, accion: &str, resto: &str) -> i64 {
        let t = self.bien(&format!(r#"{{"op":"add","action":"{accion}"{resto}}}"#));
        assert!(t.contains("creada"), "{t}");
        let n: String = t[t.find('#').unwrap() + 1..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        n.parse().unwrap()
    }

    fn hecho(&self, id: i64) -> String {
        self.bien(&format!(
            r#"{{"op":"done","id":{id},"proof":"commit abc"}}"#
        ))
    }

    fn vivos(&self) -> Vec<Pendiente> {
        let ahora = self.ahora.get();
        self.base
            .lock()
            .unwrap()
            .leer(|l| listar_pendientes(l, None, ahora))
            .unwrap()
    }

    fn vivo(&self, id: i64) -> Option<Pendiente> {
        self.vivos().into_iter().find(|p| p.id == idm(id))
    }

    fn esperando(&self, id: i64) -> Option<IdMemoria> {
        self.vivo(id).unwrap().esperando_a
    }

    fn cerrado(&self, id: i64) -> bool {
        self.base
            .lock()
            .unwrap()
            .leer(|l| leer_cerrada(l, idm(id)))
            .unwrap()
            .is_some()
    }

    /// Lo que ya toca, como `(id, anterior, cierre)`.
    fn relevos(&self) -> Vec<(IdMemoria, IdMemoria, Cierre)> {
        self.base
            .lock()
            .unwrap()
            .leer(relevos)
            .unwrap()
            .into_iter()
            .map(|r| (r.id, r.anterior, r.cierre))
            .collect()
    }

    /// ¿Es el vector guardado de `id` exactamente el de `texto`?
    fn embebido_como(&self, id: i64, texto: &str) -> bool {
        let v = EmbebedorSintetico.vector_de_documento(texto).unwrap();
        let solo = HashSet::from([idm(id)]);
        !self
            .base
            .lock()
            .unwrap()
            .leer(|l| candidatos_similares_entre(l, &v, 1, &solo, 0.99999))
            .unwrap()
            .is_empty()
    }

    /// Ejecuta SQL por fuera, como otra conexión.
    fn sql(&self, sql: &'static str) {
        abrir(&self.carpeta.fichero("memories.db"))
            .ejecutar(sql)
            .unwrap();
    }
}

fn idm(id: i64) -> IdMemoria {
    IdMemoria::nuevo(id).unwrap()
}

fn texto(r: Respuesta) -> String {
    match r {
        Respuesta::Texto(t) | Respuesta::Error(t) => t,
        Respuesta::Json(v) => json::escribir(&v).unwrap(),
    }
}

// ── Cerrar y reabrir ──────────────────────────────────────────────────────────────────────────

#[test]
fn done_exige_una_prueba_de_una_linea_y_dice_como_darla() {
    let b = Banco::nuevo();
    let id = b.apuntar("enviar el informe", "");
    for prueba in ["", r#","proof":"   ""#, r#","proof":null"#] {
        let e = b.mal(&format!(r#"{{"op":"done","id":{id}{prueba}}}"#));
        assert_eq!(e, "pending done: falta `proof`: en una frase, qué demuestra que está hecho (commit, fichero, prueba o lo que dijo el usuario)");
    }
    let larga = "a".repeat(301);
    let e = b.mal(&format!(r#"{{"op":"done","id":{id},"proof":"{larga}"}}"#));
    assert!(e.contains("300"), "{e}");
    assert!(b.vivo(id).is_some());
    let justa = "a".repeat(300);
    b.bien(&format!(r#"{{"op":"done","id":{id},"proof":"{justa}"}}"#));
    assert!(b.vivo(id).is_none() && b.cerrado(id));
    // El motivo de un descarte es opcional.
    let otro = b.apuntar("comprar tornillos", "");
    b.bien(&format!(r#"{{"op":"cancel","id":{otro}}}"#));
    assert!(b.cerrado(otro));
}

#[test]
fn reabrir_devuelve_el_mismo_pendiente_revisado_ahora() {
    let b = Banco::nuevo();
    b.origen.borrow_mut().carpeta = Some("C:\\obras\\Taller".into());
    let id = b.apuntar(
        "revisar el despliegue",
        r#","detail":"en el servidor de pruebas","waits_for":"user","when":"salga la versión","cue_kind":"time","due_at":1780086400000,"wake":true"#,
    );
    let antes = b.vivo(id).unwrap();
    b.a_las(T0 + 1000);
    b.hecho(id);
    assert!(b.rearmado.get());
    b.a_las(T0 + 2000);
    b.soy("antigravity");
    let t = b.bien(&format!(r#"{{"op":"reopen","id":{id}}}"#));
    assert_eq!(
        t,
        format!("↩️ Pendiente #{id} otra vez en la lista: revisar el despliegue")
    );
    assert!(b.rearmado.get() && !b.cerrado(id));
    let esperado = Pendiente {
        revisada_en: Some(T0 + 2000),
        revisada_por: Some("antigravity".into()),
        ..antes
    };
    assert_eq!(b.vivo(id).unwrap(), esperado);
    assert_eq!(esperado.wake_origin.as_deref(), Some("usuario"));
    assert!(b.embebido_como(id, "revisar el despliegue. Cuando: salga la versión"));
    let e = b.mal(&format!(r#"{{"op":"reopen","id":{id}}}"#));
    assert!(e.contains("no está entre los cerrados"), "{e}");
}

#[test]
fn uno_vencido_mientras_estaba_cerrado_vuelve_vencido_y_sin_despertar() {
    let b = Banco::nuevo();
    let id = b.apuntar(
        "llamar al taller",
        r#","cue_kind":"time","due_at":1780086400000,"wake":true"#,
    );
    b.hecho(id);
    b.a_las(T0 + 2 * DIA);
    b.bien(&format!(r#"{{"op":"reopen","id":{id}}}"#));
    let p = b.vivo(id).unwrap();
    assert_eq!((p.due_at, p.wake_origin), (Some(T0 + DIA), None));
}

#[test]
fn si_ya_hay_otro_igual_no_se_reabre() {
    let b = Banco::nuevo();
    let id = b.apuntar("regar", "");
    b.hecho(id);
    let nuevo = b.apuntar("regar", "");
    assert_ne!(id, nuevo, "un id cerrado no se reutiliza");
    let e = b.mal(&format!(r#"{{"op":"reopen","id":{id}}}"#));
    assert!(e.contains(&format!("#{nuevo}")), "{e}");
    assert!(b.cerrado(id) && b.vivo(nuevo).is_some());
}

/// El pendiente está vivo o cerrado: un fallo a medias no lo deja en los dos sitios ni en ninguno, y
/// su vector sigue como estaba.
#[test]
fn un_fallo_a_medias_al_cerrar_o_reabrir_no_lo_pierde_ni_lo_duplica() {
    let b = Banco::nuevo();
    let id = b.apuntar("pintar la valla", "");
    b.sql(
        "CREATE TRIGGER falla BEFORE DELETE ON memories BEGIN SELECT RAISE(ABORT, 'a medias'); END",
    );
    b.mal(&format!(r#"{{"op":"done","id":{id},"proof":"x"}}"#));
    assert!(b.vivo(id).is_some() && !b.cerrado(id));
    assert!(b.embebido_como(id, "pintar la valla"));
    b.sql("DROP TRIGGER falla");
    b.hecho(id);
    b.sql("CREATE TRIGGER falla BEFORE DELETE ON pendientes_cerradas BEGIN SELECT RAISE(ABORT, 'a medias'); END");
    b.mal(&format!(r#"{{"op":"reopen","id":{id}}}"#));
    assert!(b.vivo(id).is_none() && b.cerrado(id));
    assert!(!b.embebido_como(id, "pintar la valla"));
    b.sql("DROP TRIGGER falla");
    b.bien(&format!(r#"{{"op":"reopen","id":{id}}}"#));
    assert!(b.vivo(id).is_some() && !b.cerrado(id));
}

#[test]
fn los_cerrados_hace_mas_de_medio_año_se_van_al_cerrar_otro() {
    let b = Banco::nuevo();
    let viejo = b.apuntar("tarea antigua", "");
    b.hecho(viejo);
    b.a_las(T0 + DIA);
    let menos = b.apuntar("tarea menos antigua", "");
    b.hecho(menos);
    b.a_las(T0 + 180 * DIA + 1);
    let hoy = b.apuntar("tarea de hoy", "");
    b.hecho(hoy);
    assert!(!b.cerrado(viejo) && b.cerrado(menos) && b.cerrado(hoy));
}

#[test]
fn un_cerrado_del_que_depende_uno_vivo_no_se_poda() {
    let b = Banco::nuevo();
    let primero = b.apuntar("primero", "");
    let segundo = b.apuntar("segundo", &format!(r#","after":{primero}"#));
    let tercero = b.apuntar("tercero", &format!(r#","after":{segundo}"#));
    let cuarto = b.apuntar("cuarto", &format!(r#","after":{tercero}"#));
    let suelto = b.apuntar("suelto", "");
    for id in [segundo, tercero, suelto] {
        b.bien(&format!(r#"{{"op":"cancel","id":{id}}}"#));
    }
    b.a_las(T0 + 181 * DIA);
    let hoy = b.apuntar("tarea de hoy", "");
    b.hecho(hoy);
    assert!(!b.cerrado(suelto));
    assert_eq!(b.esperando(cuarto), Some(idm(primero)));
    b.hecho(primero);
    assert_eq!(
        b.relevos(),
        [(idm(cuarto), idm(primero), Cierre::Hecho)],
        "y se sabe quién lo liberó"
    );
}

#[test]
fn uno_sustituido_no_es_de_los_que_esperan() {
    let b = Banco::nuevo();
    let primero = b.apuntar("primero", "");
    let viejo = b.apuntar("segundo", &format!(r#","after":{primero}"#));
    let nuevo = b.apuntar("segundo nuevo", &format!(r#","after":{primero}"#));
    assert_eq!((viejo, nuevo), (2, 3));
    b.sql("UPDATE memories SET superseded_by = 3 WHERE id = 2");
    let t = b.hecho(primero);
    assert!(
        t.contains(&format!("#{nuevo} · ")) && !t.contains(&format!("#{viejo} · ")),
        "{t}"
    );
}

#[test]
fn una_señal_de_limite_se_borra_sin_historico_y_no_sale_en_las_listas() {
    let b = Banco::nuevo();
    let v = EmbebedorSintetico
        .vector_de_documento("vuelve el uso")
        .unwrap();
    let limite = FijarLimite {
        sesion: "S1",
        project_scope: Some("Taller"),
        due_at: T0 + DIA,
        accion: "vuelve el uso",
        detalle: None,
    };
    let id = b
        .base
        .lock()
        .unwrap()
        .escribir(|t| fijar_limite(t, &limite, Some(&v)))
        .unwrap()
        .id;
    for op in [
        r#"{"op":"list","all":true}"#,
        r#"{"op":"review"}"#,
        r#"{"op":"review","all":true}"#,
    ] {
        let t = b.bien(op);
        assert!(t.starts_with("📋 No hay"), "{op}: {t}");
    }
    b.bien(&format!(r#"{{"op":"cancel","id":{id}}}"#));
    assert!(b.vivos().is_empty());
    assert!(b
        .bien(r#"{"op":"list","closed":true}"#)
        .starts_with("📋 No hay"));
}

/// Un cerrado no está en `memories`: nadie más tiene que saber de cerrados para no enseñarlo.
#[test]
fn un_cerrado_no_sale_en_el_recall_ni_en_las_estadisticas_el_mapa_o_los_listados() {
    let b = Banco::nuevo();
    let id = b.apuntar(
        "calibrar el horno grande",
        r#","detail":"con la sonda nueva""#,
    );
    let ver = |h: Herramienta, args: &str| texto(b.llamar(h, args));
    let recall = r#"{"query":"calibrar el horno grande","no_dedup":true}"#;
    assert!(ver(Herramienta::Recall, recall).contains("con la sonda nueva"));
    let stats_vivo = ver(Herramienta::Stats, r#"{"verbose":true}"#);
    b.hecho(id);
    for (h, args) in [
        (Herramienta::Recall, recall),
        (Herramienta::ListMemories, r#"{"include_superseded":true}"#),
        (Herramienta::Stats, r#"{"verbose":true}"#),
    ] {
        let t = ver(h, args);
        assert!(!t.contains("con la sonda nueva"), "{h:?}: {t}");
    }
    assert_ne!(ver(Herramienta::Stats, r#"{"verbose":true}"#), stats_vivo);
    let mapa = crate::mapa::obtener_mapa(
        &b.base,
        &Config::desde_pares::<[(&str, &str); 0], &str, &str>([]),
        &[],
    )
    .unwrap();
    assert!(!json::escribir(&mapa).unwrap().contains("calibrar"));
    let filas = b
        .base
        .lock()
        .unwrap()
        .leer(crate::almacen::estadisticas::contar_todas_las_filas)
        .unwrap();
    assert_eq!(filas, 0);
}

#[test]
fn forget_se_lleva_el_estado_y_no_deja_historico() {
    let b = Banco::nuevo();
    let id = b.apuntar("borrar esto", r#","when":"llueva""#);
    let r = b.llamar(Herramienta::Forget, &format!(r#"{{"id":{id}}}"#));
    assert!(!r.es_error());
    assert!(b.vivos().is_empty() && !b.cerrado(id));
    let c = abrir(&b.carpeta.fichero("memories.db"));
    let n = c
        .preparar("SELECT COUNT(*) FROM pendientes_estado")
        .unwrap()
        .una(&[], |f| f.entero(0))
        .unwrap();
    assert_eq!(n, Some(0));
}

// ── Lo que se embebe ──────────────────────────────────────────────────────────────────────────

#[test]
fn la_condicion_va_en_el_vector_y_sobrevive_a_todo_el_que_lo_recalcula() {
    let b = Banco::nuevo();
    let con = "publicar la guía. Cuando: salga la versión nueva";
    let id = b.apuntar(
        "publicar la guía",
        r#","when":"  salga  la versión\nnueva ""#,
    );
    assert!(b.embebido_como(id, con));
    assert!(!b.embebido_como(id, "publicar la guía"));
    // `repair` repone el vector que falte.
    b.sql("DELETE FROM memory_vectors_trigger");
    let r = b.llamar(Herramienta::Repair, "{}");
    assert!(!r.es_error(), "{}", texto(r));
    assert!(b.embebido_como(id, con), "repair");
    // Y el reindexado entero, que parte de cero.
    b.sql("DELETE FROM memory_vectors_trigger");
    let hechas = reindexar_corpus(
        &mut b.base.lock().unwrap(),
        &EmbebedorSintetico,
        &mut |_, _| {},
    );
    assert_eq!(hechas, Ok(1));
    assert!(b.embebido_como(id, con), "reindexar");
    // `correct` cambia el título y conserva la condición.
    let r = b.llamar(
        Herramienta::Correct,
        &format!(r#"{{"id":{id},"trigger":"publicar el manual"}}"#),
    );
    assert!(!r.es_error(), "{}", texto(r));
    assert!(b.embebido_como(id, "publicar el manual. Cuando: salga la versión nueva"));
    // `edit` que solo cambia la condición vuelve a embeber; quitarla deja el título.
    let t = b.bien(&format!(r#"{{"op":"edit","id":{id},"when":"avise Ana"}}"#));
    assert!(
        t.contains(r#""reembedded_trigger":true"#) && t.contains(r#"["when"]"#),
        "{t}"
    );
    assert!(b.embebido_como(id, "publicar el manual. Cuando: avise Ana"));
    b.bien(&format!(r#"{{"op":"edit","id":{id},"when":null}}"#));
    assert!(b.embebido_como(id, "publicar el manual"));
    assert_eq!(b.vivo(id).unwrap().condicion, None);
}

#[test]
fn el_recall_dice_que_falta_para_que_toque() {
    let b = Banco::nuevo();
    let antes = b.apuntar("montar la maqueta", "");
    let id = b.apuntar(
        "publicar la guía",
        &format!(r#","when":"salga la versión nueva","after":{antes}"#),
    );
    let ver = || {
        let r = r#"{"query":"publicar la guía cuando salga la versión nueva","no_dedup":true}"#;
        texto(b.llamar(Herramienta::Recall, r))
    };
    let con_todo = format!("→ cuando: salga la versión nueva · después de #{antes} · al cumplirla");
    assert!(ver().contains(&con_todo), "{}", ver());
    b.bien(&format!(
        r#"{{"op":"done","id":{antes},"proof":"montada"}}"#
    ));
    assert!(
        ver().contains("→ cuando: salga la versión nueva · al cumplirla"),
        "{}",
        ver()
    );
    b.bien(&format!(r#"{{"op":"edit","id":{id},"when":null}}"#));
    assert!(ver().contains("→ al cumplirla"), "{}", ver());
}

/// Con el esquema de solo texto, un programa mandaba «null» entre comillas y se guardaba tal cual.
#[test]
fn null_quita_la_condicion_y_el_anterior_venga_como_venga() {
    let b = Banco::nuevo();
    let antes = b.apuntar("montar la maqueta", "");
    for nulo in ["null", r#""null""#] {
        let id = b.apuntar(
            &format!("publicar la guía {}", nulo.len()),
            &format!(r#","when":"salga la versión","after":{antes}"#),
        );
        b.bien(&format!(
            r#"{{"op":"edit","id":{id},"when":{nulo},"after":{nulo}}}"#
        ));
        let vivo = b.vivo(id).unwrap();
        assert_eq!((vivo.condicion, vivo.despues_de), (None, None), "{nulo}");
    }
    // Lo que la descripción promete, el esquema lo admite: si no, el programa no puede mandarlo.
    let catalogo = crate::demonio::herramientas::lista().unwrap();
    let pending = catalogo
        .iter()
        .find(|t| t.campo("name").and_then(Valor::como_texto) == Some("pending"))
        .unwrap();
    for campo in ["when", "after"] {
        let tipos = pending
            .campo("inputSchema")
            .and_then(|e| e.campo("properties"))
            .and_then(|p| p.campo(campo))
            .and_then(|c| c.campo("type"))
            .and_then(Valor::como_lista)
            .unwrap_or_default();
        assert!(
            tipos.iter().any(|t| t.como_texto() == Some("null")),
            "{campo}"
        );
    }
}

#[test]
fn la_condicion_se_acota_y_se_valida() {
    let b = Banco::nuevo();
    for (cuando, motivo) in [
        ("\"  \"".to_string(), "vacía"),
        (format!("\"{}\"", "a".repeat(151)), "150"),
        ("3".to_string(), "when"),
    ] {
        let e = b.mal(&format!(r#"{{"op":"add","action":"x","when":{cuando}}}"#));
        assert!(e.starts_with("pending add: ") && e.contains(motivo), "{e}");
    }
    assert!(b.vivos().is_empty());
    let e = b.mal(r#"{"op":"add","action":"x","waits_for":"nadie"}"#);
    assert!(e.contains("waits_for"), "{e}");
}

// ── Repetidos ─────────────────────────────────────────────────────────────────────────────────

#[test]
fn un_parecido_del_mismo_proyecto_no_se_apunta_y_dice_cual_es() {
    let b = Banco::nuevo();
    let id = b.apuntar("actualizar el plugin de envíos de la tienda grande", "");
    let otra = r#""action":"actualizar el plugin de envíos de la tienda grande ya""#;
    let t = b.bien(&format!(r#"{{"op":"add",{otra}}}"#));
    assert_eq!(t, format!("📋 No se ha apuntado: ya hay uno parecido: #{id} «actualizar el plugin de envíos de la tienda grande». Si es el mismo, actualízalo con `edit`; si es otro, repite con `force: true`."));
    assert_eq!(b.vivos().len(), 1);
    // En otro proyecto no estorba, y «sin proyecto» es un proyecto más.
    b.bien(&format!(r#"{{"op":"add",{otra},"project_scope":"Web"}}"#));
    *b.ambito.borrow_mut() = Ambito::SinProyecto;
    b.bien(&format!(r#"{{"op":"add",{otra},"detail":"sin proyecto"}}"#));
    assert_eq!(b.vivos().len(), 3);
    *b.ambito.borrow_mut() = Ambito::Proyecto("TALLER".into());
    let t = b.bien(&format!(
        r#"{{"op":"add",{otra},"detail":"otro","force":true}}"#
    ));
    assert!(t.contains("creada") && b.vivos().len() == 4, "{t}");
    // Uno cerrado no cuenta.
    for p in b.vivos() {
        b.hecho(p.id.valor());
    }
    b.apuntar("actualizar el plugin de envíos de la tienda grande", "");
}

#[test]
fn compartir_condicion_no_es_repetir_y_tener_condicion_no_esconde_un_repetido() {
    let b = Banco::nuevo();
    let cuando = r#","when":"el lunes a las 9 en la 2 de la 5 si no va la 3 ni la 4 y ya se ha ido el 7 al 8 con lo de la 6 y el 1 o el 10""#;
    b.apuntar("avisar", cuando);
    b.apuntar("cobrar", cuando);
    let t = b.bien(r#"{"op":"add","action":"Avisar","detail":"por carta"}"#);
    assert!(t.contains("ya hay uno parecido"), "{t}");
    // El mismo título y detalle con otra condición no se pierde en silencio.
    let t = b.bien(r#"{"op":"add","action":"cobrar","when":"acabe el año"}"#);
    assert!(t.contains("con otra condición"), "{t}");
    let t = b.bien(&format!(r#"{{"op":"add","action":"cobrar"{cuando}}}"#));
    assert!(t.contains("ya existía") && !t.contains("Díselo"), "{t}");
    assert_eq!(b.vivos().len(), 2);
}

// ── Revisar y posponer ────────────────────────────────────────────────────────────────────────

#[test]
fn edit_con_solo_el_id_consta_como_revisado_y_pone_a_cero_las_veces_dicho() {
    let b = Banco::nuevo();
    let id = b.apuntar("ordenar el almacén", "");
    b.sql("UPDATE pendientes_estado SET veces_dicha = 3");
    b.origen.borrow_mut().carpeta = Some("C:\\obras\\Taller".into());
    b.sql("INSERT OR IGNORE INTO pendientes_estado (memory_id, veces_dicha) SELECT id, 3 FROM memories");
    let antes = b.vivo(id).unwrap();
    assert_eq!(antes.veces_dicha, 3);
    b.a_las(T0 + 5000);
    b.soy("antigravity");
    let t = b.bien(&format!(r#"{{"op":"edit","id":{id}}}"#));
    assert!(
        t.contains(r#""updated":false"#) && t.contains(r#""reviewed":true"#),
        "{t}"
    );
    let p = b.vivo(id).unwrap();
    assert_eq!((p.veces_dicha, p.revisada_en), (0, Some(T0 + 5000)));
    assert_eq!(p.revisada_por.as_deref(), Some("antigravity"));
    assert_eq!(p.carpeta_origen.as_deref(), Some("C:\\obras\\Taller"));
    assert_eq!(p.updated_at, antes.updated_at, "revisar no es cambiarlo");
    // La carpeta de donde salió no la pisa quien lo revisa desde otra.
    b.origen.borrow_mut().carpeta = Some("C:\\otra".into());
    let t = b.bien(&format!(r#"{{"op":"edit","id":{id},"waits_for":"user"}}"#));
    assert!(t.contains(r#"["waits_for"]"#), "{t}");
    let p = b.vivo(id).unwrap();
    assert_eq!(p.carpeta_origen.as_deref(), Some("C:\\obras\\Taller"));
    assert_eq!(p.espera, Espera::Usuario);
}

#[test]
fn snooze_exige_una_fecha_futura_de_dos_años_como_mucho_y_cuenta_como_revisar() {
    let b = Banco::nuevo();
    let id = b.apuntar("cambiar el filtro", "");
    let pide = |hasta: i64| format!(r#"{{"op":"snooze","id":{id},"until":{hasta}}}"#);
    assert!(b
        .mal(&format!(r#"{{"op":"snooze","id":{id}}}"#))
        .contains("until"));
    assert!(b.mal(&pide(T0)).contains("futura"));
    assert!(b.mal(&pide(T0 + 732 * DIA)).contains("dos años"));
    assert_eq!(b.vivo(id).unwrap().pospuesta_hasta, None);
    b.bien(&pide(T0 + 731 * DIA));
    let t = b.bien(&pide(T0 + DIA));
    assert_eq!(
        t,
        format!("⏸ Pendiente #{id} pospuesta hasta 2026-05-29 20:26: cambiar el filtro")
    );
    let p = b.vivo(id).unwrap();
    assert_eq!(
        (p.pospuesta_hasta, p.revisada_en),
        (Some(T0 + DIA), Some(T0))
    );
    assert!(p.pospuesta_en(T0) && !p.pospuesta_en(T0 + DIA));
}

// ── Después de otro ───────────────────────────────────────────────────────────────────────────

#[test]
fn el_relevo_se_dice_al_cerrar_y_se_deshace_al_reabrir() {
    let b = Banco::nuevo();
    let a = b.apuntar("compilar", "");
    let c = b.apuntar(
        "probar en Linux",
        &format!(r#","after":{a},"when":"haya máquina""#),
    );
    assert_eq!(b.vivo(c).unwrap().situacion(), Situacion::EnEspera(idm(a)));
    let t = b.hecho(a);
    assert!(
        t.ends_with(&format!(
            "\nAhora toca: #{c} · probar en Linux (cuando: haya máquina)."
        )),
        "{t}"
    );
    assert_eq!(b.vivo(c).unwrap().situacion(), Situacion::ConCondicion);
    let t = b.bien(&format!(r#"{{"op":"reopen","id":{a}}}"#));
    assert!(
        t.contains(&format!("Vuelven a esperar a este: #{c}")),
        "{t}"
    );
    assert_eq!(b.esperando(c), Some(idm(a)));
    let t = b.bien(&format!(r#"{{"op":"cancel","id":{a}}}"#));
    assert!(
        t.contains(&format!("Dependía de este: #{c}")) && t.contains("Decide si sigue teniendo"),
        "{t}"
    );
    b.bien(&format!(r#"{{"op":"edit","id":{c},"after":null}}"#));
    assert_eq!(b.vivo(c).unwrap().despues_de, None);
}

#[test]
fn la_espera_atraviesa_a_los_descartados_y_acaba_en_los_hechos() {
    let b = Banco::nuevo();
    let a = b.apuntar("primero", "");
    let m = b.apuntar("segundo", &format!(r#","after":{a}"#));
    let z = b.apuntar("tercero", &format!(r#","after":{m}"#));
    b.bien(&format!(r#"{{"op":"cancel","id":{m}}}"#));
    assert_eq!(
        b.esperando(z),
        Some(idm(a)),
        "pasa al que esperaba el descartado"
    );
    assert_eq!(
        b.vivo(z).unwrap().despues_de,
        Some(idm(m)),
        "no se reescribe"
    );
    let t = b.hecho(a);
    assert!(t.contains(&format!("Ahora toca: #{z}")), "{t}");
    assert_eq!(b.esperando(z), None);
    // Con el del medio HECHO no se espera al primero aunque vuelva.
    b.bien(&format!(r#"{{"op":"reopen","id":{a}}}"#));
    b.bien(&format!(r#"{{"op":"reopen","id":{m}}}"#));
    assert_eq!(b.esperando(z), Some(idm(m)));
    b.hecho(m);
    assert_eq!(b.esperando(z), None);
}

#[test]
fn after_rechaza_lo_que_no_esta_vivo_a_si_mismo_y_los_circulos_tambien_por_los_cerrados() {
    let b = Banco::nuevo();
    let memoria = b
        .base
        .lock()
        .unwrap()
        .escribir(|t| crate::almacen::preferencias::guardar_preferencia(t, "x", "y"))
        .unwrap()
        .id;
    for no_vale in [memoria.valor(), 999] {
        let e = b.mal(&format!(r#"{{"op":"add","action":"q","after":{no_vale}}}"#));
        assert!(e.contains("no hay ningún pendiente vivo"), "{e}");
    }
    let a = b.apuntar("primero", "");
    let m = b.apuntar("segundo", &format!(r#","after":{a}"#));
    let z = b.apuntar("tercero", &format!(r#","after":{m}"#));
    let tras = |id: i64, otro: i64| format!(r#"{{"op":"edit","id":{id},"after":{otro}}}"#);
    assert!(b.mal(&tras(a, a)).contains("sí mismo"));
    assert!(b.mal(&tras(a, z)).contains("círculo"));
    // Cerrar el del medio no abre la puerta: al reabrirlo se cerraría el círculo.
    b.hecho(m);
    assert!(b.mal(&tras(a, z)).contains("círculo"));
    assert!(b.mal(&tras(a, m)).contains("no hay ningún pendiente vivo"));
    assert_eq!(b.vivo(a).unwrap().despues_de, None);
}

#[test]
fn ya_toca_se_deduce_del_ultimo_cierre_y_de_la_ultima_vez_que_se_dijo() {
    let b = Banco::nuevo();
    let a = b.apuntar("primero", "");
    let m = b.apuntar("segundo", &format!(r#","after":{a}"#));
    let z = b.apuntar("tercero", &format!(r#","after":{m}"#));
    b.apuntar("suelto", "");
    assert_eq!(b.relevos(), []);
    b.a_las(T0 + 10);
    b.bien(&format!(r#"{{"op":"cancel","id":{m}}}"#));
    assert_eq!(b.relevos(), [], "sigue esperando al primero");
    b.a_las(T0 + 20);
    b.hecho(a);
    assert_eq!(b.relevos(), [(idm(z), idm(a), Cierre::Hecho)]);
    // Dicho después del cierre, ya no es noticia; dicho antes, sí.
    b.sql("UPDATE pendientes_estado SET dicha_en = 1780000000020");
    assert_eq!(b.relevos(), []);
    b.sql("UPDATE pendientes_estado SET dicha_en = 1780000000019");
    assert_eq!(b.relevos().len(), 1);
    // Lo que lo libera es el último cierre, no el del final de la cadena.
    b.bien(&format!(r#"{{"op":"reopen","id":{m}}}"#));
    assert_eq!(b.relevos().len(), 1, "ahora el que toca es el segundo");
    assert_eq!(b.relevos()[0].0, idm(m));
    b.a_las(T0 + 30);
    b.bien(&format!(r#"{{"op":"cancel","id":{m}}}"#));
    assert_eq!(b.relevos(), [(idm(z), idm(m), Cierre::Descartado)]);
}

// ── Las listas ────────────────────────────────────────────────────────────────────────────────

#[test]
fn list_enseña_lo_cercano_a_la_carpeta_con_lo_que_no_toca_al_final() {
    let b = Banco::nuevo();
    std::fs::create_dir_all(b.carpeta.fichero("Taller/Motor")).unwrap();
    let taller = b.carpeta.fichero("Taller");
    b.origen.borrow_mut().carpeta = Some(taller.to_string_lossy().into_owned());
    let pospuesto = b.apuntar("asunto pospuesto", "");
    b.bien(&format!(
        r#"{{"op":"snooze","id":{pospuesto},"until":{}}}"#,
        T0 + DIA
    ));
    let motor = b.apuntar("asunto del motor", r#","project_scope":"Motor""#);
    let espera = b.apuntar("asunto que espera", &format!(r#","after":{motor}"#));
    b.a_las(T0 + 1);
    let web = b.apuntar("asunto de la web", r#","project_scope":"Web""#);
    let propio = b.apuntar("asunto propio", r#","detail":"su detalle","when":"llueva""#);
    let t = b.bien(r#"{"op":"list"}"#);
    let sitio = |id: i64| t.find(&format!("#{id} · "));
    assert!(
        sitio(propio) < sitio(espera) && sitio(motor) < sitio(espera),
        "{t}"
    );
    assert!(
        sitio(espera).is_some() && sitio(espera) < sitio(pospuesto),
        "{t}"
    );
    assert_eq!(sitio(web), None, "{t}");
    for trozo in [
        "↳ su detalle",
        "↳ cuando: llueva",
        "«Motor»",
        &format!("⏭ después de #{motor}"),
        "⏸ pospuesta hasta 2026-05-29 20:26",
        "apuntado por claude-code",
        "(+1 en otros proyectos",
    ] {
        assert!(t.contains(trozo), "{trozo}: {t}");
    }
    // Con todos: por proyecto, solo id y título.
    let t = b.bien(r#"{"op":"list","all":true}"#);
    assert!(t.contains(&format!("#{web} · asunto de la web")), "{t}");
    assert!(!t.contains("«") && !t.contains("↳"), "{t}");
    // Pedir un proyecto manda sobre la carpeta.
    let t = b.bien(r#"{"op":"list","project_scope":"Web"}"#);
    assert!(
        t.contains("asunto de la web") && !t.contains("asunto propio"),
        "{t}"
    );
}

#[test]
fn los_cerrados_dicen_como_quien_y_con_que_prueba() {
    let b = Banco::nuevo();
    let uno = b.apuntar("enviar", "");
    b.soy("antigravity");
    b.hecho(uno);
    b.a_las(T0 + 1);
    let dos = b.apuntar("llamar", "");
    b.bien(&format!(
        r#"{{"op":"cancel","id":{dos},"proof":"ya llamó él","generated_by_client":"usuario"}}"#
    ));
    let t = b.bien(r#"{"op":"list","closed":true}"#);
    let lineas: Vec<&str> = t.lines().skip(1).collect();
    assert_eq!(
        lineas,
        [
            format!(
                "#{dos} · descartado el 2026-05-28 20:26 · cerrado por usuario · «Taller» · llamar"
            )
            .as_str(),
            "↳ ya llamó él",
            format!(
                "#{uno} · hecho el 2026-05-28 20:26 · cerrado por antigravity · «Taller» · enviar"
            )
            .as_str(),
            "↳ commit abc",
        ]
    );
}

#[test]
fn quien_apunta_es_lo_que_dice_la_llamada_o_el_canal_y_si_no_se_sabe_no_se_inventa() {
    let b = Banco::nuevo();
    let canal = b.apuntar("uno", "");
    let dicho = b.apuntar(
        "dos",
        r#","generated_by_client":"cursor","generated_by_model":"m-1""#,
    );
    b.origen.borrow_mut().cliente = None;
    let nadie = b.apuntar("tres", "");
    let de = |id: i64| {
        let p = b.vivo(id).unwrap();
        (p.generated_by_client, p.generated_by_model)
    };
    assert_eq!(de(canal), (Some("claude-code".into()), None));
    assert_eq!(de(dicho), (Some("cursor".into()), Some("m-1".into())));
    assert_eq!(de(nadie), (None, None));
}

#[test]
fn review_da_de_diez_en_diez_lo_menos_revisado_y_mas_antiguo_primero() {
    let b = Banco::nuevo();
    let mut ids = Vec::new();
    for i in 0..12 {
        b.a_las(T0 + i);
        ids.push(b.apuntar(&format!("asunto{i}"), ""));
    }
    let ajeno = b.apuntar("ajeno", r#","project_scope":"Web""#);
    let espera = b.apuntar("en espera", &format!(r#","after":{ajeno}"#));
    b.a_las(T0 + DIA);
    b.bien(&format!(r#"{{"op":"edit","id":{}}}"#, ids[0]));
    let t = b.bien(r#"{"op":"review"}"#);
    assert!(t.starts_with("🔎 REPASO DE PENDIENTES (10 de 12)"), "{t}");
    assert!(
        !t.contains(&format!("#{} · ", ids[0])) && !t.contains("ajeno"),
        "{t}"
    );
    assert!(t.find("asunto1\n") < t.find("asunto10\n"), "{t}");
    // Repasados esos diez, salen los que faltaban; el que espera a otro, solo si se piden todos.
    for id in &ids[1..11] {
        b.bien(&format!(r#"{{"op":"edit","id":{id}}}"#));
    }
    let t = b.bien(r#"{"op":"review"}"#);
    assert!(t.contains(&format!("#{} · ", ids[11])), "{t}");
    assert!(!t.contains(&format!("#{espera} · ")), "{t}");
    let t = b.bien(r#"{"op":"review","all":true}"#);
    assert!(t.contains(&format!("⏭ después de #{ajeno}")), "{t}");
    let t = b.bien(r#"{"op":"review","project_scope":"Web"}"#);
    assert!(t.contains("(1 de 1)") && t.contains("ajeno"), "{t}");
    assert!(b
        .bien(r#"{"op":"review","all":true}"#)
        .contains("(10 de 14)"));
}

/// Lo que se ofrece repasar es lo primero que se enseña: uno revisado hace mucho va delante de otro
/// que nadie ha revisado pero es de ayer.
#[test]
fn review_empieza_por_los_atrasados_y_calla_los_que_hoy_no_tocan() {
    let b = Banco::nuevo();
    let atrasado = b.apuntar("atrasado", "");
    let pospuesto = b.apuntar("pospuesto", "");
    b.bien(&format!(r#"{{"op":"edit","id":{atrasado}}}"#));
    b.a_las(T0 + 40 * DIA);
    let nuevo = b.apuntar("nuevo", "");
    let hasta = T0 + 50 * DIA;
    b.bien(&format!(
        r#"{{"op":"snooze","id":{pospuesto},"until":{hasta}}}"#
    ));
    b.apuntar(
        "con hora",
        &format!(r#","cue_kind":"time","due_at":{hasta}"#),
    );
    let t = b.bien(r#"{"op":"review"}"#);
    assert!(t.contains("(2 de 2)"), "{t}");
    assert!(
        t.find(&format!("#{atrasado} · ")) < t.find(&format!("#{nuevo} · ")),
        "{t}"
    );
}

#[test]
fn tras_unir_dos_nombres_las_herramientas_llevan_el_viejo_al_nuevo() {
    use crate::almacen::nombres_proyecto::unir;
    let banco = Banco::nuevo();
    banco
        .base
        .lock()
        .unwrap()
        .escribir(|t| unir(t, "Cajón", "Suite"))
        .unwrap();
    let pedir = |h: Herramienta, args: &str| -> String {
        match banco.llamar(h, args) {
            Respuesta::Error(e) => panic!("{args}: {e}"),
            r => texto(r),
        }
    };
    let proyecto_de = |trigger: &str| -> Option<String> {
        let filtro = FiltrosListado::default();
        banco
            .base
            .lock()
            .unwrap()
            .leer(|l| listar_memorias(l, &filtro))
            .unwrap()
            .into_iter()
            .find(|f| f.trigger == trigger)
            .and_then(|f| f.project_scope)
    };

    pedir(
        Herramienta::Remember,
        r#"{"trigger":"Al compilar el panel","lesson":"Primero las dependencias","evidence":"prueba","project_scope":"cajon","force":true}"#,
    );
    assert_eq!(
        proyecto_de("Al compilar el panel").as_deref(),
        Some("Suite")
    );
    let id = banco.apuntar("Revisar el panel", r#","project_scope":"CAJÓN""#);
    assert_eq!(
        banco.vivo(id).unwrap().project_scope.as_deref(),
        Some("Suite")
    );

    pedir(
        Herramienta::Remember,
        r#"{"trigger":"Antes de publicar","lesson":"Pasar la batería","evidence":"prueba","project_scope":"Panel","force":true}"#,
    );
    let ligera = banco
        .base
        .lock()
        .unwrap()
        .leer(|l| listar_memorias(l, &FiltrosListado::default()))
        .unwrap()
        .into_iter()
        .find(|f| f.trigger == "Antes de publicar")
        .unwrap();
    pedir(
        Herramienta::Correct,
        &format!(r#"{{"id":{},"project_scope":"Cajón"}}"#, ligera.id),
    );
    assert_eq!(proyecto_de("Antes de publicar").as_deref(), Some("Suite"));

    let lista = pedir(
        Herramienta::Pending,
        r#"{"op":"list","project_scope":"cajón"}"#,
    );
    // Sin resultados se listarían igual, como de otro proyecto.
    assert!(
        lista.contains("Revisar el panel") && !lista.contains("OTROS proyectos"),
        "{lista}"
    );
    // Se busca la lección y no el disparador: una respuesta vacía repite la consulta.
    for (h, args, esperado) in [
        (
            Herramienta::ListMemories,
            r#"{"project_scope":"Cajón"}"#,
            "Al compilar el panel",
        ),
        (
            Herramienta::Recall,
            r#"{"query":"Al compilar el panel","project_scope":"Cajón","threshold":0}"#,
            "Primero las dependencias",
        ),
    ] {
        let r = pedir(h, args);
        assert!(r.contains(esperado), "{args}: {r}");
    }
}

#[test]
fn una_sesion_con_el_nombre_viejo_lista_y_repasa_lo_del_nuevo() {
    use crate::almacen::nombres_proyecto::unir;
    let banco = Banco::nuevo();
    banco.apuntar("Revisar el panel", r#","project_scope":"Suite""#);
    *banco.ambito.borrow_mut() = Ambito::Proyecto("Cajón".into());
    let listar = r#"{"op":"list"}"#;
    let repasar = r#"{"op":"review","all":false}"#;
    assert!(!banco.bien(listar).starts_with("📋 #"));
    banco
        .base
        .lock()
        .unwrap()
        .escribir(|t| unir(t, "Cajón", "Suite"))
        .unwrap();
    for args in [listar, repasar] {
        let r = banco.bien(args);
        assert!(r.contains("Revisar el panel"), "{args}: {r}");
        assert!(!r.contains("OTROS proyectos"), "{args}: {r}");
    }
}
