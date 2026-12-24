//! Pruebas del flujo del relevo ([`super::flujo`]): el relevo entero con mundos inyectados (demonios,
//! procesos, arranque e instalación de juguete), sin tocar el sistema real. Viven aparte para que
//! la secuencia no comparta fichero con sus mil líneas de pruebas.

use super::flujo::*;
use super::marca;
use super::parada::{Demonio, Tiempos};
use super::procesos::pruebas::{guion, proceso};
use super::procesos::Procesos;
use super::sello;
use crate::actualizador::cerrojo;
use crate::almacen::pruebas_comunes::Carpeta;
use crate::cifra::Huella;
use crate::instalador::consola::Consola;
use crate::instalador::primera::{self, Instalado};
use crate::instalador::rastro_node::BaseEnCliente;
use crate::proceso::{Proceso, ProcesoConOrden};
use crate::relevo::base::pruebas::{base_de_node, contar};
use crate::relevo::hallazgo::pruebas::fabricar;
use crate::rutas::instalacion;
use crate::servicio::consola::Montaje;
use crate::servicio::doble::SistemaFalso;
use crate::servicio::{crear, Definicion, OrdenLanzada, PlataformaServicio};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

/// Demonio de juguete (de Node o de la instalación nueva): no toca ninguna tubería. Anota los
/// cierres pedidos y se comporta como se le configure (obedece, ignora o es relanzado tras
/// cerrarse).
struct DemonioFalso {
    vivo: Cell<bool>,
    obedece: bool,
    /// Tras el cierre, en qué consulta «resucita» (un gestor de arranque que lo relanza).
    revive_en: Option<u32>,
    cierres: Cell<u32>,
    consultas_tras_cierre: Cell<u32>,
    /// Resucita en cuanto existe este fichero: un cliente que lo lanza a demanda MIENTRAS se
    /// copia el corpus (la vigilancia previa a la copia no lo ve).
    revive_con: Option<PathBuf>,
    /// ¿Estaba la marca puesta cuando se le pidió el cierre (antes de copiar nada)?
    marca_al_cerrar: Cell<bool>,
    /// Diario compartido con [`ProcesosFalsos`]: anota «cierre» al pedírselo, para comprobar
    /// el orden respecto a los procesos de escucha terminados.
    diario: Option<Rc<RefCell<Vec<String>>>>,
    /// Su proceso en la lista de [`ProcesosFalsos`]: sale de ella cuando obedece el cierre.
    proceso: Option<(Lista, u32)>,
    /// ¿Le habría negado el arranque a un cliente el cerrojo de su instalación cuando se le pidió
    /// el cierre? (el relevo debe tenerlo tomado ANTES de parar el demonio de la nueva).
    cerrojo_al_cerrar: Cell<bool>,
    /// Lo que pasa en el mundo al pedirle el cierre (una vez).
    al_cerrar: RefCell<Option<Box<dyn FnOnce()>>>,
}

/// La lista de procesos de juguete, compartida entre [`ProcesosFalsos`] y el demonio que vive en
/// ella. `None` = no se pueden enumerar.
type Lista = Rc<RefCell<Option<Vec<ProcesoConOrden>>>>;

impl DemonioFalso {
    fn nuevo(vivo: bool, obedece: bool, revive_en: Option<u32>) -> Self {
        DemonioFalso {
            vivo: Cell::new(vivo),
            obedece,
            revive_en,
            cierres: Cell::new(0),
            consultas_tras_cierre: Cell::new(0),
            revive_con: None,
            marca_al_cerrar: Cell::new(false),
            diario: None,
            proceso: None,
            cerrojo_al_cerrar: Cell::new(false),
            al_cerrar: RefCell::new(None),
        }
    }
}

/// Procesos de juguete: no toca ningún proceso real. Lista lo que se le da y «termina» a todos
/// salvo a los `tercos` (que siguen en la lista), anotándolo en su diario.
struct ProcesosFalsos {
    /// `None` = no se pueden enumerar.
    lista: Lista,
    tercos: Vec<u32>,
    diario: Rc<RefCell<Vec<String>>>,
    /// Aparece este proceso (una vez) en cuanto existe el fichero: una sesión que lanza un oído o
    /// un cliente a mitad del relevo.
    aparece_con: RefCell<Option<(PathBuf, ProcesoConOrden)>>,
    /// Aparece este proceso en cuanto se llama a la primera instalación (un cliente abierto que
    /// relanza algo mientras se instala).
    aparece_al_instalar: RefCell<Option<ProcesoConOrden>>,
    /// Cuántas veces se han listado los procesos: en Windows cada listado real cuesta segundos.
    listados: Cell<u32>,
    /// Los ancestros de este proceso (la terminal desde la que se lanzó el relevo).
    ancestros: Vec<u32>,
}

impl ProcesosFalsos {
    fn con(lista: Option<Vec<ProcesoConOrden>>) -> Self {
        ProcesosFalsos {
            lista: Rc::new(RefCell::new(lista)),
            tercos: Vec::new(),
            diario: Rc::default(),
            aparece_con: RefCell::new(None),
            aparece_al_instalar: RefCell::new(None),
            listados: Cell::new(0),
            ancestros: Vec::new(),
        }
    }

    fn anadir(&self, p: ProcesoConOrden) {
        if let Some(l) = self.lista.borrow_mut().as_mut() {
            l.push(p);
        }
    }

    /// Sin ningún proceso de escucha: el relevo de siempre.
    fn ninguno() -> Self {
        Self::con(Some(Vec::new()))
    }

    fn terminados(&self) -> Vec<String> {
        self.diario
            .borrow()
            .iter()
            .filter(|n| n.starts_with("terminar"))
            .cloned()
            .collect()
    }
}

impl Procesos for ProcesosFalsos {
    fn listar(&self) -> Result<Vec<ProcesoConOrden>, String> {
        self.listados.set(self.listados.get() + 1);
        let llega = {
            let a = self.aparece_con.borrow();
            a.as_ref().is_some_and(|(f, _)| f.exists())
        };
        if llega {
            if let Some((_, p)) = self.aparece_con.borrow_mut().take() {
                self.anadir(p);
            }
        }
        self.lista
            .borrow()
            .clone()
            .ok_or_else(|| "el listado simulado no responde".to_string())
    }
    fn ancestros_propios(&self) -> Vec<u32> {
        self.ancestros.clone()
    }
    fn terminar(&self, p: Proceso) -> bool {
        self.diario.borrow_mut().push(format!("terminar {}", p.pid));
        if self.tercos.contains(&p.pid) {
            return false;
        }
        if let Some(l) = self.lista.borrow_mut().as_mut() {
            l.retain(|x| x.proceso.pid != p.pid);
        }
        true
    }
}

impl Demonio for DemonioFalso {
    fn sigue_vivo(&self, _raiz: &Path, _base: &Path) -> bool {
        if self.revive_con.as_deref().is_some_and(Path::exists) {
            self.vivo.set(true);
        }
        if self.cierres.get() > 0 {
            let c = self.consultas_tras_cierre.get() + 1;
            self.consultas_tras_cierre.set(c);
            if self.revive_en == Some(c) {
                self.vivo.set(true);
            }
        }
        self.vivo.get()
    }
    fn pedir_cierre(&self, raiz: &Path, _base: &Path) -> bool {
        self.marca_al_cerrar.set(marca::ruta_en(raiz).exists());
        self.cerrojo_al_cerrar
            .set(crate::tuberia::arranque::permiso_de_arranque(raiz).is_err());
        if let Some(f) = self.al_cerrar.borrow_mut().take() {
            f();
        }
        if let Some(d) = &self.diario {
            d.borrow_mut().push("cierre".to_string());
        }
        self.cierres.set(self.cierres.get() + 1);
        if self.obedece {
            self.vivo.set(false);
            if let Some((lista, pid)) = &self.proceso {
                if let Some(l) = lista.borrow_mut().as_mut() {
                    l.retain(|p| p.proceso.pid != *pid);
                }
            }
        }
        true
    }
}

/// Plazos de prueba: la espera real no aporta nada.
const TIEMPOS: Tiempos = Tiempos {
    parada: Duration::from_millis(60),
    sondeo: Duration::from_millis(2),
    vigilancia: Duration::from_millis(30),
    vigilancia_con_arranque: Duration::from_millis(30),
};

/// Instalación de Node de juguete: clon mínimo, `.env`, corpus de 4 memorias, dos GGUF falsos
/// con su cabecera, identidad de la Colmena y un residuo que no debe viajar.
fn nodo_de_juguete(c: &Carpeta) -> PathBuf {
    let nodo = c.fichero("nodo");
    fabricar(&nodo, "4.23.0");
    let datos = nodo.join("data");
    std::fs::create_dir_all(datos.join("models")).unwrap();
    base_de_node(&datos.join("memories.db"), 4);
    for m in [
        "Qwen3-Embedding-0.6B-Q8_0.gguf",
        "bge-reranker-v2-m3-Q8_0.gguf",
    ] {
        std::fs::write(
            datos.join("models").join(m),
            [b"GGUF".as_slice(), &[3u8; 5000]].concat(),
        )
        .unwrap();
    }
    std::fs::write(datos.join("hive-identity.json"), "{\"id\":\"n1\"}").unwrap();
    std::fs::write(datos.join("daemon.token"), "no-debe-viajar").unwrap();
    // La ruta del modelo como la dejaría `use-embedder`: absoluta y dentro de la instalación.
    let modelo = datos.join("models").join("Qwen3-Embedding-0.6B-Q8_0.gguf");
    std::fs::write(
        nodo.join(".env"),
        format!(
            "GEMINI_API_KEY=clave
ENGRAM_QWEN_GGUF={}
",
            modelo.display()
        ),
    )
    .unwrap();
    nodo
}

/// Huella de cada fichero del árbol: la prueba de que una carpeta no cambió ni en un byte.
fn arbol(dir: &Path) -> BTreeMap<String, (u64, Huella)> {
    fn rec(base: &Path, dir: &Path, salida: &mut BTreeMap<String, (u64, Huella)>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                rec(base, &p, salida);
            } else {
                let rel = p
                    .strip_prefix(base)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                salida.insert(
                    rel,
                    (
                        std::fs::metadata(&p).unwrap().len(),
                        Huella::de_fichero(&p).unwrap(),
                    ),
                );
            }
        }
    }
    let mut s = BTreeMap::new();
    rec(dir, dir, &mut s);
    s
}

/// La orden `engram <resto>` de juguete: el nombre a secas o la ruta completa del `bin/` de `destino`.
fn orden_de_prueba(completa: bool, destino: &Path, resto: &str) -> String {
    if completa {
        format!("{} {resto}", destino.join("bin").join("engram").display())
    } else {
        format!("engram {resto}")
    }
}

struct Banco {
    c: Carpeta,
    nodo: PathBuf,
    destino: PathBuf,
    llamadas: Rc<RefCell<Vec<bool>>>,
    notas: Rc<RefCell<Vec<String>>>,
    /// Los procesos del sistema de juguete (por defecto, ningún proceso de escucha).
    procesos: ProcesosFalsos,
    /// `reg query` no llega a lanzarse (la consulta del arranque queda sin comprobar).
    reg_roto: std::cell::Cell<bool>,
    /// La instalación de juguete deja estos sitios en la 4.x (`QuedaNode`) en vez de su código.
    queda_node: Cell<Option<u64>>,
    /// `MCP_MEMORY_DB` del entorno de juguete.
    base_del_entorno: RefCell<Option<String>>,
    /// Entradas de cliente de juguete con `MCP_MEMORY_DB` en su `env`.
    bases_en_clientes: RefCell<Vec<BaseEnCliente>>,
    /// Lo que hace la primera instalación de juguete además de anotar la llamada (una vez).
    al_instalar: RefCell<Option<Box<dyn FnOnce()>>>,
    /// El sistema de juguete es un Linux sin bus de usuario de systemd, con la unidad de Node escrita.
    linux_sin_bus: Cell<bool>,
    /// La orden de juguete que da el dueño de la orden `engram` lleva la ruta completa en vez del
    /// nombre a secas (engram no está en el PATH).
    orden_completa: Cell<bool>,
}

impl Banco {
    fn nuevo() -> Self {
        let c = Carpeta::nueva();
        let nodo = nodo_de_juguete(&c);
        let destino = c.fichero("nueva");
        Banco {
            base_del_entorno: RefCell::new(None),
            bases_en_clientes: RefCell::default(),
            al_instalar: RefCell::new(None),
            linux_sin_bus: Cell::new(false),
            orden_completa: Cell::new(false),
            reg_roto: std::cell::Cell::new(false),
            queda_node: Cell::new(None),
            c,
            nodo,
            destino,
            llamadas: Rc::default(),
            notas: Rc::default(),
            procesos: ProcesosFalsos::ninguno(),
        }
    }

    /// Corre el relevo. `arranque_de_node`: ¿hay una entrada de arranque de Node en el
    /// «registro»? `vivo`: ¿responde un demonio de Node? `codigo_instalar`: lo que devuelve la
    /// primera instalación simulada.
    fn correr(
        &self,
        opciones: &Opciones,
        arranque_de_node: Option<&Path>,
        vivo: bool,
        codigo_instalar: i32,
    ) -> (i32, String) {
        self.correr_con(
            opciones,
            arranque_de_node,
            &DemonioFalso::nuevo(vivo, true, None),
            codigo_instalar,
        )
    }

    /// Como [`Banco::correr`], con el demonio de Node de juguete a medida (el de la instalación
    /// nueva, apagado).
    fn correr_con(
        &self,
        opciones: &Opciones,
        arranque_de_node: Option<&Path>,
        node: &DemonioFalso,
        codigo_instalar: i32,
    ) -> (i32, String) {
        let apagado = DemonioFalso::nuevo(false, true, None);
        self.correr_con_destino(opciones, arranque_de_node, node, &apagado, codigo_instalar)
    }

    /// Como [`Banco::correr_con`], con también el demonio de la instalación nueva a medida.
    fn correr_con_destino(
        &self,
        opciones: &Opciones,
        arranque_de_node: Option<&Path>,
        node: &DemonioFalso,
        destino: &DemonioFalso,
        codigo_instalar: i32,
    ) -> (i32, String) {
        let (mut consola, memoria) = Consola::en_memoria();
        let notas = self.notas.clone();
        let entrada =
            arranque_de_node.map(|r| format!("{}\\data\\daemon-launcher.vbs", r.display()));
        let reg_roto = self.reg_roto.get();
        let sin_bus = self.linux_sin_bus.get();
        let raiz_de_node = self.nodo.to_string_lossy().into_owned();
        let arranque = move |destino: &Path| -> Option<Montaje> {
            if sin_bus {
                let def = Definicion {
                    raiz: destino.to_string_lossy().into_owned(),
                    orden: OrdenLanzada::demonio_de_rust(
                        &destino.join("bin").join("engram").to_string_lossy(),
                    ),
                    home: Some("/home/prueba".to_string()),
                    xdg_config: None,
                    log_demonio: String::new(),
                };
                let unidad_de_node = format!("[Service]\nWorkingDirectory={raiz_de_node}\n");
                let sistema =
                    SistemaFalso::nuevo(None, notas.clone()).con_unidad_y_sin_bus(unidad_de_node);
                return Some((
                    crear(PlataformaServicio::Linux, def).unwrap(),
                    Box::new(sistema),
                ));
            }
            let def = Definicion {
                raiz: destino.to_string_lossy().into_owned(),
                orden: OrdenLanzada::demonio_de_rust(
                    &destino.join("bin").join("engram").to_string_lossy(),
                ),
                home: None,
                xdg_config: None,
                log_demonio: String::new(),
            };
            let mut sistema = SistemaFalso::nuevo(entrada.clone(), notas.clone());
            if reg_roto {
                sistema = sistema.con_reg_sin_lanzar();
            }
            Some((
                crear(PlataformaServicio::Windows, def).unwrap(),
                Box::new(sistema),
            ))
        };
        let llamadas = self.llamadas.clone();
        let al_instalar = &self.al_instalar;
        let procesos = &self.procesos;
        let queda_node = &self.queda_node;
        let instalar = move |_d: &Path, con_modelo: bool, _c: &mut Consola| {
            llamadas.borrow_mut().push(con_modelo);
            if let Some(f) = al_instalar.borrow_mut().take() {
                f();
            }
            if let Some(p) = procesos.aparece_al_instalar.borrow_mut().take() {
                procesos.anadir(p);
            }
            match queda_node.get() {
                Some(sitios) => Instalado::QuedaNode {
                    sitios,
                    sin_modelo: false,
                },
                None => instalado(codigo_instalar),
            }
        };
        let mundo = Mundo {
            directorio_de_trabajo: self.c.fichero("ws"),
            carpeta_por_defecto: None,
            entradas_de_cliente: Vec::new(),
            bases_en_clientes: self.bases_en_clientes.borrow().clone(),
            base_del_entorno: self.base_del_entorno.borrow().clone(),
            ahora_ms: 0,
            demonio_node: node,
            demonio_destino: destino,
            procesos: &self.procesos,
            tiempos: TIEMPOS,
            arranque: &arranque,
            instalar_raiz: &instalar,
            orden: &|destino: &Path, resto: &str| {
                orden_de_prueba(self.orden_completa.get(), destino, resto)
            },
        };
        let codigo = ejecutar(opciones, &mundo, &mut consola);
        (codigo, memoria.texto())
    }

