//! Client for UberSDR web receivers: from an address a user types to audio. `probe` finds the receiver and reads its
//! description, `admit` asks for a place on it (the server's `/connection` check, which every audio socket needs
//! first), and `AudioStream` is the audio websocket: protocol version 4 (lossless PCM by the predictive codec, or
//! Opus; IQ optionally at reduced depth), the tuning, AGC, squelch and IQ-margin commands, and the server's status
//! and error messages. `SpectrumStream` is the spectrum websocket on the same session: frames in frequency order with
//! the view the server applied, and the zoom, pan and rate commands. `public_instances` reads the public instance
//! list.
//!
//! Blocking throughout; callers run it on their own threads. Ported from the server's Go source: the websocket
//! handlers and their client messages, the `/connection` and `/api/description` handlers, `pcm_binary.go`, and the
//! reference client's version 4 decoders.

mod address;
mod admit;
mod describe;
mod error;
mod http;
mod human;
mod pcm;
mod registry;
mod spectrum;
mod stream;
mod v4;

pub use address::candidates;
pub use admit::{Admission, admission_from_response, admit, admit_with_pass, new_session_id};
pub use describe::{Description, describe, parse_description, probe};
pub use error::Error;
pub use human::{HumanAnswer, HumanChallenge};
pub use pcm::{Packet, decode_pcm_zstd};
pub use registry::{PublicInstance, REGISTRY, band_quality, distance_bearing, parse_public, public_instances};
pub use spectrum::{
    MAX_RATE_DIVISOR, MIN_BIN_BW_HZ, MIN_BIN_COUNT, SPECTRUM_VERSION, SpectrumBins, SpectrumConfig, SpectrumDecoder,
    SpectrumEvent, SpectrumFrame, SpectrumStream, clamp_center, rate_message, snap_bin_bw, spectrum_url, zoom_geometry,
    zoom_message,
};
pub use stream::{
    Agc, AudioStream, Event, MARGIN_DEFAULT_DB, MARGIN_MAX_DB, MARGIN_MIN_DB, StreamOptions, Tuning, agc_message,
    clamp_margin, is_iq_mode, margin_message, margin_to_wire, squelch_message, tune_message, ws_url,
};
pub use v4::{Header as V4Header, HeaderDecoder as V4HeaderDecoder, OpusV4Decoder, PcmV4Decoder};

/// The User-Agent every request carries: the program and its version, never anything about the user.
pub const USER_AGENT: &str = concat!("hl2trx/", env!("CARGO_PKG_VERSION"));
