//! RADE, the transmitter: FreeDV's Radio Autoencoder digital voice, V1 or V2, as FreeDV's programs put it on the air.
//!
//! Speech at 16 kHz goes in; every 10 ms of it is analysed into a frame of features (LPCNet's analysis, from Opus), and
//! the encoder (a neural network) and the OFDM modulator make modem frames of them at 8 kHz, an analytic (upper
//! sideband) signal:
//!
//! - V1: every twelve feature frames (120 ms) a modem frame of 960 complex samples, 30 carriers between about 750 and
//!   2250 Hz, its envelope nearly constant. At the end of an over the end-of-over frame (1152 samples) carries the
//!   station's callsign, coded as FreeDV's programs code it, so their receivers show who was sending.
//! - V2: every four (40 ms) a modem frame of 320 samples, 14 carriers between about 1060 and 1880 Hz, through the SSB
//!   band-pass filter the model was trained under. Every frame carries a bit of the callsign, looping for the whole
//!   over (FreeDV's V2 coding); the end-of-over frame (960 samples) carries none.
//!
//! The two don't receive each other. It is the pinned C library itself (vendor/: rade_c, the parts of Opus it uses,
//! FreeDV's callsign codings; see vendor/PINS and vendor/update.sh), compiled into the binary, its encoders' weights
//! embedded: nothing is loaded at run time. The receiver isn't here: receiving is the page's (built to WebAssembly
//! there).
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

/// Which RADE.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Version {
    #[default]
    V1,
    V2,
}

impl Version {
    /// The mode's name as FreeDV's programs give it (FreeDV Reporter's mode): RADEV1, RADEV2.
    pub fn name(self) -> &'static str {
        match self {
            Version::V1 => "RADEV1",
            Version::V2 => "RADEV2",
        }
    }

    /// The longest callsign it carries: V1's end-of-over frame 8 characters, V2's stream 32 (four blocks of 8).
    pub fn callsign_max(self) -> usize {
        match self {
            Version::V1 => 8,
            Version::V2 => 32,
        }
    }

    fn c(self) -> c_int {
        match self {
            Version::V1 => 1,
            Version::V2 => 2,
        }
    }
}

mod ffi {
    use super::*;
    #[repr(C)]
    pub struct Tx {
        _private: [u8; 0],
    }
    unsafe extern "C" {
        pub fn hl2rade_tx_open(version: c_int, weights: *const c_void, len: c_int) -> *mut Tx;
        pub fn hl2rade_tx_close(tx: *mut Tx);
        pub fn hl2rade_n_features(tx: *const Tx) -> c_int;
        pub fn hl2rade_n_tx_out(tx: *const Tx) -> c_int;
        pub fn hl2rade_n_eoo_out(tx: *const Tx) -> c_int;
        pub fn hl2rade_n_eoo_bits(tx: *const Tx) -> c_int;
        pub fn hl2rade_speech_frame(tx: *mut Tx, pcm: *const i16, features: *mut f32);
        pub fn hl2rade_tx_frame(tx: *mut Tx, features: *const f32, iq: *mut f32) -> c_int;
        pub fn hl2rade_tx_eoo(tx: *mut Tx, iq: *mut f32) -> c_int;
        pub fn hl2rade_callsign_bits(tx: *mut Tx, call: *const c_char, len: c_int, bits: *mut f32);
        pub fn hl2rade_set_callsign(tx: *mut Tx, call: *const c_char, len: c_int);
        pub fn hl2rade_callsign_symbols(
            tx: *const Tx,
            call: *const c_char,
            len: c_int,
            symbols: *mut f32,
            n: c_int,
        ) -> c_int;
    }
}

/// The encoders' weights (Opus's weights blobs, from rade_c's generated arrays: vendor/update.sh), aligned as the
/// arrays inside them need (the encoders read them where they are).
#[repr(C, align(64))]
struct Aligned<B: ?Sized>(B);
static WEIGHTS_V1: &Aligned<[u8]> = &Aligned(*include_bytes!("../vendor/weights/rade_v1_enc.bin"));
static WEIGHTS_V2: &Aligned<[u8]> = &Aligned(*include_bytes!("../vendor/weights/rade_v2_enc.bin"));

/// A complex sample: (in phase, quadrature).
pub type Iq = [f32; 2];

