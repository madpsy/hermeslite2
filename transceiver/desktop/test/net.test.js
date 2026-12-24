'use strict';
// Servers on the network, their certificates, and the way to one: against real sockets and certificates made here
// (openssl), and answers laid out byte by byte.
const test = require('node:test');
const assert = require('node:assert/strict');
const { execFileSync } = require('node:child_process');
const dgram = require('node:dgram');
const fs = require('node:fs');
const http = require('node:http');
const https = require('node:https');
const os = require('node:os');
const path = require('node:path');
const mdns = require('../lib/mdns');
const trust = require('../lib/trust');
const { probe, first, why } = require('../lib/probe');
const { Connector } = require('../lib/connect');
const { Store } = require('../lib/store');

const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'hl2trx-net-'));
test.after(() => fs.rmSync(dir, { recursive: true, force: true }));
const ssl = (...a) => execFileSync('openssl', a, { cwd: dir, stdio: ['ignore', 'pipe', 'pipe'] });

/** An authority and a certificate it signed, as the server makes them. */
function authority(name, days = 30) {
  fs.writeFileSync(path.join(dir, `${name}.cnf`), `[req]\ndistinguished_name=d\nx509_extensions=ca\nprompt=no\n[d]\nCN=hl2trx on ${name}\n[ca]\nbasicConstraints=critical,CA:TRUE,pathlen:0\nkeyUsage=critical,keyCertSign,cRLSign\n[leaf]\nsubjectAltName=DNS:localhost,IP:127.0.0.1\n`);
  ssl('ecparam', '-name', 'prime256v1', '-genkey', '-noout', '-out', `${name}.key`);
  ssl('req', '-x509', '-new', '-key', `${name}.key`, '-days', '30', '-config', `${name}.cnf`, '-out', `${name}.crt`);
  ssl('ecparam', '-name', 'prime256v1', '-genkey', '-noout', '-out', `${name}-leaf.key`);
  ssl('req', '-new', '-key', `${name}-leaf.key`, '-subj', '/CN=hl2trx', '-out', `${name}.csr`);
  ssl('x509', '-req', '-in', `${name}.csr`, '-CA', `${name}.crt`, '-CAkey', `${name}.key`, '-set_serial', '7', '-days', String(days), '-extfile', `${name}.cnf`, '-extensions', 'leaf', '-out', `${name}-leaf.crt`);
  const f = (n) => fs.readFileSync(path.join(dir, n), 'utf8');
  return { ca: f(`${name}.crt`), leaf: f(`${name}-leaf.crt`), key: f(`${name}-leaf.key`) };
}
const A = authority('one');
const B = authority('two');

test('a certificate is the trusted server’s only if its authority signed it', () => {
  assert.ok(trust.signedBy(A.leaf, A.ca));
  assert.ok(!trust.signedBy(A.leaf, B.ca) && !trust.signedBy(B.leaf, A.ca));
  assert.ok(!trust.signedBy(A.leaf, A.leaf), 'a leaf is no authority');
  assert.ok(!trust.signedBy(A.leaf, A.ca, Date.now() + 40 * 86400_000), 'run out');
  assert.ok(!trust.signedBy(A.leaf, A.ca, Date.now() - 86400_000), 'not yet');
  assert.ok(!trust.signedBy('x', A.ca) && !trust.signedBy(A.leaf, ''));
  const d = trust.describe(A.ca);
  assert.equal(d.name, 'hl2trx on one');
  assert.match(d.fingerprint, /^([0-9A-F]{2}:){31}[0-9A-F]{2}$/);
  assert.equal(d.id, d.fingerprint.replaceAll(':', '').slice(0, 32).toLowerCase());
});

test('Chromium’s question: ours for the server only, every other site as ever', () => {
  const q = (hostname, leaf, errorCode = -202) => ({ hostname, errorCode, certificate: { data: leaf } });
  assert.equal(trust.verdict(q('pi', A.leaf), 'pi', A.ca), trust.ACCEPT);
  assert.equal(trust.verdict(q('PI', A.leaf), 'pi', A.ca), trust.ACCEPT);
  assert.equal(trust.verdict(q('pi', B.leaf), 'pi', A.ca), trust.REJECT);
  assert.equal(trust.verdict(q('tile.example', A.leaf), 'pi', A.ca), trust.AS_CHROMIUM);
  assert.equal(trust.verdict(q('pi', A.leaf), 'pi', null), trust.AS_CHROMIUM);
  assert.equal(trust.verdict(q('pi', B.leaf, 0), 'pi', A.ca), trust.AS_CHROMIUM);
});

