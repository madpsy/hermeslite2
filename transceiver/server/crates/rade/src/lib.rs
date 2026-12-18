//! RADE V1, the transmitter: FreeDV's Radio Autoencoder digital voice, as FreeDV's programs put it on the air.
//!
//! Speech at 16 kHz goes in; every 10 ms of it is analysed into a frame of features (LPCNet's analysis, from Opus), and
//! every twelve frames (120 ms) the encoder (a neural network) and the OFDM modulator make a modem frame: 960 complex
//! samples at 8 kHz, 30 carriers between about 750 and 2250 Hz, an analytic (upper sideband) signal whose envelope is
//! nearly constant. At the end of an over, the end-of-over frame (1152 samples) carries the station's callsign, coded
//! as FreeDV's programs code it, so their receivers show who was sending.
//!
//! It is the pinned C library itself (vendor/: rade_c, the parts of Opus it uses, FreeDV's callsign coding; see
//! vendor/PINS and vendor/update.sh), compiled into the binary, its encoder's weights embedded: nothing is loaded at run
//! time. The receiver isn't here: receiving is the page's (built to WebAssembly there).
//!
//! As FreeDV's own transmitter, one [`Tx`] lasts across overs (the encoder's state carries on), and the end of an over
//! is the end-of-over frame. Unlike it, [`Tx::finish`] completes the last modem frame with silence rather than
//! dropping the speech already in it.

use std::os::raw::{c_char, c_int, c_void};

/// Speech in: samples per second.
pub const SPEECH_RATE: u32 = 16_000;
/// Modem samples (complex) out: samples per second.
pub const MODEM_RATE: u32 = 8_000;
/// Speech samples per feature frame (10 ms).
pub const FRAME: usize = 160;
/// Floats in a feature frame.
pub const NB_FEATURES: usize = 36;
/// The longest callsign FreeDV's end-of-over frame carries.
pub const CALLSIGN_MAX: usize = 8;

mod ffi {
    use super::*;
    #[repr(C)]
    pub struct Tx {
        _private: [u8; 0],
    }
    unsafe extern "C" {
        pub fn hl2rade_tx_open(weights: *const c_void, len: c_int) -> *mut Tx;
        pub fn hl2rade_tx_close(tx: *mut Tx);
        pub fn hl2rade_n_features(tx: *const Tx) -> c_int;
        pub fn hl2rade_n_tx_out(tx: *const Tx) -> c_int;
        pub fn hl2rade_n_eoo_out(tx: *const Tx) -> c_int;
        pub fn hl2rade_n_eoo_bits(tx: *const Tx) -> c_int;
        pub fn hl2rade_speech_frame(tx: *mut Tx, pcm: *const i16, features: *mut f32);
        pub fn hl2rade_tx_frame(tx: *mut Tx, features: *const f32, iq: *mut f32) -> c_int;
        pub fn hl2rade_tx_eoo(tx: *mut Tx, iq: *mut f32) -> c_int;
        pub fn hl2rade_set_eoo_bits(tx: *mut Tx, bits: *const f32);
        pub fn hl2rade_callsign_bits(tx: *mut Tx, call: *const c_char, len: c_int, bits: *mut f32);
    }
}

/// The encoder's weights (Opus's weights blob, from rade_c's generated arrays: vendor/update.sh), aligned as the
/// arrays inside it need (the encoder reads them where they are).
#[repr(C, align(64))]
struct Aligned<B: ?Sized>(B);
static WEIGHTS: &Aligned<[u8]> = &Aligned(*include_bytes!("../vendor/weights/rade_v1_enc.bin"));

/// A complex sample: (in phase, quadrature).
pub type Iq = [f32; 2];

/// Why a callsign can't be sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallsignError {
    Empty,
    /// Longer than [`CALLSIGN_MAX`] characters.
    TooLong,
    /// A character the end-of-over frame can't carry (letters, digits and `/` are what callsigns use).
    Character(char),
}

impl std::fmt::Display for CallsignError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CallsignError::Empty => write!(f, "no callsign"),
            CallsignError::TooLong => write!(f, "longer than {CALLSIGN_MAX} characters, as RADE sends at most"),
            CallsignError::Character(c) => write!(f, "'{c}' can't be sent in RADE's callsign"),
        }
    }
}

impl std::error::Error for CallsignError {}

