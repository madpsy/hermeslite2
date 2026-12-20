//! The SDRplay API 3.15's types as its headers declare them (OpenRSP's `sdrplay_api*.h`, ABI-identical to SDRplay's),
//! byte for byte: the structures `#[repr(C)]` with the same fields in the same order, every C enum an `i32` or `u32`
//! with its values as constants (a Rust enum would be undefined behaviour for a value the API sends that it lacks).
//! The layout tests below hold the sizes and offsets clang gives for the C headers on every 64-bit target (macOS,
//! Linux and Windows, x86-64 and aarch64 alike).

#![allow(non_camel_case_types, non_snake_case, dead_code)]

use std::ffi::{c_char, c_int, c_uint, c_void};

pub type HANDLE = *mut c_void;

pub type ErrT = c_int;
pub const SUCCESS: ErrT = 0;
pub const FAIL: ErrT = 1;
pub const INVALID_PARAM: ErrT = 2;
pub const OUT_OF_RANGE: ErrT = 3;
pub const SERVICE_NOT_RESPONDING: ErrT = 14;
pub const INVALID_SERVICE_VERSION: ErrT = 24;

pub const MAX_DEVICES: usize = 16;
pub const MAX_SER_NO_LEN: usize = 64;

// Hardware ids (DeviceT.hwVer).
pub const RSP1_ID: u8 = 1;
pub const RSP1A_ID: u8 = 255;
pub const RSP2_ID: u8 = 2;
pub const RSPDUO_ID: u8 = 3;
pub const RSPDX_ID: u8 = 4;
pub const RSP1B_ID: u8 = 6;
pub const RSPDXR2_ID: u8 = 7;

pub type TunerSelectT = c_int;
pub const TUNER_NEITHER: TunerSelectT = 0;
pub const TUNER_A: TunerSelectT = 1;
pub const TUNER_B: TunerSelectT = 2;
pub const TUNER_BOTH: TunerSelectT = 3;

pub type RspDuoModeT = c_int;
pub const RSPDUO_MODE_UNKNOWN: RspDuoModeT = 0;
pub const RSPDUO_MODE_SINGLE_TUNER: RspDuoModeT = 1;
pub const RSPDUO_MODE_DUAL_TUNER: RspDuoModeT = 2;
pub const RSPDUO_MODE_MASTER: RspDuoModeT = 4;
pub const RSPDUO_MODE_SLAVE: RspDuoModeT = 8;

// sdrplay_api_ReasonForUpdateT (the enum is unsigned: its last value is 0x80000000).
pub type ReasonT = c_uint;
pub const UPDATE_NONE: ReasonT = 0;
pub const UPDATE_DEV_FS: ReasonT = 0x0000_0001;
pub const UPDATE_RSP1A_BIAS_T: ReasonT = 0x0000_0010;
pub const UPDATE_RSP1A_RF_NOTCH: ReasonT = 0x0000_0020;
pub const UPDATE_RSP1A_RF_DAB_NOTCH: ReasonT = 0x0000_0040;
pub const UPDATE_RSP2_BIAS_T: ReasonT = 0x0000_0080;
pub const UPDATE_RSP2_AM_PORT: ReasonT = 0x0000_0100;
pub const UPDATE_RSP2_ANTENNA: ReasonT = 0x0000_0200;
pub const UPDATE_RSP2_RF_NOTCH: ReasonT = 0x0000_0400;
pub const UPDATE_TUNER_GR: ReasonT = 0x0000_8000;
pub const UPDATE_TUNER_GR_LIMITS: ReasonT = 0x0001_0000;
pub const UPDATE_TUNER_FRF: ReasonT = 0x0002_0000;
pub const UPDATE_TUNER_BW_TYPE: ReasonT = 0x0004_0000;
pub const UPDATE_TUNER_IF_TYPE: ReasonT = 0x0008_0000;
pub const UPDATE_CTRL_DECIMATION: ReasonT = 0x0080_0000;
pub const UPDATE_CTRL_AGC: ReasonT = 0x0100_0000;
pub const UPDATE_CTRL_OVERLOAD_MSG_ACK: ReasonT = 0x0400_0000;
pub const UPDATE_RSPDUO_BIAS_T: ReasonT = 0x0800_0000;
pub const UPDATE_RSPDUO_AM_PORT: ReasonT = 0x1000_0000;
pub const UPDATE_RSPDUO_TUNER1_AM_NOTCH: ReasonT = 0x2000_0000;
pub const UPDATE_RSPDUO_RF_NOTCH: ReasonT = 0x4000_0000;
pub const UPDATE_RSPDUO_RF_DAB_NOTCH: ReasonT = 0x8000_0000;

