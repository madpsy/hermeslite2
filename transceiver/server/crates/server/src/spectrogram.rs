//! The radio's spectrogram on its way to a page (engine/src/spectrogram.rs keeps it): a view binned to the page's
//! pixels, then each new row binned to its columns as it's written, so a page never gets more than a screen at once
//! and then a row a second. Each image is coded as differences from the row above (the first row: from the byte to
//! its left), which a second's mean barely leaves, then deflated.

use engine::spectrogram::{self as sg, Held, Image, Query, Ring, Stat};
use std::io::Write;
use wire::pb;

/// The most columns or rows a page may ask for.
const MAX_PX: u32 = 4096;

pub fn state(ring: Option<&Ring>) -> pb::SpectrogramState {
    let Some(r) = ring else { return pb::SpectrogramState::default() };
    let h = r.held();
    pb::SpectrogramState {
        kept: true,
        generation: r.generation(),
        oldest: h.map_or(0, |h| h.oldest),
        newest: h.map_or(0, |h| h.newest),
    }
}

/// A page's request as a query of what's held (t1 0: up to the newest).
pub fn query_of(g: &pb::SpectrogramGet, held: Option<Held>) -> Query {
    let t1 = if g.t1 == 0 { held.map_or(g.t0, |h| h.newest + 1) } else { g.t1 };
    Query {
        t0: g.t0,
        t1,
        f0_hz: if g.f0_hz.is_finite() { g.f0_hz } else { 0.0 },
        f1_hz: if g.f1_hz.is_finite() { g.f1_hz } else { 0.0 },
        width: g.width.min(MAX_PX),
        height: g.height.min(MAX_PX),
        stat: Stat::from_i32(g.stat),
        fmax: !g.fmean,
    }
}

/// Each byte as its difference (mod 256) from the one above it, the first row's from the one to its left.
pub fn delta(data: &[u8], cols: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    for (i, &b) in data.iter().enumerate() {
        let prev = if i >= cols {
            data[i - cols]
        } else if i > 0 {
            data[i - 1]
        } else {
            0
        };
        out.push(b.wrapping_sub(prev));
    }
    out
}

/// `delta` undone (the page's way, for the tests).
#[cfg(test)]
pub fn undelta(d: &[u8], cols: usize) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::with_capacity(d.len());
    for (i, &b) in d.iter().enumerate() {
        let prev = if i >= cols {
            out[i - cols]
        } else if i > 0 {
            out[i - 1]
        } else {
            0
        };
        out.push(b.wrapping_add(prev));
    }
    out
}

fn deflate(b: &[u8]) -> Vec<u8> {
    let mut z = flate2::write::DeflateEncoder::new(Vec::with_capacity(b.len() / 3 + 64), flate2::Compression::new(6));
    z.write_all(b).expect("to a Vec");
    z.finish().expect("to a Vec")
}

/// An image for a page.
pub fn to_pb(seq: u32, live: bool, ring: &Ring, stat: Stat, img: &Image) -> pb::SpectrogramImage {
    let data = deflate(&delta(&img.data, img.cols as usize));
    tracing::debug!(
        "spectrogram image: {} rows of {} s, {} columns of {} bins, {} B as {} B",
        img.rows,
        img.secs_per_row,
        img.cols,
        img.bins_per_col,
        img.data.len(),
        data.len()
    );
    pb::SpectrogramImage {
        seq,
        live,
        state: Some(state(Some(ring))),
        stat: stat as i32,
        t0: img.t0,
        secs_per_row: img.secs_per_row,
        rows: img.rows,
        first_bin: img.first_bin,
        bins_per_col: img.bins_per_col,
        cols: img.cols,
        bin_hz: sg::BIN_HZ,
        db_min: sg::DB_MIN,
        db_step: sg::DB_STEP,
        data,
        counts: img.counts.clone(),
        flags: img.flags.clone(),
    }
}

/// A page's live rows: what they're binned to, the last second sent and the ring's generation it was sent in.
pub struct Live {
    pub q: Query,
    pub sent: i64,
    pub generation: u64,
}

impl Live {
    /// From a page's request: rows after `after` (at most the hour back), else from the next one written.
    pub fn new(l: &pb::SpectrogramLive, ring: &Ring) -> Live {
        let newest = ring.newest();
        let sent = match (l.after, newest) {
            (a, Some(n)) if a > 0 => a.max(n - sg::ROWS as i64).min(n),
            (a, None) if a > 0 => a,
            (_, n) => n.unwrap_or(0),
        };
        let q = query_of(
            &pb::SpectrogramGet {
                f0_hz: l.f0_hz,
                f1_hz: l.f1_hz,
                width: l.width,
                height: 1,
                stat: l.stat,
                fmean: l.fmean,
                ..Default::default()
            },
            None,
        );
        Live { q, sent, generation: ring.generation() }
    }

