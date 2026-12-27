//! UberSDR receivers: a receiver whose antenna is an UberSDR instance somewhere else. The instance demodulates (and
//! runs its AGC, which its 16-bit audio needs to keep a weak signal); here the audio gets what a radio's receiver's
//! gets after its demodulator: the SNR squelch, the EQ, CW's peak filter and decoder, NR, and the mute while
//! transmitting. I/Q is asked for only in the IQ mode. Each receiver is one session on its instance, on its own
//! thread: connect, admit, stream, retune (coalesced: a VFO drag sends its last position, at most 20 a second),
//! and on a network fault try again with a new session, a few times with growing waits. A refusal, a kick or the
//! session's time running out ends it: the instance's decision, not tried again without the operator.

use crate::receivers::{AudioFrame, AudioSink, NrWorker, ReceiverSpec, deliver, nr_model};
use crossbeam_channel::{Receiver as Rx, Sender, TryRecvError};
use dsp::demod::{AgcSpeed, Mode};
use dsp::eq::ParamEq;
use parking_lot::Mutex;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::time::{Duration, Instant};

/// Which instance, and how to get in.
#[derive(Clone, Debug, PartialEq)]
pub struct UbersdrTarget {
    /// The saved instance's id (0: not saved).
    pub instance_id: u32,
    pub label: String,
    pub url: String,
    pub password: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Connecting,
    Live,
    /// A network fault: trying again at `retry_ms`.
    Retrying,
    /// Refused, kicked, its time up: stopped until the operator asks again.
    Ended,
    /// It wants a human check: waiting for someone to do it at `check_url`.
    Check,
}

/// A receiver's connection now, for its page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UbersdrStatus {
    pub phase: Phase,
    /// Why it ended or is trying again, in plain words.
    pub message: String,
    pub description: Option<ubersdr::Description>,
    /// When its session time runs out (ms since 1970; 0: unlimited).
    pub ends_ms: i64,
    pub bypassed: bool,
    pub latency_ms: u32,
    pub retry_ms: i64,
    pub iq: bool,
    /// The instance's idle limit (s; 0 none), when it will drop us for it as things stand (no word since), and when
    /// today's allowance runs out (ms since 1970; 0 none).
    pub session_timeout_s: u32,
    pub idle_ends_ms: i64,
    pub daily_ends_ms: i64,
    /// Where its human check is done, in a browser, and until when.
    pub check_url: String,
    pub check_ends_ms: i64,
}

/// The passes instances gave a person for doing their human check, by the instance's address.
pub trait Passes: Send + Sync {
    fn get(&self, base: &str) -> Option<String>;
    fn keep(&self, base: &str, pass: &str, expires_in_s: u32);
}

/// What a session's UberSDR receivers share with it: whether this station is transmitting (their mute), and when
/// its operator last did anything (keepalives only while someone is there, as the instance's own page does).
#[derive(Default)]
pub struct UbersdrCtl {
    pub keyed: AtomicBool,
    pub active_ms: AtomicI64,
    /// Where the session's passes are kept (none set: here, for as long as this lasts).
    passes: Mutex<Option<Arc<dyn Passes>>>,
    held: Mutex<std::collections::HashMap<String, String>>,
}

impl UbersdrCtl {
    pub fn touch(&self) {
        self.active_ms.store(now_ms(), Ordering::Relaxed);
    }

    pub fn set_passes(&self, p: Arc<dyn Passes>) {
        *self.passes.lock() = Some(p);
    }

    fn pass(&self, base: &str) -> Option<String> {
        match self.passes.lock().clone() {
            Some(p) => p.get(base),
            None => self.held.lock().get(base).cloned(),
        }
    }

    fn keep_pass(&self, base: &str, pass: &str, expires_in_s: u32) {
        match self.passes.lock().clone() {
            Some(p) => p.keep(base, pass, expires_in_s),
            None => {
                self.held.lock().insert(base.to_string(), pass.to_string());
            }
        }
    }
}

/// An UberSDR receiver's own settings, beside its receiver's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RemoteSettings {
    /// Heard while transmitting (else muted, and held for the instance's delay after).
    pub keep_during_tx: bool,
    /// Opus from the instance rather than lossless audio (demodulated modes).
    pub opus: bool,
    /// I/Q's depth: dB under the band's noise (0 lossless).
    pub iq_margin_db: u32,
}

impl Default for RemoteSettings {
    fn default() -> Self {
        RemoteSettings { keep_during_tx: false, opus: false, iq_margin_db: 15 }
    }
}

enum Cmd {
    Spec(Box<ReceiverSpec>, RemoteSettings),
    /// A view to draw the instance's spectrum in (None: that view no longer).
    View(u32, Option<(crate::ViewSpec, Arc<crate::ViewSink>)>),
    /// Ended or waiting to try again: connect now (a new session, the same receiver).
    Resume,
    Stop,
}

/// One UberSDR receiver. Dropping it ends its session (the thread finishes on its own, never waited for).
pub struct UbersdrRx {
    tx: Sender<Cmd>,
    pub status: Arc<Mutex<UbersdrStatus>>,
    pub target: UbersdrTarget,
}

impl Drop for UbersdrRx {
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Stop);
    }
}

impl UbersdrRx {
    pub fn start(
        target: UbersdrTarget,
        spec: ReceiverSpec,
        keep_tx: RemoteSettings,
        sink: Arc<AudioSink>,
        ctl: Arc<UbersdrCtl>,
    ) -> UbersdrRx {
        let (tx, rx) = crossbeam_channel::unbounded();
        let status = Arc::new(Mutex::new(UbersdrStatus::default()));
        let (t, st) = (target.clone(), status.clone());
        let _ = std::thread::Builder::new().name("ubersdr".into()).spawn(move || {
            dsp::flush_denormals();
            run(t, spec, keep_tx, sink, ctl, st, rx);
        });
        UbersdrRx { tx, status, target }
    }

    /// Connect again now: after it ended (a limit, a refusal, the network given up on) or instead of waiting to retry.
    pub fn resume(&self) {
        let _ = self.tx.send(Cmd::Resume);
    }

    /// A view (by its id) to draw the instance's spectrum in, or (None) not that one any more. Each is a spectrum of
    /// its own on the instance, as many as it allows a listener (the narrowest views first).
    pub fn set_view(&self, id: u32, v: Option<(crate::ViewSpec, Arc<crate::ViewSink>)>) {
        let _ = self.tx.send(Cmd::View(id, v));
    }

    /// New settings (applied at once; a retune coalesced).
    pub fn set(&self, spec: ReceiverSpec, keep_tx: RemoteSettings) {
        let _ = self.tx.send(Cmd::Spec(Box::new(spec), keep_tx));
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

fn now_ns() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64)
}

/// How a session ended.
enum End {
    /// The receiver was removed.
    Stop,
    /// The instance's decision (or a mistake that trying again won't fix): stays ended.
    Final(String),
    /// The network: worth trying again.
    Net(String),
    /// Connect again at once (a setting that needs a new connection: Opus or not).
    Again,
    /// A person has to do the instance's check first (and the pass it wouldn't take, if one was sent).
    Check(ubersdr::HumanChallenge, Option<String>),
}

/// How often the instance is asked whether its check has been done.
const CHECK_POLL: Duration = Duration::from_secs(2);
/// Times in a row it may say the check isn't needed and then ask for it.
const CHECK_TURNS: u32 = 3;

/// How waiting for a check ended.
enum Checked {
    /// There's a pass (or no need of one): connect.
    Go,
    Stop,
    Over(String),
}

/// Network faults in a row before it gives up, and the waits between tries (s).
const RETRY_WAITS: [u64; 6] = [2, 5, 10, 20, 30, 60];
/// No audio for this long on an open stream: a fault.
const SILENCE: Duration = Duration::from_secs(15);
/// Keepalives: at most this often, and only when the operator has done something since the last word to the
/// instance (as its own page does: an absent listener is let go at its idle limit).
const PING: Duration = Duration::from_secs(10);
/// Retunes at most this often (a drag's last position goes).
const TUNE_GAP: Duration = Duration::from_millis(50);

fn set_status(st: &Mutex<UbersdrStatus>, sink: &AudioSink, f: impl FnOnce(&mut UbersdrStatus)) {
    let mut s = st.lock();
    let before = s.clone();
    f(&mut s);
    // (the latency alone moves too often to be worth a message each time)
    let changed = UbersdrStatus { latency_ms: 0, ..s.clone() } != UbersdrStatus { latency_ms: 0, ..before };
    drop(s);
    if changed {
        sink.info_changed.store(true, Ordering::Release);
        sink.notify.notify_one();
    }
}

