//! Planes válidos generados al azar (semilla fija, el generador común de las pruebas del almacén):
//! en cada uno, la simulación coincide con lo aplicado, ninguna entrada previa desaparece sin
//! cuenta (criterio 3) y, al final, restaurar cualquier revisión devuelve su conjunto exacto
//! (criterio 4).

use std::collections::BTreeMap;

use super::pruebas::{conjunto, motivo, resumen, sembrar, sin_olvidos};
use super::*;
use crate::almacen::pruebas_comunes::{Azar, Carpeta};
use crate::almacen::pruebas_dominio::abrir;

/// Generador de un plan válido sobre `c`: lleva su propio modelo del estado (qué entradas quedan
/// y en qué capa, qué capas existen) para que cada operación sea válida en su punto.
struct Generador<'a> {
    azar: &'a mut Azar,
    contador: &'a mut u32,
    capas: Vec<String>,
    /// Entradas existentes aún no usadas por una operación de contenido, con su capa.
    libres: Vec<(IdMemoria, Option<String>)>,
    /// Capa de cada entrada ya existente que sigue viva (para `ordenar`).
    vivas: BTreeMap<IdMemoria, Option<String>>,
    /// Entradas (existentes o nuevas) por capa, para saber si una capa está vacía.
    ocupacion: BTreeMap<Option<String>, usize>,
    ops: Vec<String>,
}

impl<'a> Generador<'a> {
    fn texto(&mut self) -> String {
        *self.contador += 1;
        format!("texto {}", self.contador)
    }

    fn capa_al_azar(&mut self) -> Option<String> {
        let i = self.azar.hasta(self.capas.len() + 1);
        self.capas.get(i).cloned()
    }

    fn json_capa(c: &Option<String>) -> String {
        format!("\"{}\"", c.as_deref().unwrap_or("base"))
    }

    fn tomar(&mut self) -> Option<(IdMemoria, Option<String>)> {
        if self.libres.is_empty() {
            return None;
        }
        let i = self.azar.hasta(self.libres.len());
        Some(self.libres.swap_remove(i))
    }

    fn sumar(&mut self, c: &Option<String>, n: isize) {
        let v = self.ocupacion.entry(c.clone()).or_default();
        *v = v.checked_add_signed(n).unwrap();
    }

    fn nueva_json(&mut self, capa: &Option<String>) -> String {
        let (t, l) = (self.texto(), self.texto());
        self.sumar(capa, 1);
        format!(
            r#"{{"capa":{},"trigger":"{t}","lesson":"{l}"}}"#,
            Generador::json_capa(capa)
        )
    }