/** A server as hl2trx answers, over https (`who`) or http. */
async function server(t, who, info = {}, over = {}) {
  const f = (q, r) => {
    if (over[q.url]) return over[q.url](q, r);
    if (q.url === '/ca.crt' && who) return r.end(who.ca);
    if (q.url === '/api/info') return r.end(JSON.stringify({ server: 'hl2trx 0.18.0', auth: 'token', access: 'none', ...info }));
    r.end('<html>');
  };
  const s = who ? https.createServer({ key: who.key, cert: who.leaf }, f) : http.createServer(f);
  await new Promise((ok) => s.listen(0, '127.0.0.1', ok));
  t.after(() => (s.closeAllConnections(), s.close()));
  return `${who ? 'https' : 'http'}://127.0.0.1:${s.address().port}`;
}

test('what’s at an address', async (t) => {
  const at = await server(t, A);
  const p = await probe(at);
  assert.deepEqual([p.url, p.version, p.auth, p.access, p.tunnel, p.ca.name], [at, '0.18.0', 'token', 'none', false, 'hl2trx on one']);
  const plain = await server(t, null, { auth: 'listen', access: 'listen' });
  assert.equal((await probe(plain)).ca, null);
  // (its http page sends us to its https, and that's what is used)
  const sends = await server(t, null, {}, { '/': (_q, r) => r.writeHead(307, { location: `${at}/` }).end() });
  assert.equal((await probe(sends)).url, at);
  await assert.rejects(probe(await server(t, null, { server: 'nginx' })), { code: 'NOT_HL2TRX' });
  await assert.rejects(probe(await server(t, null, {}, { '/api/info': (_q, r) => r.end('<html>') })), { code: 'NOT_HL2TRX' });
  // (an authority that didn't sign what it shows, and none at all)
  await assert.rejects(probe(await server(t, { ...A, ca: B.ca })), { code: 'BAD_CERT' });
  await assert.rejects(probe(await server(t, A, {}, { '/ca.crt': (_q, r) => r.end('<html>') })), { code: 'BAD_CERT' });
  const round = async (u) => ({ status: 307, headers: { location: u.includes('//a/') ? 'https://b/' : 'https://a/' }, body: Buffer.alloc(0) });
  await assert.rejects(probe('https://a', round), /circles/);
  assert.match(why({ code: 'EHOSTUNREACH' }, 'darwin'), /Local Network/);
  assert.equal(why({ code: 'EHOSTUNREACH' }, 'linux'), 'there’s no answer from it');
  await assert.rejects(probe('http://127.0.0.1:1'), (e) => /no server is running/.test(why(e)));
});

test('the first that answers, in order; else the most telling reason', async () => {
  const one = (r) => async (o) => { if (r[o] instanceof Error) throw r[o]; return r[o]; };
  const no = (code) => Object.assign(new Error(code), { code });
  assert.equal(await first(['a', 'b'], one({ a: no('ECONNREFUSED'), b: 2 })), 2);
  assert.equal(await first(['a', 'b'], one({ a: 1, b: 2 })), 1);
  await assert.rejects(first(['a', 'b', 'c'], one({ a: no('ECONNREFUSED'), b: no('BAD_CERT'), c: no('NOT_HL2TRX') })), { code: 'BAD_CERT' });
});

// ---- the network

const name = (...labels) => Buffer.concat([...labels.map((l) => Buffer.concat([Buffer.from([Buffer.byteLength(l)]), Buffer.from(l)])), Buffer.from([0])]);
const rec = (n, type, data, ttl = 120) => {
  const h = Buffer.alloc(10);
  h.writeUInt16BE(type, 0);
  h.writeUInt16BE(1, 2);
  h.writeUInt32BE(ttl, 4);
  h.writeUInt16BE(data.length, 8);
  return Buffer.concat([n, h, data]);
};
const TYPE = ['_hl2trx', '_tcp', 'local'];
const txt = (o) => Buffer.concat(Object.entries(o).map(([k, v]) => Buffer.concat([Buffer.from([k.length + 1 + v.length]), Buffer.from(`${k}=${v}`)])));
function answer(inst, port, t, ttl = 120) {
  const full = name(inst, ...TYPE);
  const rs = [rec(name(...TYPE), 12, full, ttl), rec(full, 33, Buffer.concat([Buffer.from([0, 0, 0, 0, port >> 8, port & 255]), name('hl2trx-x', 'local')])), rec(full, 16, txt(t))];
  const h = Buffer.alloc(12);
  h.writeUInt16BE(0x8400, 2);
  h.writeUInt16BE(rs.length, 6);
  return Buffer.concat([h, ...rs]);
}
const ID = 'ab'.repeat(16);

