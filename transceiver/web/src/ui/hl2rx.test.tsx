// Receivers on another of the station's HL2s in the page: the source mark, the new receiver's radio choice, the
// receiver's badge and its details, the Diversity switch on such a receiver, and that no control is greyed for one.

import { beforeEach, describe, expect, it, vi } from 'vitest';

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
import { useStore } from '../store';
import { Availability, RadioInfoSchema, RadioRxState_Phase as Phase, RadioRxStateSchema, ReceiverStateSchema } from '../wire/gen/control_pb';
import { logoOf, paneTag, SourceMark } from './SourceLogo';
import { Hl2Badge, Hl2Choice, Hl2Details } from './Hl2Rx';
import { DiversityToggle } from './Diversity';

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

const mac = (last: number) => new Uint8Array([0x00, 0x1c, 0xc0, 0xa2, 0x3f, last]);
const radio = (id: number, o: MessageInitShape<typeof RadioInfoSchema> = {}) =>
  create(RadioInfoSchema, { radioId: id, name: `R${id}`, mac: mac(id), address: `192.168.1.${60 + id}`, availability: Availability.AVAILABLE, capabilities: 3, clockIn: 'crystal', clockOut: 'off', ...o });
const rxState = (o: MessageInitShape<typeof RadioRxStateSchema> = {}) => create(RadioRxStateSchema, { radioId: 2, name: 'Garden', beside: 'Shack', phase: Phase.LIVE, ...o });
const onB = (o: MessageInitShape<typeof RadioRxStateSchema> = {}) => create(ReceiverStateSchema, { receiverId: 9, radioRx: rxState(o) });

// (rendered on its own, React reads the store's server snapshot, its first state: that's set too)
const seed = (o: object) => {
  useStore.setState(o as never);
  Object.assign(useStore.getInitialState(), o);
};

beforeEach(() => {
  seed({ radios: [radio(1, { name: 'Shack' }), radio(2, { name: 'Garden' })], bound: 1, divPairs: [], access: 'full', receivers: {} });
});

describe('the source mark', () => {
  it('the app’s radio mark for a receiver on another HL2, its name in the tooltip', () => {
    expect(logoOf({ radioRx: rxState() })).toEqual({ kind: 'hl2', title: 'On HL2 Garden' });
    expect(html(<SourceMark kind="hl2" size={12} title="On HL2 Garden" />)).toBe('<img class="ub-logo src-hl2" src="https://hl2trx.local:8443/icons/icon.svg" alt="HL2" title="On HL2 Garden" width="12" height="12"/>');
  });
  it('a pane drawing that radio names it', () => {
    expect(paneTag({ radioRx: { name: 'Garden', beside: 'Shack' } })).toEqual({ kind: 'hl2', text: 'Garden', title: 'This pane draws HL2 Garden, beside Shack: its receivers here are the pane’s own' });
  });
  it('shown where the others are: the add button, the badge, the radio list', () => {
    const src = import.meta.glob<string>(['./*.tsx'], { query: '?raw', import: 'default', eager: true });
    const f = (n: string) => src[`./${n}`]!;
    expect((f('Hl2Rx.tsx').match(/<SourceMark kind="hl2"/g) ?? []).length).toBeGreaterThanOrEqual(3);
    expect(f('Radios.tsx')).toContain('<SourceMark kind="hl2" size={12} /> Receiver here');
    // (a kind in the new receiver window, beside this radio, UberSDR and KiwiSDR (Offload))
    expect(f('AddRx.tsx')).toContain('<Hl2Choice radios={radios} bound={bound} onPick={(id) => hl2ctl.listen(id)} />');
    expect(f('Receiver.tsx')).toContain('{r.radioRx && <Hl2Badge r={r} update={update} />}');
    // (a pane drawing it: its view names the receiver as radioReceiverId)
    expect(f('App.tsx')).toContain('const viewSrc = (src: number) => panes.viewSource(src, useStore.getState().receivers);');
  });
});

describe('the new receiver’s radio choice', () => {
  it('the other radios with address and availability; the session’s own left out; unavailable ones not chosen', () => {
    const radios = [
      radio(1, { name: 'Shack' }),
      radio(2, { name: 'Garden' }),
      radio(3, { name: 'Loft', availability: Availability.IN_USE, holder: { user: 'alice' } as never }),
      radio(4, { name: 'Barn', availability: Availability.OFFLINE, receiveOnly: true }),
    ];
    const el = <Hl2Choice radios={radios} bound={1} onPick={() => {}} />;
    const t = text(el);
    expect(t).toContain('New receiver on another HL2');
    expect(t).toContain('Garden 192.168.1.62 · available');
    expect(t).toContain('Loft 192.168.1.63 · in use by alice');
    expect(t).toContain('Barn 192.168.1.64 · offline receive only');
    expect(t).not.toContain('Shack');
    expect((html(el).match(/<button class="kw-pick"( disabled="")?/g) ?? []).map((b) => b.includes('disabled'))).toEqual([false, true, true]);
    expect((html(el).match(/src-hl2/g) ?? []).length).toBe(3);
  });
  it('the session radio’s diversity partner offered, marked', () => {
    const t = text(<Hl2Choice radios={[radio(1, { name: 'Shack' }), radio(2, { name: 'Garden', availability: Availability.IN_USE, holder: { user: 'me', you: true } as never, diversityWith: 1 })]} bound={1} onPick={() => {}} />);
    expect(t).toContain('Garden 192.168.1.62 · held beside your radio diversity partner');
  });
  it('no radio taken: take one first; no other radio: said', () => {
    const none = text(<Hl2Choice radios={[radio(1), radio(2)]} bound={null} onPick={() => {}} />);
    expect(none).toContain('Take a radio first: a receiver on another HL2 runs beside your radio.');
    expect(none).not.toContain('R2');
    expect(text(<Hl2Choice radios={[radio(1)]} bound={1} onPick={() => {}} />)).toContain('No other HL2 known');
  });
});

