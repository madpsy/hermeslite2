// What the original decoder printed of a WAV (js8-decode's own output, then that with --assemble, both on standard
// input), as golden.txt keeps it: a line per frame taken (its submode, SNR, time offset, frequency, quality,
// type bits, characters) and per message put together (from, to, command, its number, text, SNR, frequency).
import { readFileSync } from 'node:fs';

const f = (l, k) => new RegExp(`\\t${k}=(?:"([^"]*)"|(\\S+))`).exec(l)?.slice(1).find((x) => x !== undefined)?.trim() ?? '';
for (const l of readFileSync(0, 'utf8').split('\n')) {
  const n = (k, d) => Number(f(l, k)).toFixed(d);
  if (l.startsWith('EV\tDecoded') && l.endsWith('ACCEPT')) console.log(['frame', f(l, 'mode'), f(l, 'snr'), n('xdt', 3), n('frequency', 3), n('quality', 3), f(l, 'type'), f(l, 'data')].join('\t'));
  if (l.startsWith('DIRECTED\t')) console.log(['message', f(l, 'from'), f(l, 'to'), f(l, 'cmd'), f(l, 'extra'), f(l, 'text'), f(l, 'snr'), f(l, 'offset')].join('\t'));
}
