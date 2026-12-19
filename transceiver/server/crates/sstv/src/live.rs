//! The live receiver (the analog part of SSTV Next's live.c), single-threaded: audio goes in a chunk at a time and
//! the engine runs between chunks as the original's thread did. The demodulated stream is kept in one growing buffer
//! with its prefix sums, so the offline functions (header search, sync tracking, the robust slant fit, drawing) work
//! on live audio. A picture coming in is decoded again twice a second; every pass fits the line period over all the
//! sync pulses so far, so the slant correction improves as it grows and the finished picture is fully corrected.
//!
//! What the original does besides (its digital mode, saving files, combining repeats) is the caller's: kept pictures
//! and the callsigns heard come out as events. Its wall clock is the audio's own here (samples / fs), so the same
//! audio in the same chunks always gives the same events.

use crate::demod::FmDemod;
use crate::fskid;
use crate::image::Image;
use crate::modes::{self, Mode, NARROW_VIS};
use crate::rx::{self, FBuf, Resolved, RxInfo, Vis};
use crate::tones::{NB, ToneSpec};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Idle,
    Rx,
}

/// What the receiver is doing (the original's live_status, its analog part).
#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    pub state: State,
    /// The picture coming in (or the last).
    pub mode: Option<&'static Mode>,
    /// Its VIS (narrow: `NARROW_VIS` | the mode byte); -1 found from the sync pulses, -2 a damaged VIS's mode from the
    /// syncs, -3 a misread VIS corrected by them.
    pub vis: i32,
    /// The mistuning measured, Hz.
    pub offset: f64,
    /// Transmitted lines received, of so many.
    pub lines: usize,
    pub lines_total: usize,
    /// Sync pulses in the slant fit.
    pub syncs: usize,
    pub clock_ppm: f64,
    /// S/N in 2.5 kHz, dB (NaN: not known).
    pub snr: f64,
}

impl Status {
    fn new() -> Status {
        Status {
            state: State::Idle,
            mode: None,
            vis: 0,
            offset: 0.0,
            lines: 0,
            lines_total: 0,
            syncs: 0,
            clock_ppm: 0.0,
            snr: f64::NAN,
        }
    }
}

/// A picture to keep: one complete, or a partial one with a fifth of its lines or more.
#[derive(Clone, Debug)]
pub struct Picture {
    /// Counts pictures kept.
    pub seq: u32,
    pub mode: &'static Mode,
    pub image: Image,
    pub partial: bool,
    pub status: Status,
    /// Each line's sync S/N (dB + 20; 0 not known).
    pub lq: Vec<u8>,
    /// Where it started, in samples since the stream began.
    pub start: i64,
    /// The reception data the original stores with a picture, its utc left out: mode, VIS, lines, syncs, offset,
    /// the sender's clock, S/N, each line's quality (and the callsign of an FSK ID after it).
    pub meta: String,
}

#[derive(Clone, Debug)]
pub enum Event {
    /// The status line's text.
    Message(String),
    Picture(Picture),
    /// An FSK ID; `picture`: the picture kept just before it (within 20 s), its callsign now in its meta.
    Call {
        call: String,
        picture: Option<u32>,
    },
}

/// A picture cut by a fade waits here until its expected end: when the same mode comes back in step with it, it goes
/// on instead of a new one starting.
struct Rs {
    m: &'static Mode,
    t0: f64,
    off: f64,
    start: f64,
    bb: f64,
    end: f64,
    got: usize,
    started: i64,
    img: Image,
    meta: String,
    st: Status,
    lq: Vec<u8>,
}

/// The picture kept last: an FSK ID after it is its sender's callsign.
struct Last {
    seq: u32,
    saved: i64,
    has_call: bool,
}

/// A header is acted on once this much audio has followed it (s). The original acted on it as soon as it was whole:
/// the header search then slides the header's pattern up to 25 ms later for the picture's exact start, but only over
/// the audio there is, so a header just arrived could put the start up to 15 ms early, outside the window the
/// decoder looks for each line's sync in (some ±7 ms in Martin): no syncs were found, and the picture was dropped as
/// lost. The offline decoder, with all the audio, never had this.
pub const VIS_WAIT_S: f64 = 0.05;

