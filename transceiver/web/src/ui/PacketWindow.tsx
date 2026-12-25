// A packet decoder's window (rendered into its pop-out by App): AX.25. The top as the keyboard modes' (the receiver's
// letter and frequency, packet's dials, Lossless, Stop; a warning, with Fix, when the receiver isn't set as the modem
// needs), and TX: one packet decoder of them all transmits, and is the KISS TNC; whether the channel is in use; the modem, its centre, FX.25 and IL2P, the rest behind More, and the KISS
// TNC's switches behind KISS. The waterfall, the modem's signal marked on it (a click moves it), and a PSK modem's
// symbols beside it. The frames, heard and sent, in one list, one opened by a click (what the monitor says of it, its
// bytes), and beside it the stations heard. Under them a text frame to send. The receivers run in the main window
// (engine/decoders/packet.ts), so they go on with this window closed.

import { memo, useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react';
import { entitle } from '../engine/windows';
import { notify, useRadioName, useStore } from '../store';
import * as V from '../engine/vfos';
import * as vfo from '../engine/vfo';
import * as host from '../engine/decoders/host';
import * as K from '../engine/decoders/packetopts';
import { defaultTo, type PacketInstance, type PacketLine, type PacketState, type Station } from '../engine/decoders/packet';
import { packetTx } from '../engine/decoders/spec';
import * as packet from '../engine/packet';
import * as datatx from '../engine/datatx';
import * as P from '../engine/prefs';
import type { PacketList } from '../engine/prefs';
import { useStation } from '../engine/station';
import { Mode } from '../wire/gen/control_pb';
import { RxTuning } from './PopoutBar';
import * as decwin from './decwin';
import { TextWaterfall, khz } from './TextMode';
import { passband } from './cwpass';
import { NumberBox, Toggle } from './controls';

const NONE: PacketState = { status: 'loading', lines: [], stations: [], busy: false, held: 'listening', waiting: 0, onAir: false, points: new Float32Array(0) };
const noSub = () => () => {};
const noGet = () => NONE;

const LO_HZ = 100;
const HI_HZ = 3500;
const TICKS = [500, 1000, 1500, 2000, 2500, 3000];
/** The peaks cut by more than this are said, dB (the PSK modems: their amplitude moves). */
const LIMIT_DB = 0.3;

const hms = (ms: number) => new Date(ms).toISOString().slice(11, 19);

function useInstance(rx: number): PacketInstance | undefined {
  const [, tick] = useState(0);
  useEffect(() => host.onChange(() => tick((n) => n + 1)), []);
  return host.packetInstance(rx);
}

export function PacketWindow({ rx }: { rx: number }) {
  const spec0 = useStore((s) => s.decoders[rx]);
  const spec = spec0?.kind === 'packet' ? spec0 : undefined;
  const receivers = useStore((s) => s.receivers);
  const kiss = useStore((s) => s.kiss);
  const access = useStore((s) => s.access);
  const chosen = useStore((s) => packetTx(s.decoders));
  // (its audio changing is a reason to look again at what's wrong)
  useStore((s) => s.streams[rx]);
  const r = receivers[rx];
  const inst = useInstance(rx);
  const st = useSyncExternalStore(inst?.subscribe ?? noSub, inst?.get ?? noGet);
  const rootRef = useRef<HTMLDivElement>(null);
  const [more, setMore] = useState(false);
  const [kissOpen, setKissOpen] = useState(false);
  const [to, setTo] = useState(() => P.get('packetTo'));
  const putTo = (v: string) => (setTo(v), P.put('packetTo', v));

  const L = r ? V.letter(Object.keys(receivers).map(Number), rx) : '?';
  const dial = r ? vfo.rxHz(r.params) : 0;
  const p = r?.params;
  const name = spec ? K.packetModem(spec.opts.modem).name : 'Packet';
  const radio = useRadioName();
  useEffect(() => {
    entitle(rootRef.current?.ownerDocument, `Packet ${name} · ${L} ${khz(dial)} kHz · ${radio}`);
  }, [name, L, dial, radio]);

  if (!spec) return <div className="decwin" ref={rootRef} />;
  const o = spec.opts;
  const m = K.packetModem(o.modem);
  // Who transmits: this one, another of the page's, another page's ('': none).
  const away = chosen === rx ? packet.elsewhere(kiss) : null;
  const sends = chosen === rx && away === null;
  const who = away !== null ? `${away}, in another page` : chosen !== null ? `Packet on ${V.letter(Object.keys(receivers).map(Number), chosen)}` : (packet.elsewhere(kiss) ?? '');
  const fm = K.packetFm(o.modem);
  const set = (ch: Partial<K.PacketOpts>) => decwin.setPacket(rx, ch);
  const needs = decwin.packetNeeds(rx);
  const wrong = needs ? receiverSays(needs, m, L, p?.mode) : inst?.problem() ? `${m.name} can’t be read here: ${inst.problem()}` : '';
  const span = K.packetSpan(o);
  const fixed = K.packetFixed(o.modem);
  // (what each extra pair of receivers listens to, too)
  const reach = span && o.pairs ? o.pairs * o.pairHz : 0;
  const onDial = K.onPacketDial(dial)?.hz ?? null;
  const setup = K.onPacketSetup(o);
  const keyed = st.onAir;
  const lit = !!kiss?.on && kiss.listening;
  const status =
    st.status === 'error'
      ? `The receiver failed: ${st.error ?? 'unknown'}${/fetch|404|wasm/i.test(st.error ?? '') ? ' (this build has no packet receiver: npm run build-packet)' : ''}`
      : st.status === 'loading'
        ? 'Loading the packet receiver…'
        : '';

  return (
    <div className="decwin pkt" ref={rootRef}>
      <div className="decbar" role="group" aria-label={`Packet on ${L}`}>
        <span className="popbar-id on" title={`Decoding receiver ${L}`}>
          {L}
        </span>
        <button
          className={`btn pkt-tx ${sends ? 'on' : ''}`}
          aria-pressed={sends}
          aria-label="Transmits"
          disabled={access !== 'full' || keyed}
          title={
            sends
              ? `Packet is sent from ${L}, with this decoder’s modem, and KISS programs hear and send through it. Press to leave it only receiving`
              : `Send packet from ${L}, with this decoder’s modem, and connect the KISS TNC to it. One decoder does at a time${who ? ` (now ${who})` : ''}; the others go on receiving`
          }
          onClick={() => decwin.setPacketTx(rx, !sends)}
        >
          TX
        </button>
        <RxTuning rx={rx} />
        <select
          aria-label="Dial"
          title={keyed ? 'Not while transmitting' : 'Tune to where packet is on HF: the sideband, the modem and its centre set as they are there'}
          value={onDial ?? ''}
          disabled={keyed}
          onChange={(e) => {
            const hz = Number(e.target.value);
            if (hz) decwin.tuneToPacket(rx, hz);
          }}
        >
          {onDial === null && <option value="">Band…</option>}
          {K.PACKET_DIALS.map((d) => (
            <option key={d.hz} value={d.hz} title={d.who}>
              {d.name.replace(/^\d+/, '$& m')} {(d.hz / 1e6).toFixed(5).replace(/0+$/, '')} {d.lsb ? 'LSB' : 'USB'}
            </option>
          ))}
        </select>
        <label className={`dec-check ${fm ? 'dec-check-off' : ''}`} title={fm ? `${m.name} reads nothing but uncompressed audio at 48 kHz (~770 kb/s): always so with it` : "The receiver's audio uncompressed (PCM, 12 kHz, ~190 kb/s) while it decodes: Opus loses weak signals"}>
          <input type="checkbox" checked={spec.lossless || fm} disabled={fm} onChange={(e) => decwin.update(rx, (s) => ({ ...s, lossless: e.target.checked }))} />
          Lossless
        </label>
        <button className="btn dec-stop" title={`Stop decoding ${L} (closes this window${st.waiting ? '; what waits to be sent is dropped' : ''})`} onClick={() => decwin.detach(rx)}>
          Stop
        </button>
      </div>
      {wrong && (
        <div className="dec-warn" role="status">
          <span>{wrong}</span>
          {(needs === 'mode' || needs === 'width') && (
            <button className="btn" title={`Set ${L} as ${m.name} needs it`} onClick={() => decwin.fixPacket(rx)}>
              Fix
            </button>
          )}
        </div>
      )}
      <div className="dec-status rtty-status">
        <Channel st={st} />
        <span className="cw-measure" title="Frames heard and sent, in the list">
          <b>{st.lines.length}</b> frame{st.lines.length === 1 ? '' : 's'}
        </span>
        {st.waiting > 0 && !keyed && (
          <span className="cw-measure pkt-wait" title="They go when the channel has been clear for a moment">
            <b>{st.waiting}</b> waiting to go
          </span>
        )}
        <span className={`cw-status-text ${st.status === 'error' ? 'dec-err' : ''}`}>{status}</span>
        <button
          className={`btn pkt-kiss ${lit ? 'on' : ''} ${kissOpen ? 'open' : ''}`}
          aria-expanded={kissOpen}
          title={`The KISS TNC: other packet programs (mailboxes, APRS maps, terminals) hear and send over the network, through ${sends ? 'this decoder' : who || 'the decoder set to TX (none is)'}`}
          onClick={() => setKissOpen(!kissOpen)}
        >
          KISS TNC {lit ? 'on' : 'off'}
          {lit && kiss.programs > 0 ? <span className="tci-n">{kiss.programs}</span> : null} {kissOpen ? '▴' : '▾'}
        </button>
      </div>
      {kissOpen && <KissPanel through={sends ? 'this decoder' : who} />}
      <div className="txrow rtty-opts pkt-opts">
        <label className="txn" title={`The modem and its error correction together, as HF stations have them, on the frequency you're on. ${setup ? `${setup.name}: ${setup.what}` : 'Now: settings of your own'}`}>
          HF setup
          <select aria-label="HF setup" value={setup?.id ?? ''} disabled={keyed} onChange={(e) => decwin.setPacketSetup(rx, e.target.value)}>
            {!setup && <option value="">Your own</option>}
            {K.PACKET_SETUPS.map((x) => (
              <option key={x.id} value={x.id} title={x.what}>
                {x.name}
              </option>
            ))}
          </select>
        </label>
        <label className="txn" title="The modem: the same as the other stations'. On HF it's AFSK 300 nearly everywhere; on VHF FM, AFSK 1200 or G3RUH 9600">
          Modem
          <select aria-label="Modem" value={o.modem} disabled={keyed} onChange={(e) => decwin.setPacketModem(rx, e.target.value as K.PacketModemId)}>
            {GROUPS.map(([on, label]) => (
              <optgroup key={on} label={label}>
                {K.PACKET_MODEMS.filter((x) => x.on === on).map((x) => (
                  <option key={x.id} value={x.id}>
                    {x.name}
                  </option>
                ))}
              </optgroup>
            ))}
          </select>
        </label>
        {o.modem === 'ardop' && (
          <label className="txn" title="How a frame's data is sent (what's heard is read whichever it is): faster ones need a stronger signal">
            Sent as
            <select aria-label="ARDOP data mode" value={o.ardopMode} disabled={keyed} onChange={(e) => set({ ardopMode: Number(e.target.value) })}>
              {K.ARDOP_MODES.map((a, i) => (
                <option key={a.name} value={i}>
                  {a.name}
                </option>
              ))}
            </select>
          </label>
        )}
        {!fm && (
          <label className="txn" title={fixed !== null ? `${m.name} is always about ${fixed} Hz (it hears stations up to 100 Hz off)` : 'The middle of the signal in the audio, Hz: where it listens and sends (a click on the waterfall sets it)'}>
            Centre
            <NumberBox label="Centre, Hz" className="pkt-num" value={K.packetMid(o)} min={K.PACKET_RANGE.hz[0]} max={K.PACKET_RANGE.hz[1]} step={10} disabled={keyed || fixed !== null} onChange={(hz) => set({ hz })} />
            Hz
          </label>
        )}
        <Correct o={o} set={set} disabled={keyed} />
        <Toggle on={more} label={more ? 'More ▴' : 'More ▾'} title="The rest of the modem's and the TNC's settings" onChange={setMore} />
      </div>
      {more && <More o={o} set={set} kind={m.kind} fm={fm} />}
      <div className="pkt-wf">
        <TextWaterfall
          inst={inst}
          lo={LO_HZ}
          hi={HI_HZ}
          ticks={TICKS}
          pass={fm ? null : passband(p, 0)}
          title={fm ? `${m.name} takes the whole channel: there's nothing to tune in the audio` : fixed !== null ? `${m.name} is always about ${fixed} Hz: tune the receiver to it` : 'Click to move the modem there'}
          onPick={(hz) => {
            if (!fm && !keyed && fixed === null) set({ hz: Math.round(hz / 10) * 10 });
          }}
          marks={(pct) =>
            span && (
              <>
                {reach > 0 && <div className="pkt-reach" style={{ left: pct(span[0] - reach), width: `${((span[1] - span[0] + 2 * reach) / (HI_HZ - LO_HZ)) * 100}%` }} />}
                <div className="pkt-band" style={{ left: pct(span[0]), width: `${((span[1] - span[0]) / (HI_HZ - LO_HZ)) * 100}%` }} title={`${m.name}: ${Math.round(span[0])} to ${Math.round(span[1])} Hz`} />
                <div className="ftwf-mark rttywf-tone" style={{ left: pct(K.packetMid(o)), width: '2px' }} />
              </>
            )
          }
        />
        {m.kind === 'psk' && <Symbols points={st.points} />}
      </div>
      <Frames st={st} dial={dial} fm={fm} onClear={() => inst?.clear()} onTo={putTo} />
      <Send L={L} sends={sends} who={who} onTx={() => decwin.setPacketTx(rx, true)} inst={inst} st={st} o={o} set={set} to={to} putTo={putTo} dial={dial} blocked={wrong} psk={m.kind === 'psk'} />
    </div>
  );
}

const GROUPS = [
  ['hf', 'HF (narrow)'],
  ['wide', 'HF or VHF (a whole voice channel)'],
  ['fm', 'VHF FM only (a wide filter)'],
] as const;

/** What's wrong with the receiver for its modem, in words. */
export function receiverSays(needs: 'mode' | 'width' | 'cant', m: K.PacketModemInfo, L: string, mode: Mode | undefined): string {
  if (needs === 'cant') return `${m.name} can’t be read on ${L}: it needs an FM receiver’s whole audio, and this one is demodulated elsewhere, for speech. Use one of the radio’s own receivers`;
  if (needs === 'width') return `${L}’s filter is too narrow for ${m.name}${m.on === 'fm' ? '' : ' where its centre is set'}`;
  const is = (mode !== undefined && Mode[mode]) || 'another mode';
  return m.on === 'fm' ? `${L} is in ${is}: ${m.name} goes over FM` : `${L} is in ${is}: packet is read and sent on USB, LSB or FM`;
}

/** The channel: in use, clear, or not to be known, and why. */
export function Channel({ st }: { st: Pick<PacketState, 'status' | 'busy' | 'held' | 'onAir'> }) {
  const [cls, text, title] =
    st.status !== 'ready'
      ? ['', '…', '']
      : st.onAir
        ? ['tx', 'ON AIR', 'Sending']
        : st.held === 'transmitting'
          ? ['tx', 'keyed', 'The radio is transmitting: nothing is heard, and nothing sent from here till it stops']
          : st.busy
            ? ['s1', 'channel in use', 'Someone is sending: what waits goes when they stop']
            : st.held === 'listening'
              ? ['', 'listening', 'Listening for a moment before the channel is taken as clear']
              : st.held === 'silent'
                ? ['', 'no audio', 'No audio comes from the receiver: nothing is sent till it does']
                : st.held
                  ? ['', 'not ready', 'The receiver isn’t set as this modem needs it']
                  : ['s2', 'channel clear', 'Nobody is sending: a frame may go'];
  return (
    <span className={`rtty-lock pkt-chan ${cls}`} role="status" title={title}>
      {text}
    </span>
  );
}

/** FX.25 and IL2P, as far as the modem has them. */
function Correct({ o, set, disabled }: { o: K.PacketOpts; set: (ch: Partial<K.PacketOpts>) => void; disabled: boolean }) {
  const fx = K.packetFx25(o.modem);
  const il = K.packetIl2p(o.modem);
  const name = K.packetModem(o.modem).name;
  return (
    <>
      <label className="txn" title={fx ? 'Error correction that plain AX.25 stations can still read' : `${name} has no FX.25`}>
        FX.25
        <select aria-label="FX.25" value={fx ? o.fx25 : 'off'} disabled={disabled || !fx} onChange={(e) => set({ fx25: e.target.value as K.PacketOpts['fx25'] })}>
          <option value="off">Off</option>
          <option value="receive">Read it</option>
          <option value="both">Read and send it</option>
        </select>
      </label>
      <label className="txn" title={il ? 'Stronger error correction, in a frame of its own: plain AX.25 stations can’t read it' : `${name} corrects errors in its own way: no IL2P`}>
        IL2P
        <select aria-label="IL2P" value={il ? o.il2p : 'off'} disabled={disabled || !il} onChange={(e) => set({ il2p: e.target.value as K.PacketOpts['il2p'] })}>
          <option value="off">Off</option>
          <option value="receive">Read it</option>
          <option value="both">Read and send it</option>
          <option value="only">Nothing else</option>
        </select>
      </label>
      {il && o.il2p !== 'off' && (
        <Toggle on={o.il2pCrc} label="IL2P CRC" title="A check after each IL2P frame, that the other stations must have set the same (Europe’s network does): neither reads the other otherwise" onChange={(v) => set({ il2pCrc: v })} />
      )}
    </>
  );
}

/** The settings that are set once, or never. */
export function More({ o, set, kind, fm }: { o: K.PacketOpts; set: (ch: Partial<K.PacketOpts>) => void; kind: K.PacketModemInfo['kind']; fm: boolean }) {
  const num = (k: keyof typeof K.PACKET_RANGE & (typeof K.PACKET_MORE)[number], label: string, unit: string, title: string, step = 1) => (
    <label className="txn" title={`${title} (usually ${K.PACKET_DEFAULT[k]}${unit && ` ${unit}`})`}>
      <span>{label}</span>
      <NumberBox label={label} className="pkt-num" value={o[k]} min={K.PACKET_RANGE[k][0]} max={K.PACKET_RANGE[k][1]} step={step} onChange={(v) => set({ [k]: v })} />
      {unit}
    </label>
  );
  // (ARDOP packet and G3RUH find a signal in ways of their own)
  const own = !fm && o.modem !== 'ardop';
  const usual = K.PACKET_MORE.every((k) => o[k] === K.PACKET_DEFAULT[k]);
  return (
    <div className="pkt-more" role="group" aria-label="More settings">
      <fieldset>
        <legend>Receiving</legend>
        {own && num('pairs', 'Extra receivers each side', '', 'More receivers beside the one in the middle, for stations a little off frequency: each pair takes more of the computer’s time')}
        {own && o.pairs > 0 && num('pairHz', 'apart by', 'Hz', 'How far each is from the next', 5)}
        {own && (
        <label className="txn" title="The treble lifted before it’s read, for signals whose high tone comes weak (usually none)">
          <span>Pre-emphasis</span>
          <select aria-label="Pre-emphasis" value={o.emphasis} onChange={(e) => set({ emphasis: e.target.value as K.PacketOpts['emphasis'] })}>
            <option value="none">None</option>
            <option value="6">6 dB</option>
            <option value="12">12 dB</option>
            <option value="all">All three at once</option>
          </select>
        </label>
        )}
        {o.modem !== 'ardop' && (
        <label className="dec-check" title="A frame that fails its check is tried again with each doubtful bit turned over: more frames read, now and then a wrong one">
          <input type="checkbox" checked={o.bitRecovery} onChange={(e) => set({ bitRecovery: e.target.checked })} />
          Bit recovery
        </label>
        )}
        {K.packetIl2p(o.modem) && (
          <label className="dec-check" title="With IL2P CRC: a frame whose check is wrong is shown, and given to programs, all the same (some have only the check itself damaged, some are wrong)">
            <input type="checkbox" checked={o.il2pKeep} onChange={(e) => set({ il2pKeep: e.target.checked })} />
            Keep IL2P frames with a wrong CRC
          </label>
        )}
        {!fm && num('dcd', 'Channel in use at', '', 'How strong a signal makes the channel “in use”: lower, sooner. Up, if it’s in use when nobody sends; down, if it calls the channel clear over a weak station')}
      </fieldset>
      <fieldset>
        <legend>Sending</legend>
        {num('txdelay', 'TXDELAY', 'ms', 'The time before the first frame, for the other end’s receiver to settle', 10)}
        {num('txtail', 'TXTAIL', 'ms', 'The time after the last frame', 10)}
        {num('slottime', 'Slot time', 'ms', 'How often it looks whether the channel is clear', 10)}
        {num('persist', 'Persistence', 'of 255', 'How readily it sends at each clear slot: 255, at once; 63, a time in four, for a crowded channel')}
        {kind === 'afsk' && num('hiTone', 'High tone raised', 'dB', 'The high tone sent louder than the low one, for a transmitter that rolls it off')}
      </fieldset>
      <button className="btn" disabled={usual} title="These settings, all of them, as they were to begin with (the modem and its centre stay)" onClick={() => set(Object.fromEntries(K.PACKET_MORE.map((k) => [k, K.PACKET_DEFAULT[k]])))}>
        Defaults
      </button>
    </div>
  );
}

/** Where a program connects, by the server's word for it (one that listens everywhere: as this page reached it). */
export function kissWhere(address: string, host: string): string {
  const m = /^(?:\w+:\/\/)?(.*):(\d+)\/?$/.exec(address);
  if (!m) return address;
  const at = /^(0\.0\.0\.0|\[?::\]?|\*|)$/.test(m[1]!) ? host : m[1]!;
  return `${at}:${m[2]}`;
}

/** The radio's KISS TNC: on or off, where programs connect, whether they may transmit, and the decoder it goes
 * `through` ('': none). */
export function KissPanel({ through }: { through: string }) {
  const k = useStore((s) => s.kiss);
  const send = useStore((s) => s.send);
  const access = useStore((s) => s.access);
  const [copied, setCopied] = useState(false);
  if (!k?.available || access !== 'full')
    return (
      <div className="pkt-kissbox" role="group" aria-label="KISS TNC">
        <p>{access !== 'full' ? 'Sign in to use the KISS TNC.' : k ? 'There’s no KISS TNC here: take a radio first (each has its own), or the server was started without it.' : 'The server hasn’t said whether it has a KISS TNC.'}</p>
      </div>
    );
  const put = (on: boolean, transmit: boolean) => send({ case: 'kissSet', value: { on, transmit } } as never);
  const where = kissWhere(k.address, globalThis.location?.hostname ?? '');
  const fault = k.on && !k.listening && k.error;
  const theirs = packet.setByPrograms(k.timing);
  return (
    <div className="pkt-kissbox" role="group" aria-label="KISS TNC">
      <div className="pkt-kissrow">
        <Toggle on={k.on} label={k.on ? 'KISS TNC on' : 'KISS TNC off'} title={k.on ? 'Turn it off: the programs on it are disconnected' : 'Open its port, for packet programs on this network'} onChange={(on) => put(on, k.transmit)} />
        {k.on && k.listening && (
          <>
            <span>
              In the program: <b>KISS over TCP</b>, address <b className="pkt-addr">{where}</b>
            </span>
            <button
              className="btn"
              title="Copy the address"
              onClick={(e) => {
                const nav = e.currentTarget.ownerDocument.defaultView?.navigator ?? navigator;
                void nav.clipboard?.writeText(where).then(() => {
                  setCopied(true);
                  setTimeout(() => setCopied(false), 1200);
                });
              }}
            >
              {copied ? 'Copied' : 'Copy'}
            </button>
            <span className={k.programs ? 'pkt-linked' : 'dim'}>{k.programs ? `Connected: ${k.clients.join(', ') || k.programs}` : 'No program connected'}</span>
          </>
        )}
        {fault && <span className="warn-text">It couldn’t be opened: {k.error}</span>}
      </div>
      <div className="pkt-kissrow">
        <Toggle on={k.transmit} label={k.transmit ? 'Programs may transmit' : 'Programs only listen'} title={k.transmit ? 'Stop programs transmitting' : 'Let programs transmit'} onChange={(t) => put(k.on, t)} />
        <span className={k.transmit ? 'warn-text' : 'dim'}>
          {k.transmit
            ? 'Any program that connects can key this radio’s transmitter, by itself, at any time: only on a network you trust.'
            : 'If you let them, any program that connects can key this radio’s transmitter by itself.'}
        </span>
      </div>
      <div className="pkt-kissrow">
        <span className={through ? 'dim' : 'warn-text'}>
          {through
            ? `Programs hear and send through ${through}, on KISS port 0. Its window may be closed; the page must stay open.`
            : 'No packet decoder is set to TX: programs hear and send nothing until one is.'}
        </span>
      </div>
      {theirs && (
        <div className="pkt-kissrow">
          <span className="warn-text" title="For all that packet sends, while that program is connected; then the decoder’s own settings, under More, are back">
            Set by a program: {theirs}
          </span>
        </div>
      )}
    </div>
  );
}

/** A PSK modem's symbols: tight knots, a clean signal. */
function Symbols({ points }: { points: Float32Array }) {
  const ref = useRef<HTMLCanvasElement>(null);
  useEffect(() => {
    const c = ref.current;
    const g = c?.getContext('2d');
    if (!c || !g) return;
    const s = c.width;
    g.clearRect(0, 0, s, s);
    g.strokeStyle = 'rgba(255,255,255,0.18)';
    g.beginPath();
    g.moveTo(s / 2, 0);
    g.lineTo(s / 2, s);
    g.moveTo(0, s / 2);
    g.lineTo(s, s / 2);
    g.stroke();
    const n = points.length / 2;
    let sum = 0;
    for (let i = 0; i < n; i++) sum += points[2 * i + 1]!;
    if (!(sum > 0)) return;
    // (the usual size, three quarters of the way out)
    const k = (0.375 * s * n) / sum;
    g.fillStyle = getComputedStyle(c).color;
    for (let i = 0; i < n; i++) {
      const a = points[2 * i]!;
      const m = Math.min(s / 2, points[2 * i + 1]! * k);
      g.fillRect(s / 2 + m * Math.cos(a) - 1.5, s / 2 - m * Math.sin(a) - 1.5, 3, 3);
    }
  }, [points]);
  return <canvas ref={ref} className="pkt-sym" width={124} height={124} role="img" aria-label="The signal's symbols" title="The signal's symbols, by phase and strength: tight knots are a clean signal; a ring, noise or the wrong modem" />;
}

const LISTS: [PacketList, string, string][] = [
  ['all', 'All', 'Every frame'],
  ['text', 'With text', 'Only the frames that carry text: not the ones that just keep a connection going'],
  ['me', 'Mine', 'Only the frames from, to or through my callsign (any SSID)'],
];

const bare = (call: string) => call.replace(/\*$/, '').replace(/-\d+$/, '').toUpperCase();
/** Whether a filter shows a line. */
export function shows(list: PacketList, l: PacketLine, me: string): boolean {
  if (list === 'all') return true;
  if (!l.parts) return !!l.tx;
  if (list === 'text') return /^(UI|I)\b/.test(l.parts.type);
  return !!l.tx || (!!me && [l.parts.from, l.parts.to, ...l.parts.via].some((c) => bare(c) === bare(me)));
}

/** A frame as a line of text, for Copy. */
export const asText = (l: PacketLine): string => `${new Date(l.atMs).toISOString().slice(0, 19).replace('T', ' ')} ${khz(l.freqHz)} ${l.tx ? `TX (${l.tx.state === 'dropped' ? 'not sent' : l.tx.state}) ` : ''}${l.text.replace(/\n/g, '\n    ')}`;

/** The frames, and the stations heard. */
function Frames({ st, dial, fm, onClear, onTo }: { st: PacketState; dial: number; fm: boolean; onClear: () => void; onTo: (call: string) => void }) {
  const box = useRef<HTMLDivElement>(null);
  const [follow, setFollow] = useState(true);
  const [list, setList] = useState<PacketList>(() => P.get('packetList'));
  const [open, setOpen] = useState<number | null>(null);
  const [copied, setCopied] = useState(false);
  const me = useStation().call;
  const shown = useMemo(() => st.lines.filter((l) => shows(list, l, me)), [st.lines, list, me]);
  useLayoutEffect(() => {
    const b = box.current;
    // (one being read isn't moved from under the reader)
    if (b && follow && open === null) b.scrollTop = b.scrollHeight;
  }, [shown, follow, open]);
  const copy = () => {
    const nav = box.current?.ownerDocument.defaultView?.navigator ?? navigator;
    void nav.clipboard?.writeText(shown.map(asText).join('\n')).then(() => {
      setCopied(true);
      setTimeout(() => setCopied(false), 1200);
    });
  };
  const hidden = st.lines.length - shown.length;
  return (
    <>
      <div className="dec-tools">
        <span className="pkt-lists" role="group" aria-label="Show">
          {LISTS.map(([v, label, title]) => (
            <button key={v} className={`btn ${v === list ? 'on' : ''}`} aria-pressed={v === list} title={title} onClick={() => (setList(v), P.put('packetList', v))}>
              {label}
            </button>
          ))}
        </span>
        <span className="dec-count">{hidden > 0 ? `${hidden} not shown` : ''}</span>
        {(!follow || (open !== null && open !== shown.at(-1)?.id)) && (
          <button className="btn" title="To the newest, and on with them as they come" onClick={() => (setOpen(null), setFollow(true))}>
            Newest
          </button>
        )}
        <button className="btn" onClick={copy} disabled={!shown.length} title="The frames shown, a line each (UTC, kHz)">
          {copied ? 'Copied' : 'Copy'}
        </button>
        <button className="btn" onClick={onClear} disabled={!st.lines.length && !st.stations.length} title="Empty the list, and the stations heard">
          Clear
        </button>
      </div>
      <div className="dec-panes pkt-panes">
        <div
          className="pkt-frames"
          ref={box}
          role="log"
          aria-label="Frames"
          onScroll={(e) => {
            const b = e.currentTarget;
            setFollow(b.scrollHeight - b.scrollTop - b.clientHeight < 24);
          }}
        >
          {shown.map((l) => (
            <Row key={l.id} l={l} me={me} dial={dial} open={open === l.id} onOpen={() => setOpen(open === l.id ? null : l.id)} onTo={onTo} />
          ))}
          {!shown.length && st.status !== 'error' && (
            <p className="cw-hint">
              {st.status === 'loading'
                ? 'Loading the receiver.'
                : hidden > 0
                  ? `Nothing here yet: the ${hidden} frame${hidden === 1 ? '' : 's'} heard ${hidden === 1 ? 'isn’t' : 'aren’t'} what’s chosen above (All shows them).`
                  : fm
                    ? 'No frames yet. Each is a short burst of noise in the FM audio: a strong signal is needed, tuned to within a kilohertz or so.'
                    : 'No frames yet. On HF packet comes in short bursts, often minutes apart. If you see them on the waterfall and nothing is read, click their middle: the tones must sit in the band marked, within about 30 Hz.'}
            </p>
          )}
        </div>
        <Heard stations={st.stations} onTo={onTo} />
      </div>
    </>
  );
}

const TX_SAYS = { queued: 'waiting', on: 'ON AIR', sent: 'sent', dropped: 'not sent' } as const;

/** A frame: when, from whom to whom and through what, its kind, its text; opened, the monitor's line and its bytes. */
export const Row = memo(function Row({ l, me, dial, open, onOpen, onTo }: { l: PacketLine; me: string; dial: number; open: boolean; onOpen: () => void; onTo: (call: string) => void }) {
  const p = l.parts;
  const how = l.tx ? { tag: '', title: '' } : packet.howTag(l.how);
  const mine = !l.tx && !!p && !!me && bare(p.to) === bare(me);
  const text = p?.info ? packet.oneLine(p.info) : p ? '' : l.tx ? '…' : packet.oneLine(l.text);
  const pid = packet.pidName(p?.pid ?? null);
  return (
    <div className={`pkt-line ${l.tx ? `tx ${l.tx.state}` : ''} ${mine ? 'tome' : ''} ${open ? 'open' : ''}`}>
      <button className="pkt-row" aria-expanded={open} onClick={onOpen}>
        <span className="pkt-at">{hms(l.atMs)}</span>
        <span className="pkt-who">
          <b>{p?.from ?? '?'}</b> &gt; <b>{p?.to ?? '?'}</b>
          {p?.via.length ? <span className="pkt-via"> via {p.via.join(', ')}</span> : null}
        </span>
        <span className="pkt-type">{p?.type ?? ''}</span>
        {pid && <span className="pkt-tag">{pid}</span>}
        {how.tag && (
          <span className="pkt-tag" title={how.title}>
            {how.tag}
          </span>
        )}
        {l.tx && (
          <span className={`pkt-state ${l.tx.state}`}>
            {TX_SAYS[l.tx.state]}
            {l.tx.state === 'dropped' && l.tx.reason ? `: ${l.tx.reason}` : ''}
          </span>
        )}
        {l.tx?.program ? (
          <span className="pkt-tag" title="Sent by a program on the KISS TNC">
            {l.tx.program}
          </span>
        ) : null}
        <span className="pkt-text">{text}</span>
      </button>
      {open && (
        <div className="pkt-open">
          <pre className="pkt-full">{l.text}</pre>
          <pre className="pkt-hex">{packet.hexRows(l.hex).join('\n')}</pre>
          <div className="pkt-acts">
            {p && !l.tx && (
              <button className="btn" title="Put this station in the To box" onClick={() => onTo(p.from)}>
                To {p.from}
              </button>
            )}
            <button
              className="btn"
              title="This frame: what it says, and its bytes"
              onClick={(e) => {
                const nav = e.currentTarget.ownerDocument.defaultView?.navigator ?? navigator;
                void nav.clipboard?.writeText(`${asText(l)}\n${packet.hexRows(l.hex).join('\n')}`).then(() => notify('Frame copied'));
              }}
            >
              Copy frame
            </button>
            <span className="dim">
              {l.hex.length / 2} bytes{Math.abs(l.freqHz - dial) > 500 ? ` · on ${khz(l.freqHz)} kHz` : ''}
              {l.tx ? '' : ` · ${how.title}`}
            </span>
          </div>
        </div>
      )}
    </div>
  );
});

/** The stations heard, the latest first: a click sends to one. */
export function Heard({ stations, onTo }: { stations: Station[]; onTo: (call: string) => void }) {
  return (
    <div className="pkt-heard" role="group" aria-label="Stations heard">
      <div className="dec-pane-h">Heard{stations.length ? ` · ${stations.length}` : ''}</div>
      {stations.map((s) => (
        <button key={s.call} className="pkt-st" title={`${s.call}: ${s.count} frame${s.count === 1 ? '' : 's'}, the last at ${hms(s.lastMs)} UTC${s.direct ? '' : ', only through digipeaters'}. A click puts it in the To box`} onClick={() => onTo(s.call)}>
          <b>{s.call}</b>
          {!s.direct && <span className="pkt-tag">via</span>}
          <span className="pkt-n">{s.count}</span>
          <span className="pkt-at">{hms(s.lastMs).slice(0, 5)}</span>
        </button>
      ))}
      {!stations.length && <p className="cw-hint">None yet</p>}
    </div>
  );
}

/** The most the transmitter cut the peaks of the frame on the air, or of the last one, dB. */
function useLimited(onAir: boolean): number {
  const [most, setMost] = useState(0);
  const now = useSyncExternalStore(datatx.onDrive, datatx.limitingDb);
  useEffect(() => {
    if (onAir) setMost(0);
  }, [onAir]);
  useEffect(() => {
    if (onAir) setMost((m) => Math.max(m, now));
  }, [onAir, now]);
  return most;
}

/** What an APRS frame begins with (its data type): text that begins with none of them means nothing to an APRS map. */
const APRS_TYPES = /^[!=/@>:;)`'?<{}$#*_T]/;

/** A text frame to send: whom to, through what, what it says. It waits for a clear channel. */
function Send({
  L,
  sends,
  who,
  onTx,
  inst,
  st,
  o,
  set,
  to,
  putTo,
  dial,
  blocked,
  psk,
}: {
  L: string;
  /** This is the decoder that transmits; else who is ('': none), and to make it this one. */
  sends: boolean;
  who: string;
  onTx: () => void;
  inst: PacketInstance | undefined;
  st: PacketState;
  o: K.PacketOpts;
  set: (ch: Partial<K.PacketOpts>) => void;
  to: string;
  putTo: (v: string) => void;
  dial: number;
  /** Why the receiver isn't right for it ('': it is). */
  blocked: string;
  psk: boolean;
}) {
  const access = useStore((s) => s.access);
  const [via, setVia] = useState(() => P.get('packetVia'));
  const [ssid, setSsid] = useState(() => P.get('packetSsid'));
  const [msg, setMsg] = useState('');
  const station = useStation().call;
  const call = decwin.packetCall();
  const cut = useLimited(st.onAir);
  const can = sends && !blocked && !!call && access === 'full' && st.status === 'ready';
  const goes = to.trim() || defaultTo(dial);
  const aprs = goes.toUpperCase().startsWith('APRS') || (!to.trim() && defaultTo(dial) === 'APRS');
  const pending = st.waiting > 0 || st.onAir;
  const send = () => {
    const text = msg.trim();
    if (!inst || !can || !text) return;
    void inst.send(goes, via, text).then((why) => {
      if (why) notify(`Not sent: ${why}`);
      else setMsg('');
    });
  };
  const lower = Math.max(K.PACKET_RANGE.level[0], o.level - Math.ceil(cut) - 1);
  const [heeded, setHeeded] = useState(0);
  useEffect(() => {
    if (!cut) setHeeded(0);
  }, [cut]);
  return (
    <div className="cw-send pkt-send">
      {access !== 'full' ? (
        <div className="cw-send-note">Sign in to send.</div>
      ) : !sends ? (
        <div className="cw-send-note">
          <span>{who ? `This one only receives: packet is sent from ${who}.` : 'This one only receives: no packet decoder transmits.'}</span>
          <button className="btn" onClick={onTx} title={`Send from ${L}, with this decoder’s modem, and connect the KISS TNC to it`}>
            Send from {L}
          </button>
        </div>
      ) : !call ? (
        <div className="cw-send-note">{station ? 'Your callsign can’t go in a packet.' : 'Set your callsign first (Station, at the top of the page): every frame carries it.'}</div>
      ) : null}
      {psk && cut > LIMIT_DB && cut > heeded && (
        <div className="dec-warn cw-cut" role="alert">
          <span>
            The transmitter {st.onAir ? 'is cutting' : 'cut'} your signal’s peaks by {cut.toFixed(1)} dB: it goes out wide, and is hard to read.
          </span>
          <button
            className="btn"
            title="The level under here, for the next frame"
            onClick={() => {
              set({ level: lower });
              setHeeded(cut);
            }}
          >
            Turn it down to {`${lower}`.replace('-', '−')} dB
          </button>
        </div>
      )}
      <div className="pkt-addrs">
        <label className="pkt-f pkt-from" title="Your callsign, and its SSID: 0 to 15, to tell your stations apart (7: a handheld, 9: a car, by custom on APRS; 0: usually home)">
          <span>From</span>
          <b>{call.replace(/-\d+$/, '') || '—'}</b>
          <select
            aria-label="SSID"
            value={ssid}
            onChange={(e) => {
              const n = Number(e.target.value);
              P.put('packetSsid', n);
              setSsid(n);
            }}
          >
            {Array.from({ length: 16 }, (_, n) => (
              <option key={n} value={n}>
                -{n}
              </option>
            ))}
          </select>
        </label>
        <label className="pkt-f" title="Whom it's for: a callsign, or a word all listen to (CQ, BEACON, APRS). A click on a station heard fills it in">
          <span>To</span>
          <input value={to} placeholder={defaultTo(dial)} maxLength={9} spellCheck={false} autoCapitalize="characters" onChange={(e) => putTo(e.target.value.toUpperCase())} />
        </label>
        <label className="pkt-f" title="The digipeaters to repeat it, if any, with commas: WIDE1-1 asks any near one">
          <span>Via</span>
          <input
            value={via}
            placeholder="none"
            spellCheck={false}
            autoCapitalize="characters"
            onChange={(e) => {
              const v = e.target.value.toUpperCase();
              setVia(v);
              P.put('packetVia', v);
            }}
          />
        </label>
      </div>
      {can && aprs && msg.trim() && !APRS_TYPES.test(msg.trim()) && (
        <div className="cw-send-note">
          <span>APRS maps take text only as a status, that begins with &gt;</span>
          <button className="btn" title="Put a > before it" onClick={() => setMsg(`>${msg.trim()}`)}>
            Make it a status
          </button>
        </div>
      )}
      <div className="cw-send-row">
        <input
          className="cw-send-input"
          value={msg}
          disabled={!can}
          aria-label="Text to send"
          placeholder={access !== 'full' ? 'Sign in to send' : !sends ? 'Only receiving' : blocked ? `Set ${L} for this modem to send` : !call ? 'Your callsign is needed to send' : 'Text: Enter sends it to all who hear, when the channel is clear'}
          spellCheck={false}
          onChange={(e) => setMsg(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter' && !e.nativeEvent.isComposing) {
              e.preventDefault();
              send();
            } else if (e.key === 'Escape') {
              e.preventDefault();
              if (pending) inst?.halt();
            }
          }}
        />
        <button className="btn" disabled={!can || !msg.trim()} title={`One frame to ${goes}, not acknowledged (UI)`} onClick={send}>
          Send
        </button>
        <button className={`btn ${pending ? 'rtty-halt' : ''}`} disabled={!pending} onClick={() => inst?.halt()} title="Stop now: what’s on the air is cut off, what waits is dropped, programs’ frames too (Esc)">
          Halt
        </button>
        <label className="cw-send-wpm" title="The level, from the transmitter's drive (dB)">
          <input type="range" aria-label="Level" min={K.PACKET_RANGE.level[0]} max={0} step={1} value={o.level} onChange={(e) => set({ level: Number(e.target.value) })} />
          {o.level} dB
        </label>
        <span className={`rtty-txstate ${st.onAir ? 'on' : ''}`}>{st.onAir ? 'ON AIR' : st.waiting ? `${st.waiting} waiting` : ''}</span>
      </div>
    </div>
  );
}
