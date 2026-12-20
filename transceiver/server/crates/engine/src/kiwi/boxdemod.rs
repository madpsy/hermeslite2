//! A KiwiSDR (Offload) receiver the box demodulates: a listener on its web server (kweb, `/ws`) with one VFO, as its
//! own page is, tuned and set from the receiver's settings; its audio processed here after kweb's demodulator as an
//! UberSDR receiver's is (`remote::Chain`: NR, EQ, the APF, CW decoding, the squelch on kweb's SNR, the mute while
//! transmitting), each frame dated by the box (its sample's time when it has one). The same connection carries the
//! waterfall for the receiver's pane, so the box's kbridge isn't needed: the box is shared with its other web
//! listeners, as many as kweb takes.

use super::{ADC_FS_DBM, BoxTarget, KiwiStatus, Phase, ViewDraw, now_ms};
use crate::receivers::{AudioSink, ReceiverSpec};
use crate::remote::{Chain, UbersdrCtl};
use crate::{ViewSink, ViewSpec};
use crossbeam_channel::{Receiver as Rx, RecvTimeoutError, Sender};
use dsp::demod::{AgcSpeed, Mode};
use kiwioffload::kweb::{Row, View};
use kiwioffload::kweb_audio::{
    KwebAgc, KwebAudio, KwebAudioEvent, KwebAudioOptions, KwebCodec, KwebMode, Meter, NoteKind, Squelch, SquelchKind,
    Stamp, VfoSettings,
};
use kiwioffload::{Error, KwebEvent, KwebOptions, KwebWaterfall};
use parking_lot::Mutex;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// kweb's audio and meter levels are dBFS of its demodulator's int16 full scale; this is added to give dBm at the
/// antenna (as the box's ADC full scale is `ADC_FS_DBM`), less the box's own calibration. Measured against the
/// same signal demodulated here from the box's raw I/Q.
pub const KWEB_DBFS_TO_DBM: f32 = -22.5;
/// After transmitting, the audio comes back once the box's delay has passed (kweb's 40 ms writes and the network).
const RESUME: Duration = Duration::from_millis(300);
/// kweb full: looked at again this often.
const BUSY_RECHECK: Duration = Duration::from_secs(15);
/// A pane's own web-waterfall connection that failed: tried again after this.
const EXTRA_RETRY: Duration = Duration::from_secs(30);
/// The VFO kweb gives a listener as it joins: the one this receiver uses.
const VFO: u8 = 0;

enum Cmd {
    Spec(Box<ReceiverSpec>, bool),
    View(u32, Option<(ViewSpec, Arc<ViewSink>)>),
    Resume,
}

type Want = (f64, f64, u32);

/// A pane past the first: a waterfall-only listener of its own on the box's web server (kweb gives each listener one
/// view), joined in the background, let go with the pane.
#[derive(Default)]
struct Extra {
    conn: Option<KwebWaterfall>,
    connecting: Option<Rx<Result<KwebWaterfall, Error>>>,
    sent: Option<Want>,
    view: Option<View>,
    retry_at: Option<Instant>,
}

impl Drop for Extra {
    fn drop(&mut self) {
        if let Some(c) = self.conn.take() {
            c.close();
        }
    }
}

fn want_of(d: &ViewDraw) -> Option<Want> {
    d.spec.as_ref().map(|s| (s.center_hz, s.span_hz, s.width_px.clamp(1, 8192)))
}

/// A row of the box's waterfall drawn in a pane, if it's for the view sent (rows for an older view still arrive).
fn draw(d: &mut ViewDraw, v: &View, r: &Row, to_dbm: f32) {
    let tol = (v.f1 - v.f0) * 1e-3 + 1.0;
    if (r.f0 - v.f0).abs() > tol || (r.f1 - v.f1).abs() > tol {
        return;
    }
    let detail = r.zoom.as_ref().map_or(0.0, |z| z.detail_hz);
    d.span_row(r.f0, r.f1, &r.levels(), to_dbm, detail);
}

