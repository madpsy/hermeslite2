// Which of PSK's two sets of messages is used: the contest's while the logbook logged into is a contest's, else the
// chat's; or the other one, once chosen, until another logbook is.

import { useSyncExternalStore } from 'react';
import * as LB from './logbook';
import * as M from './cwmem';

export type PskSet = 'chat' | 'contest';

/** The set chosen by hand, and the logbook it was chosen with. */
let picked: { book: number; set: PskSet } | null = null;
const subs = new Set<() => void>();

export function pskSet(b: LB.Book | null): PskSet {
  return picked && picked.book === (b?.id ?? 0) ? picked.set : LB.isContest(b) ? 'contest' : 'chat';
}
export function pickSet(b: LB.Book | null, set: PskSet): void {
  picked = { book: b?.id ?? 0, set };
  for (const f of subs) f();
}
export const bookOf = (s: PskSet): M.Book => (s === 'contest' ? M.PSK_CONTEST_BOOK : M.PSK_BOOK);

const sub = (f: () => void) => {
  subs.add(f);
  return () => void subs.delete(f);
};
/** The set in use, followed. */
export function usePskSet(): PskSet {
  const b = LB.useLog((s) => LB.activeBook(s));
  return useSyncExternalStore(
    sub,
    () => pskSet(b),
    () => pskSet(b),
  );
}
