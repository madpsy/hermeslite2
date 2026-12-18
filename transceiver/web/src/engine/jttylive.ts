// JTTY's Tx box and its over, as WSJT-X 3.3.0-beta13's window runs them (widgets/mainwindow_jtty.cpp): the box, its
// committed (locked) start, what's pending on the air; F9's PTT (on: what can be committed goes, else the filler;
// off: the rest goes as the message's end, then receive, or at once if only filler is left); live typing's commits
// (complete words once less than a frame is queued, a half-typed word after 1.5 s without a key); the filler topped up
// when the queue runs low, 32 frames of it and PTT drops; Send message (or Enter) with PTT off, the box as an over of
// its own; Esc; the function keys (their %[ %] %L, %H / %Q needing their fields, the next QSO opened); Enter Sends
// Message's steps; the Chat set's MyCall: prefix; the QSO fields; Ctrl+↑/↓'s history; "Frames: sent/total".
//
// The encoder is the server's: each commit is a request appended to the over (DataTxUpdate), and what the server
// says of it (DataTxState: characters on the air, audio queued, text frames) moves the box's sent mark and decides
// the next commit. What WSJT-X does by its own queue's segments it does here by the server's figures.

import * as J from './jtty';

/** What the over is: none; asked for; on the air; ending (the rest goes, then receive). */
export type TxPhase = 'idle' | 'starting' | 'on' | 'ending';

/** The server's word on the over (DataTxState, as much as matters here). */
export interface OverState {
  /** Finished: done, cancelled, refused or failed. */
  finished: boolean;
  onAir: boolean;
  /** Why it finished early ('' if it didn't). */
  error: string;
  /** Characters on the air (of everything appended, filler too), and still to go. */
  sentChars: number;
  pending: number;
  /** Audio queued, 48 kHz samples. */
  queued: number;
  /** Text frames on the air, and taken (the filler's not counted). */
  framesSent: number;
  frames: number;
  /** Why the last request wasn't sent ('' it was). */
  rejected: string;
  /** Everything appended, in order (the filler too). */
  sent: string;
}

/** How the box reaches the server. */
export interface Transport {
  /** Starts an over with its first request: null when it went, else why not. */
  start(text: string, final: boolean): string | null;
  /** A request on the over on the air (end: the over ends once what's queued has gone). */
  append(text: string, final: boolean, end: boolean): void;
  /** Stops the over now. */
  cancel(): void;
  /** A new Tx frequency for what follows. */
  frequency(hz: number): void;
}

/** What the box's context is, read when it's needed. */
export interface Env {
  myCall: () => string;
  myGrid: () => string;
  profile: () => J.Profile;
  /** The Field Day or RTTY exchange, as the profile has it. */
  exchange: () => string;
  serial: () => number;
  setSerial: (n: number) => void;
  set: () => J.MacroSet;
  prefixOn: () => boolean;
  /** A message for the operator (WSJT-X's status bar). */
  say: (text: string) => void;
  /** %L: the QSO to log (its exchanges as WSJT-X logs them). */
  log: (q: { call: string; sent: string; rcvd: string; timeOn: number }) => void;
  now: () => number;
  setTimer: (fn: () => void, ms: number) => unknown;
  clearTimer: (t: unknown) => void;
}

export interface LiveState {
  box: string;
  /** The box up to here has gone to the server (locked). */
  committed: number;
  /** Up to here it's on the air (the rest of the committed part queued). */
  sentTo: number;
  armed: boolean;
  diddling: boolean;
  phase: TxPhase;
  /** "Frames: sent/total" ('' none). */
  frames: string;
  /** The over's text so far as sent (the filler out): its line in the QSO pane. */
  echo: string;
  echoAt: number;
  error: string;
  hisCall: string;
  nextCall: string;
  sentX: string;
  rcvdX: string;
  /** The DX's SNR (its word double-clicked), for %R. */
  hisSnr: number;
  step: J.EnterStep;
}