pub struct Live {
    fs: f64,
    dm: FmDemod,
    /// The narrow modes' discriminator; its output runs `ndel` samples later than `f`.
    dmn: FmDemod,
    ndel: usize,
    ts: ToneSpec,
    f: Vec<f32>,
    p: Vec<f64>,
    y: Vec<f32>,
    nf: Vec<f32>,
    np: Vec<f64>,
    ny: Vec<f32>,
    /// Tone rows, row i the absolute row tbase + i.
    t: Vec<f32>,
    tn: i64,
    tbase: i64,
    /// The absolute index of f[0].
    abs0: i64,
    search_from: i64,
    /// Syncs before this belong to an old picture.
    sync_from: i64,
    last_auto: i64,
    /// A damaged VIS found, waiting for sync pulses to tell its mode.
    pending: bool,
    /// A picture started from a VIS: its mode confirmed by the syncs.
    vchk: bool,
    vis: Vis,
    last_work: i64,
    muted_now: bool,
    fid: fskid::Rx,
    t0: f64,
    off: f64,
    started: i64,
    rs: Option<Rs>,
    last: Option<Last>,
    seq: u32,
    own_ppm: f64,
    /// Audio wanted after a header before it's acted on, samples (see `set_vis_wait`).
    vis_wait: i64,
    force: Option<&'static Mode>,
    nr: bool,
    mute: bool,
    reset_req: bool,
    stop_req: bool,
    st: Status,
    msg: String,
    img: Option<Image>,
    generation: u32,
    events: Vec<Event>,
}

impl Live {
    pub fn new(fs: f64) -> Live {
        let dm = FmDemod::new(fs);
        let dmn = FmDemod::narrow(fs);
        let ndel = dmn.delay().saturating_sub(dm.delay()); // (the narrow filter is the longer one)
        let ts = ToneSpec::new(fs, dm.delay());
        Live {
            fs,
            dm,
            dmn,
            ndel,
            ts,
            f: Vec::new(),
            p: vec![0.0],
            y: Vec::new(),
            nf: Vec::new(),
            np: vec![0.0],
            ny: Vec::new(),
            t: Vec::new(),
            tn: 0,
            tbase: 0,
            abs0: 0,
            search_from: 0,
            sync_from: 0,
            last_auto: 0,
            pending: false,
            vchk: false,
            vis: Vis::default(),
            last_work: 0,
            muted_now: false,
            fid: fskid::Rx::new(fs),
            t0: 0.0,
            off: 0.0,
            started: 0,
            rs: None,
            last: None,
            seq: 0,
            own_ppm: f64::NAN,
            vis_wait: (VIS_WAIT_S * fs) as i64,
            force: None,
            nr: true,
            mute: false,
            reset_req: false,
            stop_req: false,
            st: Status::new(),
            msg: "Waiting for an SSTV signal".into(),
            img: None,
            generation: 0,
            events: Vec::new(),
        }
    }

    pub fn fs(&self) -> f64 {
        self.fs
    }

    fn n(&self) -> i64 {
        self.f.len() as i64
    }

    /// The audio clock (s): the original's wall clock.
    fn now(&self) -> i64 {
        ((self.abs0 + self.n()) as f64 / self.fs).floor() as i64
    }

    // ----------------------------------------------------------------------------------------------- buffer ---

    fn buf_append(&mut self, y: f32, yn: f32) {
        let n = self.f.len();
        self.f.push(y);
        let (re, im) = self.dm.baseband();
        self.y.push(re);
        self.y.push(im);
        self.p.push(self.p[n] + y as f64);
        self.nf.push(yn);
        let (re, im) = self.dmn.baseband();
        self.ny.push(re);
        self.ny.push(im);
        self.np.push(self.np[n] + yn as f64);
    }