test('an answer is read: where it came from is where it is', () => {
  const s = (b, from = '192.168.1.5', own = []) => mdns.servers(mdns.parse(b), from, own);
  const b = answer('hl2trx on pi.shack', 443, { scheme: 'https', version: '0.18.0', id: ID });
  assert.deepEqual(s(b), [{ key: ID, target: 'hl2trx on pi.shack._hl2trx._tcp.local', name: 'hl2trx on pi.shack', url: 'https://192.168.1.5', id: ID, version: '0.18.0', gone: false }]);
  assert.equal(s(b, '192.168.1.5', ['192.168.1.5'])[0].url, 'https://localhost');
  assert.deepEqual(s(answer('x', 8073, { scheme: 'http', id: 'bad' })).map((x) => [x.url, x.id]), [['http://192.168.1.5:8073', null]]);
  assert.equal(s(answer('x', 1, {}, 0))[0].gone, true);
  // (cut anywhere, or with a pointer to itself, it's refused and never loops)
  for (let i = 0; i < b.length; i++) assert.throws(() => mdns.parse(b.subarray(0, i)), Error, String(i));
  const loop = Buffer.concat([b.subarray(0, 12), Buffer.from([0xc0, 12, 0, 12, 0, 1, 0, 0, 0, 1, 0, 0])]);
  assert.throws(() => mdns.parse(loop), /pointer/);
});

test('several are found, one that moves is one still, and one gone goes', async (t) => {
  const s = dgram.createSocket('udp4');
  await new Promise((ok) => s.bind(0, '127.0.0.1', ok));
  t.after(() => s.close());
  let answers = [answer('b', 443, { id: ID }), answer('a', 8443, { id: 'cd'.repeat(16) }), Buffer.from('nonsense')];
  s.on('message', (q, r) => {
    assert.deepEqual(q, mdns.query());
    for (const a of answers) s.send(a, r.port, r.address);
  });
  const lists = [];
  const stop = mdns.browse((l) => lists.push(l.map((x) => `${x.name} ${x.url}`)), { ports: [s.address().port], group: '127.0.0.1', addresses: () => ['127.0.0.1'], askMs: 40, keepMs: 200 });
  t.after(stop);
  const until = async (f) => { for (let i = 0; i < 100 && !f(); i++) await new Promise((ok) => setTimeout(ok, 20)); assert.ok(f(), JSON.stringify(lists)); };
  await until(() => lists.at(-1)?.length === 2);
  assert.deepEqual(lists.at(-1), ['a https://localhost:8443', 'b https://localhost']);
  answers = [answer('b', 8444, { id: ID }), answer('a', 8443, { id: 'cd'.repeat(16) }, 0)];
  await until(() => JSON.stringify(lists.at(-1)) === '["b https://localhost:8444"]');
  answers = [];
  await until(() => lists.at(-1).length === 0);
  stop();
  stop();
});

// ---- the way to one

function way(t, over = {}) {
  const store = new Store(path.join(dir, `${t.name.replace(/\W/g, '')}.json`));
  const w = { store, here: {}, found: [], pw: 'right', tried: [], logins: [] };
  w.c = new Connector({
    store,
    first: async (origins) => {
      w.tried.push(origins);
      for (const o of origins) if (w.here[o]) return { url: o, version: '1', auth: 'token', access: 'none', ca: null, ...w.here[o] };
      throw Object.assign(new Error('x'), { code: 'ECONNREFUSED' });
    },
    found: () => w.found,
    login: async (s, p) => (w.logins.push(p), w.status ?? (p === w.pw ? 204 : 401)),
    vault: { can: () => true, seal: (x) => `sealed:${x}`, open: (x) => x.slice(7) },
    ...over,
  });
  return w;
}
const ca = (x) => ({ pem: x.ca, ...trust.describe(x.ca) });

