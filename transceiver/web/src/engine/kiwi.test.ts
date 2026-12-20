import { describe, expect, it } from 'vitest';
import { create, type MessageInitShape } from '@bufbuild/protobuf';
import * as K from './kiwi';
import { KiwiBoxSchema, KiwiFoundSchema, KiwiInfoSchema, KiwiLocalSchema, KiwiRxState_Phase as Phase, KiwiRxStateSchema, Mode, ReceiverParamsSchema } from '../wire/gen/control_pb';

const info = (o: MessageInitShape<typeof KiwiInfoSchema> = {}) => create(KiwiInfoSchema, { model: 2, kbridge: '0.4.1', hostDdcs: 4, hostDdcsInUse: 1, adcBits: 14, adcHz: 66.666e6, timeSource: 'gps', gpsState: 'fix', gpsUsed: 7, ...o });
const rx = (o: MessageInitShape<typeof KiwiRxStateSchema> = {}) => create(KiwiRxStateSchema, { boxId: 3, label: 'Shack', phase: Phase.LIVE, timeSource: 'gps', gpsState: 'fix', ...o });

describe('an address typed or pasted', () => {
  it('a host, host:port, or the box’s page address (kbridge’s port from the page’s)', () => {
    expect(K.parseAddress('192.168.9.40')).toEqual({ host: '192.168.9.40', port: 9073, fromPage: false });
    expect(K.parseAddress(' kiwisdr.local:9074 ')).toEqual({ host: 'kiwisdr.local', port: 9074, fromPage: false });
    expect(K.parseAddress('http://192.168.9.40:8073/')).toEqual({ host: '192.168.9.40', port: 9073, fromPage: true });
    expect(K.parseAddress('https://kiwi.example.org:8073/?f=7074usb')).toEqual({ host: 'kiwi.example.org', port: 9073, fromPage: true });
    expect(K.parseAddress('[fe80::1]:9073')).toEqual({ host: 'fe80::1', port: 9073, fromPage: false });
    expect(K.parseAddress('fe80::1')).toEqual({ host: 'fe80::1', port: 9073, fromPage: false });
    expect(K.parseAddress('kiwi/')).toEqual({ host: 'kiwi', port: 9073, fromPage: false });
  });
  it('anything else is not an address', () => {
    for (const s of ['', '   ', 'kiwi:0', 'kiwi:70000', 'kiwi:abc', 'two words', 'http://', '-kiwi', 'kiwi..local']) expect(K.parseAddress(s), s).toBeNull();
    // (an empty port after the colon: kbridge's)
    expect(K.parseAddress('[::1]:')).toEqual({ host: '::1', port: 9073, fromPage: false });
    expect(K.parseAddress('kiwi:')).toEqual({ host: 'kiwi', port: 9073, fromPage: false });
  });
  it('is shown as what it will be checked as', () => {
    expect(K.addressNote('')).toBe('');
    expect(K.addressNote('192.168.9.40')).toBe('kbridge at 192.168.9.40:9073');
    expect(K.addressNote('http://192.168.9.40:8073/')).toBe('kbridge at 192.168.9.40:9073 (from its page’s address)');
    expect(K.addressNote('[fe80::1]:9100')).toBe('kbridge at [fe80::1]:9100');
    expect(K.addressNote('kiwi:abc')).toMatch(/^Not an address/);
  });
  it('the box’s own page', () => {
    expect(K.kwebUrl('192.168.9.40', 8073)).toBe('http://192.168.9.40:8073/');
    expect(K.kwebUrl('192.168.9.40', 0)).toBe('http://192.168.9.40:8073/');
    expect(K.kwebUrl('fe80::1', 8080)).toBe('http://[fe80::1]:8080/');
  });
});

describe('what a box says of itself', () => {
  it('its model, free DDCs, GPS', () => {
    expect(K.modelText(info())).toBe('KiwiSDR 2');
    expect(K.modelText(info({ model: 0 }))).toBe('KiwiSDR');
    expect(K.ddcsFree(info())).toBe(3);
    expect(K.ddcsFree(info({ hostDdcsInUse: 9 }))).toBe(0);
    expect(K.gpsText(info())).toBe('GPS fix (7 satellites)');
    expect(K.gpsText(info({ timeSource: 'system clock', gpsState: 'acquiring', gpsUsed: 0 }))).toBe('GPS acquiring');
    expect(K.gpsText(info({ timeSource: 'none', gpsState: '', gpsUsed: 0 }))).toBe('no GPS');
    expect(K.infoLine(info())).toBe('KiwiSDR 2 · kbridge 0.4.1 · 3 of 4 DDCs free · 14-bit ADC at 66.666 MHz · GPS fix (7 satellites)');
  });
  it('time not from GPS is said', () => {
    expect(K.timeNote('gps')).toBe('');
    expect(K.timeNote('')).toBe('');
    expect(K.timeNote('system clock')).toBe('no GPS fix: time from the box’s clock');
    expect(K.timeNote('none')).toBe('no GPS fix: time from the box’s clock');
  });
  it('who has its kbridge: free, this server, another host', () => {
    expect(K.useOf(undefined)).toEqual({ use: 'unknown', text: 'not checked yet' });
    expect(K.useOf(info())).toEqual({ use: 'free', text: 'free' });
    // (the server says when the host is itself: any session's receivers)
    expect(K.useOf(info({ hostAttached: true, hostIsUs: true, host: '192.168.9.5', hostLabel: 'hl2trx' }))).toEqual({ use: 'ours', text: 'in use by this server' });
    expect(K.useOf(info({ hostAttached: true, host: '192.168.9.20', hostLabel: 'skimmer' })).text).toBe('in use by skimmer (192.168.9.20)');
    expect(K.useOf(info({ hostAttached: true, host: '192.168.9.20' })).text).toBe('in use by 192.168.9.20');
    expect(K.useOf(info({ hostAttached: true }))).toEqual({ use: 'other', text: 'in use by another host' });
  });
});