/// The receiver's listener on the box's web server: its own thread, ended as it's dropped.
pub(super) struct Listener {
    tx: Sender<Cmd>,
    stop: Arc<AtomicBool>,
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

impl Listener {
    pub(super) fn start(
        target: BoxTarget,
        spec: ReceiverSpec,
        keep: bool,
        sink: Arc<AudioSink>,
        ctl: Arc<UbersdrCtl>,
        status: Arc<Mutex<KiwiStatus>>,
    ) -> Listener {
        let (tx, rx) = crossbeam_channel::unbounded();
        let stop = Arc::new(AtomicBool::new(false));
        let s = stop.clone();
        let _ = std::thread::Builder::new().name("kiwi-kweb".into()).spawn(move || {
            dsp::flush_denormals();
            let mut t = Thread::new(target, spec, keep, sink, ctl, status);
            t.run(&rx, &s);
        });
        Listener { tx, stop }
    }

    pub(super) fn set(&self, spec: ReceiverSpec, keep: bool) {
        let _ = self.tx.send(Cmd::Spec(Box::new(spec), keep));
    }

    pub(super) fn resume(&self) {
        let _ = self.tx.send(Cmd::Resume);
    }

    pub(super) fn set_view(&self, id: u32, v: Option<(ViewSpec, Arc<ViewSink>)>) {
        let _ = self.tx.send(Cmd::View(id, v));
    }
}

/// kweb's mode for a receiver's, with the dial kweb is tuned to and the passband round it (kweb's CW is centred on
/// the signal, heard at the pitch, as ours is: the dial is the signal).
pub fn kweb_mode(spec: &ReceiverSpec) -> (KwebMode, f64, f64) {
    let clamp = |x: f64| x.clamp(-12_000.0, 12_000.0);
    let (lo, hi) = match spec.mode {
        Mode::Cwu | Mode::Cwl => (spec.low_hz, spec.high_hz),
        _ => spec.passband(),
    };
    let m = match spec.mode {
        Mode::Usb => KwebMode::Usb,
        Mode::Lsb => KwebMode::Lsb,
        Mode::Cwu | Mode::Cwl => KwebMode::Cw,
        Mode::Am => KwebMode::Am,
        Mode::Sam => match spec.sam_sideband.signum() {
            1 => KwebMode::Sau,
            -1 => KwebMode::Sal,
            _ => KwebMode::Sam,
        },
        Mode::Fm => KwebMode::Nfm,
        Mode::Iq => KwebMode::Iq,
    };
    let (lo, hi) = (clamp(lo), clamp(hi));
    if hi > lo { (m, lo, hi) } else { (m, -2_500.0, 2_500.0) }
}

/// The VFO's settings for a receiver's: its mode and passband, its AGC (kweb's slow, fast or manual: our medium is
/// its slow, off its manual gain), the noise blanker and its strength, the CW pitch. kweb's squelch stays off (ours
/// runs on its SNR, as an UberSDR receiver's does); the codec: ADPCM, decoded exactly and cheap for the box.
pub fn vfo_of(spec: &ReceiverSpec) -> VfoSettings {
    let (mode, lo, hi) = kweb_mode(spec);
    let agc = match spec.agc {
        AgcSpeed::Fast => KwebAgc::Fast,
        AgcSpeed::Medium | AgcSpeed::Slow => KwebAgc::Slow,
        AgcSpeed::Off => KwebAgc::Manual,
    };
    let t = spec.agc_tuning;
    VfoSettings {
        mode,
        lo_hz: lo,
        hi_hz: hi,
        codec: KwebCodec::Adpcm,
        agc,
        // (kweb's manual gain multiplies its demodulator's output by 10^(dB/20)/100: ours, 40 dB above it)
        manual_gain_db: (spec.gain_db as f64 + 40.0).clamp(-20.0, 100.0),
        agc_max_gain_db: t.max_gain_db.map_or(100.0, |g| g as f64).clamp(0.0, 100.0),
        hang: t.hang_s.is_some_and(|h| h > 0.2) || spec.agc == AgcSpeed::Slow,
        nb: spec.nb.is_some(),
        // (ours 0..100, more is more; kweb's k 2..100, the threshold over the average: less is more)
        nb_k: spec.nb.map_or(10.0, |n| (100.0 - n.level as f64 * 0.98).clamp(2.0, 100.0)),
        squelch: Squelch { kind: SquelchKind::Off, ..Squelch::default() },
        deemph: spec.mode == Mode::Fm,
        cw_pitch_hz: spec.cw_pitch_hz.clamp(200.0, 1500.0),
    }
}

enum End {
    /// Dropped: done.
    Stopped,
    /// The connection went (why).
    Lost(String),
}

struct Thread {
    target: BoxTarget,
    spec: ReceiverSpec,
    keep: bool,
    ctl: Arc<UbersdrCtl>,
    status: Arc<Mutex<KiwiStatus>>,
    chain: Chain,
    sink: Arc<AudioSink>,
    views: BTreeMap<u32, ViewDraw>,
    extras: BTreeMap<u32, Extra>,
    tries: u32,
    resume_now: bool,
    /// kweb couldn't put the VFO where the receiver is (no source covers it): its audio isn't this receiver's, so
    /// none is heard until it's tuned somewhere kweb can.
    off_channel: bool,
}

impl Thread {
    fn new(
        target: BoxTarget,
        spec: ReceiverSpec,
        keep: bool,
        sink: Arc<AudioSink>,
        ctl: Arc<UbersdrCtl>,
        status: Arc<Mutex<KiwiStatus>>,
    ) -> Thread {
        Thread {
            target,
            spec,
            keep,
            ctl,
            status,
            chain: Chain::new(sink.clone()),
            sink,
            views: BTreeMap::new(),
            extras: BTreeMap::new(),
            tries: 0,
            resume_now: false,
            off_channel: false,
        }
    }