    fn opciones(&self, aplicar: bool) -> Opciones {
        Opciones {
            desde: Some(self.nodo.clone()),
            en: Some(self.destino.clone()),
            aplicar,
            sin_modelo: true,
            sin_arranque: false,
            cerrar_clientes: false,
            dejar_atras: false,
        }
    }

    fn base_nueva(&self) -> PathBuf {
        self.destino.join("data").join("memories.db")
    }
}

#[test]
fn relevo_limpio_copia_todo_verifica_y_deja_la_carpeta_de_node_intacta() {
    let b = Banco::nuevo();
    let antes = arbol(&b.nodo);
    let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
    assert_eq!(codigo, 0, "{texto}");
    assert_eq!(
        arbol(&b.nodo),
        antes,
        "la instalación de Node cambió: {texto}"
    );
    // Corpus, modelos, `.env` y ficheros del usuario llegaron; el residuo no.
    assert_eq!(contar(&b.base_nueva()), 4);
    let datos = b.destino.join("data");
    for m in [
        "Qwen3-Embedding-0.6B-Q8_0.gguf",
        "bge-reranker-v2-m3-Q8_0.gguf",
    ] {
        assert_eq!(
            std::fs::read(datos.join("models").join(m)).unwrap(),
            std::fs::read(b.nodo.join("data").join("models").join(m)).unwrap()
        );
    }
    assert!(datos.join("hive-identity.json").is_file());
    assert!(!datos.join("daemon.token").exists());
    let env = std::fs::read_to_string(b.destino.join(".env")).unwrap();
    assert!(env.contains("GEMINI_API_KEY=clave"));
    assert!(
        !env.lines()
            .any(|l| !l.starts_with('#') && l.contains("nodo")),
        "ninguna ruta activa debe apuntar a Node: {env}"
    );
    // La primera instalación se llamó una vez, con --apply y --sin-modelo; sin arranque previo
    // no se registró nada.
    assert_eq!(*b.llamadas.borrow(), [false]);
    assert!(
        !b.notas.borrow().iter().any(|n| n.starts_with("reg add")),
        "sin entrada previa no se registra arranque: {:?}",
        b.notas.borrow()
    );
    assert!(texto.contains("no se ha modificado"));
}

/// Cada listado de procesos real cuesta segundos en Windows (PowerShell): el relevo lista una vez
/// por motivo. Sin demonio de Node en marcha no hay parada, así que no se vuelve a barrer «tras
/// pararlo»: plan, limpieza previa, limpieza tras la copia y comprobación final. Con demonio, una
/// más tras la parada. Causa raíz que fija: la segunda limpieza se hacía siempre, pegada a la
/// primera, y con varios relevos a la vez en una máquina lenta la orden superaba su plazo.
#[test]
fn el_relevo_lista_los_procesos_una_vez_por_motivo() {
    for (vivo, esperados) in [(false, 4), (true, 5)] {
        let b = Banco::nuevo();
        let (codigo, texto) = b.correr(&b.opciones(true), None, vivo, 0);
        assert_eq!(codigo, 0, "{texto}");
        assert_eq!(b.procesos.listados.get(), esperados, "demonio vivo: {vivo}");
    }
    // La simulación solo lista para el plan.
    let b = Banco::nuevo();
    let (codigo, texto) = b.correr(&b.opciones(false), None, false, 0);
    assert_eq!(codigo, 0, "{texto}");
    assert_eq!(b.procesos.listados.get(), 1);
}

/// Cambia la versión declarada por el `package.json` del Node de juguete.
fn poner_version(b: &Banco, version: &str) {
    let p = b.nodo.join("package.json");
    let t = std::fs::read_to_string(&p).unwrap();
    std::fs::write(&p, t.replace("4.23.0", version)).unwrap();
}

/// Sin suelo de versión: el relevo no mira qué 4.x es (lo que importa es el esquema de la
/// base, que migra cualquiera), así que una 4.22 y anteriores se trasladan como la última.
#[test]
fn cualquier_4x_se_traslada_sin_exigir_una_version_minima() {
    for version in ["4.0.0", "4.9.0", "4.22.1", "4.23.1"] {
        let b = Banco::nuevo();
        poner_version(&b, version);
        let (codigo, texto) = b.correr(&b.opciones(false), None, false, 0);
        assert_eq!(codigo, 0, "{version}: {texto}");
        assert!(texto.contains(version), "{version}: {texto}");
        let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
        assert_eq!(codigo, 0, "{version}: {texto}");
        assert_eq!(contar(&b.base_nueva()), 4, "{version}: se copió el corpus");
        assert_eq!(*b.llamadas.borrow(), [false], "{version}: se instaló");
    }
}

#[test]
fn una_marca_ya_presente_se_retira_al_confirmar_y_no_antes() {
    let b = Banco::nuevo();
    let m = b.nodo.join("data").join(marca::NOMBRE);
    let de_node = r#"{"formato":1,"desde":"x","creada":5}"#;
    std::fs::write(&m, de_node).unwrap();
    // Simulación y fallo de la instalación: la marca no es nuestra y no se toca.
    b.correr(&b.opciones(false), None, false, 0);
    assert!(m.exists(), "la simulación no la toca");
    let (codigo, _) = b.correr(&b.opciones(true), None, false, 7);
    assert_eq!(codigo, 7);
    assert_eq!(std::fs::read_to_string(&m).unwrap(), de_node);
    // Confirmado: se retira, y repetir el relevo sin marca no falla.
    let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
    assert_eq!(codigo, 0, "{texto}");
    assert!(!m.exists(), "{texto}");
    let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
    assert_eq!(codigo, 0, "{texto}");
}

#[test]
fn con_apply_el_relevo_pone_la_marca_antes_de_parar_y_no_queda_ni_al_terminar_ni_al_fallar() {
    let b = Banco::nuevo();
    let m = b.nodo.join("data").join(marca::NOMBRE);
    assert!(!m.exists());
    // Simulación: no escribe nada.
    b.correr(&b.opciones(false), None, true, 0);
    assert!(!m.exists(), "la simulación no pone la marca");
    // Fallo a medias (instalación): la puso el relevo y la quita; Node queda como estaba.
    let antes = arbol(&b.nodo);
    let node = DemonioFalso::nuevo(true, true, None);
    let (codigo, texto) = b.correr_con(&b.opciones(true), None, &node, 7);
    assert_eq!(codigo, 7, "{texto}");
    assert!(node.marca_al_cerrar.get(), "puesta antes de parar a Node");
    assert!(!m.exists(), "{texto}");
    assert_eq!(arbol(&b.nodo), antes);
    // Éxito y «instalado, falta el modelo» (ya confirmado): tampoco queda.
    for codigo_instalar in [0, primera::SALIDA_SIN_MODELO] {
        let (_, texto) = b.correr(&b.opciones(true), None, false, codigo_instalar);
        assert!(!m.exists(), "{texto}");
    }
}

#[test]
fn la_marca_nueva_tiene_el_formato_del_contrato_mientras_dura_el_relevo() {
    let b = Banco::nuevo();
    let m = b.nodo.join("data").join(marca::NOMBRE);
    let antes = std::cell::RefCell::new(String::new());
    // La instalación simulada es el único punto con el corpus ya copiado: ahí debe estar.
    let leer = m.clone();
    let (mut consola, _memoria) = Consola::en_memoria();
    let instalar = |_d: &Path, _c: bool, _k: &mut Consola| {
        *antes.borrow_mut() = std::fs::read_to_string(&leer).unwrap_or_default();
        Instalado::Fallo(7)
    };
    let mundo = Mundo {
        directorio_de_trabajo: b.c.fichero("ws"),
        carpeta_por_defecto: None,
        entradas_de_cliente: Vec::new(),
        bases_en_clientes: Vec::new(),
        base_del_entorno: None,
        ahora_ms: 4321,
        demonio_node: &DemonioFalso::nuevo(false, true, None),
        demonio_destino: &DemonioFalso::nuevo(false, true, None),
        procesos: &ProcesosFalsos::ninguno(),
        tiempos: TIEMPOS,
        arranque: &|_: &Path| None,
        instalar_raiz: &instalar,
        orden: &|_: &Path, resto: &str| format!("engram {resto}"),
    };
    assert_eq!(ejecutar(&b.opciones(true), &mundo, &mut consola), 7);
    let v = crate::json::leer(&antes.borrow()).unwrap();
    assert_eq!(v.campo("formato").and_then(|x| x.como_numero()), Some(1.0));
    assert_eq!(
        v.campo("creada").and_then(|x| x.como_numero()),
        Some(4321.0)
    );
    assert!(!m.exists());
}

#[test]
fn si_el_relevo_no_termina_bien_quita_su_marca_pero_no_la_de_la_4_23() {
    let de_node = r#"{"formato":1,"desde":"x","creada":5}"#;
    for propia in [true, false] {
        // Salidas: 3 al no parar Node, 3 al volver durante la copia y 7 al fallar la instalación.
        for caso in 0..3 {
            let b = Banco::nuevo();
            let m = b.nodo.join("data").join(marca::NOMBRE);
            if !propia {
                std::fs::write(&m, de_node).unwrap();
            }
            let mut node = DemonioFalso::nuevo(true, caso != 0, None);
            if caso == 1 {
                node.revive_con = Some(b.base_nueva());
            }
            let esperado = if caso == 2 { 7 } else { 3 };
            let (codigo, texto) = b.correr_con(&b.opciones(true), None, &node, 7);
            assert_eq!(codigo, esperado, "{texto}");
            assert_eq!(m.exists(), !propia, "propia={propia} caso={caso}: {texto}");
            if !propia {
                assert_eq!(std::fs::read_to_string(&m).unwrap(), de_node);
            }
        }
    }
}

#[test]
fn instalado_sin_modelo_no_es_un_fallo_el_relevo_termina_y_propaga_el_codigo() {
    let b = Banco::nuevo();
    let raiz = b.nodo.canonicalize().unwrap();
    let (codigo, texto) = b.correr(
        &b.opciones(true),
        Some(&raiz),
        false,
        primera::SALIDA_SIN_MODELO,
    );
    assert_eq!(codigo, primera::SALIDA_SIN_MODELO, "{texto}");
    assert!(texto.contains("falta bajar el modelo"), "{texto}");
    assert!(texto.contains("Relevo terminado"), "{texto}");
    assert!(
        b.notas.borrow().iter().any(|n| n.starts_with("reg add")),
        "el arranque se sustituye igual: {:?}",
        b.notas.borrow()
    );
    assert!(!texto.contains("La instalación no terminó"), "{texto}");
}

#[test]
fn repetir_el_relevo_no_duplica_ni_pisa_un_corpus_de_destino_mas_nuevo() {
    let b = Banco::nuevo();
    assert_eq!(b.correr(&b.opciones(true), None, false, 0).0, 0);
    // El destino avanza (Rust escribe después del primer relevo).
    {
        use crate::almacen::sqlite::{Conexion, ModoApertura, Sincronizacion};
        let c = Conexion::abrir(
            &b.base_nueva(),
            ModoApertura::LecturaEscritura,
            Sincronizacion::Normal,
        )
        .unwrap();
        c.preparar("INSERT INTO memories(id, trigger, lesson, content_hash, created_at, updated_at, type) VALUES (900, 't', 'l', 'h900', 0, 0, NULL)")
            .unwrap()
            .ejecutar(&[])
            .unwrap();
        c.punto_de_control(crate::almacen::sqlite::ModoPuntoControl::Truncar)
            .unwrap();
    }
    let antes_nodo = arbol(&b.nodo);
    let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
    assert_eq!(codigo, 0, "{texto}");
    assert_eq!(contar(&b.base_nueva()), 5, "el corpus nuevo no se pisa");
    assert!(
        texto.contains("ya tiene todo el corpus de la 4.x"),
        "{texto}"
    );
    assert!(!texto.contains("puede ser más nuevo"), "{texto}");
    assert_eq!(arbol(&b.nodo), antes_nodo);
    assert_eq!(
        b.llamadas.borrow().len(),
        2,
        "la instalación se repasa en cada pasada"
    );
}

/// Una base con una sola memoria PROPIA de la instalación nueva (id 1 como la primera de la 4.x,
/// misma fecha, pero otro contenido): contenido que no está en la 4.x.
fn base_con_una_propia(r: &Path) {
    use crate::almacen::sqlite::{Conexion, ModoApertura, Sincronizacion};
    base_de_node(r, 0);
    Conexion::abrir(r, ModoApertura::LecturaEscritura, Sincronizacion::Normal)
        .unwrap()
        .ejecutar("INSERT INTO memories(id, trigger, lesson, content_hash, created_at, updated_at, type) VALUES (1, 't', 'propia', 'propia', 0, 0, NULL)")
        .unwrap();
}

/// Deja en el destino una instalación 5.0 ya hecha con la base que fabrique `base` (lo que
/// deja `instalar --sin-trasladar`) y devuelve sus bytes.
fn destino_instalado(b: &Banco, base: impl FnOnce(&Path)) -> Vec<u8> {
    instalacion::marcar(&b.destino).unwrap();
    std::fs::create_dir_all(b.destino.join("data")).unwrap();
    base(&b.base_nueva());
    std::fs::read(b.base_nueva()).unwrap()
}

