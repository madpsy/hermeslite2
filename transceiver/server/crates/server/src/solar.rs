//! Space weather for the propagation window: NOAA SWPC's bulletins (the WWV broadcast's K and A indices and solar flux,
//! the 3-day forecast, the daily solar indices, the GOES X-ray flux) and N0NBH's band conditions, fetched here (a page
//! can't always reach other origins) at most every 30 minutes while pages ask or are open (each QSO logged has the
//! figures of its time: `figures`), nothing about the station sent. A source that fails keeps what it said last.

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use regex::Regex;
use serde::Serialize;

use crate::App;

const WWV: &str = "https://services.swpc.noaa.gov/text/wwv.txt";
const FORECAST: &str = "https://services.swpc.noaa.gov/text/3-day-forecast.txt";
const INDICES: &str = "https://services.swpc.noaa.gov/text/daily-solar-indices.txt";
const BANDS: &str = "https://www.hamqsl.com/solarxml.php";
const XRAY: &str = "https://services.swpc.noaa.gov/json/goes/primary/xrays-6-hour.json";
const EVERY: Duration = Duration::from_secs(30 * 60);

/// The current conditions, as WWV's bulletin gives them.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Wwv {
    pub k: f64,
    pub a: i32,
    pub sfi: i32,
}

/// The 3-day forecast: its days, the Kp of each 3-hour period, the radio blackout and radiation storm chances (%).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Forecast {
    pub days: [String; 3],
    pub kp: [[f64; 8]; 3],
    pub max_kp: [f64; 3],
    pub r1r2: [i32; 3],
    pub r3: [i32; 3],
    pub s1: [i32; 3],
    pub geomag_rationale: String,
    pub blackout_rationale: String,
}

/// N0NBH's band conditions (80m-40m, 30m-20m, 17m-15m, 12m-10m by day and night) and the rest it says.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bands {
    pub day: [String; 4],
    pub night: [String; 4],
    pub geomag_field: String,
    pub signal_noise: String,
    /// km/s, -1 not said.
    pub solar_wind: f64,
    pub xray: String,
    pub vhf_aurora: String,
    pub es_north_america: String,
    pub es_europe: String,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Solar {
    pub wwv: Option<Wwv>,
    pub forecast: Option<Forecast>,
    /// The daily indices' latest 10.7 cm flux and sunspot number.
    pub flux: Option<i32>,
    pub sunspots: Option<i32>,
    pub bands: Option<Bands>,
    /// The GOES X-ray flux's latest class ("C1.2").
    pub xray: Option<String>,
    /// When it was fetched (Unix ms), and what failed then.
    pub fetched_ms: i64,
    pub errors: Vec<String>,
}

#[derive(Default)]
pub struct Cache {
    last: tokio::sync::Mutex<Option<(Instant, Arc<String>, Solar)>>,
    /// WWV's bulletin with when it was issued (Unix ms): the one a QSO logged now is given.
    wwv: std::sync::Mutex<Option<(i64, Wwv)>>,
}

/// How far from its bulletin's issue a QSO may start to be given its figures: they are issued every three hours, for the
/// three before; one old by twice that has been missed.
const BEFORE_MS: i64 = 3 * 3_600_000;
const AFTER_MS: i64 = 6 * 3_600_000;

