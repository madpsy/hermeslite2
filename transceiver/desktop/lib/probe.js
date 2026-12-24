'use strict';
// Asking an address whether there's an hl2trx there: its /api/info, and how its certificate stands. Nothing private
// goes out here: the certificate isn't checked yet (that's what's being found out).

const http = require('node:http');
const https = require('node:https');
const trust = require('./trust');

const TIMEOUT_MS = 5000;
const MAX_BYTES = 256 * 1024;

/** One GET: { status, headers, body, cert (PEM), authorized }. */
function get(url, timeout = TIMEOUT_MS) {
  return new Promise((resolve, reject) => {
    const u = new URL(url);
    const tls = u.protocol === 'https:';
    const req = (tls ? https : http).get(u, { timeout, ...(tls ? { rejectUnauthorized: false, agent: false } : { agent: false }), headers: { accept: '*/*' } }, (res) => {
      const der = tls ? res.socket.getPeerCertificate()?.raw : null;
      const authorized = tls ? res.socket.authorized : false;
      const parts = [];
      let n = 0;
      res.on('data', (b) => {
        n += b.length;
        if (n > MAX_BYTES) req.destroy(new Error('it sent too much'));
        else parts.push(b);
      });
      res.on('end', () => resolve({ status: res.statusCode, headers: res.headers, body: Buffer.concat(parts), der, authorized }));
      res.on('error', reject);
    });
    req.on('timeout', () => req.destroy(Object.assign(new Error('no answer'), { code: 'ETIMEDOUT' })));
    req.on('error', reject);
  });
}

/** What went wrong, for the operator. */
function why(e, platform = process.platform) {
  switch (e?.code) {
    case 'ENOTFOUND':
    case 'EAI_AGAIN':
      return 'no computer has that name on this network';
    case 'ECONNREFUSED':
      return 'the computer answers, but no server is running there';
    case 'ETIMEDOUT':
    case 'EHOSTUNREACH':
    case 'EHOSTDOWN':
    case 'ENETUNREACH':
      // (macOS asks once, the first time, and until it's allowed nothing on the network answers)
      return `there’s no answer from it${platform === 'darwin' ? '. If macOS asked whether hl2trx client may find devices on your local network, it must be allowed (System Settings, Privacy & Security, Local Network)' : ''}`;
    case 'ECONNRESET':
    case 'EPIPE':
      return 'it hung up';
    default:
      return e?.message ?? String(e);
  }
}

/**
 * The hl2trx at `origin`: { url, version, auth, access, tunnel, ca }, its `url` the origin it's to be used at (an http
 * one may send us to its https). `ca`: null when the system trusts its certificate or it has none (plain http), else
 * its authority: { pem, fingerprint, name, id }. Throws when there's none there.
 */
async function probe(origin, fetch = get) {
  let at = origin;
  let r;
  for (let hop = 0; ; hop++) {
    r = await fetch(`${at}/`);
    const to = r.status >= 300 && r.status < 400 && r.headers.location ? new URL(r.headers.location, at) : null;
    if (!to) break;
    if (hop === 3 || !/^https?:$/.test(to.protocol)) throw new Error('it sends us round in circles');
    if (to.origin === at) break;
    at = to.origin;
  }
  r = await fetch(`${at}/api/info`);
  let info = null;
  try {
    info = JSON.parse(r.body.toString('utf8'));
  } catch {
    /* (not one of ours) */
  }
  if (r.status !== 200 || typeof info?.server !== 'string' || !info.server.startsWith('hl2trx ')) throw Object.assign(new Error('there’s a web server there, but it isn’t hl2trx'), { code: 'NOT_HL2TRX' });
  let ca = null;
  if (at.startsWith('https:') && !r.authorized) {
    const c = await fetch(`${at}/ca.crt`);
    const pem = c.body.toString('utf8');
    const d = c.status === 200 ? trust.describe(pem) : null;
    if (!d || !r.der || !trust.signedBy(r.der, pem)) throw Object.assign(new Error('its certificate isn’t one this computer trusts, nor hl2trx’s own'), { code: 'BAD_CERT' });
    ca = { pem, ...d };
  }
  return { url: at, version: info.server.slice(7), auth: info.auth, access: info.access, tunnel: info.tunnel === true, ca };
}

/** The first of `origins` with an hl2trx at it; throws the most telling reason when none has. */
async function first(origins, one = probe) {
  const rank = { BAD_CERT: 3, NOT_HL2TRX: 2 };
  let worst = null;
  // (all at once, and taken in order of preference: a port that swallows packets doesn't hold up the others)
  const tries = origins.map((o) => one(o).then((v) => ({ v }), (e) => ({ e })));
  for (const t of tries) {
    const { v, e } = await t;
    if (v) return v;
    if (!worst || (rank[e.code] ?? 1) > (rank[worst.code] ?? 1)) worst = e;
  }
  throw worst;
}

module.exports = { probe, first, get, why };
