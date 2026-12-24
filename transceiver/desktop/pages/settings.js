'use strict';
const $ = (id) => document.getElementById(id);
let now = null;

function draw(s) {
  now = s;
  const { ptt } = s;
  const can = !s.unavailable;
  $('on').checked = ptt.on && can;
  $('on').disabled = !can;
  $('ptt').classList.toggle('off', !ptt.on || !can);
  if ($('key').options.length === 0) $('key').append(new Option('Choose…', ''), ...s.keys.map((k) => new Option(k.name, k.id)));
  $('key').value = ptt.key;
  $('hold').checked = !ptt.toggle;
  $('toggle').checked = ptt.toggle;
  for (const id of ['key', 'hold', 'toggle']) $(id).disabled = !can || !ptt.on;
  $('awake').checked = s.awake;
  $('screen').checked = s.awake && s.screen;
  $('screen').disabled = !s.awake;
  $('updates').checked = s.updates;
  why(s.unavailable ?? s.error);
}
function why(text) {
  $('why').textContent = text ?? '';
  $('why').hidden = !text;
}
const set = async (s) => draw(await window.app.ask('settings:set', s));
const ptt = (p) => set({ ptt: { ...now.ptt, ...p } });

$('on').addEventListener('change', (e) => ptt({ on: e.target.checked }));
$('key').addEventListener('change', (e) => ptt({ key: e.target.value }));
$('hold').addEventListener('change', () => ptt({ toggle: false }));
$('toggle').addEventListener('change', () => ptt({ toggle: true }));
for (const id of ['awake', 'screen', 'updates']) $(id).addEventListener('change', (e) => set({ [id]: e.target.checked }));

setInterval(async () => {
  if (!now?.ptt.on || !now.ptt.key || now.unavailable) return void ($('light').textContent = '');
  const r = await window.app.ask('settings:key', now.ptt.key);
  $('light').textContent = r.down ? 'pressed' : 'not pressed';
  $('light').classList.toggle('down', r.down);
  if (r.error) why(r.error);
}, 80);
window.app.on('settings:error', why);
void window.app.ask('settings:get').then(draw);