    fn una(&mut self) {
        match self.azar.hasta(9) {
            0 => {
                let c = self.capa_al_azar();
                let e = self.nueva_json(&c);
                let orden = if self.azar.hasta(2) == 0 {
                    String::new()
                } else {
                    format!(r#","orden":{}"#, self.azar.hasta(5))
                };
                self.ops
                    .push(format!(r#"{{"op":"crear",{}{orden}}}"#, &e[1..e.len() - 1]));
            }
            1 => {
                if let Some((id, _)) = self.tomar() {
                    let l = self.texto();
                    self.ops.push(format!(
                        r#"{{"op":"retocar","id":{id},"lesson":"{l}","motivo":"azar"}}"#
                    ));
                }
            }
            2 => {
                if let Some((id, origen)) = self.tomar() {
                    let destino = self.capa_al_azar();
                    if destino == origen {
                        self.libres.push((id, origen));
                        return;
                    }
                    self.sumar(&origen, -1);
                    self.sumar(&destino, 1);
                    self.vivas.insert(id, destino.clone());
                    self.ops.push(format!(
                        r#"{{"op":"mover","id":{id},"capa":{}}}"#,
                        Generador::json_capa(&destino)
                    ));
                }
            }
            3 => {
                if self.libres.len() >= 2 {
                    let n = 2 + self.azar.hasta(self.libres.len().min(4) - 1);
                    let mut ids = Vec::new();
                    for _ in 0..n {
                        if let Some((id, c)) = self.tomar() {
                            self.sumar(&c, -1);
                            self.vivas.remove(&id);
                            ids.push(id.to_string());
                        }
                    }
                    let c = self.capa_al_azar();
                    let en = self.nueva_json(&c);
                    self.ops.push(format!(
                        r#"{{"op":"fundir","ids":[{}],"en":{en},"motivo":"azar"}}"#,
                        ids.join(",")
                    ));
                }
            }
            4 => {
                if let Some((id, c)) = self.tomar() {
                    self.sumar(&c, -1);
                    self.vivas.remove(&id);
                    let n = 2 + self.azar.hasta(2);
                    let en: Vec<String> = (0..n)
                        .map(|_| {
                            let c = self.capa_al_azar();
                            self.nueva_json(&c)
                        })
                        .collect();
                    self.ops.push(format!(
                        r#"{{"op":"partir","id":{id},"en":[{}],"motivo":"azar"}}"#,
                        en.join(",")
                    ));
                }
            }
            5 => {
                if let Some((id, c)) = self.tomar() {
                    self.sumar(&c, -1);
                    self.vivas.remove(&id);
                    self.ops
                        .push(format!(r#"{{"op":"retirar","id":{id},"motivo":"azar"}}"#));
                }
            }
            6 => {
                *self.contador += 1;
                let nombre = format!("capa-{}", self.contador);
                self.capas.push(nombre.clone());
                self.ops.push(format!(
                    r#"{{"op":"crear_capa","nombre":"{nombre}","cuando":"cuando {nombre}","ficheros":["*.{nombre}"]}}"#
                ));
            }
            7 => {
                let vacias: Vec<String> = self
                    .capas
                    .iter()
                    .filter(|c| {
                        self.ocupacion
                            .get(&Some((*c).clone()))
                            .copied()
                            .unwrap_or(0)
                            == 0
                    })
                    .cloned()
                    .collect();
                if !vacias.is_empty() {
                    let n = vacias[self.azar.hasta(vacias.len())].clone();
                    self.capas.retain(|c| *c != n);
                    self.ops
                        .push(format!(r#"{{"op":"retirar_capa","nombre":"{n}"}}"#));
                }
            }
            _ => {
                if let Some(nombre) = self.capas.first().cloned() {
                    let patrones =
                        format!(r#"["*.{}", "**/x/*.y"]"#, self.texto().replace(' ', "-"));
                    self.ops.push(format!(
                        r#"{{"op":"retocar_capa","nombre":"{nombre}","ficheros":{patrones}}}"#
                    ));
                }
            }
        }
    }

    /// Plan de 1 a 8 operaciones y, a veces, un `ordenar` al final.
    fn plan(c: &Conjunto, azar: &'a mut Azar, contador: &'a mut u32) -> Option<String> {
        let capa_de = |e: &Entrada| e.capa.as_ref().map(|n| n.como_texto().to_owned());
        let mut ocupacion = BTreeMap::new();
        for e in &c.entradas {
            *ocupacion.entry(capa_de(e)).or_default() += 1;
        }
        let mut g = Generador {
            azar,
            contador,
            capas: c
                .capas
                .iter()
                .map(|k| k.nombre.como_texto().to_owned())
                .collect(),
            libres: c.entradas.iter().map(|e| (e.id, capa_de(e))).collect(),
            vivas: c.entradas.iter().map(|e| (e.id, capa_de(e))).collect(),
            ocupacion,
            ops: Vec::new(),
        };
        let n = 1 + g.azar.hasta(8);
        for _ in 0..n {
            g.una();
        }
        if g.azar.hasta(3) == 0 {
            let capa = g.capa_al_azar();
            let mut ids: Vec<String> = g
                .vivas
                .iter()
                .filter(|(_, c)| **c == capa)
                .map(|(id, _)| id.to_string())
                .collect();
            for i in (1..ids.len()).rev() {
                let j = g.azar.hasta(i + 1);
                ids.swap(i, j);
            }
            g.ops.push(format!(
                r#"{{"op":"ordenar","capa":{},"ids":[{}]}}"#,
                Generador::json_capa(&capa),
                ids.join(",")
            ));
        }
        (!g.ops.is_empty()).then(|| format!("[{}]", g.ops.join(",")))
    }
}

/// La simulación (con sus provisionales resueltos por texto, que es único en esta prueba)
/// coincide con lo que quedó escrito.
fn coinciden(sim: &Simulacion, real: &Conjunto, antes: &Conjunto) {
    assert_eq!(
        sim.capas,
        real.capas.iter().map(FormaDeCapa::from).collect::<Vec<_>>()
    );
    assert_eq!(sim.entradas.len(), real.entradas.len());
    let maximo_previo = antes.entradas.iter().map(|e| e.id).max();
    for (s, r) in sim.entradas.iter().zip(&real.entradas) {
        assert_eq!(
            (&s.capa, s.orden, &s.trigger, &s.lesson),
            (&r.capa, r.orden, &r.trigger, &r.lesson)
        );
        match s.id {
            IdEntrada::Real(id) => assert_eq!(id, r.id),
            IdEntrada::Provisional(_) => assert!(maximo_previo.is_none_or(|m| r.id > m)),
        }
    }
}

#[test]
fn planes_al_azar_cumplen_los_criterios_3_y_4_y_la_simulacion_es_lo_aplicado() {
    let dir = Carpeta::nueva();
    let mut a = abrir(&dir);
    let semillas: Vec<(String, String)> = (0..12)
        .map(|i| (format!("inicial {i}"), format!("regla {i}")))
        .collect();
    let pares: Vec<(&str, &str)> = semillas
        .iter()
        .map(|(t, l)| (t.as_str(), l.as_str()))
        .collect();
    sembrar(&mut a, &pares);

    let mut azar = Azar(0x5EED_CAFE_F00D_0001);
    let mut contador = 0u32;
    let mut aplicados = 0;
    let mut guardadas: Vec<(Revision, Instantanea)> = Vec::new();
    for vuelta in 0..60 {
        let antes = conjunto(&mut a);
        // Cada cierto tiempo, restaurar una revisión anterior al azar (criterio 4).
        if vuelta % 7 == 6 && guardadas.len() > 1 {
            let (rev, inst) = guardadas[azar.hasta(guardadas.len() - 1)].clone();
            let texto = format!(r#"[{{"op":"restaurar","revision":{rev}}}]"#);
            let p = Plan::desde_json(&crate::json::leer(&texto).unwrap()).unwrap();
            match a
                .escribir(|t| aplicar(t, &p, antes.revision, Origen::Restauracion, &resumen("r")))
            {
                Ok(r) => {
                    assert_eq!(r.conjunto.instantanea(), inst, "restaurar {rev}");
                    sin_olvidos(&mut a, &antes, r.revision);
                    guardadas.push((r.revision, inst));
                }
                Err(e) => assert_eq!(
                    motivo(e),
                    crate::error::MotivoPreferencias::SinEfecto,
                    "solo puede fallar si ya estaba igual"
                ),
            }
            continue;
        }
        let Some(texto) = Generador::plan(&antes, &mut azar, &mut contador) else {
            continue;
        };
        let p = Plan::desde_json(&crate::json::leer(&texto).unwrap())
            .unwrap_or_else(|e| panic!("vuelta {vuelta}: {e}\n{texto}"));
        // Un plan cuyas operaciones se anulan (un `ordenar` que deja el orden que ya había) es
        // válido pero sin efecto: el único rechazo admitido.
        let sim = match a.leer(|l| preparar(l, &p)) {
            Ok((_, sim)) => sim,
            Err(e) => {
                assert_eq!(
                    motivo(e),
                    crate::error::MotivoPreferencias::SinEfecto,
                    "vuelta {vuelta}\n{texto}"
                );
                continue;
            }
        };
        let r = a
            .escribir(|t| aplicar(t, &p, antes.revision, Origen::Modelo, &resumen("azar")))
            .unwrap_or_else(|e| panic!("vuelta {vuelta}: {e}\n{texto}"));
        coinciden(&sim, &r.conjunto, &antes);
        assert_eq!(conjunto(&mut a), r.conjunto);
        sin_olvidos(&mut a, &antes, r.revision);
        guardadas.push((r.revision, r.conjunto.instantanea()));
        aplicados += 1;
    }
    assert!(aplicados >= 40, "solo {aplicados} planes aplicados");

    // Al final, todas las revisiones guardadas siguen restaurándose a su conjunto exacto.
    for (rev, inst) in guardadas.iter().rev().take(6) {
        let antes = conjunto(&mut a);
        let texto = format!(r#"[{{"op":"restaurar","revision":{rev}}}]"#);
        let p = Plan::desde_json(&crate::json::leer(&texto).unwrap()).unwrap();
        match a.escribir(|t| aplicar(t, &p, antes.revision, Origen::Restauracion, &resumen("r"))) {
            Ok(r) => assert_eq!(&r.conjunto.instantanea(), inst),
            Err(e) => assert_eq!(motivo(e), crate::error::MotivoPreferencias::SinEfecto),
        }
        assert_eq!(&conjunto(&mut a).instantanea(), inst);
    }
}