fn run(
    target: UbersdrTarget,
    mut spec: ReceiverSpec,
    mut keep: RemoteSettings,
    sink: Arc<AudioSink>,
    ctl: Arc<UbersdrCtl>,
    st: Arc<Mutex<UbersdrStatus>>,
    rx: Rx<Cmd>,
) {
    let mut chain = Chain::new(sink.clone());
    let mut views: Views = Vec::new();
    let mut faults = 0usize;
    let mut turns = 0u32;
    // (the last session's id, where there's a human check: the instance lets it back in though its pass has run out)
    let mut id: Option<String> = None;
    loop {
        set_status(&st, &sink, |s| {
            s.phase = Phase::Connecting;
            s.message.clear();
            s.check_url.clear();
            s.check_ends_ms = 0;
        });
        let end = session(&target, &mut id, &mut spec, &mut keep, &mut views, &mut chain, &ctl, &st, &rx, &sink);
        // (a stream that went live: a fault after it is a new one, counted from the start)
        if st.lock().phase == Phase::Live {
            faults = 0;
            turns = 0;
        }
        let m = match end {
            End::Stop => return,
            End::Check(..) if turns >= CHECK_TURNS => "it keeps asking for its human check; try again later".into(),
            End::Check(c, tried) => {
                turns += 1;
                id = None;
                match wait_check(&target, c, tried, &ctl, &st, &rx, &sink, &mut spec, &mut keep, &mut views) {
                    Checked::Go => continue,
                    Checked::Stop => return,
                    Checked::Over(m) => m,
                }
            }
            End::Net(m) if faults < RETRY_WAITS.len() => {
                let wait = Duration::from_secs(RETRY_WAITS[faults]);
                faults += 1;
                tracing::info!("UberSDR receiver on {}: {m}; trying again in {} s", target.url, wait.as_secs());
                set_status(&st, &sink, |s| {
                    s.phase = Phase::Retrying;
                    s.message = m;
                    s.retry_ms = now_ms() + wait.as_millis() as i64;
                    s.latency_ms = 0;
                });
                let until = Instant::now() + wait;
                while let Some(left) = until.checked_duration_since(Instant::now()) {
                    match rx.recv_timeout(left) {
                        Ok(Cmd::Spec(s, k)) => (spec, keep) = (*s, k),
                        Ok(Cmd::View(k, v)) => {
                            view_change(&mut views, k, v);
                        }
                        Ok(Cmd::Resume) => break,
                        Ok(Cmd::Stop) | Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return,
                        Err(crossbeam_channel::RecvTimeoutError::Timeout) => break,
                    }
                }
                continue;
            }
            End::Again => continue,
            End::Net(m) => format!("{m}; gave up after {} tries", faults + 1),
            End::Final(m) => m,
        };
        // Ended: said why, and kept (its settings as they come) until the operator resumes it or removes it.
        tracing::info!("UberSDR receiver on {}: {m}", target.url);
        set_status(&st, &sink, |s| {
            s.phase = Phase::Ended;
            s.message = m;
            s.latency_ms = 0;
        });
        if !wait_resume(&rx, &mut spec, &mut keep, &mut views) {
            return;
        }
        (faults, turns, id) = (0, 0, None);
    }
}

/// Ended: settings kept as they come, until the operator resumes it (true) or it's removed (false).
/// The views a receiver draws in, in the instance's spectrum order (0 its main one): id, geometry, where.
type Views = Vec<(u32, crate::ViewSpec, Arc<crate::ViewSink>)>;

/// What changed in a receiver's views.
#[derive(Debug, PartialEq)]
enum Change {
    None,
    /// The one at this position moved or was resized.
    Moved(usize),
    /// One added after the rest: a spectrum more.
    Added(usize),
    /// The set otherwise: all started again (the instance numbers them by order, and its main one must come first).
    Reset,
}

fn view_change(views: &mut Views, id: u32, v: Option<(crate::ViewSpec, Arc<crate::ViewSink>)>) -> Change {
    let at = views.iter().position(|(k, ..)| *k == id);
    match (at, v) {
        (Some(i), Some((vs, sink))) if Arc::ptr_eq(&views[i].2, &sink) => {
            views[i].1 = vs;
            Change::Moved(i)
        }
        (Some(i), Some((vs, sink))) => {
            views[i] = (id, vs, sink);
            Change::Reset
        }
        (Some(i), None) => {
            views.remove(i);
            if i == views.len() { Change::None } else { Change::Reset }
        }
        (None, Some((vs, sink))) => {
            // (the narrowest first: a pane before the overview, should the instance give one spectrum only)
            let i = views.iter().position(|(_, o, _)| o.span_hz > vs.span_hz).unwrap_or(views.len());
            views.insert(i, (id, vs, sink));
            if i == views.len() - 1 { Change::Added(i) } else { Change::Reset }
        }
        (None, None) => Change::None,
    }
}

fn wait_resume(rx: &Rx<Cmd>, spec: &mut ReceiverSpec, keep: &mut RemoteSettings, views: &mut Views) -> bool {
    loop {
        match rx.recv() {
            Ok(Cmd::Spec(s, k)) => (*spec, *keep) = (*s, k),
            Ok(Cmd::View(k, v)) => {
                view_change(views, k, v);
            }
            Ok(Cmd::Resume) => return true,
            Ok(Cmd::Stop) | Err(_) => return false,
        }
    }
}

/// The instance wants its check done: the link shown, and the instance asked now and then, until someone has done it (here,
/// or for another of the session's receivers on the same instance).
#[allow(clippy::too_many_arguments)]
fn wait_check(
    target: &UbersdrTarget,
    c: ubersdr::HumanChallenge,
    tried: Option<String>,
    ctl: &UbersdrCtl,
    st: &Mutex<UbersdrStatus>,
    rx: &Rx<Cmd>,
    sink: &AudioSink,
    spec: &mut ReceiverSpec,
    keep: &mut RemoteSettings,
    views: &mut Views,
) -> Checked {
    let base = target.url.trim_end_matches('/');
    let life = Duration::from_secs(c.expires_in_s as u64);
    let ends = Instant::now() + life;
    tracing::info!("UberSDR receiver on {base}: waiting for its human check");
    set_status(st, sink, |s| {
        s.phase = Phase::Check;
        s.message = if tried.is_some() {
            "wants its human check again: the last one has run out, or covers no more receivers".into()
        } else {
            "wants a quick human check first".into()
        };
        s.check_url = c.page_url(base);
        s.check_ends_ms = now_ms() + life.as_millis() as i64;
        s.latency_ms = 0;
    });
    let late = || Checked::Over("the human check wasn't done in time: connect again for a new link".into());
    let mut next = Instant::now() + CHECK_POLL;
    loop {
        match rx.recv_deadline(next) {
            Ok(Cmd::Spec(s, k)) => (*spec, *keep) = (*s, k),
            Ok(Cmd::View(k, v)) => {
                view_change(views, k, v);
            }
            Ok(Cmd::Resume) => next = Instant::now(),
            Ok(Cmd::Stop) | Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return Checked::Stop,
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                let have = ctl.pass(base);
                if have.is_some() && have != tried {
                    return Checked::Go;
                }
                match c.ask(base) {
                    Ok(ubersdr::HumanAnswer::Pass { pass, expires_in_s }) => {
                        ctl.keep_pass(base, &pass, expires_in_s);
                        return Checked::Go;
                    }
                    Ok(ubersdr::HumanAnswer::NotNeeded) => return Checked::Go,
                    Ok(ubersdr::HumanAnswer::Expired) => return late(),
                    Err(e @ ubersdr::Error::Refused { .. }) => return Checked::Over(e.to_string()),
                    // (not yet; or the network, which may come back)
                    Ok(ubersdr::HumanAnswer::Pending) | Err(_) => {}
                }
                if Instant::now() >= ends {
                    return late();
                }
                next = Instant::now() + CHECK_POLL;
            }
        }
    }
}

/// The instance's mode for ours (I/Q: 48 kHz where it's allowed, else its standard 12 kHz).
pub fn instance_mode(mode: Mode, iq48: bool) -> &'static str {
    match mode {
        Mode::Usb => "usb",
        Mode::Lsb => "lsb",
        Mode::Cwu => "cwu",
        Mode::Cwl => "cwl",
        Mode::Am => "am",
        Mode::Sam => "sam",
        Mode::Fm => "fm",
        Mode::Iq if iq48 => "iq48",
        Mode::Iq => "iq",
    }
}

/// The tone UberSDR's CW modes put a signal on (Hz): fixed, the signal tuned on frequency and the filter about it.
const THEIR_CW_TONE: f64 = 500.0;

/// The tuning to send for a receiver's settings. CW: tuned off the signal by the difference between their tone and
/// our pitch, so the signal comes out at our pitch (where the peak filter and the decoder listen), the filter moved
/// with it (its edges are by frequency, as ours).
pub fn tuning_of(spec: &ReceiverSpec, iq48: bool) -> ubersdr::Tuning {
    let mode = instance_mode(spec.mode, iq48);
    let shift = match spec.mode {
        Mode::Cwu => THEIR_CW_TONE - spec.cw_pitch_hz,
        Mode::Cwl => spec.cw_pitch_hz - THEIR_CW_TONE,
        _ => 0.0,
    };
    let (lo, hi) = match spec.mode {
        Mode::Cwu | Mode::Cwl => (spec.low_hz - shift, spec.high_hz - shift),
        _ => spec.passband(),
    };
    ubersdr::Tuning {
        frequency_hz: (spec.freq_hz + shift).max(0.0).round() as u64,
        mode: mode.to_string(),
        low_hz: lo.clamp(-12_000.0, 12_000.0).round() as i32,
        high_hz: hi.clamp(-12_000.0, 12_000.0).round() as i32,
    }
}

/// The instance's AGC for ours. It always runs there (its 16-bit audio needs it): Off is its slowest, with our gain
/// setting the level here. The tuning's hang and recovery, when set, over the speed's.
pub fn agc_of(spec: &ReceiverSpec) -> ubersdr::Agc {
    let (hang, rec) = match spec.agc {
        AgcSpeed::Fast => (0.1, 40.0),
        AgcSpeed::Medium => (0.5, 15.0),
        AgcSpeed::Slow => (1.5, 6.0),
        AgcSpeed::Off => (10.0, 1.0),
    };
    let t = spec.agc_tuning;
    let off = spec.agc == AgcSpeed::Off;
    ubersdr::Agc {
        enable: true,
        hang_time: if off { hang } else { t.hang_s.unwrap_or(hang).clamp(0.0, 10.0) },
        recovery_rate: if off { rec } else { t.recovery_db_s.unwrap_or(rec).clamp(1.0, 100.0) },
        threshold: 0.0,
    }
}

