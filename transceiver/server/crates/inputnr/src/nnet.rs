//! The network: two 1-D convolutions (tanh), three GRUs of 384, and two dense outputs (sigmoid): 32 band gains and
//! the voice probability. Its biggest layers keep 8-bit weights in blocks of 8 outputs × 4 inputs, with a scale per
//! output; their inputs are quantised to 8 bits (×127, rounded), the products summed exactly as integers.
//!
//! The 8-bit sums: NEON's SDOT where the CPU has it (aarch64, checked at run time), AVX2 on x86-64 (in the build,
//! or checked at run time), else plain code. Integer sums are exact, so every path gives the same output. The float
//! layers loop as the original does (each output's terms in order), which vectorises across outputs.

use std::collections::HashMap;

/// One array of the weights file: its type (0 float, 1 int, 3 int8) and bytes.
struct Array<'a> {
    kind: i32,
    data: &'a [u8],
}

/// The weights file: 64-byte heads ("DNNw", version, type, size, block size, a name of up to 43 bytes), each
/// followed by its data, padded to the block size.
fn parse(blob: &[u8]) -> Result<HashMap<String, Array<'_>>, String> {
    let mut out = HashMap::new();
    let mut p = blob;
    let i32_at = |b: &[u8], o: usize| i32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    while !p.is_empty() {
        if p.len() < 64 || &p[..4] != b"DNNw" {
            return Err("not a weights record".into());
        }
        let (kind, size, block) = (i32_at(p, 8), i32_at(p, 12), i32_at(p, 16));
        let name = &p[20..64];
        if size < 0 || block < size || block as usize > p.len() - 64 || name[43] != 0 {
            return Err("a malformed weights record".into());
        }
        let end = name.iter().position(|&c| c == 0).unwrap_or(43);
        let name = String::from_utf8_lossy(&name[..end]).into_owned();
        out.insert(
            name,
            Array {
                kind,
                data: &p[64..64 + size as usize],
            },
        );
        p = &p[64 + block as usize..];
    }
    Ok(out)
}

fn floats(a: &HashMap<String, Array>, name: &str, n: usize) -> Result<Vec<f32>, String> {
    let x = a.get(name).ok_or_else(|| format!("no {name}"))?;
    if x.kind != 0 || x.data.len() != 4 * n {
        return Err(format!("{name}: {} bytes, not {n} floats", x.data.len()));
    }
    Ok(x.data
        .chunks_exact(4)
        .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
        .collect())
}

/// A dense layer of float weights, stored by input: w[j·out + i].
pub struct Dense {
    w: Vec<f32>,
    bias: Vec<f32>,
    n_in: usize,
    n_out: usize,
}

/// A layer of 8-bit weights in 8×4 blocks: for each 8 outputs, its blocks' input positions (multiples of 4) and
/// 32 weights each (output-major: w[r·4 + c]). A full matrix is every position in order.
pub struct Int8 {
    w: Vec<i8>,
    /// Per 8 outputs: the input positions of its blocks.
    idx: Vec<Vec<u16>>,
    scale: Vec<f32>,
    bias: Vec<f32>,
    /// (GRU recurrent weights) the diagonal, kept apart in float: out[i + k·n_in] += diag[i + k·n_in]·in[i].
    diag: Option<Vec<f32>>,
    n_in: usize,
}

impl Dense {
    fn load(a: &HashMap<String, Array>, name: &str, n_in: usize, n_out: usize) -> Result<Dense, String> {
        Ok(Dense {
            w: floats(a, &format!("{name}_weights_float"), n_in * n_out)?,
            bias: floats(a, &format!("{name}_bias"), n_out)?,
            n_in,
            n_out,
        })
    }

    /// out = W·x + b (each output's terms in input order).
    fn run(&self, x: &[f32], out: &mut [f32]) {
        let out = &mut out[..self.n_out];
        out.fill(0.0);
        for (j, &xj) in x[..self.n_in].iter().enumerate() {
            let w = &self.w[j * self.n_out..(j + 1) * self.n_out];
            for (o, &wi) in out.iter_mut().zip(w) {
                *o += wi * xj;
            }
        }
        for (o, b) in out.iter_mut().zip(&self.bias) {
            *o += b;
        }
    }
}