    /// The first k samples dropped (the prefix sums start at 0 again).
    fn buf_trim(&mut self, k: i64) {
        if k <= 0 {
            return;
        }
        let k = k.min(self.n()) as usize;
        let p0 = self.p[k];
        self.f.drain(..k);
        self.y.drain(..2 * k);
        self.p.drain(..k);
        for v in self.p.iter_mut() {
            *v -= p0;
        }
        let p0 = self.np[k];
        self.nf.drain(..k);
        self.ny.drain(..2 * k);
        self.np.drain(..k);
        for v in self.np.iter_mut() {
            *v -= p0;
        }
        let k = k as i64;
        self.abs0 += k;
        {
            // (tone rows older than the buffer, a few ms kept)
            let keep = (self.abs0 as f64 * 1000.0 / self.fs).floor() as i64 - 30;
            let mut d = keep - self.tbase;
            if d > self.tn {
                d = self.tn;
            }
            if d > 0 {
                self.t.drain(..d as usize * NB);
                self.tn -= d;
                self.tbase += d;
            }
        }
        self.search_from = (self.search_from - k).max(0);
        self.sync_from = (self.sync_from - k).max(0);
        self.last_auto = (self.last_auto - k).max(0);
        self.last_work = (self.last_work - k).max(0);
        self.t0 -= k as f64;
        if let Some(rs) = &mut self.rs {
            rs.t0 -= k as f64;
            rs.start -= k as f64;
            rs.end -= k as f64;
        }
    }

    fn tone_row(&mut self, x: f32) {
        let mut row = [0f32; NB];
        let Some(j) = self.ts.process(x, &mut row) else { return };
        if self.tn == 0 {
            self.tbase = j;
        }
        let i = j - self.tbase;
        if i < 0 {
            return;
        }
        // (rows skipped: zeros)
        self.t.resize(i as usize * NB, 0.0);
        self.t.extend_from_slice(&row);
        self.tn = i + 1;
    }

    /// The buffers as the receiver's functions take them: `nb` the narrow discriminator's, moved back by its longer
    /// delay so its sample i is at the same time as sample i of the wide one.
    fn with_fbuf<R>(&self, f: impl FnOnce(&FBuf) -> R) -> R {
        let tstep = self.fs / 1000.0;
        let k = self.ndel;
        let nb = (self.f.len() > k).then(|| FBuf {
            f: &self.nf[k..],
            fs: self.fs,
            fc: self.dmn.center(),
            nb: None,
            p: &self.np[k..],
            t: &[],
            tn: 0,
            y: &self.ny[2 * k..],
            t0f: 0.0,
            tstep,
        });
        let b = FBuf {
            f: &self.f,
            fs: self.fs,
            fc: self.dm.center(),
            nb: nb.as_ref(),
            p: &self.p,
            t: &self.t[..self.tn as usize * NB],
            tn: self.tn,
            y: &self.y,
            t0f: self.tbase as f64 * tstep - self.abs0 as f64,
            tstep,
        };
        f(&b)
    }

    // ---------------------------------------------------------------------------------------------- publish ---

    fn set_msg(&mut self, m: String) {
        self.msg = m.clone();
        self.events.push(Event::Message(m));
    }

    fn publish(&mut self, img: Option<Image>, st: Status) {
        if let Some(img) = img {
            self.img = Some(img);
            self.generation = self.generation.wrapping_add(1);
        }
        self.st = st;
    }

    /// The reception data kept with a picture (the original's, its utc left out).
    fn make_meta(&self, st: &Status, info: Option<&RxInfo>) -> String {
        let own = self.own_ppm;
        let mode = st.mode.map_or("", |m| m.id);
        let mut out = format!(
            "mode={};vis={};lines={}/{};sync={};offset={:.0};ppm={:.0}",
            mode,
            st.vis,
            st.lines,
            st.lines_total,
            st.syncs,
            st.offset,
            if own.is_nan() { st.clock_ppm } else { st.clock_ppm - own }
        );
        if !own.is_nan() {
            out += &format!(";rxppm={own:.0}");
        }
        if !st.snr.is_nan() {
            out += &format!(";snr={:.1}", st.snr);
        }
        if let Some(i) = info
            && !i.lq.is_empty()
        {
            out += ";q=";
            out += &q_encode(&i.lq);
        }
        out
    }

