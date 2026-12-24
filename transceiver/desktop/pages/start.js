'use strict';
// The start window: the servers saved, those on the network, an address typed; then what has to be asked before one
// opens (its certificate, its password).

const $ = (id) => document.getElementById(id);
const el = (tag, props = {}, ...kids) => {
  const e = Object.assign(document.createElement(tag), props);
  e.append(...kids);
  return e;
};

let state = { saved: [], found: [] };
let busy = false;
let sure = null;
let answered = 0;

const ago = (ms) => {
  if (!ms) return '';
  const d = (Date.now() - ms) / 86400_000;
  return d < 1 ? 'used today' : d < 2 ? 'used yesterday' : `last used ${new Date(ms).toLocaleDateString()}`;
};

function row(s, what) {
  const second = [s.host, s.version && `version ${s.version}`, s.open ? (s.open > 1 ? `open in ${s.open} windows` : 'open now') : ago(s.used)].filter(Boolean).join(' · ');
  const go = el('button', { className: 'server', type: 'button', disabled: busy }, el('span', { className: `dot${s.online || !s.saved ? ' on' : ''}`, title: s.online || !s.saved ? 'On the network now' : 'Not seen on this network' }), el('span', {}, el('b', { textContent: s.name }), el('span', { textContent: second })));
  go.addEventListener('click', () => connect(what));
  const li = el('li', {}, go);
  if (s.open) {
    const more = el('button', { className: 'more', type: 'button', disabled: busy, textContent: 'New window', title: 'Another window on this server: another session, with another radio (as for SO2R)' });
    more.addEventListener('click', () => connect({ ...what, another: true }));
    li.append(more);
  }
  if (s.saved && !s.open) {
    const again = sure === s.key;
    const x = el('button', { className: `remove${again ? ' sure' : ''}`, type: 'button', textContent: again ? 'Remove?' : '✕', title: `Remove ${s.name} from this list, with its password and the certificate trusted for it` });
    x.setAttribute('aria-label', x.title);
    x.addEventListener('click', async () => {
      if (sure !== s.key) {
        sure = s.key;
        setTimeout(() => sure === s.key && ((sure = null), draw()), 4000);
        return draw();
      }
      sure = null;
      state = await window.app.ask('start:remove', s.key);
      draw();
    });
    li.append(x);
  }
  return li;
}

function draw() {
  const held = document.activeElement?.closest?.('li') ? [...document.querySelectorAll('li button')].indexOf(document.activeElement) : -1;
  $('version').textContent = state.version ? `version ${state.version}` : '';
  $('slow').hidden = !state.slow || !!state.update;
  $('update').hidden = !state.update;
  if (state.update) $('update').textContent = `Version ${state.update.version} is out: download it`;
  $('saved-box').hidden = state.saved.length === 0;
  $('saved').replaceChildren(...state.saved.map((s) => row(s, { key: s.key })));
  $('found').replaceChildren(...state.found.map((s) => row(s, { url: s.url, name: s.name, id: s.id ?? undefined })));
  $('none').textContent = state.found.length ? '' : state.saved.some((s) => s.online) ? 'No others found.' : 'None found yet. A server is found when its pages can be opened from other computers and it’s version 0.18 or later.';
  $('none').hidden = !$('none').textContent;
  if (held >= 0) document.querySelectorAll('li button')[held]?.focus();
}

function fail(message) {
  $('error').textContent = message ?? '';
  $('error').hidden = !message;
}

function lists() {
  $('ask').hidden = true;
  $('ask').replaceChildren();
  $('lists').hidden = false;
}

async function connect(what, answers) {
  if (busy) return;
  busy = true;
  document.body.style.cursor = 'progress';
  fail(null);
  for (const b of document.querySelectorAll('button')) b.disabled = true;
  let r;
  try {
    r = await window.app.ask('start:connect', what, answers);
  } catch (e) {
    r = { step: 'failed', message: e.message };
  }
  busy = false;
  document.body.style.cursor = '';
  for (const b of document.querySelectorAll('button')) b.disabled = false;
  if (r.step === 'trust') return trust(r, what);
  if (r.step === 'password') return password(r, what);
  lists();
  draw();
  if (r.step === 'failed') fail(r.message);
}