impl Int8 {
    fn load(
        a: &HashMap<String, Array>,
        name: &str,
        sparse: bool,
        diag: bool,
        n_in: usize,
        n_out: usize,
    ) -> Result<Int8, String> {
        let mut idx = Vec::with_capacity(n_out / 8);
        let mut blocks = 0;
        if sparse {
            let x = a
                .get(&format!("{name}_weights_idx"))
                .ok_or_else(|| format!("no {name}_weights_idx"))?;
            let v: Vec<i32> = x
                .data
                .chunks_exact(4)
                .map(|c| i32::from_le_bytes(c.try_into().unwrap()))
                .collect();
            let mut p = 0;
            while p < v.len() {
                let nb = v[p] as usize;
                let pos = v.get(p + 1..p + 1 + nb).ok_or("a short index")?;
                if pos.iter().any(|&q| q < 0 || q as usize + 3 >= n_in || q & 3 != 0) {
                    return Err(format!("{name}: a bad block position"));
                }
                idx.push(pos.iter().map(|&q| q as u16).collect::<Vec<u16>>());
                blocks += nb;
                p += nb + 1;
            }
            if idx.len() * 8 != n_out {
                return Err(format!(
                    "{name}: the index covers {} outputs, not {n_out}",
                    idx.len() * 8
                ));
            }
        } else {
            for _ in 0..n_out / 8 {
                idx.push((0..n_in as u16).step_by(4).collect());
            }
            blocks = n_out / 8 * n_in / 4;
        }
        let x = a
            .get(&format!("{name}_weights_int8"))
            .ok_or_else(|| format!("no {name}_weights_int8"))?;
        if x.kind != 3 || x.data.len() != 32 * blocks {
            return Err(format!("{name}: {} weights, not {}", x.data.len(), 32 * blocks));
        }
        let w: Vec<i8> = x.data.iter().map(|&b| b as i8).collect();
        // (the AVX2 path takes each weight's sign from its input: it needs no weight of −128)
        if w.contains(&i8::MIN) {
            return Err(format!("{name}: a weight of −128"));
        }
        Ok(Int8 {
            w,
            idx,
            scale: floats(a, &format!("{name}_scale"), n_out)?,
            bias: floats(a, &format!("{name}_bias"), n_out)?,
            diag: if diag {
                Some(floats(a, &format!("{name}_weights_diag"), n_out)?)
            } else {
                None
            },
            n_in,
        })
    }

    /// out = scale·(W₈·q(x)) + b (+ diag·x), q(x) = ⌊127x + ½⌋.
    fn run(&self, x: &[f32], out: &mut [f32], k: Kernel) {
        let mut q = [0i8; MAX_IN];
        for (q, &v) in q.iter_mut().zip(&x[..self.n_in]) {
            *q = ((127.0f32 * v) as f64 + 0.5).floor() as i32 as i8;
        }
        let mut acc = [0i32; 8];
        let mut w = &self.w[..];
        for (g, pos) in self.idx.iter().enumerate() {
            let n = pos.len() * 32;
            k.blocks(&w[..n], pos, &q, &mut acc);
            w = &w[n..];
            for r in 0..8 {
                let i = 8 * g + r;
                out[i] = acc[r] as f32 * self.scale[i] + self.bias[i];
            }
        }
        if let Some(d) = &self.diag {
            let m = self.n_in;
            for i in 0..m {
                out[i] += d[i] * x[i];
                out[i + m] += d[i + m] * x[i];
                out[i + 2 * m] += d[i + 2 * m] * x[i];
            }
        }
    }
}

const MAX_IN: usize = 1536;

/// Which code sums the 8-bit blocks (the CPU's best; all give the same sums).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kernel {
    Plain,
    #[cfg(target_arch = "aarch64")]
    Sdot,
    #[cfg(target_arch = "x86_64")]
    Avx2,
}

impl Kernel {
    pub fn best() -> Kernel {
        #[cfg(target_arch = "aarch64")]
        if std::arch::is_aarch64_feature_detected!("dotprod") {
            return Kernel::Sdot;
        }
        #[cfg(target_arch = "x86_64")]
        if std::arch::is_x86_feature_detected!("avx2") {
            return Kernel::Avx2;
        }
        Kernel::Plain
    }

