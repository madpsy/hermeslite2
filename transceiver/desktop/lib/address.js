'use strict';
// An address as the operator types it, and the URLs to try for it, the likeliest first.

/** This computer, by any of its loopback names. */
function isLoopback(host) {
  const h = String(host).replace(/^\[|\]$/g, '').toLowerCase();
  return h === 'localhost' || h.endsWith('.localhost') || h === '::1' || /^127\.\d+\.\d+\.\d+$/.test(h);
}

/** The origin of a URL ("https://hl2trx.local"), or null. */
function originOf(url) {
  try {
    const u = new URL(url);
    return u.protocol === 'https:' || u.protocol === 'http:' ? u.origin : null;
  } catch {
    return null;
  }
}

/**
 * What to try for `typed`: "hl2trx.local", "192.168.1.5:8443", "https://name.example", "localhost". Throws, in words,
 * for what isn't an address. A path or a query (a link copied from a browser) is left out.
 */
function candidates(typed) {
  const t = String(typed ?? '').trim();
  if (!t) throw new Error('Type the server’s address, such as hl2trx.local or 192.168.1.20.');
  const given = /^(https?):\/\//i.exec(t);
  if (!given && /^[a-z][a-z0-9+.-]*:\/\//i.test(t)) throw new Error('The address starts with https:// or http://, or with neither.');
  let u;
  try {
    // (a bare IPv6 address wants its brackets)
    const bare = !given && (t.match(/:/g) ?? []).length > 1 && !t.startsWith('[') ? `[${t}]` : t;
    u = new URL(given ? t : `https://${bare}`);
  } catch {
    throw new Error(`“${t}” isn’t an address.`);
  }
  if (!u.hostname || u.username || u.password) throw new Error(`“${t}” isn’t an address.`);
  if (given) return [u.origin];
  const host = u.hostname;
  // (the port as typed: URL takes :443 off an https address)
  const port = /:(\d+)(?:[/?#]|$)/.exec(t.startsWith('[') ? t.slice(t.indexOf(']')) : (t.match(/:/g) ?? []).length > 1 ? '' : t)?.[1];
  if (port) return isLoopback(host) ? [`http://${host}:${port}`, `https://${host}:${port}`].map(originOf) : [`https://${host}:${port}`, `http://${host}:${port}`].map(originOf);
  // (as the server is started by hand here, as the Linux service has it, and as the README's example has it)
  if (isLoopback(host)) return [`http://${host}:8073`, `https://${host}`, `https://${host}:8443`, `http://${host}`];
  return [`https://${host}`, `https://${host}:8443`, `http://${host}`, `http://${host}:8073`];
}

module.exports = { candidates, isLoopback, originOf };
