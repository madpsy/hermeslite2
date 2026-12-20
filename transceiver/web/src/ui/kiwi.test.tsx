// KiwiSDR (Offload) in the page: the source logo for each kind of receiver and where it's shown, the window's
// firmware note and lists, a check of an address, who demodulates (chosen, shown and
// switched), the receiver's badge, and the controls: every one for a box sending raw I/Q, what kweb has for a box
// demodulating itself.

import { describe, expect, it, vi } from 'vitest';

vi.mock('leaflet', () => ({ default: { Layer: class {} } }));
vi.hoisted(() => {
  const mem = new Map<string, string>();
  const g = globalThis as Record<string, unknown>;
  g.localStorage = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, String(v)), removeItem: (k: string) => void mem.delete(k), key: () => null, length: 0 };
  g.window = Object.assign(globalThis, { innerWidth: 1200, innerHeight: 800, addEventListener: () => {}, removeEventListener: () => {} });
  g.document = { baseURI: 'https://hl2trx.local:8443/' };
});

import { renderToStaticMarkup } from 'react-dom/server';
import { create, type MessageInitShape } from '@bufbuild/protobuf';
import { KiwiBoxSchema, KiwiDemod, KiwiFoundSchema, KiwiInfoSchema, KiwiLocalSchema, KiwiProbedSchema, KiwiRxState_Phase as Phase, KiwiRxStateSchema, ReceiverStateSchema, Mode, NbKind, RxAgc, UbersdrRxStateSchema } from '../wire/gen/control_pb';
import * as K from '../engine/kiwi';
import { logoOf, paneTag, SourceMark } from './SourceLogo';
import { DemodChoice, FirmwareNote, FoundList, KiwiBadge, KiwiDetails, ProbeResult, SavedList } from './Kiwi';
import { useStore } from '../store';
import * as panes from '../engine/panes';
import * as C from '../engine/rxcaps';
import { RxAudioPanel } from './RxAudio';