test('the first time: is it yours, its password, then open; after that, straight in', async (t) => {
  const w = way(t);
  w.here['https://pi'] = { ca: ca(A) };
  let r = await w.c.connect({ typed: 'pi' });
  assert.deepEqual([r.step, r.changed, r.ca.name, w.store.servers.length], ['trust', null, 'hl2trx on one', 0]);
  const yes = { ca: r.ca.fingerprint };
  r = await w.c.connect({ typed: 'pi' }, yes);
  assert.deepEqual([r.step, r.wrong, r.remember, w.logins], ['password', null, true, []]);
  const { key } = r.server;
  r = await w.c.connect({ key }, { password: 'nope', remember: true });
  assert.deepEqual([r.step, r.wrong, w.store.get(key).password], ['password', 'That isn’t this server’s password.', null]);
  r = await w.c.connect({ key }, { password: 'right', remember: true });
  assert.deepEqual([r.step, w.store.get(key).password, w.store.servers.length], ['open', 'sealed:right', 1]);
  w.logins.length = 0;
  assert.equal((await w.c.connect({ key })).step, 'open');
  assert.deepEqual(w.logins, ['right']);
  // (no page of ours is told a password, sealed or not)
  assert.ok(!JSON.stringify(require('../lib/connect').view(w.store.get(key))).includes('right'));
  // (the server's was changed: asked for, and the old one forgotten)
  w.pw = 'other';
  r = await w.c.connect({ key });
  assert.deepEqual([r.step, w.store.get(key).password], ['password', null]);
  w.status = 429;
  assert.match((await w.c.connect({ key }, { password: 'x' })).wrong, /wait/);
});

test('its address changed: found by what it says it is, and its password still its own', async (t) => {
  const w = way(t);
  const s = w.store.put({ url: 'https://10.0.0.5', name: 'Shack', id: ca(A).id, ca: A.ca, password: 'sealed:right' });
  w.here['https://10.0.0.9'] = { ca: ca(A) };
  w.found = [{ id: ca(A).id, url: 'https://10.0.0.9' }];
  const r = await w.c.connect({ key: s.key });
  assert.deepEqual([r.step, r.server.url, w.tried[0]], ['open', 'https://10.0.0.9', ['https://10.0.0.9', 'https://10.0.0.5']]);
});

test('another certificate at a server’s address: a warning, and never its password', async (t) => {
  const w = way(t);
  const s = w.store.put({ url: 'https://pi', name: 'Shack', id: ca(A).id, ca: A.ca, password: 'sealed:right' });
  w.here['https://pi'] = { ca: ca(B) };
  for (const what of [{ key: s.key }, { typed: 'pi' }]) {
    const r = await w.c.connect(what);
    assert.deepEqual([r.step, r.changed, r.ca.name], ['trust', ca(A).fingerprint, 'hl2trx on two']);
    // (saying yes to the old one isn't yes to this)
    assert.equal((await w.c.connect(what, { ca: ca(A).fingerprint })).step, 'trust');
  }
  assert.deepEqual([w.logins, w.store.get(s.key).ca], [[], A.ca]);
  // (one found on the network that says it's another is one more server, not a change to this)
  const f = await w.c.connect({ url: 'https://pi', name: 'Two', id: ca(B).id });
  assert.deepEqual([f.step, f.changed], ['trust', null]);
  // (taken: the password kept goes)
  const r = await w.c.connect({ key: s.key }, { ca: ca(B).fingerprint });
  assert.deepEqual([r.step, w.logins, w.store.get(s.key).password, w.store.get(s.key).ca], ['password', [], null, B.ca]);
});

test('https before and plain http now is refused', async (t) => {
  const w = way(t);
  const s = w.store.put({ url: 'http://pi', name: 'Shack', id: ca(A).id, ca: A.ca, password: 'sealed:right' });
  w.here['http://pi'] = {};
  const r = await w.c.connect({ key: s.key });
  assert.deepEqual([r.step, w.logins], ['failed', []]);
});

test('no question where there’s none to ask, and what fails says why', async (t) => {
  const w = way(t);
  w.here['http://localhost:8073'] = { auth: 'local', access: 'full' };
  assert.equal((await w.c.connect({ typed: 'localhost' })).step, 'open');
  w.here['https://shut'] = { auth: 'closed' };
  assert.match((await w.c.connect({ typed: 'https://shut' })).message, /no password set/);
  assert.match((await w.c.connect({ typed: 'gone' })).message, /Can’t connect to gone: the computer answers, but no server/);
  assert.match((await w.c.connect({ typed: '' })).message, /Type the server/);
  assert.match((await w.c.connect({ key: 'x' })).message, /isn’t in the list/);
});