/// Nombres de las bases vacías apartadas en `data/` del destino.
fn apartadas(b: &Banco) -> Vec<String> {
    std::fs::read_dir(b.destino.join("data"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("memories.vacia-"))
        .collect()
}

#[test]
fn un_corpus_de_destino_vacio_se_anuncia_se_aparta_y_se_sustituye_por_el_del_usuario() {
    let b = Banco::nuevo();
    let vacia = destino_instalado(&b, |r| base_de_node(r, 0));
    // El plan lo anuncia y no escribe nada.
    let (codigo, texto) = b.correr(&b.opciones(false), None, false, 0);
    assert_eq!(codigo, 0, "{texto}");
    assert!(texto.contains("corpus vacío"), "{texto}");
    assert!(texto.contains("se sustituirá por el tuyo"), "{texto}");
    assert!(apartadas(&b).is_empty());
    // Con --apply: las memorias del usuario llegan y la vacía queda apartada, intacta.
    let antes = arbol(&b.nodo);
    let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
    assert_eq!(codigo, 0, "{texto}");
    assert_eq!(contar(&b.base_nueva()), 4, "{texto}");
    // La base apartada (y, si los hay, sus laterales con el mismo nombre).
    let apartadas = apartadas(&b);
    let principal: Vec<&String> = apartadas.iter().filter(|n| n.ends_with(".db")).collect();
    assert_eq!(principal.len(), 1, "{apartadas:?}");
    let apartada = b.destino.join("data").join(principal[0]);
    assert_eq!(std::fs::read(&apartada).unwrap(), vacia);
    assert!(texto.contains("queda apartada en"), "{texto}");
    assert_eq!(arbol(&b.nodo), antes);
}

#[test]
fn un_corpus_de_destino_con_memorias_de_menos_o_ilegible_detiene_el_relevo_sin_tocar_nada() {
    // La primera: la nueva tiene 1 memoria PROPIA (no está en la 4.x) y a la 4.x le quedan 3 que no
    // están en ella. La segunda: no se puede examinar, así que no se puede saber.
    let fabricas: [fn(&Path); 2] = [base_con_una_propia, |r| {
        std::fs::write(r, "esto no es sqlite ".repeat(40)).unwrap()
    }];
    for (i, fabricar_base) in fabricas.into_iter().enumerate() {
        let b = Banco::nuevo();
        let bytes = destino_instalado(&b, fabricar_base);
        let antes = arbol(&b.nodo);
        for aplicar in [false, true] {
            let node = DemonioFalso::nuevo(true, true, None);
            let (codigo, texto) = b.correr_con(&b.opciones(aplicar), None, &node, 0);
            assert_eq!(codigo, SALIDA_SIN_FUSION, "caso {i}: {texto}");
            assert!(!texto.contains("Copiar el corpus"), "{texto}");
            assert!(texto.contains("No se ha tocado nada"), "{texto}");
            assert!(
                texto.contains("engram desinstalar --apply --borrar-datos"),
                "{texto}"
            );
            assert!(!texto.contains("engram importar"), "{texto}");
            assert_eq!(
                texto.contains("repite con --dejar-atras"),
                i == 0,
                "{texto}"
            );
            assert!(!texto.contains("puede ser más nuevo"), "{texto}");
            // Plan bloqueado: no anuncia acciones que no van a ocurrir.
            assert!(!texto.contains("se parará el Engram de Node"), "{texto}");
            assert!(texto.contains("no se hará nada de lo previsto"), "{texto}");
            assert_eq!(node.cierres.get(), 0, "Node no se para: {texto}");
            if i == 0 {
                assert!(
                    texto.contains("ya tiene memorias (1 registro en total: memorias, preferencias, pendientes y traspasos de sesión) y a la 4.x le quedan 3"),
                    "{texto}"
                );
            }
        }
        assert_eq!(std::fs::read(b.base_nueva()).unwrap(), bytes, "caso {i}");
        assert!(apartadas(&b).is_empty(), "caso {i}");
        assert_eq!(arbol(&b.nodo), antes, "ni la marca");
        assert!(b.llamadas.borrow().is_empty(), "no se recablea nada");
        assert!(sello::leer(&b.destino).unwrap().is_none(), "sin sello");
    }
}

/// Instalación nueva usada SIN trasladar y, después, el relevo: sus memorias propias no tapan las de
/// la 4.x (distinto hash y distinta identidad) y el relevo se detiene; con todo el corpus de la 4.x
/// dentro, la pasada es idempotente, dice la verdad y sella la instalación si no lo estaba.
#[test]
fn una_nueva_con_todo_el_corpus_de_la_4x_es_idempotente_y_queda_sellada() {
    let b = Banco::nuevo();
    destino_instalado(&b, |r| base_de_node(r, 4));
    let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
    assert_eq!(codigo, 0, "{texto}");
    assert!(
        texto.contains("ya tiene todo el corpus de la 4.x (4 registros en total: memorias, preferencias, pendientes y traspasos de sesión)"),
        "{texto}"
    );
    // Esa cifra cuenta TODAS las filas de la base, no solo las memorias: no se rotula como tal
    // (la validación posterior cuenta otra cosa y las dos cifras parecían contradecirse).
    assert!(!texto.contains("(4 memorias)"), "{texto}");
    assert!(!texto.contains("puede ser más nuevo"), "{texto}");
    let s = sello::leer(&b.destino).unwrap().expect("sellada");
    assert!(s.base_origen.ends_with("data/memories.db"), "{s:?}");
    assert_eq!(
        sello::memorias_sin_trasladar(&b.destino, &b.base_nueva()),
        Ok(Some(0))
    );
    // Un sello ya presente no se reescribe en una pasada sin copia.
    let antes = std::fs::read(b.destino.join("data").join(sello::NOMBRE)).unwrap();
    assert_eq!(b.correr(&b.opciones(true), None, false, 0).0, 0);
    assert_eq!(
        std::fs::read(b.destino.join("data").join(sello::NOMBRE)).unwrap(),
        antes
    );
}

#[test]
fn el_demonio_del_destino_se_para_antes_de_tocar_nada_y_si_no_para_sale_con_3() {
    // Obedece: se le pide un cierre, se aparta la vacía y llegan las memorias.
    let b = Banco::nuevo();
    destino_instalado(&b, |r| base_de_node(r, 0));
    let node = DemonioFalso::nuevo(false, true, None);
    let destino = DemonioFalso::nuevo(true, true, None);
    let (codigo, plan) = b.correr_con_destino(&b.opciones(false), None, &node, &destino, 0);
    assert_eq!(codigo, 0, "{plan}");
    assert!(plan.contains("se le pedirá un cierre limpio"), "{plan}");
    assert_eq!(destino.cierres.get(), 0, "la simulación no cierra nada");
    let (codigo, texto) = b.correr_con_destino(&b.opciones(true), None, &node, &destino, 0);
    assert_eq!(codigo, 0, "{texto}");
    assert_eq!(destino.cierres.get(), 1);
    assert!(
        texto.contains("Demonio de la instalación nueva parado"),
        "{texto}"
    );
    assert_eq!(contar(&b.base_nueva()), 4);

    // No obedece: código 3 y nada tocado (ni la base, ni Node, ni su marca, ni su demonio).
    let b = Banco::nuevo();
    let bytes = destino_instalado(&b, |r| base_de_node(r, 0));
    let antes = arbol(&b.nodo);
    let node = DemonioFalso::nuevo(true, true, None);
    let destino = DemonioFalso::nuevo(true, false, None);
    let (codigo, texto) = b.correr_con_destino(&b.opciones(true), None, &node, &destino, 0);
    assert_eq!(codigo, 3, "{texto}");
    assert!(texto.contains("No se ha tocado nada"), "{texto}");
    assert_eq!(std::fs::read(b.base_nueva()).unwrap(), bytes);
    assert_eq!(arbol(&b.nodo), antes, "ni siquiera la marca");
    assert_eq!(node.cierres.get(), 0, "Node no se para en balde");
    assert!(b.llamadas.borrow().is_empty());

    // Relanzado a demanda entre la parada y el momento de apartar: no se toca y sale con 3.
    let b = Banco::nuevo();
    let bytes = destino_instalado(&b, |r| base_de_node(r, 0));
    let node = DemonioFalso::nuevo(false, true, None);
    let destino = DemonioFalso::nuevo(true, true, Some(2));
    let (codigo, texto) = b.correr_con_destino(&b.opciones(true), None, &node, &destino, 0);
    assert_eq!(codigo, 3, "{texto}");
    assert!(texto.contains("su corpus vacío no se ha tocado"), "{texto}");
    assert_eq!(std::fs::read(b.base_nueva()).unwrap(), bytes);
    assert!(apartadas(&b).is_empty());
    assert!(b.llamadas.borrow().is_empty());
}

#[test]
fn la_simulacion_anuncia_la_parada_de_node_y_no_escribe_ni_pide_nada() {
    let b = Banco::nuevo();
    let node = DemonioFalso::nuevo(true, true, None);
    let (codigo, texto) = b.correr_con(&b.opciones(false), None, &node, 0);
    assert_eq!(codigo, 0, "{texto}");
    assert!(texto.contains("se parará el Engram de Node"), "{texto}");
    assert!(texto.contains("--apply"));
    assert_eq!(node.cierres.get(), 0, "la simulación no cierra nada");
    assert!(node.vivo.get());
    assert!(!b.destino.exists(), "una simulación no crea ni la carpeta");
    assert!(b.llamadas.borrow().is_empty());

    // Sin demonio vivo el plan no habla de pararlo.
    let (_, texto) = b.correr(&b.opciones(false), None, false, 0);
    assert!(!texto.contains("se parará el Engram de Node"), "{texto}");
}

#[test]
fn con_apply_se_para_node_por_su_cauce_antes_de_copiar_y_se_dice_como_volver() {
    let b = Banco::nuevo();
    let antes = arbol(&b.nodo);
    let node = DemonioFalso::nuevo(true, true, None);
    let (codigo, texto) = b.correr_con(&b.opciones(true), None, &node, 0);
    assert_eq!(codigo, 0, "{texto}");
    assert_eq!(node.cierres.get(), 1, "un solo cierre pedido");
    assert!(!node.vivo.get());
    assert!(texto.contains("Demonio de Node parado"), "{texto}");
    // En éxito no se dice que Node se arranca solo (los clientes ya apuntan a la 5.0) ni se manda
    // arrancar su servicio (levantaría otro demonio sobre la base vieja).
    assert!(!texto.contains("node bin/service.js start"), "{texto}");
    assert!(!texto.contains("se arranca solo"), "{texto}");
    assert!(texto.contains("queda parada y sin cablear"), "{texto}");
    assert!(texto.contains("solo estará en la 5.0"), "{texto}");
    assert!(texto.contains("«Volver a la 4.x»"), "{texto}");
    // La parada fue antes de la copia (el corpus llegó) y la carpeta de Node no cambió.
    assert_eq!(contar(&b.base_nueva()), 4);
    assert_eq!(arbol(&b.nodo), antes);
}

#[test]
fn si_node_no_obedece_en_plazo_sale_con_3_sin_copiar_nada() {
    let b = Banco::nuevo();
    let antes = arbol(&b.nodo);
    let node = DemonioFalso::nuevo(true, false, None);
    let (codigo, texto) = b.correr_con(&b.opciones(true), None, &node, 0);
    assert_eq!(codigo, 3, "{texto}");
    assert_eq!(node.cierres.get(), 1);
    assert!(texto.contains("sigue respondiendo"), "{texto}");
    assert!(texto.contains("sesión abierta de un cliente"), "{texto}");
    assert!(texto.contains("No se ha copiado nada"), "{texto}");
    assert!(!b.destino.exists(), "con el demonio vivo no se copia nada");
    assert!(b.llamadas.borrow().is_empty());
    assert_eq!(arbol(&b.nodo), antes);
}

/// Ruta del guion del oído de una carpeta, como texto de una línea de órdenes.
fn guion_oido(raiz: &Path) -> String {
    raiz.join("bin")
        .join("hook-oido.js")
        .to_string_lossy()
        .into_owned()
}

/// Procesos de la máquina de juguete: dos oídos de ESTA 4.x (11 y 16) y todo lo que se le parece
/// y no lo es: el intérprete de órdenes que lanzó un oído, el oído de otra instalación, el
/// demonio de esta (jamás se termina) y un guion relativo.
fn maquina_con_oidos(b: &Banco, con_demonio: bool) -> Vec<ProcesoConOrden> {
    let g = guion_oido(&b.nodo);
    let otra = guion_oido(&b.c.fichero("otra"));
    let demonio = b
        .nodo
        .join("bin")
        .join("engramd.js")
        .to_string_lossy()
        .into_owned();
    vec![
        proceso(11, &["node", &g]),
        proceso(12, &["bash", "-c", &format!("node \"{g}\"")]),
        proceso(13, &["node", &otra]),
        proceso(14, &["node", &demonio]),
        proceso(15, &["node", "bin/hook-oido.js"]),
        proceso(16, &["C:\\node.exe", &format!("  {g} ")]),
    ]
    .into_iter()
    .filter(|p| con_demonio || p.proceso.pid != 14)
    .collect()
}

#[test]
fn los_oidos_de_la_4x_se_cierran_antes_de_pedir_el_cierre_a_su_demonio_y_el_relevo_sigue() {
    let mut b = Banco::nuevo();
    b.procesos = ProcesosFalsos::con(Some(maquina_con_oidos(&b, true)));
    let mut node = DemonioFalso::nuevo(true, true, None);
    node.diario = Some(b.procesos.diario.clone());
    // Su proceso (14) sale de la lista al obedecer el cierre: nunca se termina por PID.
    node.proceso = Some((b.procesos.lista.clone(), 14));
    let (codigo, texto) = b.correr_con(&b.opciones(true), None, &node, 0);
    assert_eq!(codigo, 0, "{texto}");
    // Solo los dos oídos de esta instalación, y antes del `admin.shutdown`.
    assert_eq!(
        *b.procesos.diario.borrow(),
        ["terminar 11", "terminar 16", "cierre"]
    );
    assert!(
        texto.contains("Se cerrarán 2 proceso(s) de escucha de la 4.x"),
        "{texto}"
    );
    assert!(texto.contains("no guardan datos"), "{texto}");
    assert!(texto.contains("2 proceso(s) de la 4.x cerrados"), "{texto}");
    assert_eq!(contar(&b.base_nueva()), 4);

    // Con el demonio de Node parado también se cierran (reconectarían y lo arrancarían).
    let mut b = Banco::nuevo();
    b.procesos = ProcesosFalsos::con(Some(maquina_con_oidos(&b, false)));
    let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
    assert_eq!(codigo, 0, "{texto}");
    assert_eq!(b.procesos.terminados(), ["terminar 11", "terminar 16"]);
}

#[test]
fn la_simulacion_anuncia_los_oidos_de_la_4x_y_no_cierra_ninguno() {
    let mut b = Banco::nuevo();
    b.procesos = ProcesosFalsos::con(Some(maquina_con_oidos(&b, false)));
    let (codigo, texto) = b.correr(&b.opciones(false), None, true, 0);
    assert_eq!(codigo, 0, "{texto}");
    assert!(
        texto.contains("Se cerrarán 2 proceso(s) de escucha de la 4.x"),
        "{texto}"
    );
    assert!(b.procesos.diario.borrow().is_empty(), "no se termina nada");
    assert!(!b.destino.exists());
}

#[test]
fn si_un_oido_no_muere_sale_con_3_sin_copiar_nada_ni_parar_a_node() {
    let mut b = Banco::nuevo();
    let antes = arbol(&b.nodo);
    b.procesos = ProcesosFalsos::con(Some(maquina_con_oidos(&b, false)));
    b.procesos.tercos = vec![16];
    let node = DemonioFalso::nuevo(true, true, None);
    let (codigo, texto) = b.correr_con(&b.opciones(true), None, &node, 0);
    assert_eq!(codigo, 3, "{texto}");
    assert!(
        texto.contains("No se han podido cerrar 1 de los 2 procesos de la 4.x"),
        "{texto}"
    );
    assert!(texto.contains("PID 16"), "{texto}");
    assert!(texto.contains("No se ha copiado nada"), "{texto}");
    assert_eq!(node.cierres.get(), 0, "su demonio no se para en balde");
    assert!(!b.destino.exists());
    assert!(b.llamadas.borrow().is_empty());
    // La marca que puso el relevo se retira: Node queda como estaba.
    assert_eq!(arbol(&b.nodo), antes);
}

#[test]
fn sin_oidos_el_relevo_es_el_de_siempre_y_si_no_se_pueden_buscar_no_se_da_por_comprobado() {
    let b = Banco::nuevo();
    let node = DemonioFalso::nuevo(true, true, None);
    let (codigo, texto) = b.correr_con(&b.opciones(true), None, &node, 0);
    assert_eq!(codigo, 0, "{texto}");
    assert!(!texto.contains("procesos de escucha"), "{texto}");
    assert!(!texto.contains("proceso(s) de escucha"), "{texto}");
    assert!(b.procesos.diario.borrow().is_empty());
    assert_eq!(node.cierres.get(), 1);

    // Sin poder listar procesos el relevo sigue (el plan lo dice, con la causa), pero al final no
    // afirma que la 4.x esté parada: se cierra hecho (copiado, sellado, marca retirada) con 1.
    let mut b = Banco::nuevo();
    b.procesos = ProcesosFalsos::con(None);
    let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
    assert_eq!(codigo, 1, "{texto}");
    assert!(
        texto.contains(
            "No se han podido buscar los procesos de la 4.x (el listado simulado no responde)"
        ),
        "{texto}"
    );
    assert!(
        texto.contains("o no las uses durante el traslado"),
        "{texto}"
    );
    assert!(
        texto.contains("Relevo terminado, pero sin poder comprobar que la 4.x esté parada: no se han podido listar los procesos del sistema (el listado simulado no responde)."),
        "{texto}"
    );
    assert!(!texto.contains("Relevo terminado. La 4.x"), "{texto}");
    assert!(!texto.contains("node bin/service.js start"), "{texto}");
    assert_eq!(contar(&b.base_nueva()), 4);
    assert!(sello::leer(&b.destino).unwrap().is_some(), "sellado");
    assert!(
        !marca::ruta_en(&b.nodo).exists(),
        "hecho: la marca de la 4.x se retira"
    );
}

#[test]
fn si_un_gestor_relanza_node_tras_pararlo_se_detecta_y_no_se_copia() {
    let b = Banco::nuevo();
    let raiz = b.nodo.canonicalize().unwrap();
    // Con arranque automático de Node: resucita en la tercera consulta tras el cierre.
    let node = DemonioFalso::nuevo(true, true, Some(3));
    let (codigo, texto) = b.correr_con(&b.opciones(true), Some(&raiz), &node, 0);
    assert_eq!(codigo, 3, "{texto}");
    assert!(texto.contains("ha vuelto a arrancar"), "{texto}");
    // Se aconseja PARAR su servicio con la orden del sistema, nunca desinstalarlo con Node.
    assert!(!texto.contains("uninstall"), "{texto}");
    if cfg!(target_os = "macos") {
        assert!(
            texto.contains("launchctl bootout gui/$(id -u)/es.sugo.engram"),
            "{texto}"
        );
    } else if cfg!(target_os = "linux") {
        assert!(texto.contains("systemctl --user stop engram"), "{texto}");
    }
    assert!(!b.destino.exists());
    assert!(b.llamadas.borrow().is_empty());
}

#[test]
fn si_node_vuelve_durante_la_copia_se_descarta_el_corpus_y_se_sale_con_3() {
    for vivo_antes in [true, false] {
        let b = Banco::nuevo();
        let antes = arbol(&b.nodo);
        let mut node = DemonioFalso::nuevo(vivo_antes, true, None);
        node.revive_con = Some(b.base_nueva());
        let (codigo, texto) = b.correr_con(&b.opciones(true), None, &node, 0);
        assert_eq!(codigo, 3, "{texto}");
        assert!(texto.contains("ha vuelto a responder"), "{texto}");
        assert!(!b.base_nueva().exists(), "la copia dudosa se descarta");
        assert!(sin_cuadernos(&b), "el cuaderno no queda");
        assert!(b.llamadas.borrow().is_empty(), "no se instala encima");
        assert_eq!(arbol(&b.nodo), antes);
    }
}

#[test]
fn si_el_relevo_falla_tras_parar_a_node_el_ultimo_mensaje_dice_como_volver() {
    let b = Banco::nuevo();
    let node = DemonioFalso::nuevo(true, true, None);
    let (codigo, texto) = b.correr_con(&b.opciones(true), None, &node, 7);
    assert_eq!(codigo, 7, "{texto}");
    assert!(
        texto
            .trim_end()
            .ends_with("sección «Volver a la 4.x» del README."),
        "{texto}"
    );
}

/// Una consulta del arranque que no llegó a hacerse NO es «Node no tenía arranque»: el plan
/// dice que no se pudo comprobar y no registra ni sustituye nada.
#[test]
fn si_no_se_puede_consultar_el_arranque_se_dice_en_vez_de_negarlo() {
    let b = Banco::nuevo();
    b.reg_roto.set(true);
    let raiz = b.nodo.canonicalize().unwrap();
    let (_, texto) = b.correr(&b.opciones(false), Some(&raiz), false, 0);
    assert!(
        texto.contains("No se pudo comprobar si Node tenía arranque automático"),
        "{texto}"
    );
    assert!(
        !texto.contains("Node no tenía arranque automático"),
        "{texto}"
    );
}
#[test]
fn con_arranque_de_node_se_sustituye_anunciado_y_sin_el_no_y_uno_ajeno_no_se_toca() {
    let b = Banco::nuevo();
    let raiz = b.nodo.canonicalize().unwrap();
    let (codigo, texto) = b.correr(&b.opciones(true), Some(&raiz), false, 0);
    assert_eq!(codigo, 0, "{texto}");
    assert!(
        texto.contains("SUSTITUIRÉ su entrada"),
        "anunciado en el plan: {texto}"
    );
    assert!(
        texto.contains("Sustituyo la entrada de arranque"),
        "y en la salida: {texto}"
    );
    let notas = b.notas.borrow().clone();
    assert!(notas.iter().any(|n| n.starts_with("reg add")), "{notas:?}");
    assert!(
        notas.iter().any(|n| n.starts_with("wscript")),
        "se arranca: {notas:?}"
    );

    // Una entrada de OTRA instalación (ni Node ni esta) no se sustituye.
    let b2 = Banco::nuevo();
    let (codigo, texto) = b2.correr(
        &b2.opciones(true),
        Some(Path::new("/otra/instalacion")),
        false,
        0,
    );
    assert_eq!(codigo, 0, "{texto}");
    assert!(texto.contains("no se toca"));
    assert!(!b2.notas.borrow().iter().any(|n| n.starts_with("reg add")));

    // `--sin-arranque`: ni se mira el registro.
    let b3 = Banco::nuevo();
    let mut o = b3.opciones(true);
    o.sin_arranque = true;
    assert_eq!(b3.correr(&o, Some(&raiz), false, 0).0, 0);
    assert!(b3.notas.borrow().is_empty());
}

#[test]
fn un_modelo_que_no_es_valido_se_descarta_y_se_sigue_sin_el() {
    let b = Banco::nuevo();
    let reranker = b
        .nodo
        .join("data")
        .join("models")
        .join("bge-reranker-v2-m3-Q8_0.gguf");
    std::fs::write(&reranker, b"truncado, no es un GGUF").unwrap();
    let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
    assert_eq!(codigo, 0, "{texto}");
    assert!(texto.contains("Modelo reranker: no se copia"), "{texto}");
    assert!(texto.contains("engram preparar"));
    let datos = b.destino.join("data").join("models");
    assert!(
        datos.join("Qwen3-Embedding-0.6B-Q8_0.gguf").is_file(),
        "{texto}"
    );
    assert!(!datos.join("bge-reranker-v2-m3-Q8_0.gguf").exists());
}

#[test]
fn un_corpus_ilegible_para_el_relevo_dejando_el_origen_intacto_y_sin_base_en_destino() {
    let b = Banco::nuevo();
    let base = b.nodo.join("data").join("memories.db");
    std::fs::write(&base, "esto no es sqlite ".repeat(40)).unwrap();
    let antes = arbol(&b.nodo);
    let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
    assert_eq!(codigo, 1, "{texto}");
    assert!(texto.contains("no se ha tocado"));
    // Origen dañado: mensaje propio, sin prometer que repetir lo arregla.
    assert!(
        texto.contains("no ha pasado la comprobación de la copia"),
        "{texto}"
    );
    assert!(texto.contains("repetir el relevo no lo arregla"), "{texto}");
    assert!(!texto.contains("repetir el relevo lo completa"), "{texto}");
    assert_eq!(arbol(&b.nodo), antes);
    assert!(!b.base_nueva().exists());
    assert!(sin_cuadernos(&b), "el cuaderno no queda");
    assert!(
        b.llamadas.borrow().is_empty(),
        "sin corpus no se instala encima"
    );
}

/// Los cierres que mandan repetir el relevo piden la orden a su dueño: sin `engram` en el PATH dan la
/// ruta completa (con el nombre a secas el usuario recibiría «orden no encontrada»).
#[test]
fn los_cierres_que_mandan_repetir_el_relevo_dan_la_ruta_completa_si_engram_no_esta_en_el_path() {
    let completa = |b: &Banco| b.destino.join("bin").join("engram").display().to_string();
    let b = Banco::nuevo();
    b.orden_completa.set(true);
    let (codigo, texto) = b.correr(&b.opciones(true), None, false, 7);
    assert_eq!(codigo, 7, "{texto}");
    assert!(
        texto.contains(&format!("repite `{} relevo --apply`", completa(&b))),
        "{texto}"
    );
    assert!(!texto.contains("`engram relevo --apply`"), "{texto}");
    let b = Banco::nuevo();
    b.orden_completa.set(true);
    b.queda_node.set(Some(2));
    let (_, texto) = b.correr(&b.opciones(true), None, false, 0);
    assert!(
        texto.contains(&format!("repite `{} relevo --apply`", completa(&b))),
        "{texto}"
    );
    assert!(!texto.contains("`engram relevo --apply`"), "{texto}");
}

/// El plan sin arranque automático, el cierre sin gestor de servicios y el aviso de una 4.x sin
/// base piden igual sus órdenes al dueño.
#[test]
fn los_avisos_de_arranque_y_de_corpus_vacio_dan_la_ruta_completa_si_engram_no_esta_en_el_path() {
    let completa = |b: &Banco| b.destino.join("bin").join("engram").display().to_string();
    let b = Banco::nuevo();
    b.orden_completa.set(true);
    let (_, texto) = b.correr(&b.opciones(false), None, false, 0);
    assert!(
        texto.contains(&format!("{} servicio install", completa(&b))),
        "{texto}"
    );

    let b = Banco::nuevo();
    b.orden_completa.set(true);
    b.linux_sin_bus.set(true);
    let (_, texto) = b.correr(&b.opciones(true), None, false, 0);
    for resto in ["demonio", "servicio install"] {
        assert!(
            texto.contains(&format!("`{} {resto}`", completa(&b))),
            "{texto}"
        );
    }

    let b = Banco::nuevo();
    b.orden_completa.set(true);
    std::fs::remove_file(b.nodo.join("data").join("memories.db")).unwrap();
    let (_, texto) = b.correr(&b.opciones(false), None, false, 0);
    assert!(
        texto.contains(&format!("repite `{} relevo --apply`", completa(&b))),
        "{texto}"
    );
}

#[test]
fn si_falla_la_instalacion_lo_copiado_queda_consistente_y_repetir_lo_completa() {
    let b = Banco::nuevo();
    let antes = arbol(&b.nodo);
    let (codigo, texto) = b.correr(&b.opciones(true), None, false, 7);
    assert_eq!(codigo, 7, "{texto}");
    assert!(texto.contains("repite `engram relevo --apply`"));
    assert_eq!(arbol(&b.nodo), antes);
    assert_eq!(contar(&b.base_nueva()), 4);
    // Repetir con la instalación sana termina y no duplica nada.
    assert_eq!(b.correr(&b.opciones(true), None, false, 0).0, 0);
    assert_eq!(contar(&b.base_nueva()), 4);
}

#[test]
fn destino_dentro_de_node_o_ajeno_se_rechaza_antes_de_escribir_y_sin_nodo_o_con_dos_sin_desde_sale_con_2(
) {
    let b = Banco::nuevo();
    let mut o = b.opciones(true);
    o.en = Some(b.nodo.join("data").join("nueva"));
    let (codigo, texto) = b.correr(&o, None, false, 0);
    assert_eq!(codigo, 3, "{texto}");
    assert!(!b.nodo.join("data").join("nueva").exists());
    // Carpeta ajena con contenido: la rechaza la primera instalación (su dueño).
    std::fs::create_dir_all(&b.destino).unwrap();
    std::fs::write(b.destino.join("mio.txt"), "x").unwrap();
    let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
    assert_eq!(codigo, 3, "{texto}");
    assert!(!b.destino.join("data").exists());

    // Ninguna.
    let c = Carpeta::nueva();
    let b2 = Banco {
        c,
        nodo: PathBuf::new(),
        destino: PathBuf::new(),
        llamadas: Rc::default(),
        notas: Rc::default(),
        procesos: ProcesosFalsos::ninguno(),
        reg_roto: std::cell::Cell::new(false),
        queda_node: Cell::new(None),
        base_del_entorno: RefCell::new(None),
        bases_en_clientes: RefCell::default(),
        al_instalar: RefCell::new(None),
        linux_sin_bus: Cell::new(false),
        orden_completa: Cell::new(false),
    };
    let o = Opciones {
        desde: None,
        en: Some(b2.c.fichero("n")),
        ..Opciones::default()
    };
    assert_eq!(b2.correr(&o, None, false, 0).0, 2);
    // Solo Windows: `correr_con_destino` compone la entrada de arranque de Node como
    // `<raíz>\data\daemon-launcher.vbs` (arranque de Windows); en Linux ese doble no se
    // reconoce como instalación de Node y el caso no existe. Fuera de Windows no se compila.
    #[cfg(windows)]
    {
        // Dos distintas a la vista (el directorio de trabajo y una entrada de arranque) y ninguna
        // indicada: no se elige por el usuario.
        let otro = b2.c.fichero("otro");
        fabricar(&otro, "4.0.0");
        fabricar(&b2.c.fichero("ws"), "4.23.0");
        let (codigo, texto) = b2.correr(&o, Some(&otro), false, 0);
        assert_eq!(codigo, 2, "{texto}");
        assert!(texto.contains("Hay varias"));
    }
}

/// Criterio único: la carpeta indicada con `--desde` manda aunque otras 4.x se vean por otras
/// pistas; responder «hay varias, indica cuál con --desde» sería un callejón sin salida para
/// quien tiene dos 4.x. Las otras se nombran en una línea de aviso.
#[test]
fn con_desde_manda_la_indicada_aunque_haya_otras_a_la_vista_y_se_avisa_de_ellas() {
    let b = Banco::nuevo();
    let otro = b.c.fichero("otro");
    fabricar(&otro, "4.0.0");
    fabricar(&b.c.fichero("ws"), "4.22.0");
    let (codigo, texto) = b.correr(&b.opciones(false), Some(&otro), false, 0);
    assert_eq!(codigo, 0, "{texto}");
    assert!(!texto.contains("Hay varias"), "{texto}");
    assert!(texto.contains("Hay otras instalaciones de Node"), "{texto}");
    assert!(texto.contains("4.22.0"), "{texto}");
    // Solo Windows: la entrada de arranque de `otro` se compone con el separador de Windows
    // y en Linux no se reconoce como instalación de Node, así que su versión no se cita.
    #[cfg(windows)]
    assert!(texto.contains("4.0.0"), "{texto}");
    assert!(
        texto.contains("4.23.0"),
        "el plan es el de la indicada: {texto}"
    );
    // Una indicada que no vale no se sustituye por la otra.
    poner_version(&b, "5.0.0");
    let (codigo, texto) = b.correr(&b.opciones(false), Some(&otro), false, 0);
    assert_eq!(codigo, 2, "{texto}");
    assert!(texto.contains("descartada"), "{texto}");
}

/// Un cliente de la 4.x (su servidor MCP) lanzado por `padre`, con su PID.
fn cliente(b: &Banco, pid: u32, padre: Option<u32>) -> ProcesoConOrden {
    let mut p = proceso(pid, &["node", &guion(&b.nodo, "src/server.js")]);
    p.padre = padre;
    p
}

/// Un oído de la 4.x con su PID.
fn oido(b: &Banco, pid: u32) -> ProcesoConOrden {
    proceso(pid, &["node", &guion(&b.nodo, "bin/hook-oido.js")])
}

#[test]
fn con_clientes_abiertos_el_relevo_no_empieza_y_los_nombra_con_quien_los_lanzo() {
    let mut b = Banco::nuevo();
    b.procesos = ProcesosFalsos::con(Some(vec![
        proceso(40, &["C:\\Programas\\Code\\Code.exe"]),
        cliente(&b, 41, Some(40)),
        proceso(42, &["node", &guion(&b.nodo, "bin/panel.js")]),
        oido(&b, 43),
    ]));
    let antes = arbol(&b.nodo);
    // El plan los enumera y dice qué pasará.
    let (codigo, texto) = b.correr(&b.opciones(false), None, true, 0);
    assert_eq!(codigo, 0, "{texto}");
    assert!(texto.contains("Hay 2 cliente(s) abiertos"), "{texto}");
    assert!(texto.contains("el relevo no empezará"), "{texto}");
    assert!(
        texto.contains("PID 41 (src/server.js, lanzado por Code.exe)"),
        "{texto}"
    );
    assert!(
        texto.contains("PID 42 (bin/panel.js, sin cliente"),
        "{texto}"
    );
    // Con --apply no empieza: ni marca, ni oídos, ni parada, ni copia.
    let node = DemonioFalso::nuevo(true, true, None);
    let (codigo, texto) = b.correr_con(&b.opciones(true), None, &node, 0);
    assert_eq!(codigo, 3, "{texto}");
    assert!(
        texto.contains("Tienes 2 cliente(s) abiertos que siguen usando la 4.x"),
        "{texto}"
    );
    assert!(texto.contains("Antigravity, Cursor, VS Code"), "{texto}");
    assert!(texto.contains("--cerrar-clientes"), "{texto}");
    assert!(texto.contains("No se ha tocado nada"), "{texto}");
    assert!(b.procesos.diario.borrow().is_empty(), "no se cierra nada");
    assert_eq!(node.cierres.get(), 0);
    assert_eq!(arbol(&b.nodo), antes, "ni la marca");
    assert!(!b.destino.exists());
    assert!(b.llamadas.borrow().is_empty());
}

/// Caso real: `node src/server.js` bajo `agy.exe --hub`, hijo de `Code.exe`. Decir solo «lanzado por
/// agy.exe» no le dice al usuario qué cerrar: se sube por la cadena de padres hasta el primer editor
/// conocido y se nombra («dentro de VS Code»), sin perder el padre inmediato. Sin editor en la
/// cadena no se inventa ninguno.
#[test]
fn un_cliente_dentro_de_un_editor_nombra_la_aplicacion_que_hay_que_cerrar() {
    let mut b = Banco::nuevo();
    b.procesos = ProcesosFalsos::con(Some(vec![
        proceso(40, &["C:\\Programas\\Code\\Code.exe"]),
        proceso(41, &["C:\\Programas\\Antigravity\\agy.exe", "--hub"]),
        cliente(&b, 42, Some(41)),
        proceso(43, &["C:\\Otros\\lanzador.exe"]),
        cliente(&b, 44, Some(43)),
    ]));
    // Las dos cadenas de juguete: 42 → 41 → 40 y 44 → 43 (sin editor).
    if let Some(l) = b.procesos.lista.borrow_mut().as_mut() {
        l[1].padre = Some(40);
    }
    let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
    assert_eq!(codigo, 3, "{texto}");
    assert!(
        texto.contains("PID 42 (src/server.js, lanzado por agy.exe, dentro de VS Code)"),
        "{texto}"
    );
    assert!(
        texto.contains("PID 44 (src/server.js, lanzado por lanzador.exe)"),
        "{texto}"
    );
    assert!(
        texto.contains("Para soltarlos hay que cerrar: VS Code."),
        "{texto}"
    );
}

/// Si la terminal desde la que se lanza el relevo cuelga de la misma aplicación que hay que cerrar,
/// se avisa: cerrarla cerraría también esta terminal y cortaría el comando. Una terminal que cuelga
/// de otra aplicación (o de ninguna conocida) no provoca el aviso.
#[test]
fn si_la_terminal_cuelga_de_la_aplicacion_a_cerrar_se_avisa() {
    for (ancestro, avisa) in [(45, true), (46, false)] {
        let mut b = Banco::nuevo();
        let mut cursor = proceso(46, &["C:\\Programas\\Cursor\\Cursor.exe"]);
        cursor.padre = None;
        b.procesos = ProcesosFalsos::con(Some(vec![
            proceso(40, &["C:\\Programas\\Code\\Code.exe"]),
            cliente(&b, 42, Some(40)),
            // La terminal del usuario, dentro de otro proceso de la misma aplicación (VS Code).
            proceso(45, &["C:\\Programas\\Code\\Code.exe", "--type=ptyHost"]),
            cursor,
        ]));
        b.procesos.ancestros = vec![ancestro];
        let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
        assert_eq!(codigo, 3, "{texto}");
        assert!(
            texto.contains("Para soltarlos hay que cerrar: VS Code."),
            "{texto}"
        );
        assert_eq!(
            texto.contains("Esta terminal está dentro de VS Code"),
            avisa,
            "{texto}"
        );
    }
}

#[test]
fn con_cerrar_clientes_se_cierran_por_el_mismo_cauce_que_los_oidos_y_el_demonio_nunca() {
    let mut b = Banco::nuevo();
    let demonio = proceso(50, &["node", &guion(&b.nodo, "bin/engramd.js")]);
    b.procesos = ProcesosFalsos::con(Some(vec![cliente(&b, 51, None), oido(&b, 52), demonio]));
    let mut node = DemonioFalso::nuevo(true, true, None);
    node.diario = Some(b.procesos.diario.clone());
    node.proceso = Some((b.procesos.lista.clone(), 50));
    let mut o = b.opciones(true);
    o.cerrar_clientes = true;
    let (codigo, texto) = b.correr_con(&o, None, &node, 0);
    assert_eq!(codigo, 0, "{texto}");
    assert_eq!(
        *b.procesos.diario.borrow(),
        ["terminar 51", "terminar 52", "cierre"],
        "{texto}"
    );
    assert!(texto.contains("Relevo terminado"), "{texto}");
}

#[test]
fn un_oido_que_aparece_durante_la_copia_se_cierra_justo_despues() {
    let mut b = Banco::nuevo();
    b.procesos = ProcesosFalsos::ninguno();
    *b.procesos.aparece_con.borrow_mut() = Some((b.base_nueva(), oido(&b, 60)));
    let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
    assert_eq!(codigo, 0, "{texto}");
    assert_eq!(b.procesos.terminados(), ["terminar 60"]);
    assert_eq!(contar(&b.base_nueva()), 4, "la copia se conserva");
}

#[test]
fn un_oido_que_sigue_apareciendo_se_nombra_y_sale_con_3() {
    let mut b = Banco::nuevo();
    b.procesos = ProcesosFalsos::con(Some(vec![oido(&b, 70)]));
    // Terco que además «reaparece»: terminar dice que murió pero sigue en la lista.
    struct Reaparece(ProcesosFalsos);
    impl Procesos for Reaparece {
        fn listar(&self) -> Result<Vec<ProcesoConOrden>, String> {
            self.0.listar()
        }
        fn terminar(&self, p: Proceso) -> bool {
            self.0
                .diario
                .borrow_mut()
                .push(format!("terminar {}", p.pid));
            true
        }
    }
    let r = Reaparece(std::mem::replace(
        &mut b.procesos,
        ProcesosFalsos::ninguno(),
    ));
    let (mut consola, memoria) = Consola::en_memoria();
    let mundo = Mundo {
        directorio_de_trabajo: b.c.fichero("ws"),
        carpeta_por_defecto: None,
        entradas_de_cliente: Vec::new(),
        bases_en_clientes: Vec::new(),
        base_del_entorno: None,
        ahora_ms: 0,
        demonio_node: &DemonioFalso::nuevo(true, true, None),
        demonio_destino: &DemonioFalso::nuevo(false, true, None),
        procesos: &r,
        tiempos: TIEMPOS,
        arranque: &|_: &Path| None,
        instalar_raiz: &|_: &Path, _: bool, _: &mut Consola| Instalado::Hecha,
        orden: &|_: &Path, resto: &str| format!("engram {resto}"),
    };
    assert_eq!(ejecutar(&b.opciones(true), &mundo, &mut consola), 3);
    let texto = memoria.texto();
    assert!(
        texto.contains("Siguen apareciendo procesos de la 4.x"),
        "{texto}"
    );
    assert!(texto.contains("PID 70 (bin/hook-oido.js)"), "{texto}");
    assert_eq!(r.0.terminados().len(), 5, "con tope de vueltas");
    assert!(!b.destino.exists());
}

#[test]
fn si_la_4x_vuelve_tras_la_copia_no_se_da_por_terminado_y_se_dice_que_falta() {
    // (b) Un cliente que se abre mientras se instala.
    let b = Banco::nuevo();
    *b.procesos.aparece_al_instalar.borrow_mut() = Some(cliente(&b, 80, None));
    let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
    assert_eq!(codigo, 3, "{texto}");
    assert!(
        texto.contains("El relevo no se da por terminado"),
        "{texto}"
    );
    assert!(texto.contains("PID 80 (src/server.js"), "{texto}");
    assert!(!texto.contains("Relevo terminado"), "{texto}");
    assert!(
        texto.contains("desde la copia no estará en la 5.0"),
        "{texto}"
    );
    assert!(texto.contains("repite este comando"), "{texto}");
    // Tras cablear no se dice que Node se arranca solo.
    assert!(!texto.contains("se arranca solo"), "{texto}");
    assert!(texto.contains("«Volver a la 4.x»"), "{texto}");

    // (a) El demonio de la 4.x vuelve después de la copia (aparece el sello, que se escribe tras
    // la comprobación de la copia).
    let b = Banco::nuevo();
    let mut node = DemonioFalso::nuevo(true, true, None);
    node.revive_con = Some(b.destino.join("data").join(sello::NOMBRE));
    let (codigo, texto) = b.correr_con(&b.opciones(true), None, &node, 0);
    assert_eq!(codigo, 3, "{texto}");
    assert!(
        texto.contains("el demonio de la 4.x ha vuelto a arrancar después de la copia"),
        "{texto}"
    );
    assert!(!texto.contains("Relevo terminado"), "{texto}");

    // (c) Alguien escribe en la base de la 4.x mientras se instala: le queda una memoria.
    let b = Banco::nuevo();
    let origen = b.nodo.join("data").join("memories.db");
    *b.al_instalar.borrow_mut() = Some(Box::new(move || {
        use crate::almacen::sqlite::{Conexion, ModoApertura, Sincronizacion};
        let c = Conexion::abrir(
            &origen,
            ModoApertura::LecturaEscritura,
            Sincronizacion::Normal,
        )
        .unwrap();
        c.ejecutar("INSERT INTO memories(id, trigger, lesson, content_hash, created_at, updated_at, type) VALUES (99, 't', 'l', 'tarde', 5, 5, NULL)").unwrap();
        c.punto_de_control(crate::almacen::sqlite::ModoPuntoControl::Truncar)
            .unwrap();
    }));
    let m = b.nodo.join("data").join(marca::NOMBRE);
    let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
    assert_eq!(codigo, 3, "{texto}");
    assert!(
        texto.contains("su base ha cambiado desde la copia"),
        "{texto}"
    );
    // La nueva solo tiene la copia del propio relevo: repetir lo arregla (no se mandan las salidas
    // del código 5).
    assert!(texto.contains("Después repite este comando"), "{texto}");
    assert!(!texto.contains("--dejar-atras"), "{texto}");
    assert!(!m.exists(), "la marca propia se retira al fallar");
    // Y la repetición sustituye la copia por una nueva con lo que faltaba.
    let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
    assert_eq!(codigo, 0, "{texto}");
    assert!(texto.contains("se sustituirá su corpus"), "{texto}");
    assert_eq!(contar(&b.base_nueva()), 5);
}

#[test]
fn tras_el_relevo_queda_el_sello_y_cuenta_lo_que_la_4x_guarde_despues() {
    let b = Banco::nuevo();
    let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
    assert_eq!(codigo, 0, "{texto}");
    let s = sello::leer(&b.destino).unwrap().expect("sello");
    assert_eq!(s.copiada_ms, 0);
    // Con la foto del origen al sellar: mientras no cambie, la salud no necesita contar.
    assert!(s.foto.is_some());
    assert!(sello::origen_como_al_sellar(&s));
    assert_eq!(
        sello::memorias_sin_trasladar(&b.destino, &b.base_nueva()),
        Ok(Some(0))
    );
    use crate::almacen::sqlite::{Conexion, ModoApertura, Sincronizacion};
    Conexion::abrir(
        &s.base_origen,
        ModoApertura::LecturaEscritura,
        Sincronizacion::Normal,
    )
    .unwrap()
    .ejecutar("INSERT INTO memories(id, trigger, lesson, content_hash, created_at, updated_at, type) VALUES (99, 't', 'l', 'tarde', 5, 5, NULL)")
    .unwrap();
    assert_eq!(
        sello::memorias_sin_trasladar(&b.destino, &b.base_nueva()),
        Ok(Some(1))
    );
    assert!(
        !sello::origen_como_al_sellar(&s),
        "la 4.x ha guardado: ya no está como al sellar"
    );
}

#[test]
fn el_cerrojo_de_la_nueva_se_toma_antes_de_parar_su_demonio_y_se_suelta_al_instalar() {
    let b = Banco::nuevo();
    destino_instalado(&b, |r| base_de_node(r, 0));
    let node = DemonioFalso::nuevo(false, true, None);
    let destino = DemonioFalso::nuevo(true, true, None);
    let libre_al_instalar = Rc::new(Cell::new(false));
    let l = libre_al_instalar.clone();
    let raiz = b.destino.clone();
    let datos = b.destino.join("data");
    let d = datos.clone();
    *b.al_instalar.borrow_mut() = Some(Box::new(move || {
        l.set(
            crate::tuberia::arranque::permiso_de_arranque(&raiz).is_ok()
                && cerrojo::relevo_en_curso(&d) == Ok(false),
        );
    }));
    // El cerrojo del relevo, el que mira el propio demonio al arrancar (también cuando lo relanza
    // su gestor de servicios), está tomado ya cuando se le pide el cierre.
    let relevo_al_cerrar = Rc::new(Cell::new(false));
    let r = relevo_al_cerrar.clone();
    *destino.al_cerrar.borrow_mut() = Some(Box::new(move || {
        r.set(cerrojo::relevo_en_curso(&datos) == Ok(true));
    }));
    let (codigo, texto) = b.correr_con_destino(&b.opciones(true), None, &node, &destino, 0);
    assert_eq!(codigo, 0, "{texto}");
    assert!(
        destino.cerrojo_al_cerrar.get(),
        "con el cerrojo tomado, un cliente 5.0 no puede relanzarlo"
    );
    assert!(
        relevo_al_cerrar.get(),
        "con el del relevo tomado, el demonio no arranca aunque lo relance su gestor"
    );
    assert!(
        libre_al_instalar.get(),
        "los dos se sueltan antes de instalar: la instalación arranca el demonio"
    );
}

#[test]
fn un_corpus_que_aparece_en_el_destino_durante_el_relevo_es_una_anomalia() {
    let b = Banco::nuevo();
    let base = b.base_nueva();
    let node = DemonioFalso::nuevo(true, true, None);
    // Lo crea «otro proceso» mientras se para a Node (después del plan, antes de la copia).
    *node.al_cerrar.borrow_mut() = Some(Box::new(move || {
        std::fs::create_dir_all(base.parent().unwrap()).unwrap();
        base_de_node(&base, 2);
    }));
    let (codigo, texto) = b.correr_con(&b.opciones(true), None, &node, 0);
    assert_eq!(codigo, 1, "{texto}");
    assert!(texto.contains("Ha aparecido un corpus"), "{texto}");
    assert!(!texto.contains("Relevo terminado"), "{texto}");
    assert_eq!(contar(&b.base_nueva()), 2, "no se pisa");
    assert!(b.llamadas.borrow().is_empty());
}

#[test]
fn mcp_memory_db_en_el_entorno_detiene_el_relevo_y_vacia_no() {
    let b = Banco::nuevo();
    *b.base_del_entorno.borrow_mut() = Some("/otra/base.db".to_string());
    let antes = arbol(&b.nodo);
    for aplicar in [false, true] {
        let (codigo, texto) = b.correr(&b.opciones(aplicar), None, false, 0);
        assert_eq!(codigo, 3, "{texto}");
        assert!(texto.contains("MCP_MEMORY_DB está definida"), "{texto}");
        assert!(!texto.contains("Copiar el corpus"), "{texto}");
        assert!(
            texto.contains("anótala antes en su .env (línea MCP_MEMORY_DB=/otra/base.db): el relevo la leerá de ahí"),
            "{texto}"
        );
        assert!(texto.contains("No se ha tocado nada"), "{texto}");
    }
    assert_eq!(arbol(&b.nodo), antes);
    assert!(!b.destino.exists());
    // Definida pero vacía: la 4.x vuelve a su sitio por defecto y el relevo sigue.
    *b.base_del_entorno.borrow_mut() = Some(String::new());
    let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
    assert_eq!(codigo, 0, "{texto}");
    assert_eq!(contar(&b.base_nueva()), 4);
}

#[test]
fn con_la_colmena_activa_en_la_4x_se_avisa_del_broker_y_de_los_nodos_5x() {
    let b = Banco::nuevo();
    let env = b.nodo.join(".env");
    let t = std::fs::read_to_string(&env).unwrap();
    std::fs::write(&env, format!("{t}ENGRAM_HIVE=1\n")).unwrap();
    let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
    assert_eq!(codigo, 0, "{texto}");
    assert_eq!(
        texto.matches("bróker 0.8.0 o posterior").count(),
        2,
        "en el plan y en el cierre: {texto}"
    );
    assert!(
        texto.contains("solo intercambia memorias con nodos 5.x"),
        "{texto}"
    );
    // Sin Colmena, nada.
    let b = Banco::nuevo();
    let (_, texto) = b.correr(&b.opciones(false), None, false, 0);
    assert!(!texto.contains("bróker"), "{texto}");
}

/// Linux sin bus de usuario de systemd (contenedores, sesiones ssh mínimas): no se puede registrar el
/// arranque automático, pero todo lo demás está hecho. El relevo debe cerrarse como «hecho con
/// avisos» (mismo código que los demás: 1) diciendo qué quedó hecho, qué falta y cómo arrancar el
/// demonio a mano; antes salía con 1 como un fallo cualquiera, con la vuelta atrás y sin explicar
/// nada de lo ya hecho, y dejaba el relevo sin confirmar.
#[test]
fn sin_bus_de_usuario_el_relevo_se_cierra_hecho_y_dice_que_falta_el_arranque_automatico() {
    let b = Banco::nuevo();
    b.linux_sin_bus.set(true);
    let m = b.nodo.join("data").join(marca::NOMBRE);
    let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
    assert_eq!(codigo, 1, "{texto}");
    assert!(
        texto.contains("Relevo terminado, pero sin arranque automático"),
        "{texto}"
    );
    assert!(texto.contains("copiados y verificados"), "{texto}");
    assert!(
        texto.contains("clientes apuntan ya a la instalación nueva"),
        "{texto}"
    );
    assert!(texto.contains("`engram demonio`"), "{texto}");
    // Hecho de verdad: instalada, sellada, marca retirada y sin la vuelta atrás de un fallo.
    assert_eq!(*b.llamadas.borrow(), [false]);
    assert!(sello::leer(&b.destino).unwrap().is_some(), "{texto}");
    assert!(!m.exists(), "{texto}");
    assert!(!texto.contains("no vuelve a arrancar sola"), "{texto}");
    assert_eq!(contar(&b.base_nueva()), 4);
    // El repaso, ya sin nada por hacer salvo el arranque, sigue diciendo lo mismo y no se rompe.
    let (codigo, _) = b.correr(&b.opciones(true), None, false, 0);
    assert_eq!(codigo, 1);
}

/// Un hook suelto de la 4.x (una sesión abierta conserva sus hooks y cada uno relanza su demonio)
/// cuenta como 4.x viva en la comprobación final.
#[test]
fn un_hook_de_la_4x_en_marcha_al_final_impide_dar_el_relevo_por_terminado() {
    let b = Banco::nuevo();
    *b.procesos.aparece_al_instalar.borrow_mut() = Some(proceso(
        90,
        &["node", &guion(&b.nodo, "bin/hook-user-prompt.js")],
    ));
    let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
    assert_eq!(codigo, 3, "{texto}");
    assert!(texto.contains("PID 90 (bin/hook-user-prompt.js"), "{texto}");
    assert!(!texto.contains("Relevo terminado"), "{texto}");
}

/// Tras un relevo hecho ya no hay pistas que lleven a la 4.x (los clientes apuntan a la 5.0): sin
/// `--desde`, la del sello del destino. Si ya no está, no hay nada que repasar.
#[test]
fn sin_desde_y_sin_4x_a_la_vista_se_repasa_la_del_sello() {
    let b = Banco::nuevo();
    assert_eq!(b.correr(&b.opciones(true), None, false, 0).0, 0);
    let mut o = b.opciones(true);
    o.desde = None;
    let (codigo, texto) = b.correr(&o, None, false, 0);
    assert_eq!(codigo, 0, "{texto}");
    assert!(
        texto.contains("ya se hizo el 1970-01-01: se repasa lo que pueda quedar"),
        "{texto}"
    );
    assert!(
        texto.contains("ya tiene todo el corpus de la 4.x"),
        "{texto}"
    );
    assert!(texto.contains("Relevo terminado"), "{texto}");
    // Si la 4.x sigue en uso, el repaso lo ve (y no se queda en un «no encuentro nada»).
    use crate::almacen::sqlite::{Conexion, ModoApertura, Sincronizacion};
    Conexion::abrir(
        &b.nodo.join("data").join("memories.db"),
        ModoApertura::LecturaEscritura,
        Sincronizacion::Normal,
    )
    .unwrap()
    .ejecutar("INSERT INTO memories(id, trigger, lesson, content_hash, created_at, updated_at, type) VALUES (99, 't', 'l', 'tarde', 5, 5, NULL)")
    .unwrap();
    // Nadie ha usado la nueva (huella del sello): su corpus se sustituye por una copia nueva con lo de la 4.x.
    let (codigo, texto) = b.correr(&o, None, false, 0);
    assert_eq!(codigo, 0, "{texto}");
    assert_eq!(contar(&b.base_nueva()), 5, "{texto}");
    // Sin la 4.x en disco: nada que repasar.
    std::fs::rename(&b.nodo, b.c.fichero("borrada")).unwrap();
    let (codigo, texto) = b.correr(&o, None, false, 0);
    assert_eq!(codigo, 0, "{texto}");
    assert!(
        texto.contains("ya se hizo el 1970-01-01 y esa 4.x ya no está: no hay nada que repasar"),
        "{texto}"
    );
    assert!(!texto.contains("No he encontrado"), "{texto}");
    // Sin sello, el «no encuentro nada» de siempre.
    std::fs::remove_file(b.destino.join("data").join(sello::NOMBRE)).unwrap();
    assert_eq!(b.correr(&o, None, false, 0).0, 2);
}

/// Los procesos vivos de la 4.x NO deciden el origen: con los clientes ya en la 5.0 y sin sello, el
/// relevo no elige una 4.x porque tenga procesos en marcha (en una prueba o en una máquina con la
/// 4.x real viva podría actuar sobre ella). Ni siquiera lista procesos para buscarla; dice cómo
/// seguir con `--desde`.
#[test]
fn los_procesos_vivos_de_la_4x_no_deciden_el_origen_y_el_mensaje_pide_desde() {
    let mut b = Banco::nuevo();
    b.procesos = ProcesosFalsos::con(Some(vec![cliente(&b, 41, None), cliente(&b, 42, None)]));
    let mut o = b.opciones(true);
    o.desde = None;
    let (codigo, texto) = b.correr(&o, None, false, 0);
    assert_eq!(codigo, 2, "{texto}");
    assert!(
        texto.contains("engram relevo --desde <carpeta de tu 4.x>"),
        "{texto}"
    );
    assert_eq!(b.procesos.listados.get(), 0, "no se listan procesos");
    assert!(!b.destino.exists());
    assert!(b.procesos.diario.borrow().is_empty());
}

/// Un relevo ya hecho desde una 4.x que sigue en disco y a la que no apunta ya nadie: el sello la
/// encuentra y el mensaje cuenta la verdad (se hizo el día tal) en vez de «no he encontrado».
#[test]
fn el_sello_encuentra_la_4x_y_el_mensaje_dice_cuando_se_hizo_el_relevo() {
    let b = Banco::nuevo();
    assert_eq!(b.correr(&b.opciones(true), None, false, 0).0, 0);
    let mut o = b.opciones(false);
    o.desde = None;
    let (codigo, texto) = b.correr(&o, None, false, 0);
    assert_eq!(codigo, 0, "{texto}");
    assert!(texto.contains("El relevo desde"), "{texto}");
    assert!(texto.contains("ya se hizo el 1970-01-01"), "{texto}");
    assert!(!texto.contains("No he encontrado"), "{texto}");
}

/// Tras un fallo con Node ya parado y ANTES de la primera instalación, solo se dan consejos que
/// sean verdad: sin entrada de arranque de la 4.x no se manda a `node bin/service.js start` (tras
/// sustituirla arrancaría la 5.0), y sin clientes que apunten a la 4.x no se dice que se arranca
/// sola. Si no paró, no se dice que «sigue parado».
#[test]
fn tras_un_fallo_antes_de_cablear_solo_se_dan_consejos_verdaderos() {
    // Un oído que aparece tras parar a Node y no muere: falla la segunda limpieza.
    let mut b = Banco::nuevo();
    b.procesos.tercos = vec![95];
    *b.procesos.aparece_con.borrow_mut() =
        Some((b.nodo.join("data").join(marca::NOMBRE), oido(&b, 95)));
    let node = DemonioFalso::nuevo(true, true, None);
    let (codigo, texto) = b.correr_con(&b.opciones(true), None, &node, 0);
    assert_eq!(codigo, 3, "{texto}");
    assert_eq!(
        node.cierres.get(),
        0,
        "falla en la primera limpieza: {texto}"
    );
    assert!(!texto.contains("sigue parado"), "no lo paró: {texto}");

    let b = Banco::nuevo();
    let node = DemonioFalso::nuevo(true, true, None);
    // Falla tras pararlo: un cliente aparece en la segunda limpieza (aparece al poner la marca no:
    // al pedir el cierre).
    let pid = cliente(&b, 96, None);
    let lista = b.procesos.lista.clone();
    *node.al_cerrar.borrow_mut() = Some(Box::new(move || {
        if let Some(l) = lista.borrow_mut().as_mut() {
            l.push(pid);
        }
    }));
    let (codigo, texto) = b.correr_con(&b.opciones(true), None, &node, 0);
    assert_eq!(codigo, 3, "{texto}");
    assert!(texto.contains("sigue parado"), "{texto}");
    assert!(!texto.contains("node bin/service.js start"), "{texto}");
    assert!(!texto.contains("se arranca solo"), "{texto}");
    assert!(texto.contains("«Volver a la 4.x»"), "{texto}");
}

/// `--dejar-atras`: con memorias de la 4.x que faltan en la nueva, el relevo se completa sin
/// traerlas (siguen en la 4.x, intactas) y deja el sello con el instante de esta pasada. Sin la
/// opción, código 5 y nada tocado.
#[test]
fn con_dejar_atras_el_relevo_se_completa_sin_traer_lo_que_falta() {
    let b = Banco::nuevo();
    let bytes = destino_instalado(&b, base_con_una_propia);
    let antes = arbol(&b.nodo);
    let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
    assert_eq!(codigo, SALIDA_SIN_FUSION, "{texto}");
    assert!(texto.contains("repite con --dejar-atras"), "{texto}");
    assert!(!texto.contains("engram importar"), "{texto}");
    assert_eq!(std::fs::read(b.base_nueva()).unwrap(), bytes);
    assert!(sello::leer(&b.destino).unwrap().is_none());

    let mut o = b.opciones(true);
    o.dejar_atras = true;
    let (codigo, texto) = b.correr(&o, None, false, 0);
    assert_eq!(codigo, 0, "{texto}");
    assert!(
        texto.contains("Se dejan en la 4.x 3 memoria(s) que no están en la instalación nueva: no se borran, siguen en"),
        "{texto}"
    );
    assert!(texto.contains("Relevo terminado"), "{texto}");
    assert_eq!(contar(&b.base_nueva()), 1, "no se trae nada");
    assert_eq!(arbol(&b.nodo), antes, "la 4.x intacta");
    assert!(sello::leer(&b.destino).unwrap().is_some(), "sellada");
    assert_eq!(*b.llamadas.borrow(), [false], "se instala y cablea");
}

/// Sin sello, un destino que viene de un relevo anterior y del que se borró algo (una pendiente
/// cumplida) no se queda en el 5 si la 4.x no ha cambiado desde la copia: la huella de sus memorias
/// es la que anotó la migración del destino. Si la 4.x cambió, manda la regla de siempre.
#[test]
fn sin_sello_un_origen_identico_al_copiado_no_deja_nada_atras() {
    use crate::almacen::sqlite::{Conexion, ModoApertura, Sincronizacion};
    let b = Banco::nuevo();
    let origen = b.nodo.join("data").join("memories.db");
    destino_instalado(&b, |r| {
        std::fs::copy(&origen, r).unwrap();
        let c = Conexion::abrir(r, ModoApertura::LecturaEscritura, Sincronizacion::Normal).unwrap();
        crate::almacen::esquema::preparar(&c).unwrap();
        c.ejecutar("DELETE FROM memories WHERE id = 2").unwrap();
    });
    assert!(b
        .destino
        .join("data")
        .join("pre-5.0.0")
        .join("migracion.json")
        .is_file());
    let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
    assert_eq!(codigo, 0, "{texto}");
    assert!(
        texto.contains("ya tiene todo el corpus de la 4.x"),
        "{texto}"
    );
    assert!(sello::leer(&b.destino).unwrap().is_some());

    // La 4.x cambió después de la copia. Aunque la nueva no tenga nada que no esté en la 4.x, sin
    // sello no se puede demostrar que nadie la haya usado (una memoria borrada o editada en ella no
    // deja rastro en un recuento): no se sustituye, se detiene con 5.
    let b = Banco::nuevo();
    let origen = b.nodo.join("data").join("memories.db");
    let copia = origen.clone();
    destino_instalado(&b, move |r| {
        std::fs::copy(&copia, r).unwrap();
        let c = Conexion::abrir(r, ModoApertura::LecturaEscritura, Sincronizacion::Normal).unwrap();
        crate::almacen::esquema::preparar(&c).unwrap();
    });
    Conexion::abrir(&origen, ModoApertura::LecturaEscritura, Sincronizacion::Normal)
        .unwrap()
        .ejecutar("INSERT INTO memories(id, trigger, lesson, content_hash, created_at, updated_at, type) VALUES (99, 't', 'l', 'tarde', 5, 5, NULL)")
        .unwrap();
    let bytes = std::fs::read(b.base_nueva()).unwrap();
    let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
    assert_eq!(codigo, SALIDA_SIN_FUSION, "{texto}");
    assert!(
        texto.contains("La instalación nueva ya tiene memorias (4 registros en total: memorias, preferencias, pendientes y traspasos de sesión) y a la 4.x le quedan 1 que no están en ella."),
        "{texto}"
    );
    assert!(
        texto.contains("borra TODO lo guardado en la 5.0"),
        "{texto}"
    );
    assert!(!texto.contains("se sustituirá"), "{texto}");
    assert_eq!(std::fs::read(b.base_nueva()).unwrap(), bytes, "no se toca");
}

/// Al copiar, migra la base de la nueva como lo haría la primera instalación de verdad.
fn migrar_al_instalar(b: &Banco) {
    let base = b.base_nueva();
    *b.al_instalar.borrow_mut() = Some(Box::new(move || {
        use crate::almacen::sqlite::{Conexion, ModoApertura, Sincronizacion};
        let c = Conexion::abrir(
            &base,
            ModoApertura::LecturaEscritura,
            Sincronizacion::Normal,
        )
        .unwrap();
        crate::almacen::esquema::preparar(&c).unwrap();
    }));
}

/// Recopia: relevo cortado o hecho, la 4.x sigue en uso y se repite. La nueva solo tiene la copia
/// del propio relevo (la huella del sello lo demuestra): se sustituye por una copia nueva y verificada, y
/// queda como tras un primer relevo (migrada de nuevo, su `pre-5.0.0` y su informe nuevos, sello con
/// el instante de esta copia, sin restos).
#[test]
fn una_nueva_sin_nada_propio_se_sustituye_por_una_copia_nueva_de_la_4x() {
    use crate::almacen::sqlite::{Conexion, ModoApertura, Sincronizacion};
    let b = Banco::nuevo();
    migrar_al_instalar(&b);
    assert_eq!(b.correr(&b.opciones(true), None, false, 0).0, 0);
    let datos = b.destino.join("data");
    assert!(datos.join("pre-5.0.0").join("migracion.json").is_file());
    let origen = b.nodo.join("data").join("memories.db");
    let c = Conexion::abrir(
        &origen,
        ModoApertura::LecturaEscritura,
        Sincronizacion::Normal,
    )
    .unwrap();
    for id in 11..=13 {
        c.preparar("INSERT INTO memories(id, trigger, lesson, content_hash, created_at, updated_at, type) VALUES (?1, 't', 'l', ?2, 5, 5, NULL)")
            .unwrap()
            .ejecutar(&[&id, &format!("nueva-{id}")])
            .unwrap();
    }
    c.punto_de_control(crate::almacen::sqlite::ModoPuntoControl::Truncar)
        .unwrap();
    drop(c);
    // El plan lo anuncia sin tocar nada.
    let (codigo, texto) = b.correr(&b.opciones(false), None, false, 0);
    assert_eq!(codigo, 0, "{texto}");
    assert!(
        texto.contains("La instalación nueva está tal como la dejó el relevo (4 registros en total: memorias, preferencias, pendientes y traspasos de sesión; nadie la ha usado) y la 4.x ha cambiado desde entonces: se sustituirá su corpus por una copia nueva del de la 4.x."),
        "{texto}"
    );
    assert_eq!(contar(&b.base_nueva()), 4);
    // Con --apply: sustituida, migrada otra vez y con los recuentos iguales a los de la 4.x.
    migrar_al_instalar(&b);
    let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
    assert_eq!(codigo, 0, "{texto}");
    assert!(
        texto.contains("Corpus de la instalación nueva sustituido por una copia nueva y verificada del de la 4.x (antes 4 registros, ahora 7 registros; se cuentan memorias, preferencias, pendientes y traspasos de sesión)."),
        "{texto}"
    );
    assert_eq!(contar(&b.base_nueva()), 7);
    assert_eq!(contar(&origen), 7);
    // Su migración es la de la base nueva: el informe anota las 7 de antes de migrarla.
    let anotada =
        crate::almacen::esquema::huella_antes_de_migrar(&b.base_nueva(), "memories").unwrap();
    assert_eq!(anotada.filas, 7);
    let nombres: Vec<String> = std::fs::read_dir(&datos)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        nombres
            .iter()
            .any(|n| n.starts_with("pre-5.0.0.sustituida-")),
        "la copia previa de la base anterior se aparta, no se borra: {nombres:?}"
    );
    assert!(
        !nombres
            .iter()
            .any(|n| n.contains(".relevo-nueva") || n.starts_with("memories.db.sustituida")),
        "sin restos: {nombres:?}"
    );
    assert_eq!(
        sello::memorias_sin_trasladar(&b.destino, &b.base_nueva()),
        Ok(Some(0))
    );
}

