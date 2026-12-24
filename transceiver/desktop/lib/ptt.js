'use strict';
// The push-to-talk key, for as long as it's switched on: what its state means, sent to the page that transmits.
//
// Everything here fails towards "not transmitting". While the key is held the page is told so again and again
// (BEAT_MS): it lets go by itself when it stops hearing (web/src/engine/desktop.ts), so a stuck or dead app can't
// leave the radio keyed. A key already down when this starts, or after the computer slept or was locked, does nothing
// until it has been let go. The page's own rules stand: what it wouldn't transmit from its space bar it won't from
// here, its time-out runs, and it transmits only while its window can be seen.

const POLL_MS = 10;
const BEAT_MS = 100;

class Ptt {
  /**
   * `reader`: keystate.open()'s. `send(what)`: 'down' (and again while held), 'toggle' (press once to transmit, again
   * to stop), or 'up' (let go, a toggle's transmission included). `failed(error)`: the key can't be read any more, and this has stopped.
   */
  constructor({ reader, toggle, send, failed, now = () => performance.now(), timers = { setInterval, clearInterval } }) {
    Object.assign(this, { reader, toggle, send, failed, now, timers });
    this.fresh = false; // (it has been seen up: a press now is a press)
    this.on = false;
    this.beat = 0;
    this.iv = timers.setInterval(() => this.look(), POLL_MS);
  }

  look() {
    if (!this.reader) return;
    let down;
    try {
      down = this.reader.down();
    } catch (e) {
      this.stop();
      this.failed(e);
      return;
    }
    if (!down) {
      this.fresh = true;
      if (this.on) this.up();
      return;
    }
    if (!this.fresh) return;
    const t = this.now();
    if (!this.on) {
      this.on = true;
      this.beat = t;
      this.send(this.toggle ? 'toggle' : 'down');
    } else if (!this.toggle && t - this.beat >= BEAT_MS) {
      this.beat = t;
      this.send('down');
    }
  }

  up() {
    this.on = false;
    if (!this.toggle) this.send('up');
  }

  /** Let go, and wait for a fresh press (the computer sleeps, the screen's locked, another server's window took over). */
  release() {
    this.fresh = false;
    this.on = false;
    this.send('up'); // (a toggle's transmission too)
  }

  stop() {
    if (!this.reader) return;
    this.release();
    this.timers.clearInterval(this.iv);
    try {
      this.reader.close();
    } catch {
      /* (gone) */
    }
    this.reader = null;
  }
}

module.exports = { Ptt, POLL_MS, BEAT_MS };