impl Cache {
    /// The figures for a QSO started at `start_ms`, as ADIF has them (SFI, A_INDEX, K_INDEX: whole numbers): none
    /// when those known aren't of its time.
    pub fn figures(&self, start_ms: i64) -> Option<[(&'static str, String); 3]> {
        let known = self.wwv.lock().unwrap_or_else(|e| e.into_inner());
        let (at, w) = known.as_ref()?;
        let fits = (at - BEFORE_MS..=at + AFTER_MS).contains(&start_ms);
        let sane = (0..=400).contains(&w.a) && (0.0..=9.0).contains(&w.k) && (1..=300).contains(&w.sfi);
        (fits && sane).then(|| {
            [("SFI", w.sfi.to_string()), ("A_INDEX", w.a.to_string()), ("K_INDEX", format!("{:.0}", w.k.round()))]
        })
    }
}

/// When a bulletin was issued (":Issued: 2026 Dec 16 1205 UTC"), Unix ms.
pub fn parse_issued(text: &str) -> Option<i64> {
    let m = re(r"(?m)^:Issued:\s+(\d{4})\s+([A-Z][a-z]{2})\s+(\d{1,2})\s+(\d{4})\s+UTC").captures(text)?;
    const MONTHS: &str = "JanFebMarAprMayJunJulAugSepOctNovDec";
    let month = MONTHS.find(&m[2]).filter(|i| i % 3 == 0)? / 3 + 1;
    station::adif::when(&format!("{}{month:02}{:0>2}", &m[1], &m[3]), &m[4])
}

impl Cache {
    /// The 10.7 cm flux as last fetched, if a page has asked (not waited for).
    pub fn flux(&self) -> Option<f64> {
        let last = self.last.try_lock().ok()?;
        let s = &last.as_ref()?.2;
        s.flux.or(s.wwv.as_ref().map(|w| w.sfi)).map(f64::from)
    }
}

fn re(s: &str) -> Regex {
    Regex::new(s).expect("a pattern")
}

/// Whitespace runs as one space, trimmed.
fn simplified(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// WWV's bulletin: the K index (fractional), the A index and the solar flux; none unless all three are there.
pub fn parse_wwv(text: &str) -> Option<Wwv> {
    let k = re(r"K-index.*\bwas\s+(\d+\.?\d*)").captures(text)?[1].parse().ok()?;
    let a = re(r"A-index\s+(\d+)").captures(text)?[1].parse().ok()?;
    let sfi: i32 = re(r"Solar flux\s+(\d+)").captures(text)?[1].parse().ok()?;
    (sfi > 0).then_some(Wwv { k, a, sfi })
}

/// The 3-day forecast (none without a Kp row).
pub fn parse_forecast(text: &str) -> Option<Forecast> {
    let mut f = Forecast::default();
    if let Some(m) = re(r"(?m)^\s+(\w+\s+\d+)\s+(\w+\s+\d+)\s+(\w+\s+\d+)").captures(text) {
        for d in 0..3 {
            f.days[d] = m[d + 1].trim().to_string();
        }
    }
    let mut rows = 0;
    for m in re(r"(?m)^(\d{2}-\d{2}UT)\s+(\d+\.\d+)\s+(\d+\.\d+)\s+(\d+\.\d+)").captures_iter(text).take(8) {
        for d in 0..3 {
            f.kp[d][rows] = m[d + 2].parse().unwrap_or(0.0);
        }
        rows += 1;
    }
    for d in 0..3 {
        f.max_kp[d] = f.kp[d].iter().fold(0.0, |a: f64, &b| a.max(b));
    }
    let three = |pat: &str| -> [i32; 3] {
        re(pat).captures(text).map_or([0; 3], |m| [1, 2, 3].map(|i| m[i].parse().unwrap_or(0)))
    };
    f.r1r2 = three(r"R1-R2\s+(\d+)%\s+(\d+)%\s+(\d+)%");
    f.r3 = three(r"R3 or greater\s+(\d+)%\s+(\d+)%\s+(\d+)%");
    f.s1 = three(r"S1 or greater\s+(\d+)%\s+(\d+)%\s+(\d+)%");
    // The rationales: the geomagnetic section's (A) and the radio blackouts' (C), each its first sentence, across the
    // lines it's wrapped over (whatever it says: a storm expected or none).
    let rationale =
        |part: &str| re(r"(?s)Rationale: (.*?(?:\.|$))").captures(part).map(|m| simplified(&m[1])).unwrap_or_default();
    let a = text.split("B. NOAA").next().unwrap_or(text);
    f.geomag_rationale = rationale(a);
    f.blackout_rationale = text.split_once("C. NOAA").map(|(_, c)| rationale(c)).unwrap_or_default();
    (rows > 0).then_some(f)
}

/// The daily solar indices' last line: its 10.7 cm flux and sunspot number.
pub fn parse_indices(text: &str) -> Option<(i32, i32)> {
    text.lines().filter(|l| !l.trim().is_empty()).rev().filter(|l| !l.starts_with('#') && !l.starts_with(':')).find_map(
        |l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            (f.len() >= 5).then(|| (f[3].parse().unwrap_or(0), f[4].parse().unwrap_or(0)))
        },
    )
}

/// N0NBH's XML: the band conditions, VHF's phenomena and the solar data it adds.
pub fn parse_bands(xml: &str) -> Bands {
    const NAMES: [&str; 4] = ["80m-40m", "30m-20m", "17m-15m", "12m-10m"];
    let mut b = Bands { solar_wind: -1.0, ..Default::default() };
    for m in re(r#"<band name="([^"]+)" time="([^"]+)">([^<]+)</band>"#).captures_iter(xml) {
        if let Some(i) = NAMES.iter().position(|n| *n == &m[1]) {
            let c = m[3].trim().to_string();
            if &m[2] == "day" {
                b.day[i] = c;
            } else {
                b.night[i] = c;
            }
        }
    }
    for m in re(r#"<phenomenon name="([^"]+)" location="([^"]+)">([^<]+)</phenomenon>"#).captures_iter(xml) {
        let c = m[3].trim().to_string();
        match (&m[1], &m[2]) {
            ("vhf-aurora", _) => b.vhf_aurora = c,
            ("E-Skip", "north_america") => b.es_north_america = c,
            ("E-Skip", "europe") => b.es_europe = c,
            _ => {}
        }
    }
    let tag = |t: &str| re(&format!("<{t}>([^<]+)</{t}>")).captures(xml).map(|m| m[1].trim().to_string());
    b.geomag_field = tag("geomagfield").unwrap_or_default();
    b.signal_noise = tag("signalnoise").unwrap_or_default();
    if let Some(w) = tag("solarwind") {
        b.solar_wind = w.parse().unwrap_or(0.0);
    }
    b.xray = tag("xray").unwrap_or_default();
    b
}

/// A flux (W/m²) as its flare class: A 1e-8, B 1e-7, C 1e-6, M 1e-5, X 1e-4 ("C2.3").
pub fn xray_class(flux: f64) -> String {
    let exp = flux.log10().floor() as i32;
    let mantissa = flux / 10f64.powi(exp);
    const CLASSES: [char; 9] = ['?', '?', '?', '?', 'X', 'M', 'C', 'B', 'A'];
    let cls = usize::try_from(-exp).ok().and_then(|i| CLASSES.get(i)).copied().unwrap_or('?');
    format!("{cls}{mantissa:.1}")
}

/// The GOES X-ray flux's latest reading in the long channel (0.1-0.8 nm), as its class.
pub fn parse_xray(json: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let r = v.as_array()?.iter().rev().find(|o| o["energy"] == "0.1-0.8nm")?;
    let flux = r["flux"].as_f64()?;
    (flux > 0.0).then(|| xray_class(flux))
}

fn get(agent: &ureq::Agent, url: &str) -> Result<String, String> {
    let mut r = agent.get(url).call().map_err(|e| e.to_string())?;
    r.body_mut().with_config().limit(4 << 20).read_to_string().map_err(|e| e.to_string())
}

/// Everything fetched again (in parallel), each source that fails keeping `old`'s.
fn fetch(old: &Solar) -> (Solar, Option<(i64, Wwv)>) {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(15)))
        .user_agent(concat!("hl2trx/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    let got: Vec<Result<String, String>> = std::thread::scope(|s| {
        let hs: Vec<_> =
            [WWV, FORECAST, INDICES, BANDS, XRAY].map(|u| (u, s.spawn(|| get(&agent, u)))).into_iter().collect();
        hs.into_iter()
            .map(|(u, h)| h.join().unwrap_or_else(|_| Err("failed".into())).map_err(|e| format!("{u}: {e}")))
            .collect()
    });
    let mut out = Solar {
        fetched_ms: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as i64),
        ..Default::default()
    };
    let mut text = |i: usize| match &got[i] {
        Ok(t) => Some(t.clone()),
        Err(e) => {
            out.errors.push(e.clone());
            None
        }
    };
    let (wwv, forecast, indices, bands, xray) = (text(0), text(1), text(2), text(3), text(4));
    let issued = wwv.as_deref().and_then(|t| Some((parse_issued(t)?, parse_wwv(t)?)));
    out.wwv = wwv.as_deref().and_then(parse_wwv).or_else(|| old.wwv.clone());
    out.forecast = forecast.as_deref().and_then(parse_forecast).or_else(|| old.forecast.clone());
    match indices.as_deref().and_then(parse_indices) {
        Some((f, s)) => (out.flux, out.sunspots) = (Some(f), Some(s)),
        None => (out.flux, out.sunspots) = (old.flux, old.sunspots),
    }
    out.bands = bands.as_deref().map(parse_bands).or_else(|| old.bands.clone());
    out.xray = xray.as_deref().and_then(parse_xray).or_else(|| old.xray.clone());
    (out, issued)
}

