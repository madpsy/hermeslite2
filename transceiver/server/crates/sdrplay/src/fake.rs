//! A pretend SDRplay API in this process, ported from ubersdr-skimmer's `tests/fake_sdrplay.h`: its devices as a
//! test lists them, its service answering or not, a version to give; once started (Init) each tuner streams tones
//! (absolute frequencies; those its filter would take) at its format's rate, in real time, in 1008-sample callbacks with their sample numbers;
//! its gain said in GainChange events (and the samples that much louder or quieter), overloads said and their
//! acknowledgements counted, the device taken away (DeviceRemoved), stalls and lost samples, and every Update kept.
//! Its gain as the API's: `gainVals.curr` 100 dB less the IF gain reduction and 6 dB an LNA state, set at Init and
//! by an Update of Tuner_Gr, the change marked (`grChanged`) in the next callback and the samples that many dB
//! louder from there (against the gain at Init); a retune (Tuner_Frf) marked (`rfChanged`) likewise. A low IF the
//! API does not down-convert (an ADC rate and IF that do not go together) gives the ADC's rate with Q all zero, as
//! the API does.

use crate::api::Api;
use crate::ffi::{self, CallbackFnsT, DevParamsT, DeviceParamsT, DeviceT, ErrT, HANDLE, RxChannelParamsT};
use parking_lot::Mutex;
use std::ffi::{c_uint, c_void};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering::Relaxed};
use std::time::Instant;

/// A device the pretend API lists.
#[derive(Clone, Debug)]
pub struct FakeDevice {
    pub serial: String,
    pub hw: u8,
    /// An RSPduo's free tuners (`sdrplay_api_Tuner_*`).
    pub tuner: ffi::TunerSelectT,
    /// An RSPduo's modes (`sdrplay_api_RspDuoMode_*` bits).
    pub duo_modes: ffi::RspDuoModeT,
    /// An RSPduo's master's ADC rate (a slave's).
    pub duo_fs: f64,
}

impl FakeDevice {
    pub fn new(serial: &str, hw: u8) -> FakeDevice {
        FakeDevice { serial: serial.into(), hw, tuner: ffi::TUNER_A, duo_modes: 0, duo_fs: 0.0 }
    }
    /// An RSPduo with both tuners free.
    pub fn duo(serial: &str) -> FakeDevice {
        FakeDevice {
            serial: serial.into(),
            hw: ffi::RSPDUO_ID,
            tuner: ffi::TUNER_BOTH,
            duo_modes: ffi::RSPDUO_MODE_SINGLE_TUNER | ffi::RSPDUO_MODE_DUAL_TUNER | ffi::RSPDUO_MODE_MASTER,
            duo_fs: 0.0,
        }
    }
}

/// The test's world.
#[derive(Default)]
pub struct World {
    pub devices: Vec<FakeDevice>,
    pub open_error: ErrT,
    pub version_error: ErrT,
    pub select_error: ErrT,
    pub init_error: ErrT,
    /// Update fails with this for any reason in the mask.
    pub update_error: Option<(ffi::ReasonT, ErrT)>,
    /// A gain Update takes this long (an RSPduo's in dual-tuner mode takes about a second).
    pub gain_update_delay: Option<std::time::Duration>,
    pub version: f32,
    /// Hz and amplitude (of full scale).
    pub tones: Vec<(f64, f64)>,
    /// Each tuner's antenna, by tuner (1, 2): the tones' phase (radians) and scale there, and noise of its own (each
    /// part's amplitude, uniform; 0: none). Unset: alike, no noise.
    pub antennas: Option<[(f64, f64, f64); 2]>,
    /// Each Update: tuner, reasons, the second word.
    pub updates: Vec<(ffi::TunerSelectT, ffi::ReasonT, ffi::ReasonExt1T)>,
    pub selected: Option<DeviceT>,
    pub inits: u32,
    pub releases: u32,
}