    /// The status changed as `f` says (the page told when it did).
    fn set_status(&self, f: impl FnOnce(&mut KiwiStatus)) {
        let mut s = self.status.lock();
        let was = s.clone();
        f(&mut s);
        s.receivers = 1;
        if *s != was {
            drop(s);
            self.sink.info_changed.store(true, Ordering::Release);
            self.sink.notify.notify_one();
        }
    }

    fn command(&mut self, c: Cmd) {
        match c {
            Cmd::Spec(s, keep) => {
                self.spec = *s;
                self.keep = keep;
            }
            Cmd::View(id, Some((spec, sink))) => {
                self.views.entry(id).or_insert_with(|| ViewDraw::new(sink.clone())).set(spec, sink);
            }
            Cmd::View(id, None) => {
                self.views.remove(&id);
            }
            Cmd::Resume => self.resume_now = true,
        }
    }

    /// Wait (`d`), taking commands meanwhile; false once dropped. A resume ends the wait.
    fn wait(&mut self, rx: &Rx<Cmd>, stop: &AtomicBool, d: Duration) -> bool {
        let until = Instant::now() + d;
        while Instant::now() < until {
            if stop.load(Ordering::Acquire) {
                return false;
            }
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(c) => self.command(c),
                Err(RecvTimeoutError::Disconnected) => return false,
                Err(RecvTimeoutError::Timeout) => {}
            }
            if std::mem::take(&mut self.resume_now) {
                break;
            }
        }
        !stop.load(Ordering::Acquire)
    }

    fn run(&mut self, rx: &Rx<Cmd>, stop: &AtomicBool) {
        let host = self.target.host.clone();
        let port = if self.target.web_port != 0 { self.target.web_port } else { kiwioffload::WEB_PORT };
        while !stop.load(Ordering::Acquire) {
            self.set_status(|s| {
                s.phase = Phase::Connecting;
                s.retry_ms = 0;
            });
            let after = match KwebAudio::connect(&host, port, KwebAudioOptions::default()) {
                Ok(c) => {
                    self.tries = 0;
                    tracing::info!("KiwiSDR (Offload) {host}:{port}: a listener on its web server");
                    match self.session(&c, rx, stop) {
                        End::Stopped => {
                            c.close();
                            self.extras.clear();
                            tracing::info!("KiwiSDR (Offload) {host}:{port}: left its web server");
                            return;
                        }
                        End::Lost(why) => {
                            tracing::info!("KiwiSDR (Offload) {host}:{port}: its web server: {why}");
                            self.tries += 1;
                            self.chain.restart();
                            self.extras.clear();
                            (Phase::Retrying, why, Duration::from_secs((2u64 << self.tries.min(4)).min(30)))
                        }
                    }
                }
                Err(Error::Full(n)) => (Phase::Busy, format!("its web server is full ({n} listeners)"), BUSY_RECHECK),
                Err(e) => {
                    self.tries += 1;
                    (Phase::Retrying, e.to_string(), Duration::from_secs((2u64 << self.tries.min(4)).min(30)))
                }
            };
            let (phase, msg, d) = after;
            self.set_status(|s| {
                s.phase = phase;
                s.message = msg;
                s.retry_ms = now_ms() + d.as_millis() as i64;
            });
            if !self.wait(rx, stop, d) {
                return;
            }
        }
    }

