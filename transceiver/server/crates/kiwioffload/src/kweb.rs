//! kweb's zoomable waterfall, as its own web page gets it: a WebSocket to kweb (the box's web receiver, port 8073)
//! joined as a waterfall-only listener (`/ws?noaudio`, as the page connects with its audio box off).
//!
//! A host on kbridge's port never sees kbridge's DDC snapshots; kweb's page does. With `[kweb] zoom_waterfall` on,
//! each listener has one main waterfall that zooms anywhere in 0..adc/2: wider than 1.96 MHz (or 2 kHz per pixel and
//! coarser) it is the full band's rows (8192 bins of adc / 16384: 4.07 kHz on a KiwiSDR); zoomed in, a running
//! receiver's own rows or FFTs of its I/Q where one covers the view, else DDC snapshots of the view (1024 bins over
//! spans of 4.1 kHz to 1.96 MHz, from a spare DDC among the last four), always over the full band's rows.
//!
//! The protocol (kweb/src/main.cpp, kweb/www/index.html, kweb/src/wfenc.hpp):
//! - The client sends JSON text: `{"t":"view","wide":{"f0":..,"f1":..,"px":..},"narrow":{..}}` sets the view (Hz
//!   edges and width in pixels: kweb reduces every row to those pixels), `{"t":"vis","on":..}` (sent on opening, as
//!   the page does), `{"t":"wf","on":..}` (rows off/on). Nothing else is ever sent from here: no VFO, no source, no
//!   tuning, no owner or admin message.
//! - kweb sends JSON text (`status` each second, `zoom` when what feeds the view changes, `note`, and `full` when it
//!   has `max_users` listeners, then closes) and binary rows: u8 type (1: the main view), u8 flags (bit0 full, bit1
//!   another provider from this row on, bit2 partly filled from the full band's rows), u16 px, u32 seq, u32 base_seq,
//!   f64 f0, f64 f1, then px codes (full) or ceil(px / 8) mask bytes and the changed codes (delta), little endian.
//!   Codes are 0.5 dB steps: dBFS = code / 2 - 140; code 0 is "no data there".
//!
//! [`RowDecoder`] applies rows exactly as the page does; [`view_for`] is the page's view clamp. [`KwebWaterfall`]
//! runs the connection on a thread and sends [`KwebEvent`]s on a channel. [`crate::KwebAudio`] is the same listener
//! with a VFO (its audio and meter) and the same waterfall on one connection.

use crate::Error;
use crate::kweb_audio::KwebAudioEvent;
use crate::kweb_conn::{Core, CoreOptions};
use crossbeam_channel::Receiver;
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;

/// The row header's length (wfenc.hpp: type, flags, px, seq, base_seq, f0, f1).
pub const ROW_HEADER: usize = 28;
/// The widest view kweb takes (`WfEnc::view_ok`: 1..=8192 pixels).
pub const MAX_PX: u32 = 8192;
/// The page's band before kweb's first status names the board's (`TOP`: a KiwiSDR's 33.3333 MHz).
pub const DEFAULT_TOP_HZ: f64 = 33.3333e6;
/// The narrowest span kweb's snapshots serve (`kSnapMinSpan`, R 8192).
pub const SNAPSHOT_MIN_SPAN_HZ: f64 = 4.1e3;

/// A row code in dBFS, as the page has it (`code / 2 - 140`). Code 0 means no data there (the page leaves such a
/// pixel out of its spectrum line): see [`code_level`].
pub fn code_dbfs(code: u8) -> f32 {
    code as f32 / 2.0 - 140.0
}

/// A row code in dBFS, `None` for code 0 (no data there: outside the source, as the page's spectrum leaves it out).
pub fn code_level(code: u8) -> Option<f32> {
    (code != 0).then(|| code_dbfs(code))
}

/// The widest span kweb's snapshots serve: adc / (2 × 17) (`snap_max_span`: 1.96 MHz on a KiwiSDR, 3.68 on a FlyDog).
pub fn snapshot_max_span_hz(top_hz: f64) -> f64 {
    top_hz / 17.0
}

/// A view: rows cover [f0, f1) Hz in px pixels, pixel x over [f0 + x w, f0 + (x + 1) w), w = (f1 - f0) / px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub f0: f64,
    pub f1: f64,
    pub px: u32,
}

