// A logbook's contest as a Cabrillo log, for the contest's sponsor: which contest and days, the categories entered
// and the operator's details, kept with the logbook (the operator's details offered from another logbook's when this
// one has none); the file made by the server.

import { useEffect, useMemo, useState } from "react";
import * as LB from "../engine/logbook";
import { isRsgb } from "../engine/logfields";

type Choice = {
  key: string;
  label: string;
  options: [string, string][];
  hint?: string;
};

const opts = (...v: (string | [string, string])[]): [string, string][] =>
  v.map((o) => (typeof o === "string" ? [o, o] : o));

/** The categories, as Cabrillo 3.0 names them; the first of each the default. */
const CHOICES: Choice[] = [
  {
    key: "category_operator",
    label: "Operator",
    options: opts("SINGLE-OP", "MULTI-OP", "CHECKLOG"),
  },
  {
    key: "category_assisted",
    label: "Assisted",
    options: opts("NON-ASSISTED", "ASSISTED"),
    hint: "Assisted: spots, skimmers or other help finding stations used",
  },
  {
    key: "category_band",
    label: "Band",
    options: opts(
      "ALL",
      "160M",
      "80M",
      "40M",
      "20M",
      "15M",
      "10M",
      "6M",
      "4M",
      "2M",
      ["222", "222 MHz (1.25 m)"],
      ["432", "432 MHz (70 cm)"],
      ["902", "902 MHz (33 cm)"],
      ["1.2G", "1.2 GHz"],
      ["2.3G", "2.3 GHz"],
      ["3.4G", "3.4 GHz"],
      ["5.7G", "5.7 GHz"],
      ["10G", "10 GHz"],
      ["24G", "24 GHz"],
      ["47G", "47 GHz"],
      ["75G", "75 GHz"],
      ["122G", "122 GHz"],
      ["134G", "134 GHz"],
      ["241G", "241 GHz"],
      ["Light", "Light"],
      ["VHF-3-BAND", "VHF-3-BAND (ARRL VHF)"],
      ["VHF-FM-ONLY", "VHF-FM-ONLY (ARRL VHF)"],
    ),
  },
  {
    key: "category_mode",
    label: "Mode",
    options: opts("MIXED", "CW", "DIGI", "FM", "RTTY", "SSB"),
  },
  {
    key: "category_power",
    label: "Power",
    options: opts("LOW", "HIGH", "QRP"),
  },
  {
    key: "category_station",
    label: "Station",
    options: opts(
      "FIXED",
      "DISTRIBUTED",
      "MOBILE",
      "PORTABLE",
      "ROVER",
      "ROVER-LIMITED",
      "ROVER-UNLIMITED",
      "EXPEDITION",
      "HQ",
      "SCHOOL",
      "EXPLORER",
    ),
  },
  {
    key: "category_transmitter",
    label: "Transmitter",
    options: opts("ONE", "TWO", "LIMITED", "UNLIMITED", "SWL"),
  },
  {
    key: "category_overlay",
    label: "Overlay",
    options: opts(
      ["", "None"],
      "CLASSIC",
      "ROOKIE",
      "TB-WIRES",
      "YOUTH",
      "NOVICE-TECH",
      "YL",
    ),
  },
  {
    key: "category_time",
    label: "Time",
    options: opts(
      ["", "Not given"],
      "6-HOURS",
      "8-HOURS",
      "12-HOURS",
      "24-HOURS",
    ),
  },
];

/** PSK's mode code in the QSO lines (sent as `psk`): Cabrillo 3.0 has one for all data modes, some sponsors want PSK's. */
const PSK: [string, string][] = opts(["DG", "DG (Cabrillo 3.0)"], ["PS", "PS (RSGB)"], "PK", "PM");
/** The one for a contest: as chosen, else as its sponsor asks. */
export const pskOf = (head: LB.CabrilloSettings, contest: string): string => head.psk || (isRsgb(contest) ? "PS" : "DG");

type Text = {
  key: string;
  label: string;
  size: number;
  hint?: string;
  personal?: boolean;
};

