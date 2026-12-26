// PSK's messages: the contest's with a contest's logbook, else the chat's; or as chosen, until another logbook.
import { expect, it } from 'vitest';
import type * as LB from './logbook';
import * as M from './cwmem';
import { bookOf, pickSet, pskSet } from './pskset';

const book = (id: number, contest = '') => ({ id, contest, settings: {} }) as unknown as LB.Book;

it('follows the logbook, or the choice made with it', () => {
  const everyday = book(1);
  const afs = book(2, 'RSGB-AFS-DATA');
  expect([pskSet(null), pskSet(everyday), pskSet(afs)]).toEqual(['chat', 'chat', 'contest']);
  pickSet(afs, 'chat');
  expect([pskSet(afs), pskSet(everyday)]).toEqual(['chat', 'chat']);
  pickSet(everyday, 'contest');
  expect([pskSet(everyday), pskSet(afs)]).toEqual(['contest', 'contest']);
  pickSet(null, 'chat');
  expect([bookOf('chat'), bookOf('contest')]).toEqual([M.PSK_BOOK, M.PSK_CONTEST_BOOK]);
});
