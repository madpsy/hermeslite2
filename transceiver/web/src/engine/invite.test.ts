import { afterEach, describe, expect, it, vi } from 'vitest';
import * as I from './invite';

const CODE = 'k7Rm2Qx9LpW4tZc8NbHdAA';
const pages = (o: Partial<I.Pages> = {}): I.Pages => ({ home: 'https://192.168.1.5:8443', internet: null, via: false, proxied: false, ...o });

describe('a one-time link', () => {
  it('leads to this network or the internet link; where the page asking came by, first', () => {
    const at = (p: Partial<I.Pages>, origin = 'http://127.0.0.1:8073') => I.places(pages(p), origin).map((x) => `${x.place} ${x.url}`);
    const net = 'https://a-b.trycloudflare.com';
    expect(at({})).toEqual(['home https://192.168.1.5:8443']);
    expect(at({ internet: net })).toEqual(['home https://192.168.1.5:8443', `internet ${net}`]);
    expect(at({ internet: net, via: true }, net)).toEqual([`internet ${net}`, 'home https://192.168.1.5:8443']);
    expect(at({ home: null })).toEqual([]);
    // (a proxy's address, which only the page knows)
    expect(at({ proxied: true }, 'https://radio.example')).toEqual(['home https://radio.example']);
  });

  it('has its code after the #; the copied one asks first, the QR code doesn’t', () => {
    expect(I.linkOf('https://192.168.1.5:8443', CODE)).toBe(`https://192.168.1.5:8443/#in=${CODE}`);
    expect(I.qrOf('https://a.example/', CODE)).toBe(`https://a.example/#qr=${CODE}`);
    expect(I.codeIn(new URL(I.linkOf('https://a.example', CODE)).hash)).toEqual({ code: CODE, ask: true });
    expect(I.codeIn(new URL(I.qrOf('https://a.example', CODE)).hash)).toEqual({ code: CODE, ask: false });
    for (const h of ['', '#', '#in=', '#in=short', `#x=${CODE}`, `#in=${CODE}&a`, `#in=${CODE}<b>`]) expect(I.codeIn(h)).toBeNull();
  });

  it('is taken out of the address as the page opens; an address without one is left alone', () => {
    const replaceState = vi.fn();
    expect(I.take({ hash: `#qr=${CODE}`, pathname: '/', search: '?s=ab' }, { replaceState })).toEqual({ code: CODE, ask: false });
    expect(replaceState).toHaveBeenCalledExactlyOnceWith(null, '', '/?s=ab');
    expect(I.take({ hash: '#other', pathname: '/', search: '' }, { replaceState })).toBeNull();
    expect(replaceState).toHaveBeenCalledTimes(1);
  });

  it('says how long it still works', () => {
    expect([3600, 3570, 90, 89, 60, 59, 0.4, -3].map(I.left)).toEqual(['60 min left', '60 min left', '2 min left', '1 min left', '1 min left', '59 s left', '1 s left', '0 s left']);
  });
});

describe('asking the server', () => {
  afterEach(() => vi.unstubAllGlobals());
  const answers = (status: number, body?: object) => {
    const f = vi.fn(async (_u: string, _i?: RequestInit) => new Response(body ? JSON.stringify(body) : null, { status }));
    vi.stubGlobal('fetch', f);
    return f;
  };
  it('a new one, in another’s place; the first password when there’s none', async () => {
    const f = answers(200, { id: 'x', code: CODE, left_s: 3600, pages: pages() });
    expect((await I.make({ replaces: 'old' })).code).toBe(CODE);
    expect([f.mock.calls[0]![0], f.mock.calls[0]![1]!.method, f.mock.calls[0]![1]!.body]).toEqual(['/api/invite', 'POST', '{"replaces":"old"}']);
    answers(409, { error: 'set a password first', needs: 'password' });
    await expect(I.make()).rejects.toBeInstanceOf(I.NeedsPassword);
    answers(403, { error: 'sign in' });
    await expect(I.make()).rejects.toThrow('sign in');
    answers(204);
    await expect(I.end('x')).resolves.toBeUndefined();
  });
  it('the code handed over: in, no longer good, or refused', async () => {
    const f = answers(204);
    expect(await I.use(CODE)).toBe('in');
    expect([f.mock.calls[0]![0], f.mock.calls[0]![1]!.body]).toEqual(['/api/login', `{"code":"${CODE}"}`]);
    answers(410);
    expect(await I.use(CODE)).toBe('gone');
    answers(403);
    expect(await I.use(CODE)).toBe('refused');
  });
});