    /// acc[r] = Σ over the blocks of Σc w[r·4 + c]·q[pos + c], for 8 outputs.
    #[inline(always)]
    fn blocks(self, w: &[i8], pos: &[u16], q: &[i8], acc: &mut [i32; 8]) {
        match self {
            Kernel::Plain => blocks_plain(w, pos, q, acc),
            // SAFETY: chosen only where the CPU has the feature.
            #[cfg(target_arch = "aarch64")]
            Kernel::Sdot => unsafe { blocks_sdot(w, pos, q, acc) },
            #[cfg(target_arch = "x86_64")]
            Kernel::Avx2 => unsafe { blocks_avx2(w, pos, q, acc) },
        }
    }
}

fn blocks_plain(w: &[i8], pos: &[u16], q: &[i8], acc: &mut [i32; 8]) {
    *acc = [0; 8];
    for (b, &p) in w.chunks_exact(32).zip(pos) {
        let x = &q[p as usize..p as usize + 4];
        for r in 0..8 {
            let wr = &b[4 * r..4 * r + 4];
            acc[r] += wr[0] as i32 * x[0] as i32
                + wr[1] as i32 * x[1] as i32
                + wr[2] as i32 * x[2] as i32
                + wr[3] as i32 * x[3] as i32;
        }
    }
}

/// SDOT: per block, the four inputs repeated in each lane against rows 0–3 and 4–7 (16 weights each).
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn blocks_sdot(w: &[i8], pos: &[u16], q: &[i8], acc: &mut [i32; 8]) {
    use std::arch::aarch64::*;
    debug_assert_eq!(w.len(), pos.len() * 32);
    let mut a0 = vdupq_n_s32(0);
    let mut a1 = vdupq_n_s32(0);
    let mut b0 = vdupq_n_s32(0);
    let mut b1 = vdupq_n_s32(0);
    let wp = w.as_ptr();
    let qp = q.as_ptr();
    let n = pos.len();
    let mut j = 0;
    // (two blocks at a time, into two pairs of sums: the dependency chains halved)
    while j + 1 < n {
        unsafe {
            let x0 = vreinterpretq_s8_s32(vdupq_n_s32((qp.add(pos[j] as usize) as *const i32).read_unaligned()));
            let x1 = vreinterpretq_s8_s32(vdupq_n_s32(
                (qp.add(pos[j + 1] as usize) as *const i32).read_unaligned(),
            ));
            let p = wp.add(32 * j);
            a0 = vdotq_s32(a0, vld1q_s8(p), x0);
            a1 = vdotq_s32(a1, vld1q_s8(p.add(16)), x0);
            b0 = vdotq_s32(b0, vld1q_s8(p.add(32)), x1);
            b1 = vdotq_s32(b1, vld1q_s8(p.add(48)), x1);
        }
        j += 2;
    }
    if j < n {
        unsafe {
            let x0 = vreinterpretq_s8_s32(vdupq_n_s32((qp.add(pos[j] as usize) as *const i32).read_unaligned()));
            let p = wp.add(32 * j);
            a0 = vdotq_s32(a0, vld1q_s8(p), x0);
            a1 = vdotq_s32(a1, vld1q_s8(p.add(16)), x0);
        }
    }
    unsafe {
        vst1q_s32(acc.as_mut_ptr(), vaddq_s32(a0, b0));
        vst1q_s32(acc.as_mut_ptr().add(4), vaddq_s32(a1, b1));
    }
}