    /// The VFO set and tuned as the receiver is (the settings before the frequency: kweb picks the source by the
    /// passband too). A refusal (no source on the box covers it now) is said and the receiver waits to be retuned.
    fn apply(&mut self, c: &KwebAudio, last_f: &mut f64) -> Result<(), String> {
        c.set_vfo(&vfo_of(&self.spec)).map_err(|e| e.to_string())?;
        let f = self.spec.freq_hz;
        if f != *last_f {
            match c.tune(f) {
                Ok(()) => {
                    *last_f = f;
                    self.off_channel = false;
                    self.set_status(|s| {
                        if s.phase == Phase::Ended {
                            s.phase = Phase::Live;
                            s.message.clear();
                        }
                    });
                }
                Err(Error::NotAllowed(m)) => {
                    *last_f = f;
                    self.off_channel = true;
                    self.set_status(|s| {
                        s.phase = Phase::Ended;
                        s.message = m;
                    });
                }
                Err(e) => return Err(e.to_string()),
            }
        }
        Ok(())
    }

    /// Every pane but `primary` on a waterfall-only connection of its own: joined (in the background), its view
    /// sent, its rows drawn; let go once the pane is gone or becomes the primary.
    fn tend_extras(&mut self, primary: Option<u32>) {
        let wanted: BTreeMap<u32, Want> = self
            .views
            .iter()
            .filter(|(id, _)| Some(**id) != primary)
            .filter_map(|(id, d)| want_of(d).map(|w| (*id, w)))
            .collect();
        self.extras.retain(|id, _| wanted.contains_key(id));
        let to_dbm = ADC_FS_DBM + self.target.cal_db;
        let now = Instant::now();
        for (id, w) in wanted {
            let x = self.extras.entry(id).or_default();
            if let Some(r) = &x.connecting {
                match r.try_recv() {
                    Ok(Ok(c)) => {
                        x.conn = Some(c);
                        x.connecting = None;
                        x.sent = None;
                    }
                    Ok(Err(e)) => {
                        tracing::debug!("KiwiSDR (Offload) {}: a pane's waterfall: {e}", self.target.host);
                        x.connecting = None;
                        x.retry_at = Some(now + EXTRA_RETRY);
                    }
                    Err(crossbeam_channel::TryRecvError::Empty) => {}
                    Err(crossbeam_channel::TryRecvError::Disconnected) => {
                        x.connecting = None;
                        x.retry_at = Some(now + EXTRA_RETRY);
                    }
                }
            }
            if x.conn.is_none() && x.connecting.is_none() && x.retry_at.is_none_or(|t| now >= t) {
                let (tx, r) = crossbeam_channel::bounded(1);
                let host = self.target.host.clone();
                let port = if self.target.web_port != 0 { self.target.web_port } else { kiwioffload::WEB_PORT };
                let _ = std::thread::Builder::new().name("kiwi-kweb-pane".into()).spawn(move || {
                    let _ = tx.send(KwebWaterfall::connect(&host, port, KwebOptions::default()));
                });
                x.connecting = Some(r);
            }
            let Some(c) = &x.conn else { continue };
            if x.sent != Some(w) {
                if let Ok(v) = c.set_view(w.0, w.1, w.2) {
                    x.view = Some(v);
                }
                x.sent = Some(w);
            }
            let mut lost = false;
            while let Ok(e) = c.events().try_recv() {
                match e {
                    KwebEvent::Row(r) => {
                        if let (Some(v), Some(d)) = (x.view.as_ref(), self.views.get_mut(&id)) {
                            draw(d, v, &r, to_dbm);
                        }
                    }
                    KwebEvent::Closed(_) => lost = true,
                    _ => {}
                }
            }
            if lost {
                x.conn = None;
                x.retry_at = Some(now + EXTRA_RETRY);
            }
        }
    }