/// Una memoria editada en la nueva es contenido suyo: no se sustituye nada, código 5.
#[test]
fn una_nueva_con_una_memoria_editada_no_se_sustituye() {
    use crate::almacen::sqlite::{Conexion, ModoApertura, Sincronizacion};
    let b = Banco::nuevo();
    assert_eq!(b.correr(&b.opciones(true), None, false, 0).0, 0);
    Conexion::abrir(
        &b.base_nueva(),
        ModoApertura::LecturaEscritura,
        Sincronizacion::Normal,
    )
    .unwrap()
    .ejecutar("UPDATE memories SET lesson = 'editada', content_hash = 'h2-editada' WHERE id = 2")
    .unwrap();
    Conexion::abrir(
        &b.nodo.join("data").join("memories.db"),
        ModoApertura::LecturaEscritura,
        Sincronizacion::Normal,
    )
    .unwrap()
    .ejecutar("INSERT INTO memories(id, trigger, lesson, content_hash, created_at, updated_at, type) VALUES (99, 't', 'l', 'tarde', 5, 5, NULL)")
    .unwrap();
    let bytes = std::fs::read(b.base_nueva()).unwrap();
    let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
    assert_eq!(codigo, SALIDA_SIN_FUSION, "{texto}");
    assert!(!texto.contains("se sustituirá"), "{texto}");
    assert_eq!(std::fs::read(b.base_nueva()).unwrap(), bytes);
}