pub type ReasonExt1T = c_uint;
pub const UPDATE_EXT1_NONE: ReasonExt1T = 0;
pub const UPDATE_RSPDX_HDR_ENABLE: ReasonExt1T = 0x01;
pub const UPDATE_RSPDX_BIAS_T: ReasonExt1T = 0x02;
pub const UPDATE_RSPDX_ANTENNA: ReasonExt1T = 0x04;
pub const UPDATE_RSPDX_RF_NOTCH: ReasonExt1T = 0x08;
pub const UPDATE_RSPDX_RF_DAB_NOTCH: ReasonExt1T = 0x10;

// Tuner enums.
pub type BwT = c_int;
pub type IfT = c_int;
pub const IF_ZERO: IfT = 0;
pub const IF_0_450: IfT = 450;
pub const IF_1_620: IfT = 1620;
pub const IF_2_048: IfT = 2048;
pub type LoModeT = c_int;
pub const LO_AUTO: LoModeT = 1;
pub type MinGrT = c_int;
pub const NORMAL_MIN_GR: MinGrT = 20;

pub type AgcControlT = c_int;
pub const AGC_DISABLE: AgcControlT = 0;
pub const AGC_100HZ: AgcControlT = 1;
pub const AGC_50HZ: AgcControlT = 2;
pub const AGC_5HZ: AgcControlT = 3;
pub type AdsbModeT = c_int;
pub const ADSB_DECIMATION: AdsbModeT = 0;

pub type Rsp2AntennaT = c_int;
pub const RSP2_ANTENNA_A: Rsp2AntennaT = 5;
pub const RSP2_ANTENNA_B: Rsp2AntennaT = 6;
pub type AmPortT = c_int;
pub const AMPORT_1: AmPortT = 1; // Hi-Z
pub const AMPORT_2: AmPortT = 0;
pub type RspDxAntennaT = c_int;
pub const RSPDX_ANTENNA_A: RspDxAntennaT = 0;
pub const RSPDX_ANTENNA_B: RspDxAntennaT = 1;
pub const RSPDX_ANTENNA_C: RspDxAntennaT = 2;

// Events.
pub type EventT = c_int;
pub const EVENT_GAIN_CHANGE: EventT = 0;
pub const EVENT_POWER_OVERLOAD_CHANGE: EventT = 1;
pub const EVENT_DEVICE_REMOVED: EventT = 2;
pub const EVENT_RSPDUO_MODE_CHANGE: EventT = 3;
pub const EVENT_DEVICE_FAILURE: EventT = 4;
pub const OVERLOAD_DETECTED: c_int = 0;
pub const OVERLOAD_CORRECTED: c_int = 1;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DeviceT {
    pub SerNo: [c_char; MAX_SER_NO_LEN],
    pub hwVer: u8,
    pub tuner: TunerSelectT,
    pub rspDuoMode: RspDuoModeT,
    pub valid: u8,
    pub rspDuoSampleFreq: f64,
    pub dev: HANDLE,
}

impl Default for DeviceT {
    fn default() -> Self {
        DeviceT {
            SerNo: [0; MAX_SER_NO_LEN],
            hwVer: 0,
            tuner: 0,
            rspDuoMode: 0,
            valid: 0,
            rspDuoSampleFreq: 0.0,
            dev: std::ptr::null_mut(),
        }
    }
}

impl std::fmt::Debug for DeviceT {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeviceT")
            .field("serial", &self.serial())
            .field("hwVer", &self.hwVer)
            .field("tuner", &self.tuner)
            .field("rspDuoMode", &self.rspDuoMode)
            .field("valid", &self.valid)
            .field("rspDuoSampleFreq", &self.rspDuoSampleFreq)
            .finish()
    }
}

