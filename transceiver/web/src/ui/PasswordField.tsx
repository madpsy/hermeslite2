import { useState } from 'react';
import { RULE, copyText, generatePassword, passwordProblem } from '../engine/password';

/** A new remote-access password: typed, or generated (shown, to be copied and kept); copied to the clipboard; checked
 *  against the server's rule as it's typed. The form around it sends it, when `passwordProblem` has nothing to say. */
export function PasswordField({ value, onChange, placeholder, label }: { value: string; onChange: (v: string) => void; placeholder?: string; label: string }) {
  const [show, setShow] = useState(false);
  const [copied, setCopied] = useState<'yes' | 'no' | null>(null);
  const problem = value.trim() ? passwordProblem(value.trim()) : null;
  const copy = () =>
    void copyText(value.trim()).then((ok) => {
      setCopied(ok ? 'yes' : 'no');
      window.setTimeout(() => setCopied(null), ok ? 1500 : 4000);
    });
  return (
    <div className="pw-field">
      <div className="picker-line">
        <input
          type={show ? 'text' : 'password'}
          autoComplete="new-password"
          spellCheck={false}
          value={value}
          placeholder={placeholder ?? 'A password'}
          aria-label={label}
          aria-invalid={problem !== null}
          aria-describedby="pw-rule"
          onChange={(e) => {
            setCopied(null);
            onChange(e.target.value);
          }}
        />
        <button className="btn" type="button" onClick={() => setShow(!show)} aria-pressed={show}>
          {show ? 'Hide' : 'Show'}
        </button>
        <button
          className="btn"
          type="button"
          title="A new random password that meets the rule: copy it and keep it somewhere safe"
          onClick={() => {
            onChange(generatePassword());
            setShow(true);
            setCopied(null);
          }}
        >
          Generate
        </button>
        <button className="btn" type="button" disabled={!value.trim()} title="Copy the password to the clipboard" onClick={copy}>
          {copied === 'yes' ? 'Copied' : 'Copy'}
        </button>
      </div>
      <p id="pw-rule" className={problem ? 'warn-text' : 'dim'} role={problem ? 'alert' : undefined}>
        {copied === 'no' ? 'This browser won’t copy from here: show it, select it and copy it by hand.' : problem ? `It needs ${problem}.` : value.trim() ? 'It meets the rule.' : `${RULE}.`}
      </p>
    </div>
  );
}