describe('a receiver on another HL2: its badge', () => {
  it('the mark, its name and phase', () => {
    const live = <Hl2Badge r={onB()} />;
    expect(text(live)).toBe('Garden live');
    expect(html(live)).toContain('ub-badge ub-ok');
    expect(html(live)).toContain('src-hl2');
    expect(text(<Hl2Badge r={onB({ phase: Phase.STARTING })} />)).toBe('Garden starting…');
    expect(text(<Hl2Badge r={onB({ phase: Phase.ENDED, message: 'busy elsewhere' })} />)).toBe('Garden ended: busy elsewhere');
    expect(html(<Hl2Badge r={onB({ phase: Phase.ENDED })} />)).toContain('ub-badge ub-bad');
  });
  it('the diversity partner marked, its warning in the tooltip', () => {
    const el = <Hl2Badge r={onB({ diversityPartner: true })} />;
    expect(text(el)).toBe('Garden live partner');
    expect(html(el)).toContain('title="Also Shack’s diversity partner: its receive filters follow Shack’s; on another band this receiver hears through them"');
  });
  it('its details: beside, the clock, the warning', () => {
    expect(text(<Hl2Details st={rxState()} />)).toBe('Beside Shack');
    const el = <Hl2Details st={rxState({ onClock: true, diversityPartner: true })} />;
    expect(text(el)).toBe('Beside Shack On Shack’s clock (tuned with its frequency calibration) Also Shack’s diversity partner: its receive filters follow Shack’s; on another band this receiver hears through them');
    expect(html(el)).toContain('class="warn-text h2-warn"');
  });
});

describe('diversity on a receiver on another HL2', () => {
  it('its switch shown (Kiwi’s and UberSDR’s aren’t), naming that radio’s own partner', () => {
    expect(text(<DiversityToggle r={onB()} />)).toContain('Diversity');
    seed({ radios: [radio(1, { name: 'Shack' }), radio(2, { name: 'Garden' }), radio(3, { name: 'Loft', diversityWith: 2 })], divPairs: [{ radioA: 2, radioB: 3, wiring: 'none' }] });
    expect(html(<DiversityToggle r={onB()} />)).toContain('combine this receiver with Loft');
    // (no radio held: none)
    seed({ bound: null });
    expect(html(<DiversityToggle r={onB()} />)).toBe('');
  });
  it('the strip hides it for UberSDR, KiwiSDR (Offload) and USB SDR receivers but an RSPduo’s tuners', () => {
    const rcv = import.meta.glob<string>('./Receiver.tsx', { query: '?raw', import: 'default', eager: true })['./Receiver.tsx']!;
    expect(rcv).toContain('{!remote && !r.kiwi && (!r.usbRx || usbPairable(r.usbRx.key)) && <DiversityToggle r={r} />}');
    expect(rcv).not.toMatch(/radioRx[^\n]*DiversityToggle|DiversityToggle[^\n]*radioRx/);
  });
});

describe('diversity on an RSPduo’s tuner', () => {
  const onTuner = (key: string) => create(ReceiverStateSchema, { receiverId: 12, usbRx: { key, label: 'SDRplay RSPduo 2234ABCD, tuner 1' } });
  it('its switch shown with no radio held, naming the other tuner; none for a device with one tuner', () => {
    seed({ bound: null, radios: [] });
    const h = html(<DiversityToggle r={onTuner('sdrplay:2234ABCD:1')} />);
    expect(h).toContain('Diversity');
    expect(h).toContain('the RSPduo’s other tuner');
    expect(h).toContain('2 MS/s');
    expect(html(<DiversityToggle r={onTuner('sdrplay:1A0001:0')} />)).toBe('');
  });
});

describe('no control is greyed for a receiver on another HL2', () => {
  it('“demodulated elsewhere” is UberSDR’s alone', async () => {
    const panes = await import('../engine/panes');
    expect(panes.demodulatedElsewhere({ radioRx: { radioId: 2, name: 'Garden' } })).toBe(false);
    const src = import.meta.glob<string>(['./Receiver.tsx', './RxAudio.tsx'], { query: '?raw', import: 'default', eager: true });
    for (const s of Object.values(src)) expect(s).not.toMatch(/remote = [^;]*radioRx/);
  });
});