impl View {
    pub fn span(&self) -> f64 {
        self.f1 - self.f0
    }
    pub fn hz_per_px(&self) -> f64 {
        (self.f1 - self.f0) / self.px.max(1) as f64
    }
    pub fn center(&self) -> f64 {
        (self.f0 + self.f1) / 2.0
    }
}

/// The page's clamp of a main view to [a, b] (index.html `setView` for the wide view): at least `min_span` wide
/// (widened about its centre), no wider than 0..top, then moved inside it.
pub fn clamp_view(a: f64, b: f64, top: f64, min_span: f64) -> (f64, f64) {
    let (lo, hi) = (0.0, top);
    let (mut a, mut b) = (a, b);
    if b - a < min_span {
        let c = (a + b) / 2.0;
        a = c - min_span / 2.0;
        b = c + min_span / 2.0;
    }
    if b - a > hi - lo {
        a = lo;
        b = hi;
    }
    if a < lo {
        b += lo - a;
        a = lo;
    }
    if b > hi {
        a -= b - hi;
        b = hi;
    }
    (a, b)
}

/// The view asked as a centre, span and width, as the page makes it: edges centre ∓ span / 2, clamped as
/// [`clamp_view`] does, the width held to kweb's 1..=8192 pixels.
pub fn view_for(center_hz: f64, span_hz: f64, width_px: u32, top_hz: f64, min_span_hz: f64) -> View {
    let (f0, f1) = clamp_view(center_hz - span_hz / 2.0, center_hz + span_hz / 2.0, top_hz, min_span_hz);
    View { f0, f1, px: width_px.clamp(1, MAX_PX) }
}

/// A number as JavaScript's `JSON.stringify` writes it (the shortest form that reads back the same; no `.0` on a
/// whole number; -0 as 0), for the values a view holds (finite, below 1e21).
pub fn js_number(x: f64) -> String {
    if x == 0.0 { "0".to_string() } else { format!("{x}") }
}

/// The page's view message for the main view (`sendView`), its narrow view as the page has it with
/// `zoom_waterfall` on (hidden: 0, 0, 0 px, which kweb leaves alone).
pub fn view_json(v: &View) -> String {
    format!(
        "{{\"t\":\"view\",\"wide\":{{\"f0\":{},\"f1\":{},\"px\":{}}},\"narrow\":{{\"f0\":0,\"f1\":0,\"px\":0}}}}",
        js_number(v.f0),
        js_number(v.f1),
        v.px
    )
}

/// The page's `{t:'vis'}`: shown (rows and snapshot views) or hidden (kweb sends none and drops its snapshot view).
pub fn vis_json(on: bool) -> String {
    format!("{{\"t\":\"vis\",\"on\":{on}}}")
}

/// The page's `{t:'wf'}`: the waterfall on or off (off: no rows of any kind, nothing held for the view).
pub fn wf_json(on: bool) -> String {
    format!("{{\"t\":\"wf\",\"on\":{on}}}")
}

/// What feeds the view, as kweb says it (`zoom_json`).
#[derive(Clone, Debug, PartialEq)]
pub enum Tier {
    /// The full band's rows alone (4.07 kHz bins).
    Full,
    /// A running receiver's own rows, over the full band's.
    Source,
    /// FFTs of a running receiver's I/Q (captures), over the full band's.
    Capture,
    /// DDC snapshots of this view (a spare DDC): 1024 bins across it.
    Snapshot,
    Other(String),
}

impl Tier {
    fn parse(s: &str) -> Tier {
        match s {
            "full" => Tier::Full,
            "source" => Tier::Source,
            "capture" => Tier::Capture,
            "snapshot" => Tier::Snapshot,
            x => Tier::Other(x.to_string()),
        }
    }
}

/// kweb's `{t:'zoom'}` (also in each status): the view's provider.
#[derive(Clone, Debug, PartialEq)]
pub struct Zoom {
    pub tier: Tier,
    /// The source's key (kweb's: -99 none, -1 the shared window, -2.. bands, >= 0 a host slice).
    pub src: i32,
    /// Its bins' width in Hz (the full band's adc / 16384; a snapshot's for this view).
    pub detail_hz: f64,
    /// Where the detail is: [f0, f1] Hz (`None`: the full band alone).
    pub fine: Option<(f64, f64)>,
    /// Snapshots: a row made for this very view has come.
    pub live: Option<bool>,
    pub name: Option<String>,
    /// Why the view is not on the detail it would take (no spare receiver, captures refused for the CPU).
    pub why: Option<String>,
}