/** What's on the air of `sent`: its first `n` characters, but a filler block only part way on the air left out (its
 * "<<" isn't text: shown, or recalled into the box, it would be sent as such). */
export function onAirText(sent: string, n: number): string {
  const t = sent.slice(0, n);
  // (the run of "<" it ends with, and where that run ends in all that was sent: five or more is filler)
  let a = t.length;
  while (a > 0 && t[a - 1] === '<') a--;
  let b = n;
  while (b < sent.length && sent[b] === '<') b++;
  return b > n && b - a >= 5 ? t.slice(0, a) : t;
}

/** A request the server hasn't counted after this long is taken as lost (it answers within a tick, 100 ms). */
const IN_FLIGHT_MS = 2000;

interface Pending {
  start: number;
  end: number;
  /** Its characters' place in what's appended, all told. */
  at: number;
  /** The filler's run before it (given back if it's refused). */
  fillerBefore: number;
}

export class JttyLive {
  private st: LiveState = {
    box: '',
    committed: 0,
    sentTo: 0,
    armed: false,
    diddling: false,
    phase: 'idle',
    frames: '',
    echo: '',
    echoAt: 0,
    error: '',
    hisCall: '',
    nextCall: '',
    sentX: '',
    rcvdX: '',
    hisSnr: -10,
    step: 'idle',
  };
  private subs = new Set<() => void>();
  private pending: Pending[] = [];
  /** Characters appended, all told (as the server counts them), and the text appended. */
  private appended = 0;
  private fillerFrames = 0;
  private lastRequestAt = 0;
  /** Asked for while the over was ending (nothing more can join it): key again, or send the box, once it has. */
  private resume: 'ptt' | 'send' | null = null;
  /** A request was refused and its text is open again: it waits for the operator's edit, not sent again as it is
   * (the filler keeps the over going meanwhile). */
  private stalled = false;
  /** Waiting for the request in flight to be counted (one text request at a time, so a refusal is known to be
   * that one's): the pause flush, or PTT off's end. */
  private flushDue = false;
  private closeDue = false;
  private overPrefixed = false;
  private idle: unknown = null;
  private last: OverState | null = null;
  /** The uncommitted text's frames, from the server's dry run. */
  private estimate = 0;
  private estimates = 0;
  private qsoStart = 0;
  readonly history = new J.TxHistory();
  /** The last over's text as the box had it (what it took out of the box when the over ended). */
  overText = '';

  constructor(
    private readonly t: Transport,
    private readonly env: Env,
    /** The uncommitted text's frames (the server's dry run), when it has answered. */
    private readonly count: (text: string, done: (frames: number) => void) => void = () => {},
  ) {
    this.st.sentX = this.expand('%E');
  }

  get = (): LiveState => this.st;

  subscribe = (fn: () => void): (() => void) => {
    this.subs.add(fn);
    return () => this.subs.delete(fn);
  };

  private put(p: Partial<LiveState>): void {
    this.st = { ...this.st, ...p };
    for (const f of this.subs) f();
  }

  // ---- the macro context ----

  private context(serial?: number): J.MacroContext {
    const e = this.env;
    return J.macroContext(e.myCall(), this.st.hisCall, serial ?? e.serial(), e.myGrid(), this.st.hisSnr, e.profile(), e.exchange());
  }

  /** jtty_msg_expand. */
  expand(t: string, serial?: number): string {
    return J.expandMacro(t, this.context(serial));
  }

  private chat(): boolean {
    return this.env.set().enter === 'off';
  }

  /** withJttyOverPrefix: the Chat set's prefix on the over's first text. */
  private withPrefix(expanded: string, uncommitted: string): { text: string; added: boolean } {
    const due = J.overPrefixDue(this.env.prefixOn(), this.chat(), this.st.committed, this.pending.length === 0, this.overPrefixed, this.st.armed, J.textHasCall(this.expand(uncommitted), this.env.myCall()));
    if (!due) return { text: expanded, added: false };
    const p = J.withMyCallPrefix(expanded, this.env.myCall());
    return { text: p, added: p !== expanded };
  }