#[allow(clippy::too_many_arguments)]
fn session(
    target: &UbersdrTarget,
    last_id: &mut Option<String>,
    spec: &mut ReceiverSpec,
    keep: &mut RemoteSettings,
    views: &mut Views,
    chain: &mut Chain,
    ctl: &UbersdrCtl,
    st: &Mutex<UbersdrStatus>,
    rx: &Rx<Cmd>,
    sink: &AudioSink,
) -> End {
    let net = |e: ubersdr::Error| match e {
        ubersdr::Error::Http(m) | ubersdr::Error::Closed(m) => End::Net(m),
        ubersdr::Error::Protocol(m) => End::Net(m),
        e => End::Final(e.to_string()),
    };
    let base = target.url.trim_end_matches('/').to_string();
    let desc = match ubersdr::describe(&base) {
        Ok(d) => d,
        Err(e) => return net(e),
    };
    set_status(st, sink, |s| s.description = Some(desc.clone()));
    if desc.password_only && target.password.is_none() {
        return End::Final(
            "this receiver accepts only its password's holders: set its password in the UberSDR window".into(),
        );
    }
    let id = last_id.take().unwrap_or_else(ubersdr::new_session_id);
    let pass = ctl.pass(&base);
    let adm = match ubersdr::admit_with_pass(&base, &id, target.password.as_deref(), pass.as_deref()) {
        Ok(a) => a,
        Err(ubersdr::Error::HumanCheck(c)) => return End::Check(c, pass),
        Err(ubersdr::Error::Http(m)) => return End::Net(m),
        Err(e) => return End::Final(e.to_string()),
    };
    if !adm.allowed {
        return End::Final(if adm.reason.is_empty() {
            "the receiver refused the connection".into()
        } else {
            adm.reason
        });
    }
    if desc.human_check {
        *last_id = Some(id.clone());
    }
    let iq48 = adm.bypassed
        || adm.allowed_iq_modes.iter().any(|m| m == "iq48")
        || desc.public_iq_modes.iter().any(|m| m == "iq48");
    // (the range the instance tunes: a frequency outside it would be refused)
    let clamp = |s: &ReceiverSpec| {
        let mut t = tuning_of(s, iq48);
        if desc.max_hz > desc.min_hz {
            t.frequency_hz = (t.frequency_hz as f64).clamp(desc.min_hz, desc.max_hz) as u64;
        }
        t
    };
    let mut sent = clamp(spec);
    let opts = ubersdr::StreamOptions { opus: keep.opus, iq_margin_db: keep.iq_margin_db };
    let mut stream = match ubersdr::AudioStream::open(&base, &id, target.password.as_deref(), &sent, &opts) {
        Ok(s) => s,
        Err(e) => return net(e),
    };
    let mut agc = agc_of(spec);
    if let Err(e) = stream.set_agc(&agc) {
        return net(e);
    }
    // (the squelch is ours, on the SNR each packet carries: the instance's always open)
    if let Err(e) = stream.set_squelch(-999.0, -999.0) {
        return net(e);
    }
    let start = now_ms();
    let ends =
        if adm.max_session_time_s > 0 && !adm.bypassed { start + adm.max_session_time_s as i64 * 1000 } else { 0 };
    let daily_ends = match adm.daily_remaining_s {
        Some(d) if !adm.bypassed && d >= 0 => start + d * 1000,
        _ => 0,
    };
    let idle_limit_ms = adm.session_timeout_s as i64 * 1000;
    // (the last word sent: the instance's idle clock restarts with each)
    let mut said_ms = start;
    let idle_ends = |said: i64| if idle_limit_ms > 0 { said + idle_limit_ms } else { 0 };
    set_status(st, sink, |s| {
        s.phase = Phase::Live;
        s.message.clear();
        s.ends_ms = ends;
        s.bypassed = adm.bypassed;
        s.iq = spec.mode == Mode::Iq;
        s.session_timeout_s = adm.session_timeout_s;
        s.idle_ends_ms = idle_ends(said_ms);
        s.daily_ends_ms = daily_ends;
    });
    // Why the instance closed on us, as far as its limits tell.
    let why_closed = |m: &str, said_ms: i64| -> String {
        let now = now_ms();
        let near = |t: i64| t > 0 && now >= t - 5_000;
        let mins = |ms: i64| ((ms as f64 / 60_000.0).round() as i64).max(1);
        if near(ends) {
            format!("its session time ran out ({} min a session)", mins(ends - start))
        } else if near(daily_ends) {
            "today's time on this receiver is used up".into()
        } else if idle_limit_ms > 0 && now >= said_ms + idle_limit_ms - 5_000 {
            format!("closed for inactivity (its limit: {} min with no word from the listener)", mins(idle_limit_ms))
        } else if m.is_empty() {
            "the receiver closed the connection (its operator, or a limit it didn't say)".into()
        } else {
            format!("the receiver closed the connection: {m}")
        }
    };
    chain.restart();
    // The spectrum, on its own connection (the same session), while a pane shows this receiver.
    let range = (desc.min_hz, desc.max_hz);
    let limit = adm.spectrum_vfos.max(1) as usize;
    let spectra = |views: &Views| -> Vec<SpecWorker> {
        views
            .iter()
            .take(limit)
            .enumerate()
            .map(|(i, (_, vs, vsink))| {
                SpecWorker::start(
                    base.clone(),
                    id.clone(),
                    target.password.clone(),
                    vs.clone(),
                    vsink.clone(),
                    range,
                    i as u32,
                )
            })
            .collect()
    };
    let mut specw = spectra(views);
    let mut pending: Option<ubersdr::Tuning> = None;
    let mut last_tune = Instant::now();
    let mut last_ping = Instant::now();
    let mut last_audio = Instant::now();
    let mut lat_told = 0u32;
    loop {
        // Settings: the latest wins; a retune waits its turn.
        loop {
            match rx.try_recv() {
                Ok(Cmd::Spec(s, k)) => {
                    let was = *keep;
                    *spec = *s;
                    *keep = k;
                    // (Opus or not is the connection's: a new one, now)
                    if k.opus != was.opus {
                        stream.close();
                        return End::Again;
                    }
                    if k.iq_margin_db != was.iq_margin_db {
                        if let Err(e) = stream.set_iq_margin(k.iq_margin_db) {
                            return net(e);
                        }
                        said_ms = now_ms();
                    }
                    let t = clamp(spec);
                    if t != sent {
                        pending = Some(t);
                    }
                    let a = agc_of(spec);
                    if a != agc {
                        if let Err(e) = stream.set_agc(&a) {
                            return net(e);
                        }
                        agc = a;
                        said_ms = now_ms();
                    }
                    set_status(st, sink, |s| s.iq = spec.mode == Mode::Iq);
                }
                Ok(Cmd::View(k, v)) => match view_change(views, k, v) {
                    Change::None => specw.truncate(views.len().min(limit)),
                    // (the same view moved or resized: retuned in place)
                    Change::Moved(i) => {
                        if let Some(w) = specw.get(i) {
                            w.set(views[i].1.clone());
                        }
                    }
                    Change::Added(i) => {
                        if i < limit && specw.len() == i {
                            let (_, vs, vsink) = &views[i];
                            specw.push(SpecWorker::start(
                                base.clone(),
                                id.clone(),
                                target.password.clone(),
                                vs.clone(),
                                vsink.clone(),
                                range,
                                i as u32,
                            ));
                        }
                    }
                    Change::Reset => {
                        // (the old ones closed first: the instance's main spectrum is the one the rest hang on)
                        specw.clear();
                        specw = spectra(views);
                    }
                },
                Ok(Cmd::Resume) => {}
                Ok(Cmd::Stop) | Err(TryRecvError::Disconnected) => {
                    stream.close();
                    return End::Stop;
                }
                Err(TryRecvError::Empty) => break,
            }
        }
        if let Some(t) = pending.take_if(|_| last_tune.elapsed() >= TUNE_GAP) {
            if let Err(e) = stream.tune(&t) {
                return net(e);
            }
            sent = t;
            last_tune = Instant::now();
            said_ms = now_ms();
        }
        if last_ping.elapsed() >= PING && ctl.active_ms.load(Ordering::Relaxed) > said_ms {
            if let Err(e) = stream.ping() {
                return net(e);
            }
            last_ping = Instant::now();
            said_ms = now_ms();
        }
        // (a drag's retunes move it constantly: the page hears of it when it moves 5 s)
        if (st.lock().idle_ends_ms - idle_ends(said_ms)).abs() > 5_000 {
            set_status(st, sink, |s| s.idle_ends_ms = idle_ends(said_ms));
        }
        match stream.next(Duration::from_millis(20)) {
            Ok(Some(ubersdr::Event::Audio(p))) => {
                last_audio = Instant::now();
                let lat = (now_ns().saturating_sub(p.utc_ns) / 1_000_000).min(60_000) as u32;
                {
                    // (smoothed: the meter of a jittery network shouldn't flicker; the page told when it moves 20 ms)
                    let mut s = st.lock();
                    s.latency_ms = if s.latency_ms == 0 { lat } else { (s.latency_ms * 7 + lat) / 8 };
                    if s.latency_ms.abs_diff(lat_told) >= 20 {
                        lat_told = s.latency_ms;
                        sink.info_changed.store(true, Ordering::Release);
                        sink.notify.notify_one();
                    }
                }
                let resume = Duration::from_millis(st.lock().latency_ms as u64 + 300);
                chain.packet(&p, spec, keep.keep_during_tx, ctl.keyed.load(Ordering::Relaxed), resume);
            }
            Ok(Some(_)) | Ok(None) => {}
            Err(ubersdr::Error::Closed(m)) => return End::Final(why_closed(&m, said_ms)),
            Err(e) => return net(e),
        }
        if last_audio.elapsed() > SILENCE {
            return End::Net("no audio from the receiver for 15 s".into());
        }
    }
}

