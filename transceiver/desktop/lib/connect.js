'use strict';
// Getting to a server: where it is now, whether it's the one trusted, and signing in, each step that needs the
// operator handed back as a question for the start window to ask.
//
// connect() gives one of:
//   { step: 'open', server }                       ready: its window can open
//   { step: 'trust', server, ca, changed }         is this its certificate? (`changed`: another was trusted before)
//   { step: 'password', server, wrong, remember }  its password (`remember`: it can be kept safely here)
//   { step: 'failed', message }

const address = require('./address');
const { why } = require('./probe');

class Connector {
  /**
   * `store`; `first(origins)` (probe.js); `found()`: the servers heard on the network now; `login(server, password)`:
   * 200, 401 or 429 (signs that server's own session in); `vault`: { can, seal(text), open(sealed) }.
   */
  constructor({ store, first, found, login, vault, now = Date.now }) {
    Object.assign(this, { store, first, found, login, vault, now });
  }

  /** `what`: { key } (a saved one) or { typed } or { url, name, id } (one found). `answers`: { ca: a fingerprint the
   * operator said is right, password, remember }. */
  async connect(what, answers = {}) {
    let saved = what.key ? this.store.get(what.key) : null;
    if (what.key && !saved) return { step: 'failed', message: 'That server isn’t in the list any more.' };
    let origins;
    try {
      if (saved) {
        // (where it says it is now, before where it was)
        const now = saved.id ? this.found().find((f) => f.id === saved.id) : null;
        origins = [...new Set([...(now ? [now.url] : []), saved.url])];
        if (address.isLoopback(new URL(saved.url).hostname)) origins.reverse();
      } else origins = what.url ? [address.originOf(what.url)] : address.candidates(what.typed);
    } catch (e) {
      return { step: 'failed', message: e.message };
    }
    let at;
    try {
      at = await this.first(origins);
    } catch (e) {
      return { step: 'failed', message: `Can’t connect to ${saved?.name || what.name || what.typed || new URL(origins[0]).host}: ${why(e)}.` };
    }
    // (one found on the network says who it is: another now at an address we knew is a server of its own; an address
    // typed is the one it was, and a different certificate there is worth a warning)
    saved ??= this.store.match({ id: at.ca?.id ?? null, url: at.url }, !(what.id && at.ca));
    const host = new URL(at.url).hostname;
    const server = {
      ...(saved ?? { name: what.name || at.ca?.name || host, ca: null, password: null, windows: [], used: 0 }),
      url: at.url,
      id: at.ca?.id ?? saved?.id ?? null,
    };
    if (at.ca) {
      const known = saved?.ca ? require('./trust').describe(saved.ca)?.fingerprint : null;
      if (known !== at.ca.fingerprint) {
        if (answers.ca !== at.ca.fingerprint) return { step: 'trust', server: view(server), ca: { name: at.ca.name, fingerprint: at.ca.fingerprint }, changed: known ?? null };
        // (another server's certificate: what was kept for the one before isn't for it)
        if (known) server.password = null;
        server.ca = at.ca.pem;
      }
    } else if (saved?.ca && at.url.startsWith('http:')) {
      return { step: 'failed', message: `${server.name} was reached over https before, and now only answers over plain http. If that’s right, remove it from the list and add it again.` };
    }
    server.used = this.now();
    const kept = this.store.put(server);
    if (at.access !== 'none') return { step: 'open', server: kept };
    if (at.auth === 'closed') return { step: 'failed', message: `${kept.name} has no password set, so it takes nobody from outside its own network.` };
    return this.signIn(kept, answers);
  }

  async signIn(server, { password, remember } = {}) {
    const given = typeof password === 'string' && password !== '';
    let pw = given ? password : null;
    if (!given && server.password) pw = await this.vault.open(server.password);
    const ask = async (wrong) => ({ step: 'password', server: view(server), wrong, remember: await this.vault.can() });
    if (pw === null) return ask(null);
    let status;
    try {
      status = await this.login(server, pw);
    } catch (e) {
      return { step: 'failed', message: `Can’t sign in to ${server.name}: ${why(e)}.` };
    }
    if (status === 429) return ask('Too many wrong passwords: the server asks you to wait before trying again.');
    if (status === 401) {
      if (!given) this.store.put({ ...server, password: null });
      return ask(given ? 'That isn’t this server’s password.' : 'The password kept here isn’t the server’s any more.');
    }
    if (status < 200 || status > 299) return ask(`The server refused (${status}).`);
    if (given) server = this.store.put({ ...server, password: remember && (await this.vault.can()) ? await this.vault.seal(pw) : null });
    return { step: 'open', server };
  }
}

/** What a page of the app's own is told of a server: never the password, sealed or not. */
function view(s) {
  return { key: s.key ?? null, name: s.name, url: s.url, host: new URL(s.url).host, id: s.id, used: s.used, saved: !!s.key, password: !!s.password };
}

module.exports = { Connector, view };
