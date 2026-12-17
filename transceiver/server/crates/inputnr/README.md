# inputnr

Input NR: noise suppression for a microphone, ahead of the transmit chain. Room noise (fans, computers, keyboards,
traffic) comes out of speech, between words and under them.

48 kHz audio goes in 10 ms frames, and comes out 20 ms later:

1. A 20 ms window's spectrum gives 32 band energies, their correlation with the pitch-delayed signal, and the pitch
   period: 65 features in all.
2. A recurrent network gives a gain for each band, and the probability of voice. Its layers are two convolutions,
   three GRUs of 384 and two dense outputs.
3. The spectrum is pitch-enhanced, and the gains are applied, interpolated between the bands.
4. The frame is rebuilt by overlap-add.

## Origin

This is a step-by-step port of Xiph.Org's BSD-licensed C (version 0.2, commit 70f1d256), with its trained weights.
`models/input.nrw` holds the weights, in the original's own file format, less the arrays the 8-bit path doesn't use.
`models/LICENSE` is the original's licence.

Two things are added here:

- **Strength.** The original's spectrum is mixed back in before the frame is rebuilt, so wet and dry share one
  synthesis and can't comb-filter.
- **Reduction.** Each frame reports the energy it removed, for the meter.

## Exactness

`src/tests.rs` makes a test signal with integer arithmetic only: a pulse train through a resonator, its period
gliding, under stepped noise, with digital silence at 2 s. The original makes the same signal to the bit.

`tests/data/ref.bin` holds the original's output for that signal, every tenth frame of 300. The original was the
generic C path, built with `-ffp-contract=off -DDISABLE_NEON -DDISABLE_DEBUG_FLOAT`: the 8-bit weights, with
multiply-adds unfused.

Each record holds, little-endian:

| Field | Type |
| --- | --- |
| silent | i32 |
| voice | f32 |
| features | 65 × f32 |
| gains | 32 × f32 |
| audio | 480 × f32 |

`tests/data/fft.bin` holds a 960-point complex FFT's input and output.

The port matches both exactly: the features, the gains, the voice probability and the audio. Every promotion to
double in the original is kept, and Rust never fuses a multiply-add on its own.

## Speed

The 8-bit layers are about 2.8 M multiply-adds a frame, almost all of the work. Their products are summed exactly
as integers, so every path below gives the same output:

- aarch64: NEON SDOT, where the CPU has it (checked at run time);
- x86-64: AVX2 (VPSIGNB, VPMADDUBSW, VPMADDWD), where the CPU has it (checked at run time);
- anywhere: plain code.

The float layers loop as the original does, which vectorises across outputs.

`cargo run --release -p inputnr --example inputnrbench` prints the cost on the machine it runs on:

| Machine | SIMD | Plain |
| --- | --- | --- |
| Apple M-series | 0.8 % of a core | 3.7 % |
| Raspberry Pi 5 | 3.4 % of a core | 6.4 % |

On the Pi 5, the 3.4 MB of weights don't fit in its caches, so memory sets the pace.