  // ---- the box ----

  private uncommitted(): string {
    return this.st.box.slice(this.st.committed);
  }

  /** The operator's edit of the box (typing, pasting): refused if it reaches into the committed part. */
  edit(box: string): boolean {
    const lock = this.st.box.slice(0, this.st.committed);
    if (!box.startsWith(lock)) return false;
    this.history.endRecall();
    this.put({ box });
    this.typed();
    return true;
  }

  /** Text at the end of the box, as typing does. */
  appendText(text: string): void {
    this.edit(this.st.box + text);
  }

  /** Backspace: only uncommitted text goes. */
  backspace(): void {
    if (this.st.box.length <= this.st.committed) return;
    this.edit(this.st.box.slice(0, -1));
  }

  /** autoAdvanceJttyLiveEntry: on each change while PTT is on, commit if the queue is low; the pause timer again. */
  private typed(): void {
    this.stalled = false;
    this.estimateFrames();
    if (!this.st.armed) return;
    if (!J.trimmed(this.uncommitted())) {
      this.stopIdle();
      return;
    }
    this.maybeCommit();
    // (a key: the pause starts again; idleFlushJttyLiveEntry when no key comes to finish the word)
    this.stopIdle();
    this.ensureIdle();
  }

  /** The pause flush armed (not restarted) whenever PTT is on with text not yet committed: text typed before F9,
   * or a half word left after a commit, goes after the pause even with no key to start the timer. (WSJT-X arms it
   * only on a keystroke, so a half word typed before F9 waited for a key, the filler going on meanwhile.) */
  private ensureIdle(): void {
    if (!this.st.armed || this.stalled || this.idle !== null || !J.trimmed(this.uncommitted())) return;
    this.idle = this.env.setTimer(() => {
      this.idle = null;
      if (!this.st.armed) return;
      if (this.inFlight()) this.flushDue = true;
      else this.commit(true, 0, false);
    }, J.IDLE_FLUSH_MS);
  }

  private stopIdle(): void {
    if (this.idle !== null) this.env.clearTimer(this.idle);
    this.idle = null;
  }

  // ---- commits ----

  private queued(): number {
    return this.last && !this.last.finished ? this.last.queued : 0;
  }

  /** Whether the server has yet to hear of what was appended (a request in flight). */
  private inFlight(): boolean {
    if (this.st.phase === 'starting') return true;
    const l = this.last;
    if (!l || l.sentChars + l.pending >= this.appended) return false;
    // (never for long: a request the server lost or didn't count holds nothing up past this)
    if (this.env.now() - this.lastRequestAt > IN_FLIGHT_MS) {
      this.appended = l.sentChars + l.pending;
      return false;
    }
    return true;
  }

  /** maybeCommitJttyLiveEntry: the next slice, once less than a frame is queued. */
  private maybeCommit(): void {
    if (!this.st.armed || this.stalled || !J.trimmed(this.uncommitted()) || this.inFlight()) return;
    if (!J.shouldCommit(this.queued())) return;
    this.commit(false, 0, false);
  }

  /** commitJttyLiveEntryPlan: the slice expanded (and prefixed, prepared) in the box and sent. */
  private commit(force: boolean, holdback: number, final: boolean): boolean {
    if (this.inFlight()) return false;
    const un = this.uncommitted();
    const plan = J.planCommit(un, force, holdback);
    if (!J.trimmed(plan.text)) return false;
    let x = this.expand(plan.text);
    const p = this.withPrefix(x, un);
    x = p.text;
    if (p.added) this.overPrefixed = true;
    x = prepare(x);
    const c = this.st.committed;
    const box = this.st.box.slice(0, c) + x + this.st.box.slice(c + plan.length);
    if (!this.request(x, final)) return false;
    this.pending.push({ start: c, end: c + x.length, at: this.appended - x.length, fillerBefore: this.fillerFrames });
    this.fillerFrames = 0;
    this.put({ box, committed: c + x.length });
    this.estimateFrames();
    return true;
  }

