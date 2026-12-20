// The new receiver window: one "Add receiver…" button in place of the four, the kinds (this radio, another HL2,
// UberSDR, KiwiSDR (Offload)) each with its line and its own list, why one can't be added, the kind remembered,
// and each kind's receiver made as before (the window closing).

import { beforeEach, describe, expect, it, vi } from 'vitest';

vi.mock('leaflet', () => ({ default: { Layer: class {} } }));
vi.hoisted(() => {
  const mem = new Map<string, string>();
  const g = globalThis as Record<string, unknown>;
  g.localStorage = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, String(v)), removeItem: (k: string) => void mem.delete(k), clear: () => mem.clear(), key: () => null, length: 0 };
  g.window = Object.assign(globalThis, { innerWidth: 1200, innerHeight: 800, addEventListener: () => {}, removeEventListener: () => {} });
  g.document = { baseURI: 'https://hl2trx.local:8443/' };
});

import { renderToStaticMarkup } from 'react-dom/server';
import { create, type MessageInitShape } from '@bufbuild/protobuf';
import { useStore } from '../store';
import * as P from '../engine/prefs';
import { KiwiBoxSchema, KiwiDemod, Availability, RadioInfoSchema, ReceiverStateSchema } from '../wire/gen/control_pb';
import { AddRx, AddRxButton, KINDS, radioReason } from './AddRx';
import * as hl2ctl from './hl2ctl';
import * as kiwictl from './kiwictl';
import * as uberctl from './uberctl';

