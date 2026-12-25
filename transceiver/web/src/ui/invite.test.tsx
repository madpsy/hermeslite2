import { describe, expect, it } from 'vitest';
import { renderToStaticMarkup } from 'react-dom/server';
import type { Connected } from '../engine/visitors';
import { Invite, QrCode } from './Invite';
import { ByLink, SignIn, Users } from './Start';

const IPHONE = 'Mozilla/5.0 (iPhone; CPU iPhone OS 18_2 like Mac OS X) AppleWebKit/605.1.15 Version/18.2 Mobile/15E148 Safari/604.1';
const one = (o: Partial<Connected>): Connected => ({ ip: '192.168.1.20', country: '', agent: IPHONE, tunnel: false, since_ms: 0, id: 7, local: false, you: false, link: false, can_kick: true, ...o });

describe('who’s on a session', () => {
  const html = (of: Connected[], kicking: number | null = null) => renderToStaticMarkup(<Users of={of} kicking={kicking} onKick={() => {}} />);
  it('by address and browser, all it calls itself in the tooltip, and how they came', () => {
    const h = html([one({ link: true })]);
    for (const x of ['192.168.1.20', 'Safari on iPhone', 'one-time link', IPHONE, '>Kick<']) expect(h).toContain(x);
  });
  it('a second click kicks, that one only', () => {
    const h = html([one({}), one({ id: 8 })], 8);
    expect([h.match(/Click to kick/g)?.length, h.match(/>Kick</g)?.length]).toEqual([1, 1]);
  });
  it('not oneself, nor who can’t be', () => {
    const h = html([one({ you: true, can_kick: false }), one({ id: 9, local: true, ip: '127.0.0.1', can_kick: false })]);
    expect(h).toContain(' · you');
    expect(h).not.toContain('<button');
  });
});

describe('a one-time link', () => {
  it('is offered; opened, it asks; no longer good, it says so', () => {
    expect(renderToStaticMarkup(<Invite />)).toContain('>One-time link<');
    expect(renderToStaticMarkup(<ByLink onIn={async () => {}} />)).toContain('Sign in on this device');
    for (const el of [<ByLink key="l" onIn={async () => {}} />, <SignIn key="s" ca={null} onIn={() => {}} />]) expect(renderToStaticMarkup(el)).toContain('stays signed in for 30 days');
    expect(renderToStaticMarkup(<SignIn ca={null} onIn={() => {}} />)).toMatch(/autoComplete="username".*autoComplete="current-password"/i);
    const said = (spent: boolean) => renderToStaticMarkup(<SignIn ca={null} spent={spent} onIn={() => {}} />).includes('has been used, or has run out');
    expect([said(true), said(false)]).toEqual([true, false]);
  });
  it('its QR code is dark on light, with its margin', () => {
    const h = renderToStaticMarkup(<QrCode text="https://192.168.1.5:8443/#qr=k7Rm2Qx9LpW4tZc8NbHdAA" />);
    expect(h).toContain('viewBox="0 0 41 41"');
    expect(h).toContain('fill="#fff"');
    expect(h).toContain('M4 4h7v1h-7z');
    expect(renderToStaticMarkup(<QrCode text={'x'.repeat(300)} />)).toBe('');
  });
});
