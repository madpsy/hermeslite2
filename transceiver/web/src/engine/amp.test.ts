import { describe, expect, it } from 'vitest';
import { antenna, byMaker, isNet, limits, looksSerial, statusText, type AmpFamily } from './amp';
import { AmpStatusSchema } from '../wire/gen/control_pb';
import { create } from '@bufbuild/protobuf';
import { AmpReading, AmpState, type AmpStatus, type TxStatus } from '../wire/gen/control_pb';

const acomCaps = { readings: [AmpReading.AMP_FWD, AmpReading.AMP_REV, AmpReading.AMP_SWR], baudAuto: false };

describe('amplifier link', () => {
  it("takes the meters' limits from the model, else from its rating", () => {
    const a = { ratedW: 700, maxW: 800, revRatedW: 129, revMaxW: 170, hotC: 65 } as unknown as AmpStatus;
    expect(limits(a)).toEqual({ fwd: 700, fwdMax: 800, rev: 129, revMax: 170, hotC: 65 });
    const kpa = { ratedW: 500, maxW: 600, revRatedW: 0, revMaxW: 0, hotC: 0 } as unknown as AmpStatus;
    expect(limits(kpa)).toEqual({ fwd: 500, fwdMax: 600, rev: 90, revMax: 117, hotC: 65 });
    expect(limits({} as AmpStatus).fwd).toBe(1000);
  });

  it("takes the antenna's readings from the amplifier only while it transmits", () => {
    const st = (state: AmpState, caps = acomCaps) =>
      ({ fwdW: 4.8, revW: 0.1, swr: 1.1, amp: { caps, link: 'up', state, model: 'ACOM 700S', fwdW: 650, revW: 12, swr: 1.3 } }) as unknown as TxStatus;
    expect(antenna(st(AmpState.AMP_TRANSMITTING))).toEqual({ fwd: 650, rev: 12, swr: 1.3, amp: 'ACOM 700S' });
    expect(antenna(st(AmpState.AMP_OPERATE))).toEqual({ fwd: 4.8, rev: 0.1, swr: 1.1, amp: '' });
    // no reflected reading (a KPA500's): from its SWR
    const kpa = antenna(st(AmpState.AMP_TRANSMITTING, { readings: [AmpReading.AMP_FWD, AmpReading.AMP_SWR], baudAuto: false }));
    expect(kpa.rev).toBeCloseTo(650 * (0.3 / 2.3) ** 2, 6);
  });

  it('puts what it reports in the status line, as its own display shows it', () => {
    const a = (fault: string, tempUnitUnknown = false, warning = '') =>
      ({ caps: acomCaps, link: 'up', model: 'ACOM 700S', stateName: 'operate', band: '20 m', tempC: 28, fault, warning, tempUnitUnknown }) as unknown as AmpStatus;
    expect(statusText(a('')).text).toBe('ACOM 700S · operate · 20 m · 28 °C');
    expect(statusText(a('', false, 'CAT error')).text).toBe('ACOM 700S · operate · 20 m · 28 °C · CAT error');
    expect(statusText(a('PA load SWR too high')).text).toBe('ACOM 700S · operate · 20 m · 28 °C · fault: PA load SWR too high');
    expect(statusText(a('', true)).text).toBe('ACOM 700S · operate · 20 m · 28 °');
  });

  it('says plainly when it doesn’t answer: switched off, most likely, and what to do', () => {
    const off = (caps: object, baud = 0) => create(AmpStatusSchema, { link: 'no answer', port: '/dev/serial/by-id/usb-FTDI_FT232R_USB_UART_A9V2I0HT-if00-port0', baud, caps: caps as never });
    const acom = { powerOn: true, baudAuto: false, bauds: [9600], defaultBaud: 9600 };
    expect(statusText(off(acom))).toEqual({ text: 'The amplifier isn’t answering: it’s probably switched off. Power on switches it on from here.', tone: 'dim' });
    expect(statusText(off({ powerOn: false, baudAuto: true, bauds: [4800, 38400], defaultBaud: 38400 })).text).toBe(
      'The amplifier isn’t answering: it’s probably switched off. Once it’s switched on it connects by itself.',
    );
    // (a speed set, not found: the other reason)
    expect(statusText(off({ powerOn: false, baudAuto: false, bauds: [9600, 115200], defaultBaud: 115200 }, 9600)).text).toBe(
      'The amplifier isn’t answering: it’s probably switched off. Once it’s switched on it connects by itself. If it is on, check it’s set to 9600 bit/s, as in Radios.',
    );
    // (the port's name isn't in it)
    expect(statusText(off(acom)).text).not.toContain('/dev/');
    // on the network: its address, not a speed
    const kpa1500 = { powerOn: true, baudAuto: false, bauds: [9600, 38400], defaultBaud: 38400, net: 'tcp', netPort: 1500, serial: true };
    const net = create(AmpStatusSchema, { link: 'no answer', port: '192.168.1.50', caps: kpa1500 as never });
    expect(statusText(net).text).toBe('The amplifier isn’t answering: it’s probably switched off. Power on switches it on from here. If it is on, check its address in Radios.');
    expect(statusText(off(kpa1500)).text).not.toContain('address');
  });

  it('tells a serial port from a network address as the server does', () => {
    for (const s of ['/dev/ttyUSB0', 'COM3', 'com12', '\\\\.\\COM10', '/dev/cu.usbserial-A1']) expect(looksSerial(s)).toBe(true);
    for (const s of ['192.168.1.50', 'kpa1500.local:1500', 'COMPUTER', 'com']) expect(looksSerial(s)).toBe(false);
    expect(isNet({ net: 'tcp', serial: true }, '10.0.0.2')).toBe(true);
    expect(isNet({ net: 'tcp', serial: true }, 'COM4')).toBe(false);
    expect(isNet({ net: 'http', serial: false }, '/dev/x')).toBe(true);
    expect(isNet({ net: '', serial: true }, '10.0.0.2')).toBe(false);
    expect(isNet(undefined, '10.0.0.2')).toBe(false);
  });

  it('groups the families by maker, in the order given', () => {
    const f = (maker: string, family: string) => ({ maker, family }) as AmpFamily;
    const g = byMaker([f('ACOM', 'S'), f('Elecraft', 'KXPA100'), f('Elecraft', 'KPA500'), f('SPE', 'Expert')]);
    expect(g.map(([m, l]) => [m, l.map((x) => x.family)])).toEqual([
      ['ACOM', ['S']],
      ['Elecraft', ['KXPA100', 'KPA500']],
      ['SPE', ['Expert']],
    ]);
  });
});