impl Zoom {
    fn parse(v: &Value) -> Option<Zoom> {
        let fine = v.get("fine").and_then(Value::as_array).and_then(|a| match a.as_slice() {
            [x, y] => Some((x.as_f64()?, y.as_f64()?)),
            _ => None,
        });
        Some(Zoom {
            tier: Tier::parse(v.get("tier")?.as_str()?),
            src: v.get("src").and_then(Value::as_i64).unwrap_or(-99) as i32,
            detail_hz: v.get("detail_hz").and_then(Value::as_f64).unwrap_or(0.0),
            fine,
            live: v.get("live").and_then(Value::as_bool),
            name: v.get("name").and_then(Value::as_str).map(str::to_string),
            why: v.get("why").and_then(Value::as_str).map(str::to_string),
        })
    }
}

/// kweb's status (each second, and at once after a change), the parts a waterfall viewer uses.
#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    /// The top of the band: adc / 2 (33.3333 MHz on a KiwiSDR, 62.5 on a FlyDog).
    pub top_hz: f64,
    /// `zoom_waterfall` on (one zoomable main view) and the page's narrowest span for it.
    pub zoom_on: bool,
    pub min_span_hz: f64,
    /// Web listeners now (this one included).
    pub users: u32,
    /// kweb made this connection the owner (the first listener when no password is set: may move the free window).
    pub owner: bool,
    /// The source kweb put this listener on (kweb's key; -99 none).
    pub src: i32,
    /// That source's DDC state ("active", "requested", "idle", "full", ...) and kweb's message about it.
    pub ddc_state: String,
    pub msg: String,
    /// The CPU guard: what is free for new work (% of the core) and whether it is short.
    pub cpu_free: Option<f64>,
    pub cpu_busy: bool,
    /// The view's provider, when kweb has told this listener one.
    pub zoom: Option<Zoom>,
}

impl Status {
    fn parse(v: &Value) -> Status {
        let zc = v.get("zoom_cfg");
        let zoom_on = zc.and_then(|z| z.get("on")).and_then(Value::as_bool).unwrap_or(false);
        // the page: ZC.min = on ? zc.min_span || 2e3 : 50e3
        let min_span = zc.and_then(|z| z.get("min_span")).and_then(Value::as_f64).filter(|&m| m != 0.0);
        let ddc = v.get("ddc");
        let cpu = v.get("cpu");
        Status {
            top_hz: v.get("top").and_then(Value::as_f64).filter(|&t| t > 0.0).unwrap_or(DEFAULT_TOP_HZ),
            zoom_on,
            min_span_hz: if zoom_on { min_span.unwrap_or(2e3) } else { 50e3 },
            users: v.get("users").and_then(Value::as_u64).unwrap_or(0) as u32,
            owner: v.get("you").and_then(|y| y.get("owner")).and_then(Value::as_bool).unwrap_or(false),
            src: v.get("src").and_then(Value::as_i64).unwrap_or(-99) as i32,
            ddc_state: ddc.and_then(|d| d.get("state")).and_then(Value::as_str).unwrap_or("").to_string(),
            msg: v.get("msg").and_then(Value::as_str).unwrap_or("").to_string(),
            cpu_free: cpu.and_then(|c| c.get("free").or_else(|| c.get("idle"))).and_then(Value::as_f64),
            cpu_busy: cpu.and_then(|c| c.get("busy")).and_then(Value::as_bool).unwrap_or(false),
            zoom: v.get("zoom").and_then(Zoom::parse),
        }
    }
}

/// A message kweb sent as text.
#[derive(Clone, Debug, PartialEq)]
pub enum ServerText {
    Status(Box<Status>),
    Zoom(Zoom),
    Note(String),
    /// `max_users` listeners already: kweb closes this connection.
    Full(u32),
    /// Anything else (meters, the On air list): its `t`.
    Other(String),
}

