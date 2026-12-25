import { beforeEach, describe, expect, it, vi } from 'vitest';
import { isValidElement, type ReactElement, type ReactNode } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';

const s = vi.hoisted(() => ({ store: {} as Record<string, unknown>, inst: null as unknown, needs: '', call: 'M9ZZZ-1' }));
// (drawn as a server would: a store read as it is)
vi.mock('react', async (orig) => ({ ...(await orig<object>()), useSyncExternalStore: (_: unknown, get: () => unknown) => get() }));
vi.mock('leaflet', () => ({ default: { Layer: class {} } }));
vi.mock('../store', () => ({ useStore: (f: (x: unknown) => unknown) => f(s.store), notify: () => {}, useRadioName: () => '' }));
vi.mock('../engine/decoders/host', () => ({ onChange: () => () => {}, packetInstance: () => s.inst }));
vi.mock('./decwin', () => ({ packetNeeds: () => s.needs, packetCall: () => s.call }));
vi.mock('./vfoctl', () => ({}));
vi.mock('./TextMode', () => ({ TextWaterfall: () => null, khz: (hz: number) => (hz / 1e3).toFixed(2) }));
vi.mock('./PopoutBar', () => ({ RxTuning: () => null }));
import { create } from '@bufbuild/protobuf';
import { KissTimingSchema, Mode } from '../wire/gen/control_pb';
import { PACKET_DEFAULT, PACKET_MORE, packetModem, type PacketOpts } from '../engine/decoders/packetopts';
import type { PacketLine, PacketState } from '../engine/decoders/packet';
import { asText, Channel, Heard, KissPanel, kissWhere, More, PacketWindow, receiverSays, Row, shows } from './PacketWindow';
import type { Kiss } from '../engine/packet';

const plain = (h: string) => h.replace(/<[^>]+>/g, '|').replace(/\|+/g, '|');
const line = (ch: Partial<PacketLine> = {}, parts: Partial<NonNullable<PacketLine['parts']>> = {}): PacketLine => ({
  id: 1,
  atMs: Date.UTC(2026, 11, 25, 12, 34, 56),
  freqHz: 14.105e6,
  hex: '82a003f0',
  parts: { from: 'M0ABC-7', to: 'CQ', via: [], type: 'UI', pid: 0xf0, info: 'Hello\rthere', ...parts },
  text: 'Fm M0ABC-7 To CQ <UI pid=F0>\nHello\nthere',
  how: '+][AX25 1700',
  ...ch,
});
const row = (l: PacketLine, open = false) => renderToStaticMarkup(<Row l={l} me="M9ZZZ" dial={14.105e6} open={open} onOpen={() => {}} onTo={() => {}} />);

/** Every element made by a component, without drawing it: to press what it has. */
function elements(n: ReactNode, out: ReactElement<Record<string, never>>[] = []): ReactElement<Record<string, never>>[] {
  if (Array.isArray(n)) for (const x of n) elements(x, out);
  else if (isValidElement<Record<string, never>>(n)) {
    out.push(n);
    elements((n.props as { children?: ReactNode }).children, out);
  }
  return out;
}

