//! Compiles the vendored RADE transmitters, V1 and V2 (vendor/: rade_c, the parts of Opus it uses, FreeDV's callsign
//! codings: V1's in vendor/freedv, V2's in vendor/freedv_v2, renamed by c/text_v2_rename.h so the two can meet) and
//! c/hl2rade.c, c/hl2rade_v2.c into static libraries. Every file is compiled with c/opus_rename.h included first, which renames
//! Opus's symbols so they can't meet the server's own Opus in the link. The C++ (the callsign coding) is built with
//! no exceptions and no RTTI; c/compat/cxx.cpp gives it the little it would take from the C++ library (operator new
//! and delete), so none is linked and the binary carries no C++ runtime on any platform.

use std::path::PathBuf;

const OPUS_C: &[&str] = &[
    "dnn/lpcnet_enc.c",
    "dnn/lpcnet_tables.c",
    "dnn/nnet.c",
    "dnn/nnet_default.c",
    "dnn/freq.c",
    "dnn/pitchdnn.c",
    "dnn/pitchdnn_data.c",
    "dnn/fargan.c",
    "dnn/fargan_data.c",
    "dnn/burg.c",
    "dnn/parse_lpcnet_weights.c",
    "celt/celt_lpc.c",
    "celt/pitch.c",
    "celt/kiss_fft.c",
    "celt/mathops.c",
    "celt/entcode.c",
];
/// On 64-bit ARM: Opus's NEON kernels (c/config.h says so there).
const OPUS_C_AARCH64: &[&str] = &[
    "celt/arm/celt_neon_intr.c",
    "celt/arm/pitch_neon_intr.c",
    "dnn/arm/nnet_neon.c",
];
const RADE_C: &[&str] = &[
    "rade_speech.c",
    "rade_tx.c",
    "rade_enc.c",
    "rade_enc_init.c",
    "rade_ofdm.c",
    "rade_dsp.c",
    "rade_bpf.c",
    "rade_tx_v2.c",
    "rade_enc_v2.c",
    "rade_enc_v2_init.c",
    "rade_v2_ofdm.c",
];
/// The callsign coding's sending half: ldpc_decode.cpp (reading callsigns, the page's job) is left out, c/compat/cxx.cpp
/// standing in for it and for the C++ library.
const FREEDV_CXX: &[&str] = &["rade_text.cpp", "ldpc_encode.cpp"];
/// V2's callsign coding: rade_text.cpp alone (its LDPC code is ldpc_code.h's, a header).
const FREEDV_V2_CXX: &[&str] = &["rade_text.cpp"];

fn main() {
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let c = root.join("c");
    let vendor = root.join("vendor");
    let opus = vendor.join("opus");
    let rade = vendor.join("rade_c").join("src");
    let freedv = vendor.join("freedv").join("src");
    let freedv_v2 = vendor.join("freedv_v2").join("src");
    let rename = c.join("opus_rename.h");
    println!("cargo:rerun-if-changed=c");
    println!("cargo:rerun-if-changed=vendor");

    let common = |b: &mut cc::Build| {
        b.include(&c)
            .include(&rade)
            .include(opus.join("dnn"))
            .include(opus.join("celt"))
            .include(opus.join("include"))
            .include(&opus)
            .define("HAVE_CONFIG_H", None)
            // As rade_c's own build compiles it: its functions defined here, not imported from a DLL (Windows).
            .define("IS_BUILDING_RADE_API", "1")
            .flag(format!("-include{}", rename.display()))
            // Every multiply and add rounded on its own, never fused: compilers differ in what they fuse by
            // default (gcc in C99 mode nothing, clang within a statement, gcc in GNU mode everything), and the same
            // samples from every build is what tests/golden.rs checks.
            .flag("-ffp-contract=off")
            // Paths in the binary (Opus's assertions name their files) from the crate down: none of the building
            // machine's.
            .flag(format!("-ffile-prefix-map={}/=crates/rade/", root.display()))
            .opt_level(2)
            .warnings(false);
    };

    let mut b = cc::Build::new();
    common(&mut b);
    b.std("c99").include(freedv.join("pipeline"));
    for f in OPUS_C {
        b.file(opus.join(f));
    }
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("aarch64") {
        for f in OPUS_C_AARCH64 {
            b.file(opus.join(f));
        }
    }
    for f in RADE_C {
        b.file(rade.join(f));
    }
    b.file(c.join("hl2rade.c"));
    b.file(c.join("hl2rade_v2.c"));
    b.compile("hl2rade");

    let mut x = cc::Build::new();
    common(&mut x);
    x.cpp(true)
        .std("c++17")
        .cpp_link_stdlib(None)
        .include(freedv.join("pipeline"))
        .include(c.join("compat"))
        .flag_if_supported("-fno-exceptions")
        .flag_if_supported("-fno-rtti")
        .flag_if_supported("-fno-threadsafe-statics");
    for f in FREEDV_CXX {
        x.file(freedv.join("pipeline").join(f));
    }
    x.file(c.join("compat").join("cxx.cpp"));
    x.compile("hl2rade_text");

    let mut y = cc::Build::new();
    common(&mut y);
    y.cpp(true)
        .std("c++17")
        .cpp_link_stdlib(None)
        .include(freedv_v2.join("pipeline"))
        .include(c.join("compat"))
        .flag(format!("-include{}", c.join("text_v2_rename.h").display()))
        .flag_if_supported("-fno-exceptions")
        .flag_if_supported("-fno-rtti")
        .flag_if_supported("-fno-threadsafe-statics");
    for f in FREEDV_V2_CXX {
        y.file(freedv_v2.join("pipeline").join(f));
    }
    y.compile("hl2rade_text_v2");
}
