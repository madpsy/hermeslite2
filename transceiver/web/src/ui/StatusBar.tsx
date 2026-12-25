import { useRef } from 'react';
import { signOut, switchSession } from './SignIn';
import { refsText } from '../engine/clock';
import { fmtMs } from '../engine/latency';
import { notify, useStore } from '../store';
import { GainControl, OverloadLamp, gainRadioOf } from './Gain';
import { LinkLoss } from '../engine/linkloss';
import { DevicesButton } from './Devices';
import { RecButton } from './Recordings';
import { HostFigures } from './HostStats';

const SOURCES = ['Snapshot', 'DDC', 'DDC narrow', 'Snapshot (no free DDC)', 'TX monitor', 'Loopback', 'UberSDR', 'KiwiSDR (Offload)', 'USB SDR'];

/** A value padded to `n` characters (the bar's values are monospaced, kept from collapsing: a value going from 99 to
 * 100 doesn't move what's beside it). */
const pad = (v: string, n: number) => v.padStart(n);

function fmtHz(hz: number): string {
  if (hz >= 1e6) return `${(hz / 1e6).toFixed(hz >= 10e6 ? 4 : 5)} MHz`;
  if (hz >= 1e3) return `${(hz / 1e3).toFixed(2)} kHz`;
  return `${hz.toFixed(1)} Hz`;
}

function Item({ label, children, warn }: { label: string; children: React.ReactNode; warn?: boolean }) {
  return (
    <div className={`st ${warn ? 'warn' : ''}`}>
      <span className="st-l">{label}</span>
      <span className="st-v">{children}</span>
    </div>
  );
}

