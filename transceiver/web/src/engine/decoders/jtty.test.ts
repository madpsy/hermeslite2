// A JTTY QSO's ADIF fields, case for case with WSJT-X's AdifQso::to_adif (logbook/AdifQso.cpp).

import { describe, expect, it } from 'vitest';
import { logFields, type JttyLogAsk } from './jtty';

const at = Date.UTC(2026, 11, 18, 22, 16, 19);
const q = (o: Partial<JttyLogAsk>): JttyLogAsk => ({ call: 'K1ABC', grid: '', freqHz: 7_079_500, timeOn: at, timeOff: at + 61_000, sent: '', rcvd: '', profile: 'none', myCall: 'M9PSY', myGrid: 'IO86', comment: '', ...o });

describe('logFields', () => {
  it('logs MFSK / JTTY with the dial-plus-Tx frequency, band and times', () => {
    expect(logFields(q({ sent: '599 001', rcvd: '599 005' }))).toEqual({
      CALL: 'K1ABC', MODE: 'MFSK', SUBMODE: 'JTTY', RST_SENT: '599', RST_RCVD: '599', QSO_DATE: '20261218', TIME_ON: '221619',
      QSO_DATE_OFF: '20261218', TIME_OFF: '221720', FREQ: '7.079500', BAND: '40m', STATION_CALLSIGN: 'M9PSY', MY_GRIDSQUARE: 'IO86',
      STX: '001', SRX: '005',
    });
  });

  it('keeps Field Day’s exchanges as strings, the received one as its class and section', () => {
    const f = logFields(q({ sent: '1A EMA', rcvd: '3A WMA', profile: 'fd' }));
    expect(f).toMatchObject({ STX_STRING: '1A EMA', CONTEST_ID: 'ARRL-FIELD-DAY', SRX_STRING: '3A WMA', CLASS: '3A', ARRL_SECT: 'WMA' });
    expect(f.RST_SENT).toBeUndefined();
  });

  it('takes RTTY Roundup’s received state, and EU VHF’s report+serial', () => {
    expect(logFields(q({ sent: '599 MA', rcvd: '599 NH', profile: 'rtty' }))).toMatchObject({ STX_STRING: '599 MA', STATE: 'NH' });
    expect(logFields(q({ sent: '59001 IO86', rcvd: '57012 JO01' }))).toMatchObject({ STX: '001', SRX: '012' });
  });

  it('leaves out a one-word exchange and other empty fields', () => {
    const f = logFields(q({ sent: '001', rcvd: '' }));
    expect(f.STX).toBeUndefined();
    expect(f.STX_STRING).toBeUndefined();
    expect(f.GRIDSQUARE).toBeUndefined();
  });
});
