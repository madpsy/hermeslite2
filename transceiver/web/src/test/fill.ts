// For tests: a message with every field set to a value that isn't its default, recursively (nested messages,
// lists, maps, oneofs), each different from the others, so a field that isn't carried through shows up.

import { create, type DescField, type DescMessage, type MessageShape, ScalarType } from '@bufbuild/protobuf';

let n = 0;

function scalar(t: ScalarType): unknown {
  n += 1;
  switch (t) {
    case ScalarType.BOOL:
      return true;
    case ScalarType.STRING:
      return `v${n}`;
    case ScalarType.BYTES:
      return new Uint8Array([n & 0xff, 1]);
    case ScalarType.INT64:
    case ScalarType.UINT64:
    case ScalarType.FIXED64:
    case ScalarType.SFIXED64:
    case ScalarType.SINT64:
      return BigInt(n);
    case ScalarType.FLOAT:
    case ScalarType.DOUBLE:
      return n + 0.5; // (exact in a float32)
    default:
      return n;
  }
}

function enumValue(e: { values: readonly { number: number }[] }): number {
  n += 1;
  const vs = e.values.map((v) => v.number).filter((v) => v !== 0);
  return vs.length ? vs[n % vs.length]! : 0;
}

function value(f: DescField): unknown {
  switch (f.fieldKind) {
    case 'scalar':
      return scalar(f.scalar);
    case 'enum':
      return enumValue(f.enum);
    case 'message':
      return filled(f.message);
    case 'list':
      return [f.listKind === 'scalar' ? scalar(f.scalar) : f.listKind === 'enum' ? enumValue(f.enum) : filled(f.message), f.listKind === 'scalar' ? scalar(f.scalar) : f.listKind === 'enum' ? enumValue(f.enum) : filled(f.message)];
    case 'map': {
      const k = scalar(f.mapKey);
      const v = f.mapKind === 'scalar' ? scalar(f.scalar) : f.mapKind === 'enum' ? enumValue(f.enum) : filled(f.message);
      return { [String(k)]: v };
    }
  }
}

/** Every field set (in a oneof: its first case). */
export function filled<D extends DescMessage>(d: D): MessageShape<D> {
  const m = create(d) as unknown as Record<string, unknown>;
  for (const f of d.fields) {
    if (f.oneof) {
      if (m[f.oneof.localName] && (m[f.oneof.localName] as { case?: string }).case) continue;
      m[f.oneof.localName] = { case: f.localName, value: value(f) };
    } else m[f.localName] = value(f);
  }
  return m as unknown as MessageShape<D>;
}

/** Every field's path in `d` (nested messages descended, `a.b.c`), for naming the ones that differ. */
export function paths(d: DescMessage, prefix = ''): string[] {
  const out: string[] = [];
  for (const f of d.fields) {
    const p = prefix + f.localName;
    out.push(p);
    if (f.fieldKind === 'message' && f.message !== d) out.push(...paths(f.message, `${p}.`));
  }
  return out;
}

/** The paths of the fields that hold values (not the messages around them). */
export function leaves(d: DescMessage, prefix = ''): string[] {
  const out: string[] = [];
  for (const f of d.fields) {
    const p = prefix + f.localName;
    if (f.fieldKind === 'message' && f.message !== d) out.push(...leaves(f.message, `${p}.`));
    else out.push(p);
  }
  return out;
}

/** The value at a path (`a.b.c`), or undefined. */
export function at(m: unknown, path: string): unknown {
  return path.split('.').reduce<unknown>((v, k) => (v && typeof v === 'object' ? (v as Record<string, unknown>)[k] : undefined), m);
}