// (without the image preloads React adds as it renders on its own)
const html = (el: React.ReactElement) => renderToStaticMarkup(el).replace(/<link rel="preload"[^>]*>/g, '');
/** The text a reader sees (tags gone, entities as characters). */
const text = (el: React.ReactElement) =>
  html(el)
    .replace(/<[^>]+>/g, ' ')
    .replace(/&#x27;/g, '’')
    .replace(/&amp;/g, '&')
    .replace(/\s+/g, ' ')
    .trim();

/** The store as a rendered component sees it (rendered on its own, it reads the initial state). */
const put = (o: Record<string, unknown>) => {
  useStore.setState(o as never);
  Object.assign(useStore.getInitialState(), o);
};

const info = (o: MessageInitShape<typeof KiwiInfoSchema> = {}) => create(KiwiInfoSchema, { model: 2, kbridge: '0.4.1', hostDdcs: 4, hostDdcsInUse: 1, timeSource: 'gps', gpsState: 'fix', gpsUsed: 7, ...o });
const LINK = /<a [^>]*href="https:\/\/github.com\/madpsy\/kiwi-offload"[^>]*>kiwi-offload ↗<\/a>/;
const linkSafe = (h: string) => {
  const a = h.match(/<a [^>]*href="https:\/\/github.com\/madpsy\/kiwi-offload"[^>]*>/)![0];
  expect(a).toContain('target="_blank"');
  expect(a).toContain('rel="noopener noreferrer"');
};

describe('the source logo', () => {
  it('by where the receiver listens: UberSDR’s, kiwi-offload’s, none for the radio’s', () => {
    expect(logoOf(undefined)).toBeNull();
    expect(logoOf({})).toBeNull();
    expect(logoOf({ ubersdr: create(UbersdrRxStateSchema, { label: 'Elitedesk', description: { callsign: 'M9PSY' } as never }) })).toEqual({ kind: 'ubersdr', title: 'On UberSDR M9PSY' });
    expect(logoOf({ ubersdr: create(UbersdrRxStateSchema, { label: 'Elitedesk' }) })).toEqual({ kind: 'ubersdr', title: 'On UberSDR Elitedesk' });
    expect(logoOf({ kiwi: create(KiwiRxStateSchema, { boxId: 3, label: 'Shack' }) })).toEqual({ kind: 'kiwi', title: 'On KiwiSDR (Offload) Shack' });
  });
  it('UberSDR’s as it was; the kiwi wave on its tile', () => {
    expect(html(<SourceMark kind="ubersdr" />)).toBe('<img class="ub-logo" src="https://hl2trx.local:8443/icons/ubersdr.png" alt="UberSDR" width="14" height="14"/>');
    expect(html(<SourceMark kind="kiwi" size={12} title="On KiwiSDR (Offload) Shack" />)).toBe(
      '<img class="ub-logo src-kiwi" src="https://hl2trx.local:8443/icons/kiwi-offload.svg" alt="KiwiSDR (Offload)" title="On KiwiSDR (Offload) Shack" width="12" height="12"/>',
    );
  });
  it('the icon is kiwi-offload’s mark', () => {
    const svg = Object.values(import.meta.glob<string>('../../public/icons/kiwi-offload.svg', { query: '?raw', import: 'default', eager: true }))[0]!;
    expect(svg).toContain('viewBox="0 0 16 16"');
    expect(svg).toContain('d="M1 12 Q4 2 8 9 T15 4"');
    expect(svg).toContain('stroke="#5ec4ff"');
    expect(svg).toContain('stroke-width="2"');
    expect(svg).toContain('fill="none"');
  });
  it('a pane’s tag names the source it draws', () => {
    expect(paneTag({})).toBeNull();
    expect(paneTag({ kiwi: { boxId: 3, label: 'Shack' } })).toMatchObject({ kind: 'kiwi', text: 'Shack' });
    expect(paneTag({ ubersdr: { label: 'Elitedesk', description: { callsign: 'M9PSY', location: 'Belfast', antenna: 'loop' } } })).toEqual({
      kind: 'ubersdr',
      text: 'M9PSY',
      title: 'This pane draws the spectrum of UberSDR Elitedesk (M9PSY)\nBelfast · loop',
    });
  });
  it('shown everywhere a receiver’s source is: its letter, the mixer, a pane’s tag, the badge, the source choice, the window', () => {
    const src = import.meta.glob<string>(['./*.tsx'], { query: '?raw', import: 'default', eager: true });
    const f = (n: string) => src[`./${n}`]!;
    expect(f('Receiver.tsx')).toContain('<SourceLogo rx={id} />');
    expect(f('Mixer.tsx')).toContain('<SourceLogo rx={r.receiverId} />');
    expect(f('App.tsx')).toContain("import { PaneSource } from './SourceLogo';");
    expect(f('SourceLogo.tsx')).toMatch(/<SourceMark kind=\{t\.kind\} \/>/);
    expect((f('Kiwi.tsx').match(/<SourceMark kind="kiwi"/g) ?? []).length).toBeGreaterThanOrEqual(6);
    expect(f('AddRx.tsx')).toContain('{k !== \'radio\' && <SourceMark kind={k} size={12} />} {name}');
    expect(f('Radios.tsx')).toContain('<SourceMark kind="kiwi" size={12} /> KiwiSDR (Offload)…');
    // (the old UberSDR-only logo is gone)
    for (const [n, s] of Object.entries(src)) expect(s, n).not.toMatch(/\bUb(Logo|Mark)\b/);
  });
});

describe('the KiwiSDR (Offload) window', () => {
  it('says first what a box must run, and links kiwi-offload', () => {
    const h = html(<FirmwareNote />);
    expect(h).toMatch(LINK);
    linkSafe(h);
    const t = text(<FirmwareNote />);
    expect(t).toContain('Needs a KiwiSDR running the kiwi-offload firmware, not the stock KiwiSDR software.');
    expect(t).toContain('kiwi-offload replaces the KiwiSDR’s software; it’s installed from that page; sudo systemctl enable --now kiwid turns the board back into a stock KiwiSDR.');
    expect(t).toContain('kbridge has no password: keep the box on your own network.');
  });
  it('found on this network: searching, then each box (what it is, its DDCs, who has it), Listen and Save', () => {
    expect(text(<FoundList found={null} boxes={[]} full onRefresh={() => {}} />)).toContain('Searching this server’s network…');
    const found = create(KiwiFoundSchema, {
      done: true,
      note: 'searched 192.168.9.0/24',
      local: [
        create(KiwiLocalSchema, { host: '192.168.9.40', port: 9073, mdns: 'shack.local', info: info() }),
        create(KiwiLocalSchema, { host: '192.168.9.41', port: 9073, info: info({ model: 1, hostAttached: true, host: '192.168.9.20', hostLabel: 'skimmer' }) }),
      ],
    });
    const t = text(<FoundList found={found} boxes={[create(KiwiBoxSchema, { id: 2, label: 'Garden', host: '192.168.9.41', port: 9073 })]} full onRefresh={() => {}} />);
    expect(t).toContain('2 found · searched 192.168.9.0/24');
    expect(t).toContain('192.168.9.40:9073 shack.local KiwiSDR 2 · kbridge 0.4.1 · 3 of 4 DDCs free · GPS fix (7 satellites) Demodulated by this server the KiwiSDR Listen Save');
    expect(t).toContain('192.168.9.41:9073 KiwiSDR 1 · kbridge 0.4.1 · 3 of 4 DDCs free · GPS fix (7 satellites) in use by skimmer (192.168.9.20) saved as Garden Demodulated by this server the KiwiSDR Listen');
  });
  it('none found: said, with what a box must run and the link', () => {
    const empty = <FoundList found={create(KiwiFoundSchema, { done: true, note: 'searched 192.168.9.0/24' })} boxes={[]} full onRefresh={() => {}} />;
    expect(text(empty)).toContain('No KiwiSDR (Offload) found on this network. A KiwiSDR running the kiwi-offload firmware, not the stock KiwiSDR software. kiwi-offload ↗');
    expect(html(empty)).toMatch(LINK);
    linkSafe(html(empty));
  });
  it('the saved boxes: their state (free, ours, another host’s), GPS, overload, settings and own page', () => {
    const boxes = [
      create(KiwiBoxSchema, { id: 2, label: 'Garden', host: '192.168.9.41', port: 9073, webPort: 8073, calDb: -1.5, info: info({ hostAttached: true, hostIsUs: true, host: '192.168.9.5' }) }),
      create(KiwiBoxSchema, { id: 3, label: 'Loft', host: '192.168.9.42', port: 9073, info: info({ hostAttached: true, host: '192.168.9.20', hostLabel: 'skimmer', adcOverloadPerS: 2 }) }),
      create(KiwiBoxSchema, { id: 4, label: 'Shed', host: '192.168.9.43', port: 9073, info: info({ timeSource: 'system clock', gpsState: 'acquiring', gpsUsed: 0 }) }),
    ];
    const el = <SavedList boxes={boxes} full />;
    const t = text(el);
    expect(t).toContain('Garden its page ↗ 192.168.9.41:9073 · KiwiSDR 2 · 3 of 4 DDCs free · GPS fix (7 satellites) in use by this server cal -1.5 dB Demodulated by this server the KiwiSDR Listen Edit');
    expect(t).toContain('Loft its page ↗ 192.168.9.42:9073 · KiwiSDR 2 · 3 of 4 DDCs free · GPS fix (7 satellites) in use by skimmer (192.168.9.20) overload Demodulated by this server the KiwiSDR Listen Edit');
    expect(t).toContain('Shed its page ↗ 192.168.9.43:9073 · KiwiSDR 2 · 3 of 4 DDCs free · GPS acquiring free Demodulated by this server the KiwiSDR Listen Edit');
    expect(html(el)).toContain('href="http://192.168.9.41:8073/"');
    expect(text(<SavedList boxes={[]} full />)).toMatch(/^None saved yet/);
  });
  it('listening and saving want a signed-in page', () => {
    const h = html(<SavedList boxes={[create(KiwiBoxSchema, { id: 2, label: 'Garden', host: 'g' })]} full={false} />);
    expect(h).toMatch(/<button class="btn primary" disabled="">Listen<\/button>/);
  });
});

describe('a check of an address', () => {
  const probed = (o: MessageInitShape<typeof KiwiProbedSchema>) => create(KiwiProbedSchema, o);
  const show = (res: ReturnType<typeof probed>) => <ProbeResult res={res} boxes={[]} full busy={false} name="" onName={() => {}} onSave={() => {}} />;
  it('a stock KiwiSDR: said it needs kiwi-offload, with the link', () => {
    const el = show(probed({ address: '192.168.9.50', stockKiwisdr: true, error: 'a stock KiwiSDR answered' }));
    expect(text(el)).toContain('This is a KiwiSDR running its stock software: hl2trx needs it to run kiwi-offload.');
    expect(html(el)).toMatch(LINK);
    linkSafe(html(el));
    expect(text(el)).not.toContain('Save');
  });
  it('nothing of ours: the server’s words, not a KiwiSDR (Offload), the link', () => {
    const el = show(probed({ address: '192.168.9.51', error: 'connection refused on 192.168.9.51:9073' }));
    expect(text(el)).toBe('connection refused on 192.168.9.51:9073 Not a KiwiSDR (Offload): it needs a KiwiSDR running the kiwi-offload firmware. kiwi-offload ↗');
    expect(html(el)).toMatch(LINK);
  });
  it('a box: what answered (board, version, DDCs, ADC, GPS, who has it), then Save and Listen', () => {
    const el = show(
      probed({ address: 'http://192.168.9.40:8073/', host: '192.168.9.40', port: 9073, webPort: 8073, info: info({ board: 'beaglebone', adcBits: 14, adcHz: 66.666e6, hostAttached: true, host: '192.168.9.20', hostLabel: 'skimmer' }) }),
    );
    const t = text(el);
    expect(t).toContain('192.168.9.40:9073 its page ↗');
    expect(t).toContain('KiwiSDR 2 · kbridge 0.4.1 · 3 of 4 DDCs free · 14-bit ADC at 66.666 MHz · GPS fix (7 satellites)');
    expect(t).toContain('Board: beaglebone');
    expect(t).toContain('in use by skimmer (192.168.9.20): a receiver here waits until it’s free.');
    expect(t).toContain('Save and listen Save Just listen');
  });
  it('one already saved: listened to as it is', () => {
    const el = <ProbeResult res={probed({ host: '192.168.9.40', port: 9073, info: info() })} boxes={[create(KiwiBoxSchema, { id: 7, label: 'Shack', host: '192.168.9.40', port: 9073 })]} full busy={false} name="" onName={() => {}} onSave={() => {}} />;
    expect(text(el)).toContain('Saved as Shack. Listen');
  });
});

describe('a receiver on a box: its badge', () => {
  const badge = (o: MessageInitShape<typeof KiwiRxStateSchema>) => <KiwiBadge r={create(ReceiverStateSchema, { receiverId: 9, kiwi: { boxId: 3, label: 'Shack', timeSource: 'gps', gpsState: 'fix', ...o } })} />;
  it('the logo, its name and phase; Resume once stopped', () => {
    const live = badge({ phase: Phase.LIVE });
    expect(text(live)).toBe('Shack live');
    expect(html(live)).toContain('ub-badge ub-ok');
    expect(html(live)).toContain('src-kiwi');
    expect(text(badge({ phase: Phase.CONNECTING }))).toBe('Shack connecting…');
    expect(text(badge({ phase: Phase.RETRYING, retryMs: BigInt(Date.now() + 3000), message: 'no route to host' }))).toMatch(/^Shack trying again in [34] s: no route to host Retry now$/);
    expect(text(badge({ phase: Phase.ENDED, message: 'refused by the box' }))).toBe('Shack ended: refused by the box Resume');
    expect(text(badge({ phase: Phase.BUSY, message: 'in use by skimmer' }))).toBe('Shack in use by skimmer Resume');
  });
  it('no GPS fix, and an overload, marked', () => {
    const t = text(badge({ phase: Phase.LIVE, timeSource: 'system clock', overload: true }));
    expect(t).toBe('Shack live OVL no GPS fix');
    expect(html(badge({ phase: Phase.LIVE, timeSource: 'system clock' }))).toContain('title="no GPS fix: time from the box’s clock"');
  });
  it('its tooltip names kiwi-offload', () => {
    expect(html(badge({ phase: Phase.LIVE }))).toContain('A KiwiSDR running kiwi-offload (https://github.com/madpsy/kiwi-offload)');
  });
});

describe('the controls for a receiver on a box', () => {
  it('sending raw I/Q: every one; demodulating itself: as an UberSDR receiver’s (the one test, panes.demodulatedElsewhere)', () => {
    const src = import.meta.glob<string>(['./RxAudio.tsx', './Receiver.tsx'], { query: '?raw', import: 'default', eager: true });
    // (each `remote` that greys or leaves out a control is that one test, never "not the radio's"; what differs, caps)
    expect(src['./RxAudio.tsx']).toContain('const remote = useStore((x) => demodulatedElsewhere(x.receivers[id]));');
    expect(src['./RxAudio.tsx']).toContain('const caps = C.capsOf(useStore((x) => x.receivers[id]));');
    const rcv = src['./Receiver.tsx']!;
    expect(rcv.match(/const remote = [^;]+;/g)).toEqual(['const remote = panes.demodulatedElsewhere(r);', 'const remote = panes.demodulatedElsewhere(r);']);
    expect(rcv).not.toMatch(/remote = [^;]*(offRadio|kiwi)/);
    expect(rcv).toContain('disabled={!C.hasMode(caps, m)}');
    expect(rcv).toContain('disabled={!has}');
    expect(rcv).toContain('{caps.blanker && <Blanker r={r} update={update} nb2={caps.nb2} />}');
    expect(rcv).toContain('widths(mode, caps.maxWidthHz).map(');
    const raw = { kiwi: { boxId: 1, label: 'x', demod: KiwiDemod.SERVER } };
    const onBox = { kiwi: { boxId: 1, label: 'x', demod: KiwiDemod.BOX } };
    expect([panes.demodulatedElsewhere(raw), panes.demodulatedElsewhere(onBox), panes.demodulatedElsewhere({ kiwi: { boxId: 1, label: 'x' } })]).toEqual([false, true, false]);
    expect([C.capsOf(raw), C.capsOf(onBox), C.capsOf({ ubersdr: {} }), C.capsOf(undefined)]).toEqual([C.HERE, C.KIWI_BOX, C.UBERSDR, C.HERE]);
    // (the panes' logic as before: a box is a box's source whoever demodulates)
    expect([panes.kindOf(onBox), panes.offRadio(onBox), panes.groupOf(onBox)]).toEqual(['kiwi', true, '#1']);
  });
  it('the box demodulating: kweb’s modes (no RADE), ±12 kHz, slow/fast/manual AGC with its threshold and hang, its blanker without NB2', () => {
    const c = C.KIWI_BOX;
    const modes = [Mode.LSB, Mode.USB, Mode.CWL, Mode.CWU, Mode.AM, Mode.SAM, Mode.FM, Mode.RADE, Mode.IQ];
    expect(modes.filter((m) => !C.hasMode(c, m))).toEqual([Mode.RADE]);
    expect([RxAgc.OFF, RxAgc.FAST, RxAgc.MEDIUM, RxAgc.SLOW].filter((a) => C.hasAgc(c, a))).toEqual([RxAgc.OFF, RxAgc.FAST, RxAgc.SLOW]);
    expect([c.maxWidthHz, c.blanker, c.nb2, c.agcHang, c.agcThreshold, c.agcRecovery, c.agcTarget, c.elsewhere]).toEqual([24000, true, false, true, true, false, false, true]);
    expect(C.noMode(c, 'RADE')).toBe('Not on a KiwiSDR demodulating itself: the KiwiSDR has no RADE');
    expect(C.notHere(c)).toBe('Not on a KiwiSDR demodulating itself: this acts ahead of the demodulator, and the KiwiSDR demodulates');
    // (UberSDR's as it was: every mode and speed, no blanker, its hang and recovery)
    const u = C.UBERSDR;
    expect([u.modes, u.agcs, u.blanker, u.agcHang, u.agcRecovery, u.agcTarget, u.agcThreshold]).toEqual([null, null, false, true, true, false, false]);
    expect(C.notHere(u)).toBe('Not on an UberSDR receiver: this acts ahead of the demodulator, and the instance demodulates');
  });
  it('its audio panel: the blanker offered (NB, not NB2), the notches greyed, the AGC’s threshold and hang, not its target or recovery', () => {
    const p = create(ReceiverStateSchema, {}).params;
    const show = (kiwi: MessageInitShape<typeof KiwiRxStateSchema>) => {
      put({ receivers: { 9: create(ReceiverStateSchema, { receiverId: 9, params: { mode: Mode.USB, lowHz: 100, highHz: 2800, agc: { speed: RxAgc.SLOW }, nb: { kind: NbKind.NB_GATE, level: 50 } }, kiwi: { boxId: 3, label: 'Shack', ...kiwi } }) } });
      return html(<RxAudioPanel p={useStore.getState().receivers[9]!.params ?? p} update={() => {}} rate={48000} id={9} />);
    };
    const h = show({ demod: KiwiDemod.BOX });
    const fieldset = (legend: string) => h.match(new RegExp(`<fieldset[^>]*>(?:(?!</fieldset>).)*?${legend}`))![0];
    expect(fieldset('Noise blanker')).not.toMatch(/<fieldset[^>]* disabled=""/);
    expect(h).toMatch(/<button[^>]*disabled=""[^>]*title="Not on a KiwiSDR demodulating itself: the KiwiSDR has one blanker \(NB\), with a level"[^>]*>NB2<\/button>/);
    expect(h).toMatch(/<fieldset class="notchlist" disabled=""/);
    expect(h).toContain('Not on a KiwiSDR demodulating itself: the KiwiSDR demodulates, and notches act ahead of that.');
    expect((h.match(/title="Not on a KiwiSDR demodulating itself: the KiwiSDR runs the AGC, and takes only its hang and threshold"/g) ?? []).length).toBe(2);
    // (raw I/Q: nothing greyed)
    const r = show({ demod: KiwiDemod.SERVER });
    expect(r).not.toContain('Not on');
    expect(r).not.toMatch(/<fieldset[^>]* disabled=""/);    put({ receivers: {} });
  });
});

describe('who demodulates', () => {
  const box = (o: MessageInitShape<typeof KiwiRxStateSchema>) => create(ReceiverStateSchema, { receiverId: 9, kiwi: { boxId: 3, label: 'Shack', phase: Phase.LIVE, timeSource: 'gps', gpsState: 'fix', ...o } });
  const checked = (h: string) => [...h.matchAll(/<button role="radio" aria-checked="true"[^>]*>([^<]*)</g)].map((m) => m[1]);
  it('the choice: this server (every control) or the KiwiSDR (shared, fewer controls), each saying why', () => {
    const el = <DemodChoice value="server" onChange={() => {}} />;
    expect(text(el)).toBe('Demodulated by this server (raw I/Q: every control) the KiwiSDR (shares it with its web listeners; fewer controls)');
    expect(checked(html(el))).toEqual(['this server (raw I/Q: every control)']);
    expect(html(el)).toContain('needs no kbridge (which serves one host at a time) and uses less of the box’s link');
    expect(checked(html(<DemodChoice value="box" short onChange={() => {}} />))).toEqual(['the KiwiSDR']);
  });
  it('in the window: this server unless chosen for that box (remembered by its id, or an unsaved one’s address)', () => {
    put({ kiwiDemod: { '#2': 'box' } });
    const boxes = [create(KiwiBoxSchema, { id: 2, label: 'Garden', host: '192.168.9.41', port: 9073 }), create(KiwiBoxSchema, { id: 3, label: 'Loft', host: '192.168.9.42', port: 9073 })];
    expect(checked(html(<SavedList boxes={boxes} full />))).toEqual(['the KiwiSDR', 'this server']);
    const res = create(KiwiProbedSchema, { host: '192.168.9.50', port: 9073, info: info({ hostAttached: true, host: '192.168.9.20', hostLabel: 'skimmer' }) });
    const probe = () => <ProbeResult res={res} boxes={[]} full busy={false} name="" onName={() => {}} onSave={() => {}} />;
    expect(checked(html(probe()))).toEqual(['this server (raw I/Q: every control)']);
    expect(text(probe())).toContain('in use by skimmer (192.168.9.20): a receiver here waits until it’s free.');
    put({ kiwiDemod: { '@192.168.9.50:9073': 'box' } });
    expect(checked(html(probe()))).toEqual(['the KiwiSDR (shares it with its web listeners; fewer controls)']);
    // (another host on kbridge doesn't stop a box demodulating)
    expect(text(probe())).toContain('kbridge in use by skimmer (192.168.9.20): not needed while the KiwiSDR demodulates.');
    put({ kiwiDemod: {} });
  });
  it('the badge: marked when the box demodulates, its tooltip saying so with kweb’s source and codec', () => {
    expect(text(<KiwiBadge r={box({ demod: KiwiDemod.BOX })} />)).toBe('Shack demod on box live');
    expect(text(<KiwiBadge r={box({})} />)).toBe('Shack live');
    const st = box({ demod: KiwiDemod.BOX, boxSource: '40 m', boxCodec: 'adpcm', sliceRate: 192000, sliceCenterHz: 7.1e6 }).kiwi!;
    const t = K.badgeTitle(st, 0).split('\n');
    expect(t.slice(0, 4)).toEqual(['KiwiSDR (Offload) · demod on box: Shack', 'live', 'Demodulated by the KiwiSDR (its web server, as a listener): fewer controls', 'On the box: 40 m · adpcm audio']);
    expect(t.join('\n')).not.toContain('Slice:');
  });
  it('its details: the switch showing the current one, and kweb’s source and codec instead of the slice and the link', () => {
    const onBox = text(<KiwiDetails r={box({ demod: KiwiDemod.BOX, boxSource: '40 m', boxCodec: 'opus', sliceRate: 192000, sliceCenterHz: 7.1e6, linkBps: 4_600_000n })} now={0} />);
    expect(onBox).toContain('KiwiSDR (Offload) · demod on box · Shack');
    expect(onBox).toContain('Demodulated by this server the KiwiSDR On the box: 40 m · opus audio');
    expect(onBox).not.toContain('Slice:');
    expect(onBox).not.toContain('Link:');
    expect(onBox).toContain('The KiwiSDR demodulates');
    expect(checked(html(<KiwiDetails r={box({ demod: KiwiDemod.BOX })} now={0} />))).toEqual(['the KiwiSDR']);
    const raw = text(<KiwiDetails r={box({ sliceRate: 192000, sliceCenterHz: 7.1e6, sliceBits: 16, linkBps: 4_600_000n })} now={0} />);
    expect(raw).toContain('Demodulated by this server the KiwiSDR Slice: 7.100 MHz · 192 kS/s · 16-bit Link: 4.6 Mb/s');
    expect(raw).toContain('Every receiver control works here');
    expect(checked(html(<KiwiDetails r={box({})} now={0} />))).toEqual(['this server']);
  });
  it('the switch sends KiwiDemodSet for the receiver', () => {
    const src = Object.values(import.meta.glob<string>('./Kiwi.tsx', { query: '?raw', import: 'default', eager: true }))[0]!;
    expect(src).toContain('<DemodChoice value={K.whoOf(st.demod)} short onChange={(w) => kiwictl.setDemod(r.receiverId, w)} />');
  });
});
