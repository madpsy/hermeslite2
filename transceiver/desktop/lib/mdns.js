'use strict';
// The hl2trx servers on this network, asked for by multicast DNS: each says it's here with a service of type
// _hl2trx._tcp (the server's mdns.rs). The question goes out from a port of our own on every network this computer is
// on, so the answers come straight back to it, and nothing has to be shared with the computer's own responder.

const dgram = require('node:dgram');
const os = require('node:os');

const GROUP = '224.0.0.251';
const PORT = 5353;
const SERVICE = '_hl2trx._tcp.local';
const A = 1;
const PTR = 12;
const TXT = 16;
const SRV = 33;

function encodeName(name) {
  const out = [];
  for (const l of name.split('.')) {
    const b = Buffer.from(l, 'utf8');
    out.push(Buffer.from([b.length]), b);
  }
  out.push(Buffer.from([0]));
  return Buffer.concat(out);
}

/** A question for `name`'s records of `type`. */
function query(name = SERVICE, type = PTR) {
  const head = Buffer.alloc(12);
  head.writeUInt16BE(1, 4);
  const tail = Buffer.alloc(4);
  tail.writeUInt16BE(type, 0);
  tail.writeUInt16BE(1, 2);
  return Buffer.concat([head, encodeName(name), tail]);
}

/** A name at `at`, its labels (one may have dots in it), and where it ends. */
function readName(b, at) {
  const labels = [];
  let end = -1;
  for (let jumps = 0; ; ) {
    if (at >= b.length) throw new Error('cut short');
    const n = b[at];
    if (n === 0) return { labels, end: end < 0 ? at + 1 : end };
    if ((n & 0xc0) === 0xc0) {
      if (at + 1 >= b.length || ++jumps > 20) throw new Error('a bad pointer');
      if (end < 0) end = at + 2;
      at = ((n & 0x3f) << 8) | b[at + 1];
      continue;
    }
    if (n & 0xc0 || at + 1 + n > b.length) throw new Error('a bad label');
    labels.push(b.toString('utf8', at + 1, at + 1 + n));
    at += 1 + n;
  }
}

/** The records in an answer: [{ name, type, ttl, … }]. Throws for what isn't one. */
function parse(b) {
  if (b.length < 12) throw new Error('cut short');
  let at = 12;
  for (let i = b.readUInt16BE(4); i > 0; i--) at = readName(b, at).end + 4;
  const out = [];
  for (let i = b.readUInt16BE(6) + b.readUInt16BE(8) + b.readUInt16BE(10); i > 0; i--) {
    const { labels, end } = readName(b, at);
    if (end + 10 > b.length) throw new Error('cut short');
    const type = b.readUInt16BE(end);
    const ttl = b.readUInt32BE(end + 4);
    const from = end + 10;
    at = from + b.readUInt16BE(end + 8);
    if (at > b.length) throw new Error('cut short');
    const r = { name: labels.join('.'), type, ttl };
    if (type === PTR) {
      const to = readName(b, from).labels;
      out.push({ ...r, target: to.join('.'), instance: to[0] ?? '' });
    } else if (type === SRV && at - from >= 7) out.push({ ...r, port: b.readUInt16BE(from + 4), host: readName(b, from + 6).labels.join('.') });
    else if (type === A && at - from === 4) out.push({ ...r, address: [...b.subarray(from, at)].join('.') });
    else if (type === TXT) {
      const txt = {};
      for (let p = from; p < at; p += 1 + b[p]) {
        const s = b.toString('utf8', p + 1, Math.min(at, p + 1 + b[p]));
        const eq = s.indexOf('=');
        if (eq > 0) txt[s.slice(0, eq).toLowerCase()] = s.slice(eq + 1);
      }
      out.push({ ...r, txt });
    }
  }
  return out;
}

/**
 * The servers in an answer that came from `from`: [{ key, name, url, id, version, gone }]. The address it came from is
 * the one to use (it's on our network, which not every address of the computer need be); `own` are this computer's: a
 * server here is had as localhost, where it takes us for its operator.
 */
