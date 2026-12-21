// "QSO logged": each new QSO this page logs (the entry's Log, a decoder's QSO, the CW or RTTY window's) as a
// notification: its toast and history entry say who, where, the band and mode, the reports, the frequency and the
// logbook; its sound a bell (the server's chime.wav?level=ding). Its delivery and sound are the operator's, under
// Notifications → Categories, as every other category's.

import * as cty from '../engine/cty';
import * as LB from '../engine/logbook';
import * as LF from '../engine/logfields';
import * as N from '../engine/notify';
import { post } from './notifyctl';

export const CAT = 'qso.logged';

export function registerCategory(): void {
  N.registerCategory({
    key: CAT,
    name: 'QSO logged',
    description: 'A new QSO logged from this page: the entry, a decoder’s QSO (FT8, JTTY...), the CW or RTTY window’s',
    delivery: 'toast',
    sound: true,
    chime: 'ding',
  });
}

/** A logged QSO's notification. */
export function noteOf(q: LB.QsoRow, book: LB.Book | null): N.NoteIn {
  const f = q.fields;
  const call = (f.CALL ?? '').trim();
  const mode = LF.modeOf(f);
  const country = (call && cty.lookup(call)?.name) || (f.COUNTRY ?? '').trim();
  const who = [f.NAME, f.QTH]
    .map((x) => (x ?? '').trim())
    .filter(Boolean)
    .join(', ');
  const mhz = Number(f.FREQ);
  const rst = [f.RST_SENT ? `sent ${f.RST_SENT}` : '', f.RST_RCVD ? `rcvd ${f.RST_RCVD}` : ''].filter(Boolean).join(', ');
  const exch = [f.STX_STRING ? `${f.STX_STRING} sent` : '', f.SRX_STRING ? `${f.SRX_STRING} rcvd` : ''].filter(Boolean).join(', ');
  const body = [country, who, (f.GRIDSQUARE ?? '').trim(), rst, exch, Number.isFinite(mhz) && mhz > 0 ? `${mhz.toFixed(3)} MHz` : '', book ? `in ${book.name}` : '']
    .filter(Boolean)
    .join(' · ');
  return {
    category: CAT,
    level: 'success',
    title: `Logged ${call} ${[f.BAND, mode].filter(Boolean).join(' ')}`.trim(),
    body,
    glyph: '📒',
    click: { label: 'Log', run: 'window.focus', args: { id: LB.WIN } },
  };
}

/** Start: each new QSO logged from now on posted. */
export function start(): () => void {
  registerCategory();
  LB.onLogged((q, b) => post(noteOf(q, b)));
  return () => LB.onLogged(null);
}