/// One of kweb's text messages, `None` if it is not JSON with a `t`.
pub fn parse_text(s: &str) -> Option<ServerText> {
    parse_value(&serde_json::from_str(s).ok()?)
}

/// One of kweb's text messages, already parsed as JSON.
pub(crate) fn parse_value(v: &Value) -> Option<ServerText> {
    let t = v.get("t")?.as_str()?;
    Some(match t {
        "status" => ServerText::Status(Box::new(Status::parse(v))),
        "zoom" => ServerText::Zoom(Zoom::parse(v)?),
        "note" => ServerText::Note(v.get("msg").and_then(Value::as_str).unwrap_or("").to_string()),
        "full" => ServerText::Full(v.get("max").and_then(Value::as_u64).unwrap_or(0) as u32),
        x => ServerText::Other(x.to_string()),
    })
}

/// A row as the client holds it after a message: kweb's codes for the view [f0, f1) in px pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// kweb's row counter for this connection's view encoder, and the row a delta is against (seq - 1).
    pub seq: u32,
    pub base_seq: u32,
    /// Sent in full (else a delta applied to the row held).
    pub full: bool,
    /// The first row from another provider (flags bit1; always full): its levels may sit elsewhere.
    pub provider_changed: bool,
    /// Partly filled from the full band's rows around the detail (flags bit2).
    pub band_fill: bool,
    pub f0: f64,
    pub f1: f64,
    /// One code per pixel: dBFS = code / 2 - 140 ([`code_dbfs`]); 0 = no data there.
    pub codes: Vec<u8>,
    /// What kweb last said feeds the view (its `zoom` message before this row).
    pub zoom: Option<Arc<Zoom>>,
}

impl Row {
    pub fn px(&self) -> usize {
        self.codes.len()
    }
    pub fn view(&self) -> View {
        View { f0: self.f0, f1: self.f1, px: self.codes.len() as u32 }
    }
    /// The width of a pixel in Hz.
    pub fn hz_per_px(&self) -> f64 {
        (self.f1 - self.f0) / self.codes.len().max(1) as f64
    }
    /// The centre of pixel x in Hz (pixel 0's: f0 + half a pixel).
    pub fn freq(&self, x: usize) -> f64 {
        self.f0 + (x as f64 + 0.5) * self.hz_per_px()
    }
    /// Pixel x in dBFS, `None` where there is no data (code 0) or past the row.
    pub fn level(&self, x: usize) -> Option<f32> {
        self.codes.get(x).copied().and_then(code_level)
    }
    /// Every pixel in dBFS, NaN where there is no data (as the page's spectrum line).
    pub fn levels(&self) -> Vec<f32> {
        self.codes.iter().map(|&c| code_level(c).unwrap_or(f32::NAN)).collect()
    }
}

/// What became of a binary message.
#[derive(Clone, Debug, PartialEq)]
pub enum Applied {
    /// A main-view row: the row now held.
    Row(Row),
    /// A delta for a view other than the row held (or with none held): dropped, as the page drops it (kweb sends a
    /// full row after every view change, so this follows only a lost full row).
    DeltaDropped,
    /// Not a main-view row (a narrow row, audio: never asked for here).
    Ignored(u8),
    /// Too short for what its header says.
    Malformed,
}

/// The page's row decoding (index.html `onBinary`, the main view): a full row is held with the view it was made
/// for; a delta applies to the row held only if its view (f0, f1, px) is the same, the mask's set bits naming the
/// pixels whose codes follow it in order.
#[derive(Clone, Debug, Default)]
pub struct RowDecoder {
    held: Option<(Vec<u8>, f64, f64)>,
}

impl RowDecoder {
    pub fn new() -> Self {
        RowDecoder::default()
    }

    /// Forget the row held (the page does on a resize).
    pub fn reset(&mut self) {
        self.held = None;
    }

    /// The row held and its view.
    pub fn held(&self) -> Option<(&[u8], View)> {
        self.held.as_ref().map(|(c, f0, f1)| (c.as_slice(), View { f0: *f0, f1: *f1, px: c.len() as u32 }))
    }

