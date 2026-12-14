import { describe, expect, it } from 'vitest';
import { refusal } from './blocked';

describe('a socket refused', () => {
  const info = (access: string, auth: string) => ({ server: 'hl2trx 0.6.1', access, auth });
  it('blocked: loaded again, the page says so', () => {
    expect(refusal(403, null)).toBe('blocked');
  });
  it('its sign-in gone (the server restarted): loaded again, the sign-in shows', () => {
    expect(refusal(200, info('none', 'token'))).toBe('signed out');
  });
  it('anything else: the socket tries again', () => {
    expect(refusal(200, info('full', 'token'))).toBeNull();
    expect(refusal(200, info('full', 'local'))).toBeNull();
    expect(refusal(200, info('listen', 'listen'))).toBeNull();
    expect(refusal(502, null)).toBeNull();
    expect(refusal(200, null)).toBeNull();
  });
});