  /** A request: starting the over, or on it. False when the over couldn't start. */
  private request(text: string, final: boolean): boolean {
    // (the over is ending: nothing joins it; the text stays in the box for the next)
    if (this.st.phase === 'ending') return false;
    if (this.st.phase === 'idle') {
      const why = this.t.start(text, final);
      if (why) {
        this.env.say(why);
        this.put({ error: why, armed: false });
        return false;
      }
      this.appended = 0;
      this.last = null;
      this.put({ phase: 'starting', error: '', echo: '', echoAt: this.env.now() });
    } else this.t.append(text, final, false);
    this.appended += text.length;
    this.lastRequestAt = this.env.now();
    return true;
  }

  /** sendJttyFillerPadding. */
  private filler(): void {
    if (this.request(J.FILLER, false)) this.fillerFrames++;
  }

  /** maybeTopUpJttyFiller: the next filler before the queue runs dry; 32 frames of it and PTT drops. */
  private topUp(): void {
    if (!this.st.armed || this.st.phase !== 'on' || this.inFlight()) return;
    if (this.queued() > J.FILLER_LEAD_SAMPLES) return;
    // (text waiting, or a commit that will go: not filler)
    if (!this.stalled && J.trimmed(J.planCommit(this.uncommitted(), false, 0).text)) return;
    if (this.fillerFrames >= J.MAX_FILLER_FRAMES) {
      this.env.say('PTT dropped: JTTY was sending diddle with nothing to transmit. Press F9 to go back on the air.');
      this.setPtt(false);
      return;
    }
    this.filler();
  }

  /** Whether all that's left of the over is filler (the text on the air is all of it). */
  private onlyFiller(): boolean {
    const l = this.last;
    if (!l) return this.pending.length === 0;
    return this.pending.every((p) => l.sentChars >= p.at + (p.end - p.start));
  }

  // ---- PTT, sending, stopping ----

  /** setJttyPttEnabled: F9. On: what can be committed goes, else the filler. Off: the rest goes as the message's end,
   * then receive (at once if only filler is left). `finalOver`: this keying also ends the over (a macro's %]). */
  setPtt(on: boolean, finalOver = false): void {
    if (on === this.st.armed) return;
    if (this.st.phase === 'ending') {
      // (the over before is still going out: keyed again as soon as it has; off again: what's typed goes as an
      // over then, as PTT off sends the rest)
      this.resume = on ? (finalOver ? 'send' : 'ptt') : J.trimmed(this.uncommitted()) ? 'send' : null;
      this.put({ armed: on && !finalOver });
      if (!on) this.stopIdle();
      return;
    }
    if (on && this.closeDue) {
      // (PTT off and on again before the off had gone: still keyed, as if it hadn't been pressed)
      this.closeDue = false;
      this.put({ armed: true });
      this.ensureIdle();
      return;
    }
    if (on) {
      this.overPrefixed = false;
      this.fillerFrames = 0;
      this.put({ armed: true, diddling: false });
      if (!this.commit(false, 0, finalOver) && this.st.armed) this.filler();
      this.ensureIdle();
    } else {
      this.put({ armed: false });
      this.stopIdle();
      this.flushDue = false;
      // (only a commit waits for the request in flight; with nothing left to commit, the end goes now)
      if (this.inFlight() && J.trimmed(this.uncommitted())) this.closeDue = true;
      else this.close();
    }
  }

