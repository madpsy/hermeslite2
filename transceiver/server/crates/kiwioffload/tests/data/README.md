Byte streams made by kiwi-offload's own code, from a throwaway C program built against `bridge/` (its headers
included unchanged, so the frames are kbridge's own structs: `ko_slice_msg_t`, `ko_time_msg_t`, `ko_wf_hdr_t`,
`ko_req_t`, `ko_label_t`, the `KOC2`, `KOW2`, `KOL2` and `KOD1` headers), with the gateware packer's arithmetic
(`gateware/stream/wb_pack.v`: block-floating groups at 8 to 16 bits, markers, SYNC groups, raw snapshot chunks),
kbridge's group decoding (`kwf_field` and `kwf_unpack_m` in `bridge/kwf.c`), its waterfall row encoder (`kwf_row`:
full rows and deltas), its datagram cutting (`udp_send_slots`) and the lanes record packing the PRU does (checked with
`bridge/klanes_dec.h`'s decoder) copied from the source:

- `groups.bin`: data groups of every mantissa width and exponent, saturation included. Per group: [u8 M][u8 tag]
  [u8 e][u8 S], S × (i16 I, i16 Q) as the gateware's DDC gave them, the 16 words packed, then S × (i16 re, i16 im)
  as kbridge decodes them; all little-endian.
- `stream.tcp`: a host session's frame stream as kbridge writes it on a `KIWI-OFFLOAD-WB2` connection after the
  preamble: a standing slice ("current", 12 bits R 87), four host slices (10 bits R 256, 14 bits R 133 with a release
  count past 255 and the tick about to wrap 48 bits, 8 bits R 511 on the lanes, 16 bits R 18), the time frames'
  acknowledgement and `KOT1`s from GPS, the system clock and none, groups dropped in the FPGA (three of DDC 0's, one
  of DDC 4's), a raw snapshot interleaved with the data, waterfall rows (full, deltas, one lost and the delta after it
  refused, full again), a slice deleted, and refusals ("over budget", "no narrow-capable DDC", "too wide"). SPI frames
  of random lengths, the lanes' records of 40 slots.
- `stream_1460.kod` and `stream_97.kod`: the same stream as `KIWI-OFFLOAD-WBU` datagrams with 1460- and 97-byte
  payloads: [u32 count] then per datagram [u16 length][bytes].
- `expected.txt`: what a host should make of the stream, one line per event in the order sent (slices `S`, time `T`,
  markers `M<ddc>`, samples `I<ddc>` with their index since the marker, every 16th group's samples in full and the
  rest as a 32-bit FNV-1a of their (re, im) i16 pairs, gaps `G<ddc>` where the next SYNC finds them, rows `W` with the
  FNV-1a of the row the client then holds, the snapshot `P` with the FNV-1a of its 16384 samples).
- `koc2.bin`: the preamble for that session; `requests.bin`: nine `KOQ1` requests (set, retune, delete, time on and
  off, info, raw snapshots, a full row, the snapshot period) and two `KOL1` labels as kbridge's structs lay them out.

kweb's waterfall (the box's web receiver, `kweb/`), from throwaway programs built against kweb's own code:

- `kweb_rows.bin`: 111 main-view row messages as kweb sends them on its WebSocket, made by a C++ program that
  includes `kweb/src/wfenc.hpp` unchanged and drives its `WfEnc` (with its `WfReduce`) as kweb's DSP thread does: the
  full band's 8192 bins at 1024 px (a full row, deltas, the key row every 50, a row where everything changed sent in
  full, an empty delta), another provider (flags bit1), 7.0-7.2 MHz zoomed in (interpolated pixels), a snapshot's
  1024 bins over 14.074 MHz +-25 kHz, composed rows with the band fill (flags bit2) and pixels without data (code 0),
  `min_diff` 1 with a key row every 3, widths of 9, 8, 1 and 17 px (the mask's last byte), 8192 px, fractional edges
  and a view past the top of the band. Per message: [u32 length][message], little-endian.
- `kweb_held.bin`: the row the client holds after each of those messages (the encoder's own copy, `held_`): per
  message [u16 px][px codes]. The page's own `onBinary` (taken from `kweb/www/index.html` and run in node) decodes
  `kweb_rows.bin` to exactly these.
- `kweb_page.txt`: the messages the page sends, from its own code run in node (`setView`'s clamp and `sendView`,
  `sendVis`, the waterfall box's `{t:'wf'}`): `view <top> <min_span> <centre> <span> <px>` then a tab and the JSON
  for a view asked as centre -+ span / 2 at px pixels; `vis` and `wf` lines likewise.

kweb's audio (a listener's VFO), from throwaway programs built against kweb's own code:

- `kweb_audio.bin`: 91 audio frames as kweb sends them on its WebSocket, made by a C++ program that includes
  `kweb/src/codec.hpp` unchanged (`Adpcm`, `OpusEnc` over libopus, `Pcm12`) and drives main.cpp's `UserVfo`
  (`set_codec`, `encode`: stereo ADPCM as an L block then an R block, stereo PCM12 interleaved, the Opus bitrates)
  with `Server::audio`'s header copied from the source: ADPCM mono with GPS stamps (a GPS age past 254 held at 254),
  a full-scale square wave (the predictor and step index at their limits), a quiet block after it, a frame never sent
  (a seq gap), the system clock's stamps, stereo, a muted frame; PCM12 mono with demodulator stamps, stereo, full
  scale; 35 frames of Opus 32 kbit/s with a gap, 15 of Opus HQ, 15 of Opus stereo, one mono and muted; and a frame
  of another VFO (id 3, its own seq). Per frame: [u32 length][frame], little-endian.
- `kweb_audio_in.bin`: the encoder's input for each frame: [u8 channels][480 x channels int16, interleaved].
- `kweb_audio_opus.bin`: libopus's own float decode of each Opus frame (a decoder made afresh when the codec or the
  channels change): [u32 n][n float32, interleaved].
- `kweb_audio_page.bin`: what the page plays for each frame: its own `adpcm` and `onAudio` (taken from
  `kweb/www/index.html` and run in node) on `kweb_audio.bin`: per frame [u8 played][u8 channels][u32 rate]
  [u32 samples][f64 t0][channels x samples float32 planes] (Opus frames: not played, 18 bytes).
- `kweb_vfo_page.txt`: the messages the page sends for a VFO, from its own code run in node: each of `wireVfo`'s
  controls changed (frequency, mode, passband, codec, AGC, gain, threshold, pitch, hang, NB, de-emphasis, squelch
  type, threshold, auto, percentile) for VFO ids 0 and 3, `digiStart`'s message, the passband steps (`bwStep`), and
  "go to"'s tune (`gotoF`): `<id> <control> <value...>` or `tune <kHz> <id>`, then a tab and the JSON.
