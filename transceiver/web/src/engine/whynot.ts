// Why a QSO isn't confirmed, service by service, and what to do about it: only from what's known here (whether it was
// sent, whether the other station uses LoTW and when it last sent there, the confirmations that came for it and fitted
// no QSO). What isn't known is said to be so.

import type { Unmatched } from './logbatch';
import * as LF from './logfields';
import type { By } from './awards';
import * as U from './uploads';

export interface Facts {
  fields: LF.Fields;
  up?: Record<string, U.Up>;
  /** The other station's last LoTW upload (ms), null: not in LoTW's list of users, undefined: not known here. */
  lotwLast: number | null | undefined;
  /** Confirmations that came and fitted no QSO (all of them: those for this one are found). */
  unmatched: readonly Unmatched[];
  /** Whether this logbook sends to a service; undefined: not known yet. */
  sends?: Partial<Record<U.Svc, boolean>>;
}

export interface Reason {
  service: 'lotw' | 'card' | 'eqsl' | 'clublog' | 'qrz';
  name: string;
  why: string;
  todo: string;
  /** Put right in the Uploads window. */
  uploads?: boolean;
  /** A card to be marked so, once it is (B.CARD). */
  card?: 'sent' | 'received';
  /** How likely doing it gets it confirmed, among the others (most first). */
  rank: number;
}

const day = (ms: number) => new Date(ms).toISOString().slice(0, 10);
const hm = (ms: number) => new Date(ms).toISOString().slice(11, 16);
const at = (f: LF.Fields) => LF.fromAdif(f.QSO_DATE ?? '', f.TIME_ON ?? '');

/** The confirmations of a service that came for this QSO's call within a day of it, nearest first. */
function strays(x: Facts, service: string): Unmatched[] {
  const call = (x.fields.CALL ?? '').trim().toUpperCase();
  const t = at(x.fields);
  return x.unmatched
    .filter((u) => u.service === service && u.call.toUpperCase() === call && Math.abs(u.time_s * 1000 - t) <= 86_400_000)
    .sort((a, b) => Math.abs(a.time_s * 1000 - t) - Math.abs(b.time_s * 1000 - t));
}

/** How theirs differs from what's logged here ('' no more: it was put right since). */
function differs(x: Facts, u: Unmatched): string {
  const t = at(x.fields);
  const off: string[] = [];
  if (u.band.toLowerCase() !== (x.fields.BAND ?? '').toLowerCase()) off.push(`${u.band}, not ${x.fields.BAND}`);
  const mode = LF.modeOf(x.fields);
  const same = [mode, x.fields.MODE ?? '', LF.modeGroup(mode) === 'DG' ? 'DATA' : ''].some((m) => m.toUpperCase() === u.mode.toUpperCase());
  if (u.mode && !same) off.push(`${u.mode}, not ${mode}`);
  const min = Math.round(Math.abs(u.time_s * 1000 - t) / 60_000);
  // (15 minutes apart is still one QSO, as the server matches them)
  if (min > 15) off.push(`${day(u.time_s * 1000) === day(t) ? '' : `${day(u.time_s * 1000)} `}${hm(u.time_s * 1000)}, not ${hm(t)}`);
  const mine = (x.fields.STATION_CALLSIGN ?? '').toUpperCase();
  if (u.station && mine && u.station.toUpperCase() !== mine) off.push(`with ${u.station}, not ${mine}`);
  return off.join('; ');
}

const isSent = (x: Facts, service: U.Svc, field: string) => {
  const s = x.up?.[service]?.state;
  return s === 'sent' || s === 'changed' || (!s && /^[YM]$/i.test((x.fields[field] ?? '').trim()));
};

/** Not gone to a service yet: why, and what to do (null: it has gone). */
function notSent(x: Facts, service: U.Svc, field: string): { why: string; todo: string; uploads: boolean } | null {
  const u = x.up?.[service];
  const name = U.NAME[service]!;
  if (isSent(x, service, field)) return null;
  if (u?.state === 'pending') return { why: `Waiting to go to ${name}`, todo: 'Nothing: it goes by itself', uploads: false };
  if (u?.state === 'stopped') return { why: `Waiting, but uploads to ${name} are stopped: ${U.heldText(service, u.error ?? '')}`, todo: 'Put it right in Uploads…', uploads: true };
  if (u?.state === 'failed') return { why: `Not sent to ${name}: ${u.error ?? 'it failed'}`, todo: 'Try again in Uploads…', uploads: true };
  return x.sends?.[service] === false
    ? { why: `Not sent: this logbook doesn’t send to ${name}`, todo: `Set ${name} up in Uploads…`, uploads: true }
    : { why: `Not sent to ${name}`, todo: 'Uploads… → send those not sent yet', uploads: true };
}