    fn session(&mut self, c: &KwebAudio, rx: &Rx<Cmd>, stop: &AtomicBool) -> End {
        let events = c.events();
        let mut last_f = f64::NAN;
        let mut meter: Option<Meter> = None;
        let mut sent_view: Option<(f64, f64, u32)> = None;
        let mut view = None;
        self.set_status(|s| {
            s.phase = Phase::Live;
            s.message.clear();
        });
        if let Err(e) = self.apply(c, &mut last_f) {
            return End::Lost(e);
        }
        loop {
            if stop.load(Ordering::Acquire) {
                return End::Stopped;
            }
            // Commands: the receiver's settings, its panes.
            let mut changed = false;
            while let Ok(cmd) = rx.try_recv() {
                changed |= matches!(cmd, Cmd::Spec(..) | Cmd::Resume);
                self.command(cmd);
            }
            if changed {
                if std::mem::take(&mut self.resume_now) {
                    last_f = f64::NAN;
                }
                if let Err(e) = self.apply(c, &mut last_f) {
                    return End::Lost(e);
                }
            }
            // The panes: the narrowest (the receiver's own, as a rule) on this connection, any others on their own.
            let primary = self
                .views
                .iter()
                .filter_map(|(id, d)| want_of(d).map(|w| (*id, w)))
                .min_by(|a, b| a.1.1.total_cmp(&b.1.1));
            if let Some((_, w)) = primary
                && sent_view != Some(w)
            {
                if let Ok(v) = c.set_view(w.0, w.1, w.2) {
                    view = Some(v);
                }
                sent_view = Some(w);
            }
            self.tend_extras(primary.map(|p| p.0));
            match events.recv_timeout(Duration::from_millis(20)) {
                Ok(KwebAudioEvent::Audio(f)) if f.vfo == VFO => {
                    let level = meter.as_ref().map(|m| m.level_dbfs + KWEB_DBFS_TO_DBM + self.target.cal_db);
                    let noise = meter.as_ref().map(|m| m.level_dbfs - m.snr_db + KWEB_DBFS_TO_DBM + self.target.cal_db);
                    let utc = f.first_sample_utc();
                    let mut samples = f.samples;
                    let (level, noise) = if self.off_channel || f.muted {
                        samples.fill(0.0);
                        (None, None)
                    } else {
                        (level, noise)
                    };
                    let p = ubersdr::Packet {
                        utc_ns: if utc > 0.0 { (utc * 1e9) as u64 } else { now_ms() as u64 * 1_000_000 },
                        rate: f.rate,
                        channels: f.channels,
                        samples,
                        power_dbfs: level,
                        noise_dbfs: noise,
                    };
                    let keyed = self.ctl.keyed.load(Ordering::Relaxed);
                    self.chain.packet(&p, &self.spec, self.keep, keyed, RESUME);
                    let (codec, time) = (
                        f.codec.name(),
                        match f.stamp {
                            Stamp::Gps => "gps",
                            Stamp::SystemClock => "system clock",
                            Stamp::Demodulator => "none",
                        },
                    );
                    let st = self.status.lock();
                    let same = st.box_codec == codec && st.time_source == time;
                    drop(st);
                    if !same {
                        self.set_status(|s| {
                            s.box_codec = codec.to_string();
                            s.time_source = time.to_string();
                        });
                    }
                }
                Ok(KwebAudioEvent::Audio(_)) => {}
                Ok(KwebAudioEvent::Meter(m)) if m.id == VFO => meter = Some(m),
                Ok(KwebAudioEvent::Meter(_)) => {}
                Ok(KwebAudioEvent::Row(r)) => {
                    let to_dbm = ADC_FS_DBM + self.target.cal_db;
                    if let (Some(v), Some((id, _))) = (view.as_ref(), primary)
                        && let Some(d) = self.views.get_mut(&id)
                    {
                        draw(d, v, &r, to_dbm);
                    }
                }
                Ok(KwebAudioEvent::Status(s)) => {
                    let (name, ovl) = (s.source_name.clone(), s.adc_overload.unwrap_or(false));
                    self.set_status(|st| {
                        st.box_source = name;
                        st.overload = ovl;
                    });
                }
                Ok(KwebAudioEvent::Note(n)) => match n.kind {
                    NoteKind::SourceChanged | NoteKind::AudioAvailable | NoteKind::OwnReceiverMoved => {
                        self.off_channel = false;
                        self.set_status(|s| {
                            s.phase = Phase::Live;
                            s.message.clear();
                        })
                    }
                    NoteKind::NoSource | NoteKind::OutOfRange | NoteKind::CpuBusy | NoteKind::VfoLimit => {
                        self.off_channel |= matches!(n.kind, NoteKind::NoSource | NoteKind::OutOfRange);
                        let t = n.text.clone();
                        self.set_status(|s| {
                            s.phase = Phase::Ended;
                            s.message = t;
                        })
                    }
                    _ => tracing::debug!("kweb: {}", n.text),
                },
                Ok(KwebAudioEvent::Closed(e)) => return End::Lost(e.to_string()),
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return End::Lost("the connection ended".into()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(mode: Mode, lo: f64, hi: f64) -> ReceiverSpec {
        ReceiverSpec { low_hz: lo, high_hz: hi, ..super::super::tests::spec(7_074_000.0, mode, 48_000) }
    }

    #[test]
    fn modes_and_passbands_map_to_kweb_s() {
        assert_eq!(kweb_mode(&spec(Mode::Usb, 100.0, 2_900.0)), (KwebMode::Usb, 100.0, 2_900.0));
        assert_eq!(kweb_mode(&spec(Mode::Lsb, -2_900.0, -100.0)), (KwebMode::Lsb, -2_900.0, -100.0));
        // CW: round the signal (the dial), as kweb's is
        assert_eq!(kweb_mode(&spec(Mode::Cwu, -250.0, 250.0)), (KwebMode::Cw, -250.0, 250.0));
        assert_eq!(kweb_mode(&spec(Mode::Cwl, -100.0, 100.0)), (KwebMode::Cw, -100.0, 100.0));
        assert_eq!(kweb_mode(&spec(Mode::Fm, -8_000.0, 8_000.0)), (KwebMode::Nfm, -8_000.0, 8_000.0));
        // a wider passband than kweb's ±12 kHz is held to it
        assert_eq!(kweb_mode(&spec(Mode::Am, -15_000.0, 15_000.0)), (KwebMode::Am, -12_000.0, 12_000.0));
        let mut s = spec(Mode::Sam, -4_500.0, 4_500.0);
        s.sam_sideband = 1;
        assert_eq!(kweb_mode(&s).0, KwebMode::Sau);
        s.sam_sideband = -1;
        assert_eq!(kweb_mode(&s).0, KwebMode::Sal);
    }

    #[test]
    fn agc_blanker_and_squelch_map_to_the_vfo() {
        let mut s = spec(Mode::Usb, 100.0, 2_900.0);
        s.agc = AgcSpeed::Medium;
        let v = vfo_of(&s);
        assert_eq!(v.agc, KwebAgc::Slow);
        assert_eq!(v.squelch.kind, SquelchKind::Off, "(the squelch is ours)");
        assert!(!v.nb);
        s.agc = AgcSpeed::Off;
        s.gain_db = 20.0;
        let v = vfo_of(&s);
        assert_eq!(v.agc, KwebAgc::Manual);
        assert_eq!(v.manual_gain_db, 60.0);
        s.agc = AgcSpeed::Fast;
        s.nb = Some(crate::receivers::NbSpec { kind: dsp::nb::Kind::Nb, fill: dsp::nb::Fill::default(), level: 50.0 });
        let v = vfo_of(&s);
        assert_eq!(v.agc, KwebAgc::Fast);
        assert!(v.nb && v.nb_k > 2.0 && v.nb_k < 100.0);
        assert!(vfo_of(&spec(Mode::Fm, -6_000.0, 6_000.0)).deemph);
    }
}