/// Inserta en la base de la 4.x una memoria creada en el instante 5 (`ahora_ms` de las pruebas es 0).
fn escribir_en_la_4x(b: &Banco, id: i64) {
    use crate::almacen::sqlite::{Conexion, ModoApertura, Sincronizacion};
    Conexion::abrir(
        &b.nodo.join("data").join("memories.db"),
        ModoApertura::LecturaEscritura,
        Sincronizacion::Normal,
    )
    .unwrap()
    .preparar("INSERT INTO memories(id, trigger, lesson, content_hash, created_at, updated_at, type) VALUES (?1, 't', 'l', ?2, 5, 5, NULL)")
    .unwrap()
    .ejecutar(&[&id, &format!("tarde-{id}")])
    .unwrap();
}

/// Lo borrado en la 5.0 tras el relevo no deja nada «propio» por contenido, pero la nueva ya se ha
/// usado: antes se tomaba por recopiable y la sustitución deshacía ese borrado. Ahora solo se
/// recopia si la huella de su `memories` es la que anotó el sello: aquí no, así que código 5.
#[test]
fn una_nueva_de_la_que_se_ha_borrado_algo_no_se_sustituye() {
    use crate::almacen::sqlite::{Conexion, ModoApertura, Sincronizacion};
    let b = Banco::nuevo();
    migrar_al_instalar(&b);
    assert_eq!(b.correr(&b.opciones(true), None, false, 0).0, 0);
    Conexion::abrir(
        &b.base_nueva(),
        ModoApertura::LecturaEscritura,
        Sincronizacion::Normal,
    )
    .unwrap()
    .ejecutar("DELETE FROM memories WHERE id = 2")
    .unwrap();
    escribir_en_la_4x(&b, 99);
    let bytes = std::fs::read(b.base_nueva()).unwrap();
    let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
    assert_eq!(codigo, SALIDA_SIN_FUSION, "{texto}");
    assert!(!texto.contains("se sustituirá"), "{texto}");
    assert!(
        texto.contains("borra TODO lo guardado en la 5.0"),
        "{texto}"
    );
    assert_eq!(std::fs::read(b.base_nueva()).unwrap(), bytes, "no se toca");
}