/// What's known, as JSON, fetched again when it's 30 minutes old.
async fn known(app: &App) -> Result<Arc<String>, String> {
    let mut last = app.solar.last.lock().await;
    if let Some((at, body, _)) = last.as_ref()
        && at.elapsed() < EVERY
    {
        return Ok(body.clone());
    }
    let old = last.as_ref().map(|l| l.2.clone()).unwrap_or_default();
    let (new, issued) = tokio::task::spawn_blocking(move || fetch(&old)).await.map_err(|e| e.to_string())?;
    for e in &new.errors {
        tracing::info!("space weather: {e}");
    }
    if issued.is_some() {
        *app.solar.wwv.lock().unwrap_or_else(|e| e.into_inner()) = issued;
    }
    let body = Arc::new(serde_json::to_string(&new).unwrap_or_else(|_| "{}".into()));
    // (nothing at all: asked again sooner, in 2 minutes)
    let at = if new.wwv.is_none() && new.forecast.is_none() && new.bands.is_none() {
        Instant::now() - EVERY + Duration::from_secs(120)
    } else {
        Instant::now()
    };
    *last = Some((at, body.clone(), new));
    Ok(body)
}

/// GET /api/solar
pub async fn solar(State(app): State<Arc<App>>) -> Response {
    match known(&app).await {
        Ok(body) => json(body.as_str().to_owned()),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
    }
}

