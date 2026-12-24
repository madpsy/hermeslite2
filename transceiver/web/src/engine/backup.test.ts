import { describe, expect, it } from 'vitest';
import * as BK from './backup';

describe('backup', () => {
  it('a passphrase of 8 or more, typed the same twice', () => {
    expect(BK.passphraseProblem('short', 'short')).toContain('8 or more');
    expect(BK.passphraseProblem('long enough', 'long enougH')).toContain('differ');
    expect(BK.passphraseProblem('long enough', 'long enough')).toBeNull();
  });
  it('the passphrase sent as base64 of its UTF-8', () => {
    expect(atob(BK.passphraseHeader('pässwörd'))).toBe(String.fromCharCode(...new TextEncoder().encode('pässwörd')));
    expect(BK.passphraseHeader('abc')).toBe('YWJj');
  });
  it('what a backup holds, in a line', () => {
    const t = BK.describe({ meta: { created_ms: Date.UTC(2026, 11, 16, 12, 30), version: '0.8.2', host: 'pi5b' }, summary: { logbooks: 1, qsos: 1234, sessions: 3, radios: 2, bytes: 1 }, files: 5, restarting: false });
    expect(t).toBe('Made 2026-12-16 12:30 UTC on pi5b by hl2trx 0.8.2: 1 logbook, 1,234 QSOs, 3 sessions, 2 radios, 5 other files.');
    const b = BK.describe({ meta: { created_ms: 0, version: '1', host: 'h' }, summary: { logbooks: 1, qsos: 1, sessions: 1, radios: 1, bookmarks: 41, bytes: 1 }, files: 1, restarting: false });
    expect(b).toContain('1 radio, 41 bookmarks, 1 other file.');
  });
});