/// The rate the audio goes on at: the subscribed one when it's a whole multiple of the instance's (mono; I/Q as
/// it comes).
fn out_rate(spec: &ReceiverSpec, in_rate: u32, channels: u8) -> u32 {
    if channels == 1 && spec.mode != Mode::Iq && spec.rate > in_rate && spec.rate.is_multiple_of(in_rate) {
        spec.rate
    } else {
        in_rate
    }
}

/// The audio's processing here, after the instance's demodulator (an UberSDR instance's, or a KiwiSDR (Offload) box's
/// web server's).
pub(crate) struct Chain {
    sink: Arc<AudioSink>,
    /// The instance's rate, ours (the subscribed rate, when it's a multiple: Opus wants 48 kHz), and the resampler
    /// between them.
    in_rate: u32,
    rate: u32,
    channels: u8,
    up: Option<nr::Resampler>,
    eq: ParamEq,
    apf: Option<dsp::apf::Apf>,
    gate: dsp::squelch::Gate,
    nr: Option<NrWorker>,
    /// The mute's fade (1 heard, 0 muted), and when the audio may come back after transmitting.
    level: f32,
    hold_until: Option<Instant>,
    tick: u64,
    next_utc: Option<u64>,
    discontinuity: bool,
    /// The OTH radar canceller, while it's on: see `RemoteOthr`.
    othr: Option<RemoteOthr>,
}

/// The OTH radar canceller on audio demodulated elsewhere (`dsp::othr`): its audio mode on the demodulated audio
/// (mono, 8–24 kHz; make-up gain on, as the instance's AGC turned the audio down for the radar), its IQ mode on I/Q.
/// As on a receiver of this server's own, the audio comes that much later, dated as it was received: the canceller's
/// first output (from before its input began) is dropped, and a break in the stream starts it afresh. What comes out
/// goes on in the packets' own lengths (the Opus encoder takes only whole frames), each dated by the packet its first
/// sample went in with.
struct RemoteOthr {
    othr: dsp::othr::Othr,
    quality: dsp::othr::Quality,
    rate: u32,
    channels: u8,
    skip: usize,
    freq_hz: f64,
    /// Cleaned samples (interleaved) not yet sent, the first of them input sample `held_at` (counted per channel from
    /// the first that went in); and the packets that went in: where each began, its time.
    held: Vec<f32>,
    held_at: u64,
    n_in: u64,
    packets: std::collections::VecDeque<(u64, u64)>,
}

impl RemoteOthr {
    fn new(quality: dsp::othr::Quality, rate: u32, channels: u8, freq_hz: f64) -> RemoteOthr {
        let othr = if channels == 2 {
            dsp::othr::Othr::iq(rate as f32, quality)
        } else {
            let mut o = dsp::othr::Othr::audio(rate as f32, quality);
            o.set_makeup(true);
            o
        };
        RemoteOthr {
            skip: othr.latency(),
            othr,
            quality,
            rate,
            channels,
            freq_hz,
            held: Vec::new(),
            held_at: 0,
            n_in: 0,
            packets: Default::default(),
        }
    }

    /// A packet (interleaved when stereo, first sample at `utc_ns`) in: as much cleaned audio as it, with the time
    /// its first sample was received, once that much has come out.
    fn packet(&mut self, x: &[f32], utc_ns: u64) -> Option<(Vec<f32>, u64)> {
        let ch = self.channels as usize;
        self.packets.push_back((self.n_in, utc_ns));
        self.n_in += (x.len() / ch) as u64;
        let y = self.process(x);
        self.held.extend_from_slice(&y);
        if self.held.len() < x.len() || x.is_empty() {
            return None;
        }
        let out: Vec<f32> = self.held.drain(..x.len()).collect();
        let at = self.held_at;
        self.held_at += (x.len() / ch) as u64;
        // (the packet it went in with: the last to begin at or before it; those wholly before it forgotten)
        while self.packets.len() > 1 && self.packets[1].0 <= at {
            self.packets.pop_front();
        }
        let (start, t) = self.packets[0];
        Some((out, t + (at - start) * 1_000_000_000 / self.rate as u64))
    }

    /// Samples (interleaved when stereo) through it: what comes out after the first `latency` (dropped).
    fn process(&mut self, x: &[f32]) -> Vec<f32> {
        let out = if self.channels == 2 {
            let (i, q): (Vec<f32>, Vec<f32>) = x.as_chunks::<2>().0.iter().map(|&[a, b]| (a, b)).unzip();
            let (mut oi, mut oq) = (vec![0f32; i.len()], vec![0f32; i.len()]);
            self.othr.process_iq(&i, &q, &mut oi, &mut oq);
            oi.iter().zip(&oq).flat_map(|(&a, &b)| [a, b]).collect::<Vec<f32>>()
        } else {
            let mut y = vec![0f32; x.len()];
            self.othr.process_audio(x, &mut y);
            y
        };
        let k = (self.skip * self.channels as usize).min(out.len());
        self.skip -= k / self.channels as usize;
        out[k..].to_vec()
    }

    fn status(&self, freq_hz: f64) -> crate::receivers::OthrStatus {
        let (pin, pout) = self.othr.powers();
        crate::receivers::OthrStatus {
            on: true,
            delay_s: self.othr.latency() as f32 / self.rate as f32,
            slice_hz: if self.channels == 2 { self.rate as f32 } else { 0.0 },
            radars: self
                .othr
                .radars()
                .iter()
                .map(|r| crate::receivers::OthrRadar {
                    rate_hz: r.rate_hz,
                    centre_hz: freq_hz + r.centre_hz as f64,
                    width_hz: r.width_hz,
                    score: r.score,
                    locked_s: r.locked_s,
                })
                .collect(),
            removed_db: if pin > 0.0 && pout > 0.0 { 10.0 * (pin / pout).log10() } else { 0.0 },
        }
    }
}

impl Chain {
    pub(crate) fn new(sink: Arc<AudioSink>) -> Chain {
        Chain {
            sink,
            in_rate: 0,
            rate: 0,
            channels: 0,
            up: None,
            eq: ParamEq::new(12_000.0, 1),
            apf: None,
            gate: Default::default(),
            nr: None,
            level: 1.0,
            hold_until: None,
            tick: 0,
            next_utc: None,
            discontinuity: true,
            othr: None,
        }
    }

    /// A new stream: what follows isn't continuous with what came before.
    pub(crate) fn restart(&mut self) {
        self.discontinuity = true;
        self.next_utc = None;
        self.gate.reset();
        self.othr = None;
    }

    fn configure(&mut self, spec: &ReceiverSpec, in_rate: u32, channels: u8) {
        let rate = out_rate(spec, in_rate, channels);
        if rate != self.rate || in_rate != self.in_rate || channels != self.channels {
            self.in_rate = in_rate;
            self.up = (rate != in_rate).then(|| {
                nr::Resampler::new((rate / in_rate) as usize, 1, 8, in_rate as f64, 0.45 * in_rate as f64, 8.0)
            });
            self.rate = rate;
            self.channels = channels;
            self.eq = ParamEq::new(rate as f64, channels as usize);
            self.apf = None;
            self.nr = None;
            self.discontinuity = true;
        }
        let bands = if spec.eq_graphic {
            dsp::eq::graphic(&spec.eq.iter().map(|b| b.gain_db).collect::<Vec<_>>())
        } else {
            spec.eq.clone()
        };
        self.eq.set(spec.eq_on, &bands);
        let cw = matches!(spec.mode, Mode::Cwu | Mode::Cwl);
        match (cw && spec.apf.is_some(), self.apf.is_some()) {
            (true, false) => self.apf = Some(dsp::apf::Apf::new(rate as f32)),
            (false, true) => self.apf = None,
            _ => {}
        }
        // NR: on mono audio, a new worker for a new model or rate; the strength just updates.
        let want = if channels == 1 { nr_model(spec) } else { None };
        match (want, self.nr.as_ref()) {
            (None, Some(_)) => {
                self.nr = None;
                self.discontinuity = true;
            }
            (Some((m, s)), Some(w)) if w.model == m && w.rate == rate => {
                w.strength.store(s.to_bits(), Ordering::Relaxed)
            }
            (Some((m, s)), _) => {
                self.nr = Some(NrWorker::start(m, rate, s, self.sink.clone()));
                self.discontinuity = true;
            }
            (None, None) => {}
        }
    }

