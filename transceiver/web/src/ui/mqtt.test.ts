import { describe, expect, it, vi } from 'vitest';
import { save, type Config } from './Mqtt';

const cfg: Config = { enabled: true, host: 'b', port: 1883, user: 'u', tls: false, ca_file: '', client_id: 'c', prefix: 'hl2trx', subs: [], buttons: [], pub_radio_state: false, pub_tx_state: false, pub_decodes: true, sub_cw_transmit: false, has_password: true };

describe('MQTT settings', () => {
  it('the password goes only when typed, and never comes back', async () => {
    const bodies: Record<string, unknown>[] = [];
    vi.stubGlobal('fetch', async (_u: string, i: RequestInit) => (bodies.push(JSON.parse(String(i.body))), new Response(JSON.stringify({ ...cfg, has_password: true }), { status: 200 })));
    await save(cfg);
    await save(cfg, 'pw');
    await save(cfg, '');
    expect(bodies.map((b) => b.new_password)).toEqual([undefined, 'pw', '']);
    expect(bodies.every((b) => !('has_password' in b) && !('password' in b))).toBe(true);
    vi.stubGlobal('fetch', async () => new Response(JSON.stringify({ error: 'the prefix a/+ can’t be a topic' }), { status: 400 }));
    await expect(save(cfg)).rejects.toThrow('the prefix a/+ can’t be a topic');
    vi.unstubAllGlobals();
  });
});
