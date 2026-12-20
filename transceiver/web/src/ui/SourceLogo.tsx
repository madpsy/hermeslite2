// Where a receiver listens, as a logo beside its letter or name: UberSDR's for one on an UberSDR instance,
// kiwi-offload's wave for one on a KiwiSDR (Offload) box, this app's radio mark for one on another of the station's
// HL2s, a USB plug for one on an SDR on the server's USB; nothing for the radio's own.

import { useStore } from '../store';
import { kindOf, type RxKind, type RxWhere } from '../engine/panes';

type Remote = Exclude<RxKind, 'radio'>;

/** Each source's logo (its file under icons/) and name. */
export const LOGOS: Record<Remote, { file: string; name: string; cls: string }> = {
  ubersdr: { file: 'ubersdr.png', name: 'UberSDR', cls: 'ub-logo' },
  // (a dark tile under the light-blue wave, as UberSDR's logo is a tile: it stays visible on a lit background)
  kiwi: { file: 'kiwi-offload.svg', name: 'KiwiSDR (Offload)', cls: 'ub-logo src-kiwi' },
  // (the app's own mark: a radio, its tile dark)
  hl2: { file: 'icon.svg', name: 'HL2', cls: 'ub-logo src-hl2' },
  // (a USB plug on its own dark tile)
  usb: { file: 'usb-sdr.svg', name: 'USB SDR', cls: 'ub-logo src-usb' },
};

/** A logo at an address that holds in a popped-out window too (this page's, not the window's). */
export const logoUrl = (kind: Remote) => new URL(`icons/${LOGOS[kind].file}`, document.baseURI).href;

/** The logo a receiver shows and its tooltip ("On UberSDR <callsign>", "On KiwiSDR (Offload) <label>", "On HL2
 * <name>", "On USB SDR <label>"); null for the radio's. */
export function logoOf(r: (RxWhere & { ubersdr?: { label: string; description?: { callsign: string } } }) | undefined): { kind: Remote; title: string } | null {
  const k = kindOf(r);
  if (k === 'hl2') return { kind: k, title: `On HL2 ${r!.radioRx!.name}` };
  if (k === 'kiwi') return { kind: k, title: `On KiwiSDR (Offload) ${r!.kiwi!.label}` };
  if (k === 'usb') return { kind: k, title: `On USB SDR ${r!.usbRx!.label}` };
  if (k === 'ubersdr') return { kind: k, title: `On UberSDR ${r!.ubersdr!.description?.callsign || r!.ubersdr!.label}` };
  return null;
}

/** The logo beside a receiver's letter or name, by where it listens. */
export function SourceLogo({ rx, size = 12 }: { rx: number; size?: number }) {
  const r = useStore((s) => s.receivers[rx]);
  const l = logoOf(r);
  return l ? <SourceMark kind={l.kind} size={size} title={l.title} /> : null;
}

/** A source's logo alone (no receiver to name). */
export function SourceMark({ kind, size = 14, title }: { kind: Remote; size?: number; title?: string }) {
  const L = LOGOS[kind];
  return <img className={L.cls} src={logoUrl(kind)} alt={L.name} title={title} width={size} height={size} />;
}

/** What a pane's tag says of what it draws: an UberSDR instance's spectrum, a KiwiSDR (Offload) box's, another
 * HL2's or a USB SDR's (null: the radio's, which says nothing). */
export function paneTag(
  r:
    | {
        ubersdr?: { label: string; description?: { callsign: string; location: string; antenna: string } };
        kiwi?: { label: string; boxId: number };
        radioRx?: { name: string; beside: string };
        usbRx?: { label: string };
      }
    | undefined,
): {
  kind: Remote;
  text: string;
  title: string;
} | null {
  if (r?.radioRx)
    return { kind: 'hl2', text: r.radioRx.name, title: `This pane draws HL2 ${r.radioRx.name}, beside ${r.radioRx.beside || 'your radio'}: its receivers here are the pane’s own` };
  if (r?.kiwi) return { kind: 'kiwi', text: r.kiwi.label, title: `This pane draws KiwiSDR (Offload) ${r.kiwi.label}: its receivers here are the pane’s own` };
  if (r?.usbRx) return { kind: 'usb', text: r.usbRx.label, title: `This pane draws USB SDR ${r.usbRx.label}: its window, and its receivers here are the pane’s own` };
  const st = r?.ubersdr;
  if (!st) return null;
  const d = st.description;
  const where = [d?.location, d?.antenna].filter(Boolean).join(' · ');
  return { kind: 'ubersdr', text: d?.callsign || st.label, title: `This pane draws the spectrum of UberSDR ${st.label}${d?.callsign ? ` (${d.callsign})` : ''}${where ? `\n${where}` : ''}` };
}

/** A pane's tag for what it draws: the source's logo and name, or nothing (the radio's). */
export function PaneSource({ paneKey }: { paneKey: number }) {
  const src = useStore((s) => s.paneSources[paneKey] ?? 0);
  const r = useStore((s) => (src ? s.receivers[src] : undefined));
  const t = paneTag(r);
  if (!src || !t) return null;
  return (
    <span className="pane-ub" title={t.title}>
      <SourceMark kind={t.kind} />
      {t.text}
    </span>
  );
}