    pub(crate) fn packet(
        &mut self,
        p: &ubersdr::Packet,
        spec: &ReceiverSpec,
        keep: bool,
        keyed: bool,
        resume: Duration,
    ) {
        if p.rate == 0 || p.channels == 0 || p.samples.is_empty() {
            return;
        }
        self.configure(spec, p.rate, p.channels);
        let per_ch = p.samples.len() / p.channels as usize;
        let dur_ns = per_ch as u64 * 1_000_000_000 / p.rate as u64;
        // A gap in the instance's time (a lost packet, a stall) is a discontinuity, as a radio's dropped block is.
        if self.next_utc.is_some_and(|n| p.utc_ns.abs_diff(n) > dur_ns / 2) {
            self.discontinuity = true;
            self.othr = None;
        }
        self.next_utc = Some(p.utc_ns + dur_ns);
        // The OTH radar canceller, ahead of everything here: its output dated as it was received.
        let mut utc_ns = p.utc_ns;
        let cleaned;
        let fits = p.channels == 1 || (p.channels == 2 && spec.mode == Mode::Iq);
        let input: &[f32] = match spec.othr.filter(|_| fits) {
            Some(o) => {
                if self
                    .othr
                    .as_ref()
                    .is_none_or(|x| x.quality != o.quality || x.rate != p.rate || x.channels != p.channels)
                {
                    self.othr = Some(RemoteOthr::new(o.quality, p.rate, p.channels, spec.freq_hz));
                    self.discontinuity = true;
                }
                let x = self.othr.as_mut().unwrap();
                // (a retune: its trackers start again, the signal in its delay line keeping its radar's comb)
                if x.freq_hz != spec.freq_hz {
                    x.freq_hz = spec.freq_hz;
                    x.othr.reset();
                }
                let out = x.packet(&p.samples, p.utc_ns);
                *self.sink.othr.lock() = x.status(spec.freq_hz);
                let Some((out, at)) = out else { return };
                cleaned = out;
                utc_ns = at;
                &cleaned
            }
            None => {
                if self.othr.take().is_some() {
                    self.discontinuity = true;
                    *self.sink.othr.lock() = Default::default();
                }
                &p.samples
            }
        };
        let per_ch = input.len() / p.channels as usize;
        let mut audio = match self.up.as_mut() {
            Some(u) => {
                let mut out = Vec::with_capacity(input.len() * (self.rate / self.in_rate) as usize);
                u.process(input, &mut out);
                out
            }
            None => input.to_vec(),
        };
        let rate = self.rate;
        for v in audio.iter_mut() {
            if !v.is_finite() {
                *v = 0.0;
            }
        }
        // Signal and SNR: the instance's measure of the passband (its dBFS reads as dBm: its S9 is −73).
        let signal_db = p.power_dbfs.unwrap_or(f32::NAN);
        let snr_db = match (p.power_dbfs, p.noise_dbfs) {
            (Some(s), Some(n)) => s - n,
            _ => f32::NAN,
        };
        let dt = per_ch as f32 / p.rate as f32;
        let open =
            if spec.mode == Mode::Iq { true } else { self.gate.update(snr_db, spec.squelch, spec.squelch_hang_s, dt) };
        if spec.mode != Mode::Iq {
            self.eq.process(&mut audio);
            if spec.agc == AgcSpeed::Off {
                let g = 10f32.powf(spec.gain_db / 20.0);
                audio.iter_mut().for_each(|v| *v *= g);
            }
            if let (Some(a), Some((width, cut))) = (self.apf.as_mut(), spec.apf) {
                a.configure(spec.cw_pitch_hz as f32, width, cut);
                a.process(&mut audio);
            }
        }
        // While transmitting: muted unless it's to be heard, and back only once the instance's delay has passed
        // (the end of our own signal, on its way back, isn't heard).
        if keyed {
            self.hold_until = Some(Instant::now() + resume);
        }
        let held = self.hold_until.is_some_and(|t| Instant::now() < t);
        let mute = !keep && (keyed || held);
        let target = if mute { 0.0 } else { 1.0 };
        if self.level != target || target == 0.0 {
            let n = audio.len().max(1) as f32;
            let from = self.level;
            for (i, s) in audio.iter_mut().enumerate() {
                *s *= from + (target - from) * (i as f32 + 1.0) / n;
            }
            self.level = target;
        }
        let frame = AudioFrame {
            binaural: false,
            tick: self.tick,
            utc_ns: Some(utc_ns),
            rate,
            channels: p.channels,
            samples: audio,
            discontinuity: std::mem::take(&mut self.discontinuity),
            signal_db,
            nr_load: f32::NAN,
            snr_db,
            carrier_hz: f32::NAN,
            carrier_db: f32::NAN,
            open,
            adaptive: None,
        };
        self.tick += per_ch as u64 * (76_800_000 / p.rate as u64);
        match self.nr.as_ref() {
            Some(w) => {
                if !w.push(frame) {
                    self.discontinuity = true;
                }
            }
            None => deliver(&self.sink, frame),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    fn view(center_hz: f64, span_hz: f64, width_px: u32) -> crate::ViewSpec {
        crate::ViewSpec { center_hz, span_hz, width_px, line_rate: 10, peak: false, allow_ddc: true }
    }

    #[test]
    fn bins_on_pixels() {
        // Bins as wide as pixels, aligned: each pixel its bin.
        let db: Vec<f32> = (0..8).map(|i| i as f32).collect();
        let (first, hzpp, px) = bins_to_pixels(&view(1000.0, 800.0, 8), 1050.0, 100.0, &db);
        assert_eq!((first, hzpp), (650.0, 100.0));
        assert_eq!(px, db);
        // Four bins a pixel: the strongest.
        let db = [1.0, 5.0, 2.0, 0.0, -3.0, -1.0, -2.0, -9.0];
        let (_, _, px) = bins_to_pixels(&view(1000.0, 800.0, 2), 1050.0, 100.0, &db);
        assert_eq!(px, vec![5.0, -1.0]);
        // Pixels narrower than bins: the bin each falls in.
        let (_, _, px) =
            bins_to_pixels(&view(1000.0, 800.0, 16), 1050.0, 100.0, &(0..8).map(|i| i as f32).collect::<Vec<_>>());
        assert_eq!(px, vec![0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 5.0, 5.0, 6.0, 6.0, 7.0, 7.0]);
        // A view past the frame's edge: no bin there.
        let (_, _, px) =
            bins_to_pixels(&view(1400.0, 800.0, 8), 1050.0, 100.0, &(0..8).map(|i| i as f32).collect::<Vec<_>>());
        assert_eq!(px, vec![4.0, 5.0, 6.0, 7.0, NO_BIN_DB, NO_BIN_DB, NO_BIN_DB, NO_BIN_DB]);
    }

    #[test]
    fn views_in_spectrum_order() {
        let sink = || crate::ViewSink::new(Arc::new(tokio::sync::Notify::new()));
        let (a, b, c) = (sink(), sink(), sink());
        let mut vs: Views = Vec::new();
        // A pane, then the overview after it: a spectrum more.
        assert_eq!(view_change(&mut vs, 1, Some((view(7e6, 100e3, 900), a.clone()))), Change::Added(0));
        assert_eq!(view_change(&mut vs, 2, Some((view(15e6, 30e6, 900), b.clone()))), Change::Added(1));
        // Moved: in place.
        assert_eq!(view_change(&mut vs, 1, Some((view(7.1e6, 100e3, 900), a.clone()))), Change::Moved(0));
        // A narrower one goes first: all again.
        assert_eq!(view_change(&mut vs, 3, Some((view(7e6, 10e3, 900), c.clone()))), Change::Reset);
        assert_eq!(vs.iter().map(|v| v.0).collect::<Vec<_>>(), vec![3, 1, 2]);
        // The last one gone: nothing else; another: all again.
        assert_eq!(view_change(&mut vs, 2, None), Change::None);
        assert_eq!(view_change(&mut vs, 3, None), Change::Reset);
        assert_eq!(view_change(&mut vs, 9, None), Change::None);
    }

    #[test]
    fn frames_averaged_in_power() {
        let mut a = FrameAvg::default();
        assert!(a.take().is_none());
        a.add(1e6, 100.0, &[-100.0, -60.0], false);
        a.add(1e6, 100.0, &[-100.0, -70.0], false);
        let (c, bw, db) = a.take().unwrap();
        assert_eq!((c, bw), (1e6, 100.0));
        assert!((db[0] + 100.0).abs() < 1e-4);
        // (the mean of 1e-6 and 1e-7 W: -62.6 dB)
        assert!((db[1] + 62.596).abs() < 1e-3, "{}", db[1]);
        assert!(a.take().is_none());
        // Peak: the strongest; another geometry starts again.
        a.add(1e6, 100.0, &[-90.0, -80.0], true);
        a.add(1e6, 100.0, &[-95.0, -70.0], true);
        assert_eq!(a.take().unwrap().2, vec![-90.0, -70.0]);
        a.add(1e6, 100.0, &[-90.0, -80.0], false);
        a.add(2e6, 100.0, &[-50.0, -50.0], false);
        let (c, _, db) = a.take().unwrap();
        assert_eq!((c, db), (2e6, vec![-50.0, -50.0]));
    }

    #[test]
    fn bin_widths_cover_the_view() {
        for (want, got) in [
            (0.2, 0.5),
            (0.5, 0.5),
            (0.6, 1.0),
            (250.0, 300.0),
            (1465.0, 2000.0),
            (5000.0, 5000.0),
            (6000.0, 7500.0),
            (14648.4375, 14648.4375),
        ] {
            assert_eq!(bin_bw_covering(want), got, "{want}");
            // (each one the instance keeps as asked)
            assert_eq!(ubersdr::snap_bin_bw(got), got, "{got}");
        }
    }

    #[test]
    fn spectrum_asked_within_range() {
        // The full span on a 0-30 MHz instance: its middle.
        let (c, _) = spectrum_ask(&view(19.2e6, 38.4e6, 1024), 2048.0, (0.0, 30e6));
        assert_eq!(c, 15_000_000);
        // A narrow view near the bottom edge: kept within it.
        let (c, _) = spectrum_ask(&view(10e3, 100e3, 1024), 2048.0, (10e3, 30e6));
        assert_eq!(c, 60_000);
        let (c, _) = spectrum_ask(&view(14.074e6, 48e3, 1024), 2048.0, (10e3, 30e6));
        assert_eq!(c, 14_074_000);
    }

    fn spec(mode: Mode) -> ReceiverSpec {
        let (low_hz, high_hz) = mode.default_passband();
        ReceiverSpec {
            freq_hz: 7_074_000.0,
            mode,
            low_hz,
            high_hz,
            cw_pitch_hz: 600.0,
            agc: AgcSpeed::Medium,
            agc_tuning: Default::default(),
            eq_on: false,
            eq_graphic: false,
            eq: vec![],
            gain_db: 0.0,
            rate: 12_000,
            nr: None,
            raw: false,
            squelch: None,
            squelch_hang_s: 0.0,
            nb: None,
            notches: vec![],
            anf: false,
            apf: None,
            sam_sideband: 0,
            binaural: false,
            ctcss_hz: 0.0,
            adaptive: None,
            diversity: None,
            othr: None,
        }
    }

    #[test]
    fn the_radar_canceller_runs_on_audio_demodulated_elsewhere() {
        // An instance's 12 kHz USB audio: a 40 Hz radar sweeping 300..2700 Hz over a station's tone (1013 Hz, not a
        // multiple of the sweep rate), 20 ms packets. With the canceller: the radar locked and taken out, the audio
        // dated as it was received (0.54 s behind, after a gap that long) in whole packets, the radar's rate reported.
        let run = |othr: bool| {
            let sink = AudioSink::new(Arc::new(tokio::sync::Notify::new()));
            let mut chain = Chain::new(sink.clone());
            let mut s = spec(Mode::Usb);
            s.agc = AgcSpeed::Off;
            s.othr = othr.then_some(crate::receivers::OthrSpec { quality: dsp::othr::Quality::Best });
            let (rate, per) = (12_000u32, 240usize);
            let t0 = 1_800_000_000_000_000_000u64;
            let mut frames = Vec::new();
            for k in 0..(8 * 50) {
                let samples: Vec<f32> = (0..per)
                    .map(|j| {
                        let t = (k * per + j) as f64 / rate as f64;
                        let u = (t % 0.025) / 0.025;
                        let radar = 0.3 * (TAU * (300.0 * u * 0.025 + 0.5 * 2400.0 * u * u * 0.025) + 0.4).cos();
                        (radar + 0.05 * (TAU * 1013.0 * t).sin()) as f32
                    })
                    .collect();
                let p = ubersdr::Packet {
                    utc_ns: t0 + (k * per) as u64 * 1_000_000_000 / rate as u64,
                    rate,
                    channels: 1,
                    samples,
                    power_dbfs: None,
                    noise_dbfs: None,
                };
                chain.packet(&p, &s, true, false, Duration::ZERO);
                frames.extend(sink.frames.lock().drain(..));
            }
            (frames, sink.othr.lock().clone(), t0)
        };
        let snr = |frames: &[AudioFrame]| {
            let x: Vec<f32> = frames.iter().flat_map(|f| f.samples.iter().copied()).collect();
            let x = &x[x.len() - 24_000..];
            let (mut c, mut s) = (0f64, 0f64);
            for (i, &v) in x.iter().enumerate() {
                let ph = TAU * 1013.0 * i as f64 / 12_000.0;
                c += v as f64 * ph.cos();
                s += v as f64 * ph.sin();
            }
            let n = x.len() as f64;
            let tone = 2.0 * (c * c + s * s) / (n * n);
            let total = x.iter().map(|&v| v as f64 * v as f64).sum::<f64>() / n;
            10.0 * (tone / (total - tone)).log10()
        };
        let (off, st_off, _) = run(false);
        let (on, st, t0) = run(true);
        assert!(!st_off.on);
        let (before, after) = (snr(&off), snr(&on));
        assert!(before < -10.0 && after > before + 15.0, "{before:.1} dB → {after:.1} dB");
        assert!(st.on && st.radars.len() == 1 && (st.radars[0].rate_hz - 40.0).abs() < 0.05, "{st:?}");
        assert!((st.delay_s - 0.54).abs() < 0.01, "{st:?}");
        // (the first frame's audio is the first sample that went in, 0.54 s of packets later; then on 20 ms apart)
        let first = on[0].utc_ns.unwrap();
        assert!(first.abs_diff(t0) < 100_000, "{}", first as i64 - t0 as i64);
        assert!(on[1..].windows(2).all(|w| w[1].utc_ns.unwrap().abs_diff(w[0].utc_ns.unwrap() + 20_000_000) < 100_000));
        assert!(off.len() - on.len() >= 26 && off.len() - on.len() <= 28, "{} {}", off.len(), on.len());
        // (in the packets' own lengths: the Opus encoder takes only whole frames)
        assert!(
            on.iter().all(|f| f.samples.len() == 240),
            "{:?}",
            on.iter().map(|f| f.samples.len()).collect::<Vec<_>>()
        );
    }

    #[test]
    fn modes_and_tuning() {
        let t = tuning_of(&spec(Mode::Usb), false);
        assert_eq!((t.frequency_hz, t.mode.as_str(), t.low_hz, t.high_hz), (7_074_000, "usb", 100, 2900));
        // CW: their 500 Hz tone made our 600 Hz pitch (a signal on the dial heard at 600 Hz), the filter about it.
        let t = tuning_of(&spec(Mode::Cwu), false);
        assert_eq!((t.frequency_hz, t.mode.as_str(), t.low_hz, t.high_hz), (7_073_900, "cwu", -150, 350));
        let t = tuning_of(&spec(Mode::Cwl), false);
        assert_eq!((t.frequency_hz, t.mode.as_str(), t.low_hz, t.high_hz), (7_074_100, "cwl", -350, 150));
        // I/Q: 48 kHz only where allowed; the passband limited to what the instance takes.
        assert_eq!(tuning_of(&spec(Mode::Iq), true).mode, "iq48");
        assert_eq!(tuning_of(&spec(Mode::Iq), false).mode, "iq");
        let t = tuning_of(&spec(Mode::Iq), false);
        assert!(t.low_hz >= -12_000 && t.high_hz <= 12_000);
    }

    #[test]
    fn agc_always_runs_there() {
        let mut s = spec(Mode::Usb);
        assert_eq!(agc_of(&s), ubersdr::Agc { enable: true, hang_time: 0.5, recovery_rate: 15.0, threshold: 0.0 });
        s.agc = AgcSpeed::Off;
        assert!(agc_of(&s).enable && agc_of(&s).recovery_rate == 1.0);
        s.agc = AgcSpeed::Fast;
        s.agc_tuning.hang_s = Some(30.0);
        assert_eq!(agc_of(&s).hang_time, 10.0);
    }

    fn packet(utc_ns: u64, v: f32) -> ubersdr::Packet {
        ubersdr::Packet {
            utc_ns,
            rate: 12_000,
            channels: 1,
            samples: vec![v; 240],
            power_dbfs: Some(-80.0),
            noise_dbfs: Some(-100.0),
        }
    }

    #[test]
    fn frames_carry_the_instance_s_time_and_meters() {
        let sink = AudioSink::new(Arc::new(tokio::sync::Notify::new()));
        let mut c = Chain::new(sink.clone());
        let s = spec(Mode::Usb);
        c.packet(&packet(1_000_000_000, 0.1), &s, false, false, Duration::ZERO);
        c.packet(&packet(1_020_000_000, 0.1), &s, false, false, Duration::ZERO);
        // (a packet lost: the next is a discontinuity)
        c.packet(&packet(1_060_000_000, 0.1), &s, false, false, Duration::ZERO);
        let f: Vec<AudioFrame> = sink.frames.lock().drain(..).collect();
        assert_eq!(f.len(), 3);
        assert_eq!(f[0].utc_ns, Some(1_000_000_000));
        assert_eq!((f[0].signal_db, f[0].snr_db), (-80.0, 20.0));
        assert!(f[0].discontinuity && !f[1].discontinuity && f[2].discontinuity);
        assert_eq!(f[1].tick - f[0].tick, 240 * 6400);
    }

    #[test]
    fn muted_while_transmitting_and_held_for_the_delay() {
        let sink = AudioSink::new(Arc::new(tokio::sync::Notify::new()));
        let mut c = Chain::new(sink.clone());
        let s = spec(Mode::Usb);
        let hold = Duration::from_millis(200);
        c.packet(&packet(0, 0.5), &s, false, true, hold);
        c.packet(&packet(20_000_000, 0.5), &s, false, true, hold);
        // TX over: still held (its tail on its way back)
        c.packet(&packet(40_000_000, 0.5), &s, false, false, hold);
        let f: Vec<AudioFrame> = sink.frames.lock().drain(..).collect();
        assert!(f[1].samples.iter().all(|&v| v == 0.0) && f[2].samples.iter().all(|&v| v == 0.0));
        std::thread::sleep(hold);
        c.packet(&packet(60_000_000, 0.5), &s, false, false, hold);
        let f: Vec<AudioFrame> = sink.frames.lock().drain(..).collect();
        assert!(*f[0].samples.last().unwrap() > 0.49);
        // "Keep audio during TX": heard throughout.
        let mut c = Chain::new(sink.clone());
        c.packet(&packet(0, 0.5), &s, true, true, hold);
        let f: Vec<AudioFrame> = sink.frames.lock().drain(..).collect();
        assert!(f[0].samples.iter().all(|&v| v == 0.5));
    }

    #[test]
    fn the_squelch_is_ours_on_the_packet_s_snr() {
        let sink = AudioSink::new(Arc::new(tokio::sync::Notify::new()));
        let mut c = Chain::new(sink.clone());
        let mut s = spec(Mode::Usb);
        s.squelch = Some(30.0);
        c.packet(&packet(0, 0.5), &s, false, false, Duration::ZERO);
        let f: Vec<AudioFrame> = sink.frames.lock().drain(..).collect();
        assert!(!f[0].open);
        s.squelch = Some(10.0);
        c.packet(&packet(20_000_000, 0.5), &s, false, false, Duration::ZERO);
        let f: Vec<AudioFrame> = sink.frames.lock().drain(..).collect();
        assert!(f[0].open);
    }
}

/// The instance's spectrum drawn in a view: its own thread and connection (the receiver's session), the bins put on
/// the view's pixels (the strongest bin each pixel covers), at the view's line rate. Dropped: it closes.
struct SpecWorker {
    tx: Sender<Option<crate::ViewSpec>>,
}

impl Drop for SpecWorker {
    fn drop(&mut self) {
        let _ = self.tx.send(None);
    }
}

/// Bins the instance sends a line when it doesn't say (its config says).
const GUESS_BINS: f64 = 2048.0;
/// Frames summed between two lines: power (or the strongest, `peak`), started again on another geometry.
#[derive(Default)]
pub struct FrameAvg {
    center_hz: f64,
    bin_bw_hz: f64,
    sum: Vec<f64>,
    n: u32,
    peak: bool,
}

impl FrameAvg {
    pub fn add(&mut self, center_hz: f64, bin_bw_hz: f64, db: &[f32], peak: bool) {
        if self.n == 0
            || center_hz != self.center_hz
            || bin_bw_hz != self.bin_bw_hz
            || db.len() != self.sum.len()
            || peak != self.peak
        {
            (self.center_hz, self.bin_bw_hz, self.peak, self.n) = (center_hz, bin_bw_hz, peak, 0);
            self.sum.clear();
            self.sum.resize(db.len(), if peak { f64::NEG_INFINITY } else { 0.0 });
        }
        for (s, &x) in self.sum.iter_mut().zip(db) {
            if peak {
                *s = s.max(x as f64);
            } else {
                *s += 10f64.powf(x as f64 / 10.0);
            }
        }
        self.n += 1;
    }

    /// The average (centre, bin width, dB a bin) since the last; None: no frame came.
    pub fn take(&mut self) -> Option<(f64, f64, Vec<f32>)> {
        if self.n == 0 {
            return None;
        }
        let n = self.n as f64;
        let db = self
            .sum
            .iter()
            .map(|&s| if self.peak { s as f32 } else { (10.0 * (s / n).max(1e-30).log10()) as f32 })
            .collect();
        self.n = 0;
        Some((self.center_hz, self.bin_bw_hz, db))
    }
}

/// A pixel no bin covers.
const NO_BIN_DB: f32 = -160.0;

impl SpecWorker {
    fn start(
        base: String,
        sid: String,
        password: Option<String>,
        spec: crate::ViewSpec,
        sink: Arc<crate::ViewSink>,
        range: (f64, f64),
        vfo: u32,
    ) -> SpecWorker {
        let (tx, rx) = crossbeam_channel::unbounded();
        let _ = std::thread::Builder::new()
            .name("ubersdr-spectrum".into())
            .spawn(move || spectrum_loop(base, sid, password, spec, sink, range, vfo, rx));
        SpecWorker { tx }
    }

    fn set(&self, spec: crate::ViewSpec) {
        let _ = self.tx.send(Some(spec));
    }
}

/// What to ask the instance for a view: its centre (within the instance's range) and bin width.
pub fn spectrum_ask(v: &crate::ViewSpec, bins: f64, range: (f64, f64)) -> (u64, f64) {
    let (lo, hi) = if range.1 > range.0 { range } else { (0.0, 30e6) };
    let span = v.span_hz.min(hi - lo).max(1e3);
    let center = v.center_hz.clamp(lo + span / 2.0, (hi - span / 2.0).max(lo + span / 2.0));
    (center.round() as u64, bin_bw_covering(span / bins.max(1.0)))
}

/// The narrowest bin width the instance gives that's at least `hz` (its frame then covers the view): its fixed steps,
/// and anything from 7.5 kHz up as asked.
pub fn bin_bw_covering(hz: f64) -> f64 {
    const STEPS: [f64; 14] = [0.5, 1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 300.0, 500.0, 1000.0, 2000.0, 5000.0];
    STEPS.iter().copied().find(|s| *s >= hz).unwrap_or(hz.max(7500.0))
}

/// A frame's bins on a view's pixels: the strongest bin over each pixel's span (a pixel narrower than a bin takes the
/// bin it falls in); outside the frame, `NO_BIN_DB`.
pub fn bins_to_pixels(v: &crate::ViewSpec, center_hz: f64, bin_bw_hz: f64, db: &[f32]) -> (f64, f64, Vec<f32>) {
    let w = v.width_px.max(1) as usize;
    let hzpp = v.span_hz / w as f64;
    let lo = v.center_hz - v.span_hz / 2.0;
    let n = db.len();
    // (bin i is centred on center + (i - n/2) bins)
    let first_bin_lo = center_hz - bin_bw_hz * (n as f64 / 2.0 + 0.5);
    let mut px = vec![NO_BIN_DB; w];
    if n == 0 || bin_bw_hz <= 0.0 {
        return (lo + hzpp / 2.0, hzpp, px);
    }
    for (i, out) in px.iter_mut().enumerate() {
        let a = (lo + i as f64 * hzpp - first_bin_lo) / bin_bw_hz;
        let b = (lo + (i + 1) as f64 * hzpp - first_bin_lo) / bin_bw_hz;
        let (ka, kb) = (a.floor() as i64, (b.ceil() as i64 - 1).max(a.floor() as i64));
        if kb < 0 || ka >= n as i64 {
            continue;
        }
        let mut m = f32::NEG_INFINITY;
        for k in ka.max(0)..=kb.min(n as i64 - 1) {
            let x = db[k as usize];
            if x.is_finite() && x > m {
                m = x;
            }
        }
        if m.is_finite() {
            *out = m;
        }
    }
    (lo + hzpp / 2.0, hzpp, px)
}

#[allow(clippy::too_many_arguments)]
fn spectrum_loop(
    base: String,
    sid: String,
    password: Option<String>,
    mut spec: crate::ViewSpec,
    sink: Arc<crate::ViewSink>,
    range: (f64, f64),
    vfo: u32,
    rx: Rx<Option<crate::ViewSpec>>,
) {
    let mut bins = GUESS_BINS;
    let mut tries = 0u32;
    // (another spectrum than the main one: after the main one is up, which it needs)
    if vfo > 0 {
        match rx.recv_timeout(Duration::from_millis(1500)) {
            Ok(Some(v)) => spec = v,
            Ok(None) | Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return,
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
        }
    }
    'connect: loop {
        let (c, bw) = spectrum_ask(&spec, bins, range);
        let mut s = match ubersdr::SpectrumStream::open_vfo(&base, &sid, password.as_deref(), c, bw, vfo) {
            Ok(s) => s,
            Err(e) => {
                tracing::info!("UberSDR spectrum from {base}: {e}");
                tries += 1;
                if tries > 5 {
                    return;
                }
                match rx.recv_timeout(Duration::from_secs(2 * tries as u64)) {
                    Ok(Some(v)) => spec = v,
                    Ok(None) | Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return,
                    Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                }
                continue 'connect;
            }
        };
        let mut asked = (c, bw);
        let mut last_line = Instant::now() - Duration::from_secs(1);
        // (zooms at most one a TUNE_GAP: the instance limits commands)
        let mut last_zoom = Instant::now();
        // Every frame between two lines averaged, as the radio's views do (the strongest, with Peak).
        let mut acc = FrameAvg::default();
        let mut ticks = 0u64;
        loop {
            // A new geometry: asked for once it settles a moment (a drag's last).
            loop {
                match rx.try_recv() {
                    Ok(Some(v)) => spec = v,
                    Ok(None) | Err(TryRecvError::Disconnected) => {
                        s.close();
                        return;
                    }
                    Err(TryRecvError::Empty) => break,
                }
            }
            let want = spectrum_ask(&spec, bins, range);
            if want != asked && last_zoom.elapsed() >= TUNE_GAP {
                if s.zoom(want.0, want.1).is_err() {
                    continue 'connect;
                }
                asked = want;
                last_zoom = Instant::now();
            }
            match s.next(Duration::from_millis(50)) {
                Ok(Some(ubersdr::SpectrumEvent::Config { bin_count, .. })) if bin_count > 0 => {
                    tries = 0;
                    bins = bin_count as f64;
                }
                Ok(Some(ubersdr::SpectrumEvent::Frame(f))) => {
                    tries = 0;
                    acc.add(f.center_hz, f.bin_bw_hz, &f.db, spec.peak);
                    let every = Duration::from_millis(1000 / spec.line_rate.clamp(1, 30) as u64);
                    if last_line.elapsed() + Duration::from_millis(5) < every {
                        continue;
                    }
                    last_line = Instant::now();
                    ticks += 1;
                    let Some((center_hz, bin_bw_hz, db)) = acc.take() else { continue };
                    let f = ubersdr::SpectrumFrame { center_hz, bin_bw_hz, db, ..f };
                    let (first, hzpp, px) = bins_to_pixels(&spec, f.center_hz, f.bin_bw_hz, &f.db);
                    let info = crate::ViewInfo {
                        source: wire::pb::SpectrumSource::Ubersdr as i32,
                        window: None,
                        first_px_hz: first,
                        hz_per_px: hzpp,
                        rbw_hz: f.bin_bw_hz,
                        line_rate: spec.line_rate.clamp(1, 30),
                    };
                    {
                        let mut cur = sink.info.lock();
                        if *cur != info {
                            *cur = info.clone();
                            sink.info_changed.store(true, Ordering::Release);
                        }
                    }
                    *sink.line.lock() = Some(Arc::new(wire::spectrum::Line {
                        source: wire::pb::SpectrumSource::Ubersdr as u8,
                        first_px_hz: first,
                        hz_per_px: hzpp,
                        frames: 1,
                        tick: ticks,
                        window: None,
                        windows_stitched: 0,
                        lna_db: 0,
                        rx_filter: 0,
                        flags: 0,
                        db: px,
                    }));
                    sink.notify.notify_one();
                }
                Ok(_) => {}
                Err(e) => {
                    tracing::info!("UberSDR spectrum from {base}: {e}");
                    tries += 1;
                    if tries > 5 {
                        return;
                    }
                    std::thread::sleep(Duration::from_secs(2));
                    continue 'connect;
                }
            }
        }
    }
}

#[cfg(test)]
mod check_tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::AtomicU32;