/// AVX2: per block, the four inputs repeated eight times; each weight takes its input's sign (VPSIGNB) so that
/// |x| (unsigned) × ±w (signed) can go through VPMADDUBSW (pairs, at most 2·127² so never saturating) and VPMADDWD
/// (by ones) into the 8 outputs' sums.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn blocks_avx2(w: &[i8], pos: &[u16], q: &[i8], acc: &mut [i32; 8]) {
    use std::arch::x86_64::*;
    debug_assert_eq!(w.len(), pos.len() * 32);
    let ones = _mm256_set1_epi16(1);
    let mut s0 = _mm256_setzero_si256();
    let mut s1 = _mm256_setzero_si256();
    let wp = w.as_ptr();
    let qp = q.as_ptr();
    let n = pos.len();
    let mut j = 0;
    while j + 1 < n {
        unsafe {
            let x0 = _mm256_set1_epi32((qp.add(pos[j] as usize) as *const i32).read_unaligned());
            let x1 = _mm256_set1_epi32((qp.add(pos[j + 1] as usize) as *const i32).read_unaligned());
            let w0 = _mm256_loadu_si256(wp.add(32 * j) as *const __m256i);
            let w1 = _mm256_loadu_si256(wp.add(32 * j + 32) as *const __m256i);
            let p0 = _mm256_maddubs_epi16(_mm256_abs_epi8(x0), _mm256_sign_epi8(w0, x0));
            let p1 = _mm256_maddubs_epi16(_mm256_abs_epi8(x1), _mm256_sign_epi8(w1, x1));
            s0 = _mm256_add_epi32(s0, _mm256_madd_epi16(p0, ones));
            s1 = _mm256_add_epi32(s1, _mm256_madd_epi16(p1, ones));
        }
        j += 2;
    }
    if j < n {
        unsafe {
            let x0 = _mm256_set1_epi32((qp.add(pos[j] as usize) as *const i32).read_unaligned());
            let w0 = _mm256_loadu_si256(wp.add(32 * j) as *const __m256i);
            let p0 = _mm256_maddubs_epi16(_mm256_abs_epi8(x0), _mm256_sign_epi8(w0, x0));
            s0 = _mm256_add_epi32(s0, _mm256_madd_epi16(p0, ones));
        }
    }
    unsafe { _mm256_storeu_si256(acc.as_mut_ptr() as *mut __m256i, _mm256_add_epi32(s0, s1)) };
}

/// tanh by a rational approximation, clamped to ±1 (multiply-adds unfused, as the original's are).
#[inline(always)]
pub fn tanh_approx(x: f32) -> f32 {
    const N0: f32 = 952.52801514;
    const N1: f32 = 96.39235687;
    const N2: f32 = 0.60863042;
    const D0: f32 = 952.72399902;
    const D1: f32 = 413.36801147;
    const D2: f32 = 11.88600922;
    let x2 = x * x;
    let num = (N2 * x2 + N1) * x2 + N0;
    let den = (D2 * x2 + D1) * x2 + D0;
    let y = num * x / den;
    let y = if 1.0 < y { 1.0 } else { y };
    if -1.0 > y { -1.0 } else { y }
}

#[inline(always)]
pub fn sigmoid_approx(x: f32) -> f32 {
    0.5 + 0.5 * tanh_approx(0.5 * x)
}

pub const CONV1_IN: usize = 65;
const CONV1_OUT: usize = 128;
const CONV2_OUT: usize = 384;
const GRU: usize = 384;
pub const BANDS: usize = 32;
const CAT: usize = CONV2_OUT + 3 * GRU;

/// The weights, loaded once.
pub struct Model {
    conv1: Dense,
    conv2: Int8,
    gru_in: [Int8; 3],
    gru_rec: [Int8; 3],
    dense_out: Dense,
    vad: Dense,
}

impl Model {
    pub fn load(blob: &[u8]) -> Result<Model, String> {
        let a = parse(blob)?;
        let gi = |n: usize| Int8::load(&a, &format!("gru{n}_input"), true, false, GRU, 3 * GRU);
        let gr = |n: usize| Int8::load(&a, &format!("gru{n}_recurrent"), true, true, GRU, 3 * GRU);
        Ok(Model {
            conv1: Dense::load(&a, "conv1", 3 * CONV1_IN, CONV1_OUT)?,
            conv2: Int8::load(&a, "conv2", false, false, 3 * CONV1_OUT, CONV2_OUT)?,
            gru_in: [gi(1)?, gi(2)?, gi(3)?],
            gru_rec: [gr(1)?, gr(2)?, gr(3)?],
            dense_out: Dense::load(&a, "dense_out", CAT, BANDS)?,
            vad: Dense::load(&a, "vad_dense", CAT, 1)?,
        })
    }
}

/// The network's state between frames.
#[derive(Clone)]
pub struct State {
    conv1: [f32; 2 * CONV1_IN],
    conv2: [f32; 2 * CONV1_OUT],
    gru: [[f32; GRU]; 3],
}

impl Default for State {
    fn default() -> Self {
        State {
            conv1: [0.0; 2 * CONV1_IN],
            conv2: [0.0; 2 * CONV1_OUT],
            gru: [[0.0; GRU]; 3],
        }
    }
}