  /** PTT off's end: the rest goes as the message's end, then receive (at once if only filler is left). */
  private close(): void {
    const committed = !this.inFlight() && this.commit(true, 0, true);
    if (this.st.phase === 'idle') return;
    if (!committed && this.onlyFiller()) return this.abort(false);
    this.t.append('', false, true);
    this.put({ phase: 'ending' });
  }

  /** Send message (and Enter, outside a QSO sequence): with PTT off, the box as an over of its own; on, PTT off. */
  send(): void {
    if (this.st.armed) return this.setPtt(false);
    // (PTT off is going: it sends the rest)
    if (this.closeDue) return;
    this.stopIdle();
    if (this.st.phase === 'ending') {
      // (sent as an over of its own once this one has gone)
      if (J.trimmed(this.uncommitted())) this.resume = 'send';
      return;
    }
    if (this.commit(true, 0, true)) {
      this.t.append('', false, true);
      if (this.st.phase === 'starting' || this.st.phase === 'on') this.put({ phase: 'ending' });
    }
  }

  /** Esc (clearJttyLiveEntry): the over stopped now, the box cleared. `clear` false: only stopped. */
  abort(clear = true): void {
    this.stopIdle();
    this.resume = null;
    this.stalled = false;
    this.flushDue = this.closeDue = false;
    // (stopping: nothing more joins it; F9 or Send meanwhile go once it has stopped, as in an over's tail)
    if (this.st.phase !== 'idle') {
      this.t.cancel();
      this.put({ phase: 'ending' });
    }
    this.put({ armed: false, diddling: false });
    if (!clear) return;
    this.pending = [];
    this.overPrefixed = false;
    this.put({ box: '', committed: 0, sentTo: 0 });
    this.estimateFrames();
  }

  // ---- the server's word ----

  /** DataTxState for the over. */
  over(s: OverState): void {
    this.last = s;
    if (s.rejected) {
      this.env.say(s.rejected);
      this.put({ error: s.rejected });
      // A request refused is the one in flight (one at a time, the server saying so once, in its reply); with none in
      // flight (a Tx frequency refused) nothing of the box's is concerned.
      const flying = this.appended > s.sentChars + s.pending;
      // (not taken: what the server counts is all that's in hand, so the next commit isn't held up waiting for it)
      if (flying) this.appended = s.sentChars + s.pending;
      // The last span, not taken, open for editing again (as WSJT-X does): it isn't lost, nor counted as sent.
      const p = this.pending[this.pending.length - 1];
      if (flying && p && p.end === this.st.committed && p.at >= this.appended) {
        this.pending.pop();
        // (nor did it break the filler's run on the air)
        this.fillerFrames = p.fillerBefore;
        this.put({ committed: p.start });
        this.estimateFrames();
        this.stalled = true;
        this.stopIdle();
      }
    }
    // The sent mark: each pending span's characters by their place in what's appended.
    let sentTo = this.st.committed;
    for (const p of this.pending) {
      const done = Math.max(0, Math.min(p.end - p.start, s.sentChars - p.at));
      if (done < p.end - p.start) {
        sentTo = p.start + done;
        break;
      }
    }
    const echo = J.stripFiller(onAirText(s.sent, s.sentChars));
    // (what's playing is the filler: the text appended is all on the air, PTT still on)
    const diddling = this.st.armed && s.onAir && s.sentChars >= this.textEnd();
    if (s.finished) {
      this.finished(s, echo);
      return;
    }
    this.put({ sentTo, echo, diddling, phase: this.st.phase === 'ending' ? 'ending' : s.onAir ? 'on' : this.st.phase });
    this.label();
    if (!this.inFlight()) {
      if (this.closeDue) {
        this.closeDue = false;
        this.close();
        return;
      }
      if (this.flushDue) {
        this.flushDue = false;
        if (this.st.armed) this.commit(true, 0, false);
      }
    }
    if (this.st.armed) {
      this.maybeCommit();
      this.topUp();
      this.ensureIdle();
    }
  }

