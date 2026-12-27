# hl2trx: a transceiver for the Hermes-Lite 2

A server that runs next to one or more Hermes-Lite 2 radios with the kiwi-offload TX gateware (`gateware/tx`), and a
web client that runs in any current browser, on a desktop or a phone. The server is one file with the client built
in.

- **See the band:** the whole 0–38 MHz from the radio's full-band snapshots, and any number of panes (up to ten), each
  zoomed on a band from a DDC, with its spectrum, waterfall or both, automatic or manual levels, the band plan along
  the scale and where the radio may transmit. Each pane's ◧ menu (a receiver's own window too) chooses its views and,
  for the waterfall, 2D (a heat map), 3D (a perspective surface of the last seconds of lines receding into the
  distance, its depth 1–30 s and height set there, a frequency scale under its front edge; click it to tune, as on the
  heat map) or 2D+3D (the scale between them).
- **Colours** (the colour strip in the top bar): the page's theme (the default, high contrast, blue, amber, phosphor,
  night, violet, mono, or paper, a light one that keeps the spectrum and maps dark) and the waterfalls' palette
  (inferno, magma, viridis, turbo, classic, ice, radar or mono), used by the panes, the spectrogram and the decoders.
  They change at once in every window and are kept with the session.
- **Listen:** receivers in USB, LSB, CW, AM, synchronous AM and FM, many at once, each with its passband shown and
  dragged on the spectrum, its own EQ (parametric or graphic) and AGC, and a mixer (level, pan, mute, solo). Monitoring
  layouts recall a set of panes, their receivers and the mix.
- **Adaptive filter** (SSB: AUTO beside BIN): the server measures the tuned signal's occupied width on the spectrum and
  fits the passband to it, within the limits in its ▾ menu (low and high cut, SNR, speed, splatter, heterodyne at the
  edge), changing it only when the fit holds and gliding there. AUTO on the passband's tag while a fit is in force;
  dragging an edge turns it off; held while transmitting.