/// Con la nueva intacta, `--dejar-atras` no deja nada atrás: gana la recopia (la misma decisión en
/// el plan y en la ejecución) y la salida lo dice.
#[test]
fn con_la_nueva_intacta_dejar_atras_no_hace_falta_y_se_recopia() {
    let b = Banco::nuevo();
    migrar_al_instalar(&b);
    assert_eq!(b.correr(&b.opciones(true), None, false, 0).0, 0);
    escribir_en_la_4x(&b, 99);
    let mut o = b.opciones(false);
    o.dejar_atras = true;
    let (codigo, plan) = b.correr(&o, None, false, 0);
    assert_eq!(codigo, 0, "{plan}");
    assert!(plan.contains("se sustituirá su corpus"), "{plan}");
    assert!(plan.contains("--dejar-atras no hace falta"), "{plan}");
    assert!(!plan.contains("Se dejan en la 4.x"), "{plan}");
    migrar_al_instalar(&b);
    o.aplicar = true;
    let (codigo, texto) = b.correr(&o, None, false, 0);
    assert_eq!(codigo, 0, "{texto}");
    assert!(texto.contains("--dejar-atras no hace falta"), "{texto}");
    assert!(
        texto.contains("sustituido por una copia nueva y verificada"),
        "{texto}"
    );
    assert_eq!(contar(&b.base_nueva()), 5, "trae la que faltaba");
}