/// The callsign as it will be sent (upper case, trimmed), or why it can't be: 1 to [`CALLSIGN_MAX`] of letters,
/// digits and `/`. (FreeDV's coding also carries a few punctuation marks, and drops what it can't carry without a
/// word: refusing them here means what goes on the air is exactly the callsign shown.)
pub fn callsign(call: &str) -> Result<String, CallsignError> {
    let c = call.trim().to_ascii_uppercase();
    if c.is_empty() {
        return Err(CallsignError::Empty);
    }
    if let Some(bad) = c
        .chars()
        .find(|ch| !(ch.is_ascii_uppercase() || ch.is_ascii_digit() || *ch == '/'))
    {
        return Err(CallsignError::Character(bad));
    }
    if c.len() > CALLSIGN_MAX {
        return Err(CallsignError::TooLong);
    }
    Ok(c)
}

/// The transmitter.
pub struct Tx {
    raw: *mut ffi::Tx,
    /// Speech not yet a whole feature frame.
    pcm: [i16; FRAME],
    npcm: usize,
    /// Features not yet a whole modem frame.
    features: Vec<f32>,
    nfeatures: usize,
    /// Scratch: one modem frame, or the end-of-over frame, interleaved.
    iq: Vec<f32>,
    n_out: usize,
    n_eoo: usize,
    n_bits: usize,
    call: Option<String>,
}

// The C state is owned by this value alone and used from one thread at a time (&mut self).
unsafe impl Send for Tx {}

impl Tx {
    /// A transmitter (None only if there's no memory).
    pub fn new() -> Option<Tx> {
        let raw = unsafe { ffi::hl2rade_tx_open(WEIGHTS.0.as_ptr() as *const c_void, WEIGHTS.0.len() as c_int) };
        if raw.is_null() {
            return None;
        }
        let (nf, n_out, n_eoo, n_bits) = unsafe {
            (
                ffi::hl2rade_n_features(raw) as usize,
                ffi::hl2rade_n_tx_out(raw) as usize,
                ffi::hl2rade_n_eoo_out(raw) as usize,
                ffi::hl2rade_n_eoo_bits(raw) as usize,
            )
        };
        debug_assert_eq!(nf % NB_FEATURES, 0);
        Some(Tx {
            raw,
            pcm: [0; FRAME],
            npcm: 0,
            features: vec![0.0; nf],
            nfeatures: 0,
            iq: vec![0.0; 2 * n_out.max(n_eoo)],
            n_out,
            n_eoo,
            n_bits,
            call: None,
        })
    }

    /// Complex samples in a modem frame (960: 120 ms).
    pub fn frame_len(&self) -> usize {
        self.n_out
    }

    /// Complex samples in the end-of-over frame (1152: 144 ms).
    pub fn eoo_len(&self) -> usize {
        self.n_eoo
    }

    /// Speech samples a modem frame takes (1920: 120 ms).
    pub fn speech_per_frame(&self) -> usize {
        self.features.len() / NB_FEATURES * FRAME
    }

    /// The callsign the end-of-over frame carries from now on (checked by [`callsign`]).
    pub fn set_callsign(&mut self, call: &str) -> Result<(), CallsignError> {
        let c = callsign(call)?;
        let mut bits = vec![0f32; self.n_bits];
        unsafe {
            ffi::hl2rade_callsign_bits(
                self.raw,
                c.as_ptr() as *const c_char,
                c.len() as c_int,
                bits.as_mut_ptr(),
            );
            ffi::hl2rade_set_eoo_bits(self.raw, bits.as_ptr());
        }
        self.call = Some(c);
        Ok(())
    }

    /// The callsign set, if one is.
    pub fn call(&self) -> Option<&str> {
        self.call.as_deref()
    }

    /// The end-of-over frame's bits for `call`, as [`Tx::set_callsign`] sets them (for tests and checks).
    pub fn callsign_bits(&mut self, call: &str) -> Result<Vec<f32>, CallsignError> {
        let c = callsign(call)?;
        let mut bits = vec![0f32; self.n_bits];
        unsafe {
            ffi::hl2rade_callsign_bits(
                self.raw,
                c.as_ptr() as *const c_char,
                c.len() as c_int,
                bits.as_mut_ptr(),
            )
        };
        Ok(bits)
    }

