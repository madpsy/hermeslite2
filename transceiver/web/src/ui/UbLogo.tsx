import { useStore } from '../store';

/** The UberSDR logo, at an address that holds in a popped-out window too (this page's, not the window's). */
const logo = () => new URL('icons/ubersdr.png', document.baseURI).href;

/** The UberSDR logo beside a receiver's letter or name: it's on an UberSDR instance (its callsign in the tooltip). */
export function UbLogo({ rx, size = 12 }: { rx: number; size?: number }) {
  const st = useStore((s) => s.receivers[rx]?.ubersdr);
  if (!st) return null;
  const who = st.description?.callsign || st.label;
  return <img className="ub-logo" src={logo()} alt="UberSDR" title={`On UberSDR ${who}`} width={size} height={size} />;
}

/** The logo alone (no receiver to name). */
export function UbMark({ size = 14 }: { size?: number }) {
  return <img className="ub-logo" src={logo()} alt="UberSDR" width={size} height={size} />;
}