const html = (el: React.ReactElement) => renderToStaticMarkup(el).replace(/<link rel="preload"[^>]*>/g, '');
const text = (el: React.ReactElement) =>
  html(el)
    .replace(/<[^>]+>/g, ' ')
    .replace(/&#x27;/g, '’')
    .replace(/&amp;/g, '&')
    .replace(/\s+/g, ' ')
    .trim();

const mac = (id: number) => new Uint8Array([0, 0x1c, 0xc0, 0xa2, 0x3f, id]);
const radio = (id: number, o: MessageInitShape<typeof RadioInfoSchema> = {}) =>
  create(RadioInfoSchema, { radioId: id, name: `R${id}`, mac: mac(id), address: `192.168.1.${60 + id}`, availability: Availability.AVAILABLE, capabilities: 3, ...o });

let sent: { case: string; value: Record<string, unknown> }[] = [];
// (rendered on its own, React reads the store's first state: that's set too)
const seed = (o: object) => {
  useStore.setState(o as never);
  Object.assign(useStore.getInitialState(), o);
};

beforeEach(() => {
  sent = [];
  localStorage.clear();
  seed({
    send: (m: unknown) => (sent.push(m as never), 1),
    radios: [radio(1, { name: 'Shack' }), radio(2, { name: 'Garden' })],
    bound: 1,
    receivers: {},
    selectedRx: null,
    access: 'full',
    connected: true,
    codec: 'opus',
    addRxOpen: true,
    addRxKind: 'radio',
    kiwiBoxes: [],
    kiwiFound: null,
    kiwiDemod: {},
    ubersdrInstances: [],
    ubersdrFound: null,
  });
});

const src = import.meta.glob<string>(['./*.tsx'], { query: '?raw', import: 'default', eager: true });
const f = (n: string) => src[`./${n}`]!;

describe('one button for a new receiver', () => {
  it('"Add receiver…" in place of "Add receiver", "UberSDR…", "KiwiSDR (Offload)…" and "HL2…", in the strip and the docked audio panel', () => {
    expect(f('Receiver.tsx').match(/<AddRxButton \/>/g)).toHaveLength(2);
    for (const [n, s] of Object.entries(src)) expect(s, n).not.toMatch(/<(UbersdrAdd|KiwiAdd|Hl2Add)\b|function (UbersdrAdd|KiwiAdd|Hl2Add)\b/);
    expect(f('Receiver.tsx')).not.toMatch(/>\s*Add receiver\s*</);
    expect(text(<AddRxButton />)).toBe('Add receiver…');
    expect(html(<AddRxButton />)).toContain('aria-haspopup="dialog"');
    // (the window over the page, its receiver on this radio as the button made it)
    expect(f('App.tsx')).toContain('<AddRxDialog onRadio={createRx} />');
    expect(f('App.tsx')).toMatch(/function createRx\(\): void \{[\s\S]*?case: 'receiverCreate'[\s\S]*?clientRef: 2n/);
  });
  it('the UberSDR and KiwiSDR windows still reachable, to manage what’s saved', () => {
    expect(f('AddRx.tsx')).toContain('<Manage what="UberSDR" onOpen={() => set({ ubersdrOpen: true })} />');
    expect(f('AddRx.tsx')).toContain('<Manage what="KiwiSDR (Offload)" onOpen={openKiwi} />');
    expect(f('Radios.tsx')).toContain('<SourceMark kind="kiwi" size={12} /> KiwiSDR (Offload)…');
    expect(f('Radios.tsx')).toContain('<SourceMark kind="hl2" size={12} /> Receiver here');
  });
});

describe('the window', () => {
  it('the four kinds, each with its line, as tabs (the arrows move between them); the last chosen shown', () => {
    const t = text(<AddRx onRadio={() => {}} />);
    for (const [, name, line] of KINDS) expect(t).toContain(`${name} ${line}`);
    expect(KINDS.map(([k]) => k)).toEqual(['radio', 'hl2', 'ubersdr', 'kiwi']);
    const h = html(<AddRx onRadio={() => {}} />);
    expect(h).toContain('role="dialog" aria-modal="true" aria-label="Add receiver"');
    expect(h.match(/role="tab" aria-selected="true"[^>]*>/g)).toHaveLength(1);
    expect(h).toMatch(/id="addrx-radio" role="tab" aria-selected="true"[^>]*tabindex="0"/);
    expect(h).toMatch(/id="addrx-kiwi" role="tab" aria-selected="false"[^>]*tabindex="-1"/);
    // (Escape and a click outside close it, as the page's other windows)
    expect(f('AddRx.tsx')).toContain("const esc = (e: KeyboardEvent) => e.key === 'Escape' && set({ addRxOpen: false });");
    expect(f('AddRx.tsx')).toContain('onClick={(e) => e.target === e.currentTarget && close()}');
  });
  it('the kind chosen is remembered in the page’s settings', () => {
    useStore.getState().set({ addRxKind: 'ubersdr' });
    expect(P.get('addRxKind')).toBe('ubersdr');
    useStore.getState().set({ addRxKind: 'kiwi' });
    expect(P.get('addRxKind')).toBe('kiwi');
    seed({ addRxKind: 'kiwi' });
    expect(html(<AddRx onRadio={() => {}} />)).toMatch(/id="addrx-kiwi" role="tab" aria-selected="true"/);
  });
  it('this radio: one click; not without a radio, nor past 16 receivers, saying why', () => {
    expect(text(<AddRx onRadio={() => {}} />)).toContain('A receiver on Shack, at the centre of the focused pane. Every control works. Add receiver');
    expect(html(<AddRx onRadio={() => {}} />)).toMatch(/<button class="btn primary">Add receiver<\/button>/);
    expect(radioReason(1, 3)).toBe('');
    expect(radioReason(null, 0)).toBe('Take a radio first: no radio is in use');
    expect(radioReason(1, 16)).toBe('At most 16 receivers: remove one first');
    seed({ bound: null });
    const h = html(<AddRx onRadio={() => {}} />);
    expect(h).toMatch(/<button class="btn primary" disabled="" title="Take a radio first: no radio is in use">Add receiver<\/button>/);
    expect(text(<AddRx onRadio={() => {}} />)).toContain('A receiver on your radio');
    // (the button makes it and closes the window)
    expect(f('AddRx.tsx')).toContain('<RadioKind onRadio={() => (onRadio(), close())} />');
  });
  it('another HL2: the radio choice, or "take a radio first"', () => {
    seed({ addRxKind: 'hl2' });
    const t = text(<AddRx onRadio={() => {}} />);
    expect(t).toContain('New receiver on another HL2');
    expect(t).toContain('Garden');
    expect(t).not.toMatch(/Shack 192\.168\.1\.61/);
    seed({ bound: null });
    expect(text(<AddRx onRadio={() => {}} />).toLowerCase()).toContain('take a radio first');
  });
  it('UberSDR: the window’s own lists, its sign-in note; Manage…', () => {
    // (its address tab: the public list's map wants a browser)
    P.put('ubersdrTab', 'add');
    seed({ addRxKind: 'ubersdr', access: 'listen' });
    const t = text(<AddRx onRadio={() => {}} />);
    expect(t).toContain('Sign in to listen through UberSDR receivers.');
    expect(t).toMatch(/Saved .*On this network Public list By address/);
    expect(t).toContain('Manage…');
  });
  it('KiwiSDR (Offload): the window’s lists with who demodulates, what a box must run; Manage…', () => {
    seed({ addRxKind: 'kiwi', kiwiBoxes: [create(KiwiBoxSchema, { id: 2, label: 'Garden', host: '192.168.9.41', port: 9073 })], kiwiDemod: { '#2': 'box' } });
    const t = text(<AddRx onRadio={() => {}} />);
    expect(t).toContain('A KiwiSDR running the kiwi-offload firmware, not the stock KiwiSDR software.');
    expect(t).toContain('Manage…');
    expect(t).toContain('Found on this network');
    expect(t).toContain('Garden its page ↗ 192.168.9.41:9073 Demodulated by this server the KiwiSDR Listen Edit');
    expect(html(<AddRx onRadio={() => {}} />)).toMatch(/<button role="radio" aria-checked="true"[^>]*>the KiwiSDR</);
  });
});

describe('each kind’s receiver, made as before, closes the window', () => {
  it('another HL2', () => {
    hl2ctl.listen(2);
    expect(sent[0]!.case).toBe('receiverCreate');
    expect(sent[0]!.value.radio).toEqual({ radioId: 2 });
    expect(useStore.getState().addRxOpen).toBe(false);
  });
  it('UberSDR', () => {
    uberctl.listen({ saved: 4, url: '', name: 'Elitedesk', minHz: 0, maxHz: 30e6 } as never, { defaultFrequencyHz: 7_074_000, defaultMode: 'usb' });
    expect(sent[0]!.value.ubersdr).toEqual({ instanceId: 4, url: '', label: 'Elitedesk' });
    expect(useStore.getState().addRxOpen).toBe(false);
  });
  it('KiwiSDR (Offload), demodulated as chosen for the box', () => {
    kiwictl.listen({ boxId: 2, label: 'Garden', address: '192.168.9.41:9073' }, 'box');
    expect(sent[0]!.value.kiwi).toEqual({ boxId: 2, address: '', label: 'Garden', demod: KiwiDemod.BOX });
    expect(useStore.getState().addRxOpen).toBe(false);
  });
  it('not past 16 receivers: the window stays, saying why', () => {
    const rxs = Object.fromEntries(Array.from({ length: 16 }, (_, i) => [i + 1, create(ReceiverStateSchema, { receiverId: i + 1 })]));
    useStore.setState({ receivers: rxs });
    kiwictl.listen({ boxId: 2, label: 'Garden', address: '' });
    expect(sent).toEqual([]);
    expect(useStore.getState().addRxOpen).toBe(true);
  });
});
