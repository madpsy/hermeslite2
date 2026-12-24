'use strict';
// Whether a server is the one the operator trusted. hl2trx makes its own certificate, signed by an authority of its
// own (/ca.crt), which no system knows. The app keeps that authority's certificate once the operator has said it's the
// right one, and from then on takes a certificate it signed, for that server only; nothing is added to the system.
//
// The names in the certificate aren't compared with the address used: the authority signs for its own server alone, so
// its signature says which server it is whatever address reaches it (a VPN's, a new one from the router).

const { X509Certificate } = require('node:crypto');

const read = (pem) => {
  try {
    return new X509Certificate(pem);
  } catch {
    return null;
  }
};

/** Whether `leaf` was signed by `ca`, both PEM (or DER), and holds now. */
function signedBy(leaf, ca, now = Date.now()) {
  const l = read(leaf);
  const c = read(ca);
  if (!l || !c || !c.ca) return false;
  if (now < Date.parse(l.validFrom) || now > Date.parse(l.validTo)) return false;
  if (now < Date.parse(c.validFrom) || now > Date.parse(c.validTo)) return false;
  try {
    return l.checkIssued(c) && l.verify(c.publicKey);
  } catch {
    return false;
  }
}

/** An authority's fingerprint as systems show it ("8B:D2:…"), its name, and its id as the server announces it. */
function describe(ca) {
  const c = read(ca);
  if (!c) return null;
  return {
    fingerprint: c.fingerprint256,
    name: /(?:^|\n)CN=(.*)/.exec(c.subject)?.[1] ?? '',
    id: c.fingerprint256.replaceAll(':', '').slice(0, 32).toLowerCase(),
  };
}

/** Chromium's answers to "is this certificate all right?". */
const ACCEPT = 0;
const REJECT = -2;
const AS_CHROMIUM = -3;

/**
 * The answer for a session's certificate check. `host` is the server's, `ca` the authority trusted for it (null:
 * none, so its certificate has to be one the system trusts). Every other host is Chromium's to judge.
 */
function verdict(request, host, ca) {
  if (!ca || request.hostname.toLowerCase() !== host.toLowerCase()) return AS_CHROMIUM;
  if (signedBy(request.certificate.data, ca)) return ACCEPT;
  // (not ours, but one the system trusts: a proxy put in front of the server since)
  return request.errorCode === 0 ? AS_CHROMIUM : REJECT;
}

module.exports = { signedBy, describe, verdict, ACCEPT, REJECT, AS_CHROMIUM };