- **Transmit:** SSB, AM, FM, CW and data, from the browser's microphone, through an EQ, leveller, compressor, clipper
  and CESSB, with power, SWR, ALC, compressor and microphone meters, the tune carrier, two-tone test, and every
  interlock (bands, power, SWR, temperature, time-out, the gateware's own watchdog).
- **Key it your way:** a push-to-talk button (always in reach on a phone) or the space bar; a lock that latches it
  for a set time, with a countdown, a tap to release; VOX with threshold, hang time, a pre-trigger lead (the first
  syllable isn't clipped) and anti-VOX (the speaker's audio doesn't key it); CW from a key, the space bar or text.
- **Made for a phone too:** under the spectrum, a small pad with what's used most: the frequency (tap it to type one),
  signal (power and SWR on transmit), mode, step, and a tuning drum to turn with a thumb, with the spots marked on it
  and a button at each end for the next one. Under that, one row of buttons to swipe between: Listen (zoom, filter,
  volume, squelch, noise reduction, noise blanker), Transmit (drive, tune, ATU, split) and VFO (A and B, lock, notch).
  Zoom, filter, volume, squelch and drive each open a barrel of their own in that row. PTT is always there. Every other
  panel is a tap or two away, under Receive, Transmit, Activity and Station; tap a panel's name to make it taller. On
  its side, the controls go beside the spectrum.
- **Digital modes on a phone:** a Digital tab, made for fingers and with no pop-ups (phones block them): pick FT8,
  FT4, FT2, FST4, WSPR, FST4W, CW, RTTY, PSK31, JTTY, JS8, SSTV or packet and a band. In FT8, FT4, FT2 and FST4, tap a station, then Answer; CQ, Enable Tx and Halt are
  always under the thumb, and the list can be all the decodes, the CQs (with any station calling you, in red), the
  QSO, who's free to work, or who hears you (PSK Reporter). The screen stays on while a decoder is shown. The log,
  lookups, maps, run and transcriptions open as screens over the page, and the phone's Back closes them. On its side,
  what's heard and what's sent are side by side.
- **Never answer** (right-click a station in the FT8 list, or hold it): your run, CQ answering and hunting leave it
  alone until you allow it again. Prefixes work too (Run, Never). A double-click still answers it.
- **Keep files** (the FT8 window, off until turned on): decodes in WSJT-X's ALL.TXT format, a file a month, and each
  period's audio as a WAV that WSJT-X opens, up to a size you choose.
- **WSJT-X UDP** (your callsign in the top bar): decodes, the QSO going on and each QSO logged go to GridTracker,
  JTAlert or a logger as WSJT-X sends them. If you allow it, that program can choose stations, stop transmitting and
  mark callsigns; letting it transmit is a separate switch. Both are off to begin with.
- **Quiet digital modes:** a receiver is muted while it decodes (but not CW), and its sound comes back when the decoder
  is stopped, unless it was muted before. Its Mute button brings it back sooner; the decoder hears it all the same.
- **A radio's MAC address** (Radios window, MAC address): Hermes-Lite 2s often ship from the factory with the same one,
  00:1c:c0:a2:13:dd. One radio on its own is fine; two on one network clash (the router gives both the same IP
  address, and nothing can tell them apart), so give one its own before using both. Have only that radio switched on,
  type the last two bytes (the first four never change) or take the one suggested, and hl2trx stores them in the
  radio, reads them back, restarts it and finds it again, on every system hl2trx runs on. Its settings go with it, or
  stay with the first radio when this is another with the same address. Two radios answering with one address are
  pointed out, and neither is changed until the other is off. Its IP address may change: if the router reserves one,
  enter the new MAC address there. (`hl2tool mac set XX:YY --reboot` does the same from a command line.)
- **Hardware controllers** (Controllers… in the top bar): MIDI controllers (knobs, faders, buttons, a DJ controller's
  jog wheel), a ShuttleXpress, ShuttlePRO or PowerMate, and the Expert Electronics E-Coder panel, bound to what they do
  from one searchable list. Plug them into the computer with the browser (Web MIDI; WebHID for the knobs and the
  E-Coder: Chrome or Edge, not Firefox or Safari) or into the server computer (a Raspberry Pi with no screen will
  do): there the server finds them within a few seconds, and a signed-in page takes one for its radio (one radio at a
  time; the radio's page focused last applies it). The E-Coder is drawn in the window, live, and a click on a key,
  knob or LED sets it: the dial always tunes (rate, acceleration, direction), the knobs and their pushes (a push can
  switch a knob to a second function), the 14 keys (a key can be Shift, giving every other a second action) and
  their labels, what each LED and the dial's ring show (blinking or steady), the backlight, the footswitch (PTT
  held, toggled, or an action) and the paddle (iambic A or B, or a straight key; swapped). Plugged into the server
  computer, its footswitch and paddle key in the server (no network in the CW timing); plugged in beside the browser,
  CW crosses the network. Either way nothing stays keyed when it's unplugged, the page hides or the link drops. Give
  it the computer's own USB port or a powered hub: through an unpowered hub or dock it stops after a few seconds.
  Every binding (keys, MIDI, the E-Coder, the RC-28, the TM-2) picks from one catalogue of the page's functions, by
  category and searchable, and says how it drives it: a knob adjusts (step, fine, acceleration, inverted), a fader or
  pot sets (range, linear or log, pick-up so nothing jumps), a button presses, toggles, holds while down, steps, sets
  a value (or while held) or cycles a list, with an optional second action when held and on a double press; a short
  readout says what changed. MIDI learn recognises relative encodings, 14-bit controls (CC pairs, NRPN, pitch bend),
  pads with velocity and jog wheels with a touch sensor (fine while touched, or only then), with the choice left to
  change; layers (a Shift that holds or toggles one), decks (a control working receiver B), LEDs that light when their
  function is on or show a value, and meters (S-meter, power, SWR) sent back to the controller; each device's bindings
  saved to a file and loaded on another computer. More keyboard shortcuts take any catalogue entry the same way
  (Keyboard shortcuts, More shortcuts). The Icom RC-28 (dial, F1, F2, TX as PTT, its LEDs) and the ELAD TM-2 (main
  knob, E1 and E2 with their pages, six keys, its display showing frequency, mode, S-meter, values as they're changed,
  and a Display test) are drawn in the window too; both are driven as open-source programs drive them but haven't been
  tried on real units here, and the TM-2's transmit segments (TX, DRV, W, MW, XIT) have never been seen lit. On the
  server computer their PTT, and MIDI controls bound to PTT, key in the server.
- **Decode and transmit digital modes:** FT8, FT4, FT2 and FST4, WSPR and FST4W, CW, RTTY, PSK31, JTTY, JS8, SSTV and packet, decoded in the browser (WebAssembly),
  each in its own window from the Decode menu; FT8/FT4/FT2/FST4, WSPR and FST4W sent on their schedules (WSPR with band hopping), CW and
  RTTY typed as you go or from memories. PSK has two sets of memories, a chat's and a contest's.
- **Packet** (AX.25: APRS, keyboards, mailboxes): 20 modems, each decoded in the browser and sent by the server. AFSK
  300 (used nearly everywhere on HF), 600, 1200 and 2400; BPSK 300 to 2400; QPSK 600 to 4800 (V.26A and B among them);
  8PSK 900 and 4800; BPSK FEC 4×100; ARDOP packet in its 13 data modes; and G3RUH 4800 and 9600 on FM, which need audio
  at 48 kHz (about 770 kb/s, lossless). FX.25 is read and sent with the AFSK, BPSK and G3RUH ones; IL2P, with or
  without its CRC, with all but ARDOP and BPSK FEC. The Decode menu has the HF frequencies in use, each with its
  sideband and settings; on a frequency of your own, **HF setup** in the window sets the modem and its error correction
  together, as HF stations' TNCs have them. Any number of receivers can decode packet at once, each with its own modem. One of them, marked
  **TX** in its window, transmits, with its modem on its frequency (whichever receiver voice transmits on), and is the
  KISS TNC for other programs ([below](#programs-packet-radio-kiss)). The first one opened has TX; press TX in another's
  window to move it. When the one with TX is closed, no other takes it until you press TX there. A frame waits for the
  channel to be clear. Under More: extra receivers beside the main one for stations off
  frequency, pre-emphasis, and bit recovery (which reads more frames, now and then a wrong one). None of it has been
  tried on the air yet.
- **Skimmer:** FT8, FT4, FT2, JS8 and WSPR on several bands at once, beside whatever the receivers are doing, decoded in the
  browser from the DDCs nothing else needs. Its panel ticks the modes by band (JS8 on 40 and 20 m at first, FT2 on 20, 15 and 10 m)
  and shows what each has heard; the stations go on its map, the contacts in the QSOs window, and the spots to PSK Reporter and WSPRnet.
- **FT2:** FT4 at twice the speed, compatible with Decodium: 3.75 s periods, a QSO in about 20 s, 167 Hz wide, down to about
  -14 dB. Its decoder and signal are Decodium's (GPL v3), in a module of its own. Stations that start their overs up to 0.7 s
  into a period, as Decodium's do, are heard and answered; its own go out on the period, whole even when an answer comes a little
  late. Logged as MFSK with the submode FT2. On a slow computer or phone it goes to a lower depth when its decodes would come too
  late to answer, and says so.
- **FST4 and FST4W:** for the weakest signals and the low bands. FST4 is worked as FT8 is, in the same window, in periods of 15 s
  to 5 minutes: 60 s hears down to about -28 dB, 5 minutes to -35. FST4W is a beacon as WSPR's, in periods of 2 to 30 minutes, with
  its spots to WSPRnet and PSK Reporter. 15 and 30 minutes need a longer Tx time-out than the usual 10, and its window says so. On
  2200 m and 630 m they're receive only. FST4 is logged as MFSK with the submode FST4.
- **FT8 Hound:** for DXpeditions running WSJT-X's Fox or SuperFox. Press Hound in the FT8 window, double-click the Fox
  and it's called (for 5 minutes, then Enable Tx again), its report answered, and its RR73 stops and logs the QSO, all
  as WSJT-X does. The same button does for both kinds. An ordinary Fox is called from 1000 Hz up (the Tx frequency can't
  be set lower: one that is goes to a clear spot above; what's below is hatched on the waterfall), answered on its own
  frequency, with repeats 300 Hz away. A SuperFox (one wide signal at 750 to 2260 Hz, to up to nine stations at once) is
  decoded beside the ordinary FT8 while Hound is on, its call and strength shown by the message boxes, and your Tx
  frequency stays where you set it, anywhere in the passband once it has been heard. Its digital signature isn't
  checked. Only decodes in the Fox's part of the passband are listed unless Rx all is on, and nothing but the SuperFox
  is spotted to PSK Reporter meanwhile.
- **CW turn lamp:** for copying CW with the decoder. Beside the message box in the CW window, it says whose turn it is from
  what was read: who's sending, Your turn (they've stopped, and ended with K, KN, BK, a "?", a CQ or your report), Hold
  (the over was for someone else), 73. The message that fits is marked on its button. It comes under a second after they
  stop, and it never sends. Turn hides it.
- **RTTY QSOs worked for you:** Run CQ in the RTTY window calls CQ, takes the first caller, swaps exchanges, asks again for
  what it didn't read, sends TU, logs the QSO and goes on to the next; Answer does the same with a CQ just read (or a call
  you click). The messages are your RTTY memories. Nothing is sent until one of the two is pressed, and it stops at Stop,
  Esc, when you send something yourself or retune, or after ten CQs without an answer. A QSO the other station never
  confirmed isn't logged unless you say so.
- **CW, RTTY and PSK QSOs logged without typing:** tick Fill in the log in the decoder's window and say whether you're
  calling CQ or answering. The call of who answers you (or of who calls CQ), then the report and exchange they send
  you, go into the log's entry as they're read. Others heard are listed beside it, a click to work one instead. What you
  type stays, and nothing is sent or logged by itself: with ESM ticked in the Log, Enter sends the next message and
  logs. `{EXCH}` in a message is the exchange the logbook sends: its serial (`#`), a zone, a state.
- **JS8:** conversations in plain text, down to about −20 dB (Slow −22, Fast −16, JS8 40 −13). Decode, then a band beside
  JS8, and the window lists who's heard and shows what everybody is sending as it comes in, all speeds at once. Click a
  station, type and press Enter: how long it will take is shown before it goes, and Halt (or Esc) stops it at once. CQ, Heartbeat,
  SNR?, a report, Grid? and the like are a button each, and so are your own messages. Parts of a message that weren't
  heard are marked, and checksums checked. Answer by itself (off, and off again each time the page is opened) answers
  heartbeats and questions on your own frequency, 20 times an hour at most, for an hour, while you're there. Contacts are
  logged as MFSK, submode JS8. JS8 60 can be listened to and sent, but only JS8Call from version 3 has it, as an
  experiment. The receiver is [JS8Call](https://github.com/js8call/js8call)'s own (GPL-3.0) as WebAssembly, checked
  stage by stage against it; the encoder is ours, checked against JS8Call's.
- **PSK31, PSK63 and QPSK31** (Decode menu, PSK31): every signal in the passband is listed with its text, callsigns
  and CQs marked; click one, there or on the waterfall, to read and answer it on its frequency. Keys 1 to 8 send the
  usual messages. Keep the level low enough that the transmitter does not cut the peaks: the window says so if it
  does.
- **SSTV:** the 35 analog modes (Robot, Scottie, Martin, PD, Wraase, Pasokon, B/W, FAX480, MMSSTV's narrow modes),
  received by the header or from the sync pulses, the picture line by line, a callsign sent after it (FSK ID) attached
  to it, and every picture kept on the server. A picture to send is made in the page at the mode's size: cropped to its
  shape, with a template over it if one is chosen. Templates (text with variables for the callsigns, report, time,
  frequency and the received picture's S/N, offset and clock error; boxes, ellipses, lines, pictures) are drawn in a
  designer and kept on the server with their background pictures. Reply on a received picture gets the answer ready:
  its callsign, an RSV report (readability and video from its S/N, strength from the S-meter while it came in) and the
  Report template. It goes out on the receiver's sideband (LSB below 10 MHz), the callsign after it. The receiver and encoder are a step-by-step port of
  [SSTV Next](https://github.com/hg0mv/SSTV-Next) (GPL-3.0) by hg0mv, tested sample for sample against it.
- **Skim several bands at once:** FT8, FT4 and WSPR on each band chosen, decoded in the browser on several threads, with
  a map, counts by band and mode, and a warning if decoding falls behind. It shares the receivers' DDCs where they cover
  a band, takes narrow ones of its own where they're free, and gives those up when anything else needs one.
- **Transcribe:** a receiver's speech written down as it's heard (Transcribe, beside Decode), muted or not, in a
  window of its own, and what you transmit too if you like, each line marked RX or TX. Transcripts can be copied,
  downloaded, or saved on the server, to find and read later (Transcripts…).
- **PureSignal:** the amplifier's output measured from the radio's own feedback (spectrum, IMD), and corrected:
  adaptive predistortion learnt from that feedback, with its AM/AM and AM/PM curves shown. On an HL2 into a dummy
  load, a two-tone's third-order products fell from −32 to −59 dBc.
- **VSWR sweep** (TX options): the antenna's SWR across whole bands, a chart for each. A steady tone of about 50 mW is
  stepped across the band (31 frequencies, or 101), the filters set for it and an amplifier's PTT held off, keeping off
  signals heard there first: about 3 seconds a band. Each chart marks the lowest and the highest SWR and where the band
  is usable (3:1, or the limit you set), with the band plan along it; every point has its forward and reflected power.
  Sweeps are kept, compared, and saved as pictures or CSV.
- **ATU:** each radio's antenna tuner is set in the Radios window. Generic (the default) suits a tuner that tunes when
  it senses RF: the tune carrier goes out until the SWR holds steady for 2 seconds at the maximum set (1.3:1) or under,
  for at most the longest time set (6 seconds). I/O board tunes the I/O board's tuner, or an AH-4 on the ATU port
  without one. None hides the button. After a tune the button shows the SWR it ended at, green for a match, red for none.
  On a band change it can tune by itself: Instant (a second after the transmit band changes) or Pre-PTT (before the
  first transmission on the new band, whatever starts it; a decoder's FT8, FT4 or WSPR then goes out late, or not at all).
- **Amplifiers with a link**, on a serial port of the server computer or the network, chosen by maker in the Radios
  window (with a test): ACOM (500S, 600S, 700S, 1200S, 2020S), Elecraft KXPA100, KPA500 and KPA1500 (its USB, or its
  LAN port: TCP 1500), SPE Expert 1.3K-FA, 1.5K-FA and 2K-FA, and RF-KIT RF2K-S (its REST API over HTTP, port 8080). Each family's panel shows what it can read and do, nothing more: its state, band (green on the transmit band,
  red off it), output, reflected power, SWR, drive and temperature as bars, operate and standby, and where the family
  has them, switching it on and off (a KPA1500: to sleep and awake), clearing faults, antennas, its tuner's mode
  (KXPA100; KPA1500 in line or bypassed), power level and input (SPE). Its band follows the transmit frequency, unkeyed, where the family can be told one, and transmitting waits
  while it's in operate on another band (ACOM, SPE); auto power switches it on with the radio taken and off when it's
  let go (ACOM, by its remote power-on lines; KPA500). While it transmits, its readings stand in for the radio's in the
  meters, the generic tuner and the TX history (the radio's own SWR protection stays). Keying stays the radio's PTT
  output. Tested on hardware: the ACOM 700S. The Elecraft, SPE and RF-KIT drivers follow their makers' programming
  and API documents and are tested against simulations of them only. A KPA1500's band follows by frequency (which
  recalls its tuner's setting too); an RF2K-S takes its band from the radio by its own interface, not from here.
- **Spots** on the panadapters and in a list (Spots): a DX cluster, the Reverse Beacon Network (its own source, in
  blue, taken at most 10 spots a second, or the rate you set), POTA, PSKReporter and programs (TCI). The server follows
  the cluster and RBN for the pages; signed in, a page has their console: commands (sh/dx, set/filter...), commands
  sent after each login, and posting a spot to the cluster. Worked colours (off unless chosen) colour the labels by
  the logbook in use: a country never worked, not on the spot's band, not in its mode (CW, phone or data) there, or
  worked.
- **MQTT** (⇄ in the top bar, signed-in pages): the server connects to an MQTT broker (3.1.1, TLS if asked; the
  password is kept by the server and never sent to a page; reconnecting by itself from 5 s up to a minute apart).
  It publishes `hl2trx/radio/state`, `hl2trx/tx/state` (both off to begin with) and `hl2trx/decode` (every FT8,
  FT4, FT2, FST4, FST4W, WSPR, JTTY and JS8 decode the server is given, once; JS8's as whole messages), subscribes to your topics (each shown over the panadapter if
  ticked; a log in the window), publishes up to 12 buttons, and takes `hl2trx/antenna/name/<radio>` and
  `hl2trx/antenna/names` (antenna names) and, only if switched on, `hl2trx/cw/transmit` (CW sent through the page
  serving the radio's CAT, with that page's checks; the answer on `hl2trx/cw/result`).
- **Rotator** (⇧ in the top bar: the heading, turned to it): an antenna rotator through Hamlib's rotctld, set up
  in its window (host, port, on; kept by the server). The heading is read each second and shown to every page; a
  signed-in page points it from the window (a heading typed, or a click on the compass rose), Stop, Park, from a
  spot (⇧ beside it in the Spots list: its country), a lookup (Point the rotator) or a right-click on any map, the
  bearing from the station's locator. A −180–180 or overlap rotator is sent the same direction in its own range.
- **SO2R** (SO2R in the top bar): two radios, each opened in a window (a session) of its own, joined by the server.
  Radio 1 and radio 2 are chosen in the SO2R window. TX focus (TX1/TX2) says which may transmit: every way the other
  has of keying (PTT, Tune, CW, voice keyer, VOX, CAT/TCI/HPSDR, FT8 run) is refused with the reason, and either is
  refused while the other is on the air; moving the focus never keys and waits until neither transmits. RX focus:
  RX1/RX2 (one radio in both ears, the other muted), RX1S/RX2S (radio 1 left, radio 2 right), RX1R/RX2R (reversed),
  played by each window for its own radio, so both windows on one headset make the pair. A contest program sets
  both over OTRSP (TCP port 60000 on every interface, `--otrsp`, listening while SO2R is on; ?NAME, ?TX, ?RX
  answered, other queries echoed). The chip shows the focus and flashes while the other radio is on the air. AUX
  outputs aren't driven (band data comes from each radio's open-collector pins).
- **Notifications** (🔔 in the top bar, the unread count): from the page and the server, kept per session on the
  server (the last 200, read or not, the same in every page of the session). Toasts stack in the corner chosen
  (six places; across the top or bottom on a phone), clear of the bars, at most 4 at once; buttons on them act as a
  click elsewhere in the page would. System notifications (https or this computer, permission asked from the panel)
  come from the session's page focused most recently, with buttons where the browser has them (a tiny service
  worker that caches nothing). Per category: auto, toast, system or off, and sound; quiet hours; a Test button.
- **Net scheduler** (◷ in the top bar): the nets you check into: once, daily, weekly on chosen days or monthly on
  the nth weekday, every 1–52, at a local time in its time zone (summer time followed), with a reminder at the start
  or up to an hour before. The reminder is a banner with Tune now (the selected receiver: frequency, mode, filter;
  it never transmits) and Dismiss. Kept in the session; Import / Export as JSON (an imported net already there:
  skip, overwrite or import as new).
- **EiBi broadcasts** (Spots: EiBi): shortwave broadcasters on the air now, from EiBi's schedule, labelled in the
  panes (up to 3 MHz wide) and near the selected receiver, and in the list with what each is (schedule, days, origin,
  language, target, site); a click tunes in AM. The server fetches the file from eibispace.de and keeps it a week
  (then asks only whether it changed); Fetch now when signed in.
- **Signal markers** (Spots: Signals, QRM): the server looks through each pane's spectrum for voice-width signals
  (marked with their S-meter reading, amber) and for carriers or wideband signals that hold without a break (QRM,
  red), keeps them while heard and a lifetime after; a click tunes to one. **Smart filtering** dims voice spots with
  no signal marked near them (CW and digital spots left alone), after a delay for the markers to fill.
- **Maps with day and night:** every map shades the night side, softly across the greyline, again each minute
  (Day/night on any map switches it for all).
- **Bookmarks:** right-click the spectrum or waterfall (on a touch screen, hold a finger on it) and press Enter to
  keep the receiver as it is: its frequency, mode and filter. On a spot's label, it keeps the spot. Shift+B does it
  too. They're kept on the server, shared by every page and marked on the spectrum: click one to tune to it,
  right-click it to edit, hide or delete it. One can also set the CW pitch, AGC, squelch, noise reduction, notch,
  step, RIT, split and a decoder; what it doesn't set is left alone. The Bookmarks panel searches and steps through
  them (Shift+PageUp and PageDown); Manage… (Shift+K) changes several at once, and imports and exports JSON and CSV. A
  bookmark never transmits.
- **Needed** (a panel): stations on the air now that would fill a gap in your logbook (countries, CQ zones, US states,
  squares): the likeliest five, with why. All… opens a window with every one, by band or by a call or country, and the
  settings: not worked or not confirmed, at all, on the band or in the mode, and which modes. Click one to tune to it.
  The Spots list marks them too.
- **Split spots:** a spot saying "UP 2", "DN 1.5" or "QSX 7205" shows its split. Click it to listen there and transmit
  where the station listens; Undo split puts everything back. A split of your own is never changed.
- **SOTA and WWFF spots:** activators on summits and in nature areas, beside POTA's. The reference goes into the QSO you
  log.
- **Spot filters:** only stations you need or haven't worked, by mode, band, and continent of the station or the spotter.
  The list and the spectrum always agree, and the Spots button says how many are shown.
- **Activating:** Log, Activate…, then your POTA, SOTA or WWFF reference(s). Each QSO carries them, progress to a valid
  activation is shown, and each reference has its own ADIF. For a park, Spot me… puts you on POTA's spots after showing
  you the text.
- **Many QSOs at once** (Log): choose QSOs in the list and change a field, move, copy, export or delete them. You see
  what will change first, and can undo it for 30 days (Changes…).
- **Log filters** (Log, Filter…): by band, mode, country, zone, date, grid, confirmation, upload or any ADIF field,
  combined, and saved by name.
- **Duplicates** (Log, Duplicates…): shown side by side and merged into one, keeping confirmations and what has been
  uploaded.
- **ADIF copies** (Log, Logbooks…): each logbook written to a folder on the server after changes and daily, with dated
  copies kept. Off until switched on.
- **Solar figures:** SFI, A and K are put on each new QSO when current figures are known.
- **Awards** (Log, Analytics): what to confirm next, by which service, and why a QSO isn't confirmed yet.
- **Contests** (Log, Contests…): this week's contests, from the WA7BNM Contest Calendar, and a logbook set up for one.
  For the main CQ and ARRL contests, IARU HF, WW Digi and the RSGB's AFS the score is counted as you log, and each call
  shows as a dupe, a new multiplier or a plain QSO. Drop an N1MM Logger+ call history file on the Log window to have exchanges
  suggested. What makes a dupe is the logbook's own choice (Log, Logbooks…, Edit): once a band on CW, phone and data,
  the same with each data mode counted (PSK63 and RTTY each once, as the RSGB's datamodes contests have it), once a band,
  or once only; and how far back, for a logbook kept for a series. Its Cabrillo log gives PSK as DG or, for the RSGB, PS.
- **Other loggers** (Log, Uploads…): each QSO sent on to Cloudlog, Wavelog, HRDLog.net, N3FJP, DXKeeper, programs that
  take N1MM+ broadcasts, or any that takes ADIF over UDP or TCP. Test says what it found. A QSO that may have arrived
  is never sent again by itself.
- **Callsign lookup** (Radios): QRZ.com, HamQTH and callook.info (US calls, no account), in the order you choose.
- **Country file** (Radios): cty.dat checked for a newer one each week or when asked, read through before it's used,
  with the built-in one to go back to.
- **Openings** (☀, then Openings…): which bands should be open now, when the others open, and to where, for a call,
  locator or country, by FT8, CW or SSB with your power and antenna. Worked out on the server by Recommendation ITU-R
  P.533: a monthly median, so half the days are better and half worse. It knows nothing of sporadic E, and only warns
  of today's disturbances. Its map shows how far each band reaches and the skip zone; measured MUF (prop.kc2g.com,
  from GIRO's ionosondes), the aurora and D-layer blackouts (NOAA SWPC) can be laid over it, fetched by the server
  only while someone is looking. Its beacons are the NCDXF/IARU ones: which is on each of the five frequencies now and
  next, how far and on what bearing, and Listen tunes to it.
- **Propagation** (☀ in the top bar): the K and A indices, solar flux, sunspots and X-ray flares, NOAA's 3-day
  forecast (Kp by period, blackout and radiation storm chances) and the HF bands' conditions by day and night, fetched
  by the server every half hour at most.
- **Recording:** what the speaker plays, with your transmissions if you like, kept on the server. Record when I
  transmit (Recordings…, off unless chosen) starts one as you key and stops it when nothing has been keyed for 2
  minutes, or the time you set (10 s to an hour); Keep only QSOs drops those no QSO was logged in. A recording shows the
  calls logged during it (or within 5 minutes after), each a button that plays from that QSO.
- **The server computer at a glance:** its processor, memory, network, load and disk in the bottom bar, amber or red near
  a limit, and graphs of each over 5 minutes, an hour or a day on hovering (Linux, macOS and Windows).
- **Transverters and calibration:** a transverter is a band on the band row: the dial, spots, memories and CAT read
  its RF while the HL2 tunes its IF, with its own output pins and a drive ceiling. The power meter and the drive can
  be trimmed per band against a wattmeter (Radios → Power calibration).

## Install

From the [latest release](https://github.com/madpsy/hermeslite2/releases/latest); a newer one installed over it updates
it, and the settings and logbooks stay:

| | | |
|---|---|---|
| macOS 11+ | [`hl2trx-server-macos-universal.dmg`](https://github.com/madpsy/hermeslite2/releases/download/latest/hl2trx-server-macos-universal.dmg) | drag **hl2trx server** into Applications, and open it |
| Windows 10+ | [`hl2trx-server-windows-x86_64.exe`](https://github.com/madpsy/hermeslite2/releases/download/latest/hl2trx-server-windows-x86_64.exe) | run it; then **hl2trx server** in the Start menu |
| Debian 12+, Ubuntu 22.04+ | [`hl2trx-server-linux-x86_64.deb`](https://github.com/madpsy/hermeslite2/releases/download/latest/hl2trx-server-linux-x86_64.deb) | `sudo apt install ./hl2trx-server-linux-x86_64.deb` |
| Raspberry Pi OS (64-bit) | [`hl2trx-server-linux-arm64.deb`](https://github.com/madpsy/hermeslite2/releases/download/latest/hl2trx-server-linux-arm64.deb) | `sudo apt install ./hl2trx-server-linux-arm64.deb` |

On macOS and Windows it's an icon in the menu bar or by the clock (In the menu bar or by the clock, below); on Linux a
service that starts with the computer (As a service on Linux, below).

**Any other Linux with systemd** (or those, without the package): one line installs the same service, and the same line
updates it later:

```sh
curl -fsSL https://raw.githubusercontent.com/madpsy/hermeslite2/main/transceiver/package/install-linux.sh | sudo sh
```

Then open `https://` and the computer's address with `:8443`.

**The program on its own**, to run from a terminal with nothing installed: `hl2trx-macos-universal.zip`,
`hl2trx-windows-x86_64.zip` or `hl2trx-linux-*.tar.gz`. Unpack it and run `hl2trx` in it (Run it, below).

**A newer version:** the server asks GitHub once a day whether there's one, and says so in the list of sessions, in the
Radios window and in its icon's menu, with the download or the line that updates that computer. It installs nothing by
itself, since an update restarts the server. **Not now** puts it off until the next version. At the end of the Radios
window are the server's own version, **Check now**, and **Every day**, which turns the daily look off. Devices signed in
by a one-time link aren't told.

**The desktop app, "hl2trx client"** (optional), opens the server's pages in windows of their own instead of a browser,
on macOS, Windows or Linux: see [`desktop/`](desktop/README.md). It finds the servers on the network, needs no
certificate installed, remembers the password, and has a push-to-talk key that works from other programs.

## Run it

```sh
./hl2trx                      # radios are found by discovery
./hl2trx --radio 192.168.1.67 # or named (repeat for several); radios can also be added in Radios
```

The page opens in your browser (on a computer without a desktop, over SSH or as a service it doesn't: open
http://127.0.0.1:8073 yourself). Choose a session (below). The first page click starts the audio (browsers need a
gesture).

Options: `--listen ADDR:PORT` (default `127.0.0.1:8073`), `--https ADDR:PORT` (for other computers: Remote access, below), `--db FILE` (the database, below), `--gain DB` (a fixed
receive LNA gain instead of its AGC), `--token TOKEN` (the remote-access password, in place of the one set in the
page), `--set-password` or `--set-password auto` (set it from the command line, then end: Remote access, below), `--show-password` (print the one in use, then end), `--mdns NAME` (answer for NAME.local on the network, below; `HL2TRX_MDNS` too), `--no-announce` (don't tell the network there's a server here, below), `--no-local-trust` (nobody is trusted as the operator, this computer included: Remote access, below), `--no-open` (don't open the browser), `--tunnel` (the internet link, below), `--web DIR` (serve the client from a directory, for development), `--stop-with-stdin` (stop when standard input closes: for a program that starts it).

### In the menu bar or by the clock

**hl2trx server** on macOS and Windows runs the server without a terminal. Opened, it starts the server and opens its
page in the browser; opened again, it opens the page. Its icon is in the menu bar (macOS) or by the clock (Windows,
perhaps behind the arrow there: a click opens the page, a right-click the menu). In its menu:

- **Open in browser**, and whether the server is running.
- **Update available**, only when there's a newer hl2trx (below): offers its download.
- **Let other computers use it:** serves the page on `https://` port 8443 too (Remote access, below), making a password
  if there's none, and shows the address and the password (**Address and password…** shows them again).
- **Sign in a phone…:** opens the page with a one-time link and its QR code (Remote access, below), letting other
  computers in first if they aren't.
- **Start when I sign in:** without opening the page.
- **Options…:** a text file with the server's options (those in Run it, above). **Restart** starts it again with them.
- **Log…**, and **Quit hl2trx server**, which lets the radio go and stops the server.

If the server fails, a message says why. Its options and log are beside the database (Settings, below), which is the one
the program run from a terminal uses, so run one or the other. On Windows, setup asks whether to let it through the
firewall on private networks. On a network that Windows calls public it asks, the first time other computers are let in:
choose Allow, or they can't connect.

### As a service on Linux

**The `.deb`** installs the service `hl2trx`, enables and starts it, and restarts it on an update. It's the same service
as the script's (next), with the same user, data in `/var/lib/hl2trx`, options in `/etc/default/hl2trx` and udev rule;
the program is `/usr/bin/hl2trx`. On a desktop, **hl2trx** in the applications menu opens its page. It makes a password
for other computers if there's none, which this shows:

```sh
sudo -u hl2trx hl2trx --db /var/lib/hl2trx/hl2trx.db --show-password
```

On a computer set up by the script it takes over, with the data, options and password as they were (not from one set up
with the script's `--user` or `--data`: it says so and changes nothing). `sudo apt remove hl2trx` takes it away;
`apt purge` its options too. The data, with the logbooks, always stays.

`package/install-linux.sh` (the one line in Install, above) installs it as a systemd service that starts with the
computer, and updates it: run it again at any time (it changes only what isn't as it should be, and restarts the
service only when something new went in).

```sh
curl -fsSL https://raw.githubusercontent.com/madpsy/hermeslite2/main/transceiver/package/install-linux.sh | sudo sh
```

It downloads the latest release for the computer (x86_64 or arm64), checked against the release's `SHA256SUMS`, and
installs ALSA's library if it's missing.

- **Where:** the program in `/opt/hl2trx` (the one before kept as `hl2trx.prev`); the database, `hl2trx.db`, and
  everything kept beside it (`tls/`, `whisper/`, `wsprnet/`) in `/var/lib/hl2trx`; the server's options in
  `/etc/default/hl2trx`, made once and then yours to edit; its log: `journalctl -u hl2trx -f`.
- **As whom:** its own user, `hl2trx` (no login, no home, no root), with the groups for serial ports (`dialout`;
  `uucp` on Arch), for an amplifier or tuner, and for the computer's sound devices (`audio`). It may open ports below
  1024 (`--https 0.0.0.0:443`) and nothing else a normal user can't. Serial ports are listed by their stable names
  (`/dev/serial/by-id/...`). The installer says if ModemManager or brltty is running: both take serial ports
  (ModemManager probes each new one with modem commands).
- **Controllers plugged into it:** the installer adds a udev rule, `/etc/udev/rules.d/70-hl2trx-controllers.rules`,
  giving the service's group the `/dev/hidraw*` devices of the E-Coder panel (USB 1fc9:0003), the Icom RC-28
  (0c26:001e) and the ELAD TM-2 (1721:0614), which are root's alone
  otherwise; MIDI controllers need only the `audio` group. `--no-controllers` in `HL2TRX_ARGS` stops the server
  looking for them; `--uninstall` takes the rule away.
- **The computer's own sound devices** (only for playing receivers or taking a microphone at the server; pages'
  audio needs none of this): as `hl2trx`, ALSA's devices directly, which suits a computer without a desktop. On a
  desktop, the devices belong to the logged-in user's sound server (PipeWire, PulseAudio): install it as that user,
  `--user NAME`, and the service reaches their sound server (lingering is turned on for them, so it's there from boot
  without a login).
- **Ports:** `--https` and `--listen` in `/etc/default/hl2trx` (`HL2TRX_ARGS`), then `sudo systemctl restart hl2trx`.
- **The password:** the installer makes one if none is set, and shows the one in use each time it runs (and says if
  it's weak). Another: set in the page on the server's own computer, or `--set-password` (Remote access, below), or
  `HL2TRX_TOKEN=` in `/etc/default/hl2trx` (readable by root only). Behind a reverse proxy on the same computer, see
  Remote access too.
- **Its name on the network:** the server answers for `hl2trx.local` itself (multicast DNS, beside Avahi if it's
  there), so the page is at `https://hl2trx.local:8443/` from any computer on the same network, whatever this one is
  called; the certificate has the name too. `HL2TRX_MDNS=` in `/etc/default/hl2trx`: another name, or `off`. If another
  computer on the network has the name already, this one takes `hl2trx-2.local` (its log says so).
- **Found on the network:** a server whose pages can be opened from other computers also announces itself (DNS-SD, the
  service `_hl2trx._tcp`), on every system and whatever its name, so that the desktop app lists it, and any others,
  by themselves. `--no-announce` turns that off.

Options (after `sh -s --` when piped): `--version v0.6.1` (a release, not the latest), `--from FILE` (a release archive,
its folder or the program, instead of downloading), `--user NAME` and `--data DIR` (another user, or an install's data
where it is already), `--no-start`, and `--uninstall` (the service and program go; the data, options and user stay).

## Sessions

Everything the page remembers (its layout, receivers, profiles, memories, voice keyer messages, recordings, ...) is
kept on the server, in a saved session; the browser keeps nothing. When the page loads it lists the sessions: open
one, or start a new one. Any browser that opens a session looks as it was left, and shares its radio: open yours on
the laptop and it joins the radio the shack PC is using. Each session is someone's own: two people use two sessions
(and two radios). The session open is in the page's address, so a reload carries on with it; Switch, in the status
bar, goes back to the list.

The first time a browser that kept settings itself opens the page, a new session can start from them (they then move
to the server).

## Settings

Every setting is made in the page. The station's own are in the Radios window: each radio's name, receive only,
clock reference, MAC address, calibration, OC pins and filter board, power calibration, transverters and transmit limits (region,
power, SWR, time-outs, temperatures, the antenna tuner); adding a radio by address (one discovery doesn't reach) and removing one; and
the remote-access password.

The server keeps them, with the sessions, in one SQLite database, `hl2trx.db` in the platform's data directory
(`~/Library/Application Support/hl2trx` on macOS, `~/.local/share/hl2trx` on Linux, `%APPDATA%\hl2trx` on Windows). It
isn't edited by hand. A `config.toml` from before is imported into a new database once, and renamed
`config.toml.imported`.

### A Xiegu XPA125B with xpa125b-lite

[xpa125b-lite](https://github.com/madpsy/xpa125b-lite) keys a Xiegu XPA125B and sets its band from the radio: PTT from
the HL2's TX line (EXTTR), the band from the HL2's UART or, in its rigctl and hybrid modes, from this server's CAT port
(4532; a page must have **CAT** on in the status bar). There's no link to the amplifier here, so it's set up as a gain,
and its tuner as a generic one that tunes through it. These settings work with it:

| Where | Setting | Value |
|---|---|---|
| Radios → Linear amplifier | Gain only | 13 dB |
| Radios → Antenna tuner | Type | Generic |
| | Maximum SWR | 1.6:1 |
| | Longest | 6 s |
| | On a band change | Instant |
| | While the tuner tunes | Through it, at the tune level |
| Radios → Transmit limits | Power | 5 W |
| | Reflected | 2 W |
| | SWR back-off, trip, grace | 2:1, 3:1, 2 s |
| | Time-outs: transmit, tune | 180 s, 60 s |
| Drive panel | Drive | 13 |
| | Tune level | −12 dB |

With these, a tune (the ATU button, a band change, or Tune) is about 0.2 W from the radio and about 4 W from the
amplifier, the amplifier keyed as for any transmission. The tuner's SWR is the radio's own reading, since nothing reads
the amplifier's. Drive and the tune level are kept per radio in the session; the rest is the radio's, in the Radios
window.

## UberSDR receivers

A receiver can be an UberSDR instance instead of the radio: no radio is needed to listen, and with one you transmit on
it as usual while hearing yourself elsewhere. Add one from the UberSDR window (the radio picker's UberSDR… button, or
the receiver strip's Add receiver…): instances on this network, the public list (as a table or on a map; sorted by
distance from
your locator, free places or the list's SNR, its FT8 average over the HF bands; filtered to free ones, ones open
without a password, GPS locked), or an address. A row's key takes a password for that instance before listening: tried there first (one it
refuses isn't kept) and saved with it. Saved instances are the server's, shared by every session; a password is kept
by the server, sent only to its instance and never to a page.

The server makes the connection, so the receiver works as any other: noise reduction, EQ, the squelch, the decoders,
recording and the mixer. Its audio comes lossless by default, or as Opus over a slow link; in I/Q, its depth is set
by how far under the band's noise the rounding stays (15 dB by default, or lossless). The pane in focus draws the
selected UberSDR receiver's spectrum and waterfall from the instance (with no radio, the overview too), as many of
them as the instance allows a listener.

The receiver's badge, beside its frequency, shows the connection and the instance's limits: the time left in the
session or the day, and a prompt before the instance lets an idle listener go. A dropped link is retried by itself; a
session that ended has a Resume button, which connects again with the same tuning, decoders and mix. Receivers on
instances come back with the session.

Some instances ask for a human check first (the lists mark them). The badge then has a **Do the check** link, to the
instance's own page in a new tab: do its check there and the receiver connects by itself. The instance gives a pass,
good for a day unless its owner chose otherwise, so you aren't asked each time. The pass is the session's own (another
session does its own check), covers four receivers at once, and is kept by the server, never sent to a page or put in a
backup.

## KiwiSDR (Offload) receivers

A receiver can also be a KiwiSDR running [kiwi-offload](https://github.com/madpsy/kiwi-offload), which replaces the
KiwiSDR's own software. A KiwiSDR running its stock software can't be used: hl2trx says so when it's given one.
kiwi-offload's kbridge (TCP 9073) sends raw I/Q, and each receiver takes a slice of the band from it (about 104 kHz,
or wider for I/Q) and runs it through this server's own receiver chain. Every receiver control works as it does on
the radio: modes and filters, noise blanker and reduction, notches, the squelch, the decoders, recording and the
mixer. Each sample is dated by the box's clock, from GPS when it has a fix.

Add one from the KiwiSDR (Offload) window (the radio picker's KiwiSDR (Offload)… button, or the receiver strip's
Add receiver…).
It lists boxes found on this server's networks (by a scan for kbridge, and by mDNS, which kiwi-offload's installer
advertises) and saved ones. You can also enter an address. Saved boxes belong to the server and are shared by every
session, each with its own calibration in dB. The box's attenuator is set on its own admin page.

kbridge serves one host at a time. The server attaches to a box while it has receivers there, shared by every
session, and lets go 30 s after the last one closes. It never takes a box from another host: the receiver says who
has it ("in use by …") and tries again by itself. A slice the box refuses (its link full, or no DDC free) ends the
receiver until it's retuned or resumed. The pane in focus draws the receiver's slice while it fits. A pane zoomed in
elsewhere (1.96 MHz across or less) draws the box's own zoomable waterfall, which its web server (kweb, on 8073)
serves as its web page gets it. hl2trx joins it as a listener with no audio, and leaves 15 s after no pane needs it.
Like any listener, it starts the box's default band window and counts towards its listeners. Wider panes draw the
whole band, from the box's raw ADC snapshots run through this server's FFT. The receiver's badge shows the slice,
the link's use, GPS, an ADC overload and whether to hear it while transmitting (muted by default, as the radio's
receivers are).

Each receiver can instead be demodulated by the box ("Demodulated by: the KiwiSDR", in the window, or on the badge
while it runs; remembered for each box). hl2trx then joins the box's web server as a listener, as its web page does,
with one receiver set and tuned from this one's settings. It doesn't use kbridge, so it shares the box with that
listener's other users (up to the box's limit) rather than taking it from them. The box's demodulator sets what's
available: USB, LSB, CW, AM, SAM (either sideband), FM and I/Q, passbands up to ±12 kHz, Fast or Slow AGC or a fixed
gain, and its noise blanker. Noise reduction, EQ, the squelch (on the box's SNR), the decoders, recording and the
mixer still run here. Controls the box doesn't have are greyed out, and switching a receiver to the box first fits
its settings (RADE becomes USB, Medium AGC becomes Slow, a wider filter is narrowed). Its panes draw the box's web
waterfall, each over a listener of its own. A frequency no source on the box can cover just now silences the
receiver, and says so, until it's retuned.

## Receivers on another HL2

A session's receiver can also run on another of the station's HL2s, beside the session's radio: Add receiver… in
the receiver strip lists them under Another HL2. The server holds that radio receive only (nothing transmits on it) while receivers
use it, and lets it go with the session's radio. The receiver runs through the same chain as the radio's own, so
every control works, diversity included: a receiver on the second radio can take the session's radio, or another,
as its partner. Its panes draw that radio's band and zoom as the session radio's do. When the two are paired for
diversity with their clocks wired together, it is tuned by the session radio's frequency calibration.

The radio can be the session radio's diversity partner and carry receivers at the same time: it is held once for
both. While it's a partner its receive filters follow the session radio's, so a receiver on it tuned to another band
hears through those filters (its badge says so). Its gain is held while the session's radio transmits, and its
receivers are muted then unless set to be heard. Receivers on another HL2 are remembered with the session's radio
and come back when it's taken again.

## USB SDRs: SDRplay and Airspy HF+

An SDRplay RSP or an Airspy HF+ plugged into the server's own USB can be a receiver: Add
receiver… lists them under USB SDR. The server takes the device's I/Q and runs its own receiver on it, so every
control works as on the radio's, and any number of receivers share one device, its window placed to cover them (one
outside it is silent until tuned back in). No radio is needed to listen. Each device has its settings, saved by the
server for every session: a name, a calibration, the gain (this server's loop, the device's own AGC, or a fixed gain),
the antenna (an RSP's ports, an RSPduo's tuner 1 50 Ω or Hi-Z), an RSP's notches and bias-T, an Airspy's attenuator
and preamp, and the most samples a second its window may take (the fastest by default; less to spare the CPU). An
RSPduo appears as its two tuners; both can run at once, each then limited to 1.4 MHz (2 MS/s). An RSP needs
SDRplay's API service installed (3.15 or newer). The Airspy HF+'s library is built in: on Linux it needs its udev
rule, on Windows the WinUSB driver (Airspy's, or put on with Zadig). Check, in the USB SDRs window, tests each kind
layer by layer (USB, its library, its service, a stream) and says what to fix.

A receiver on an RSPduo's tuner can run diversity with the other tuner (its Diversity switch, as a radio's receiver
has): the two tuners run from the RSPduo's one clock and number their samples in one count, so they're lined up to
the sample with nothing to pair, wire or search for, and the Diversity window works as for two HL2s (Null, Peak, A,
B, Stereo, Highest SNR). Both tuners then run at once at 2 MS/s, so panes on either are narrower. The second tuner
takes its own saved settings (its antenna, gain and notches). A retune of either moves the phase between them, which
Null or Peak kept adjusting follow by themselves. On air, 909 and 810 kHz nulled by 33 and 28 dB.

## Transcription

Speech is recognised in the browser, by whisper.cpp in WebAssembly; no audio leaves your machines. The server fetches
a speech model the first time it's used (about 60 MB for Base, the usual one) and keeps it in `whisper/` beside the
database, so every page has it from then on and no internet is needed.

It runs on up to four processor threads where the browser allows it, which takes a page opened at `localhost` or over
HTTPS. At a plain `http://` address on the network it has one, and may fall behind long overs on a slow computer: a
smaller model keeps up, or use TLS.

## Remote access

The server listens on localhost only unless told otherwise. For other computers, serve it over https too, and open
`https://` and the server's address or name, with the port, there:

```sh
./hl2trx --https 0.0.0.0:8443
```

(`--listen 0.0.0.0:8073` is plain http, where browsers allow no microphone.) The certificate is the server's own,
made on first use: the browser warns that it doesn't know it, once, and can be told to go on. For no warning (and for
Safari, iPhones and iPads, which may not go on), install the server's certificate authority on that device, from
`/ca.crt` on the same address, after comparing its fingerprint with the one the server prints on starting. It's kept in
`tls/` beside the database: keep `ca.key` to yourself, since whoever has it can pass for any site to a device that
trusts the authority.

The page installs as an app, with its own window and icon: in Chrome or Edge, Install in the address bar's menu; on an
iPhone or iPad, Share → Add to Home Screen; on Android, Add to home screen. Browsers offer it on `https://` (or
localhost), not plain http, and only once they trust the certificate: with the server's own, install its authority on
the device first (above). **How to install as an app** on the sign-in page has the download and each device's steps.

Localhost is open: that is the operator at the radio (reached by a loopback name, `localhost` or `127.0.0.1`, with no
proxy saying it forwards someone else). Anyone else signs in with the password set in Radios → Remote access (from the
server's own machine), or given with `--token` (or the `HL2TRX_TOKEN` environment variable, which keeps it out of the
process list). A password set in the page needs 12 or more characters with three of: lower case, upper case, digits,
symbols; **Generate** makes one that does (copy it with **Copy** and keep it somewhere safe).

From the command line, with the server stopped (it refuses while one runs on the same database), then started again
without it:

```sh
./hl2trx --set-password          # asked for twice, not shown, the same rule
./hl2trx --set-password auto     # a new one, shown
./hl2trx --show-password         # the one in use (it may run beside the server)
sudo systemctl stop hl2trx && sudo -u hl2trx /opt/hl2trx/hl2trx --db /var/lib/hl2trx/hl2trx.db --set-password \
  && sudo systemctl start hl2trx # as the service (run as its user, so the files it makes stay the service's)
```

Without a password, other computers on your own network (private addresses) may listen but never transmit, and none
from the internet may connect at all. Signing in gives the browser a session cookie for 30 days (until the password
changes; a restart of the server signs nobody out); "Sign out" is in the status bar. After five wrong passwords from an internet
address, it can't sign in for five minutes.

Beyond your own network: the internet link (below), a VPN, your router forwarding the https port to the server (forward
https only: over plain http the password crosses the internet unencrypted), or a reverse proxy. **A reverse proxy on the
same computer must say whom it forwards** with `X-Forwarded-For`: Caddy, Traefik and Apache do by default; nginx needs
`proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;`. Without it, every visitor arrives from this computer
by a loopback name and is taken for the operator, with no password. Where that can't be made sure of, start the server
with `--no-local-trust`: nobody is the operator then, this computer included, and everyone signs in (the password is
then given with `--token` or `HL2TRX_TOKEN`, since it's set from a page on this computer otherwise).

### One-time links

**One-time link**, on the list of sessions (**Sign in another device**) and in the Radios window, signs in a phone or
another computer without the password: scan the QR code with the phone's camera, or **Copy** the link and open it on the
other device. Each works once, within an hour, and stops working when **New link** or **Cancel** is pressed or the password
changes. The page says which device used it, and **Not mine: sign it out** does that at once.

- The device is then signed in for 30 days, or until it's signed out: it can use the radios and transmit. The password
  isn't in the link, and what decides who gets in stays with this computer and those signed in with the password: a
  device signed in by a link can't make links, kick anyone, block an address, turn the internet link on or off, or take
  a backup (it has the password in it).
- A device on this network gets the server's address there (it has to be served to other computers: `--https`, above);
  with the internet link on, choose **Internet** for one anywhere else.
- The QR code signs in as soon as it's scanned. The copied link asks first, with a button, so that a mail or chat
  program that opens links to look at them doesn't use it up. Until it's used, whoever has the link can use it: send
  it as you would a password.

### From the internet

**Internet link**, under the list of sessions, gives the server a web address that works from anywhere: a Cloudflare
quick tunnel, with no account and nothing to set up on the router. It's off until turned on there (or with `--tunnel`),
and stays as it was left when the server restarts. The link is shown there and in the server's log (`tunnel: up: the
internet link is https://…`; as a service: `journalctl -u hl2trx | grep 'tunnel: up'`); it's a new one each time the
link or the server starts.

- It needs the remote-access password, one that meets the rule above (an older, weaker one keeps working on your own
  network, but the link won't turn on with it), and through it nothing is given without signing in, listening
  included. After five wrong passwords an address can't sign in for five minutes. Whoever has the password can
  transmit.
- Turned off from a page that came through the link, it cuts that page off (it asks first), and it can be turned on
  again only from the server's own computer or network.
- The first time, the server downloads Cloudflare's program, cloudflared (20 to 55 MB, from its releases on GitHub,
  checked against the SHA-256 in this build), and keeps it in `tunnel/` beside the database. On a computer that can't
  download it, put `cloudflared` beside the server.
- The traffic goes through Cloudflare, under its terms; its free tunnels come with no promise of staying up.

### Who's connected

Each session in the list shows who is on it now, by address and browser (the whole of what the browser calls itself is in
its tooltip), and whether they came by a one-time link. **Kick** (then again, to confirm) disconnects them at once, a
transmission of theirs included, and signs that browser out: to come back it needs the password, or a new one-time link.
Somebody who knows the password can sign in again, so change that to keep them out. **Access log**, at the top of that list, has the
visits of the last 90 days (a row a visit, not a request), sign-ins and wrong passwords included, to pages with full
access. From there an address can be blocked: it's disconnected at once (a transmission of its ends) and gets nothing
from the server until it's unblocked. This computer and private networks can't be blocked, nor can the address you're
connected from. Five wrong passwords block an address from signing in for five minutes; pages already signed in there
carry on. An IPv6 address counts as its whole /64 network. The CAT, TCI, KISS and HPSDR ports have no sign-in and
aren't covered.

## Programs: CAT and TCI

Programs control the radio through a browser, on the server's computer or another on the network (the ports listen on
every interface): the one with **CAT** on in the status bar (the
latest turned on serves). Its VFOs, mode and transmitter are theirs to change, with the browser's microphone (or a
virtual audio cable) as the transmit audio.

- **CAT:** rigctld (Hamlib "NET rigctl", port 4532) for WSJT-X, fldigi and loggers, and the Kenwood TS-2000
  dialect (port 4531). The ports listen only while a browser serves CAT: with CAT off in every browser they
  close and the programs on them are disconnected. A page reloading keeps them open for 10 s.
- **TCI** (`ws://SERVER:40001`): CAT with the receiver's audio, and the program's own audio when it transmits, for
  JTDX, MSHV, SDC, CW Skimmer and loggers. Also I/Q at 48, 96, 192 or 384 kHz round the DDS, from a receiver of the
  program's own on the serving browser's radio: it shares a DDC when within one's span, or takes one; the DDC cells
  in the status bar show TCI's in violet. The **TCI** button switches the port on or off for every browser (off
  disconnects the programs); signed-in operators only.

`--cat`, `--cat-kenwood` and `--tci` set the addresses, or `off`: none has a sign-in, so on a network that isn't
yours keep them to the server's computer (`--cat 127.0.0.1:4532 --cat-kenwood 127.0.0.1:4531 --tci 127.0.0.1:40001`).
HPSDR (`--hpsdr`, port 1024) is the same.

## Programs: packet radio (KISS)

Packet programs (APRS clients, terminals, BBS and node software) use hl2trx as a KISS TNC over TCP, port 8100 on every
interface. In the browser that has the radio, press **KISS** in the status bar (or **KISS TNC** in a Packet decoder). The
port is open while that switch is on, whoever uses the radio; it's kept for each radio, off until you turn it on. The
button shows how many programs are connected, and **TX** when they may transmit. A second radio's port is 10 up (8110),
and so on, as for CAT and TCI.

- **What they hear:** every frame heard by the packet decoder marked **TX**, on KISS port 0. The other decoders' frames
  are only in their windows. The decoders run in the page: with none open, or none marked TX, programs hear nothing.
  [`hl2trx-packet`](../packet-client/README.md) decodes without a browser. Up to eight programs at once, each gets
  everything.
- **What they send:** nothing, until **Programs only listen**, in a Packet decoder, is switched to **Programs may
  transmit** as well. Then a data frame for port 0 (the only one) goes out as the decoder marked TX is set: its modem,
  frequency, sideband (or FM), level and TXDELAY, with the transmitter settings, limits and band plan of the browser that
  has the radio (its band's drive, where drive is kept by band). Frames waiting go in one transmission, up to the
  transmit time-out, then in another. Pressing TX in another decoder's window drops what was waiting.
- **When:** by carrier sense with the slot time and persistence set in the decoder, and never while the radio is
  transmitting anything else. A frame that has waited five minutes is dropped. The programs' frames, and why any was
  dropped, show in that decoder.
- **What they may set:** TXDELAY, persistence, slot time, TXtail and full duplex (commands 1 to 5), as the KISS paper
  asks. While that program is connected and programs may transmit, they hold in place of the decoder's for all that
  packet sends, and show under **KISS TNC**; then the decoder's are back. Full duplex means it doesn't wait for a
  clear channel. SetHardware and "exit KISS" are ignored. Frames may have up to 2,048 bytes (1,023 of data with IL2P,
  less with ARDOP and BPSK FEC).
- **ACKMODE** (command 12) is answered to the program that sent the frame, once the transmission it went in is over.
- When another user takes the radio the programs are disconnected, and connect again to its new user's decoder.

`--kiss` sets the address, or `off`. It has no sign-in: whoever reaches the port can transmit once that is switched on,
so on a network that isn't yours keep it to the server's computer (`--kiss 127.0.0.1:8100`).

## Build

Needs Rust (stable) and Node 20 or later.

```sh
cd web && npm ci && npm run build      # the client, built into the server next
cd ../server && cargo build --release  # target/release/hl2trx
```

Tests: `cargo test --workspace` in `server`, `npx vitest run` in `web`.

## Packages

`package/package.sh` builds the release archives and the installers into `package/out`:

```sh
package/package.sh macos            # macOS universal (arm64 + x86_64): .zip and .dmg, on a Mac
package/package.sh linux windows    # Linux x86_64 and arm64: .tar.gz and .deb; Windows x86_64: .zip and setup,
                                    # in Docker on an x86_64 Linux host
```

The installers' parts: `package/macos-app.sh`, `package/build-deb.sh` (tried on Debian and Ubuntu by
`package/test-deb.sh`), `package/windows-server.nsi`, and `server/crates/tray`, the menu bar and tray program.

From a Mac the Linux and Windows builds run over SSH on `BUILD_HOST` (the source is copied there).