const TEXTS: Text[] = [
  {
    key: "location",
    label: "Location",
    size: 8,
    hint: "Where the station was, as the contest asks (ARRL section, state, 'DX')",
  },
  {
    key: "operators",
    label: "Operators",
    size: 20,
    hint: "The callsigns of all who operated, spaces between",
  },
  { key: "club", label: "Club", size: 20, personal: true },
  {
    key: "soapbox",
    label: "Soapbox",
    size: 40,
    hint: "A word about the contest, for the results",
  },
  { key: "name", label: "Name", size: 20, personal: true },
  { key: "email", label: "Email", size: 24, personal: true },
  { key: "address", label: "Address", size: 30, personal: true },
  { key: "address_city", label: "City", size: 16, personal: true },
  {
    key: "address_state_province",
    label: "State / province",
    size: 10,
    personal: true,
  },
  { key: "address_postalcode", label: "Postcode", size: 10, personal: true },
  { key: "address_country", label: "Country", size: 14, personal: true },
];

const dayText = (d: string) =>
  d.length === 8 ? `${d.slice(0, 4)}-${d.slice(4, 6)}-${d.slice(6)}` : d;

/** The choices to start with: the logbook's own, else the defaults, with the operator's details from another
 *  logbook's when it has none. */
function initial(book: LB.Book, books: LB.Book[]): LB.CabrilloSettings {
  const own = (LB.settingsOf(book).cabrillo ?? {}) as LB.CabrilloSettings;
  const out: LB.CabrilloSettings = {};
  for (const c of CHOICES) out[c.key] = own[c.key] ?? c.options[0]?.[0] ?? "";
  for (const t of TEXTS) out[t.key] = own[t.key] ?? "";
  if (own.psk) out.psk = own.psk;
  if (!TEXTS.some((t) => t.personal && own[t.key])) {
    const other = books
      .map((b) => (LB.settingsOf(b).cabrillo ?? {}) as LB.CabrilloSettings)
      .find((c) => TEXTS.some((t) => t.personal && c[t.key]));
    if (other)
      for (const t of TEXTS)
        if (t.personal && other[t.key]) out[t.key] = other[t.key] ?? "";
  }
  return out;
}