    /// One binary message from kweb.
    pub fn apply(&mut self, msg: &[u8], zoom: Option<Arc<Zoom>>) -> Applied {
        let Some(&ty) = msg.first() else {
            return Applied::Malformed;
        };
        if ty != 1 {
            return Applied::Ignored(ty);
        }
        if msg.len() < ROW_HEADER {
            return Applied::Malformed;
        }
        let flags = msg[1];
        let px = u16::from_le_bytes([msg[2], msg[3]]) as usize;
        let seq = u32::from_le_bytes(msg[4..8].try_into().unwrap());
        let base_seq = u32::from_le_bytes(msg[8..12].try_into().unwrap());
        let f0 = f64::from_le_bytes(msg[12..20].try_into().unwrap());
        let f1 = f64::from_le_bytes(msg[20..28].try_into().unwrap());
        let body = &msg[ROW_HEADER..];
        let full = flags & 1 != 0;
        if full {
            if body.len() < px {
                return Applied::Malformed;
            }
            self.held = Some((body[..px].to_vec(), f0, f1));
        } else {
            let Some((held, hf0, hf1)) = self.held.as_mut() else {
                return Applied::DeltaDropped;
            };
            if *hf0 != f0 || *hf1 != f1 || held.len() != px {
                return Applied::DeltaDropped;
            }
            let mb = px.div_ceil(8);
            if body.len() < mb {
                return Applied::Malformed;
            }
            let (mask, vals) = body.split_at(mb);
            let n = mask.iter().map(|b| b.count_ones() as usize).sum::<usize>();
            if vals.len() < n {
                return Applied::Malformed;
            }
            let mut vi = 0;
            for (x, h) in held.iter_mut().enumerate() {
                if mask[x >> 3] & (1 << (x & 7)) != 0 {
                    *h = vals[vi];
                    vi += 1;
                }
            }
        }
        let (codes, f0, f1) = self.held.as_ref().unwrap();
        Applied::Row(Row {
            seq,
            base_seq,
            full,
            provider_changed: flags & 2 != 0,
            band_fill: flags & 4 != 0,
            f0: *f0,
            f1: *f1,
            codes: codes.clone(),
            zoom,
        })
    }
}

/// How to connect.
#[derive(Clone, Debug)]
pub struct KwebOptions {
    /// For the connection, the WebSocket handshake and kweb's first status each.
    pub timeout: Duration,
    /// Nothing at all from kweb for this long (it sends a status each second): the connection is taken as gone.
    pub data_timeout: Duration,
    /// Events the channel holds before rows are dropped (counted in [`KwebStats::rows_dropped`]; the rows held stay
    /// exact: deltas are applied on the connection's thread).
    pub capacity: usize,
    /// Rows from the start. Off: joins as `/ws?nowf&noaudio` (the page with both boxes off), no rows until
    /// [`KwebWaterfall::set_waterfall`]`(true)`.
    pub waterfall: bool,
}

impl Default for KwebOptions {
    fn default() -> Self {
        KwebOptions {
            timeout: Duration::from_secs(5),
            data_timeout: Duration::from_secs(5),
            capacity: 256,
            waterfall: true,
        }
    }
}

/// What the connection's thread reports.
#[derive(Clone, Debug, PartialEq)]
pub enum KwebEvent {
    Row(Row),
    /// What feeds the view changed (or the view did).
    Zoom(Zoom),
    Status(Box<Status>),
    /// kweb's words to the listener ("no spare receiver for detail just now", CPU notes, ...).
    Note(String),
    /// The connection is gone; nothing follows.
    Closed(Error),
}

/// Counters for the session.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KwebStats {
    pub rows: u64,
    pub full_rows: u64,
    pub deltas: u64,
    /// Deltas for a view other than the row held (dropped, as the page does).
    pub deltas_dropped: u64,
    pub malformed: u64,
    /// Binary messages that were not main-view rows.
    pub ignored: u64,
    /// Rows the channel had no room for.
    pub rows_dropped: u64,
    pub bytes: u64,
    pub texts: u64,
}

/// A waterfall-only listener on kweb (the connection is [`crate::KwebAudio`]'s, joined with `noaudio`).
pub struct KwebWaterfall {
    core: Core<KwebEvent>,
}

