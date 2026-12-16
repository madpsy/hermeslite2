import { describe, expect, it } from 'vitest';
import * as S from './secure';

describe('a page over http', () => {
  const loc = { hostname: 'hl2trx.local', pathname: '/', search: '?s=abc', hash: '' };
  it('is told where the same page is over https', () => {
    expect(S.httpsUrl(loc, 443)).toBe('https://hl2trx.local/?s=abc');
    expect(S.httpsUrl({ ...loc, hostname: '192.168.9.110', pathname: '/x', hash: '#h' }, 8443)).toBe('https://192.168.9.110:8443/x?s=abc#h');
    expect(S.httpsUrl({ ...loc, hostname: 'fe80::1' }, 8443)).toBe('https://[fe80::1]:8443/?s=abc');
    expect(S.httpsUrl(loc, null)).toBeNull();
  });
  it('says why audio can’t start', () => {
    expect(S.audioProblem(new TypeError("Cannot read properties of undefined (reading 'addModule')"), true)).toMatch(/plain http/);
    expect(S.audioProblem(new Error('denied'), false)).toBe('Audio couldn’t start: denied');
    expect(S.insecure({ isSecureContext: false })).toBe(true);
    expect(S.insecure({ isSecureContext: true })).toBe(false);
    expect(S.insecure(undefined)).toBe(false);
  });
});
