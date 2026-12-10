//! A 90° pair: two chains of all-pass sections whose outputs differ in phase by 90° (±0.7°) from 0.0025·fs to
//! 0.4975·fs, equal in level (Olli Niemitalo's coefficients, eight sections in all). For binaural audio: the
//! audio in one ear, its quadrature in the other.

const A: [f32; 4] = [0.692_387_8, 0.936_065_432_295_9, 0.988_229_522_686, 0.998_748_845_273_7];
const B: [f32; 4] = [0.402_192_116_242_6, 0.856_171_088_242, 0.972_290_954_565_1, 0.995_288_479_127_8];

#[derive(Clone, Default)]
struct Chain {
    k: [f32; 4],
    /// Per section: x[n−1], x[n−2], y[n−1], y[n−2].
    s: [[f32; 4]; 4],
}

impl Chain {
    fn new(c: &[f32; 4]) -> Chain {
        Chain { k: c.map(|a| a * a), s: [[0.0; 4]; 4] }
    }
    fn run(&mut self, mut x: f32) -> f32 {
        for (k, s) in self.k.iter().zip(self.s.iter_mut()) {
            // y[n] = a²·(x[n] + y[n−2]) − x[n−2]
            let y = k * (x + s[3]) - s[1];
            *s = [x, s[0], y, s[2]];
            x = y;
        }
        x
    }
}

#[derive(Clone)]
pub struct Quadrature {
    i: Chain,
    q: Chain,
    i_prev: f32,
}

impl Default for Quadrature {
    fn default() -> Self {
        Quadrature { i: Chain::new(&A), q: Chain::new(&B), i_prev: 0.0 }
    }
}

impl Quadrature {
    /// One sample in, the pair out (in phase, quadrature): the second leads the first by 90° (measured: the
    /// test holds it).
    pub fn run(&mut self, x: f32) -> (f32, f32) {
        // (The first chain's output a sample late: the design's half of the pair.)
        let i = std::mem::replace(&mut self.i_prev, self.i.run(x));
        let q = self.q.run(x);
        (i, q)
    }

    /// Mono to stereo: left the in-phase, right the quadrature.
    pub fn binaural(&mut self, mono: &[f32], out: &mut Vec<f32>) {
        out.clear();
        out.reserve(mono.len() * 2);
        for &x in mono {
            let (i, q) = self.run(x);
            out.push(i);
            out.push(q);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pair_is_90_degrees_apart_and_equal_in_level() {
        let fs = 48_000.0f32;
        for f in [200.0f32, 600.0, 1000.0, 3000.0, 10_000.0] {
            let mut h = Quadrature::default();
            let n = 48_000;
            let (mut ii, mut qq, mut iq) = (0.0f64, 0.0f64, 0.0f64);
            let (mut is, mut qs) = (Vec::new(), Vec::new());
            for k in 0..n {
                let t = k as f32 / fs;
                let (i, q) = h.run((std::f32::consts::TAU * f * t).sin());
                if k > n / 2 {
                    ii += (i * i) as f64;
                    qq += (q * q) as f64;
                    iq += (i * q) as f64;
                    is.push(i as f64);
                    qs.push(q as f64);
                }
            }
            // q leads: it matches i a quarter period later (where that is a whole number of samples).
            let d = fs / (4.0 * f);
            if d.fract() == 0.0 {
                let d = d as usize;
                let lead: f64 = (0..qs.len() - d).map(|k| qs[k] * is[k + d]).sum::<f64>() / (ii * qq).sqrt();
                assert!(lead > 0.95, "{f} Hz: q doesn't lead i by 90° ({lead})");
            }
            let ratio_db = 10.0 * (qq / ii).log10();
            let corr = iq / (ii * qq).sqrt();
            assert!(ratio_db.abs() < 0.1, "{f} Hz: level differs by {ratio_db} dB");
            assert!(corr.abs() < 0.02, "{f} Hz: not in quadrature (correlation {corr})");
        }
    }
}