    fn save_image(
        &mut self,
        img: Image,
        m: &'static Mode,
        partial: bool,
        meta: String,
        st: Status,
        lq: Vec<u8>,
        started: i64,
    ) {
        self.seq += 1;
        self.last = Some(Last { seq: self.seq, saved: self.now(), has_call: false });
        self.events.push(Event::Picture(Picture {
            seq: self.seq,
            mode: m,
            image: img,
            partial,
            status: st,
            lq,
            start: started,
            meta,
        }));
    }

    // ----------------------------------------------------------------------------------------------- engine ---

    fn start_rx(&mut self, m: &'static Mode, t0: f64, off: f64, vis: i32) {
        self.t0 = t0;
        self.off = off;
        self.search_from = t0 as i64;
        self.vchk = false;
        self.started = self.abs0 + self.n();
        self.last_work = 0;
        let mut st = Status::new();
        st.state = State::Rx;
        st.mode = Some(m);
        st.vis = vis;
        st.offset = if off.is_nan() { 0.0 } else { off };
        st.lines_total = m.nlines();
        self.publish(Some(Image::new(m.width, m.height)), st);
        let msg = if vis >= NARROW_VIS {
            format!("Narrow header: {}, tuning offset {:+.0} Hz", m.name, off)
        } else if vis >= 0 {
            format!("VIS {}: {}, tuning offset {:+.0} Hz", vis, m.name, off)
        } else if vis == -2 {
            format!("VIS damaged by QRM - {} from its sync pulses", m.name)
        } else if vis == -3 {
            format!("VIS misread (QRM) - the sync pulses say {}", m.name)
        } else {
            format!("No VIS - {} recognised from its sync pulses", m.name)
        };
        self.set_msg(msg);
    }

    /// The picture coming in finished: decoded a last time, kept, back to idle. `reason`: 0 complete, 1 the signal
    /// lost, 2 stopped.
    fn finish_rx(&mut self, reason: i32) {
        let mut st = self.st.clone();
        let m = st.mode.expect("a picture coming in");
        let flags = if self.nr { rx::NR } else { 0 };
        let (t0, off) = (self.t0, self.off);
        let (mut img, info) = self.with_fbuf(|b| rx::decode(b, m, t0, off, flags));
        let bb = info.line_ms * self.fs / 1000.0;
        let start = info.end - m.nlines() as f64 * bb;
        let got = if reason == 1 { info.last_sync + 1 } else { ((self.n() as f64 - start) / bb) as i64 };
        let got = got.clamp(0, m.nlines() as i64) as usize;
        st.state = State::Idle;
        st.lines = got;
        st.syncs = info.syncs;
        st.clock_ppm = info.clock_ppm;
        st.offset = info.offset;
        st.snr = info.snr;
        let partial = got < m.nlines();
        if partial && reason == 1 {
            // (after the last sync pulse there was only noise)
            let r0 = got * m.rows;
            if r0 < img.h {
                let w = img.w;
                img.px[r0 * w * 3..].fill(0);
            }
        }
        let keep = img.clone();
        self.publish(Some(img), st.clone());
        let meta = self.make_meta(&st, Some(&info));
        if reason == 1 && partial && got >= 3 {
            // (it may come back: kept until its expected end)
            self.rs_drop(true);
            self.rs = Some(Rs {
                m,
                t0: self.t0,
                off: self.off,
                start,
                bb,
                end: start + m.nlines() as f64 * bb,
                got,
                started: self.started,
                img: keep,
                meta,
                st,
                lq: info.lq.clone(),
            });
            self.set_msg(format!("Signal lost at line {got} - waiting for it to come back"));
        } else if got >= m.nlines() / 5 {
            let started = self.started;
            self.save_image(keep, m, partial, meta, st, info.lq.clone(), started);
        } else {
            self.set_msg(
                if reason == 2 {
                    "Stopped - too little received, not saved"
                } else {
                    "Signal lost - too little received, not saved"
                }
                .into(),
            );
        }
        // (the next picture looked for right after what was used)
        let next = if reason == 0 { info.end as i64 } else { (start + got as f64 * bb) as i64 };
        let next = next.min(self.n()).max(0);
        self.search_from = next;
        self.sync_from = next;
    }