/// Pasada «ya completo» (no copia): si la 4.x escribe una memoria después del plan y antes de
/// pararse, la comprobación final la ve (foto del plan, recuento) y no se da por terminado.
#[test]
fn en_una_pasada_sin_copia_lo_escrito_en_la_4x_durante_el_relevo_no_se_da_por_bueno() {
    let b = Banco::nuevo();
    migrar_al_instalar(&b);
    assert_eq!(b.correr(&b.opciones(true), None, false, 0).0, 0);
    let node = DemonioFalso::nuevo(true, true, None);
    let banco = &b;
    let nodo = b.nodo.clone();
    *node.al_cerrar.borrow_mut() = Some(Box::new(move || {
        use crate::almacen::sqlite::{Conexion, ModoApertura, Sincronizacion};
        Conexion::abrir(
            &nodo.join("data").join("memories.db"),
            ModoApertura::LecturaEscritura,
            Sincronizacion::Normal,
        )
        .unwrap()
        .ejecutar("INSERT INTO memories(id, trigger, lesson, content_hash, created_at, updated_at, type) VALUES (98, 't', 'l', 'al-pararse', 5, 5, NULL)")
        .unwrap();
    }));
    let (codigo, texto) = banco.correr_con(&b.opciones(true), None, &node, 0);
    assert_eq!(codigo, 3, "{texto}");
    assert!(
        texto.contains("ya tiene todo el corpus de la 4.x"),
        "{texto}"
    );
    assert!(
        texto.contains("le quedan 1 memoria(s) que no están en la 5.0"),
        "{texto}"
    );
    assert!(
        texto.contains("su corpus se sustituirá por una copia nueva"),
        "nadie ha usado la nueva: repetir lo arregla: {texto}"
    );
    assert!(!texto.contains("Relevo terminado"), "{texto}");
}

/// Todos los clientes listados son huérfanos (su cliente ya se cerró): el titular lo dice y ofrece
/// --cerrar-clientes; sigue siendo un 3 y no se cierra nada sin la opción.
#[test]
fn si_todos_los_clientes_son_huerfanos_se_dice_y_se_ofrece_cerrarlos() {
    let mut b = Banco::nuevo();
    b.procesos = ProcesosFalsos::con(Some(vec![
        proceso(1, &["/sbin/init"]),
        cliente(&b, 41, Some(1)),
        cliente(&b, 42, None),
    ]));
    let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
    assert_eq!(codigo, 3, "{texto}");
    assert!(
        texto.contains("Quedan 2 proceso(s) de la 4.x que ya no pertenecen a ningún cliente abierto. Repite con --cerrar-clientes para cerrarlos (no guardan datos). No se ha tocado nada."),
        "{texto}"
    );
    assert!(
        texto.contains(
            "PID 41 (src/server.js, sin cliente: se quedó abierto al cerrarse quien lo lanzó)"
        ),
        "{texto}"
    );
    assert!(!texto.contains("lanzado por init"), "{texto}");
    assert!(!texto.contains("ciérralos (Claude Code"), "{texto}");
    assert!(b.procesos.diario.borrow().is_empty());
}

/// Repaso con el demonio de la 4.x otra vez en marcha: tras pararlo se dice quién lo resucitó.
#[test]
fn en_un_repaso_con_la_4x_resucitada_se_explica_por_que() {
    let b = Banco::nuevo();
    assert_eq!(b.correr(&b.opciones(true), None, false, 0).0, 0);
    let node = DemonioFalso::nuevo(true, true, None);
    let (codigo, texto) = b.correr_con(&b.opciones(true), None, &node, 0);
    assert_eq!(codigo, 0, "{texto}");
    assert!(
        texto.contains("El demonio de la 4.x estaba otra vez en marcha: lo ha vuelto a arrancar una sesión o un cliente abierto desde antes del traslado. Ciérralo y vuelve a abrirlo para que use la 5.0."),
        "{texto}"
    );
    // En un primer relevo no se dice.
    let b = Banco::nuevo();
    let node = DemonioFalso::nuevo(true, true, None);
    let (_, texto) = b.correr_con(&b.opciones(true), None, &node, 0);
    assert!(!texto.contains("estaba otra vez en marcha"), "{texto}");
}

/// Con `MCP_MEMORY_DB` en el `.env` de la 4.x, el plan dice qué fichero copia.
#[test]
fn el_plan_nombra_la_base_si_no_esta_en_su_sitio() {
    let b = Banco::nuevo();
    let otra = b.c.fichero("otra-base.db");
    std::fs::copy(b.nodo.join("data").join("memories.db"), &otra).unwrap();
    let env = b.nodo.join(".env");
    let t = std::fs::read_to_string(&env).unwrap();
    std::fs::write(&env, format!("{t}MCP_MEMORY_DB={}\n", otra.display())).unwrap();
    let (codigo, texto) = b.correr(&b.opciones(false), None, false, 0);
    assert_eq!(codigo, 0, "{texto}");
    assert!(
        texto.contains(&format!("Copiar el corpus (de {}, ", otra.display())),
        "{texto}"
    );
    // En su sitio de siempre no se nombra.
    let b = Banco::nuevo();
    let (_, texto) = b.correr(&b.opciones(false), None, false, 0);
    assert!(!texto.contains("Copiar el corpus (de "), "{texto}");
}

/// El plan solo anuncia las copias que el traslado va a hacer: con el modelo ya en el destino (un
/// relevo repetido) no dice «Copiar el modelo»; sin él, sí.
#[test]
fn el_plan_no_anuncia_copiar_un_modelo_que_ya_esta_en_el_destino() {
    let b = Banco::nuevo();
    let (_, antes) = b.correr(&b.opciones(false), None, false, 0);
    assert!(antes.contains("Copiar el modelo embebedor"), "{antes}");
    assert!(antes.contains("Copiar el modelo reranker"), "{antes}");

    let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
    assert_eq!(codigo, 0, "{texto}");
    let (_, repetido) = b.correr(&b.opciones(false), None, false, 0);
    assert!(!repetido.contains("Copiar el modelo"), "{repetido}");
    assert!(
        repetido.contains("El modelo embebedor ya está en la instalación nueva"),
        "{repetido}"
    );
}

/// Ruta que el plan y el traslado usan para un modelo de la instalación nueva (sin `.env` propio:
/// la de por defecto).
fn modelo_del_destino(b: &Banco, m: crate::modelos::descarga::Modelo) -> PathBuf {
    let cfg = super::config::de_la_instalacion_nueva(&b.destino).unwrap();
    m.ruta(&cfg, &b.destino)
}

/// Causa raíz: la rama `Copiar | Descartar(_)` del plan anunciaba «Copiar el modelo…» también cuando
/// el traslado lo iba a dejar como estaba. Un modelo distinto ya presente y un origen que no es un
/// GGUF se anuncian con el motivo real, el mismo texto que el traslado.
#[test]
fn el_plan_dice_por_que_no_copia_un_modelo_que_el_traslado_descartara() {
    use crate::modelos::descarga::Modelo;
    // Destino con otro contenido: se conserva y no se pisa.
    let b = Banco::nuevo();
    assert_eq!(b.correr(&b.opciones(true), None, false, 0).0, 0);
    std::fs::write(modelo_del_destino(&b, Modelo::Embebedor), b"GGUF-otro").unwrap();
    let (_, plan) = b.correr(&b.opciones(false), None, false, 0);
    assert!(!plan.contains("Copiar el modelo embebedor"), "{plan}");
    assert!(
        plan.contains(
            "El modelo embebedor no se copiará (ya hay uno distinto en el destino y no se pisa)"
        ),
        "{plan}"
    );
    // El otro modelo sigue idéntico y se dice como siempre.
    assert!(
        plan.contains("El modelo reranker ya está en la instalación nueva"),
        "{plan}"
    );

    // Origen que no es un GGUF: el traslado lo descarta por formato.
    let b = Banco::nuevo();
    std::fs::write(
        b.nodo
            .join("data")
            .join("models")
            .join("bge-reranker-v2-m3-Q8_0.gguf"),
        b"no es un gguf",
    )
    .unwrap();
    let (_, plan) = b.correr(&b.opciones(false), None, false, 0);
    assert!(!plan.contains("Copiar el modelo reranker"), "{plan}");
    assert!(
        plan.contains("El modelo reranker no se copiará (el origen no tiene el formato esperado)"),
        "{plan}"
    );
    assert!(plan.contains("Copiar el modelo embebedor"), "{plan}");
}

/// Causa raíz: el traslado añadía «(se descargará con `engram preparar`)» a TODO modelo descartado,
/// también al que ya existe distinto en el destino (que no se descarga: se conserva). Cada motivo
/// dice su consecuencia.
#[test]
fn el_traslado_de_un_modelo_distinto_en_el_destino_no_promete_descargarlo() {
    use crate::modelos::descarga::Modelo;
    let b = Banco::nuevo();
    assert_eq!(b.correr(&b.opciones(true), None, false, 0).0, 0);
    std::fs::write(modelo_del_destino(&b, Modelo::Embebedor), b"GGUF-otro").unwrap();
    let (_, texto) = b.correr(&b.opciones(true), None, false, 0);
    let linea = texto
        .lines()
        .find(|l| l.contains("Modelo embebedor: no se copia"))
        .unwrap_or_else(|| panic!("{texto}"));
    assert!(
        linea.contains("ya hay uno distinto en el destino y no se pisa"),
        "{linea}"
    );
    assert!(!linea.contains("se descargará"), "{linea}");
}

