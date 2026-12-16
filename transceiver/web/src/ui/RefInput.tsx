import { useEffect, useId, useState } from 'react';
import * as RD from '../engine/refdir';

/** A reference field (POTA, SOTA, WWFF; theirs or the station's own): its programme's references offered as it's
 *  typed, each one's name shown beside it. `onCommit`: the references entered, as the lists have them (on leaving
 *  the field or picking one). */
export function RefInput({
  field,
  value,
  onChange,
  onCommit,
  onEnter,
  size = 10,
  placeholder,
}: {
  field: string;
  value: string;
  onChange: (v: string) => void;
  onCommit?: (refs: RD.Ref[]) => void;
  onEnter?: () => void;
  size?: number;
  placeholder?: string;
}) {
  const prog = RD.PROG_OF[field] ?? 'pota';
  const id = useId();
  const [offer, setOffer] = useState<RD.Ref[]>([]);
  const q = RD.typing(prog, value);
  useEffect(() => {
    let live = true;
    const t = setTimeout(() => void RD.search(prog, q).then((l) => live && setOffer(l)), 150);
    return () => {
      live = false;
      clearTimeout(t);
    };
  }, [prog, q]);
  const known = RD.useRefs(prog, value);
  const commit = async (v: string) => {
    if (!onCommit) return;
    const got = await Promise.all(RD.refsIn(prog, v).map((r) => RD.lookup(prog, r)));
    onCommit(got.filter((x): x is RD.Ref => !!x));
  };
  // (one not in the list said so only once it's whole: none of those offered goes on from it)
  const refs = RD.refsIn(prog, value);
  const names = known
    .map((x, i) => (x ? RD.said(x) : x === null && !offer.some((o) => o.ref !== refs[i] && o.ref.startsWith(refs[i] ?? '')) ? 'not in the list' : ''))
    .filter(Boolean);
  return (
    <span className="ref-input">
      <input
        value={value}
        size={size}
        list={id}
        placeholder={placeholder}
        spellCheck={false}
        autoComplete="off"
        title={names.join('; ') || undefined}
        onChange={(e) => {
          const v = e.target.value.toUpperCase();
          // (a reference picked from those offered: the field with it, and it committed)
          const picked = offer.find((x) => x.ref === RD.typing(prog, v) && (e.nativeEvent as InputEvent).inputType !== 'insertText');
          onChange(v);
          if (picked) void commit(v);
        }}
        onBlur={(e) => void commit(e.currentTarget.value)}
        onKeyDown={(e) => {
          if (e.key === 'Enter' && onEnter) {
            e.preventDefault();
            onEnter();
          }
        }}
      />
      <datalist id={id}>
        {offer.map((x) => (
          <option key={x.ref} value={RD.withPicked(prog, value, x.ref)} label={RD.said(x)} />
        ))}
      </datalist>
      {names.length > 0 && <span className="ref-name">{names.join('; ')}</span>}
    </span>
  );
}