/// The common events as a waterfall viewer's (no audio is asked for, so none comes).
fn waterfall_event(e: KwebAudioEvent) -> Option<KwebEvent> {
    Some(match e {
        KwebAudioEvent::Row(r) => KwebEvent::Row(r),
        KwebAudioEvent::Zoom(z) => KwebEvent::Zoom(z),
        KwebAudioEvent::Status(s) => KwebEvent::Status(Box::new(s.base)),
        KwebAudioEvent::Note(n) => KwebEvent::Note(n.text),
        KwebAudioEvent::Closed(e) => KwebEvent::Closed(e),
        KwebAudioEvent::Audio(_) | KwebAudioEvent::Meter(_) => return None,
    })
}

impl KwebWaterfall {
    /// Join kweb at host:web_port as a waterfall-only listener and wait for its first status (which names the band
    /// and the narrowest span). No rows come until a view is set ([`KwebWaterfall::set_view`]).
    ///
    /// kweb puts every listener, this one too, on its default source (as it does the page with its audio off): if
    /// that window is idle, joining starts it (one DDC, as any visitor's page would), and it lingers 30 s after the
    /// last listener leaves. No VFO is made (`noaudio`), and nothing here ever moves a window or changes a setting.
    pub fn connect(host: &str, web_port: u16, opts: KwebOptions) -> Result<KwebWaterfall, Error> {
        let co = CoreOptions {
            timeout: opts.timeout,
            data_timeout: opts.data_timeout,
            capacity: opts.capacity,
            waterfall: opts.waterfall,
            audio: false,
        };
        Ok(KwebWaterfall { core: Core::connect(host, web_port, co, waterfall_event)? })
    }

    /// The events: rows, zoom, status, notes, and `Closed` if the connection goes (not after a close from here).
    pub fn events(&self) -> Receiver<KwebEvent> {
        self.core.events()
    }

    /// kweb's latest status.
    pub fn status(&self) -> Option<Status> {
        self.core.state().status.as_ref().map(|s| s.base.clone())
    }

    /// What kweb last said feeds the view.
    pub fn zoom(&self) -> Option<Zoom> {
        self.core.state().zoom.as_deref().cloned()
    }

    /// The view last sent.
    pub fn view(&self) -> Option<View> {
        self.core.state().view
    }

    /// The main view: centre and span in Hz, width in pixels (kweb reduces every row to them: the max of the bins
    /// under each pixel, interpolated between bins when zoomed in past them). Clamped as the page clamps it (at least
    /// the status's narrowest span, inside 0..top) and returned as sent; the same view again sends nothing (as the
    /// page). Rows for it follow, the first in full; [`KwebEvent::Zoom`] says what feeds it.
    pub fn set_view(&self, center_hz: f64, span_hz: f64, width_px: u32) -> Result<View, Error> {
        self.core.set_view(center_hz, span_hz, width_px)
    }

    /// The main view by its edges [f0, f1] Hz (clamped as [`KwebWaterfall::set_view`]).
    pub fn set_edges(&self, f0: f64, f1: f64, width_px: u32) -> Result<View, Error> {
        self.core.set_edges(f0, f1, width_px)
    }

    /// Shown or hidden, as the page's tab (hidden: kweb sends no rows and drops this view's snapshot view; shown
    /// again, a full row comes first).
    pub fn set_visible(&self, on: bool) -> Result<(), Error> {
        self.core.send(vis_json(on))
    }

    /// The waterfall on or off, as the page's box (off: no rows of any kind, nothing held for the view by kweb).
    pub fn set_waterfall(&self, on: bool) -> Result<(), Error> {
        self.core.send(wf_json(on))
    }

    pub fn stats(&self) -> KwebStats {
        self.core.state().stats.clone()
    }

    /// Whether the connection is gone, and why.
    pub fn closed(&self) -> Option<Error> {
        self.core.closed()
    }