describe('the boxes to choose for a new receiver', () => {
  const saved = [create(KiwiBoxSchema, { id: 4, label: 'Shack', host: '192.168.9.40', port: 9073, info: info() }), create(KiwiBoxSchema, { id: 5, label: '', host: 'kiwi2', port: 9100, originKey: 'kiwi2._kbridge._tcp.local' })];
  const found = create(KiwiFoundSchema, {
    done: true,
    local: [
      create(KiwiLocalSchema, { host: '192.168.9.40', port: 9073, info: info() }),
      create(KiwiLocalSchema, { host: '192.168.9.77', port: 9100, mdns: 'kiwi2._kbridge._tcp.local' }),
      create(KiwiLocalSchema, { host: '192.168.9.41', port: 9073, webPort: 8080, mdns: 'garden.local', info: info({ model: 1 }) }),
    ],
  });
  it('saved first, then those found that aren’t saved (by address or mDNS name)', () => {
    const t = K.targets(saved, found);
    expect(t.map((x) => [x.key, x.label, x.boxId, x.address])).toEqual([
      ['s:4', 'Shack', 4, '192.168.9.40:9073'],
      ['s:5', 'kiwi2:9100', 5, 'kiwi2:9100'],
      ['l:192.168.9.41:9073', '192.168.9.41:9073', 0, '192.168.9.41:9073'],
    ]);
    expect(t[2]!.mdns).toBe('garden.local');
    expect(t[2]!.webPort).toBe(8080);
    expect(K.targets([], null)).toEqual([]);
  });
  it('a found box is matched to its saved one', () => {
    expect(K.savedAs(saved, '192.168.9.40', 9073)?.id).toBe(4);
    expect(K.savedAs(saved, '192.168.9.40', 0)?.id).toBe(4);
    expect(K.savedAs(saved, '192.168.9.40', 9100)).toBeUndefined();
    expect(K.savedAs(saved, '10.0.0.1', 9100, 'kiwi2._kbridge._tcp.local')?.id).toBe(5);
  });
  it('starts on the selected receiver’s tuning when the box reaches it (0–33.3 MHz)', () => {
    expect(K.startAt({ hz: 7.074e6, mode: Mode.USB })).toEqual({ hz: 7.074e6, mode: Mode.USB, same: true });
    expect(K.startAt({ hz: 0.198e6, mode: Mode.AM })).toEqual({ hz: 0.198e6, mode: Mode.AM, same: true });
    expect(K.startAt({ hz: 33.3e6, mode: Mode.IQ }).same).toBe(true);
    expect(K.startAt({ hz: 50.313e6, mode: Mode.USB })).toEqual({ hz: 14.074e6, mode: Mode.USB, same: false });
    expect(K.startAt(null)).toEqual({ hz: 14.074e6, mode: Mode.USB, same: false });
  });
});