    /// Speech in (16 kHz): each modem frame it completes is appended to `out`.
    pub fn push(&mut self, mut speech: &[i16], out: &mut Vec<Iq>) {
        while !speech.is_empty() {
            let n = (FRAME - self.npcm).min(speech.len());
            self.pcm[self.npcm..self.npcm + n].copy_from_slice(&speech[..n]);
            self.npcm += n;
            speech = &speech[n..];
            if self.npcm == FRAME {
                self.npcm = 0;
                self.analyse(out);
            }
        }
    }

    /// The speech in hand that hasn't made a modem frame yet (samples).
    pub fn pending(&self) -> usize {
        self.nfeatures / NB_FEATURES * FRAME + self.npcm
    }

    /// The end of an over: the speech in hand completed with silence into a last modem frame (if there's any), then
    /// the end-of-over frame, appended to `out`. The next speech starts a new frame.
    pub fn finish(&mut self, out: &mut Vec<Iq>) {
        if self.npcm > 0 || self.nfeatures > 0 {
            if self.npcm > 0 {
                self.pcm[self.npcm..].fill(0);
                self.npcm = 0;
                self.analyse(out);
            }
            while self.nfeatures > 0 {
                self.pcm.fill(0);
                self.analyse(out);
            }
        }
        self.eoo(out);
    }

    /// The end-of-over frame alone, appended to `out`.
    pub fn eoo(&mut self, out: &mut Vec<Iq>) {
        let n = unsafe { ffi::hl2rade_tx_eoo(self.raw, self.iq.as_mut_ptr()) } as usize;
        out.extend(self.iq[..2 * n].as_chunks::<2>().0.iter().copied());
    }

    /// Drops the speech in hand (an over cut short: no end-of-over frame).
    pub fn discard(&mut self) {
        self.npcm = 0;
        self.nfeatures = 0;
    }

    /// One feature frame from self.pcm, and the modem frame if it completes one.
    fn analyse(&mut self, out: &mut Vec<Iq>) {
        let at = self.nfeatures;
        unsafe {
            ffi::hl2rade_speech_frame(
                self.raw,
                self.pcm.as_ptr(),
                self.features[at..at + NB_FEATURES].as_mut_ptr(),
            )
        };
        self.nfeatures += NB_FEATURES;
        if self.nfeatures == self.features.len() {
            self.nfeatures = 0;
            let n = unsafe { ffi::hl2rade_tx_frame(self.raw, self.features.as_ptr(), self.iq.as_mut_ptr()) } as usize;
            debug_assert_eq!(n, self.n_out);
            out.extend(self.iq[..2 * n].as_chunks::<2>().0.iter().copied());
        }
    }
}

impl Drop for Tx {
    fn drop(&mut self) {
        unsafe { ffi::hl2rade_tx_close(self.raw) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn callsigns() {
        assert_eq!(callsign(" m9psy "), Ok("M9PSY".into()));
        assert_eq!(callsign("VK5DGR/P"), Ok("VK5DGR/P".into()));
        assert_eq!(callsign(""), Err(CallsignError::Empty));
        assert_eq!(callsign("GM0ABC/MM"), Err(CallsignError::TooLong));
        assert_eq!(callsign("G4-ABC"), Err(CallsignError::Character('-')));
    }

    #[test]
    fn sizes() {
        let tx = Tx::new().unwrap();
        assert_eq!(tx.frame_len(), 960);
        assert_eq!(tx.eoo_len(), 1152);
        assert_eq!(tx.speech_per_frame(), 1920);
    }

    #[test]
    fn frames_and_finish() {
        let mut tx = Tx::new().unwrap();
        tx.set_callsign("K6AQ").unwrap();
        let mut out = Vec::new();
        // 2.5 modem frames of speech: two frames out, then the third completed with silence, then the end of over.
        let speech: Vec<i16> = (0..4800).map(|i| ((i as f32 * 0.07).sin() * 8000.0) as i16).collect();
        tx.push(&speech, &mut out);
        assert_eq!(out.len(), 2 * 960);
        assert_eq!(tx.pending(), 960);
        tx.finish(&mut out);
        assert_eq!(out.len(), 3 * 960 + 1152);
        assert_eq!(tx.pending(), 0);
        // The envelope: hard-limited at 1, nearly constant.
        let peak = out
            .iter()
            .map(|s| (s[0] * s[0] + s[1] * s[1]).sqrt())
            .fold(0f32, f32::max);
        assert!(peak <= 1.0001 && peak > 0.9, "peak {peak}");
    }
}
