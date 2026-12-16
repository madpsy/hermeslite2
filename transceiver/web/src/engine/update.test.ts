import { describe, expect, it } from 'vitest';
import { newer, ownBuild } from './update';

const doc = (srcs: string[]) => ({ querySelectorAll: () => srcs.map((s) => ({ getAttribute: () => s })) }) as unknown as Document;

describe('a newer page on the server', () => {
  it("knows this page's build by its module script, none from the development server", () => {
    expect(ownBuild(doc(['/assets/index-BiAdzixy.js']))).toBe('/assets/index-BiAdzixy.js');
    expect(ownBuild(doc(['https://shack.local:8443/assets/index-AbC_12.js']))).toBe('/assets/index-AbC_12.js');
    expect(ownBuild(doc(['/@vite/client', '/src/main.tsx']))).toBeNull();
    expect(ownBuild(doc([]))).toBeNull();
  });

  it("says so when the server's build isn't this page's", () => {
    const own = '/assets/index-BiAdzixy.js';
    expect(newer(own, { web: '/assets/index-BiAdzixy.js', server: 'hl2trx 0.8.2' })).toBeNull();
    expect(newer(own, { web: '/assets/index-New1.js', server: 'hl2trx 0.8.3' })).toEqual({ build: '/assets/index-New1.js', server: 'hl2trx 0.8.3' });
    // (a server from before builds were told, or one without a built page, or this page from the development server)
    expect(newer(own, { server: 'hl2trx 0.8.2' })).toBeNull();
    expect(newer(own, { web: null })).toBeNull();
    expect(newer(null, { web: '/assets/index-New1.js' })).toBeNull();
    expect(newer(own, null)).toBeNull();
  });
});