    /// The rows written since the last sent, as one image (a row each second), if any. A clear since: its state
    /// instead (the page starts again), the rows after it to follow.
    pub fn due(&mut self, ring: &Ring) -> Option<pb::server_message::Msg> {
        use pb::server_message::Msg as S;
        let g = ring.generation();
        if g != self.generation {
            self.generation = g;
            self.sent = ring.newest().unwrap_or(0);
            return Some(S::SpectrogramState(state(Some(ring))));
        }
        let n = ring.newest()?;
        if n <= self.sent {
            return None;
        }
        // (from the oldest held: none before a clear)
        let oldest = ring.held().map_or(n, |h| h.oldest);
        let t0 = (self.sent + 1).max(oldest);
        let q = Query { t0, t1: n + 1, height: (n + 1 - t0) as u32, ..self.q };
        self.sent = n;
        let img = ring.query(&q);
        Some(S::SpectrogramImage(to_pb(0, true, ring, q.stat, &img)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    const T: i64 = 1_798_000_000;

    fn inflate(b: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        flate2::read::DeflateDecoder::new(b).read_to_end(&mut out).unwrap();
        out
    }

    fn put(ring: &Ring, s: i64, f: impl Fn(usize) -> u8) {
        let row: Vec<u8> = (0..sg::BINS).map(f).collect();
        ring.put(s, [&row, &row, &row], 100, 0);
    }

    #[test]
    fn delta_round_trips_whatever_the_bytes() {
        let data: Vec<u8> = (0..997u32).map(|i| (i * 7919 % 251) as u8).collect();
        for cols in [1, 2, 13, 997] {
            assert_eq!(undelta(&delta(&data, cols), cols), data, "{cols}");
        }
        assert_eq!(delta(&[5, 7, 6, 9, 9, 9], 3), vec![5, 2, 255, 4, 2, 3]);
    }

    #[test]
    fn an_image_comes_out_as_it_went_in_and_smaller() {
        let ring = Ring::new();
        // A noise-like floor that barely moves from one second to the next, as a second's mean does.
        for s in 0..600 {
            put(&ring, T + s, |b| 60 + ((b * 31 + (s as usize % 3)) % 5) as u8);
        }
        let q = query_of(
            &pb::SpectrogramGet {
                t0: T,
                t1: 0,
                f0_hz: 0.0,
                f1_hz: 30.72e6,
                width: 1500,
                height: 600,
                ..Default::default()
            },
            ring.held(),
        );
        assert_eq!((q.t1, q.fmax), (T + 600, true));
        let img = ring.query(&q);
        let p = to_pb(7, false, &ring, q.stat, &img);
        assert_eq!((p.seq, p.rows, p.cols, p.secs_per_row, p.bins_per_col), (7, 600, 1311, 1, 5));
        assert_eq!(undelta(&inflate(&p.data), p.cols as usize), img.data);
        assert!(p.data.len() * 3 < img.data.len(), "{} of {}", p.data.len(), img.data.len());
        assert_eq!(p.state, Some(pb::SpectrogramState { kept: true, generation: 0, oldest: T, newest: T + 599 }));
    }

    #[test]
    fn pages_ask_for_no_more_than_the_limit() {
        let q = query_of(
            &pb::SpectrogramGet { width: 100_000, height: 100_000, f0_hz: f64::NAN, ..Default::default() },
            None,
        );
        assert_eq!((q.width, q.height, q.f0_hz), (MAX_PX, MAX_PX, 0.0));
    }

    fn image(m: Option<pb::server_message::Msg>) -> pb::SpectrogramImage {
        match m {
            Some(pb::server_message::Msg::SpectrogramImage(i)) => i,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn live_rows_follow_the_ring_and_catch_up_once() {
        let ring = Ring::new();
        for s in 0..10 {
            put(&ring, T + s, |_| 50);
        }
        let req = pb::SpectrogramLive { on: true, f0_hz: 7.0e6, f1_hz: 7.3e6, width: 40, ..Default::default() };
        // From now: nothing until the next row.
        let mut l = Live::new(&req, &ring);
        assert!(l.due(&ring).is_none());
        put(&ring, T + 10, |_| 51);
        let i = image(l.due(&ring));
        assert_eq!((i.live, i.t0, i.rows, i.bins_per_col, i.cols), (true, T + 10, 1, 2, 33));
        assert!(l.due(&ring).is_none());
        // A page back after a while: the seconds it missed, in one image.
        let mut l = Live::new(&pb::SpectrogramLive { after: T + 6, ..req }, &ring);
        let i = image(l.due(&ring));
        assert_eq!((i.t0, i.rows, i.secs_per_row), (T + 7, 4, 1));
        // Gone too long: the hour at most.
        let mut l = Live::new(&pb::SpectrogramLive { after: T - 7200, ..req }, &ring);
        let i = image(l.due(&ring));
        assert_eq!((i.t0, i.rows), (T, 11), "from the oldest held");
        // A clear: the state, then the rows after it.
        ring.clear(T + 20);
        match l.due(&ring) {
            Some(pb::server_message::Msg::SpectrogramState(s)) => assert_eq!((s.generation, s.oldest), (1, 0)),
            other => panic!("{other:?}"),
        }
        assert!(l.due(&ring).is_none());
        put(&ring, T + 20, |_| 52);
        let i = image(l.due(&ring));
        assert_eq!((i.t0, i.rows), (T + 20, 1));
    }
}
