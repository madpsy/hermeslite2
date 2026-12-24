// Every panel's icon: beside its title, in the Panels menu, and alone on the rail of a side that's widgets, where there's
// no title to tell it by: so no two are alike (panelicons.test.tsx). Line drawings on a 24×24 grid, in the text's colour.

import type { ReactNode } from 'react';

const ICONS: Record<string, ReactNode> = {
  // tuning knob
  vfo: (
    <>
      <circle cx="12" cy="12" r="9"/>
      <circle cx="12" cy="12" r="5.5"/>
      <circle className="f" cx="12" cy="8.8" r="1.3"/>
    </>
  ),
  // carrier and a sideband
  mode: (
    <>
      <path d="M2.5 20h19M8 20V4M11.5 20v-8.5h4.5L19 20"/>
    </>
  ),
  // needle meter
  meter: (
    <>
      <path d="M3 16a9.5 9.5 0 0 1 18 0M12 17.5 15.8 9M3 20h18"/>
      <circle className="f" cx="12" cy="17.5" r="1.6"/>
    </>
  ),
  // noise made clean
  rxdsp: (
    <>
      <path d="M2 12 3.3 8l1.8 9L7 5l2 14 1.6-9 1.2 2c1.7-6 3.4-6 5.1 0s3.4 6 5.1 0"/>
    </>
  ),
  // loudspeaker
  rxaudio: (
    <>
      <path d="M11 5 6.5 9H3v6h3.5l4.5 4zM15 9a4.3 4.3 0 0 1 0 6M18 6a8.5 8.5 0 0 1 0 12"/>
    </>
  ),
  // dial scale and pointer
  tuning: (
    <>
      <path d="M3 19v-4M7.5 19v-6M12 19v-4M16.5 19v-6M21 19v-4"/>
      <path className="f" d="M8.7 4h6.6L12 10.5z"/>
    </>
  ),
  // bookmark ribbon
  bookmarks: (
    <>
      <path d="M6.5 3h11v18L12 16.5 6.5 21z"/>
    </>
  ),
  // passband curve
  rxfilter: (
    <>
      <path d="M2.5 19c4 0 3-12 6.5-12h6c3.5 0 2.5 12 6.5 12"/>
    </>
  ),
  // magnifier over signals
  skimmer: (
    <>
      <circle cx="10.5" cy="10.5" r="7.5"/>
      <path d="m21 21-5-5M7.2 13v-2.5M10.5 13V7M13.8 13V9.5"/>
    </>
  ),
  // voice in a scan frame
  voicescan: (
    <>
      <path d="M3 8V5a2 2 0 0 1 2-2h3M16 3h3a2 2 0 0 1 2 2v3M21 16v3a2 2 0 0 1-2 2h-3M8 21H5a2 2 0 0 1-2-2v-3M7.5 10.5v3M10.5 8v8M13.5 9.5v5M16.5 11v2"/>
    </>
  ),
  // signals drifting down time
  spectrogram: (
    <>
      <rect x="3" y="3" width="18" height="18" rx="2"/>
      <path d="M8 3c-1.5 4 1.5 6 0 10s1 5 .5 8M13 7v3M13 13v5M17 3c1 5-1.5 9 0 18"/>
    </>
  ),
  // sun (as its button now)
  prop: (
    <>
      <circle cx="12" cy="12" r="4"/>
      <path d="M12 2.5v2M12 19.5v2M2.5 12h2M19.5 12h2M5.3 5.3l1.4 1.4M17.3 17.3l1.4 1.4M5.3 18.7l1.4-1.4M17.3 6.7l1.4-1.4"/>
    </>
  ),
  // a ring with a gap, and what fills it
  needed: (
    <>
      <path d="M20 9.5A8.5 8.5 0 1 1 14.5 4"/>
      <circle cx="18.2" cy="5.3" r="2.3"/>
      <path d="M8.5 12.5l2.6 2.6 4.6-5.2"/>
    </>
  ),
  // palm on an island
  dxped: (
    <>
      <path d="M3 21c3-3.5 15-3.5 18 0M12.5 18.3C13 14 12.5 11 11 8M11 8c-3-2.5-6-1.5-7 1.5M11 8C9.5 4.5 6.5 3.5 4.5 4.5M11 8c1-3.5 4-5 6.5-3.5M11 8c3.5-1.5 6.5.5 7 3.5"/>
    </>
  ),
  // equaliser sliders
  rxtone: (
    <>
      <path d="M5.5 3v9.5M5.5 17v4M12 3v3.5M12 11v10M18.5 3v8.5M18.5 16v5"/>
      <circle cx="5.5" cy="14.7" r="2.2"/>
      <circle cx="12" cy="8.7" r="2.2"/>
      <circle cx="18.5" cy="13.7" r="2.2"/>
    </>
  ),
  // hand microphone (PTT)
  key: (
    <>
      <rect x="6.5" y="2.5" width="11" height="13" rx="3.5"/>
      <path d="M9.8 6.5h4.4M9.8 9.5h4.4M4 6.5v5M12 15.5v2c0 4 6 1.5 6 4.5"/>
    </>
  ),
  // power bolt
  drive: (
    <>
      <path d="M13.5 2.5 5 13.5h6l-1 8 9-11.5h-6.2z"/>
    </>
  ),
  // saved card of settings
  profile: (
    <>
      <rect x="3" y="4.5" width="18" height="15" rx="2"/>
      <path d="M6.5 9.5h3M14 9.5h3.5M6.5 14.5h6M17 14.5h.5"/>
      <circle cx="11.7" cy="9.5" r="1.9"/>
      <circle cx="14.8" cy="14.5" r="1.9"/>
    </>
  ),
  // bar meters with peaks
  txmeters: (
    <>
      <path d="M3 6h9M16 4v4M3 12h13M20 10v4M3 18h6M13 16v4"/>
    </>
  ),
  // spectrum trace
  txspec: (
    <>
      <path d="M2.5 20.5h19M2.5 16.5l2.5-.5 2-9 2.5 6 2.5-9.5 2.5 10 2-4 2 6 3 1"/>
    </>
  ),
  // on-air lamp
  txstatus: (
    <>
      <path d="M6.5 17v-4.5a5.5 5.5 0 0 1 11 0V17M4 17h16v3.5H4zM12 2v2M4.3 4.8l1.5 1.5M19.7 4.8l-1.5 1.5"/>
    </>
  ),
  // amplifier symbol
  acom: (
    <>
      <path d="M6.5 4v16L19 12zM2 12h4.5M19 12h3"/>
    </>
  ),
  // clipboard
  txlog: (
    <>
      <path d="M8.5 4.5H5.5V21h13V4.5h-3"/>
      <rect x="8.5" y="2.5" width="7" height="4" rx="1"/>
      <path d="M9 11h6M9 14.2h6M9 17.4h3.5"/>
    </>
  ),
  // dash and dots
  cw: (
    <>
      <g strokeWidth="3">
      <path d="M3 9h7M15 9h0M20 9h0M4 15.5h0M9.5 15.5h7M21 15.5h0"/>
      </g>
    </>
  ),
  // split: listen here, send there
  txfreq: (
    <>
      <path d="M2.5 20.5h19M6 20.5V12M18 20.5V12M6 8c1.5-4.5 9-5.5 11.5-1M18 2.8v4.2h-4.2"/>
    </>
  ),
  // switches
  txopts: (
    <>
      <rect x="3" y="4" width="18" height="7" rx="3.5"/>
      <rect x="3" y="13.5" width="18" height="7" rx="3.5"/>
      <circle className="f" cx="17.3" cy="7.5" r="1.9"/>
      <circle className="f" cx="6.7" cy="17" r="1.9"/>
    </>
  ),
  // someone speaking
  vox: (
    <>
      <path d="M4.5 21v-4.5C3 15 2.5 12.8 2.5 11A6.5 6.5 0 0 1 9 4.5c3.5 0 5.7 2.3 5.7 5.5l1.5 3-1.7.8v2.2a2 2 0 0 1-2 2H11v3M18 8.5a5 5 0 0 1 0 6M20.5 6a9 9 0 0 1 0 11"/>
    </>
  ),
  // recorded tape
  vk: (
    <>
      <circle cx="6.5" cy="12" r="4"/>
      <circle cx="17.5" cy="12" r="4"/>
      <path d="M6.5 16h11"/>
    </>
  ),
  // studio microphone
  txaudio: (
    <>
      <rect x="8.5" y="2.5" width="7" height="11.5" rx="3.5"/>
      <path d="M5 11a7 7 0 0 0 14 0M12 18v3.5M8 21.5h8"/>
    </>
  ),
  // curve made straight
  ps: (
    <>
      <path d="M3 3v18h18M6.5 17.5 19.5 4.5M6.5 17.5C8 13.5 13 12.8 20.5 13"/>
    </>
  ),
  // voice turned to data
  rade: (
    <>
      <path d="M2 12c1.3-7 2.7-7 4 0s2.7 7 4 0"/>
      <rect className="f" x="12.2" y="5.7" width="2.6" height="2.6"/>
      <rect className="f" x="12.2" y="10.7" width="2.6" height="2.6"/>
      <rect className="f" x="16" y="10.7" width="2.6" height="2.6"/>
      <rect className="f" x="16" y="15.7" width="2.6" height="2.6"/>
      <rect className="f" x="19.7" y="5.7" width="2.6" height="2.6"/>
      <rect className="f" x="19.7" y="10.7" width="2.6" height="2.6"/>
    </>
  ),
  // beam aerial, turning
  rotator: (
    <>
      <path d="M4.5 9.5h15M6 5v9M11 6v7M15 6.7v5.6M18.5 7.3v4.4M5 18.5c4 3 10 3 14 0M19.5 21.5v-3.3h-3.3"/>
    </>
  ),
  // up to the layer and down again
  openings: (
    <>
      <path d="M2.5 6.5C8 3 16 3 21.5 6.5M4 20 12 7.5 20 20M2.5 20h19"/>
    </>
  ),
  // two aerials into one
  diversity: (
    <>
      <path d="M2.5 3.5 6 8l3.5-4.5M6 3.5V13M14.5 3.5 18 8l3.5-4.5M18 3.5V13M6 13c0 3.5 6 2 6 5.5M18 13c0 3.5-6 2-6 5.5V21.5"/>
    </>
  ),
  // kiwi bird
  kiwi: (
    <>
      <path d="M9.5 17.5C5 17.5 3 14.5 3 12c0-3.5 3-6 6.5-6 2.5 0 3.5 1.2 5 1.2C15 5 16.5 4 18 4a2.8 2.8 0 0 1 2.5 4L22 15l-3.5-5.5c-2 .5-2 2.5-3 4.5-1 2.3-3 3.5-6 3.5zM8.5 17.5V21h2M12.5 17V21h2"/>
      <circle className="f" cx="18.3" cy="6.7" r="0.9"/>
    </>
  ),
  // USB symbol
  usb: (
    <>
      <path d="M12 19V4M9.8 6 12 2.8 14.2 6M12 15.5l-5-3V10M12 13l5-3V8"/>
      <circle cx="12" cy="20" r="1.8"/>
      <circle className="f" cx="7" cy="8.8" r="1.7"/>
      <rect className="f" x="15.4" y="5" width="3.2" height="3.2"/>
    </>
  ),
};

/** A panel's icon, `size` px across. */
export function PanelIcon({ id, size = 14 }: { id: string; size?: number }) {
  return (
    <svg className="picon" viewBox="0 0 24 24" width={size} height={size} aria-hidden="true">
      {ICONS[id]}
    </svg>
  );
}