const cancel = () => {
  const b = el('button', { type: 'button', textContent: 'Cancel' });
  b.addEventListener('click', () => (lists(), draw()));
  return b;
};

function show(...parts) {
  $('lists').hidden = true;
  $('ask').replaceChildren(...parts);
  $('ask').hidden = false;
}

function trust(r, what) {
  const yes = el('button', { type: 'button', className: r.changed ? '' : 'main', textContent: r.changed ? 'Trust the new certificate' : 'Trust it and connect' });
  yes.addEventListener('click', () => connect(what, { ca: r.ca.fingerprint }));
  const no = cancel();
  if (r.changed) {
    show(
      el('h1', { textContent: 'This server’s certificate has changed', className: 'warn' }),
      el('p', { textContent: `${r.server.host} isn’t showing the certificate you trusted for ${r.server.name}. If the server was installed again on a new computer or without its old data, that’s expected. If not, something else may be answering in its place: don’t go on, as it would get your password.` }),
      el('div', { className: 'box' }, el('span', { className: 'dim', textContent: `Now: “${r.ca.name}”` }), el('code', { textContent: r.ca.fingerprint }), el('span', { className: 'dim', textContent: 'Trusted before:' }), el('code', { textContent: r.changed })),
      el('div', { className: 'row' }, no, yes),
    );
    no.focus();
    return;
  }
  show(
    el('h1', { textContent: 'Is this your server?' }),
    el('p', { textContent: `${r.server.host} says it’s “${r.ca.name}”. hl2trx makes its own certificate, so this is asked once: from then on the app knows your server, and warns you if anything else answers in its place.` }),
    el('div', { className: 'box' }, el('span', { className: 'dim', textContent: 'Its certificate’s SHA-256 fingerprint:' }), el('code', { textContent: r.ca.fingerprint })),
    el('p', { className: 'dim', textContent: 'To be certain, compare it with the one the server writes in its log when it starts. On your own network at home, that’s rarely needed.' }),
    el('div', { className: 'row' }, yes, no),
  );
  yes.focus();
}

function password(r, what) {
  const pw = el('input', { type: 'password', autocomplete: 'off' });
  pw.setAttribute('aria-label', 'Password');
  const keep = el('input', { type: 'checkbox', checked: r.remember, disabled: !r.remember });
  const go = el('button', { type: 'submit', className: 'main', textContent: 'Sign in' });
  const f = el(
    'form',
    { className: 'plain' },
    el('h1', { textContent: `Sign in to ${r.server.name}` }),
    el('p', { className: 'dim', textContent: 'The password set on the server’s own computer (Radios, then Remote access).' }),
    pw,
    ...(r.wrong ? [el('p', { className: 'bad', textContent: r.wrong })] : []),
    el('label', { className: 'check' }, keep, el('span', { textContent: r.remember ? 'Remember it on this computer (encrypted by its keystore)' : 'It can’t be remembered: this computer has no keystore to encrypt it with' })),
    el('div', { className: 'row' }, go, cancel()),
  );
  f.addEventListener('submit', (e) => {
    e.preventDefault();
    if (pw.value) void connect(what.key || !r.server.key ? what : { key: r.server.key }, { password: pw.value, remember: keep.checked });
  });
  show(f);
  pw.focus();
}

$('typed').addEventListener('submit', (e) => {
  e.preventDefault();
  void connect({ typed: $('address').value });
});
$('slow').addEventListener('click', () => void window.app.ask('open:right'));
$('update').addEventListener('click', () => void window.app.ask('open:update'));
window.addEventListener('keydown', (e) => {
  if (e.key === 'Escape' && !$('ask').hidden && !busy) (lists(), draw());
});
const got = (s) => {
  state = s;
  if (busy) return;
  draw();
  // (a server whose window is open wants something: its password was changed, say)
  if (s.question && s.question.n !== answered) {
    answered = s.question.n;
    (s.question.r.step === 'trust' ? trust : password)(s.question.r, { key: s.question.key });
  }
};
window.app.on('start:state', got);
void window.app.ask('start:state').then((s) => {
  got(s);
  if ($('ask').hidden) document.querySelector('#saved .server')?.focus();
});