struct Params {
    params: DeviceParamsT,
    dev: DevParamsT,
    a: RxChannelParamsT,
    b: RxChannelParamsT,
}

/// The pretend API ([`Api`]): give it to [`crate::Sdrplay::with_api`].
pub struct Fake {
    pub world: Mutex<World>,
    pub opens: AtomicI32,
    pub closes: AtomicI32,
    pub acks: AtomicI32,
    /// Updates made from inside one of the client's callbacks (the real API's callback thread, which in dual-tuner
    /// mode an Update can hold for a second, or until the service gives up on it).
    pub updates_in_callback: AtomicI32,
    p: *mut Params,
    cb: Mutex<(CallbackFnsT, usize)>,
    dual: AtomicBool,
    slave_fs: Mutex<f64>,
    running: Arc<AtomicBool>,
    stall: AtomicBool,
    skip: AtomicU64,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
    // Per tuner: the frequency it is at, its level against Init's gain, the marks for the next callback.
    rf: Mutex<[f64; 2]>,
    level: Mutex<[f64; 2]>,
    init_gain: Mutex<[f64; 2]>,
    gr_flag: [AtomicBool; 2],
    rf_flag: [AtomicBool; 2],
}

// The parameters are written by the client under its own lock, as the API's are.
unsafe impl Send for Fake {}
unsafe impl Sync for Fake {}

impl Drop for Fake {
    fn drop(&mut self) {
        self.stop_stream();
        unsafe { drop(Box::from_raw(self.p)) };
    }
}

impl Fake {
    pub fn new() -> Arc<Fake> {
        let p = Box::into_raw(Box::new(Params {
            params: DeviceParamsT {
                devParams: std::ptr::null_mut(),
                rxChannelA: std::ptr::null_mut(),
                rxChannelB: std::ptr::null_mut(),
            },
            dev: DevParamsT::default(),
            a: RxChannelParamsT::default(),
            b: RxChannelParamsT::default(),
        }));
        Arc::new(Fake {
            world: Mutex::new(World { version: 3.15, ..Default::default() }),
            opens: AtomicI32::new(0),
            closes: AtomicI32::new(0),
            acks: AtomicI32::new(0),
            updates_in_callback: AtomicI32::new(0),
            p,
            cb: Mutex::new((CallbackFnsT::default(), 0)),
            dual: AtomicBool::new(false),
            slave_fs: Mutex::new(0.0),
            running: Arc::new(AtomicBool::new(false)),
            stall: AtomicBool::new(false),
            skip: AtomicU64::new(0),
            thread: Mutex::new(None),
            rf: Mutex::new([0.0; 2]),
            level: Mutex::new([1.0; 2]),
            init_gain: Mutex::new([0.0; 2]),
            gr_flag: [AtomicBool::new(false), AtomicBool::new(false)],
            rf_flag: [AtomicBool::new(false), AtomicBool::new(false)],
        })
    }

    pub fn add(&self, d: FakeDevice) {
        self.world.lock().devices.push(d);
    }

    /// The gain the API would say for a channel's settings.
    pub fn gain_of(ch: &RxChannelParamsT) -> f64 {
        100.0 - ch.tunerParams.gain.gRdB as f64 - 6.0 * ch.tunerParams.gain.LNAstate as f64
    }

    /// The client's channel and device parameters as they are now.
    pub fn channel_a(&self) -> RxChannelParamsT {
        unsafe { (*self.p).a }
    }
    pub fn channel_b(&self) -> RxChannelParamsT {
        unsafe { (*self.p).b }
    }
    pub fn dev_params(&self) -> DevParamsT {
        unsafe { (*self.p).dev }
    }
    pub fn streaming(&self) -> bool {
        self.running.load(Relaxed)
    }
    pub fn updates(&self) -> Vec<(ffi::TunerSelectT, ffi::ReasonT, ffi::ReasonExt1T)> {
        self.world.lock().updates.clone()
    }