    /// The cut picture didn't come back (or something else started): what arrived kept.
    fn rs_drop(&mut self, save: bool) {
        let Some(rs) = self.rs.take() else { return };
        if save && rs.got >= rs.m.nlines() / 5 {
            self.save_image(rs.img, rs.m, true, rs.meta, rs.st, rs.lq, rs.started);
        }
    }

    /// A picture recognised from its sync pulses: is it the cut one coming back in step?
    fn rs_resume(&mut self, m: &'static Mode, t0: f64) -> bool {
        let Some(rs) = &self.rs else { return false };
        if !std::ptr::eq(rs.m, m) {
            return false;
        }
        let k = (t0 - rs.start) / rs.bb;
        let ki = k.round() as i64;
        if ki < 1 || ki >= m.nlines() as i64 || (k - ki as f64).abs() * rs.bb > 0.006 * self.fs {
            return false;
        }
        let rs = self.rs.take().expect("checked");
        self.t0 = rs.t0;
        self.off = rs.off;
        self.search_from = t0 as i64;
        self.vchk = false;
        self.started = rs.started;
        self.last_work = 0;
        let mut st = rs.st;
        st.state = State::Rx;
        self.publish(Some(rs.img), st);
        self.set_msg(format!("Signal back - {} continues at line {}", m.name, ki));
        true
    }

    fn work_idle(&mut self) {
        if self.rs.as_ref().is_some_and(|rs| self.n() as f64 > rs.end + 2.0 * rs.bb) {
            self.rs_drop(true); // (the cut picture didn't come back)
        }
        let from = self.search_from;
        if let Some(v) = self.with_fbuf(|b| rx::vis_find(b, from)) {
            if (self.n() as f64) < v.img_start + self.vis_wait as f64 {
                return; // (looked at again with the audio after it)
            }
            if v.complete {
                // (a VIS always wins over the mode asked for)
                self.pending = false;
                self.rs_drop(true);
                let m = modes::by_vis(v.code).expect("a complete VIS's mode");
                self.start_rx(m, v.img_start, v.offset, v.code);
                self.vis = v;
                self.vchk = true; // (two flipped bits pass the parity)
                return;
            }
            // (a header damaged by QRM: the picture's start is known, its mode comes from the syncs)
            match self.with_fbuf(|b| rx::vis_resolve(b, &v, false)) {
                Resolved::Mode(m) => {
                    self.pending = false;
                    self.rs_drop(true);
                    self.start_rx(m, v.img_start, v.offset, -2);
                }
                Resolved::Wait => {
                    if !self.pending {
                        self.set_msg("VIS damaged by QRM - checking the sync pulses...".into());
                    }
                    self.pending = true; // (looked at again with more audio)
                }
                Resolved::None => {
                    self.pending = false;
                    self.set_msg("VIS damaged by QRM - mode not recognised".into());
                    self.search_from = v.img_start as i64;
                }
            }
            return;
        }
        self.pending = false;
        // (start bits up to n - 300 ms have been looked at; the next pass begins there (the search starts 312 ms after
        // `from`): nothing is looked at twice)
        let keep = self.n() - (0.650 * self.fs) as i64; // (the tone rows lag some 12 ms)
        if keep > self.search_from {
            self.search_from = keep;
        }
        if let Some(force) = self.force {
            // (received without a VIS: periodic syncs)
            let ln = force.line_ms() * self.fs / 1000.0;
            let mut from = self.n() - (4.0 * ln) as i64;
            if from < self.sync_from {
                from = self.sync_from;
            }
            if from < 0 {
                from = 0;
            }
            if (self.n() - from) as f64 > 3.0 * ln
                && let Some(t0) = self.with_fbuf(|b| rx::sync_find(b, force, from, 0.0))
            {
                if !self.rs_resume(force, t0) {
                    self.rs_drop(true);
                    self.start_rx(force, t0, f64::NAN, -1);
                }
                return;
            }
        } else if self.n() - self.last_auto >= (0.5 * self.fs) as i64 {
            // (no VIS (missed, faded, or tuned in late): the mode recognised from its sync pulses)
            self.last_auto = self.n();
            let mut from = self.n() - (15.0 * self.fs) as i64;
            if from < self.sync_from {
                from = self.sync_from;
            }
            if from < 0 {
                from = 0;
            }
            if let Some((m, t0)) = self.with_fbuf(|b| rx::auto_find(b, from, 0.0)) {
                if !self.rs_resume(m, t0) {
                    self.rs_drop(true);
                    self.start_rx(m, t0, f64::NAN, -1);
                }
                return;
            }
        }
        // (the buffer kept short while nothing comes (the automatic search looks back 15 s))
        if self.n() > (60.0 * self.fs) as i64 {
            let mut k = self.n() - (20.0 * self.fs) as i64;
            if let Some(rs) = &self.rs
                && k > rs.t0 as i64 - self.fs as i64
            {
                k = rs.t0 as i64 - self.fs as i64; // (the cut picture stays)
            }
            self.buf_trim(k);
        }
    }