describe('a frame’s row', () => {
  it('heard: when, from whom to whom, its kind and its text on a line; how it was read only when it says something', () => {
    const h = plain(row(line({}, { via: ['WIDE1*', 'WIDE2-1'] })));
    expect(h).toBe('|12:34:56|M0ABC-7| &gt; |CQ| via WIDE1*, WIDE2-1|UI|Hello there|');
    expect(plain(row(line({ how: 'F][IL2P 1700-3' })))).toContain('|IL2P 3|');
    expect(plain(row(line({}, { pid: 0xcf, info: '\x01\x02' })))).toContain('|NET/ROM|··|');
  });
  it('sent: how far it has got, why it didn’t, and which program', () => {
    const tx = (state: 'queued' | 'on' | 'sent' | 'dropped', reason = '', program = '') => plain(row(line({ tx: { state, reason, program } })));
    expect(tx('queued')).toContain('|waiting|');
    expect(tx('on')).toContain('|ON AIR|');
    expect(tx('sent', '', '10.0.0.5:5123')).toContain('|sent|10.0.0.5:5123|');
    expect(tx('dropped', 'the radio went')).toContain('|not sent: the radio went|');
    // (not yet in words)
    expect(plain(row(line({ parts: null, text: '', tx: { state: 'queued', reason: '', program: '' } })))).toContain('|?| &gt; |?|waiting|…|');
  });
  it('to us: marked', () => {
    expect(row(line({}, { to: 'M9ZZZ-4' }))).toContain('tome');
    expect(row(line({}, { to: 'M9ZZ' }))).not.toContain('tome');
  });
  it('opened: the monitor’s words and its bytes', () => {
    const h = row(line(), true);
    expect(h).toContain('Fm M0ABC-7 To CQ &lt;UI pid=F0&gt;\nHello\nthere');
    expect(h).toContain('82 A0 03 F0');
    expect(plain(h)).toContain('|To M0ABC-7|');
    expect(h).toContain('4 bytes');
    expect(row(line())).not.toContain('82 A0');
  });
  it('is text, never markup', () => {
    expect(row(line({ text: '<img src=x>' }, { info: '<img src=x>', from: '<b>' }), true)).not.toMatch(/<img|<b><b>/);
  });
  it('copied: the time, the frequency, the words', () => {
    expect(asText(line())).toBe('2026-12-25 12:34:56 14105.00 Fm M0ABC-7 To CQ <UI pid=F0>\n    Hello\n    there');
    expect(asText(line({ tx: { state: 'dropped', reason: '', program: '' } }))).toContain('TX (not sent) Fm');
  });
});

describe('the list’s filter', () => {
  it('all; those with text; ours', () => {
    const rr = line({}, { type: 'RR R3 F', pid: null, info: '' });
    const i = line({}, { type: 'I S3 R4 P' });
    const mine = line({}, { type: 'RR R1', via: ['M9ZZZ-2*'] });
    const sent = line({ parts: null, tx: { state: 'queued', reason: '', program: '' } });
    const junk = line({ parts: null });
    const of = (f: 'all' | 'text' | 'me') => [rr, i, mine, sent, junk].map((l) => shows(f, l, 'M9ZZZ/P'.split('/')[0]!));
    expect(of('all')).toEqual([true, true, true, true, true]);
    expect(of('text')).toEqual([false, true, false, true, false]);
    expect(of('me')).toEqual([false, false, true, true, false]);
    expect(shows('me', line({}, { to: '' }), '')).toBe(false);
  });
});

describe('the channel, in a word', () => {
  const says = (st: Partial<PacketState>) => plain(renderToStaticMarkup(<Channel st={{ status: 'ready', busy: false, held: '', onAir: false, ...st }} />)).replace(/\|/g, '');
  it('in use, clear, or why it isn’t known', () => {
    expect(says({})).toBe('channel clear');
    expect(says({ busy: true })).toBe('channel in use');
    expect(says({ held: 'listening' })).toBe('listening');
    expect(says({ held: 'silent' })).toBe('no audio');
    expect(says({ held: 'mode' })).toBe('not ready');
    expect(says({ held: 'transmitting' })).toBe('keyed');
    expect(says({ held: 'transmitting', onAir: true })).toBe('ON AIR');
    expect(says({ status: 'loading' })).toBe('…');
  });
});

describe('the receiver wrong for the modem', () => {
  it('said plainly', () => {
    expect(receiverSays('mode', packetModem('afsk300'), 'B', Mode.CWU)).toBe('B is in CWU: packet is read and sent on USB, LSB or FM');
    expect(receiverSays('mode', packetModem('ruh9600'), 'B', Mode.USB)).toBe('B is in USB: G3RUH 9600 goes over FM');
    expect(receiverSays('width', packetModem('ruh9600'), 'B', Mode.FM)).toBe('B’s filter is too narrow for G3RUH 9600');
    expect(receiverSays('cant', packetModem('ruh9600'), 'B', Mode.FM)).toContain('Use one of the radio’s own receivers');
  });
});

