/** The remote-access password: the rule it must meet (the server's own, word for word: `access::password_problem` in
 *  server/crates/server/src/access.rs), a generator whose passwords always meet it, and copying one out. */

/** The shortest password taken. */
export const MIN_PASSWORD = 12;
/** The longest. */
export const MAX_PASSWORD = 128;

/** The rule, as said to the operator. */
export const RULE = `${MIN_PASSWORD} or more characters, with three of: lower case, upper case, digits, symbols`;

/** What's wrong with a password (as it will be sent: trimmed), or null: at least 12 characters, at most 128, with
 *  three of the four kinds: lower case, upper case, digits, anything else (a symbol, a space, a letter outside A to
 *  Z). Counted in characters, as the server does. */
export function passwordProblem(pw: string): string | null {
  const n = [...pw].length;
  if (n < MIN_PASSWORD) return `at least ${MIN_PASSWORD} characters (${n} now)`;
  if (n > MAX_PASSWORD) return `at most ${MAX_PASSWORD} characters`;
  const have = [/[a-z]/, /[A-Z]/, /[0-9]/, /[^a-zA-Z0-9]/].filter((k) => k.test(pw)).length;
  if (have < 3) return `three of: lower case, upper case, digits, symbols (${have} of them now)`;
  return null;
}

/** Letters and digits that can't be taken for one another (no 0/O, 1/l/I): 56 of them. */
export const ALPHABET = 'abcdefghijkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789';
/** Four groups of five, joined by '-': easy to read out and type, about 116 bits. */
const GROUPS = 4;
const GROUP = 5;

/** What fills bytes with random ones: the browser's cryptographic generator (tests give their own). */
type Fill = (b: Uint8Array<ArrayBuffer>) => unknown;

/** A random value below `n` (bytes that would bias it are dropped). */
function below(n: number, rand: Fill): number {
  const limit = 256 - (256 % n);
  const b = new Uint8Array(1);
  for (;;) {
    rand(b);
    const x = b[0] ?? 255;
    if (x < limit) return x % n;
  }
}

/** A new password, like `k7Rm2-Qx9Lp-W4tZc-8NbHd`: always with lower case, upper case and digits (and the dashes),
 *  so it meets the rule; drawn again in the rare case it hasn't all three. `rand` fills bytes (tests give their own). */
export function generatePassword(rand: Fill = (b) => crypto.getRandomValues(b)): string {
  for (;;) {
    const groups: string[] = [];
    for (let g = 0; g < GROUPS; g++) {
      let s = '';
      for (let i = 0; i < GROUP; i++) s += ALPHABET[below(ALPHABET.length, rand)];
      groups.push(s);
    }
    const pw = groups.join('-');
    if (/[a-z]/.test(pw) && /[A-Z]/.test(pw) && /[0-9]/.test(pw) && passwordProblem(pw) === null) return pw;
  }
}

/** Copy text to the clipboard: the browser's clipboard where the page may use it (https, or this computer), else the
 *  old way, a hidden text area selected and copied. Resolves true when it went. */
export async function copyText(text: string): Promise<boolean> {
  const nav = navigator as Navigator & { clipboard?: Clipboard };
  if (nav.clipboard && window.isSecureContext) {
    try {
      await nav.clipboard.writeText(text);
      return true;
    } catch {
      // (refused: try the old way)
    }
  }
  const t = document.createElement('textarea');
  t.value = text;
  t.setAttribute('readonly', '');
  t.style.position = 'fixed';
  t.style.opacity = '0';
  document.body.appendChild(t);
  t.select();
  let ok = false;
  try {
    ok = document.execCommand('copy');
  } catch {
    ok = false;
  }
  t.remove();
  return ok;
}
