//! The host side of a KiwiSDR (Offload): a KiwiSDR or FlyDog SDR running kiwi-offload's FPGA image and its kbridge,
//! which streams raw I/Q slices of the band to one host on TCP port 9073.
//!
//! - [`probe`]: what a kbridge is ([`Info`]), without attaching. [`identify`] tells a kiwi-offload box from a stock
//!   KiwiSDR from anything else; [`scan`] finds boxes on the local networks ([`local_subnets`]); [`Address::parse`]
//!   takes what a user types or pastes.
//! - [`Host::attach`]: the one host connection, data on TCP or UDP ([`Transport`]). Slices are asked for with
//!   [`Host::set_slice`] and arrive as [`Event`]s on a channel: [`IqBlock`]s of [`Complex32`] samples (full scale
//!   1.0: the DDC's 16-bit output; [`ddc_gain`] gives where that sits against the ADC), the slice messages,
//!   markers, gaps, time maps ([`TimeMap`]: each sample's UTC to the nanosecond), raw ADC snapshots and full-band
//!   waterfall rows. The box's own standing slices are never changed. [`Host::detach`] deletes this host's slices
//!   and closes.
//! - [`Board`]: slice planning as kbridge decides it (R, the rate, the cost on the links, the budgets).
//! - [`KwebWaterfall`]: kweb's zoomable waterfall as its own page gets it (a waterfall-only listener on the box's
//!   web port): the full band's rows, and zoomed in, DDC snapshots (1024 bins over 4.1 kHz to 1.96 MHz) or a running
//!   receiver's rows, which a host on kbridge's port never sees.
//! - [`KwebAudio`]: kweb demodulating for this client: a listener with one VFO ([`KwebAudio::tune`],
//!   [`KwebAudio::set_vfo`]) gets its audio ([`AudioFrame`]s, each stamped with its first sample's UTC), its
//!   [`Meter`] and the same waterfall, on one connection to the box's web port.
//!
//! Blocking sockets and threads; no async runtime.

mod address;
pub mod decode;
mod error;
mod host;
mod identify;
mod info;
pub mod kweb;
pub mod kweb_audio;
mod kweb_conn;
mod net;
mod plan;
mod scan;
mod timemap;
pub mod wire;

pub use address::Address;
pub use error::Error;
pub use host::{Event, Gap, Host, HostStats, IqBlock, Options, SliceSpec, SliceState, Transport};
pub use identify::{Identity, USER_AGENT, identify, identify_at, kiwid_status, kiwid_ver};
pub use info::{Drops, Gps, Hw, Info, probe};
pub use kweb::{KwebEvent, KwebOptions, KwebStats, KwebWaterfall};
pub use kweb_audio::{
    AudioFrame, AudioStats, AudioStatus, KwebAgc, KwebAudio, KwebAudioEvent, KwebAudioOptions, KwebCodec, KwebMode,
    Meter, Note, NoteKind, Squelch, SquelchKind, Stamp, VfoSettings, VfoState,
};
pub use num_complex::Complex32;
pub use plan::{
    Board, BoardKind, Budget, BudgetError, FIR_DC_GAIN, LinkUse, MIN_R, PlanError, Planned, SlicePlan, check_ddcs,
    ddc_gain, link_bps, true_rate,
};
pub use scan::{Ipv4Net, MAX_ADDRESSES, local_subnets, scan};
pub use timemap::{TimeMap, TimeSource};
pub use wire::{DEFAULT_PORT, KiwiConfig, Route, SliceMsg, SliceStatus, WEB_PORT, WfHeader};