    /// Leave kweb (a WebSocket close; kweb drops this listener and its snapshot view).
    pub fn close(mut self) {
        self.core.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_in_dbfs_as_the_page() {
        for c in 0..=255u8 {
            // the page: codes[x] / 2 - 140 (doubles); every value is exact in f32 too
            assert_eq!(code_dbfs(c) as f64, c as f64 / 2.0 - 140.0);
        }
        assert_eq!(code_level(0), None);
        assert_eq!(code_level(1), Some(-139.5));
        assert_eq!(code_level(60), Some(-110.0));
        assert_eq!(code_level(255), Some(-12.5));
    }

    #[test]
    fn numbers_as_json_stringify() {
        assert_eq!(js_number(7_000_000.0), "7000000");
        assert_eq!(js_number(-0.0), "0");
        assert_eq!(js_number(7_072_913.331), "7072913.331");
        assert_eq!(js_number(0.15000000000000002), "0.15000000000000002");
        assert_eq!(js_number(33_333_300.0), "33333300");
    }

    #[test]
    fn messages_as_the_page_sends_them() {
        let v = View { f0: 7.0e6, f1: 7.2e6, px: 1024 };
        assert_eq!(
            view_json(&v),
            r#"{"t":"view","wide":{"f0":7000000,"f1":7200000,"px":1024},"narrow":{"f0":0,"f1":0,"px":0}}"#
        );
        assert_eq!(vis_json(true), r#"{"t":"vis","on":true}"#);
        assert_eq!(wf_json(false), r#"{"t":"wf","on":false}"#);
        // kweb's json_obj finds "wide":{ with no space; json_num reads each number with strtod
        assert!(view_json(&v).contains("\"wide\":{"));
    }

    fn row_msg(flags: u8, px: u16, seq: u32, f0: f64, f1: f64, body: &[u8]) -> Vec<u8> {
        let mut m = vec![1, flags];
        m.extend(px.to_le_bytes());
        m.extend(seq.to_le_bytes());
        m.extend(seq.wrapping_sub(1).to_le_bytes());
        m.extend(f0.to_le_bytes());
        m.extend(f1.to_le_bytes());
        m.extend(body);
        m
    }

    #[test]
    fn deltas_apply_only_to_their_view() {
        let mut d = RowDecoder::new();
        // a delta with nothing held: dropped
        assert_eq!(d.apply(&row_msg(0, 3, 0, 0.0, 3.0, &[0b001, 9]), None), Applied::DeltaDropped);
        let Applied::Row(r) = d.apply(&row_msg(1 | 2, 3, 1, 0.0, 3.0, &[10, 20, 30]), None) else { panic!() };
        assert!(r.full && r.provider_changed && !r.band_fill);
        assert_eq!(r.codes, [10, 20, 30]);
        assert_eq!((r.seq, r.base_seq), (1, 0));
        // pixels 0 and 2 change
        let Applied::Row(r) = d.apply(&row_msg(4, 3, 2, 0.0, 3.0, &[0b101, 11, 33]), None) else { panic!() };
        assert!(!r.full && r.band_fill && !r.provider_changed);
        assert_eq!(r.codes, [11, 20, 33]);
        // another view's delta: dropped, the row held kept
        assert_eq!(d.apply(&row_msg(0, 3, 3, 0.0, 4.0, &[0b111, 1, 2, 3]), None), Applied::DeltaDropped);
        assert_eq!(d.apply(&row_msg(0, 4, 3, 0.0, 3.0, &[0b111, 1, 2, 3]), None), Applied::DeltaDropped);
        assert_eq!(d.held().unwrap().0, [11, 20, 33]);
        // short messages
        assert_eq!(d.apply(&row_msg(0, 3, 4, 0.0, 3.0, &[0b111, 1]), None), Applied::Malformed);
        assert_eq!(d.apply(&row_msg(1, 3, 4, 0.0, 3.0, &[1, 2]), None), Applied::Malformed);
        assert_eq!(d.apply(&[1, 1, 3], None), Applied::Malformed);
        assert_eq!(d.apply(&[], None), Applied::Malformed);
        assert_eq!(d.held().unwrap().0, [11, 20, 33]);
        // a narrow row and audio: not this view's
        assert_eq!(d.apply(&[2, 1, 0, 0], None), Applied::Ignored(2));
        assert_eq!(d.apply(&[0x10, 0, 1, 0], None), Applied::Ignored(0x10));
        d.reset();
        assert!(d.held().is_none());
    }

    #[test]
    fn row_geometry() {
        let r = Row {
            seq: 0,
            base_seq: u32::MAX,
            full: true,
            provider_changed: false,
            band_fill: false,
            f0: 14.049e6,
            f1: 14.099e6,
            codes: vec![0, 60, 61],
            zoom: None,
        };
        assert!((r.hz_per_px() - 50e3 / 3.0).abs() < 1e-6);
        assert!((r.freq(0) - (14.049e6 + 50e3 / 6.0)).abs() < 1e-6);
        assert_eq!(r.level(0), None);
        assert_eq!(r.level(1), Some(-110.0));
        assert_eq!(r.level(3), None);
        let l = r.levels();
        assert!(l[0].is_nan() && l[2] == -109.5);
        assert_eq!(r.view(), View { f0: 14.049e6, f1: 14.099e6, px: 3 });
    }

    #[test]
    fn kweb_texts() {
        // as kweb's snprintf formats write them (main.cpp: status_all, zoom_json, send_note, ws_ready)
        let s = r#"{"t":"status","top":33333300.0,"you":{"id":7,"owner":true},"users":2,"vfo_max":20,"vfo_per_user":4,"ddc":{"state":"active","fc":7100000.0,"fs":260416.4,"R":128,"want_fc":7100000.0,"want_R":128,"want_fs":260416.4,"host":true,"mine":true,"own":false},"src":-1,"view":{"fc":7100000.0,"fs":260416.4,"state":"active"},"sources":[],"msg":"","presets":[64],"vfos":[],"along":null,"onair_ok":true,"gps":{"valid":false},"cpu":{"idle":52,"reserve":15,"free":30.5,"busy":false,"guard":true},"adc":null,"zoom_cfg":{"on":true,"min_span":2000},"zoom":{"tier":"snapshot","src":-99,"detail_hz":24.4,"fine":[14049000.0,14099000.0],"live":true,"name":"spare receiver"}}"#;
        let Some(ServerText::Status(st)) = parse_text(s) else { panic!() };
        assert_eq!(st.top_hz, 33_333_300.0);
        assert!(st.zoom_on && st.owner);
        assert_eq!((st.min_span_hz, st.users, st.src), (2000.0, 2, -1));
        assert_eq!(st.ddc_state, "active");
        assert_eq!(st.cpu_free, Some(30.5));
        let z = st.zoom.unwrap();
        assert_eq!(z.tier, Tier::Snapshot);
        assert_eq!(z.fine, Some((14_049_000.0, 14_099_000.0)));
        assert_eq!(z.live, Some(true));
        // zoom_waterfall off: the page's 50 kHz; on without a min_span: 2 kHz
        let Some(ServerText::Status(st)) =
            parse_text(r#"{"t":"status","top":62500000.0,"zoom_cfg":{"on":false,"min_span":50000}}"#)
        else {
            panic!()
        };
        assert_eq!((st.top_hz, st.zoom_on, st.min_span_hz), (62_500_000.0, false, 50e3));
        let Some(ServerText::Status(st)) = parse_text(r#"{"t":"status","zoom_cfg":{"on":true,"min_span":0}}"#) else {
            panic!()
        };
        assert_eq!((st.top_hz, st.min_span_hz), (DEFAULT_TOP_HZ, 2e3));
        let Some(ServerText::Zoom(z)) = parse_text(
            r#"{"t":"zoom","tier":"full","src":-99,"detail_hz":4069.0,"fine":null,"why":"no spare receiver for detail just now"}"#,
        ) else {
            panic!()
        };
        assert_eq!(
            (z.tier, z.fine, z.why.as_deref()),
            (Tier::Full, None, Some("no spare receiver for detail just now"))
        );
        let Some(ServerText::Zoom(z)) = parse_text(
            r#"{"t":"zoom","tier":"capture","src":-2,"detail_hz":15.9,"fine":[7000000.0,7200000.0],"name":"40m"}"#,
        ) else {
            panic!()
        };
        assert_eq!((z.tier, z.src, z.name.as_deref()), (Tier::Capture, -2, Some("40m")));
        assert_eq!(
            parse_text(r#"{"t":"note","msg":"pick a source to listen to"}"#),
            Some(ServerText::Note("pick a source to listen to".into()))
        );
        assert_eq!(parse_text(r#"{"t":"full","max":10}"#), Some(ServerText::Full(10)));
        assert_eq!(parse_text(r#"{"t":"m","v":[]}"#), Some(ServerText::Other("m".into())));
        assert_eq!(parse_text("not json"), None);
        assert_eq!(parse_text(r#"{"x":1}"#), None);
    }
}