/// Why a callsign can't be sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallsignError {
    Empty,
    /// Longer than the version carries ([`Version::callsign_max`]): that many.
    TooLong(usize),
    /// A character the end-of-over frame can't carry (letters, digits and `/` are what callsigns use).
    Character(char),
}

impl std::fmt::Display for CallsignError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CallsignError::Empty => write!(f, "no callsign"),
            CallsignError::TooLong(n) => write!(f, "longer than {n} characters, as RADE sends at most"),
            CallsignError::Character(c) => write!(f, "'{c}' can't be sent in RADE's callsign"),
        }
    }
}

impl std::error::Error for CallsignError {}

/// The callsign as it will be sent (upper case, trimmed), or why it can't be: 1 to [`Version::callsign_max`] of
/// letters, digits and `/`. (V1's coding also carries a few punctuation marks, and both drop what they can't carry
/// without a word: refusing them here means what goes on the air is exactly the callsign shown.)
pub fn callsign(version: Version, call: &str) -> Result<String, CallsignError> {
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
    if c.len() > version.callsign_max() {
        return Err(CallsignError::TooLong(version.callsign_max()));
    }
    Ok(c)
}

/// The transmitter.
pub struct Tx {
    raw: *mut ffi::Tx,
    version: Version,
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
    pub fn new(version: Version) -> Option<Tx> {
        let w = match version {
            Version::V1 => WEIGHTS_V1,
            Version::V2 => WEIGHTS_V2,
        };
        let raw = unsafe { ffi::hl2rade_tx_open(version.c(), w.0.as_ptr() as *const c_void, w.0.len() as c_int) };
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
            version,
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

    /// Which RADE it sends.
    pub fn version(&self) -> Version {
        self.version
    }

    /// Complex samples in a modem frame (V1 960: 120 ms; V2 320: 40 ms).
    pub fn frame_len(&self) -> usize {
        self.n_out
    }

    /// Complex samples in the end-of-over frame (V1 1152: 144 ms; V2 960: 120 ms).
    pub fn eoo_len(&self) -> usize {
        self.n_eoo
    }

    /// Speech samples a modem frame takes (V1 1920: 120 ms; V2 640: 40 ms).
    pub fn speech_per_frame(&self) -> usize {
        self.features.len() / NB_FEATURES * FRAME
    }

    /// The callsign sent from now on (checked by [`callsign`]): V1's end-of-over frame carries it, V2 streams it from
    /// its first bit in the next modem frame.
    pub fn set_callsign(&mut self, call: &str) -> Result<(), CallsignError> {
        let c = callsign(self.version, call)?;
        unsafe { ffi::hl2rade_set_callsign(self.raw, c.as_ptr() as *const c_char, c.len() as c_int) };
        self.call = Some(c);
        Ok(())
    }

    /// The callsign set, if one is.
    pub fn call(&self) -> Option<&str> {
        self.call.as_deref()
    }

    /// V1: the end-of-over frame's bits for `call`, as [`Tx::set_callsign`] sets them (for tests and checks). Empty in
    /// V2.
    pub fn callsign_bits(&mut self, call: &str) -> Result<Vec<f32>, CallsignError> {
        let c = callsign(self.version, call)?;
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

    /// V2: the first `n` data symbols (+1/-1, a bit each) streamed for `call`, as [`Tx::set_callsign`] starts them
    /// (for tests and checks). Empty in V1.
    pub fn callsign_symbols(&self, call: &str, n: usize) -> Result<Vec<f32>, CallsignError> {
        let c = callsign(self.version, call)?;
        let mut s = vec![0f32; n];
        let got = unsafe {
            ffi::hl2rade_callsign_symbols(
                self.raw,
                c.as_ptr() as *const c_char,
                c.len() as c_int,
                s.as_mut_ptr(),
                n as c_int,
            )
        };
        s.truncate(got.max(0) as usize);
        Ok(s)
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
        use Version::*;
        assert_eq!(callsign(V1, " m9psy "), Ok("M9PSY".into()));
        assert_eq!(callsign(V1, "VK5DGR/P"), Ok("VK5DGR/P".into()));
        assert_eq!(callsign(V1, ""), Err(CallsignError::Empty));
        assert_eq!(callsign(V1, "GM0ABC/MM"), Err(CallsignError::TooLong(8)));
        assert_eq!(callsign(V1, "G4-ABC"), Err(CallsignError::Character('-')));
        // V2 carries compound calls whole, up to 32 characters.
        assert_eq!(callsign(V2, "ve3/kg6aov/mm"), Ok("VE3/KG6AOV/MM".into()));
        assert_eq!(callsign(V2, &"A".repeat(32)), Ok("A".repeat(32)));
        assert_eq!(callsign(V2, &"A".repeat(33)), Err(CallsignError::TooLong(32)));
        assert_eq!(callsign(V2, "G4 ABC"), Err(CallsignError::Character(' ')));
        assert_eq!((V1.name(), V2.name()), ("RADEV1", "RADEV2"));
    }

    #[test]
    fn sizes() {
        let tx = Tx::new(Version::V1).unwrap();
        assert_eq!(tx.version(), Version::V1);
        assert_eq!((tx.frame_len(), tx.eoo_len(), tx.speech_per_frame()), (960, 1152, 1920));
        let tx = Tx::new(Version::V2).unwrap();
        assert_eq!(tx.version(), Version::V2);
        assert_eq!((tx.frame_len(), tx.eoo_len(), tx.speech_per_frame()), (320, 960, 640));
    }

    fn speech(n: usize) -> Vec<i16> {
        (0..n).map(|i| ((i as f32 * 0.07).sin() * 8000.0) as i16).collect()
    }

    fn peak(iq: &[Iq]) -> f32 {
        iq.iter().map(|s| (s[0] * s[0] + s[1] * s[1]).sqrt()).fold(0f32, f32::max)
    }

    #[test]
    fn frames_and_finish() {
        let mut tx = Tx::new(Version::V1).unwrap();
        tx.set_callsign("K6AQ").unwrap();
        let mut out = Vec::new();
        // 2.5 modem frames of speech: two frames out, then the third completed with silence, then the end of over.
        tx.push(&speech(4800), &mut out);
        assert_eq!(out.len(), 2 * 960);
        assert_eq!(tx.pending(), 960);
        tx.finish(&mut out);
        assert_eq!(out.len(), 3 * 960 + 1152);
        assert_eq!(tx.pending(), 0);
        // The envelope: hard-limited at 1, nearly constant.
        let p = peak(&out);
        assert!(p <= 1.0001 && p > 0.9, "peak {p}");
    }

    #[test]
    fn v2_frames_and_finish() {
        let mut tx = Tx::new(Version::V2).unwrap();
        tx.set_callsign("K6AQ").unwrap();
        let mut out = Vec::new();
        // 2.5 modem frames of speech, as V1's above.
        tx.push(&speech(1600), &mut out);
        assert_eq!(out.len(), 2 * 320);
        assert_eq!(tx.pending(), 320);
        tx.finish(&mut out);
        assert_eq!(out.len(), 3 * 320 + 960);
        assert_eq!(tx.pending(), 0);
        // The level: about 0.707 RMS, its peaks a little over (no hard limit, the band-pass filter after).
        let mut out = Vec::new();
        tx.push(&speech(64_000), &mut out);
        let rms = (out.iter().map(|s| s[0] * s[0] + s[1] * s[1]).sum::<f32>() / out.len() as f32).sqrt();
        let p = peak(&out);
        assert!((0.6..0.8).contains(&rms), "rms {rms}");
        assert!(p > rms && p < 2.0, "peak {p}");
    }

    #[test]
    fn v2_callsign_stream() {
        let tx = Tx::new(Version::V2).unwrap();
        // One block of 112 bits, looping; +1/-1.
        let s = tx.callsign_symbols("K6AQ", 3 * 112).unwrap();
        assert_eq!(s.len(), 336);
        assert!(s.iter().all(|v| *v == 1.0 || *v == -1.0));
        assert_eq!(s[..112], s[112..224]);
        assert_ne!(s[..112], tx.callsign_symbols("M9PSY", 112).unwrap()[..]);
        // Nine to sixteen characters take two blocks, cycled in turn.
        let l = tx.callsign_symbols("VE3/KG6AOV/MM", 4 * 112).unwrap();
        assert_ne!(l[..112], l[112..224]);
        assert_eq!(l[..224], l[224..]);
        // Case doesn't matter; V1 has no stream, V2 no end-of-over bits.
        assert_eq!(tx.callsign_symbols("k6aq", 112).unwrap(), s[..112]);
        let mut v1 = Tx::new(Version::V1).unwrap();
        assert!(v1.callsign_symbols("K6AQ", 112).unwrap().is_empty());
        let mut tx = tx;
        assert!(tx.callsign_bits("K6AQ").unwrap().is_empty());
    }
}