export function StatusBar() {
  const s = useStore((x) => x.status);
  const auth = useStore((x) => x.auth);
  const saved = useStore((x) => x.savedSession);
  const savedError = useStore((x) => x.savedError);
  const view = useStore((x) => x.view);
  // (the focused pane drawing another HL2 beside the radio: its name, as the source is that radio's)
  const onHl2 = useStore((x) => x.receivers[x.paneSources[x.layout.focus] ?? 0]?.radioRx?.name);
  const kbps = useStore((x) => x.linkKbps);
  const latency = useStore((x) => x.latency);
  const lineRate = useStore((x) => x.lineRate);
  const set = useStore((x) => x.set);
  const connected = useStore((x) => x.connected);
  const clipping = (s?.adcClips ?? 0) > 0;
  // Stream losses over the last second: amber only past 1% of the datagrams (some loss is normal).
  const loss = useRef(new LinkLoss());
  if (s) loss.current.push(Number(s.lost), Number(s.datagrams), Date.now());
  const losing = !!s && loss.current.warn(Date.now());
  return (
    <footer className="status">
      {!connected && <div className="st fault">Not connected to the server</div>}
      <div className={`adc ${clipping ? 'clip' : ''}`} title="ADC peak over the last second">
        <span className="st-l">ADC</span>
        <span className="adc-bar">
          <span style={{ width: `${Math.max(0, Math.min(100, ((s?.adcPeakDbfs ?? -60) + 60) / 60 * 100))}%` }} />
        </span>
        <span className="st-v">{s ? `${pad(s.adcPeakDbfs.toFixed(1), 6)} dBFS` : pad('---', 11)}</span>
        <OverloadLamp />
      </div>
      <BarGain />
      <Item label="Source">
        {view ? `${SOURCES[view.source] ?? '?'}${view.windows.length ? ` ${view.windows.join(',')}` : ''}${onHl2 ? ` · ${onHl2}` : ''}` : '---'}
      </Item>
      <Item label="RBW">{pad(view ? fmtHz(view.rbwHz) : '---', 11)}</Item>
      <DdcBudget />
      <label className="st">
        <span className="st-l">Lines/s</span>
        <select value={lineRate} onChange={(e) => set({ lineRate: Number(e.target.value) })}>
          {[1, 2, 5, 10, 15, 20, 25, 30].map((r) => (
            <option key={r} value={r}>
              {r}
            </option>
          ))}
        </select>
      </label>
      <CatSwitch />
      <TciSwitch />
      <KissSwitch />
      <HpsdrSwitch />
      <DevicesButton />
      <RecButton />
      <span className="grow" />
      {s && s.clock && (
        <Item label="Clock" warn={s.clock.includes('retrying')}>
          <span title={`ADC clock: ${s.clock}${s.clockPpm !== undefined ? ` (${s.clockPpm >= 0 ? '+' : ''}${s.clockPpm.toFixed(1)} ppm against the server's clock)` : ''}; CL2 output ${s.clockOut}; ${refsText(s.timeRefs)}`}>
            {s.clock.startsWith('crystal') ? (s.clock.includes('retrying') ? 'crystal (ref. failed)' : 'crystal') : s.clock.replace(' on CL1', '')}
            {s.clockOut && s.clockOut !== 'off' ? ` · CL2 ${s.clockOut}` : ''}
          </span>
        </Item>
      )}
      <Item label="Radio link" warn={losing}>
        <span title={s ? `Over the last second: ${loss.current.datagrams} datagrams, ${loss.current.lost} lost (amber past 1%). Since the stream started: ${s.lost} lost of ${Number(s.datagrams) + Number(s.lost)}.` : undefined}>
        {s ? `${pad(s.streamMbps.toFixed(0), 3)} Mb/s · ${pad(s.snapshotsPerS.toFixed(0), 3)} snap/s · lost ${String(loss.current.lost).padEnd(5)}` : '---'}
        </span>
      </Item>
      <Item label="Client link" warn={latency?.ms === null}>
        <span
          title={
            !latency
              ? undefined
              : latency.ms === null
                ? 'The server isn’t answering this page’s pings'
                : `What this page receives, and the time a message takes between it and the server, one way: half the round trip of ${fmtMs(latency.ms * 2)} ms, measured twice a second on the connection the audio and spectrum come by. Over the last 3 s: ${fmtMs(latency.lo)}–${fmtMs(latency.hi)} ms one way.`
          }
        >
          {`${pad(kbps.toFixed(0), 5)} kb/s · ${latency?.ms === null ? 'no reply' : `${pad(latency ? fmtMs(latency.ms) : '--', 3)} ms`}`}
        </span>
      </Item>
      {connected && <HostFigures />}
      {saved && (
        <span className={`session-chip ${savedError ? 'warn' : ''}`} title={savedError ?? 'Everything this page remembers is kept in this session, on the server'}>
          <span className="session-label">Session</span> {saved.name}
          {savedError && ' · not saved'}
          <button className="btn" onClick={switchSession} title="Back to the session list, to open another">
            Switch
          </button>
        </span>
      )}
      {auth === 'token' && (
        <button className="btn signout" onClick={signOut} title="Sign this browser out of the server">
          Sign out
        </button>
      )}
    </footer>
  );
}

/** A DDC only the skimmer is on: given up the moment anything else needs it, so as good as free. */
export function skimOnly(w: { skim: string[]; receiverIds: number[]; viewIds: number[]; tci: boolean; hpsdr: boolean }): boolean {
  return w.skim.length > 0 && !w.receiverIds.length && !w.viewIds.length && !w.tci && !w.hpsdr;
}

/** The DDCs: one cell each (what it's on, and for whom); how many are free. Receivers and zoomed panes within a
 * window's 768 kHz share it; a band elsewhere takes another. */
function DdcBudget() {
  const windows = useStore((s) => s.windows);
  const receivers = useStore((s) => s.receivers);
  const ws = windows?.windows ?? [];
  const ids = Object.keys(receivers).map(Number).sort((a, b) => a - b);
  const letter = (id: number) => (ids.includes(id) ? String.fromCharCode(65 + ids.indexOf(id)) : `#${id}`);
  const usable = ws.filter((w) => w.state !== 4).length;
  const used = ws.filter((w) => w.state === 2 || w.state === 3).length;
  const skims = ws.filter(skimOnly).length;
  const what = (w: (typeof ws)[number]) => {
    if (w.state === 1) return 'free';
    if (w.state === 4) return 'reserved (PureSignal feedback)';
    const rx = w.receiverIds.map(letter).join(', ');
    const v = w.viewIds.length;
    const users = [rx && `receiver${w.receiverIds.length > 1 ? 's' : ''} ${rx}`, v && `${v} pane${v > 1 ? 's' : ''}`, w.tci && 'TCI I/Q (a program)', w.hpsdr && 'HPSDR slices (a program)', w.skim.length && `the skimmer (${w.skim.join(', ')} m)`]
      .filter(Boolean)
      .join(' and ');
    return `${(w.centerHz / 1e6).toFixed(3)} MHz ±${Math.round(w.rate / 2e3)} kHz${users ? `: ${users}` : ''}${w.state === 2 ? ' (tuning)' : ''}`;
  };
  // (a program's colour first, half the receivers' where this browser's share it; else a pane's own, half the
  // receivers' where one is in it too)
  const kindOf = (w: (typeof ws)[number]) => {
    const rx = w.receiverIds.length > 0;
    if (w.hpsdr || w.tci) return `${w.hpsdr ? 'hpsdr' : 'tci'} ${rx || w.viewIds.length ? 'shared' : ''}`;
    // (the skimmer's: its own, or half whoever's it shares)
    if (w.skim.length) return `skim ${rx ? 'shared' : w.viewIds.length ? 'pshared' : ''}`;
    return w.viewIds.length ? `pane ${rx ? 'shared' : ''}` : '';
  };
  const full = ws.length > 0 && windows?.free === 0 && skims === 0;
  return (
    <div
      className={`st ${full ? 'warn-text' : ''}`}
      title={`The radio's ${ws.length || 10} DDCs, 768 kHz each: receivers and zoomed panes in one DDC's span share it; a band elsewhere takes another. Cyan: receivers; green: a spectrum pane (the wideband spectrum zoomed in, or another pane; half cyan: a receiver in it too); violet: a TCI program's I/Q; rose: an HPSDR program's slices (half cyan: shared with this browser's); orange: the skimmer (half cyan or green: on a receiver's or a pane's, at no cost; all orange: its own, narrower, given up when anything else needs one). ${skims ? `${used} in use, ${skims} of them only by the skimmer, so ${usable - used + skims} there for you. ` : ''}${
        full ? 'All in use: a receiver or pane outside them hears or shows the wideband snapshot until one is free (close a pane, or move a receiver into a band in use).' : ''
      }`}
    >
      <span className="st-l">DDC</span>
      <span className="ddc-cells" aria-label={`DDCs: ${used} of ${usable} in use`}>
        {ws.map((w) => (
          <span
            key={w.index}
            className={`cell s${w.state} ${kindOf(w)}`}
            title={`DDC ${w.index}: ${what(w)}`}
          />
        ))}
      </span>
      {ws.length > 0 && <span className="st-v">{`${pad(String(used), 2)}/${String(usable).padEnd(2)}`}</span>}
    </div>
  );
}

/** An address's port ("ws://127.0.0.1:40011" → "40011"; "" → ""). */
export function portOf(address: string): string {
  const m = /:(\d+)\/?$/.exec(address);
  return m ? m[1]! : '';
}

/** Which radio's ports these are, for the tooltips: the session's (by its slot). */
function radioNote(slot: number): string {
  return `This radio's own (each radio has its own ports, kept for it: ${slot === 0 ? 'the first radio has the server\'s' : `slot ${slot + 1}, the server's +${slot * 10}`}). A program on them only ever reaches this radio, and is disconnected if another session takes it.`;
}

/** TCI: the session's radio's port, on or off for that radio (off disconnects the programs on it). */
function TciSwitch() {
  const t = useStore((x) => x.tci);
  const cat = useStore((x) => x.cat);
  const send = useStore((x) => x.send);
  const access = useStore((x) => x.access);
  const catOn = useStore((x) => x.catOn);
  if (!t) return null;
  const held = !!cat && (!!cat.rigctld || !!cat.kenwood || t.available);
  const fault = t.on && !t.listening && !!t.error;
  const lit = t.on && t.listening;
  const port = portOf(t.address);
  const programs = t.programs === 1 ? '1 program connected' : `${t.programs} programs connected`;
  const title = !t.available
    ? held
      ? 'TCI: the server was started without it (--tci off).'
      : 'TCI: take a radio first (each radio has its own TCI port).'
    : `TCI ${t.on ? 'on' : 'off'}: ${t.address}${lit ? ` (${programs})` : ''}${fault ? `: ${t.error}` : ''}.${lit ? connectedNote(t.clients) : ''} ${cat ? radioNote(cat.slot) : ''} Programs that speak TCI (JTDX, MSHV, SDC, CW Skimmer, loggers) connect to it for CAT, the receiver's audio and I/Q, and transmit with their own audio. Programs reach the radio through your page with CAT on (CAT chooses which page they use${
        catOn ? (cat?.serving ? ': this one)' : ')') : '): turn CAT on in a page of this radio'
      }. ${t.on ? 'Turning it off disconnects them.' : 'For every browser on this radio.'}${access !== 'full' ? ' Sign in to switch it.' : ''}`;
  return (
    <button
      className={`btn tcibtn ${lit ? 'on' : ''} ${lit && t.programs > 0 ? 'linked' : ''} ${fault ? 'warn-text' : ''}`}
      aria-pressed={t.on}
      aria-label={`TCI${port ? ` port ${port}` : ''}`}
      disabled={!t.available || access !== 'full'}
      title={title}
      onClick={() => send({ case: 'tciSet', value: { on: !t.on } } as never)}
    >
      TCI{port ? <span className="btn-port">{port}</span> : null}
      {lit && t.programs > 0 ? <span className="tci-n">{t.programs}</span> : null}
    </button>
  );
}

/** The KISS TNC: the session's radio's port, on or off for that radio (off disconnects the programs on it). Whether
 * programs may transmit is a switch of its own, in a packet decoder's window: kept as it is here, and shown. */
export function KissSwitch() {
  const k = useStore((x) => x.kiss);
  const cat = useStore((x) => x.cat);
  const send = useStore((x) => x.send);
  const access = useStore((x) => x.access);
  if (!k) return null;
  const held = !!cat && (!!cat.rigctld || !!cat.kenwood || k.available);
  const fault = k.on && !k.listening && !!k.error;
  const lit = k.on && k.listening;
  const port = portOf(k.address);
  const programs = k.programs === 1 ? '1 program connected' : `${k.programs} programs connected`;
  const tx = k.on
    ? k.transmit
      ? ' Programs may transmit: any that connects can key this radio by itself.'
      : ' Programs only listen.'
    : k.transmit
      ? ' Programs were left allowed to transmit, and will be once it is on.'
      : ' Programs will only listen.';
  const title = !k.available
    ? held
      ? 'KISS: the server was started without it (--kiss off).'
      : 'KISS: take a radio first (each radio has its own KISS port).'
    : `KISS TNC ${k.on ? 'on' : 'off'}: ${k.address}${lit ? ` (${programs})` : ''}${fault ? `: ${k.error}` : ''}.${lit ? connectedNote(k.clients) : ''}${tx} That is switched in a packet decoder's window (Decode menu, Packet), under KISS TNC.${
        k.on ? (k.modem ? ` Programs hear and send through ${k.modem}.` : ' No packet decoder is set to transmit: programs hear and send nothing until one is.') : ''
      } ${cat ? radioNote(cat.slot) : ''} Packet programs (APRS maps, terminals, mailboxes) connect to it as KISS over TCP. ${k.on ? 'Turning it off disconnects them.' : 'For every browser on this radio.'}${access !== 'full' ? ' Sign in to switch it.' : ''}`;
  return (
    <button
      className={`btn kissbtn ${lit ? 'on' : ''} ${lit && k.programs > 0 ? 'linked' : ''} ${fault ? 'warn-text' : ''}`}
      aria-pressed={k.on}
      aria-label={`KISS TNC${port ? ` port ${port}` : ''}${k.on && k.transmit ? ', programs may transmit' : ''}`}
      disabled={!k.available || access !== 'full'}
      title={title}
      onClick={() => {
        send({ case: 'kissSet', value: { on: !k.on, transmit: k.transmit } } as never);
        if (!k.on && !k.modem) notify('KISS is on. Programs hear nothing until a packet decoder is set to transmit: tune a receiver to packet, then Decode, Packet (the first has TX; with others running, press TX in one’s window)');
      }}
    >
      KISS{port ? <span className="btn-port">{port}</span> : null}
      {k.on && k.transmit ? <span className="kiss-tx">TX</span> : null}
      {lit && k.programs > 0 ? <span className="tci-n">{k.programs}</span> : null}
    </button>
  );
}

/** The programs connected, by address, for a button's tooltip ("" none). */
export function connectedNote(clients: string[]): string {
  if (!clients.length) return '';
  return ` Connected now: ${clients.join(', ')}.`;
}

/** HPSDR: a program that drives an HL2 (Protocol 1) uses this session's radio; one radio at a time. */
function HpsdrSwitch() {
  const h = useStore((x) => x.hpsdr);
  const send = useStore((x) => x.send);
  const access = useStore((x) => x.access);
  if (!h) return null;
  const port = portOf(h.address);
  const fault = h.on && !h.listening && !!h.error;
  const lit = h.on && h.listening;
  const busy = !h.on && !!h.other;
  const program = h.program
    ? ` A program at ${h.program} has ${h.slices === 1 ? '1 slice' : `${h.slices} slices`} at ${h.rate / 1000} kHz (each a receiver with its share of a DDC: rose in the DDC strip).`
    : ' No program is connected.';
  const tx = !h.on
    ? ''
    : h.canTransmit
      ? ' It may transmit while a page of this radio is open: your PTT, Tune or key stops it; CAT, TCI and VOX wait until it ends.'
      : ' It can’t transmit: this radio receives only.';
  const title = !h.available
    ? 'HPSDR: the server was started without it (--hpsdr off).'
    : busy
      ? `HPSDR is serving ${h.other}: one radio at a time. Turn it off in that radio's session to serve this one.`
      : `HPSDR ${h.on ? 'on' : 'off'}: ${h.address}${fault ? `: ${h.error}` : ''}. Programs that drive a Hermes-Lite 2 over openHPSDR Protocol 1 find this radio as one (up to 384 kHz a slice), and transmit through it.${
          h.on ? program + tx : ' Only one radio can be served at a time, and the protocol has no sign-in: any program on the network can use it while it is on.'
        }${access !== 'full' ? ' Sign in to switch it.' : ''}`;
  return (
    <button
      className={`btn hpsdrbtn ${lit ? 'on' : ''} ${lit && h.program ? 'linked' : ''} ${h.transmitting ? 'tx' : ''} ${fault ? 'warn-text' : ''}`}
      aria-pressed={h.on}
      aria-label={`HPSDR${port ? ` port ${port}` : ''}`}
      disabled={!h.available || access !== 'full' || busy}
      title={title}
      onClick={() => send({ case: 'hpsdrSet', value: { on: !h.on } } as never)}
    >
      HPSDR{port ? <span className="btn-port">{port}</span> : null}
      {lit && h.program ? <span className="tci-n">{h.slices}</span> : null}
    </button>
  );
}

/** CAT: this browser serves its radio's CAT ports (rigctld and Kenwood), or not. */
function CatSwitch() {
  const on = useStore((x) => x.catOn);
  const set = useStore((x) => x.set);
  const cat = useStore((x) => x.cat);
  const ports = cat && (cat.rigctld || cat.kenwood) ? cat : null;
  const port = ports ? portOf(ports.rigctld || ports.kenwood) : '';
  const where = ports
    ? [ports.rigctld && `rigctld (Hamlib "NET rigctl") on ${ports.rigctld}`, ports.kenwood && `Kenwood TS-2000 on ${ports.kenwood}`].filter(Boolean).join(', ')
    : '';
  const who = !ports
    ? ''
    : cat!.serving
      ? ` This page is the one programs go through (CAT, TCI and HPSDR)${cat!.programs ? `; ${cat!.programs === 1 ? '1 program' : `${cat!.programs} programs`} on CAT now` : ''}.`
      : cat!.served
        ? ' Another page of this session is the one programs go through now: turning CAT on here makes it this one.'
        : '';
  const title = !ports
    ? `CAT ${on ? 'on' : 'off'}: ${cat ? 'the server was started without CAT ports (--cat off).' : 'take a radio first: each radio has its own CAT ports.'}`
    : `CAT ${on ? 'on' : 'off'}: ${where}. ${radioNote(ports.slot)}${who}${connectedNote(ports.clients)} Programs such as digital-mode software, fldigi and loggers connect to them to tune this browser's VFOs, change its mode and key its transmitter (with the microphone as the audio: a virtual audio cable). CAT on also makes this page the one TCI and HPSDR programs go through. The ports listen only while a page has CAT on: off in every page on this radio, they close and the programs on them are disconnected (a page reloading keeps them open for 10 s).`;
  return (
    <button
      className={`btn catbtn ${on ? 'on' : ''} ${ports && ports.programs > 0 ? 'linked' : ''}`}
      aria-pressed={on}
      aria-label={`CAT${port ? ` port ${port}` : ''}`}
      title={title}
      onClick={() => {
        set({ catOn: !on });
      }}
    >
      CAT{port ? <span className="btn-port">{port}</span> : null}
      {on && cat?.serving && cat.programs > 0 ? <span className="tci-n">{cat.programs}</span> : null}
    </button>
  );
}

/** The bar's RF gain: the selected receiver's radio's (another HL2 it runs on), else this session's own. */
function BarGain() {
  const radioId = useStore(gainRadioOf);
  return <GainControl radioId={radioId} />;
}
