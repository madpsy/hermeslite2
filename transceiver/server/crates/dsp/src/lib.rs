//! Signal processing for the transceiver: spectra, averaging, binning to screen width, fast dB.

pub mod anf;
pub mod apf;
pub mod bin;
pub mod cfc;
pub mod ctcss;
pub mod cwdecode;
pub mod db;
pub mod demod;
pub mod diversity;
pub mod enhance;
pub mod eq;
pub mod fastconv;
pub mod gate;
pub mod hilbert;
pub mod input_nr;
pub mod nb;
pub mod notch;
pub mod othr;
pub mod pd;
pub mod resample;
pub mod snapshot;
pub mod squelch;
pub mod tx;
pub mod voicematch;
pub mod vox;
pub mod window;

pub use num_complex::Complex32;

/// Flush denormals to zero on this thread (decaying filters otherwise cost a large share of a core).
pub fn flush_denormals() {
    #[cfg(target_arch = "x86_64")]
    unsafe {
        // MXCSR: FTZ (bit 15) and DAZ (bit 6).
        let mut csr: u32 = 0;
        std::arch::asm!("stmxcsr [{}]", in(reg) &mut csr);
        csr |= (1 << 15) | (1 << 6);
        std::arch::asm!("ldmxcsr [{}]", in(reg) &csr);
    }
    #[cfg(target_arch = "aarch64")]
    unsafe {
        // FPCR.FZ (bit 24).
        let mut fpcr: u64;
        std::arch::asm!("mrs {}, fpcr", out(reg) fpcr);
        fpcr |= 1 << 24;
        std::arch::asm!("msr fpcr, {}", in(reg) fpcr);
    }
}
