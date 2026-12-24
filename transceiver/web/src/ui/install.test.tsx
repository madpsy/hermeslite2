// The login page's "How to install as an app": the device it's opened on, its steps, and the button only where the
// server's own certificate is in use.

import { describe, expect, it } from 'vitest';
import { renderToStaticMarkup } from 'react-dom/server';
import { DEVICES, INSTALL, TRUST, deviceOf, type Device } from '../engine/install';
import { InstallButton, InstallHelp } from './InstallHelp';

const CA = '8B:D2:F9:4B';
const html = (device: Device) => renderToStaticMarkup(<InstallHelp ca={CA} device={device} onClose={() => {}} />);

describe('the device', () => {
  it('is told from what the browser says', () => {
    expect(deviceOf('Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 Chrome/143.0.0.0 Mobile Safari/537.36', 5)).toBe('android');
    expect(deviceOf('Mozilla/5.0 (iPhone; CPU iPhone OS 18_2 like Mac OS X) AppleWebKit/605.1.15 Version/18.2 Mobile/15E148 Safari/604.1', 5)).toBe('ios');
    expect(deviceOf('Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/143.0.0.0 Safari/537.36', 10)).toBe('windows');
    expect(deviceOf('Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 Chrome/143.0.0.0 Safari/537.36')).toBe('linux');
    expect(deviceOf('')).toBe('linux');
  });

  it('an iPad says it’s a Mac, with a touch screen', () => {
    const mac = 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 Version/18.2 Safari/605.1.15';
    expect(deviceOf(mac, 0)).toBe('mac');
    expect(deviceOf(mac, 5)).toBe('ios');
  });
});

describe('the window', () => {
  it('has each device’s steps, the certificate first', () => {
    for (const { id } of DEVICES) {
      const h = html(id);
      for (const s of [...TRUST[id], ...INSTALL[id]]) expect(h).toContain(renderToStaticMarkup(<li>{s}</li>));
      expect(h.indexOf('1. Trust')).toBeLessThan(h.indexOf('2. Install'));
      expect(h).toContain('href="/ca.crt"');
      expect(h).toContain(CA);
      expect(h.match(/aria-pressed="true"/g)).toHaveLength(1);
    }
  });

  it('saves the file, except on an iPhone, which has to open it', () => {
    expect(html('android')).toContain('download="hl2trx-ca.crt"');
    expect(html('ios')).not.toContain('download=');
  });

  it('has no button where the certificate isn’t the server’s own (the internet link, a proxy, plain http)', () => {
    expect(renderToStaticMarkup(<InstallButton ca={null} />)).toBe('');
  });

  it('opens from its button', () => {
    expect(renderToStaticMarkup(<InstallButton ca={CA} />)).toBe('<button class="btn" type="button" aria-haspopup="dialog">How to install as an app</button>');
  });
});