/// One frame: features (65) to the band gains (32) and the voice probability.
pub fn compute(m: &Model, st: &mut State, k: Kernel, features: &[f32; CONV1_IN], gains: &mut [f32; BANDS]) -> f32 {
    let mut cat = [0.0f32; CAT];
    // conv1: the last two frames' features and this one's
    let mut tmp = [0.0f32; 3 * CONV1_IN];
    tmp[..2 * CONV1_IN].copy_from_slice(&st.conv1);
    tmp[2 * CONV1_IN..].copy_from_slice(features);
    let mut c1 = [0.0f32; CONV1_OUT];
    m.conv1.run(&tmp, &mut c1);
    st.conv1.copy_from_slice(&tmp[CONV1_IN..]);
    for v in c1.iter_mut() {
        *v = tanh_approx(*v);
    }
    // conv2
    let mut tmp2 = [0.0f32; 3 * CONV1_OUT];
    tmp2[..2 * CONV1_OUT].copy_from_slice(&st.conv2);
    tmp2[2 * CONV1_OUT..].copy_from_slice(&c1);
    m.conv2.run(&tmp2, &mut cat[..CONV2_OUT], k);
    st.conv2.copy_from_slice(&tmp2[CONV1_OUT..]);
    for v in cat[..CONV2_OUT].iter_mut() {
        *v = tanh_approx(*v);
    }
    // The GRUs, each fed the one before
    for g in 0..3 {
        let input: [f32; GRU] = if g == 0 {
            cat[..GRU].try_into().unwrap()
        } else {
            st.gru[g - 1]
        };
        gru(&m.gru_in[g], &m.gru_rec[g], &mut st.gru[g], &input, k);
        cat[CONV2_OUT + g * GRU..CONV2_OUT + (g + 1) * GRU].copy_from_slice(&st.gru[g]);
    }
    m.dense_out.run(&cat, gains);
    for v in gains.iter_mut() {
        *v = sigmoid_approx(*v);
    }
    let mut vad = [0.0f32; 1];
    m.vad.run(&cat, &mut vad);
    sigmoid_approx(vad[0])
}

fn gru(wi: &Int8, wr: &Int8, state: &mut [f32; GRU], input: &[f32; GRU], k: Kernel) {
    const N: usize = GRU;
    let mut zrh = [0.0f32; 3 * N];
    let mut rec = [0.0f32; 3 * N];
    wi.run(input, &mut zrh, k);
    wr.run(state, &mut rec, k);
    for i in 0..2 * N {
        zrh[i] = sigmoid_approx(zrh[i] + rec[i]);
    }
    for i in 0..N {
        let h = tanh_approx(zrh[2 * N + i] + rec[2 * N + i] * zrh[N + i]);
        state[i] = zrh[i] * state[i] + (1.0 - zrh[i]) * h;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every kernel this CPU has gives the plain code's sums, on the real weights and awkward inputs.
    #[test]
    fn the_kernels_agree() {
        let m = crate::model();
        let mut x = [0.0f32; GRU];
        for (i, v) in x.iter_mut().enumerate() {
            *v = (((i * 7919) % 255) as f32 - 127.0) / 127.0;
        }
        x[0] = 1.0;
        x[1] = -1.0;
        let mut want = [0.0f32; 3 * GRU];
        m.gru_rec[1].run(&x, &mut want, Kernel::Plain);
        let mut got = [0.0f32; 3 * GRU];
        m.gru_rec[1].run(&x, &mut got, Kernel::best());
        assert_eq!(want, got, "{:?}", Kernel::best());
        let mut want = [0.0f32; CONV2_OUT];
        m.conv2.run(&x, &mut want, Kernel::Plain);
        let mut got = [0.0f32; CONV2_OUT];
        m.conv2.run(&x, &mut got, Kernel::best());
        assert_eq!(want, got);
    }

    #[test]
    fn tanh_approximation() {
        for i in -400..=400 {
            let x = i as f32 / 50.0;
            assert!((tanh_approx(x) - x.tanh()).abs() < 2e-4, "{x}");
        }
        assert_eq!(tanh_approx(30.0), 1.0);
        assert_eq!(sigmoid_approx(-60.0), 0.0);
    }
}