    fn work_rx(&mut self) {
        let mut st = self.st.clone();
        let m = st.mode.expect("a picture coming in");
        let flags = if self.nr { rx::NR } else { 0 };
        let (t0, off) = (self.t0, self.off);
        let (img, info) = self.with_fbuf(|b| rx::decode(b, m, t0, off, flags));
        let h = m.nlines() as i64;
        let bb = info.line_ms * self.fs / 1000.0;
        let start = info.end - h as f64 * bb;
        let got = (((self.n() as f64 - start) / bb) as i64).clamp(0, h);
        st.lines = got as usize;
        st.syncs = info.syncs;
        st.clock_ppm = info.clock_ppm;
        st.offset = info.offset;
        st.snr = info.snr;
        self.publish(Some(img), st);

        if self.vchk {
            // (a few seconds in: do the sync pulses agree with the VIS?)
            let v = self.vis;
            let r = self.with_fbuf(|b| rx::vis_resolve(b, &v, false));
            if r != Resolved::Wait {
                self.vchk = false;
            }
            if let Resolved::Mode(m2) = r
                && !std::ptr::eq(m2, m)
            {
                self.start_rx(m2, v.img_start, v.offset, -3);
                return;
            }
        }
        if self.n() >= (info.end + 0.05 * self.fs) as i64 {
            self.finish_rx(0);
            return;
        }
        // (a new VIS after the last good line: another station started; this picture closed, the new one taken)
        let mut vfrom = (start + (info.last_sync + 1) as f64 * bb) as i64;
        if vfrom < self.search_from {
            vfrom = self.search_from;
        }
        if let Some(v) = self.with_fbuf(|b| rx::vis_find(b, vfrom))
            && v.complete
            && self.n() as f64 >= v.img_start + self.vis_wait as f64
        {
            self.finish_rx(1);
            let m = modes::by_vis(v.code).expect("a complete VIS's mode");
            self.start_rx(m, v.img_start, v.offset, v.code);
            return;
        }
        self.search_from = self.n() - (0.615 * self.fs) as i64;
        // (no sync for some 8 s (and 10 lines at least): the station stopped or faded out)
        let lost = ((8.0 / (info.line_ms / 1000.0)) as i64).max(10);
        if got > 12 && got - info.last_sync > lost {
            self.finish_rx(1);
        }
    }

