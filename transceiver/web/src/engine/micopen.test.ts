import { describe, expect, it, vi } from 'vitest';
import { micDeclined, resumed } from './mic';

/** A context a browser won't start until the page has been used, and the page's events. */
const rig = () => {
  const page = new EventTarget();
  let used = false;
  const waiting: (() => void)[] = [];
  const ctx = {
    state: 'suspended' as AudioContextState,
    resume: vi.fn(() => {
      if (used) {
        ctx.state = 'running';
        waiting.splice(0).forEach((f) => f());
        return Promise.resolve();
      }
      return new Promise<void>((r) => waiting.push(r));
    }),
  };
  return { page, ctx, use: (ev: string) => ((used = true), page.dispatchEvent(new Event(ev))) };
};

describe('the microphone opened with the page', () => {
  it.each(['pointerdown', 'keydown'])('waits for the page to be used, then runs (%s), and listens no more', async (ev) => {
    const { page, ctx, use } = rig();
    let done = false;
    const p = resumed(ctx, page as never).then(() => (done = true));
    await new Promise((r) => setTimeout(r, 5));
    expect(done).toBe(false);
    use(ev);
    await p;
    expect(ctx.state).toBe('running');
    const n = ctx.resume.mock.calls.length;
    page.dispatchEvent(new Event(ev));
    expect(ctx.resume.mock.calls.length).toBe(n);
  });

  it('one running already is left alone', async () => {
    const { page, ctx } = rig();
    ctx.state = 'running';
    await resumed(ctx, page as never);
    expect(ctx.resume).not.toHaveBeenCalled();
  });

  it('a microphone refused, or none, is no fault; one another program has is', () => {
    expect(micDeclined(new DOMException('no', 'NotAllowedError'))).toBe(true);
    expect(micDeclined(new DOMException('none', 'NotFoundError'))).toBe(true);
    expect(micDeclined(new DOMException('http', 'SecurityError'))).toBe(true);
    expect(micDeclined(new DOMException('busy', 'NotReadableError'))).toBe(false);
    expect(micDeclined(new Error('x'))).toBe(false);
    expect(micDeclined(undefined)).toBe(false);
  });
});
