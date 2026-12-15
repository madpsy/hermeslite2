import { describe, expect, it } from 'vitest';
import { ALPHABET, MAX_PASSWORD, MIN_PASSWORD, generatePassword, passwordProblem } from './password';

describe('the password rule', () => {
  // (the same cases as the server's: access::tests::the_password_rule)
  it.each(['abcdefGHIJ12', 'abcdefghij1!', 'ABCDEFGHIJ1 ', 'Pa55word-xyz', 'k7Rm2-Qx9Lp-W4tZc-8NbHd', 'abcDEF!@#$%^', 'ábcdefgh1234'])('takes %s', (pw) => {
    expect(passwordProblem(pw)).toBeNull();
  });
  it.each([
    ['abcDEF123', 'at least 12'],
    ['abcdefghijkl', 'three of'],
    ['ABCDEFGH1234', 'three of'],
    ['abcdefgh!!!!', 'three of'],
    ['', 'at least 12'],
  ])('refuses %s', (pw, why) => {
    expect(passwordProblem(pw)).toContain(why);
  });
  it('has a longest, and counts characters, not code units', () => {
    expect(passwordProblem('aA1' + 'x'.repeat(126))).toContain('at most');
    expect(passwordProblem('aA1' + 'x'.repeat(125))).toBeNull();
    expect(passwordProblem('ééééééééAA1')).not.toBeNull();
    expect(passwordProblem('aA1😀😀😀😀😀😀😀😀')).toContain('at least');
    expect(MIN_PASSWORD).toBe(12);
    expect(MAX_PASSWORD).toBe(128);
  });
});

describe('the generator', () => {
  it('always meets the rule, in its shape, from its alphabet, never twice the same', () => {
    const seen = new Set<string>();
    for (let i = 0; i < 5000; i++) {
      const pw = generatePassword();
      expect(passwordProblem(pw)).toBeNull();
      expect(pw).toMatch(/^[^-]{5}-[^-]{5}-[^-]{5}-[^-]{5}$/);
      for (const c of pw.replaceAll('-', '')) expect(ALPHABET).toContain(c);
      expect(/[a-z]/.test(pw) && /[A-Z]/.test(pw) && /[0-9]/.test(pw)).toBe(true);
      seen.add(pw);
    }
    expect(seen.size).toBe(5000);
  });

  it('draws again when a password lacks a kind, and drops biased bytes', () => {
    // A source that first gives only 'a' (index 0) for a whole password, then cycles every byte: the first draw has
    // only lower case, so a second is made; bytes of 224 and up (biased for 56) are never used.
    let n = 0;
    const used: number[] = [];
    const rand = (b: Uint8Array) => {
      const x = n < 20 ? 0 : (n * 37) % 256;
      b[0] = x;
      n++;
      if (x < 224) used.push(x);
      return b;
    };
    const pw = generatePassword(rand);
    expect(passwordProblem(pw)).toBeNull();
    expect(n).toBeGreaterThan(20);
    expect(pw).not.toBe('aaaaa-aaaaa-aaaaa-aaaaa');
    for (const c of pw.replaceAll('-', '')) expect(used.map((x) => ALPHABET[x % ALPHABET.length])).toContain(c);
  });

  it('is spread evenly over its alphabet', () => {
    const count = new Map<string, number>();
    for (let i = 0; i < 4000; i++) for (const c of generatePassword().replaceAll('-', '')) count.set(c, (count.get(c) ?? 0) + 1);
    expect(count.size).toBe(ALPHABET.length);
    const each = (4000 * 20) / ALPHABET.length;
    for (const v of count.values()) expect(Math.abs(v - each) / each).toBeLessThan(0.15);
  });
});
