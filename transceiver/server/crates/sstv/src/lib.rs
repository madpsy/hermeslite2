//! Analog SSTV, ported step for step from SSTV Next (GPL-3.0) by hg0mv: its mode table, encoder, FSK ID, FM
//! discriminator, tone spectrum and receiver. The tests compare the port's output with the original's, bit for bit.

// (the original's shape kept, for comparing step by step: its index loops, comparisons that a NaN fails, argument lists
// and arithmetic as written)
#![allow(
    clippy::needless_range_loop,
    clippy::too_many_arguments,
    clippy::manual_clamp,
    clippy::neg_cmp_op_on_partial_ord,
    clippy::identity_op,
    clippy::manual_div_ceil
)]

pub mod demod;
pub mod fskid;
pub mod image;
pub mod live;
pub mod modes;
pub mod rx;
pub mod tones;
pub mod tx;

pub use image::Image;
pub use modes::Mode;