describe('the KISS TNC’s switches', () => {
  const kiss = (ch: Partial<Kiss> = {}): Kiss => ({ available: true, on: false, listening: false, address: '0.0.0.0:8100', programs: 0, error: '', clients: [], transmit: false, modem: '', receiverId: null, timing: null, ...ch });
  let sent: unknown[];
  beforeEach(() => {
    sent = [];
    s.store = { kiss: kiss(), access: 'full', send: (m: unknown) => sent.push(m) };
  });
  const panel = (through = 'this decoder') => plain(renderToStaticMarkup(<KissPanel through={through} />));
  /** (its elements, as it makes them: useState needs it drawn) */
  const press = (label: string) => {
    let got: ReactNode;
    const Probe = () => ((got = KissPanel({ through: 'this decoder' })), null);
    renderToStaticMarkup(<Probe />);
    const t = elements(got).find((e) => (e.props as { label?: string }).label === label)!;
    (t.props as unknown as { onChange: (v: boolean) => void; on: boolean }).onChange(!(t.props as unknown as { on: boolean }).on);
  };
  it('off: turned on, without letting programs transmit', () => {
    expect(panel()).toContain('|KISS TNC off|');
    expect(panel()).toContain('|Programs only listen|');
    press('KISS TNC off');
    expect(sent).toEqual([{ case: 'kissSet', value: { on: true, transmit: false } }]);
  });
  it('on: where programs connect, which are, and that they may transmit only by a switch of its own', () => {
    s.store.kiss = kiss({ on: true, listening: true, address: '192.0.2.7:8100', programs: 1, clients: ['192.0.2.9:50123'] });
    expect(panel()).toContain('192.0.2.7:8100');
    expect(panel()).toContain('Connected: 192.0.2.9:50123');
    press('Programs only listen');
    expect(sent).toEqual([{ case: 'kissSet', value: { on: true, transmit: true } }]);
    s.store.kiss = kiss({ on: true, listening: true, transmit: true });
    expect(panel()).toContain('Any program that connects can key this radio’s transmitter');
    sent = [];
    press('KISS TNC on');
    press('Programs may transmit');
    expect(sent).toEqual([{ case: 'kissSet', value: { on: false, transmit: true } }, { case: 'kissSet', value: { on: true, transmit: false } }]);
  });
  it('whose decoder it goes through, or that there is none', () => {
    expect(panel()).toContain('Programs hear and send through this decoder, on KISS port 0.');
    expect(panel('Packet on B')).toContain('through Packet on B,');
    expect(panel('')).toContain('No packet decoder is set to TX');
  });
  it('what a program has set: said', () => {
    const t = (x: object) => create(KissTimingSchema, x);
    s.store.kiss = kiss({ on: true, listening: true });
    expect(panel()).not.toContain('Set by a program');
    s.store.kiss = kiss({ on: true, listening: true, timing: t({ txdelayMs: 0, persist: 63, slottimeMs: 100, fullDuplex: false }) });
    expect(panel()).toContain('Set by a program: TXDELAY 0 ms, slot time 100 ms, persistence 63|');
    s.store.kiss = kiss({ on: true, listening: true, timing: t({ txtailMs: 30, fullDuplex: true }) });
    expect(panel()).toContain('TXTAIL 30 ms, full duplex (it doesn’t wait for a clear channel)');
  });
  it('one that couldn’t open, one there isn’t, one that isn’t ours to switch: said', () => {
    s.store.kiss = kiss({ on: true, error: 'the port is in use' });
    expect(panel()).toContain('It couldn’t be opened: the port is in use');
    s.store.kiss = kiss({ available: false });
    expect(panel()).toContain('There’s no KISS TNC here');
    s.store = { ...s.store, kiss: kiss(), access: 'listen' };
    expect(panel()).toContain('Sign in');
  });
  it('the address: one that means everywhere is as this page reached it', () => {
    expect(kissWhere('0.0.0.0:8100', 'radio.local')).toBe('radio.local:8100');
    expect(kissWhere('[::]:8100', 'radio.local')).toBe('radio.local:8100');
    expect(kissWhere('192.0.2.7:8100', 'radio.local')).toBe('192.0.2.7:8100');
    expect(kissWhere('tcp://hl2:8100', 'x')).toBe('hl2:8100');
  });
});