    fn event(&self, id: ffi::EventT, tuner: ffi::TunerSelectT, mut p: ffi::EventParamsT) {
        let (cb, ctx) = *self.cb.lock();
        if let Some(f) = cb.EventCbFn {
            let _in = InCallback::enter();
            unsafe { f(id, tuner, &mut p, ctx as *mut c_void) };
        }
    }

    /// The ADC overloaded (or no longer).
    pub fn overload(&self, tuner: ffi::TunerSelectT, detected: bool) {
        let mut p = ffi::EventParamsT::default();
        p.powerOverloadParams.powerOverloadChangeType =
            if detected { ffi::OVERLOAD_DETECTED } else { ffi::OVERLOAD_CORRECTED };
        self.event(ffi::EVENT_POWER_OVERLOAD_CHANGE, tuner, p);
    }

    /// The device taken away: said, and its stream stopped.
    pub fn remove(&self) {
        self.event(ffi::EVENT_DEVICE_REMOVED, ffi::TUNER_A, ffi::EventParamsT::default());
        self.stop_stream();
    }

    /// The API's own AGC stepping: a GainChange event, the samples unmarked (as the API does).
    pub fn agc_step(&self, tuner: ffi::TunerSelectT, gr: u32, curr: f64) {
        let mut p = ffi::EventParamsT::default();
        p.gainParams = ffi::GainCbParamT { gRdB: gr, lnaGRdB: 0, currGain: curr };
        self.event(ffi::EVENT_GAIN_CHANGE, tuner, p);
    }

    /// Stops sending (a stalled USB), not stopping; the sample numbers run on.
    pub fn stall(&self, s: bool) {
        self.stall.store(s, Relaxed);
    }

    /// The next callback's sample number `n` further on: `n` samples lost.
    pub fn lose(&self, n: u64) {
        self.skip.store(n, Relaxed);
    }

    fn stop_stream(&self) {
        self.running.store(false, Relaxed);
        if let Some(h) = self.thread.lock().take()
            && h.thread().id() != std::thread::current().id()
        {
            let _ = h.join();
        }
    }

    /// The rate a channel's settings give, as the API does, and whether it is down-converted.
    fn rate_of(ch: &RxChannelParamsT, fs: f64) -> (f64, bool) {
        match ch.tunerParams.ifType {
            ffi::IF_ZERO => (fs, true),
            ffi::IF_1_620 if fs == 6e6 => (2e6, true),
            ffi::IF_2_048 if fs == 8e6 => (2e6, true),
            _ => (fs, false),
        }
    }