    fn heard(&mut self, call: String) {
        self.set_msg(format!("FSK ID: {call}"));
        // (the FSK ID right after a picture is its sender's)
        let now = self.now();
        let mut picture = None;
        if let Some(l) = &mut self.last
            && now - l.saved <= 20
            && !l.has_call
        {
            l.has_call = true;
            picture = Some(l.seq);
        }
        self.events.push(Event::Call { call, picture });
    }

    /// The decoding a chunk of audio brings (the original's engine thread, one pass).
    pub fn push(&mut self, x: &[f32]) {
        let rst = std::mem::take(&mut self.reset_req);
        if (self.mute && !self.muted_now) || rst {
            // (transmitting, or a new stream: our own signal isn't decoded)
            if self.st.state == State::Rx {
                self.finish_rx(2);
            }
            self.rs_drop(true);
            self.buf_trim(self.n());
            self.search_from = 0;
            self.sync_from = 0;
            self.dm = FmDemod::new(self.fs);
            self.dmn = FmDemod::narrow(self.fs);
            self.ts = ToneSpec::new(self.fs, self.dm.delay());
            self.abs0 = 0;
            self.tn = 0;
            self.tbase = 0;
            self.t.clear();
        }
        self.muted_now = self.mute;
        if self.mute {
            return;
        }
        for &s in x {
            let f = self.dm.process(s);
            let fnar = self.dmn.process(s);
            self.buf_append(f, fnar);
            if let Some(call) = self.fid.process(f) {
                self.heard(call);
            }
            self.tone_row(s);
        }
        if self.st.state == State::Rx && std::mem::take(&mut self.stop_req) {
            self.finish_rx(2);
        } else if self.st.state == State::Rx {
            if self.n() - self.last_work >= (0.5 * self.fs) as i64 {
                self.last_work = self.n();
                self.work_rx();
            }
        } else {
            self.stop_req = false;
            if self.n() - self.last_work >= (0.1 * self.fs) as i64 {
                self.last_work = self.n();
                self.work_idle();
            }
        }
    }

    /// Transmitting: the audio isn't decoded (a picture coming in is finished and kept).
    pub fn mute(&mut self, on: bool) {
        self.mute = on;
    }

    /// A new audio stream (another frequency or radio): the next chunk starts afresh.
    pub fn reset(&mut self) {
        self.reset_req = true;
    }

    /// The picture coming in finished and kept now.
    pub fn stop(&mut self) {
        self.stop_req = true;
    }

    /// A mode to receive without a VIS, from its sync pulses (None: the VIS, or recognised).
    pub fn set_force(&mut self, m: Option<&'static Mode>) {
        self.force = m;
    }

    /// How long (s) after a header to wait before acting on it ([`VIS_WAIT_S`] by default; 0 the original's way).
    pub fn set_vis_wait(&mut self, s: f64) {
        self.vis_wait = (s * self.fs) as i64;
    }

    /// QRM speck removal (on by default).
    pub fn set_nr(&mut self, on: bool) {
        self.nr = on;
    }

    /// Our own clock's error (ppm, the decoder's sign; NaN not known): the clock kept with a picture is the sender's,
    /// this taken off.
    pub fn set_clock(&mut self, ppm: f64) {
        self.own_ppm = ppm;
    }

    pub fn status(&self) -> &Status {
        &self.st
    }

    pub fn message(&self) -> &str {
        &self.msg
    }

    /// The picture shown (coming in, or the last), and its generation: it changed if that did.
    pub fn picture(&self) -> (u32, Option<&Image>) {
        (self.generation, self.img.as_ref())
    }

    /// The events since the last call.
    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }

    /// The meta of a picture with the callsign of the FSK ID after it added, as the original keeps it.
    pub fn meta_with_call(meta: &str, call: &str) -> String {
        if meta.contains(";call=") { meta.to_string() } else { format!("{meta};call={call}") }
    }
}

const QALPHA: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

/// Each line's quality in 2 dB steps, a character a line (0: not known).
pub fn q_encode(lq: &[u8]) -> String {
    lq.iter().map(|&q| QALPHA[(if q != 0 { (q as usize + 1) / 2 } else { 0 }).min(61)] as char).collect()
}
