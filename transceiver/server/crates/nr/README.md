# nr: receive noise reduction

A band-split recurrent network that estimates a complex mask for each short-time spectrum of the audio. There
are two models: **voice** (SSB, AM and FM; 6 blocks, 21 bands, hidden 96) and **CW** (4 blocks, 48 bands,
hidden 64).

- **Signal path:** both models run at 9.6 kHz on a 384-point Hann STFT with a hop of 96, a latency of 30 ms.
  `Nr` wraps a model for audio at 12, 24 or 48 kHz.
- **Band split:** the audio is split complementarily, so everything above the model's band (about 4.4 kHz) is
  kept. That band follows the model's own gain over its top bins, so wide SSB and AM keep their top end.
- **Cost:** one voice stream takes about 0.2 of a core on an Apple M5. Each receiver with NR on gets its own
  thread in the engine.

## Origin

The network design and trained weights are **HamNoise v2** by e04 (MIT licence; see `models/LICENSE`), taken
from upstream commit `37152f3^`, the last commit with the v2 source. The code here is a Rust implementation
written from that source.

- **Weights:** `models/*.nrw` were made from upstream's C headers with `tools/convert_weights.py`:
  - voice from `web/wasm/v2/generated/voice_v2_model_weights.h` (prefix `v2`);
  - CW from `cw_v2_model_weights.h` (prefix `cw_v2`).
- **Test data:** `tests/data/*_parity.f32` hold 1 s of upstream's parity input followed by the output of
  upstream's own C++ engine (`voice_v2_engine.cpp`, built natively without fused multiply-add) with these
  weights.
  - Upstream's checked-in expected outputs predate its last weight update (5d84d7e), so they fail against
    upstream's own engine too.
  - The Rust output matches the C++ to within 7e-5.

Later upstream models (v3 and on) ship only as compiled WebAssembly, so they are not used here.
