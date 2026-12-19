//! Cómo se rotulan los pasos de `engram preparar`: dueño ÚNICO del texto `[n/total]`.
//!
//! La ejecución a mano conserva los números de `setup.js` (`[0/7]`…`[7/7]`, con el `5.5`), porque
//! la prueba de paridad con Node los compara byte a byte. Cuando `preparar` lo lanza el instalador
//! se omiten los pasos 6 y 7 y los que quedan se numeran correlativamente sobre los que de verdad
//! se ejecutan: un `[7/7]` inexistente o un `[5.5/7]` sin su final confundirían a quien lee.
//!
//! Puerta pública: [`Numeracion`].

/// Pasos numerados de la ejecución completa (los de `setup.js`).
const TOTAL_COMPLETA: u8 = 7;

/// Pasos que ejecuta `preparar` cuando lo lanza el instalador: entorno, motor nativo, modelo, base,
/// estado del corpus y relleno.
const TOTAL_DEL_INSTALADOR: u8 = 6;

/// Rotula los pasos según el modo de ejecución.
#[derive(Debug, Clone, Copy)]
pub struct Numeracion {
    /// `None`: números de Node. `Some(n)`: el último número correlativo ya dado.
    correlativo: Option<u8>,
}

impl Numeracion {
    /// Números de `setup.js`: cada paso conserva el suyo, sobre 7.
    pub const fn completa() -> Self {
        Self { correlativo: None }
    }

    /// Numeración correlativa sobre los pasos que ejecuta el instalador.
    pub const fn del_instalador() -> Self {
        Self {
            correlativo: Some(0),
        }
    }

    /// `[n/total]` del paso `nodo` (su número en Node: `"3"`, `"5.5"`…). En la numeración
    /// correlativa `nodo` no cuenta: manda el orden en que se pide.
    pub fn rotulo(&mut self, nodo: &str) -> String {
        match &mut self.correlativo {
            None => format!("[{nodo}/{TOTAL_COMPLETA}]"),
            Some(ultimo) => {
                // Saturar basta: solo se piden `TOTAL_DEL_INSTALADOR` rótulos y un error de cuenta
                // se vería en la salida en vez de desbordar.
                *ultimo = ultimo.saturating_add(1);
                format!("[{ultimo}/{TOTAL_DEL_INSTALADOR}]")
            }
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn la_completa_conserva_los_numeros_de_node() {
        let mut n = Numeracion::completa();
        assert_eq!(n.rotulo("3"), "[3/7]");
        assert_eq!(n.rotulo("5.5"), "[5.5/7]");
        // Los pasos 6 y 7 también los rotula el dueño: antes los escribían a mano.
        assert_eq!(n.rotulo("6"), "[6/7]");
        assert_eq!(n.rotulo("7"), "[7/7]");
    }

    #[test]
    fn la_del_instalador_cuenta_los_que_ejecuta() {
        let mut n = Numeracion::del_instalador();
        let r: Vec<String> = ["0", "2", "3", "4", "5", "5.5"]
            .iter()
            .map(|p| n.rotulo(p))
            .collect();
        assert_eq!(r, ["[1/6]", "[2/6]", "[3/6]", "[4/6]", "[5/6]", "[6/6]"]);
    }
}