    const SECRET: &str = "c2VjcmV0c2VjcmV0c2VjcmV0";
    const PASS: &str = "cGFzc3Bhc3NwYXNzcGFzc3Bhc3M";

    /// An instance with the check on, as far as `/connection`: with a good pass it says it's full, which ends it.
    #[derive(Default)]
    struct Fake {
        done: AtomicBool,
        /// What it says of a check once it's done (default: the pass).
        gone: AtomicBool,
        /// It lets everyone in, and drops the audio socket at once; says it has no check.
        drops: AtomicBool,
        unchecked: AtomicBool,
        asked: AtomicU32,
        bodies: Mutex<Vec<String>>,
    }

    fn fake() -> (Arc<Fake>, String) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let f = Arc::new(Fake::default());
        let me = f.clone();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(mut s) = s else { return };
                let mut b = Vec::new();
                let mut part = [0u8; 4096];
                let (head, body) = loop {
                    let n = s.read(&mut part).unwrap_or(0);
                    b.extend_from_slice(&part[..n]);
                    let t = String::from_utf8_lossy(&b).to_string();
                    if let Some((h, r)) = t.split_once("\r\n\r\n") {
                        let len = h
                            .to_lowercase()
                            .split("content-length: ")
                            .nth(1)
                            .map_or(0, |v| v.split("\r\n").next().unwrap().trim().parse::<usize>().unwrap());
                        if r.len() >= len {
                            break (h.to_string(), r.to_string());
                        }
                    }
                    if n == 0 {
                        break (t, String::new());
                    }
                };
                let challenge = format!(
                    r#"{{"allowed":false,"reason":"Please use a web browser","code":"human_check_required","human_challenge":{{"secret":"{SECRET}","challenge":"Y2hhbGxlbmdlY2hhbGxlbmdl","expires_in":3600}}}}"#
                );
                if head.contains("/ws?") {
                    continue;
                }
                let (code, out) = if head.contains("/api/description") && me.unchecked.load(Ordering::Relaxed) {
                    (200, r#"{"receiver":{"name":"X"},"default_frequency":7100000,"default_mode":"lsb"}"#.to_string())
                } else if head.contains("/api/description") {
                    (200, r#"{"receiver":{"name":"X"},"default_frequency":7100000,"default_mode":"lsb","human_check":true}"#.to_string())
                } else if head.contains("/api/human/verify") {
                    assert!(body.contains(SECRET));
                    if me.gone.load(Ordering::Relaxed) {
                        (410, r#"{"error":"expired"}"#.into())
                    } else if me.done.load(Ordering::Relaxed) {
                        (200, format!(r#"{{"pass":"{PASS}","expires_in":86400}}"#))
                    } else {
                        (202, r#"{"pending":true}"#.into())
                    }
                } else {
                    me.asked.fetch_add(1, Ordering::Relaxed);
                    me.bodies.lock().push(body.clone());
                    if me.drops.load(Ordering::Relaxed) {
                        (200, r#"{"allowed":true}"#.into())
                    } else if body.contains(PASS) {
                        (503, r#"{"allowed":false,"reason":"Maximum unique users reached (20 of 20)"}"#.into())
                    } else {
                        (403, challenge)
                    }
                };
                let _ =
                    write!(s, "HTTP/1.1 {code} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}", out.len());
            }
        });
        (f, base)
    }

    fn spec(freq_hz: f64, mode: Mode, rate: u32) -> ReceiverSpec {
        let (low_hz, high_hz) = mode.default_passband();
        ReceiverSpec {
            freq_hz,
            mode,
            low_hz,
            high_hz,
            cw_pitch_hz: 600.0,
            agc: AgcSpeed::Off,
            agc_tuning: Default::default(),
            eq_on: false,
            eq_graphic: false,
            eq: vec![],
            gain_db: 0.0,
            rate,
            nr: None,
            raw: false,
            squelch: None,
            squelch_hang_s: 0.5,
            nb: None,
            notches: vec![],
            anf: false,
            apf: None,
            sam_sideband: 0,
            binaural: false,
            ctcss_hz: 0.0,
            adaptive: None,
            diversity: None,
            othr: None,
        }
    }

    fn start(base: &str, ctl: &Arc<UbersdrCtl>) -> UbersdrRx {
        let target = UbersdrTarget { instance_id: 0, label: "X".into(), url: base.into(), password: None };
        let sink = AudioSink::new(Arc::new(tokio::sync::Notify::new()));
        UbersdrRx::start(target, spec(7.1e6, Mode::Lsb, 12_000), RemoteSettings::default(), sink, ctl.clone())
    }

    fn until(rx: &UbersdrRx, phase: Phase) -> UbersdrStatus {
        let end = Instant::now() + Duration::from_secs(12);
        loop {
            let s = rx.status.lock().clone();
            if s.phase == phase {
                return s;
            }
            assert!(Instant::now() < end, "still {s:?}, not {phase:?}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn a_check_is_waited_for_and_its_pass_used_by_all_the_sessions_receivers() {
        let (f, base) = fake();
        let ctl = Arc::new(UbersdrCtl::default());
        let (a, b) = (start(&base, &ctl), start(&base, &ctl));
        for r in [&a, &b] {
            let s = until(r, Phase::Check);
            assert_eq!(s.check_url, format!("{base}/human?c=Y2hhbGxlbmdlY2hhbGxlbmdl"));
            assert!(s.check_ends_ms > now_ms() + 3_500_000 && !format!("{s:?}").contains(SECRET));
        }
        // (nobody there yet: it isn't asked for a place again meanwhile, each such ask being counted there)
        std::thread::sleep(Duration::from_millis(4500));
        assert_eq!(f.asked.load(Ordering::Relaxed), 2);
        f.done.store(true, Ordering::Relaxed);
        for r in [&a, &b] {
            let s = until(r, Phase::Ended);
            assert_eq!(s.message, "the receiver is full (20 of 20 users)", "let past the check");
            assert!(s.check_url.is_empty());
        }
        // Another later: with the pass from the start.
        let c = start(&base, &ctl);
        until(&c, Phase::Ended);
        assert!(f.bodies.lock().last().unwrap().contains(PASS));
        assert_eq!(f.asked.load(Ordering::Relaxed), 5);
        // Another session: its own check.
        let d = start(&base, &Arc::new(UbersdrCtl::default()));
        until(&d, Phase::Check);
    }

    #[test]
    fn a_check_not_done_in_time_ends_it_and_resume_gives_another() {
        let (f, base) = fake();
        let rx = start(&base, &Arc::new(UbersdrCtl::default()));
        until(&rx, Phase::Check);
        f.gone.store(true, Ordering::Relaxed);
        assert!(until(&rx, Phase::Ended).message.contains("wasn't done in time"));
        rx.resume();
        until(&rx, Phase::Check);
    }

    /// Its place there kept over a dropped connection (its pass may have run out meanwhile); a new one each time where
    /// there's no check, as before.
    #[test]
    fn a_dropped_connection_comes_back_as_the_same_listener_where_theres_a_check() {
        for checked in [true, false] {
            let (f, base) = fake();
            f.drops.store(true, Ordering::Relaxed);
            f.unchecked.store(!checked, Ordering::Relaxed);
            let rx = start(&base, &Arc::new(UbersdrCtl::default()));
            until(&rx, Phase::Retrying);
            rx.resume();
            let end = Instant::now() + Duration::from_secs(10);
            while f.asked.load(Ordering::Relaxed) < 2 {
                assert!(Instant::now() < end, "it didn't come back");
                std::thread::sleep(Duration::from_millis(20));
            }
            let b = f.bodies.lock();
            assert_eq!(b[0] == b[1], checked, "{b:?}");
        }
    }
}