describe('the receiver’s badge', () => {
  it('says each phase', () => {
    const now = 1_000_000;
    expect(K.phaseText(rx({ phase: Phase.CONNECTING }), now)).toBe('connecting…');
    expect(K.phaseText(rx(), now)).toBe('live');
    expect(K.phaseText(rx({ phase: Phase.RETRYING, retryMs: BigInt(now + 4200), message: 'connection reset' }), now)).toBe('trying again in 5 s: connection reset');
    expect(K.phaseText(rx({ phase: Phase.RETRYING, retryMs: BigInt(now - 10) }), now)).toBe('trying again…');
    expect(K.phaseText(rx({ phase: Phase.ENDED, message: 'refused by the box' }), now)).toBe('ended: refused by the box');
    expect(K.phaseText(rx({ phase: Phase.ENDED }), now)).toBe('ended');
    // (the server's words as they are)
    expect(K.phaseText(rx({ phase: Phase.BUSY, message: 'in use by skimmer' }), now)).toBe('in use by skimmer');
    expect(K.phaseText(rx({ phase: Phase.BUSY, message: 'in use by 192.168.9.20:9073' }), now)).toBe('in use by 192.168.9.20:9073');
    expect(K.phaseText(rx({ phase: Phase.BUSY }), now)).toBe('in use by another host');
  });
  it('its colour, and Resume once it has stopped', () => {
    expect(K.phaseClass(rx())).toBe('ok');
    expect(K.phaseClass(rx({ overload: true }))).toBe('warn');
    expect(K.phaseClass(rx({ phase: Phase.CONNECTING }))).toBe('wait');
    expect(K.phaseClass(rx({ phase: Phase.RETRYING }))).toBe('wait');
    expect(K.phaseClass(rx({ phase: Phase.ENDED }))).toBe('bad');
    expect(K.phaseClass(rx({ phase: Phase.BUSY }))).toBe('bad');
    expect([Phase.CONNECTING, Phase.LIVE, Phase.RETRYING, Phase.ENDED, Phase.BUSY].map((p) => K.resumable(rx({ phase: p })))).toEqual([false, false, false, true, true]);
  });
  it('its slice and the link', () => {
    expect(K.sliceText(rx())).toBe('');
    expect(K.sliceText(rx({ sliceCenterHz: 14.1e6, sliceRate: 192_000, sliceBits: 16 }))).toBe('14.100 MHz · 192 kS/s · 16-bit');
    expect(K.linkText(rx())).toBe('');
    expect(K.linkText(rx({ linkBps: 4_600_000n, linkMaxBps: 40_000_000n, receivers: 2 }))).toBe('4.6 of 40 Mb/s · 2 receivers');
    expect(K.linkText(rx({ linkBps: 12_000_000n }))).toBe('12 Mb/s');
  });
  it('its tooltip names the box, the slice, the link, the GPS and time, and kiwi-offload', () => {
    const t = K.badgeTitle(rx({ timeSource: 'system clock', gpsState: 'acquiring', sliceCenterHz: 7.1e6, sliceRate: 96_000, sliceBits: 16, linkBps: 2_000_000n, linkMaxBps: 40_000_000n, overload: true }), 0);
    expect(t.split('\n')).toEqual([
      'KiwiSDR (Offload): Shack',
      'live',
      'Slice: 7.100 MHz · 96 kS/s · 16-bit',
      'Link: 2.0 of 40 Mb/s',
      'GPS acquiring',
      'no GPS fix: time from the box’s clock',
      'ADC overload in the last second',
      'A KiwiSDR running kiwi-offload (https://github.com/madpsy/kiwi-offload)',
      'Click for its details',
    ]);
  });
});

describe('a receiver on a box, kept for a reload', () => {
  const params = create(ReceiverParamsSchema, { freqMhz: 7_074_000_000n, mode: Mode.USB, lowHz: 100, highHz: 2800, binaural: true, nb: { enabled: true } as never });
  it('every setting comes back', () => {
    const k = K.keptOf(rx(), params);
    expect(k).toMatchObject({ boxId: 3, address: '', label: 'Shack' });
    expect(K.paramsOf(k)).toEqual(params);
    // (an unsaved box: by the address it's connected at, its label apart)
    expect(K.keptOf(rx({ boxId: 0, label: 'garden.local', address: '192.168.9.41:9073' }), params)).toMatchObject({ boxId: 0, address: '192.168.9.41:9073', label: 'garden.local' });
  });
  it('one the box can’t tune, or damaged, doesn’t', () => {
    expect(K.paramsOf(K.keptOf(rx(), create(ReceiverParamsSchema, { freqMhz: 50_313_000_000n, mode: Mode.USB })))).toBeNull();
    expect(K.paramsOf({ boxId: 3, address: '', label: '', params: '%%%' })).toBeNull();
  });
  it('cleaned as it’s loaded', () => {
    const good = K.keptOf(rx(), params);
    expect(K.cleanKept('x')).toBeUndefined();
    expect(K.cleanKept([good, null, { boxId: 0, address: 'not an address!', label: '', params: good.params }, { boxId: 0, address: '192.168.9.41:9073', label: 'x'.repeat(80), params: good.params }, { boxId: 2, params: '' }])).toEqual([
      good,
      { boxId: 0, address: '192.168.9.41:9073', label: 'x'.repeat(60), params: good.params },
    ]);
  });
  it('boxes are told apart: saved by id, unsaved by address', () => {
    expect(K.boxKey({ boxId: 3, label: 'Shack' })).toBe('#3');
    expect(K.boxKey({ boxId: 0, label: 'garden', address: '192.168.9.41:9073' })).toBe('@192.168.9.41:9073');
    expect(K.boxKey({ boxId: 0, label: '192.168.9.41:9073' })).toBe('@192.168.9.41:9073');
  });
  it('the badge links the box’s page from the address it’s connected at', () => {
    expect(K.rxPage(rx({ address: '192.168.9.41:9073', webPort: 8073 }))).toBe('http://192.168.9.41:8073/');
    expect(K.rxPage(rx({ address: '[fe80::1]:9073', webPort: 0 }))).toBe('http://[fe80::1]:8073/');
    expect(K.rxPage(rx({ address: '' }))).toBeNull();
  });
});
