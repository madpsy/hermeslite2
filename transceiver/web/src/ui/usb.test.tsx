// USB SDRs in the page: the logo and a pane's tag, the window's devices (what each is and how it is), a device's
// controls drawn from its options (some only while another has a value) and saved with their types, Save and Forget,
// the checks, the receiver's badge and its details, and the controller: listing, saving, forgetting, the server's
// list taken in, a receiver started, and receivers kept for a reload and brought back.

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
import { Mode, ReceiverParamsSchema, ReceiverStateSchema, UsbCheckSchema, UsbCheckStep_State as Step, UsbDeviceSchema, UsbRxState_Phase as Phase, UsbRxStateSchema, type ReceiverState } from '../wire/gen/control_pb';
import { useStore } from '../store';
import * as P from '../engine/prefs';
import * as U from '../engine/usbsdr';
import { logoOf, paneTag, SourceMark } from './SourceLogo';
import { Checks, Controls, DeviceEdit, DeviceList, UsbBadge, UsbDetails } from './Usb';
import * as usbctl from './usbctl';
import * as uberctl from './uberctl';

const html = (el: React.ReactElement) => renderToStaticMarkup(el).replace(/<link rel="preload"[^>]*>/g, '');
const text = (el: React.ReactElement) =>
  html(el)
    .replace(/<[^>]+>/g, ' ')
    .replace(/&#x27;/g, '’')
    .replace(/&amp;/g, '&')
    .replace(/\s+/g, ' ')
    .trim();

const put = (o: Record<string, unknown>) => {
  useStore.setState(o as never);
  Object.assign(useStore.getInitialState(), o);
};

let sent: { case: string; value: Record<string, unknown> }[] = [];
let reqId = 100;

beforeEach(() => {
  sent = [];
  localStorage.clear();
  put({ send: (m: unknown) => (sent.push(m as never), ++reqId), receivers: {}, selectedRx: null, access: 'full', connected: true, codec: 'opus', usbDevices: null, usbChecks: [], usbOpen: false, addRxOpen: false });
});

const HFPLUS = JSON.stringify({
  controls: [
    { id: 'agc', label: 'AGC', kind: 'toggle', default: true, help: "The HF+'s own gain control" },
    { id: 'low_threshold', label: 'AGC threshold', kind: 'select', choices: [{ value: false, label: 'High' }, { value: true, label: 'Low' }], default: false, when: ['agc', true] },
    { id: 'att_db', label: 'Attenuator', kind: 'select', choices: [0, 6, 12, 18].map((d) => ({ value: d, label: `${d} dB` })), default: 0, when: ['agc', false] },
    { id: 'preamp', label: 'Preamp', kind: 'toggle', default: false },
    { id: 'if_gain', label: 'IF gain', kind: 'range', min: 20, max: 59, step: 1, unit: 'dB', default: 40 },
  ],
  lo_hz: 9000,
  hi_hz: 31e6,
  max_span_hz: 912000,
  note: 'Its firmware is older than R6',
});

const dev = (o: MessageInitShape<typeof UsbDeviceSchema> = {}) =>
  create(UsbDeviceSchema, { key: 'airspyhf:3b52', kind: 'airspyhf', model: 'Airspy HF+', serial: '3b52', present: true, optionsJson: HFPLUS, ...o });

const rxOn = (id: number, o: MessageInitShape<typeof UsbRxStateSchema> = {}, hz = 7_074_000): ReceiverState =>
  create(ReceiverStateSchema, {
    receiverId: id,
    params: { freqMhz: BigInt(hz * 1000), mode: Mode.USB, lowHz: 100, highHz: 2800 },
    usbRx: create(UsbRxStateSchema, { key: 'airspyhf:3b52', label: 'HF+', phase: Phase.LIVE, centerHz: 7.1e6, rate: 912e3, loHz: 6.7e6, hiHz: 7.5e6, gainDb: 18, receivers: 1, ...o }),
  });

describe('the logo and a pane’s tag', () => {
  it('a USB plug for a receiver on a USB SDR; the pane drawing it names it', () => {
    expect(logoOf({ usbRx: { key: 'airspyhf:3b52', label: 'HF+' } })).toEqual({ kind: 'usb', title: 'On USB SDR HF+' });
    expect(html(<SourceMark kind="usb" size={12} />)).toBe('<img class="ub-logo src-usb" src="https://hl2trx.local:8443/icons/usb-sdr.svg" alt="USB SDR" width="12" height="12"/>');
    expect(paneTag({ usbRx: { label: 'HF+' } })).toMatchObject({ kind: 'usb', text: 'HF+' });
    expect(paneTag({ usbRx: { label: 'HF+' } })!.title).toContain('This pane draws USB SDR HF+');
  });
  it('the icon is our own: a plug on a dark tile', () => {
    const svg = Object.values(import.meta.glob<string>('../../public/icons/usb-sdr.svg', { query: '?raw', import: 'default', eager: true }))[0]!;
    expect(svg).toContain('viewBox="0 0 16 16"');
    expect(svg).toContain('fill="#0b0d0f"');
  });
});

describe('the window’s devices', () => {
  it('each with its name, what it is, how it is, its calibration; Listen only where it can', () => {
    const list = [dev({ label: 'Loop', saved: true, calDb: -2.5, detail: 'firmware R3.0.7' }), dev({ key: 'sdrplay:1:0', kind: 'sdrplay', model: 'RSP1A', serial: '1', inUse: true }), dev({ key: 'airspyhf:old', serial: 'old', present: false, saved: true, optionsJson: '', detail: 'not plugged in' })];
    const t = text(<DeviceList devices={list} full listed />);
    expect(t).toContain('Loop Airspy HF+ · 3b52 · firmware R3.0.7 plugged in saved cal -2.5 dB Listen Settings');
    expect(t).toContain('RSP1A 1 SDRplay RSP1A · 1 in use by another program Listen Settings');
    expect(t).toContain('Airspy HF+ old Airspy HF+ · old · not plugged in not plugged in saved Listen Settings');
    const h = html(<DeviceList devices={list} full listed />);
    expect(h.match(/<button class="btn primary" disabled=""/g)).toHaveLength(2);
    expect(text(<DeviceList devices={[]} full listed />)).toContain('None plugged in or saved.');
    expect(text(<DeviceList devices={[]} full listed={false} />)).toBe('Not listed yet.');
  });
});

describe('a device’s settings', () => {
  it('its controls from its options: those shown now, each as its kind (a toggle, a select, a range)', () => {
    const o = U.optionsOf(HFPLUS)!;
    const h = html(<Controls controls={o.controls} values={{}} onChange={() => {}} />);
    expect(text(<Controls controls={o.controls} values={{}} onChange={() => {}} />)).toBe('AGC AGC threshold High Low Preamp IF gain 40 dB');
    expect(h).toContain('title="The HF+&#x27;s own gain control"><input type="checkbox" checked=""/> AGC');
    expect(h).toMatch(/<select><option value="0" selected="">High<\/option><option value="1">Low<\/option><\/select>/);
    expect(h).toContain('<input type="range" min="20" max="59" step="1" value="40"/>');
    // (the AGC off: its attenuator instead of its threshold)
    const off = { agc: false, att_db: 12 };
    expect(text(<Controls controls={o.controls} values={off} onChange={() => {}} />)).toBe('AGC Attenuator 0 dB 6 dB 12 dB 18 dB Preamp IF gain 40 dB');
    expect(html(<Controls controls={o.controls} values={off} onChange={() => {}} />)).toContain('<option value="2" selected="">12 dB</option>');
  });
  it('a value none of a select’s choices: shown, not chosen', () => {
    const o = U.optionsOf(HFPLUS)!;
    expect(html(<Controls controls={o.controls} values={{ agc: false, att_db: 7 }} onChange={() => {}} />)).toContain('<option value="-1" disabled="" selected="">7</option>');
  });
  it('the editor: name, calibration, its controls and note, where it tunes; Save, and Forget for a saved one', () => {
    const t = text(<DeviceEdit d={dev({ saved: true, label: 'Loop', calDb: 1.25 })} onDone={() => {}} />);
    expect(t).toContain('Name Calibration dB AGC AGC threshold');
    expect(t).toContain('Its firmware is older than R6');
    expect(t).toContain('Tunes 0.009–31 MHz, up to 912 kHz at once.');
    expect(t).toMatch(/Save Forget… Close$/);
    const h = html(<DeviceEdit d={dev({ saved: true, label: 'Loop', calDb: 1.25 })} onDone={() => {}} />);
    expect(h).toContain('value="Loop"');
    expect(h).toContain('value="1.3"');
    expect(h).toContain('placeholder="Airspy HF+ 3b52"');
    // (not saved: nothing to forget; unplugged: no controls to draw)
    expect(text(<DeviceEdit d={dev()} onDone={() => {}} />)).toMatch(/Save Close$/);
    expect(text(<DeviceEdit d={dev({ present: false, optionsJson: '', saved: true })} onDone={() => {}} />)).toContain('Its controls show while it’s plugged in.');
  });
  it('Save sends its name, calibration and every control’s value with its type; an unplugged one’s settings as they were', async () => {
    const o = U.optionsOf(HFPLUS)!;
    const p = usbctl.save('airspyhf:3b52', 'Loop', -2.5, U.settingsJson(o.controls, { agc: false, att_db: 12 }));
    expect(sent[0]).toEqual({ case: 'usbSave', value: { key: 'airspyhf:3b52', label: 'Loop', calDb: -2.5, settingsJson: '{"agc":false,"low_threshold":false,"att_db":12,"preamp":false,"if_gain":40}' } });
    uberctl.reply(reqId, { case: 'ack', value: {} } as never);
    await expect(p).resolves.toBeUndefined();
    // (refused: the server's reason, shown where it was saved)
    const q = usbctl.save('airspyhf:3b52', 'Loop', 0, '{"att_db":"lots"}');
    uberctl.reply(reqId, { case: 'error', value: { message: 'att_db: not one of its steps' } } as never);
    await expect(q).rejects.toThrow('att_db: not one of its steps');
    expect(String(DeviceEdit)).toContain('d.settingsJson');
  });
  it('Forget: by its key; not saved, the server’s words', async () => {
    const p = usbctl.forget('airspyhf:3b52');
    expect(sent[0]).toEqual({ case: 'usbForget', value: { key: 'airspyhf:3b52' } });
    uberctl.reply(reqId, { case: 'ack', value: {} } as never);
    await expect(p).resolves.toBeUndefined();
    const q = usbctl.forget('airspyhf:x');
    uberctl.reply(reqId, { case: 'error', value: { message: "that SDR isn't saved" } } as never);
    await expect(q).rejects.toThrow("that SDR isn't saved");
  });
});

describe('the checks', () => {
  it('each kind’s steps (state, what it found, what to do when it isn’t ok) and its summary', () => {
    const checks = [
      create(UsbCheckSchema, {
        kind: 'sdrplay',
        summary: 'The service isn’t running',
        steps: [
          { name: 'USB', state: Step.OK, detail: '1 RSP seen', fix: 'not shown' },
          { name: 'Service', state: Step.FAIL, detail: 'sdrplay_apiService not running', fix: 'sudo systemctl start sdrplay' },
          { name: 'Stream', state: Step.SKIP },
        ],
      }),
      create(UsbCheckSchema, { kind: 'airspyhf', steps: [{ name: 'Firmware', state: Step.WARN, detail: 'R3.0.7', fix: 'R4 or later' }] }),
    ];
    const t = text(<Checks checks={checks} />);
    expect(t).toBe(
      'SDRplay ok USB : 1 RSP seen failed Service : sdrplay_apiService not running sudo systemctl start sdrplay skipped Stream The service isn’t running Airspy HF+ warning Firmware : R3.0.7 R4 or later',
    );
    expect(html(<Checks checks={checks} />)).toContain('class="usb-step s-failed"');
  });
});

describe('the receiver’s badge', () => {
  it('its name, its state; OVL when it overloaded', () => {
    expect(text(<UsbBadge r={rxOn(4)} />)).toBe('HF+ live');
    expect(text(<UsbBadge r={rxOn(4, { overload: true })} />)).toBe('HF+ live OVL');
    expect(text(<UsbBadge r={rxOn(4, { outside: true, message: 'outside its window: following A on 14.074 MHz' })} />)).toBe('HF+ outside its window');
    expect(html(<UsbBadge r={rxOn(4, { outside: true, message: 'outside its window: following A on 14.074 MHz' })} />)).toContain('title="outside its window: following A on 14.074 MHz"');
    expect(html(<UsbBadge r={rxOn(4)} />)).toContain('class="ub-badge ub-ok"');
    expect(html(<UsbBadge r={rxOn(4, { phase: Phase.ENDED, message: 'unplugged' })} />)).toContain('class="ub-badge ub-bad"');
  });
  it('its details: the device, hear while transmitting (off by default), its window, gain, losses, who shares it', () => {
    put({ usbDevices: [dev({ label: 'HF+' })] });
    const r = rxOn(4, { dropped: 2048n, receivers: 3, overload: true });
    const t = text(<UsbDetails r={r} now={0} update={() => {}} />);
    expect(t).toContain('USB SDR · HF+ Airspy HF+ · 3b52 live Hear while transmitting');
    expect(t).toContain('Window: 7.100 MHz · 6.700–7.500 MHz · 912 kS/s');
    expect(t).toContain('Gain: 18.0 dB ahead of its ADC');
    expect(t).toContain('Overload in the last second');
    expect(t).toContain('2,048 samples dropped');
    expect(t).toContain('Shared by 3 receivers on this server');
    expect(t).toContain('Its settings…');
    expect(t).toContain('Every receiver control works here');
    expect(html(<UsbDetails r={r} now={0} update={() => {}} />)).toContain('<input type="checkbox"/> Hear while transmitting');
    const kept = rxOn(4);
    kept.params!.keepDuringTx = true;
    expect(html(<UsbDetails r={kept} now={0} update={() => {}} />)).toContain('<input type="checkbox" checked=""/> Hear while transmitting');
    // (outside its window: why it's silent)
    expect(text(<UsbDetails r={rxOn(4, { outside: true, message: 'outside its window: following A' })} now={0} />)).toContain('outside its window: following A');
  });
  it('shown on the receiver’s strip, and no diversity there', () => {
    const rcv = import.meta.glob<string>('./Receiver.tsx', { query: '?raw', import: 'default', eager: true })['./Receiver.tsx']!;
    expect(rcv).toContain('{r.usbRx && <UsbBadge r={r} update={update} />}');
  });
});

describe('the controller', () => {
  it('a list asked for (checks too when asked); the answer, by its id, into the store', async () => {
    const p = usbctl.list();
    expect(sent[0]).toEqual({ case: 'usbList', value: { check: false } });
    const checks = [create(UsbCheckSchema, { kind: 'airspyhf', summary: 'ok' })];
    expect(usbctl.take(reqId, { case: 'usbDevices', value: { devices: [dev()], checks, atMs: 1n } } as never)).toBe(true);
    await expect(p).resolves.toMatchObject({ devices: [{ key: 'airspyhf:3b52' }] });
    expect(useStore.getState().usbDevices!.map((d) => d.key)).toEqual(['airspyhf:3b52']);
    expect(useStore.getState().usbChecks).toEqual(checks);
    void usbctl.list(true).catch(() => {});
    expect(sent[1]).toEqual({ case: 'usbList', value: { check: true } });
    // (one pushed without checks, as the saved list changes: the last checks stay)
    usbctl.take(0, { case: 'usbDevices', value: { devices: [], checks: [], atMs: 2n } } as never);
    expect(useStore.getState().usbDevices).toEqual([]);
    expect(useStore.getState().usbChecks).toEqual(checks);
    expect(usbctl.take(0, { case: 'kiwiBoxes', value: { boxes: [] } } as never)).toBe(false);
  });
  it('the App takes the server’s list by this route', () => {
    const app = import.meta.glob<string>('./App.tsx', { query: '?raw', import: 'default', eager: true })['./App.tsx']!;
    expect(app).toMatch(/case 'usbDevices':\s*usbctl\.take\(m\.reqId, msg\);/);
    expect(app).toContain('usbctl.restore();');
    expect(app).toContain('<UsbHost />');
  });
  it('Listen: a receiver on the device by its key, on the selected receiver’s tuning when it reaches it; the window closes', () => {
    put({ usbDevices: [dev()], usbOpen: true, addRxOpen: true, receivers: { 2: create(ReceiverStateSchema, { receiverId: 2, params: { freqMhz: 7_100_000_000n, mode: Mode.LSB, lowHz: -2800, highHz: -100 } }) }, selectedRx: 2 });
    usbctl.listen('airspyhf:3b52');
    expect(sent[0]!.case).toBe('receiverCreate');
    const v = sent[0]!.value as { usb: unknown; params: { freqMhz: bigint; mode: Mode }; clientRef: bigint };
    expect(v.usb).toEqual({ key: 'airspyhf:3b52' });
    expect([v.params.freqMhz, v.params.mode]).toEqual([7_100_000_000n, Mode.LSB]);
    expect(v.clientRef).toBe(uberctl.NEW_REF);
    expect([useStore.getState().usbOpen, useStore.getState().addRxOpen]).toEqual([false, false]);
    // (past the device's range: 20 m FT8)
    sent = [];
    put({ receivers: { 2: create(ReceiverStateSchema, { receiverId: 2, params: { freqMhz: 145_500_000_000n, mode: Mode.FM, lowHz: -6000, highHz: 6000 } }) } });
    usbctl.listen('airspyhf:3b52');
    expect((sent[0]!.value as { params: { freqMhz: bigint } }).params.freqMhz).toBe(14_074_000_000n);
  });
  it('not past 16 receivers', () => {
    put({ receivers: Object.fromEntries(Array.from({ length: 16 }, (_, i) => [i + 1, create(ReceiverStateSchema, { receiverId: i + 1 })])) });
    usbctl.listen('airspyhf:3b52');
    expect(sent).toEqual([]);
  });
});

describe('kept for a reload', () => {
  const params = create(ReceiverParamsSchema, { freqMhz: 7_074_000_000n, mode: Mode.USB, lowHz: 100, highHz: 2800, keepDuringTx: true });
  it('the receivers on devices, every setting; not the ended ones', () => {
    useStore.setState({ receivers: { 4: rxOn(4), 6: rxOn(6, { phase: Phase.ENDED }), 7: create(ReceiverStateSchema, { receiverId: 7, params }) } });
    const k = usbctl.keptNow();
    expect(k.map((x) => [x.key, x.label])).toEqual([['airspyhf:3b52', 'HF+']]);
    expect(U.cleanKept(JSON.parse(JSON.stringify(k)))).toEqual(k);
  });
  it('brought back on a (re)connection, signed in, with none on devices already', () => {
    P.put('usbRxs', [U.keptOf(rxOn(4).usbRx!, params)]);
    usbctl.restore();
    expect(sent).toHaveLength(1);
    const v = sent[0]!.value as { clientRef: bigint; params: unknown; usb: unknown };
    expect(v.clientRef).toBe(uberctl.BACK_REF);
    expect(v.params).toEqual(params);
    expect(v.usb).toEqual({ key: 'airspyhf:3b52' });
    // (not again while some are there; not for a page that isn't signed in)
    sent = [];
    useStore.setState({ receivers: { 9: rxOn(9) } });
    usbctl.restore();
    useStore.setState({ receivers: {}, access: 'listen' as never });
    usbctl.restore();
    expect(sent).toEqual([]);
  });
  it('kept as they change while connected (not while being brought back)', () => {
    const now = vi.spyOn(Date, 'now').mockReturnValue(Date.now() + 10_000);
    const off = usbctl.watchKept();
    useStore.setState({ receivers: { 4: rxOn(4) } });
    expect(P.get('usbRxs').map((k) => k.label)).toEqual(['HF+']);
    off();
    now.mockRestore();
  });
  it('not kept with the radio’s own receivers', () => {
    const src = import.meta.glob<string>('../engine/kept.ts', { query: '?raw', import: 'default', eager: true })['../engine/kept.ts']!;
    expect(src).toContain('!receivers[id]?.usbRx');
  });
});