describe('the settings behind More', () => {
  const html = (o: Partial<PacketOpts> = {}, kind: 'afsk' | 'psk' | 'fsk' = 'afsk') => renderToStaticMarkup(<More o={{ ...PACKET_DEFAULT, ...o }} set={() => {}} kind={kind} fm={kind === 'fsk'} />);
  it('only those the modem has', () => {
    expect(html()).toContain('High tone raised');
    expect(html({}, 'psk')).not.toContain('High tone raised');
    expect(html({}, 'fsk')).not.toContain('Extra receivers');
    expect(html()).not.toContain('apart by');
    expect(html({ pairs: 1 })).toContain('apart by');
  });
  it('Defaults puts back every one of them, and nothing else', () => {
    const got: Partial<PacketOpts>[] = [];
    const o = { ...PACKET_DEFAULT, modem: 'bpsk300' as const, hz: 1500, txdelay: 400 };
    const b = elements(More({ o, set: (c) => got.push(c), kind: 'psk', fm: false })).find((e) => (e.props as { children?: ReactNode }).children === 'Defaults')!;
    expect((b.props as unknown as { disabled: boolean }).disabled).toBe(false);
    (b.props as unknown as { onClick: () => void }).onClick();
    expect(Object.keys(got[0]!).sort()).toEqual([...PACKET_MORE].sort());
    expect({ ...o, ...got[0] }).toEqual({ ...PACKET_DEFAULT, modem: 'bpsk300', hz: 1500 });
  });
});

describe('the stations heard', () => {
  it('each with its frames and when; none: said', () => {
    const at = Date.UTC(2026, 11, 25, 9, 8, 7);
    expect(plain(renderToStaticMarkup(<Heard stations={[{ call: 'M0ABC', count: 3, lastMs: at, direct: true }, { call: 'K1ABC', count: 1, lastMs: at, direct: false }]} onTo={() => {}} />))).toBe('|Heard · 2|M0ABC|3|09:08|K1ABC|via|1|09:08|');
    expect(renderToStaticMarkup(<Heard stations={[]} onTo={() => {}} />)).toContain('None yet');
  });
});