/** Each service it isn't confirmed by, the likeliest to put right first. */
export function whyNot(x: Facts): Reason[] {
  const f = x.fields;
  const call = (f.CALL ?? '').trim().toUpperCase();
  const t = at(f);
  const yes = (k: string) => U.confirmed(f[k]);
  const out: Reason[] = [];

  if (!yes('LOTW_QSL_RCVD')) {
    const not = notSent(x, 'lotw', 'LOTW_QSL_SENT');
    const last = x.lotwLast;
    const stray = strays(x, 'lotw')[0];
    const put = (rank: number, why: string, todo: string, uploads = false) => out.push({ service: 'lotw', name: 'LoTW', why, todo, uploads, rank });
    const uses = typeof last === 'number' ? `${call} uses LoTW (last sent there ${day(last)})` : last === null ? `${call} isn’t in LoTW’s list of users` : '';
    const off = stray ? differs(x, stray) : '';
    if (stray && !off) put(100, 'It’s confirmed at LoTW, and fits now that this QSO was changed', `Download the confirmations since ${day(stray.time_s * 1000)} again in Uploads…`, true);
    else if (stray) put(100, `${call} has it at LoTW otherwise: ${off}`, 'Check this QSO against theirs: change it here, or ask them to');
    else if (not) put(last === null ? 5 : typeof last === 'number' ? (last >= t ? 90 : 80) : 40, uses ? `${not.why}. ${uses}` : not.why, last === null ? 'A QSL card is likelier' : not.todo, last === null ? false : not.uploads);
    else if (last === null) put(4, `Sent, but ${uses}`, 'A QSL card is likelier');
    else if (last === undefined) put(35, 'Sent; they haven’t confirmed it there', 'Wait, or ask them');
    else if (last < t) put(50, `Sent; ${call} last sent to LoTW on ${day(last)}, before this QSO`, 'Wait for their next upload');
    else put(30, `Sent; ${call} has sent to LoTW since (${day(last)}), but not this QSO, or with another band, mode or time (over 30 minutes out)`, 'Ask them to look for it, giving your band, mode and time');
  }

  if (!yes('QSL_RCVD')) {
    const sent = (f.QSL_SENT ?? '').trim().toUpperCase();
    const via = (f.QSL_VIA ?? '').trim();
    const on = U.adifDate(f.QSLSDATE);
    const put = (rank: number, why: string, todo: string, card?: 'sent' | 'received') => out.push({ service: 'card', name: 'QSL card', why, todo, rank, ...(card && { card }) });
    if ((f.QSL_RCVD ?? '').trim().toUpperCase() === 'I') put(0, 'Marked as not wanted', 'Nothing');
    else if (sent === 'Y') put(25, `Your card went${on ? ` ${on}` : ''}; none has come back`, 'Wait, or send another direct', 'received');
    else if (sent === 'R' || sent === 'Q') put(45, 'A card is to be sent', 'Send it, then mark it sent', 'sent');
    else put(20, 'No card sent', `Send one${via ? ` via ${via}` : ''}, then mark it sent`, 'sent');
  }

  if (!yes('EQSL_QSL_RCVD')) {
    const not = notSent(x, 'eqsl', 'EQSL_QSL_SENT');
    const stray = strays(x, 'eqsl')[0];
    const put = (rank: number, why: string, todo: string, uploads = false) => out.push({ service: 'eqsl', name: 'eQSL', why, todo, uploads, rank });
    const off = stray ? differs(x, stray) : '';
    if (stray && !off) put(60, 'An eQSL came for it, and fits now that this QSO was changed', `Download the eQSLs since ${day(stray.time_s * 1000)} again in Uploads…`, true);
    else if (stray) put(60, `${call} sent an eQSL that doesn’t fit: ${off}`, 'Check this QSO against theirs: change it here, or ask them to');
    else if (not) put(10, not.why, not.todo, not.uploads);
    else put(8, 'Sent; no eQSL has come. Whether they use eQSL isn’t known here', 'Wait, or ask them');
  }

  for (const [s, rcvd, sent] of [
    ['clublog', 'APP_HL2TRX_CLUBLOG_MATCH', 'CLUBLOG_QSO_UPLOAD_STATUS'],
    ['qrz', 'QRZCOM_QSO_DOWNLOAD_STATUS', 'QRZCOM_QSO_UPLOAD_STATUS'],
  ] as const) {
    if (yes(rcvd)) continue;
    const not = notSent(x, s, sent);
    // (one this logbook doesn't use isn't a reason)
    if (not && !x.up?.[s] && x.sends?.[s] !== true) continue;
    out.push({ service: s, name: U.NAME[s]!, why: not?.why ?? 'Sent; no match has come: they may not have it there, or not with the same band, mode and time', todo: not?.todo ?? 'Wait, or ask them', uploads: not?.uploads, rank: not ? 6 : 3 });
  }
  return out.sort((a, b) => b.rank - a.rank);
}

/** The likeliest way to have it confirmed as an award takes it. */
export function bestWay(x: Facts, by: readonly By[]): Reason | null {
  return whyNot(x).find((r) => (by as readonly string[]).includes(r.service) && r.rank > 0) ?? null;
}

/** How likely a QSO's call is to confirm, before all of that is asked: a LoTW user that has sent since, any user. */
export const likely = (t: number, lotwLast: number | null | undefined): number => (typeof lotwLast === 'number' ? (lotwLast >= t ? 3 : 2) : lotwLast === undefined ? 1 : 0);
