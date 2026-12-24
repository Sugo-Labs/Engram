//! El informe humano de `engram doctor` (la disposición de `printHumanReport` de `bin/doctor.js`:
//! una regla gruesa arriba, secciones con su título y filas `etiqueta valor`, y una regla fina al
//! final). Solo presenta un [`Diagnostico`]: no decide nada.

use super::diagnostico::Diagnostico;
use crate::colores::Paleta;

/// Una fila `etiqueta valor` con la etiqueta atenuada y a 28 columnas.
fn fila(t: &mut String, p: &Paleta, etiqueta: &str, valor: &str, color: &str) {
    t.push_str(&format!(
        "{}  {etiqueta:<28}{} {color}{valor}{}\n",
        p.dim, p.reset, p.reset
    ));
}

fn titulo(t: &mut String, p: &Paleta, texto: &str) {
    t.push_str(&format!("{}  {texto}{}\n", p.bold, p.reset));
}

/// El texto completo del informe.
pub fn informe(d: &Diagnostico, p: &Paleta, reindexar: &str) -> String {
    let regla = "═".repeat(75);
    let mut t = format!(
        "\n{b}{regla}{r}\n{b}  SUGO Engram — Diagnóstico (doctor){r}\n{b}{regla}{r}\n\n",
        b = p.bold,
        r = p.reset
    );
    fila(&mut t, p, "Engram", &d.version, "");
    fila(&mut t, p, "Plataforma", &d.plataforma, "");
    t.push('\n');

    titulo(&mut t, p, "Embebedor activo");
    fila(&mut t, p, "  backend", &d.backend, p.green);
    fila(
        &mut t,
        p,
        "  runtime",
        "inferencia propia del ejecutable",
        p.green,
    );
    let (estado, color) = if d.gguf_existe {
        ("", p.green)
    } else {
        (" ⚠ el fichero no existe", p.yellow)
    };
    fila(
        &mut t,
        p,
        "  modelo",
        &format!("{}{estado}", d.gguf.display()),
        color,
    );
    t.push('\n');

    titulo(&mut t, p, "GPU");
    match &d.gpu {
        Some(g) => {
            fila(&mut t, p, "  Vendor", "nvidia", p.green);
            fila(&mut t, p, "  Modelo", &g.modelo, p.green);
            fila(&mut t, p, "  VRAM", &format!("{} MB", g.vram_mb), p.green);
        }
        None => fila(
            &mut t,
            p,
            "  Estado",
            "no detectada (sin controlador CUDA o sin dispositivos)",
            p.gray,
        ),
    }
    fila(
        &mut t,
        p,
        "  CUDA del controlador",
        d.version_cuda_controlador
            .as_deref()
            .unwrap_or("no detectado"),
        p.dim,
    );
    t.push('\n');

    titulo(&mut t, p, "Aceleradores (iGPU / GPU / NPU)");
    if d.graficas.is_empty() {
        fila(&mut t, p, "  CUDA", "sin dispositivos detectados", p.gray);
    }
    for g in &d.graficas {
        let clase = if g.integrada { "integrada" } else { "dedicada" };
        fila(
            &mut t,
            p,
            &format!("  CUDA #{}", g.indice),
            &format!("{} [{clase}]", g.nombre),
            p.green,
        );
    }
    fila(&mut t, p, "  NPU", "sin motor en esta versión", p.gray);
    fila(
        &mut t,
        p,
        "  ENGRAM_DEVICE",
        d.variable_dispositivo.as_deref().unwrap_or("(sin fijar)"),
        "",
    );
    let nombre = d
        .plan
        .nombre
        .as_deref()
        .map(|n| format!(" — {n}"))
        .unwrap_or_default();
    fila(
        &mut t,
        p,
        "  Dispositivo resuelto",
        &format!(
            "{}{nombre} (pedido: {}, vía {})",
            d.plan.activo, d.plan.pedido, d.plan.fuente
        ),
        if d.plan.activo == "cpu" {
            p.reset
        } else {
            p.green
        },
    );
    if let Some(f) = &d.plan.fallo {
        fila(&mut t, p, "  ⚠ no se usa la GPU", f, p.yellow);
    }
    for a in &d.plan.avisos {
        fila(&mut t, p, "  ⚠ aviso", a, p.yellow);
    }
    for e in &d.errores {
        fila(&mut t, p, "  ⚠ detección", e, p.yellow);
    }
    t.push('\n');

    titulo(&mut t, p, "Estado del corpus (memoria persistente)");
    match &d.corpus {
        Err(e) => fila(&mut t, p, "  status", &format!("error: {e}"), p.red),
        Ok(c) => {
            fila(&mut t, p, "  total memorias", &c.memorias.to_string(), "");
            fila(&mut t, p, "  pendientes", &c.pendientes.to_string(), "");
            let k = &c.cobertura;
            // El denominador son las filas que deben llevar vector de lesson (no las preferencias,
            // los relevos ni las pendientes): con todas las filas la cifra daba «12/14» sobre un
            // corpus completo. Un hueco parcial también avisa: antes solo el 0 % lo hacía.
            let incompleto = k.vectores_con_lesson < k.total_con_lesson;
            let color = if incompleto { p.yellow } else { p.green };
            fila(
                &mut t,
                p,
                "  vectores dual (lesson)",
                &format!(
                    "{}/{} ({}%)",
                    k.vectores_con_lesson, k.total_con_lesson, k.porcentaje_con_lesson
                ),
                color,
            );
            if incompleto {
                fila(
                    &mut t,
                    p,
                    "  ",
                    &format!(
                        "{}⚠ Hay memorias sin vector de lesson: ejecuta `{reindexar}`{}",
                        p.yellow, p.reset
                    ),
                    "",
                );
            }
        }
    }
    t.push('\n');

    if !d.recomendaciones.is_empty() {
        titulo(&mut t, p, "Recomendaciones");
        for r in &d.recomendaciones {
            t.push_str(&format!("    {}·{} {r}\n", p.cyan, p.reset));
        }
        t.push('\n');
    }
    t.push_str(&format!("{}{}{}\n\n", p.dim, "─".repeat(75), p.reset));
    t
}
