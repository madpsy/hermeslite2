import { describe, expect, it } from 'vitest';
import * as U from './uploads';

describe('LoTW certificates', () => {
  const DAY = 86_400_000;
  const cert = (from: number, to: number): U.LotwCert => ({
    id: 1,
    callsign: 'M9PSY',
    dxcc: '223',
    name: '',
    valid_from_ms: from,
    valid_to_ms: to,
    qso_first: '2020-01-01',
    qso_end: '2030-12-31',
    last_upload_ms: 0,
    added_ms: 0,
  });

  it('valid, expiring within 30 days (renew it), expired, or not valid yet', () => {
    const now = 1_800_000_000_000;
    expect(U.certState(cert(now - DAY, now + 31 * DAY), now)).toBe('valid');
    expect(U.certState(cert(now - DAY, now + 29 * DAY), now)).toBe('expiring');
    expect(U.certState(cert(now - DAY, now), now)).toBe('expired');
    expect(U.certState(cert(now, now + 365 * DAY), now)).toBe('not yet');
  });
});
