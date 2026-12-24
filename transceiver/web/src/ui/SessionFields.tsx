// A session's settings that both its own page (the station editor) and the sessions list (Edit) show: spot
// reporting and WSJT-X UDP. The sessions list shows them before any session's state is in place, so this module
// (and whatever it imports) must never import the store, nor anything that reads a setting as it loads
// (startgraph.test.ts checks).

import type { UdpConfig } from '../engine/wsjtxudp';

/** Whether the session's decoders' spots are reported (by the server, as this station: never its own calls). */
export function ReportingFields({
  psk,
  wsprnet,
  freedv,
  onPsk,
  onWsprnet,
  onFreedv,
}: {
  psk: boolean;
  wsprnet: boolean;
  freedv: boolean;
  onPsk: (v: boolean) => void;
  onWsprnet: (v: boolean) => void;
  onFreedv: (v: boolean) => void;
}) {
  return (
    <div className="station-report" role="group" aria-label="Spot reporting">
      <span className="st-l">Report</span>
      <label title="FT8, FT4, FT2, FST4, WSPR and FST4W stations heard, to PSK Reporter (as this station, with the radio's antenna)">
        <input type="checkbox" checked={psk} onChange={(e) => onPsk(e.target.checked)} /> PSK Reporter
      </label>
      <label title="WSPR and FST4W stations heard, to WSPRnet (as this station)">
        <input type="checkbox" checked={wsprnet} onChange={(e) => onWsprnet(e.target.checked)} /> WSPRnet
      </label>
      <label title="FreeDV Reporter (qso.freedv.org): this station on its list while a receiver is in RADE (frequency, the stations heard), as FreeDV’s own program reports. Off: the list is still shown, this station not on it">
        <input type="checkbox" checked={freedv} onChange={(e) => onFreedv(e.target.checked)} /> FreeDV Reporter
      </label>
    </div>
  );
}

/** A session's WSJT-X UDP messages: on or off (off as a session starts), where to, and its id ("": the server makes
 *  one from the session's name; each session's must be its own); on, whether what that program asks is done, and may
 *  transmit. */
export function UdpFields({ v, onChange }: { v: UdpConfig; onChange: (v: UdpConfig) => void }) {
  return (
    <>
      <div className="station-report station-udp" role="group" aria-label="WSJT-X UDP">
        <span className="st-l">Send</span>
        <label title="Every decode (FT8, FT4, FT2, FST4, WSPR, FST4W), the QSO going on and each QSO logged, as WSJT-X's UDP messages to a program that takes them (GridTracker, JTAlert, a logger), sent by the server">
          <input type="checkbox" checked={v.on} onChange={(e) => onChange({ ...v, on: e.target.checked })} /> WSJT-X UDP
        </label>
        <input
          className="udp-host"
          aria-label="UDP host"
          title="Where the program listens: an address (127.0.0.1 on this server's computer, a multicast group such as 239.255.0.1) or a computer's name"
          placeholder="127.0.0.1"
          spellCheck={false}
          disabled={!v.on}
          value={v.host}
          maxLength={253}
          onChange={(e) => onChange({ ...v, host: e.target.value.trim() })}
        />
        <input
          className="udp-port"
          aria-label="UDP port"
          title="Its port (2237: the one these programs listen on unless set otherwise)"
          type="number"
          min={1}
          max={65535}
          disabled={!v.on}
          value={v.port}
          onChange={(e) => {
            const n = Math.round(Number(e.target.value));
            if (n >= 1 && n <= 65535) onChange({ ...v, port: n });
          }}
        />
        <input
          className="udp-id"
          aria-label="UDP id"
          title="The name the program knows these decodes by: each session's its own (leave it empty and one is made from the session's name)"
          placeholder="id: made for you"
          spellCheck={false}
          disabled={!v.on}
          value={v.id}
          maxLength={40}
          onChange={(e) => onChange({ ...v, id: e.target.value })}
        />
      </div>
      {v.on && (
        <div className="station-report station-udp-in" role="group" aria-label="What that program may do">
          <span className="st-l">Allow it</span>
          <label title="What the program asks is done: answer a decode you double-click there (set up, Enable Tx left to you), stop transmitting, clear the decodes, mark callsigns. Only from the address above">
            <input type="checkbox" checked={v.accept} onChange={(e) => onChange({ ...v, accept: e.target.checked, transmit: false })} /> to choose stations and stop Tx
          </label>
          <label className={v.accept ? '' : 'off'} title="Answering a decode from that program also turns Enable Tx on, and its free text is sent: your transmitter goes on the air by its request">
            <input type="checkbox" disabled={!v.accept} checked={v.accept && v.transmit} onChange={(e) => onChange({ ...v, transmit: e.target.checked })} /> to transmit
          </label>
        </div>
      )}
    </>
  );
}