export function CabrilloPanel({
  book,
  books,
  onClose,
}: {
  book: LB.Book;
  books: LB.Book[];
  onClose: () => void;
}) {
  const [contests, setContests] = useState<LB.Contest[] | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [year, setYear] = useState("");
  const [contest, setContest] = useState("");
  const [from, setFrom] = useState("");
  const [to, setTo] = useState("");
  const [head, setHead] = useState<LB.CabrilloSettings>(() =>
    initial(book, books),
  );

  useEffect(() => {
    let gone = false;
    LB.cabrilloContests(book.id).then(
      (r) => {
        if (gone) return;
        setContests(r.contests);
        // (the logbook's own contest, its latest year; else the latest year's first)
        const own = r.contests.find(
          (c) => c.contest.toUpperCase() === book.contest.trim().toUpperCase(),
        );
        const y = (own?.days ?? r.contests.flatMap((c) => c.days)).map((d) => d.slice(0, 4)).sort().at(-1) ?? "";
        setYear(y);
        setContest((own ?? r.contests.find((c) => c.days.some((d) => d.startsWith(y))))?.contest ?? "");
      },
      (e) => !gone && setErr((e as Error).message),
    );
    return () => {
      gone = true;
    };
  }, [book.id, book.contest]);

  /** The years with contest QSOs, newest first; the contests of the year chosen; that contest's days in it. */
  const years = useMemo(
    () => [...new Set((contests ?? []).flatMap((c) => c.days.map((d) => d.slice(0, 4))))].sort().reverse(),
    [contests],
  );
  const ofYear = useMemo(() => (contests ?? []).filter((c) => c.days.some((d) => d.startsWith(year))), [contests, year]);
  const days = useMemo(
    () => (contests?.find((c) => c.contest === contest)?.days ?? []).filter((d) => d.startsWith(year)),
    [contests, contest, year],
  );
  // (the first and last day of those, unless others are chosen: never another year's)
  const fromDay = from || (days[0] ? dayText(days[0]) : "");
  const toDay = to || (days.at(-1) ? dayText(days.at(-1)!) : "");
  const set = (k: string, v: string) => setHead({ ...head, [k]: v });
  /** The choices kept with the logbook, for next time. */
  const keep = () =>
    void LB.updateBook(book.id, {
      name: book.name,
      station_call: book.station_call,
      operator: book.operator,
      my_grid: book.my_grid,
      contest: book.contest,
      settings: { ...LB.settingsOf(book), cabrillo: head },
    }).catch((e) => setErr((e as Error).message));

  return (
    <div className="picker-section log-cabrillo">
      <h3>Cabrillo log of {book.name}</h3>
      {contests === null && !err && (
        <p className="picker-note">Reading its contests…</p>
      )}
      {contests?.length === 0 && (
        <p className="picker-note">
          No QSO in it has a contest (CONTEST_ID): a Cabrillo log is of one
          contest's QSOs.
        </p>
      )}
      {contests && contests.length > 0 && (
        <>
          <div className="picker-line">
            <label className="log-f" title="The year of the contest">
              <span className="st-l">Year</span>
              <select
                value={year}
                onChange={(e) => {
                  const y = e.target.value;
                  setYear(y);
                  setFrom("");
                  setTo("");
                  if (!contests.some((c) => c.contest === contest && c.days.some((d) => d.startsWith(y))))
                    setContest(contests.find((c) => c.days.some((d) => d.startsWith(y)))?.contest ?? "");
                }}
              >
                {years.map((y) => (
                  <option key={y} value={y}>
                    {y}
                  </option>
                ))}
              </select>
            </label>
            <label className="log-f">
              <span className="st-l">Contest</span>
              <select
                value={contest}
                onChange={(e) => (
                  setContest(e.target.value),
                  setFrom(""),
                  setTo("")
                )}
              >
                {ofYear.map((c) => (
                  <option key={c.contest} value={c.contest}>
                    {c.contest}
                  </option>
                ))}
              </select>
            </label>
            <label className="log-f" title="Its QSOs from this day (UTC)">
              <span className="st-l">From</span>
              <select value={from} onChange={(e) => setFrom(e.target.value)}>
                <option value="">the first ({days[0] ? dayText(days[0]) : ""})</option>
                {days.map((d) => (
                  <option key={d} value={dayText(d)}>
                    {dayText(d)}
                  </option>
                ))}
              </select>
            </label>
            <label
              className="log-f"
              title="Its QSOs to this day (UTC), this day's included"
            >
              <span className="st-l">To</span>
              <select value={to} onChange={(e) => setTo(e.target.value)}>
                <option value="">the last ({days.at(-1) ? dayText(days.at(-1)!) : ""})</option>
                {days.map((d) => (
                  <option key={d} value={dayText(d)}>
                    {dayText(d)}
                  </option>
                ))}
              </select>
            </label>
          </div>
          <div className="picker-line log-cabrillo-grid">
            {CHOICES.map((c) => (
              <label key={c.key} className="log-f" title={c.hint}>
                <span className="st-l">{c.label}</span>
                <select
                  value={head[c.key] ?? ""}
                  onChange={(e) => set(c.key, e.target.value)}
                >
                  {c.options.map(([v, l]) => (
                    <option key={v} value={v}>
                      {l}
                    </option>
                  ))}
                </select>
              </label>
            ))}
            <label
              className="log-f"
              title="The mode code of PSK31, PSK63 and QPSK31 QSOs. Cabrillo 3.0 has DG for every data mode but RTTY (RY); the RSGB’s contests want PS, PK or PM for PSK63"
            >
              <span className="st-l">PSK as</span>
              <select value={pskOf(head, contest)} onChange={(e) => set("psk", e.target.value)}>
                {PSK.map(([v, l]) => (
                  <option key={v} value={v}>
                    {l}
                  </option>
                ))}
              </select>
            </label>
          </div>
          <div className="picker-line log-cabrillo-grid">
            {TEXTS.map((t) => (
              <label key={t.key} className="log-f" title={t.hint}>
                <span className="st-l">{t.label}</span>
                <input
                  value={head[t.key] ?? ""}
                  size={t.size}
                  onChange={(e) => set(t.key, e.target.value)}
                  spellCheck={false}
                />
              </label>
            ))}
          </div>
          <p className="picker-note">
            Its callsign is the logbook's (
            {book.station_call || "the one its QSOs were made as"}), its locator{" "}
            {book.my_grid || "none (the logbook has none)"}. Check the contest's
            rules for the categories and what else it wants.
          </p>
        </>
      )}
      {err && <p className="log-bad">{err}</p>}
      <div className="picker-line">
        {contest && (
          <a
            className="btn primary"
            href={LB.cabrilloUrl(book.id, contest, fromDay, toDay, { ...head, psk: pskOf(head, contest) })}
            download
            onClick={keep}
            title="Download the contest's QSOs as a Cabrillo log (.cbr); these choices are kept with the logbook"
          >
            Download .cbr
          </a>
        )}
        <button className="btn" onClick={onClose}>
          Close
        </button>
      </div>
    </div>
  );
}