    fn stream(self: Arc<Self>) {
        struct T {
            k: usize,
            fs_ok: bool,
            rate: f64,
            n: u64,
            fn_: ffi::StreamCallback,
            first: bool,
        }
        let (cb, ctx) = *self.cb.lock();
        let p = unsafe { &*self.p };
        let dual = self.dual.load(Relaxed);
        let slave_fs = *self.slave_fs.lock();
        let fs = if dual {
            6e6
        } else if slave_fs > 0.0 {
            slave_fs
        } else {
            p.dev.fsFreq.fsHz
        };
        let mut ts = Vec::new();
        if dual {
            let (ra, oka) = Self::rate_of(&p.a, fs);
            let (rb, okb) = Self::rate_of(&p.b, fs);
            ts.push(T { k: 0, fs_ok: oka, rate: ra, n: 0, fn_: cb.StreamACbFn.unwrap(), first: true });
            ts.push(T { k: 1, fs_ok: okb, rate: rb, n: 0, fn_: cb.StreamBCbFn.unwrap(), first: true });
        } else {
            let k = if p.params.rxChannelA.is_null() { 1 } else { 0 };
            let (r, ok) = Self::rate_of(if k == 0 { &p.a } else { &p.b }, fs);
            ts.push(T { k, fs_ok: ok, rate: r, n: 0, fn_: cb.StreamACbFn.unwrap(), first: true });
        }
        const SPP: usize = 1008;
        let mut xi = vec![0i16; SPP];
        let mut xq = vec![0i16; SPP];
        let mut seeds = [0x9E37_79B9_7F4A_7C15u64, 0xD1B5_4A32_D192_ED03];
        let t0 = Instant::now();
        while self.running.load(Relaxed) {
            let now = t0.elapsed().as_secs_f64();
            let mut sent = false;
            for t in ts.iter_mut() {
                while (t.n as f64) < now * t.rate && self.running.load(Relaxed) {
                    if self.stall.load(Relaxed) {
                        t.n += SPP as u64;
                        continue;
                    }
                    t.n += self.skip.swap(0, Relaxed);
                    let tones = self.world.lock().tones.clone();
                    let rf = self.rf.lock()[t.k];
                    let level = self.level.lock()[t.k];
                    let gr = self.gr_flag[t.k].swap(false, Relaxed);
                    let rfc = self.rf_flag[t.k].swap(false, Relaxed);
                    let (ph0, scale, noise) = self.world.lock().antennas.map_or((0.0, 1.0, 0.0), |a| a[t.k]);
                    let seed = &mut seeds[t.k];
                    let mut u = move || {
                        *seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                        ((*seed >> 11) as f64 / (1u64 << 53) as f64) - 0.5
                    };
                    for k in 0..SPP {
                        let tt = (t.n + k as u64) as f64 / t.rate;
                        let (mut re, mut im) = (0.0, 0.0);
                        for &(f, a) in tones.iter().filter(|(f, _)| (f - rf).abs() < 0.45 * t.rate) {
                            // (each tuner's mixer starting at phase 0 with its stream: both alike in dual-tuner mode)
                            let ph = 2.0 * std::f64::consts::PI * ((f - rf) * tt).fract() + ph0;
                            re += a * scale * level * ph.cos();
                            im += a * scale * level * ph.sin();
                        }
                        if noise > 0.0 {
                            re += 2.0 * noise * level * u();
                            im += 2.0 * noise * level * u();
                        }
                        xi[k] = (re.clamp(-1.0, 1.0) * 32767.0).round() as i16;
                        xq[k] = if t.fs_ok { (im.clamp(-1.0, 1.0) * 32767.0).round() as i16 } else { 0 };
                    }
                    let mut prm = ffi::StreamCbParamsT {
                        firstSampleNum: t.n as u32,
                        grChanged: gr as i32,
                        rfChanged: rfc as i32,
                        fsChanged: 0,
                        numSamples: SPP as c_uint,
                    };
                    let reset = std::mem::replace(&mut t.first, false) as c_uint;
                    unsafe {
                        let _in = InCallback::enter();
                        (t.fn_)(xi.as_mut_ptr(), xq.as_mut_ptr(), &mut prm, SPP as c_uint, reset, ctx as *mut c_void)
                    };
                    t.n += SPP as u64;
                    sent = true;
                }
            }
            if !sent {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        }
    }

    fn channel_index(&self, t: ffi::TunerSelectT) -> usize {
        if t == ffi::TUNER_B { 1 } else { 0 }
    }
}

impl Api for Arc<Fake> {
    fn location(&self) -> String {
        "(the tests' pretend API)".into()
    }
    unsafe fn open(&self) -> ErrT {
        self.opens.fetch_add(1, Relaxed);
        self.world.lock().open_error
    }
    unsafe fn close(&self) -> ErrT {
        self.closes.fetch_add(1, Relaxed);
        ffi::SUCCESS
    }
    unsafe fn api_version(&self, v: *mut f32) -> ErrT {
        let w = self.world.lock();
        unsafe { *v = w.version };
        w.version_error
    }
    unsafe fn lock_device_api(&self) -> ErrT {
        ffi::SUCCESS
    }
    unsafe fn unlock_device_api(&self) -> ErrT {
        ffi::SUCCESS
    }
    unsafe fn get_devices(&self, d: *mut DeviceT, n: *mut c_uint, max: c_uint) -> ErrT {
        let w = self.world.lock();
        unsafe { *n = 0 };
        for x in &w.devices {
            if unsafe { *n } >= max {
                break;
            }
            let mut o =
                DeviceT { hwVer: x.hw, tuner: x.tuner, rspDuoMode: x.duo_modes, valid: 1, ..Default::default() };
            o.rspDuoSampleFreq = x.duo_fs;
            o.set_serial(&x.serial);
            unsafe {
                *d.add(*n as usize) = o;
                *n += 1;
            }
        }
        ffi::SUCCESS
    }
    unsafe fn select_device(&self, d: *mut DeviceT) -> ErrT {
        let mut w = self.world.lock();
        if w.select_error != ffi::SUCCESS {
            return w.select_error;
        }
        let d = unsafe { &mut *d };
        d.dev = Arc::as_ptr(self) as HANDLE;
        w.selected = Some(*d);
        let duo = d.hwVer == ffi::RSPDUO_ID;
        self.dual.store(duo && d.rspDuoMode == ffi::RSPDUO_MODE_DUAL_TUNER, Relaxed);
        let slave = duo && d.rspDuoMode == ffi::RSPDUO_MODE_SLAVE;
        *self.slave_fs.lock() = if slave { d.rspDuoSampleFreq } else { 0.0 };
        // As the API does: defaults; channel B only for the RSPduo's tuner B or both; no device parameters for a
        // slave.
        let p = unsafe { &mut *self.p };
        p.dev = DevParamsT::default();
        p.dev.fsFreq.fsHz = 2e6;
        p.a = RxChannelParamsT::default();
        p.b = RxChannelParamsT::default();
        p.params.devParams = if slave { std::ptr::null_mut() } else { &mut p.dev };
        p.params.rxChannelA = if !duo || d.tuner & ffi::TUNER_A != 0 { &mut p.a } else { std::ptr::null_mut() };
        p.params.rxChannelB = if duo && d.tuner & ffi::TUNER_B != 0 { &mut p.b } else { std::ptr::null_mut() };
        ffi::SUCCESS
    }
    unsafe fn release_device(&self, _d: *mut DeviceT) -> ErrT {
        let mut w = self.world.lock();
        w.releases += 1;
        w.selected = None;
        ffi::SUCCESS
    }
    fn error_string(&self, e: ErrT) -> Option<String> {
        Some(
            if e == ffi::SERVICE_NOT_RESPONDING { "sdrplay_api_ServiceNotResponding" } else { "sdrplay_api_Fail" }
                .into(),
        )
    }
    unsafe fn get_device_params(&self, _dev: HANDLE, p: *mut *mut DeviceParamsT) -> ErrT {
        unsafe { *p = &mut (*self.p).params };
        ffi::SUCCESS
    }
    unsafe fn init(&self, _dev: HANDLE, cb: *mut CallbackFnsT, ctx: *mut c_void) -> ErrT {
        {
            let mut w = self.world.lock();
            w.inits += 1;
            if w.init_error != ffi::SUCCESS {
                return w.init_error;
            }
        }
        *self.cb.lock() = (unsafe { *cb }, ctx as usize);
        let p = unsafe { &mut *self.p };
        let dual = self.dual.load(Relaxed);
        // As the API does in dual-tuner mode: B given A's settings.
        if dual {
            p.b = p.a;
        }
        for ch in [&mut p.a, &mut p.b] {
            ch.tunerParams.gain.gainVals.curr = Fake::gain_of(ch) as f32;
        }
        *self.init_gain.lock() = [Fake::gain_of(&p.a), Fake::gain_of(&p.b)];
        *self.level.lock() = [1.0, 1.0];
        *self.rf.lock() = [p.a.tunerParams.rfFreq.rfHz, p.b.tunerParams.rfFreq.rfHz];
        for k in 0..2 {
            let present = if k == 0 { !p.params.rxChannelA.is_null() } else { !p.params.rxChannelB.is_null() };
            if !present {
                continue;
            }
            let ch = if k == 0 { &p.a } else { &p.b };
            let mut e = ffi::EventParamsT::default();
            e.gainParams =
                ffi::GainCbParamT { gRdB: ch.tunerParams.gain.gRdB as u32, lnaGRdB: 0, currGain: Fake::gain_of(ch) };
            self.event(ffi::EVENT_GAIN_CHANGE, if k == 0 { ffi::TUNER_A } else { ffi::TUNER_B }, e);
        }
        self.running.store(true, Relaxed);
        let me = self.clone();
        *self.thread.lock() = Some(std::thread::spawn(move || me.stream()));
        ffi::SUCCESS
    }
    unsafe fn uninit(&self, _dev: HANDLE) -> ErrT {
        self.stop_stream();
        // (The API says an overload corrected at every Uninit.)
        self.overload(ffi::TUNER_A, false);
        ffi::SUCCESS
    }
    unsafe fn update(&self, _dev: HANDLE, t: ffi::TunerSelectT, r: ffi::ReasonT, x: ffi::ReasonExt1T) -> ErrT {
        if InCallback::now() {
            self.updates_in_callback.fetch_add(1, Relaxed);
        }
        if r & ffi::UPDATE_CTRL_OVERLOAD_MSG_ACK != 0 {
            self.acks.fetch_add(1, Relaxed);
        }
        {
            let mut w = self.world.lock();
            w.updates.push((t, r, x));
            if let Some((mask, e)) = w.update_error
                && r & mask != 0
            {
                return e;
            }
        }
        let delay = self.world.lock().gain_update_delay;
        if let Some(d) = delay
            && r & ffi::UPDATE_TUNER_GR != 0
        {
            std::thread::sleep(d);
        }
        if !self.running.load(Relaxed) {
            return ffi::SUCCESS;
        }
        // Channel B is tuner B's (a single tuner B's too); the stream is the one there is, but dual.
        let k = self.channel_index(t);
        let p = unsafe { &mut *self.p };
        let stream = if self.dual.load(Relaxed) { k } else { 0 };
        let ch = if k == 0 { &mut p.a } else { &mut p.b };
        if r & ffi::UPDATE_TUNER_FRF != 0 {
            self.rf.lock()[stream] = ch.tunerParams.rfFreq.rfHz;
            self.rf_flag[stream].store(true, Relaxed);
        }
        if r & (ffi::UPDATE_TUNER_GR | ffi::UPDATE_TUNER_FRF) != 0 {
            let g = Fake::gain_of(ch);
            ch.tunerParams.gain.gainVals.curr = g as f32;
            if r & ffi::UPDATE_TUNER_GR != 0 {
                let init = self.init_gain.lock()[k];
                self.level.lock()[stream] = 10f64.powf((g - init) / 20.0);
                self.gr_flag[stream].store(true, Relaxed);
            }
            let mut e = ffi::EventParamsT::default();
            e.gainParams = ffi::GainCbParamT { gRdB: ch.tunerParams.gain.gRdB as u32, lnaGRdB: 0, currGain: g };
            self.event(ffi::EVENT_GAIN_CHANGE, t, e);
        }
        ffi::SUCCESS
    }
}

thread_local! {
    static IN_CALLBACK: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// While the client's callback runs on this thread.
struct InCallback;

impl InCallback {
    fn enter() -> InCallback {
        IN_CALLBACK.with(|c| c.set(c.get() + 1));
        InCallback
    }
    fn now() -> bool {
        IN_CALLBACK.with(|c| c.get() > 0)
    }
}

impl Drop for InCallback {
    fn drop(&mut self) {
        IN_CALLBACK.with(|c| c.set(c.get() - 1));
    }
}