  /** Where the text appended ends (the filler after it not). */
  private textEnd(): number {
    const p = this.pending[this.pending.length - 1];
    return p ? p.at + (p.end - p.start) : 0;
  }

  /** PTT has dropped: the over to the history, its text out of the box (unsent type-ahead stays). */
  private finished(s: OverState, echo: string): void {
    this.stopIdle();
    if (echo) this.history.add(echo);
    // Out of the box: what went on the air (all of it, done; none, a start refused; a failure part way, as far as it
    // got). What didn't go stays, to be sent again.
    let cut = this.st.committed;
    for (const p of this.pending) {
      const done = Math.max(0, Math.min(p.end - p.start, s.sentChars - p.at));
      if (done < p.end - p.start) {
        cut = p.start + done;
        break;
      }
    }
    this.overText = this.st.box.slice(0, cut);
    this.pending = [];
    const err = s.error;
    if (err) this.env.say(err);
    this.put({ phase: 'idle', armed: false, diddling: false, box: this.st.box.slice(cut), committed: 0, sentTo: 0, echo, error: err });
    this.last = null;
    this.estimateFrames();
    // What was asked for while it was ending (not after a failure: the operator decides again)
    const r = this.resume;
    this.resume = null;
    this.stalled = false;
    this.flushDue = this.closeDue = false;
    if (err) return;
    if (r === 'ptt') this.setPtt(true);
    else if (r === 'send') this.send();
  }

  // ---- the frames label ----

  private estimateFrames(): void {
    const un = this.uncommitted();
    if (!J.trimmed(un)) {
      this.estimates++;
      this.estimate = 0;
      this.label();
      return;
    }
    let probe = this.expand(un);
    probe = this.withPrefix(probe, un).text;
    const seq = ++this.estimates;
    this.count(prepare(probe), (n) => {
      // (only the newest question's answer counts)
      if (seq !== this.estimates) return;
      this.estimate = n;
      this.label();
    });
  }

  private label(): void {
    const l = this.last;
    const sent = l ? l.framesSent : 0;
    const total = (l ? l.frames : 0) + this.estimate;
    const frames = total > 0 ? `Frames: ${sent}/${total}` : '';
    if (frames !== this.st.frames) this.put({ frames });
  }

  // ---- function keys, Enter, the QSO fields ----

  /** sendJttyFunctionKey: macro `key` (1–16) of the set in use. */
  macro(key: number): boolean {
    if (key < 1 || key > J.MACRO_KEYS) return false;
    const m = this.env.set().macros[key - 1];
    if (!m) return false;
    const c = J.parseMacroControl(m.text);
    if (!c.text && !c.pttOn && !c.pttOff) return false;
    if ((/%H/i.test(c.text) || c.logQso) && !J.trimmed(this.st.hisCall)) {
      this.env.say('Enter a DX Call before sending this macro.');
      return true;
    }
    const next = J.trimmed(this.st.nextCall).toUpperCase();
    if (c.text.includes('%Q') && !next) {
      this.env.say('Enter a Call next before sending this macro.');
      return true;
    }
    const startsNext = J.startsNextQso(c);
    if (!this.qsoStart && J.trimmed(this.st.hisCall)) this.qsoStart = this.env.now();
    // (expanded now, so what will go out is what's seen; the trailing space completes the last word, so the whole
    // macro commits in one piece)
    const text = this.expand(c.text.split('%Q').join(next), this.env.serial() + (startsNext ? 1 : 0));
    if (text) {
      const box = this.st.box;
      const sep = box && !J.isSpace(box[box.length - 1]!) ? ' ' : '';
      this.appendText(`${sep}${text} `);
    }
    if (c.pttOn || c.pttOff) {
      this.setPtt(true, c.pttOff);
      if (!this.st.armed && this.st.phase === 'idle') return true;
      if (c.pttOff) this.setPtt(false);
    }
    this.put({ step: J.stepAfterKey(this.env.set().enter, key, this.st.step) });
    if (c.logQso) this.logQso();
    if (startsNext) {
      this.setHisCall(next);
      this.put({ nextCall: '', ...(c.text.includes('%E') ? { step: 'exchangeSent' as const } : {}) });
    }
    return true;
  }