describe('the window', () => {
  const st: PacketState = { status: 'ready', lines: [], stations: [], busy: false, held: '', waiting: 0, onAir: false, points: new Float32Array(0) };
  const open = (o: Partial<PacketOpts> = {}, ps: Partial<PacketState> = {}, store: object = {}) => {
    const now = { ...st, ...ps };
    s.inst = { subscribe: () => () => {}, get: () => now, problem: () => '' };
    s.store = {
      decoders: { 1: { kind: 'packet', opts: { ...PACKET_DEFAULT, ...o }, lossless: true, tx: true } },
      receivers: { 1: { receiverId: 1, params: { freqMhz: 10_147_600_000n, mode: Mode.USB, lowHz: 100, highHz: 3300 } } },
      streams: {},
      kiss: null,
      access: 'full',
      send: () => {},
      ...store,
    };
    return renderToStaticMarkup(<PacketWindow rx={1} />);
  };
  beforeEach(() => {
    s.needs = '';
    s.call = 'M9ZZZ-1';
  });
  const sendBox = (h: string) => /<input class="cw-send-input"[^>]*>/.exec(h)![0];

  it('ready: a text may be sent, to APRS on its dial', () => {
    const h = open();
    expect(h).not.toContain('dec-warn');
    expect(sendBox(h)).not.toContain('disabled');
    expect(h).toContain('placeholder="APRS"');
    expect(h).toContain('No frames yet');
  });
  it('not sendable: why, and the way out', () => {
    s.needs = 'mode';
    expect(open()).toMatch(/dec-warn.*Fix/);
    expect(sendBox(open())).toContain('disabled');
    s.needs = 'cant';
    expect(open({ modem: 'ruh9600' })).not.toContain('>Fix<');
    s.needs = '';
    s.call = '';
    expect(open()).toContain('Set your callsign first');
    s.call = 'M9ZZZ';
    expect(sendBox(open({}, {}, { access: 'listen' }))).toContain('disabled');
  });
  it('one decoder transmits: the others say which, and may be made it', () => {
    const dec = (tx?: true) => ({ kind: 'packet', opts: PACKET_DEFAULT, lossless: true, ...(tx ? { tx } : {}) });
    const two = { 1: { receiverId: 1, params: {} }, 2: { receiverId: 2, params: {} } };
    const lit = (h: string) => /class="btn pkt-tx ([^"]*)" aria-pressed="(\w+)"/.exec(h)!.slice(1);
    const on = { available: true, on: true, listening: true, address: 'x:1', programs: 0, error: '', clients: [], transmit: false, timing: null };
    expect(lit(open())).toEqual(['on', 'true']);
    // Another of this page's.
    const other = open({}, {}, { receivers: two, decoders: { 1: dec(), 2: dec(true) }, kiss: { ...on, modem: 'Packet on B', receiverId: 2 } });
    expect(lit(other)).toEqual(['', 'false']);
    expect(plain(other)).toContain('This one only receives: packet is sent from Packet on B.|Send from A|');
    expect(sendBox(other)).toContain('disabled');
    // Another page's, though it's this page's choice too.
    const away = open({}, {}, { kiss: { ...on, modem: 'Packet on C', receiverId: null } });
    expect(lit(away)).toEqual(['', 'false']);
    expect(plain(away)).toContain('packet is sent from Packet on C, in another page.|Send from A|');
    // None at all.
    expect(plain(open({}, {}, { decoders: { 1: dec() } }))).toContain('no packet decoder transmits.|Send from A|');
    // (whichever receiver the voice transmitter is on is no matter)
    expect(sendBox(open({}, {}, { receivers: two, selectedRx: 2 }))).not.toContain('disabled');
  });
  it('waiting and on the air: Halt can be pressed, the modem can’t be changed under it', () => {
    expect(open()).toMatch(/disabled=""[^>]*>Halt/);
    expect(open({}, { waiting: 2 })).not.toMatch(/disabled=""[^>]*>Halt/);
    expect(plain(open({}, { waiting: 2 }))).toContain('|2| waiting to go|');
    expect(open({}, { onAir: true, held: 'transmitting' })).toMatch(/aria-label="Modem"[^>]*disabled/);
  });
  it('what a modem has: a centre, FX.25, IL2P, its symbols', () => {
    expect(open()).toContain('Centre, Hz');
    expect(open({ modem: 'ruh9600' })).not.toContain('Centre, Hz');
    expect(open({ modem: 'ruh9600' })).not.toMatch(/aria-label="FX.25"[^>]*disabled/);
    expect(open({ modem: 'qpsk600' })).toMatch(/aria-label="FX.25"[^>]*disabled/);
    // (always about 1500 Hz)
    expect(open({ modem: 'ardop', hz: 1700 })).toMatch(/<input[^>]*(disabled[^>]*value="1500"|value="1500"[^>]*disabled)/);
    expect(open({ modem: 'ardop' })).toMatch(/aria-label="IL2P"[^>]*disabled/);
    expect(open({ modem: 'ardop' })).toContain('ARDOP data mode');
    expect(open()).not.toContain('IL2P CRC');
    expect(open({ il2p: 'both' })).toContain('IL2P CRC');
    expect(open()).not.toContain('pkt-sym');
    expect(open({ modem: 'bpsk300' })).toContain('pkt-sym');
  });
  it('the KISS TNC’s state is in sight', () => {
    expect(plain(open())).toContain('KISS TNC off');
    expect(plain(open({}, {}, { kiss: { available: true, on: true, listening: true, address: 'x:1', programs: 2, error: '', clients: [], transmit: false, modem: 'Packet on A', receiverId: 1, timing: null } }))).toMatch(/KISS TNC on\|2\|/);
  });
});