impl DeviceT {
    /// The serial number, up to its NUL.
    pub fn serial(&self) -> String {
        // (c_char is unsigned on some targets.)
        #[allow(clippy::unnecessary_cast)]
        let bytes: Vec<u8> = self.SerNo.iter().take_while(|&&c| c != 0).map(|&c| c as u8).collect();
        String::from_utf8_lossy(&bytes).into_owned()
    }
    pub fn set_serial(&mut self, s: &str) {
        self.SerNo = [0; MAX_SER_NO_LEN];
        for (d, b) in self.SerNo.iter_mut().zip(s.bytes().take(MAX_SER_NO_LEN - 1)) {
            *d = b as c_char;
        }
    }
}

#[repr(C)]
pub struct DeviceParamsT {
    pub devParams: *mut DevParamsT,
    pub rxChannelA: *mut RxChannelParamsT,
    pub rxChannelB: *mut RxChannelParamsT,
}

#[repr(C)]
pub struct ErrorInfoT {
    pub file: [c_char; 256],
    pub function: [c_char; 256],
    pub line: c_int,
    pub message: [c_char; 1024],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct FsFreqT {
    pub fsHz: f64,
    pub syncUpdate: u8,
    pub reCal: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SyncUpdateT {
    pub sampleNum: c_uint,
    pub period: c_uint,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ResetFlagsT {
    pub resetGainUpdate: u8,
    pub resetRfUpdate: u8,
    pub resetFsUpdate: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Rsp1aParamsT {
    pub rfNotchEnable: u8,
    pub rfDabNotchEnable: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Rsp1aTunerParamsT {
    pub biasTEnable: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Rsp2ParamsT {
    pub extRefOutputEn: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Rsp2TunerParamsT {
    pub biasTEnable: u8,
    pub amPortSel: AmPortT,
    pub antennaSel: Rsp2AntennaT,
    pub rfNotchEnable: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RspDuoParamsT {
    pub extRefOutputEn: c_int,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RspDuoResetSlaveFlagsT {
    pub resetGainUpdate: u8,
    pub resetRfUpdate: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RspDuoTunerParamsT {
    pub biasTEnable: u8,
    pub tuner1AmPortSel: AmPortT,
    pub tuner1AmNotchEnable: u8,
    pub rfNotchEnable: u8,
    pub rfDabNotchEnable: u8,
    pub resetSlaveFlags: RspDuoResetSlaveFlagsT,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RspDxParamsT {
    pub hdrEnable: u8,
    pub biasTEnable: u8,
    pub antennaSel: RspDxAntennaT,
    pub rfNotchEnable: u8,
    pub rfDabNotchEnable: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RspDxTunerParamsT {
    pub hdrBw: c_int,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DevParamsT {
    pub ppm: f64,
    pub fsFreq: FsFreqT,
    pub syncUpdate: SyncUpdateT,
    pub resetFlags: ResetFlagsT,
    pub mode: c_int,
    pub samplesPerPkt: c_uint,
    pub rsp1aParams: Rsp1aParamsT,
    pub rsp2Params: Rsp2ParamsT,
    pub rspDuoParams: RspDuoParamsT,
    pub rspDxParams: RspDxParamsT,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct GainValuesT {
    pub curr: f32,
    pub max: f32,
    pub min: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct GainT {
    pub gRdB: c_int,
    pub LNAstate: u8,
    pub syncUpdate: u8,
    pub minGr: MinGrT,
    pub gainVals: GainValuesT,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RfFreqT {
    pub rfHz: f64,
    pub syncUpdate: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DcOffsetTunerT {
    pub dcCal: u8,
    pub speedUp: u8,
    pub trackTime: c_int,
    pub refreshRateTime: c_int,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct TunerParamsT {
    pub bwType: BwT,
    pub ifType: IfT,
    pub loMode: LoModeT,
    pub gain: GainT,
    pub rfFreq: RfFreqT,
    pub dcOffsetTuner: DcOffsetTunerT,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DcOffsetT {
    pub DCenable: u8,
    pub IQenable: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DecimationT {
    pub enable: u8,
    pub decimationFactor: u8,
    pub wideBandSignal: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct AgcT {
    pub enable: AgcControlT,
    pub setPoint_dBfs: c_int,
    pub attack_ms: u16,
    pub decay_ms: u16,
    pub decay_delay_ms: u16,
    pub decay_threshold_dB: u16,
    pub syncUpdate: c_int,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ControlParamsT {
    pub dcOffset: DcOffsetT,
    pub decimation: DecimationT,
    pub agc: AgcT,
    pub adsbMode: AdsbModeT,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RxChannelParamsT {
    pub tunerParams: TunerParamsT,
    pub ctrlParams: ControlParamsT,
    pub rsp1aTunerParams: Rsp1aTunerParamsT,
    pub rsp2TunerParams: Rsp2TunerParamsT,
    pub rspDuoTunerParams: RspDuoTunerParamsT,
    pub rspDxTunerParams: RspDxTunerParamsT,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct GainCbParamT {
    pub gRdB: c_uint,
    pub lnaGRdB: c_uint,
    pub currGain: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct PowerOverloadCbParamT {
    pub powerOverloadChangeType: c_int,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RspDuoModeCbParamT {
    pub modeChangeType: c_int,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union EventParamsT {
    pub gainParams: GainCbParamT,
    pub powerOverloadParams: PowerOverloadCbParamT,
    pub rspDuoModeParams: RspDuoModeCbParamT,
}

impl Default for EventParamsT {
    fn default() -> Self {
        EventParamsT { gainParams: GainCbParamT::default() }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct StreamCbParamsT {
    pub firstSampleNum: c_uint,
    pub grChanged: c_int,
    pub rfChanged: c_int,
    pub fsChanged: c_int,
    pub numSamples: c_uint,
}

pub type StreamCallback = unsafe extern "C" fn(
    xi: *mut i16,
    xq: *mut i16,
    p: *mut StreamCbParamsT,
    n: c_uint,
    reset: c_uint,
    ctx: *mut c_void,
);
pub type EventCallback = unsafe extern "C" fn(id: EventT, tuner: TunerSelectT, p: *mut EventParamsT, ctx: *mut c_void);

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CallbackFnsT {
    pub StreamACbFn: Option<StreamCallback>,
    pub StreamBCbFn: Option<StreamCallback>,
    pub EventCbFn: Option<EventCallback>,
}

// The functions, as loaded from the library (sdrplay_api.h's *_t pointer types).
pub type OpenFn = unsafe extern "C" fn() -> ErrT;
pub type CloseFn = unsafe extern "C" fn() -> ErrT;
pub type ApiVersionFn = unsafe extern "C" fn(*mut f32) -> ErrT;
pub type LockDeviceApiFn = unsafe extern "C" fn() -> ErrT;
pub type UnlockDeviceApiFn = unsafe extern "C" fn() -> ErrT;
pub type GetDevicesFn = unsafe extern "C" fn(*mut DeviceT, *mut c_uint, c_uint) -> ErrT;
pub type SelectDeviceFn = unsafe extern "C" fn(*mut DeviceT) -> ErrT;
pub type ReleaseDeviceFn = unsafe extern "C" fn(*mut DeviceT) -> ErrT;
pub type GetErrorStringFn = unsafe extern "C" fn(ErrT) -> *const c_char;
pub type GetLastErrorFn = unsafe extern "C" fn(*mut DeviceT) -> *mut ErrorInfoT;
pub type GetDeviceParamsFn = unsafe extern "C" fn(HANDLE, *mut *mut DeviceParamsT) -> ErrT;
pub type InitFn = unsafe extern "C" fn(HANDLE, *mut CallbackFnsT, *mut c_void) -> ErrT;
pub type UninitFn = unsafe extern "C" fn(HANDLE) -> ErrT;
pub type UpdateFn = unsafe extern "C" fn(HANDLE, TunerSelectT, ReasonT, ReasonExt1T) -> ErrT;

#[cfg(all(test, target_pointer_width = "64"))]
mod tests {
    use super::*;
    use std::mem::{align_of, offset_of, size_of};

    // Every number here is what clang gives for the C headers (vendor/sdrplay in ubersdr-skimmer, OpenRSP's) on
    // aarch64-apple-darwin, x86_64-apple-darwin, x86_64-pc-linux-gnu, aarch64-linux-gnu and x86_64-w64-windows-gnu
    // alike, and what OpenRSP's API specification measured against SDRplay's own headers.

    fn sa<T>(size: usize, align: usize) {
        assert_eq!((size_of::<T>(), align_of::<T>()), (size, align), "{}", std::any::type_name::<T>());
    }

    #[test]
    fn sizes_and_alignments_as_the_c_headers() {
        sa::<DeviceT>(96, 8);
        sa::<DeviceParamsT>(24, 8);
        sa::<ErrorInfoT>(1540, 4);
        sa::<FsFreqT>(16, 8);
        sa::<SyncUpdateT>(8, 4);
        sa::<ResetFlagsT>(3, 1);
        sa::<DevParamsT>(64, 8);
        sa::<Rsp1aParamsT>(2, 1);
        sa::<Rsp1aTunerParamsT>(1, 1);
        sa::<Rsp2ParamsT>(1, 1);
        sa::<Rsp2TunerParamsT>(16, 4);
        sa::<RspDuoParamsT>(4, 4);
        sa::<RspDuoTunerParamsT>(16, 4);
        sa::<RspDxParamsT>(12, 4);
        sa::<RspDxTunerParamsT>(4, 4);
        sa::<GainValuesT>(12, 4);
        sa::<GainT>(24, 4);
        sa::<RfFreqT>(16, 8);
        sa::<DcOffsetTunerT>(12, 4);
        sa::<TunerParamsT>(72, 8);
        sa::<DcOffsetT>(2, 1);
        sa::<DecimationT>(3, 1);
        sa::<AgcT>(20, 4);
        sa::<ControlParamsT>(32, 4);
        sa::<RxChannelParamsT>(144, 8);
        sa::<GainCbParamT>(16, 8);
        sa::<PowerOverloadCbParamT>(4, 4);
        sa::<RspDuoModeCbParamT>(4, 4);
        sa::<EventParamsT>(16, 8);
        sa::<StreamCbParamsT>(20, 4);
        sa::<CallbackFnsT>(24, 8);
    }

    #[test]
    fn offsets_as_the_c_headers() {
        let o = [
            (offset_of!(DeviceT, hwVer), 64),
            (offset_of!(DeviceT, tuner), 68),
            (offset_of!(DeviceT, rspDuoMode), 72),
            (offset_of!(DeviceT, valid), 76),
            (offset_of!(DeviceT, rspDuoSampleFreq), 80),
            (offset_of!(DeviceT, dev), 88),
            (offset_of!(DeviceParamsT, rxChannelA), 8),
            (offset_of!(DeviceParamsT, rxChannelB), 16),
            (offset_of!(ErrorInfoT, line), 512),
            (offset_of!(ErrorInfoT, message), 516),
            (offset_of!(DevParamsT, fsFreq), 8),
            (offset_of!(DevParamsT, syncUpdate), 24),
            (offset_of!(DevParamsT, resetFlags), 32),
            (offset_of!(DevParamsT, mode), 36),
            (offset_of!(DevParamsT, samplesPerPkt), 40),
            (offset_of!(DevParamsT, rsp1aParams), 44),
            (offset_of!(DevParamsT, rsp2Params), 46),
            (offset_of!(DevParamsT, rspDuoParams), 48),
            (offset_of!(DevParamsT, rspDxParams), 52),
            (offset_of!(Rsp2TunerParamsT, amPortSel), 4),
            (offset_of!(Rsp2TunerParamsT, antennaSel), 8),
            (offset_of!(Rsp2TunerParamsT, rfNotchEnable), 12),
            (offset_of!(RspDuoTunerParamsT, tuner1AmPortSel), 4),
            (offset_of!(RspDuoTunerParamsT, tuner1AmNotchEnable), 8),
            (offset_of!(RspDuoTunerParamsT, rfNotchEnable), 9),
            (offset_of!(RspDuoTunerParamsT, rfDabNotchEnable), 10),
            (offset_of!(RspDuoTunerParamsT, resetSlaveFlags), 11),
            (offset_of!(RspDxParamsT, biasTEnable), 1),
            (offset_of!(RspDxParamsT, antennaSel), 4),
            (offset_of!(RspDxParamsT, rfNotchEnable), 8),
            (offset_of!(RspDxParamsT, rfDabNotchEnable), 9),
            (offset_of!(GainT, LNAstate), 4),
            (offset_of!(GainT, syncUpdate), 5),
            (offset_of!(GainT, minGr), 8),
            (offset_of!(GainT, gainVals), 12),
            (offset_of!(DcOffsetTunerT, trackTime), 4),
            (offset_of!(DcOffsetTunerT, refreshRateTime), 8),
            (offset_of!(TunerParamsT, ifType), 4),
            (offset_of!(TunerParamsT, loMode), 8),
            (offset_of!(TunerParamsT, gain), 12),
            (offset_of!(TunerParamsT, rfFreq), 40),
            (offset_of!(TunerParamsT, dcOffsetTuner), 56),
            (offset_of!(AgcT, setPoint_dBfs), 4),
            (offset_of!(AgcT, attack_ms), 8),
            (offset_of!(AgcT, decay_ms), 10),
            (offset_of!(AgcT, decay_delay_ms), 12),
            (offset_of!(AgcT, decay_threshold_dB), 14),
            (offset_of!(AgcT, syncUpdate), 16),
            (offset_of!(ControlParamsT, decimation), 2),
            (offset_of!(ControlParamsT, agc), 8),
            (offset_of!(ControlParamsT, adsbMode), 28),
            (offset_of!(RxChannelParamsT, ctrlParams), 72),
            (offset_of!(RxChannelParamsT, rsp1aTunerParams), 104),
            (offset_of!(RxChannelParamsT, rsp2TunerParams), 108),
            (offset_of!(RxChannelParamsT, rspDuoTunerParams), 124),
            (offset_of!(RxChannelParamsT, rspDxTunerParams), 140),
            (offset_of!(GainCbParamT, lnaGRdB), 4),
            (offset_of!(GainCbParamT, currGain), 8),
            (offset_of!(StreamCbParamsT, grChanged), 4),
            (offset_of!(StreamCbParamsT, rfChanged), 8),
            (offset_of!(StreamCbParamsT, fsChanged), 12),
            (offset_of!(StreamCbParamsT, numSamples), 16),
            (offset_of!(CallbackFnsT, StreamBCbFn), 8),
            (offset_of!(CallbackFnsT, EventCbFn), 16),
        ];
        for (i, (got, want)) in o.iter().enumerate() {
            assert_eq!(got, want, "offset #{i}");
        }
    }

    #[test]
    fn a_serial_number_up_to_its_nul() {
        let mut d = DeviceT::default();
        d.set_serial("223408D934");
        assert_eq!(d.serial(), "223408D934");
        d.set_serial(&"x".repeat(80));
        assert_eq!(d.serial().len(), MAX_SER_NO_LEN - 1);
    }

    /// The layouts against the C headers themselves, compiled here: `SDRPLAY_API_INCLUDE` names the directory of
    /// `sdrplay_api.h` (or ~/repos/ubersdr-skimmer/vendor/sdrplay is used); needs a C compiler (`cc`).
    #[test]
    #[ignore]
    fn layouts_against_the_c_headers_compiled_here() {
        let inc = std::env::var("SDRPLAY_API_INCLUDE").unwrap_or_else(|_| {
            format!("{}/repos/ubersdr-skimmer/vendor/sdrplay", std::env::var("HOME").unwrap_or_default())
        });
        let dir = std::env::temp_dir().join(format!("sdrplay-layout-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("l.c");
        let exe = dir.join("l");
        std::fs::write(
            &src,
            r#"#include <stdio.h>
#include <stddef.h>
#include "sdrplay_api.h"
int main(void) {
  printf("%zu %zu %zu %zu %zu %zu %zu\n", sizeof(sdrplay_api_DeviceT), sizeof(sdrplay_api_DevParamsT),
         sizeof(sdrplay_api_RxChannelParamsT), offsetof(sdrplay_api_RxChannelParamsT, rspDuoTunerParams),
         offsetof(sdrplay_api_DevParamsT, rspDxParams), sizeof(sdrplay_api_EventParamsT),
         offsetof(sdrplay_api_TunerParamsT, rfFreq));
  return 0;
}"#,
        )
        .unwrap();
        let ok = std::process::Command::new("cc")
            .arg(format!("-I{inc}"))
            .arg(&src)
            .arg("-o")
            .arg(&exe)
            .status()
            .expect("cc");
        assert!(ok.success());
        let out = std::process::Command::new(&exe).output().unwrap();
        let got = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let want = format!(
            "{} {} {} {} {} {} {}",
            size_of::<DeviceT>(),
            size_of::<DevParamsT>(),
            size_of::<RxChannelParamsT>(),
            offset_of!(RxChannelParamsT, rspDuoTunerParams),
            offset_of!(DevParamsT, rspDxParams),
            size_of::<EventParamsT>(),
            offset_of!(TunerParamsT, rfFreq)
        );
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(got, want);
    }
}
