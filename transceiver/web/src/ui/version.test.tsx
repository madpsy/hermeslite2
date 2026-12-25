import { afterEach, describe, expect, it, vi } from 'vitest';
import { renderToStaticMarkup } from 'react-dom/server';
import { check, put, read, said, standing, steps, useVersion, type Version } from '../engine/version';
import { Line, Newer, NewVersion, VersionLine } from './Version';

const DEB = 'wget -O a.deb https://github.com/x/a.deb && sudo apt install ./a.deb';
const v = (o: Partial<Version> = {}): Version => ({
  app: '0.20.0', newest: '0.21.0', newer: true, notes: 'https://github.com/x/releases/tag/v0.21.0', how: 'mac', url: 'https://github.com/x/a.dmg', command: null,
  host: 'rpi4', here: false, daily: true, later: false, checked_ms: Date.UTC(2026, 11, 25, 12), error: '', ...o,
});
const current = v({ newest: '0.20.0', newer: false, url: null });
afterEach(() => {
  useVersion.setState({ v: null });
  vi.unstubAllGlobals();
});

describe('a newer hl2trx', () => {
  it('is said with both versions, its notes, and the download or the line that updates it', () => {
    const app = renderToStaticMarkup(<Newer v={v()} />);
    for (const x of ['hl2trx 0.21.0 is available', 'this server has 0.20.0', 'href="https://github.com/x/a.dmg"', 'tag/v0.21.0', 'Not now']) expect(app).toContain(x);
    expect(app).not.toContain('>Copy<');
    const deb = renderToStaticMarkup(<Newer v={v({ how: 'deb', command: DEB })} />);
    expect(deb).toContain('sudo apt install ./a.deb');
    expect(deb).toContain('>Copy<');
    expect(deb).not.toContain('>Download<');
    // (a release without this computer's file: its page only)
    const none = renderToStaticMarkup(<Newer v={v({ how: 'program', url: null })} />);
    expect(none).not.toContain('>Download<');
    expect(none).toContain('What’s new');
  });
  it('says where: this computer, or the server’s by name', () => {
    expect(steps(v())).toBe('Download it on the server’s computer (rpi4), quit hl2trx server from its icon in the menu bar, drag the new one into Applications, and open it.');
    expect(steps(v({ here: true, how: 'windows' }))).toBe('Download it and run it: it takes this one’s place.');
    expect(steps(v({ how: 'deb', command: DEB }))).toContain('in a terminal on the server’s computer (rpi4):');
    expect(steps(v({ how: 'script', command: 'x', here: true }))).toContain('in a terminal on this computer:');
    expect(steps(v({ how: 'program', url: null, host: '' }))).toBe('To update it, get the new one from its release page, on the server’s computer.');
  });
  it('isn’t said by itself when there’s none, or when put off: then the line in Radios offers it', () => {
    expect([v(), v({ later: true }), current].map(said)).toEqual([true, false, false]);
    const line = (x: Version) => renderToStaticMarkup(<Line v={x} />);
    expect(line(v({ later: true }))).toContain('How to update');
    for (const x of [v(), current]) expect(line(x)).not.toContain('How to update');
    expect(line(current)).toMatch(/checked=""/);
    expect(line({ ...current, daily: false })).not.toMatch(/checked=""/);
    // (nothing before the server has answered)
    expect([<NewVersion key="n" />, <VersionLine key="l" />].map((e) => renderToStaticMarkup(e))).toEqual(['', '']);
  });
  it('where it stands, in words', () => {
    expect(standing(v())).toBe('0.21.0 is available.');
    expect(standing(current)).toMatch(/^The newest, as of 25 Dec.*\.$/);
    expect(standing(v({ newer: false, newest: '0.19.0' }))).toMatch(/^Newer than the release \(0\.19\.0\), as of /);
    expect(standing({ ...current, error: 'no DNS' })).toMatch(/The last look failed: no DNS\.$/);
    expect(standing(v({ newer: false, newest: null }))).toBe('It hasn’t looked for a newer one yet.');
    expect(standing(v({ newer: false, newest: null, error: 'no DNS' }))).toBe('It couldn’t look for a newer one: no DNS.');
  });
  it('asks the server, keeps what it says, and passes on why not', async () => {
    const f = vi.fn(async () => new Response(JSON.stringify(current)));
    vi.stubGlobal('fetch', f);
    await read();
    await check();
    await put({ later: true });
    expect(f.mock.calls.map((c: unknown[]) => [c[0], (c[1] as RequestInit).method, (c[1] as RequestInit).body])).toEqual([
      ['/api/version', 'GET', undefined],
      ['/api/version/check', 'POST', undefined],
      ['/api/version', 'PUT', '{"later":true}'],
    ]);
    expect(useVersion.getState().v).toEqual(current);
    vi.stubGlobal('fetch', async () => new Response('{"error":"not you"}', { status: 403 }));
    await expect(read()).rejects.toThrow('not you');
    expect(useVersion.getState().v).toEqual(current);
  });
});
