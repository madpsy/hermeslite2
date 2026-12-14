#!/usr/bin/env python3
"""Convert an NR v2 model's C weight header to the crate's binary format (NRW1).

Usage: convert_weights.py <weights.h> <prefix> <out.nrw> [--parity <parity_data.h> <parity_prefix> <out.f32>]

<prefix> is the header's symbol prefix ("v2" for voice, "cw_v2" for CW). The output is little-endian:
  b"NRW1", u32 version (1), u32 sample_rate, n_fft, hop, bins, hidden, blocks, bands, mask_mode (0 tanh, 1 clip),
  f32 max_mask, f32 layer_norm_eps, u32 band_widths[bands], then the f32 tensors in the order `tensors()` lists.
Every tensor's length is checked against the shape the model's dimensions imply.
"""
import re
import struct
import sys


def parse(path):
    text = open(path).read()
    defs = {m.group(1): m.group(2) for m in re.finditer(r"#define (\w+) ([^\n]+)", text)}
    arrays = {}
    for m in re.finditer(r"static const (float|int) (\w+)\[(\w+)\] = \{([^}]*)\};", text):
        kind, name, n, body = m.groups()
        vals = [v.strip().rstrip("f") for v in body.split(",") if v.strip()]
        arrays[name] = [float(v) for v in vals] if kind == "float" else [int(v) for v in vals]
    return defs, arrays


def main():
    hdr, prefix, out = sys.argv[1:4]
    defs, arrays = parse(hdr)
    up = prefix.upper()
    d = lambda k: defs[f"{up}_{k}"]
    sr, n_fft, hop, bins = int(d("SAMPLE_RATE")), int(d("N_FFT")), int(d("HOP")), int(d("BINS"))
    hidden, blocks, bands = int(d("HIDDEN")), int(d("BLOCKS")), int(d("BANDS"))
    eps = float(d("LAYER_NORM_EPS").rstrip("f"))
    clip = f"{up}_MAX_MASK_MAGNITUDE" in defs
    max_mask = float(defs[f"{up}_MAX_MASK_MAGNITUDE"].rstrip("f")) if clip else 0.0
    widths = arrays[f"{prefix}_band_widths"]
    assert len(widths) == bands and sum(widths) == bins, (len(widths), sum(widths))
    h, hb = hidden, hidden // 2

    tensors = []  # (name, expected length)
    for b, w in enumerate(widths):
        tensors += [(f"encoders_{b}_proj_weight", h * 2 * w), (f"encoders_{b}_proj_bias", h),
                    (f"encoders_{b}_norm_weight", h), (f"encoders_{b}_norm_bias", h)]
    for k in range(blocks):
        p = f"blocks_{k}_"
        tensors += [(p + "time_norm_weight", h), (p + "time_norm_bias", h),
                    (p + "time_lstm_weight_ih_l0", 4 * h * h), (p + "time_lstm_weight_hh_l0", 4 * h * h),
                    (p + "time_lstm_bias_ih_l0", 4 * h), (p + "time_lstm_bias_hh_l0", 4 * h),
                    (p + "time_proj_weight", h * h), (p + "time_proj_bias", h),
                    (p + "band_norm_weight", h), (p + "band_norm_bias", h)]
        for sfx in ("", "_reverse"):
            tensors += [(p + "band_lstm_weight_ih_l0" + sfx, 4 * hb * h), (p + "band_lstm_weight_hh_l0" + sfx, 4 * hb * hb),
                        (p + "band_lstm_bias_ih_l0" + sfx, 4 * hb), (p + "band_lstm_bias_hh_l0" + sfx, 4 * hb)]
        tensors += [(p + "band_proj_weight", h * h), (p + "band_proj_bias", h)]
    for b, w in enumerate(widths):
        tensors += [(f"decoders_{b}_norm_weight", h), (f"decoders_{b}_norm_bias", h),
                    (f"decoders_{b}_proj_weight", 4 * w * h), (f"decoders_{b}_proj_bias", 4 * w)]

    used = set()
    with open(out, "wb") as f:
        f.write(b"NRW1")
        f.write(struct.pack("<9I", 1, sr, n_fft, hop, bins, hidden, blocks, bands, 1 if clip else 0))
        f.write(struct.pack("<2f", max_mask, eps))
        f.write(struct.pack(f"<{bands}I", *widths))
        total = 0
        for name, n in tensors:
            a = arrays[f"{prefix}_{name}"]
            assert len(a) == n, (name, len(a), n)
            f.write(struct.pack(f"<{n}f", *a))
            used.add(f"{prefix}_{name}")
            total += n
    left = [k for k, v in arrays.items() if k not in used and k != f"{prefix}_band_widths"]
    assert not left, f"unused arrays: {left[:5]}"
    print(f"{out}: {sr} Hz, FFT {n_fft}, hop {hop}, hidden {hidden}, {blocks} blocks, {bands} bands, "
          f"{'clip ' + str(max_mask) if clip else 'tanh'}; {total} weights")

    if "--parity" in sys.argv:
        i = sys.argv.index("--parity")
        ph, pp, pout = sys.argv[i + 1:i + 4]
        _, pa = parse(ph)
        x, y = pa[f"{pp}_parity_input"], pa[f"{pp}_parity_expected"]
        with open(pout, "wb") as f:
            f.write(struct.pack(f"<{len(x)}f", *x))
            f.write(struct.pack(f"<{len(y)}f", *y))
        print(f"{pout}: {len(x)} samples in, {len(y)} expected")


if __name__ == "__main__":
    main()
