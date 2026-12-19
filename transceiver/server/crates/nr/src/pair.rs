//! Two threads for one stream's network: the caller and a helper of its own, joined stage by stage (`join` runs one
//! half here and the other on the helper, and returns when both are done). A Raspberry Pi 4's core can't run the
//! voice model in real time by itself; two can.
//!
//! The helper spins a little before it sleeps, as the caller does waiting for it: a hop's stages come a fraction of a
//! millisecond apart, and waking a sleeping thread costs about as long as a stage's half. It takes the caller's
//! floating-point mode (denormals flushed) for each half, so the halves compute exactly as the caller would.

use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle, Thread};
use std::time::{Duration, Instant};

const IDLE: u8 = 0;
const POSTED: u8 = 1;
const DONE: u8 = 2;
const QUIT: u8 = 3;

/// How long a waiting side spins before it sleeps.
const SPIN: Duration = Duration::from_micros(200);

struct Shared {
    state: AtomicU8,
    /// The half to run: `call(data)`, `call` an `unsafe fn(*mut ())` (as usize), `data` the closure's slot.
    call: AtomicUsize,
    data: AtomicUsize,
    /// The caller's floating-point control register.
    fp: AtomicU64,
    /// Who to wake when the half is done.
    waiter: Mutex<Option<Thread>>,
    panicked: AtomicBool,
}

pub(crate) struct Pair {
    shared: Arc<Shared>,
    helper: JoinHandle<()>,
}

/// Runs the closure in `slot` (an `Option<B>`), once.
unsafe fn call<B: FnOnce()>(slot: *mut ()) {
    // SAFETY: `join` passes its own `Option<B>`, alive until the half is done.
    let b = unsafe { (*(slot as *mut Option<B>)).take() };
    if let Some(b) = b {
        b();
    }
}

/// Until `done()`: spinning, then sleeping (woken by an unpark, or each millisecond to look again).
fn wait(done: impl Fn() -> bool) {
    let t0 = Instant::now();
    while !done() {
        if t0.elapsed() < SPIN {
            std::hint::spin_loop();
        } else {
            thread::park_timeout(Duration::from_millis(1));
        }
    }
}

impl Pair {
    /// None if no thread can be made (then the caller does both halves itself).
    pub(crate) fn new() -> Option<Pair> {
        let shared = Arc::new(Shared {
            state: AtomicU8::new(IDLE),
            call: AtomicUsize::new(0),
            data: AtomicUsize::new(0),
            fp: AtomicU64::new(fp_get()),
            waiter: Mutex::new(None),
            panicked: AtomicBool::new(false),
        });
        let sh = shared.clone();
        let helper = thread::Builder::new().name("nr-helper".into()).spawn(move || helper(&sh)).ok()?;
        Some(Pair { shared, helper })
    }

    /// `a` here and `b` on the helper, at once; back when both are done. A panic in either comes back here (after the
    /// other half has finished: `b` may borrow from the caller).
    pub(crate) fn join<A: FnOnce(), B: FnOnce() + Send>(&self, a: A, b: B) {
        let sh = &*self.shared;
        let mut slot = Some(b);
        *sh.waiter.lock().unwrap_or_else(|e| e.into_inner()) = Some(thread::current());
        sh.fp.store(fp_get(), Relaxed);
        sh.data.store(&mut slot as *mut Option<B> as usize, Relaxed);
        sh.call.store(call::<B> as unsafe fn(*mut ()) as usize, Relaxed);
        sh.state.store(POSTED, Release);
        self.helper.thread().unpark();
        let here = catch_unwind(AssertUnwindSafe(a));
        wait(|| sh.state.load(Acquire) == DONE);
        sh.state.store(IDLE, Relaxed);
        if let Err(p) = here {
            resume_unwind(p);
        }
        if sh.panicked.swap(false, Relaxed) {
            panic!("the NR's helper thread panicked");
        }
    }
}

impl Drop for Pair {
    fn drop(&mut self) {
        // (no half is out: `join` waits for its own)
        self.shared.state.store(QUIT, Release);
        self.helper.thread().unpark();
    }
}

fn helper(sh: &Shared) {
    loop {
        wait(|| matches!(sh.state.load(Acquire), POSTED | QUIT));
        if sh.state.load(Acquire) == QUIT {
            return;
        }
        let fp = sh.fp.load(Relaxed);
        if fp_get() != fp {
            fp_set(fp);
        }
        // SAFETY: `join` stored a `call::<B>` and its own slot for it before posting, and waits for DONE.
        let (f, data) = unsafe {
            (std::mem::transmute::<usize, unsafe fn(*mut ())>(sh.call.load(Relaxed)), sh.data.load(Relaxed) as *mut ())
        };
        // SAFETY: as above.
        if catch_unwind(AssertUnwindSafe(|| unsafe { f(data) })).is_err() {
            sh.panicked.store(true, Relaxed);
        }
        let waiter = sh.waiter.lock().unwrap_or_else(|e| e.into_inner()).clone();
        sh.state.store(DONE, Release);
        if let Some(t) = waiter {
            t.unpark();
        }
    }
}

/// The floating-point control register (FPCR on aarch64, MXCSR on x86-64).
fn fp_get() -> u64 {
    #[cfg(target_arch = "aarch64")]
    {
        let v: u64;
        // SAFETY: reads FPCR.
        unsafe { std::arch::asm!("mrs {}, fpcr", out(reg) v, options(nomem, nostack, preserves_flags)) };
        v
    }
    #[cfg(target_arch = "x86_64")]
    {
        let mut v: u32 = 0;
        // SAFETY: stores MXCSR into `v`.
        unsafe { std::arch::asm!("stmxcsr [{}]", in(reg) &mut v, options(nostack, preserves_flags)) };
        v as u64
    }
    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
    0
}

fn fp_set(v: u64) {
    #[cfg(target_arch = "aarch64")]
    // SAFETY: writes FPCR with a value read from another thread's.
    unsafe {
        std::arch::asm!("msr fpcr, {}", in(reg) v, options(nomem, nostack, preserves_flags))
    };
    #[cfg(target_arch = "x86_64")]
    {
        let v = v as u32;
        // SAFETY: loads MXCSR with a value read from another thread's.
        unsafe { std::arch::asm!("ldmxcsr [{}]", in(reg) &v, options(nostack, preserves_flags)) };
    }
    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
    let _ = v;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_halves_run_and_borrows_come_back() {
        let p = Pair::new().unwrap();
        let (mut a, mut b) = (vec![0u32; 1000], vec![0u32; 1000]);
        for round in 0..2000u32 {
            p.join(|| a.iter_mut().for_each(|v| *v += round), || b.iter_mut().for_each(|v| *v += 2 * round));
        }
        let s: u32 = (0..2000).sum();
        assert!(a.iter().all(|&v| v == s) && b.iter().all(|&v| v == 2 * s));
    }

    #[test]
    fn a_panic_on_the_helper_comes_back_to_the_caller() {
        let p = Pair::new().unwrap();
        let r = catch_unwind(AssertUnwindSafe(|| p.join(|| (), || panic!("half"))));
        assert!(r.is_err());
        // and it still works after
        let mut x = 0;
        p.join(|| (), || x = 5);
        assert_eq!(x, 5);
    }

    #[test]
    fn the_helper_takes_the_callers_floating_point_mode() {
        let p = Pair::new().unwrap();
        let mine = fp_get();
        let mut theirs = 0;
        p.join(|| (), || theirs = fp_get());
        assert_eq!(theirs, mine);
    }
}