  /** jttyEnterSendsMessage: typed text always wins; else the QSO's next macro. */
  enter(): void {
    const role = this.env.set().enter;
    if (role === 'off' || J.trimmed(this.uncommitted())) return this.send();
    const have = !!J.trimmed(this.st.hisCall);
    const key = J.enterSendsKey(role, this.st.step, have);
    if (!key) {
      this.env.say(have ? 'QSO already logged. Enter a new DX Call.' : 'Enter a DX Call first.');
      return;
    }
    this.macro(key);
  }

  /** logJttyQso: logged with the exchanges just sent and received, then the serial up one. */
  private logQso(): void {
    const p = this.env.profile();
    this.env.log({ call: J.trimmed(this.st.hisCall).toUpperCase(), sent: J.loggedExchange(this.st.sentX, p), rcvd: J.loggedExchange(this.st.rcvdX, p), timeOn: this.qsoStart || this.env.now() });
    this.qsoStart = 0;
    this.env.setSerial(this.env.serial() + 1);
    this.refreshSent();
  }

  /** The DX call (a new one: a new QSO, Enter's steps from the start). */
  setHisCall(call: string, snr?: number): void {
    const c = call.toUpperCase();
    const fresh = c !== this.st.hisCall;
    this.put({ hisCall: c, ...(snr !== undefined ? { hisSnr: snr } : {}), ...(fresh ? { step: 'idle' as const, rcvdX: '' } : {}) });
    if (fresh) this.qsoStart = c ? this.env.now() : 0;
    this.estimateFrames();
  }

  setField(f: 'nextCall' | 'sentX' | 'rcvdX', v: string): void {
    this.put({ [f]: f === 'nextCall' ? v.toUpperCase() : v } as Partial<LiveState>);
  }

  /** appendJttyReceivedExchange: a word into the received exchange. */
  addReceived(word: string): void {
    if (!word) return;
    const t = J.simplified(this.st.rcvdX);
    this.put({ rcvdX: t ? `${t} ${word.toUpperCase()}` : word.toUpperCase() });
  }

  /** updateJttySentExchange: what %E sends, as the sent exchange. */
  refreshSent(): void {
    this.put({ sentX: this.expand('%E') });
  }

  /** Ctrl+↑ / Ctrl+↓: an earlier over in place of the unsent part. */
  recall(step: number): void {
    const t = this.history.recall(step, this.uncommitted());
    if (t === null) return;
    this.put({ box: this.st.box.slice(0, this.st.committed) + t });
    this.typed();
  }

  /** The Tx frequency changed: for what's sent from now on. */
  frequency(hz: number): void {
    if (this.st.phase !== 'idle') this.t.frequency(hz);
  }

  stop(): void {
    this.stopIdle();
    this.subs.clear();
  }
}

/** JTTY's characters (lib/jtty/jtty_source_codec.f90's alphabet; a–z too, folded by the encoder). */
const ALPHABET = '0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ +-./?!"#$%,&*()_\'=[]{}<>|:;';

/** prepareTransmitText (lib/jtty/JttyTransmit.cpp), UTF-16 unit for unit: NUL and ~ a space, CR and LF a line's end,
 * anything outside the alphabet '#'. */
export function prepare(t: string): string {
  let out = '';
  for (let i = 0; i < t.length; i++) {
    const c = t[i]!;
    const u = t.charCodeAt(i);
    if (u === 0 || c === '~') out += ' ';
    else if (c === '\n' || c === '\r') out += '\n';
    else if ((u < 0x80 && ALPHABET.includes(c)) || (c >= 'a' && c <= 'z')) out += c;
    else out += '#';
  }
  return out;
}
