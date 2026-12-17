Frames written by UberSDR's own encoders, from throwaway Go programs with the server's source files copied unchanged
(klauspost/compress v1.18.7 and hraban/opus as the server builds with; `-tags purego`, so no assembly):

- `*.zst`: pcm-zstd, versions 1–3, from `pcm_binary.go`'s `EncodePCMPacketWithSignalQuality` on fixed samples;
  `src/pcm.rs`'s tests hold the values each frame was made from.
- `v4_*.pkts` and `v4_*.want`: protocol version 4, from `pcm_v4_stream.go`, `pcm_v4_header.go`,
  `pcm_predictive*.go`, `pcm_lossy.go` and `opus_support.go`. `.pkts` is every packet as [u32 LE length][bytes];
  `.want` is, per packet, what the server's own decoder returned (libopus's decode for Opus):
  [u64 timestamp][u32 rate][u8 channels][f32 power][f32 noise][u32 count][count × i16], all little-endian.
  Sets: mono audio (with a silent and an escaped packet), IQ 48 kHz lossless and at 15 and 10 dB margins, one stream
  through mode and margin changes, and Opus at 12 kHz.
- `spec_v2.pkts` and `spec_v2.want`: spectrum protocol version 2, from `user_spectrum_v2.go`'s encoder (encode,
  commit, and dropped, as `sendSpectrumV2` calls them) on synthetic spectra; `spec_v1.*`: version 1 binary8, from
  the encoding in `sendBinary8Spectrum`. `.want` is, per frame, what the reference clients' decoder gives, in
  frequency order: [u8 present][u64 timestamp][u64 centre][u16 sequence][u32 count][count × f32].
- `spec_*.gz`: control messages gzipped as `writeJSONCompressed` sends them. `spec_zoom.txt` and `spec_clamp.txt`:
  the zoom ladder (requested bin width, current count, then the width and count used) and the view clamp (centre,
  bin width, count, receiver range, then the centre used), from copies of the server's code.