/// Causa raíz: el plan decía «ya están en la instalación nueva: no se copian» también de un fichero
/// del usuario que existe DISTINTO en el destino, que el traslado deja sin pisar y así lo cuenta.
#[test]
fn el_plan_distingue_un_fichero_del_usuario_igual_de_uno_distinto_en_el_destino() {
    let b = Banco::nuevo();
    assert_eq!(b.correr(&b.opciones(true), None, false, 0).0, 0);
    // Todos iguales: se dice como siempre.
    let (_, igual) = b.correr(&b.opciones(false), None, false, 0);
    assert!(
        igual.contains("ya están en la instalación nueva: no se copian"),
        "{igual}"
    );
    std::fs::write(
        crate::rutas::Rutas::desde_raiz(&b.destino)
            .datos()
            .join("hive-identity.json"),
        "{\"id\":\"otro\"}",
    )
    .unwrap();
    let (_, plan) = b.correr(&b.opciones(false), None, false, 0);
    assert!(
        !plan.contains("ya están en la instalación nueva: no se copian"),
        "{plan}"
    );
    assert!(
        plan.contains(
            "Fichero del usuario hive-identity.json: no se copiará (ya hay uno distinto en el destino y no se pisa)"
        ),
        "{plan}"
    );
}

/// Causa raíz: `unwrap_or(Previsto::Copiar)` tragaba el error de la comparación y el plan afirmaba
/// una copia que no se sabía si ocurriría. Con el `.env` de la instalación nueva ilegible (aquí, una
/// carpeta en su sitio) no se sabe a dónde irían los modelos: el plan avisa con la causa.
#[test]
fn el_plan_avisa_si_no_pudo_comparar_un_modelo() {
    let b = Banco::nuevo();
    assert_eq!(b.correr(&b.opciones(true), None, false, 0).0, 0);
    let env = b.destino.join(".env");
    let _ = std::fs::remove_file(&env);
    std::fs::create_dir_all(&env).unwrap();
    let (_, plan) = b.correr(&b.opciones(false), None, false, 0);
    assert!(!plan.contains("Copiar el modelo"), "{plan}");
    assert!(
        plan.contains("No se pudo comparar el modelo embebedor con la instalación nueva ("),
        "{plan}"
    );
    assert!(
        plan.contains("No se pudo comparar el modelo reranker con la instalación nueva ("),
        "{plan}"
    );
}

/// El plan no afirma que la 4.x «no se modifica» a secas: el relevo le pide el cierre a su demonio,
/// le pone una marca temporal y le cambia el arranque y los clientes. Lo dice con la frase única.
#[test]
fn el_plan_no_dice_que_la_4x_no_se_modifica_a_secas() {
    let b = Banco::nuevo();
    let (_, texto) = b.correr(&b.opciones(false), None, false, 0);
    assert!(!texto.to_lowercase().contains("no se modifica"), "{texto}");
    assert!(texto.contains(super::LA_4X_QUEDA), "{texto}");
}

/// El desenlace de la instalación de juguete a partir de un código, como lo traduce el dueño de la
/// tabla (`primera`): 0 hecha, el del modelo, y cualquier otro un fallo.
fn instalado(codigo: i32) -> Instalado {
    match codigo {
        0 => Instalado::Hecha,
        c if c == primera::SALIDA_SIN_MODELO => Instalado::SinModelo,
        c => Instalado::Fallo(c),
    }
}

/// La instalación deja clientes en la 4.x: el relevo se CIERRA como hecho (marca retirada, sello,
/// comprobación final) y sale con 1 y su cierre, sin la vuelta atrás. El repaso, ya sin clientes en
/// la 4.x, da 0.
#[test]
fn con_clientes_que_quedan_en_la_4x_el_relevo_se_cierra_hecho_y_el_repaso_da_0() {
    let b = Banco::nuevo();
    let m = b.nodo.join("data").join(marca::NOMBRE);
    b.queda_node.set(Some(2));
    let node = DemonioFalso::nuevo(true, true, None);
    let (codigo, texto) = b.correr_con(&b.opciones(true), None, &node, 0);
    assert_eq!(codigo, 1, "{texto}");
    assert!(
        texto.contains("Relevo terminado, pero quedan 2 sitio(s) que siguen arrancando la 4.x (ver arriba): lo que guarden esos clientes irá a la base vieja. Arréglalos como se indica y repite `engram relevo --apply` para comprobarlo."),
        "{texto}"
    );
    assert!(!texto.contains("La instalación no terminó"), "{texto}");
    assert!(
        !texto.contains("Volver a la 4.x"),
        "sin vuelta atrás: {texto}"
    );
    assert!(!texto.contains("sigue parado"), "{texto}");
    assert!(!m.exists(), "la marca se retira: el relevo está hecho");
    assert!(sello::leer(&b.destino).unwrap().is_some(), "sellada");
    assert_eq!(contar(&b.base_nueva()), 4);
    // Arreglados los clientes, el repaso lo comprueba y da 0.
    b.queda_node.set(None);
    let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
    assert_eq!(codigo, 0, "{texto}");
    assert!(texto.contains("Relevo terminado. La 4.x"), "{texto}");
    // Y si siguen ahí, el repaso vuelve a decirlo con 1.
    b.queda_node.set(Some(1));
    let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
    assert_eq!(codigo, 1, "{texto}");
    assert!(texto.contains("quedan 1 sitio(s)"), "{texto}");
}

/// Un paso de la instalación que falla de verdad sigue siendo un fallo: marca soltada y vuelta.
#[test]
fn un_fallo_de_la_instalacion_no_se_confunde_con_clientes_en_la_4x() {
    let b = Banco::nuevo();
    let m = b.nodo.join("data").join(marca::NOMBRE);
    let (codigo, texto) = b.correr(&b.opciones(true), None, false, 1);
    assert_eq!(codigo, 1, "{texto}");
    assert!(texto.contains("La instalación no terminó"), "{texto}");
    assert!(texto.contains("«Volver a la 4.x»"), "{texto}");
    assert!(!texto.contains("Relevo terminado"), "{texto}");
    assert!(!m.exists(), "la marca propia se suelta");
}

/// La base de la instalación nueva nunca puede ser la de la 4.x ni caer dentro de su carpeta (por
/// su `.env`, también relativa a la raíz nueva): código 3 en el plan y al aplicar, sin tocar nada.
#[test]
fn una_base_de_destino_que_es_la_de_la_4x_detiene_el_relevo() {
    let origen_abs = |b: &Banco| b.nodo.join("data").join("memories.db");
    for relativa in [false, true] {
        let b = Banco::nuevo();
        instalacion::marcar(&b.destino).unwrap();
        let valor = if relativa {
            "../nodo/data/memories.db".to_string()
        } else {
            origen_abs(&b).display().to_string()
        };
        std::fs::write(b.destino.join(".env"), format!("MCP_MEMORY_DB={valor}\n")).unwrap();
        let antes = arbol(&b.nodo);
        for aplicar in [false, true] {
            let (codigo, texto) = b.correr(&b.opciones(aplicar), None, false, 0);
            assert_eq!(codigo, 3, "relativa={relativa}: {texto}");
            assert!(
                texto.contains("es la de la 4.x o está dentro de su carpeta"),
                "{texto}"
            );
            assert!(texto.contains("No se ha tocado nada"), "{texto}");
        }
        assert_eq!(arbol(&b.nodo), antes, "la 4.x intacta");
        assert!(b.llamadas.borrow().is_empty(), "no se instala");
    }
}

/// Un cliente que lanza esta 4.x con otra base en su `env`: la 4.x usa esa, no la de su `.env`, y
/// antes el relevo copiaba la del `.env`. Se detiene con 3 en el plan y con `--apply`, con el mismo
/// remedio que la variable de entorno. Si la base del `env` es la misma que la del `.env`, o el
/// cliente es de otra 4.x, no estorba.
#[test]
fn un_cliente_que_pasa_otra_base_en_su_env_detiene_el_relevo() {
    let b = Banco::nuevo();
    let antes = arbol(&b.nodo);
    let fichero = b.c.fichero("home").join(".claude.json");
    *b.bases_en_clientes.borrow_mut() = vec![BaseEnCliente {
        raiz: b.nodo.clone(),
        base: "/otra/base.db".to_string(),
        fichero: fichero.to_string_lossy().into_owned(),
    }];
    for aplicar in [false, true] {
        let (codigo, texto) = b.correr(&b.opciones(aplicar), None, false, 0);
        assert_eq!(codigo, 3, "{texto}");
        assert!(
            texto.contains(
                "Un cliente lanza esta 4.x con MCP_MEMORY_DB=/otra/base.db en su configuración"
            ),
            "{texto}"
        );
        assert!(texto.contains(&*fichero.to_string_lossy()), "{texto}");
        assert!(
            texto.contains("anótala en su .env (línea MCP_MEMORY_DB=/otra/base.db)"),
            "{texto}"
        );
        assert!(texto.contains("No se ha tocado nada"), "{texto}");
    }
    assert_eq!(arbol(&b.nodo), antes);
    assert!(!b.destino.exists());

    // La misma base que la del `.env` (con otra grafía de la ruta) y la de otra 4.x: se sigue.
    let base = b.nodo.join("data").join("memories.db");
    *b.bases_en_clientes.borrow_mut() = vec![
        BaseEnCliente {
            raiz: b.nodo.clone(),
            base: base.canonicalize().unwrap().to_string_lossy().into_owned(),
            fichero: "a".to_string(),
        },
        BaseEnCliente {
            raiz: b.c.fichero("otra-4x"),
            base: "/otra/base.db".to_string(),
            fichero: "b".to_string(),
        },
    ];
    let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
    assert_eq!(codigo, 0, "{texto}");
    assert_eq!(contar(&b.base_nueva()), 4);
}

/// `MCP_MEMORY_DB` relativa en el `.env` de la 4.x: su demonio la abre desde su raíz, así que el
/// relevo la busca ahí y no en su propio directorio de trabajo.
#[test]
fn una_base_relativa_en_el_env_de_la_4x_se_busca_desde_su_raiz() {
    let b = Banco::nuevo();
    let datos = b.nodo.join("data");
    std::fs::rename(datos.join("memories.db"), datos.join("otra.db")).unwrap();
    let env = b.nodo.join(".env");
    let t = std::fs::read_to_string(&env).unwrap();
    std::fs::write(&env, format!("{t}MCP_MEMORY_DB=data/otra.db\n")).unwrap();
    let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
    assert_eq!(codigo, 0, "{texto}");
    assert!(
        texto.contains("otra.db"),
        "se dice qué fichero se copia: {texto}"
    );
    assert_eq!(contar(&b.base_nueva()), 4);
}

/// Sin base donde dice el `.env` de la 4.x: el plan y el cierre lo avisan (la 5.0 empieza vacía) y
/// dicen qué hacer; el relevo termina con 0.
#[test]
fn una_4x_sin_base_se_avisa_en_el_plan_y_en_el_cierre() {
    let b = Banco::nuevo();
    std::fs::remove_file(b.nodo.join("data").join("memories.db")).unwrap();
    let aviso = "no tiene ninguna base con memorias en";
    let (codigo, plan) = b.correr(&b.opciones(false), None, false, 0);
    assert_eq!(codigo, 0, "{plan}");
    assert!(plan.contains(aviso), "{plan}");
    assert!(!plan.contains("Copiar el corpus"), "{plan}");
    let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
    assert_eq!(codigo, 0, "{texto}");
    let cierre = texto.split("Relevo terminado").nth(1).unwrap_or_default();
    assert!(cierre.contains(aviso), "{texto}");
    assert!(
        cierre.contains("la 5.0 empezará con el corpus vacío"),
        "{texto}"
    );
    assert!(
        cierre.contains("MCP_MEMORY_DB=<ruta de la base>"),
        "{texto}"
    );
}

/// Un `-wal` huérfano junto a la base (libre) de la instalación nueva, de otra base que se borró
/// sin él: SQLite lo aplicaría a la copia al abrirla. Se aparta antes de colocarla y la copia queda
/// con el corpus de la 4.x.
#[test]
fn un_wal_huerfano_junto_a_la_base_nueva_se_aparta_antes_de_copiar() {
    use crate::almacen::sqlite::{Conexion, ModoApertura, Sincronizacion};
    let b = Banco::nuevo();
    instalacion::marcar(&b.destino).unwrap();
    let datos = b.destino.join("data");
    std::fs::create_dir_all(&datos).unwrap();
    // Un WAL de verdad con cambios sin volcar de OTRA base (copiado con su conexión abierta).
    let ajena = b.c.fichero("ajena.db");
    base_de_node(&ajena, 0);
    let c = Conexion::abrir(
        &ajena,
        ModoApertura::LecturaEscritura,
        Sincronizacion::Normal,
    )
    .unwrap();
    for id in 1..=30 {
        c.preparar("INSERT INTO memories(id, trigger, lesson, content_hash, created_at, updated_at, type) VALUES (?1, 'ajena', 'ajena', ?2, 0, 0, NULL)")
            .unwrap()
            .ejecutar(&[&id, &format!("ajena-{id}")])
            .unwrap();
    }
    let wal_ajeno = {
        let mut n = ajena.as_os_str().to_owned();
        n.push("-wal");
        std::fs::read(PathBuf::from(n)).unwrap()
    };
    drop(c);
    assert!(!wal_ajeno.is_empty());
    std::fs::write(datos.join("memories.db-wal"), &wal_ajeno).unwrap();
    let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
    assert_eq!(codigo, 0, "{texto}");
    assert!(
        texto.contains("había restos de otra base sin su fichero principal"),
        "{texto}"
    );
    assert_eq!(
        contar(&b.base_nueva()),
        4,
        "el corpus de la 4.x, no el ajeno"
    );
    let apartado = std::fs::read_dir(&datos)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .find(|n| n.starts_with("memories.restos-") && n.ends_with(".db-wal"));
    assert!(apartado.is_some(), "el WAL ajeno se aparta, no se borra");
}

/// ¿No queda ningún cuaderno temporal en la carpeta de datos de la nueva?
fn sin_cuadernos(b: &Banco) -> bool {
    std::fs::read_dir(b.destino.join("data")).map_or(true, |d| {
        !d.flatten().any(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with(".relevo-cuaderno")
        })
    })
}

/// Cuadernos con nombre por proceso: el relevo borra los de procesos muertos (y el fijo de antes),
/// nunca el de un proceso vivo.
#[test]
fn los_cuadernos_de_procesos_muertos_se_borran_y_los_vivos_no() {
    let b = Banco::nuevo();
    instalacion::marcar(&b.destino).unwrap();
    let datos = b.destino.join("data");
    std::fs::create_dir_all(&datos).unwrap();
    // Un PID que no existe y el de este mismo proceso (vivo).
    let muerto = u32::MAX - 7;
    assert_eq!(crate::proceso::sigue_vivo(muerto), Some(false));
    let vivo = format!(".relevo-cuaderno-{}.db", std::process::id());
    for n in [
        format!(".relevo-cuaderno-{muerto}.db"),
        format!(".relevo-cuaderno-{muerto}.db-wal"),
        format!(".relevo-recuento-{muerto}.db"),
        ".relevo-cuaderno.db".to_string(),
        vivo.clone(),
    ] {
        std::fs::write(datos.join(n), b"x").unwrap();
    }
    let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
    assert_eq!(codigo, 0, "{texto}");
    let quedan: Vec<String> = std::fs::read_dir(&datos)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(".relevo-"))
        .collect();
    // El del proceso vivo (este) lo limpia su dueño al usarlo: aquí es el propio relevo.
    assert!(quedan.is_empty() || quedan == [vivo.clone()], "{quedan:?}");
    assert!(!quedan.iter().any(|n| n.contains(&muerto.to_string())));
}
