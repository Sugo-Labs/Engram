//! Fusiones de dos tramos vecinos del TimSort de V8 (`MergeLow` y `MergeHigh`), con el galope
//! adaptativo: el umbral `min_galope` baja mientras galopar compensa y sube al dejar de hacerlo.

use super::galope::{galope_derecha, galope_izquierda};
use super::{FinDeFusion, Ordenacion, GALOPE_MINIMO};

impl<T, F: FnMut(&T, &T) -> f64> Ordenacion<'_, T, F> {
    /// `MergeLow`: fusión hacia delante con A copiado aparte (A es el más corto).
    pub(super) fn fusion_baja(
        &mut self,
        base_a: usize,
        mut largo_a: usize,
        base_b: usize,
        mut largo_b: usize,
    ) {
        let tmp: Vec<usize> = self.trabajo[base_a..base_a + largo_a].to_vec();
        let (mut dest, mut cur_t, mut cur_b) = (base_a, 0_usize, base_b);
        self.trabajo[dest] = self.trabajo[cur_b];
        dest += 1;
        cur_b += 1;
        let fin = 'fusion: {
            largo_b -= 1;
            if largo_b == 0 {
                break 'fusion FinDeFusion::Exito;
            }
            if largo_a == 1 {
                break 'fusion FinDeFusion::UnoSuelto;
            }
            let mut min_galope = self.min_galope;
            loop {
                let (mut gana_a, mut gana_b) = (0_usize, 0_usize);
                loop {
                    if self.cmp.cmp(self.trabajo[cur_b], tmp[cur_t]) < 0.0 {
                        self.trabajo[dest] = self.trabajo[cur_b];
                        dest += 1;
                        cur_b += 1;
                        gana_b += 1;
                        largo_b -= 1;
                        gana_a = 0;
                        if largo_b == 0 {
                            break 'fusion FinDeFusion::Exito;
                        }
                        if gana_b >= min_galope {
                            break;
                        }
                    } else {
                        self.trabajo[dest] = tmp[cur_t];
                        dest += 1;
                        cur_t += 1;
                        gana_a += 1;
                        largo_a -= 1;
                        gana_b = 0;
                        if largo_a == 1 {
                            break 'fusion FinDeFusion::UnoSuelto;
                        }
                        if gana_a >= min_galope {
                            break;
                        }
                    }
                }
                min_galope += 1;
                let mut primera = true;
                while gana_a >= GALOPE_MINIMO || gana_b >= GALOPE_MINIMO || primera {
                    primera = false;
                    min_galope = min_galope.saturating_sub(1).max(1);
                    self.min_galope = min_galope;
                    gana_a =
                        galope_derecha(&mut self.cmp, &tmp, self.trabajo[cur_b], cur_t, largo_a, 0);
                    if gana_a > 0 {
                        self.trabajo[dest..dest + gana_a]
                            .copy_from_slice(&tmp[cur_t..cur_t + gana_a]);
                        dest += gana_a;
                        cur_t += gana_a;
                        largo_a -= gana_a;
                        if largo_a == 1 {
                            break 'fusion FinDeFusion::UnoSuelto;
                        }
                        // Imposible con un comparador coherente, pero no se puede suponer.
                        if largo_a == 0 {
                            break 'fusion FinDeFusion::Exito;
                        }
                    }
                    self.trabajo[dest] = self.trabajo[cur_b];
                    dest += 1;
                    cur_b += 1;
                    largo_b -= 1;
                    if largo_b == 0 {
                        break 'fusion FinDeFusion::Exito;
                    }
                    gana_b = galope_izquierda(
                        &mut self.cmp,
                        &self.trabajo,
                        tmp[cur_t],
                        cur_b,
                        largo_b,
                        0,
                    );
                    if gana_b > 0 {
                        self.trabajo.copy_within(cur_b..cur_b + gana_b, dest);
                        dest += gana_b;
                        cur_b += gana_b;
                        largo_b -= gana_b;
                        if largo_b == 0 {
                            break 'fusion FinDeFusion::Exito;
                        }
                    }
                    self.trabajo[dest] = tmp[cur_t];
                    dest += 1;
                    cur_t += 1;
                    largo_a -= 1;
                    if largo_a == 1 {
                        break 'fusion FinDeFusion::UnoSuelto;
                    }
                }
                // Penalización por salir del galope.
                min_galope += 1;
                self.min_galope = min_galope;
            }
        };
        match fin {
            FinDeFusion::Exito => {
                self.trabajo[dest..dest + largo_a].copy_from_slice(&tmp[cur_t..cur_t + largo_a]);
            }
            FinDeFusion::UnoSuelto => {
                // El último de A va al final de la fusión.
                self.trabajo.copy_within(cur_b..cur_b + largo_b, dest);
                self.trabajo[dest + largo_b] = tmp[cur_t];
            }
        }
    }

    /// `MergeHigh`: fusión hacia atrás con B copiado aparte (B es el más corto). Los cursores
    /// son con signo porque, como en V8, pueden quedar una posición por delante del principio.
    pub(super) fn fusion_alta(
        &mut self,
        base_a: usize,
        mut largo_a: usize,
        base_b: usize,
        mut largo_b: usize,
    ) {
        let tmp: Vec<usize> = self.trabajo[base_b..base_b + largo_b].to_vec();
        let i = |x: isize| x as usize;
        let mut dest = (base_b + largo_b - 1) as isize;
        let mut cur_t = largo_b as isize - 1;
        let mut cur_a = (base_a + largo_a - 1) as isize;
        self.trabajo[i(dest)] = self.trabajo[i(cur_a)];
        dest -= 1;
        cur_a -= 1;
        let fin = 'fusion: {
            largo_a -= 1;
            if largo_a == 0 {
                break 'fusion FinDeFusion::Exito;
            }
            if largo_b == 1 {
                break 'fusion FinDeFusion::UnoSuelto;
            }
            let mut min_galope = self.min_galope;
            loop {
                let (mut gana_a, mut gana_b) = (0_usize, 0_usize);
                loop {
                    if self.cmp.cmp(tmp[i(cur_t)], self.trabajo[i(cur_a)]) < 0.0 {
                        self.trabajo[i(dest)] = self.trabajo[i(cur_a)];
                        dest -= 1;
                        cur_a -= 1;
                        gana_a += 1;
                        largo_a -= 1;
                        gana_b = 0;
                        if largo_a == 0 {
                            break 'fusion FinDeFusion::Exito;
                        }
                        if gana_a >= min_galope {
                            break;
                        }
                    } else {
                        self.trabajo[i(dest)] = tmp[i(cur_t)];
                        dest -= 1;
                        cur_t -= 1;
                        gana_b += 1;
                        largo_b -= 1;
                        gana_a = 0;
                        if largo_b == 1 {
                            break 'fusion FinDeFusion::UnoSuelto;
                        }
                        if gana_b >= min_galope {
                            break;
                        }
                    }
                }
                min_galope += 1;
                let mut primera = true;
                while gana_a >= GALOPE_MINIMO || gana_b >= GALOPE_MINIMO || primera {
                    primera = false;
                    min_galope = min_galope.saturating_sub(1).max(1);
                    self.min_galope = min_galope;
                    let k = galope_derecha(
                        &mut self.cmp,
                        &self.trabajo,
                        tmp[i(cur_t)],
                        base_a,
                        largo_a,
                        largo_a - 1,
                    );
                    gana_a = largo_a - k;
                    if gana_a > 0 {
                        dest -= gana_a as isize;
                        cur_a -= gana_a as isize;
                        self.trabajo
                            .copy_within(i(cur_a + 1)..i(cur_a + 1) + gana_a, i(dest + 1));
                        largo_a -= gana_a;
                        if largo_a == 0 {
                            break 'fusion FinDeFusion::Exito;
                        }
                    }
                    self.trabajo[i(dest)] = tmp[i(cur_t)];
                    dest -= 1;
                    cur_t -= 1;
                    largo_b -= 1;
                    if largo_b == 1 {
                        break 'fusion FinDeFusion::UnoSuelto;
                    }
                    let k = galope_izquierda(
                        &mut self.cmp,
                        &tmp,
                        self.trabajo[i(cur_a)],
                        0,
                        largo_b,
                        largo_b - 1,
                    );
                    gana_b = largo_b - k;
                    if gana_b > 0 {
                        dest -= gana_b as isize;
                        cur_t -= gana_b as isize;
                        self.trabajo[i(dest + 1)..i(dest + 1) + gana_b]
                            .copy_from_slice(&tmp[i(cur_t + 1)..i(cur_t + 1) + gana_b]);
                        largo_b -= gana_b;
                        if largo_b == 1 {
                            break 'fusion FinDeFusion::UnoSuelto;
                        }
                        // Imposible con un comparador coherente, pero no se puede suponer.
                        if largo_b == 0 {
                            break 'fusion FinDeFusion::Exito;
                        }
                    }
                    self.trabajo[i(dest)] = self.trabajo[i(cur_a)];
                    dest -= 1;
                    cur_a -= 1;
                    largo_a -= 1;
                    if largo_a == 0 {
                        break 'fusion FinDeFusion::Exito;
                    }
                }
                min_galope += 1;
                self.min_galope = min_galope;
            }
        };
        match fin {
            FinDeFusion::Exito => {
                if largo_b > 0 {
                    let desde = i(dest - (largo_b as isize - 1));
                    self.trabajo[desde..desde + largo_b].copy_from_slice(&tmp[..largo_b]);
                }
            }
            FinDeFusion::UnoSuelto => {
                // El primero de B va al principio de la fusión.
                dest -= largo_a as isize;
                cur_a -= largo_a as isize;
                self.trabajo
                    .copy_within(i(cur_a + 1)..i(cur_a + 1) + largo_a, i(dest + 1));
                self.trabajo[i(dest)] = tmp[i(cur_t)];
            }
        }
    }
}