/// Kept current while any page is open, for the QSOs they log.
pub fn start(app: Arc<App>) {
    tokio::spawn(async move {
        let mut stopping = app.stopping.clone();
        loop {
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(60)) => {}
                r = stopping.changed() => if r.is_err() || *stopping.borrow() { break },
            }
            if app.log.watched() {
                let _ = known(&app).await;
            }
        }
    });
}

fn json(body: String) -> Response {
    ([(axum::http::header::CONTENT_TYPE, "application/json")], body).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    const WWV_TXT: &str = ":Product: Geophysical Alert Message wwv.txt
:Issued: 2026 Dec 16 1205 UTC
# Prepared by the US Dept. of Commerce, NOAA, Space Weather Prediction Center
#
#          Geophysical Alert Message
#
Solar-terrestrial indices for 15 December follow.
Solar flux 152 and estimated planetary A-index 8.
The estimated planetary K-index at 1200 UTC on 16 December was 2.33.

No space weather storms were observed for the past 24 hours.
";

    const FORECAST_TXT: &str = ":Product: 3-Day Forecast
:Issued: 2026 Dec 16 1230 UTC
A. NOAA Geomagnetic Activity Observation and Forecast

NOAA Kp index breakdown Dec 16-Dec 18 2026

             Dec 16       Dec 17       Dec 18
00-03UT       2.33         3.00         2.00
03-06UT       1.67         3.67         1.67
06-09UT       1.33         4.00         1.33
09-12UT       1.67         3.33         1.33
12-15UT       2.00         2.67         1.67
15-18UT       2.33         2.33         2.00
18-21UT       2.67         2.67         2.33
21-00UT       3.00         2.33         2.33

Rationale: No G1 (Minor) or greater geomagnetic storms are expected.  No
significant transient or recurrent solar wind features are forecast.

B. NOAA Solar Radiation Activity Observation and Forecast

              Dec 16  Dec 17  Dec 18
S1 or greater    1%      1%      1%

C. NOAA Radio Blackout Activity and Forecast

              Dec 16        Dec 17        Dec 18
R1-R2           35%           35%           30%
R3 or greater    5%            5%            5%

Rationale: There is a chance for R1-R2 (Minor-Moderate) radio blackouts
over the next three days.
";

    #[test]
    fn wwv_bulletin() {
        assert_eq!(parse_wwv(WWV_TXT), Some(Wwv { k: 2.33, a: 8, sfi: 152 }));
        // (all three or nothing)
        assert_eq!(parse_wwv("Solar flux 152 and estimated planetary A-index 8."), None);
        assert_eq!(parse_wwv(&WWV_TXT.replace("2.33.", "3.")).unwrap().k, 3.0);
    }

    #[test]
    fn a_qso_gets_the_figures_of_its_time_only() {
        let at = parse_issued(WWV_TXT).unwrap();
        assert_eq!(station::adif::date_time(at), ("20261216".into(), "120500".into()));
        for bad in [
            "",
            ":Issued: today",
            ":Issued: 2026 Xyz 16 1205 UTC",
            ":Issued: 2026 anF 16 1205 UTC",
            ":Issued: 2026 Dec 46 1205 UTC",
        ] {
            assert_eq!(parse_issued(bad), None, "{bad}");
        }
        let c = Cache::default();
        assert_eq!(c.figures(at), None, "none known yet");
        let set = |w: Wwv| *c.wwv.lock().unwrap() = Some((at, w));
        set(parse_wwv(WWV_TXT).unwrap());
        let h = 3_600_000;
        let want = [("SFI", "152".to_string()), ("A_INDEX", "8".into()), ("K_INDEX", "2".into())];
        for t in [at, at + 6 * h, at - 3 * h] {
            assert_eq!(c.figures(t), Some(want.clone()));
        }
        assert_eq!(c.figures(at + 6 * h + 1), None, "stale");
        assert_eq!(c.figures(at - 3 * h - 1), None, "a QSO from before them, entered late");
        set(Wwv { k: 4.67, a: 40, sfi: 210 });
        assert_eq!(c.figures(at).unwrap()[2].1, "5");
        for w in [Wwv { k: 12.0, a: 8, sfi: 150 }, Wwv { k: 2.0, a: -1, sfi: 150 }, Wwv { k: 2.0, a: 8, sfi: 900 }] {
            set(w);
            assert_eq!(c.figures(at), None, "not what ADIF's fields hold");
        }
    }

    #[test]
    fn three_day_forecast() {
        let f = parse_forecast(FORECAST_TXT).unwrap();
        assert_eq!(f.days, ["Dec 16", "Dec 17", "Dec 18"]);
        assert_eq!(f.kp[0], [2.33, 1.67, 1.33, 1.67, 2.0, 2.33, 2.67, 3.0]);
        assert_eq!(f.kp[1][2], 4.0);
        assert_eq!(f.max_kp, [3.0, 4.0, 2.33]);
        assert_eq!((f.r1r2, f.r3, f.s1), ([35, 35, 30], [5, 5, 5], [1, 1, 1]));
        assert_eq!(f.geomag_rationale, "No G1 (Minor) or greater geomagnetic storms are expected.");
        assert_eq!(
            f.blackout_rationale,
            "There is a chance for R1-R2 (Minor-Moderate) radio blackouts over the next three days."
        );
        assert_eq!(parse_forecast("nothing here"), None);
        // (a storm expected, and no blackouts: said as they are)
        let g = FORECAST_TXT
            .replace(
                "Rationale: No G1 (Minor) or greater geomagnetic storms are expected.",
                "Rationale: G1 (Minor) storms are likely on 17 Dec\ndue to CME effects.",
            )
            .replace(
                "Rationale: There is a chance for R1-R2 (Minor-Moderate) radio blackouts\nover the next three days.",
                "Rationale: No R1 (Minor) or greater radio blackouts are expected. No\nsignificant flare activity.",
            );
        let f = parse_forecast(&g).unwrap();
        assert_eq!(f.geomag_rationale, "G1 (Minor) storms are likely on 17 Dec due to CME effects.");
        assert_eq!(f.blackout_rationale, "No R1 (Minor) or greater radio blackouts are expected.");
    }

    #[test]
    fn daily_indices() {
        let t = ":Product: Daily Solar Data            DSD.txt
#  Last 30 Days Daily Solar Data
#
2026 12 14   148     95     540      1    B5.1   3  0  0  0  0  0  0
2026 12 15   152    103     610      2    B6.0   5  1  0  0  0  0  0

";
        assert_eq!(parse_indices(t), Some((152, 103)));
        assert_eq!(parse_indices("# only\n:comments\n"), None);
    }

    #[test]
    fn band_conditions() {
        let xml = r#"<solar><solardata><solarwind>412.5</solarwind><xray>B6.2</xray><geomagfield>QUIET</geomagfield><signalnoise>S1-S2</signalnoise>
<calculatedconditions><band name="80m-40m" time="day">Fair</band><band name="30m-20m" time="day">Good</band><band name="17m-15m" time="day">Good</band><band name="12m-10m" time="day">Fair</band>
<band name="80m-40m" time="night">Good</band><band name="30m-20m" time="night">Good</band><band name="17m-15m" time="night">Fair</band><band name="12m-10m" time="night">Poor</band></calculatedconditions>
<calculatedvhfconditions><phenomenon name="vhf-aurora" location="northern_hemi">Band Closed</phenomenon><phenomenon name="E-Skip" location="europe">Band Open</phenomenon><phenomenon name="E-Skip" location="north_america">Band Closed</phenomenon></calculatedvhfconditions></solardata></solar>"#;
        let b = parse_bands(xml);
        assert_eq!(b.day, ["Fair", "Good", "Good", "Fair"]);
        assert_eq!(b.night, ["Good", "Good", "Fair", "Poor"]);
        assert_eq!(
            (b.solar_wind, b.xray.as_str(), b.geomag_field.as_str(), b.signal_noise.as_str()),
            (412.5, "B6.2", "QUIET", "S1-S2")
        );
        assert_eq!(
            (b.vhf_aurora.as_str(), b.es_europe.as_str(), b.es_north_america.as_str()),
            ("Band Closed", "Band Open", "Band Closed")
        );
        assert_eq!(parse_bands("").solar_wind, -1.0);
    }

    #[test]
    fn xray_flux() {
        assert_eq!(xray_class(2.3e-6), "C2.3");
        assert_eq!(xray_class(1.0e-4), "X1.0");
        assert_eq!(xray_class(5.5e-5), "M5.5");
        assert_eq!(xray_class(4.9e-7), "B4.9");
        assert_eq!(xray_class(3.0e-8), "A3.0");
        assert_eq!(xray_class(3.0e-10), "?3.0");
        let j = r#"[{"time_tag":"a","energy":"0.1-0.8nm","flux":1.2e-6},{"time_tag":"a","energy":"0.05-0.4nm","flux":1e-9},{"time_tag":"b","energy":"0.1-0.8nm","flux":7.1e-7},{"time_tag":"b","energy":"0.05-0.4nm","flux":2e-9}]"#;
        assert_eq!(parse_xray(j).as_deref(), Some("B7.1"));
        assert_eq!(parse_xray(r#"[{"energy":"0.1-0.8nm","flux":0}]"#), None);
        assert_eq!(parse_xray("not json"), None);
    }
}