function servers(records, from, own = []) {
  const out = [];
  const same = (a, b) => a.toLowerCase() === b.toLowerCase();
  for (const p of records) {
    if (p.type !== PTR || !same(p.name, SERVICE)) continue;
    const srv = records.find((r) => r.type === SRV && same(r.name, p.target));
    const txt = records.find((r) => r.type === TXT && same(r.name, p.target))?.txt ?? {};
    const id = /^[0-9a-f]{32}$/.test(txt.id ?? '') ? txt.id : null;
    const key = id ?? p.target.toLowerCase();
    if (p.ttl === 0) {
      out.push({ key, target: p.target.toLowerCase(), gone: true });
      continue;
    }
    if (!srv?.port) continue;
    const scheme = txt.scheme === 'http' ? 'http' : 'https';
    const url = new URL(`${scheme}://${own.includes(from) ? 'localhost' : from}:${srv.port}`).origin;
    out.push({ key, target: p.target.toLowerCase(), name: p.instance.slice(0, 80), url, id, version: String(txt.version ?? '').slice(0, 20), gone: false });
  }
  return out;
}

const ownAddresses = () =>
  Object.values(os.networkInterfaces())
    .flat()
    .filter((a) => a && a.family === 'IPv4' && !a.internal)
    .map((a) => a.address);

/** How often they're asked for, and how long one not heard from stays listed, ms. */
const ASK_MS = 5000;
const KEEP_MS = 21_000;

/** Looks for as long as it runs: `changed(list)` with everything found, each time that changes. Returns the stop. */
function browse(changed, { ports = [PORT], group = GROUP, addresses = ownAddresses, askMs = ASK_MS, keepMs = KEEP_MS } = {}) {
  const found = new Map();
  const socks = new Map();
  let said = '';
  let stopped = false;
  const say = () => {
    const list = [...found.values()].map(({ at: _, target: _t, ...s }) => s).sort((a, b) => a.name.localeCompare(b.name) || a.url.localeCompare(b.url));
    const now = JSON.stringify(list);
    if (now !== said) changed(list);
    said = now;
  };
  const heard = (msg, rinfo) => {
    let list;
    try {
      list = servers(parse(msg), rinfo.address, addresses());
    } catch {
      return; // (someone else's, or broken)
    }
    for (const { gone, ...s } of list) {
      if (gone) {
        for (const [k, v] of found) if (k === s.key || v.target === s.target) found.delete(k);
      } else {
        // (had from two networks: the first address heard stays, while it's still heard)
        const was = found.get(s.key);
        if (was && was.url !== s.url && Date.now() - was.at < askMs * 1.5) continue;
        found.set(s.key, { ...s, at: Date.now() });
      }
    }
    say();
  };
  const ask = () => {
    const now = addresses();
    for (const [a, s] of socks) {
      if (now.includes(a)) continue;
      socks.delete(a);
      s.close();
    }
    for (const a of now) {
      if (socks.has(a)) continue;
      const s = dgram.createSocket('udp4');
      socks.set(a, s);
      const drop = () => {
        if (socks.get(a) !== s) return;
        socks.delete(a);
        s.close();
      };
      s.on('error', drop);
      s.on('message', heard);
      s.bind(0, a, () => {
        try {
          s.setMulticastInterface(a);
          s.setMulticastTTL(255);
          for (const p of ports) s.send(query(), p, group, () => {});
        } catch {
          drop();
        }
      });
    }
    for (const s of socks.values()) {
      if (s.asked) for (const p of ports) s.send(query(), p, group, () => {});
      s.asked = true;
    }
    for (const [k, s] of found) if (Date.now() - s.at > keepMs) found.delete(k);
    say();
  };
  ask();
  const soon = setTimeout(ask, Math.min(1000, askMs));
  const iv = setInterval(ask, askMs);
  return () => {
    if (stopped) return;
    stopped = true;
    clearTimeout(soon);
    clearInterval(iv);
    for (const s of socks.values()) s.close();
    socks.clear();
  };
}

module.exports = { browse, parse, query, servers, encodeName, SERVICE };
