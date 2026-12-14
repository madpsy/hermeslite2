//! The TX log: each over a session sends, kept in the database with its readings (the engine's `OverRecord`), the
//! station it went out as (the page's call and locator then) and the radio (its MAC, address and name then).
//!
//! Every page of a session hears each over of its radio and logs it: one row, whichever page writes it first (the
//! session, radio and key-down time are its identity). A saved session's log is under its id, so it follows a
//! rename and goes with the session; an unsaved page's is under its own name.

use crate::App;
use engine::tx::{OverRecord, SPEC_HZ};
use station::db::{TxFilter, TxLogRow};
use wire::Message as _;
use wire::pb;

/// Whose log: a saved session's id, else the page's own name.
pub fn key(app: &App, user: &str) -> String {
    app.station.db().session_id(user).unwrap_or_else(|| user.to_string())
}

/// The radio an over went out on.
pub struct Radio {
    pub mac: String,
    pub address: String,
    pub name: String,
}

/// The over as the log keeps it (its id 0 until kept).
pub fn over(rec: &OverRecord, radio: &Radio, call: &str, locator: &str, session: &str) -> pb::TxOver {
    let s = &rec.series;
    let col = |f: fn(&engine::tx::OverBin) -> f32| s.iter().map(f).collect::<Vec<f32>>();
    pb::TxOver {
        id: 0,
        start_ms: rec.start_ms,
        duration_s: rec.duration_s,
        radio: radio.mac.clone(),
        radio_address: radio.address.clone(),
        radio_name: radio.name.clone(),
        amp: rec.amp.clone(),
        drive_w: rec.drive_w,
        amp_temp_c: rec.amp_temp_c,
        freq_hz: rec.freq_hz,
        band: engine::oc::band_name(rec.freq_hz).to_string(),
        mode: rec.mode.clone(),
        label: rec.label.clone(),
        text: rec.text.clone(),
        result: rec.result.clone(),
        cut: rec.cut,
        faults: rec.faults.clone(),
        drive4: rec.drive4 as u32,
        drive_db: rec.drive_db,
        level_db: rec.level_db,
        ps: rec.ps,
        peak_w: rec.peak_w,
        avg_w: rec.avg_w,
        rev_w: rec.rev_w,
        swr_max: rec.swr_max,
        swr_avg: rec.swr_avg,
        backoff_db: rec.backoff_db,
        temp_c: rec.temp_c,
        current_a: rec.current_a,
        mic_min: rec.mic_min,
        mic_avg: rec.mic_avg,
        mic_max: rec.mic_max,
        out_dbfs: rec.out_dbfs,
        alc_db: rec.alc_db,
        session: session.to_string(),
        call: call.to_string(),
        locator: locator.to_string(),
        step_ms: rec.step_ms,
        s_fwd_w: col(|b| b.fwd_w),
        s_fwd_avg_w: col(|b| b.fwd_avg_w),
        s_rev_w: col(|b| b.rev_w),
        s_swr: col(|b| b.swr),
        s_current_a: col(|b| b.current_a),
        s_temp_c: col(|b| b.temp_c),
        s_amp_temp_c: if rec.amp_temp_c > 0.0 { col(|b| b.amp_temp_c) } else { vec![] },
        s_backoff_db: col(|b| b.backoff_db),
        s_out_dbfs: col(|b| b.out_dbfs),
        s_mic_dbfs: col(|b| b.mic_dbfs),
        s_alc_db: col(|b| b.alc_db),
        spectrum: rec.spectrum.clone(),
        spectrum_hz: if rec.spectrum.is_empty() { 0.0 } else { SPEC_HZ },
    }
}

/// Keep `o` in its session's log; it with its id (0: the database refused it, as logged).
pub fn keep(app: &App, mut o: pb::TxOver) -> pb::TxOver {
    let row = TxLogRow {
        id: 0,
        session: o.session.clone(),
        mac: o.radio.clone(),
        start_ms: o.start_ms,
        duration_s: o.duration_s as f64,
        freq_hz: o.freq_hz,
        band: o.band.clone(),
        mode: o.mode.clone(),
        label: o.label.clone(),
        text: o.text.clone(),
        result: o.result.clone(),
        cut: o.cut,
        peak_w: o.peak_w as f64,
        swr_max: o.swr_max as f64,
        data: o.encode_to_vec(),
        call: o.call.clone(),
        locator: o.locator.clone(),
        address: o.radio_address.clone(),
        radio_name: o.radio_name.clone(),
    };
    o.id = app.station.db().put_tx_over(&row).unwrap_or(0) as u64;
    o
}

/// A row as the over it keeps (`whole`: with its steps and spectrum; a page's rows are without).
fn from_row(r: TxLogRow, whole: bool) -> pb::TxOver {
    let mut o = pb::TxOver::decode(r.data.as_slice()).unwrap_or_default();
    o.id = r.id as u64;
    // (the columns are the record's: a call filled in after it was first kept is there)
    if o.call.is_empty() {
        (o.call, o.locator) = (r.call, r.locator);
    }
    if !whole {
        for v in [
            &mut o.s_fwd_w,
            &mut o.s_fwd_avg_w,
            &mut o.s_rev_w,
            &mut o.s_swr,
            &mut o.s_current_a,
            &mut o.s_temp_c,
            &mut o.s_amp_temp_c,
            &mut o.s_backoff_db,
            &mut o.s_out_dbfs,
            &mut o.s_mic_dbfs,
            &mut o.s_alc_db,
            &mut o.spectrum,
        ] {
            *v = Vec::new();
        }
    }
    o
}

pub fn history(app: &App, session: &str, q: &pb::TxHistory) -> pb::TxHistoryPage {
    let f = TxFilter {
        search: q.search.chars().take(100).collect(),
        mode: q.mode.clone(),
        band: q.band.clone(),
        radio: q.radio.clone(),
        from_ms: q.from_ms,
        to_ms: q.to_ms,
        cut_only: q.cut_only,
        sort: q.sort.clone(),
        ascending: q.ascending,
        offset: q.offset,
        limit: q.limit,
    };
    let p = app.station.db().tx_history(session, &f);
    pb::TxHistoryPage {
        overs: p.rows.into_iter().map(|r| from_row(r, false)).collect(),
        total: p.total,
        offset: q.offset,
        total_s: p.total_s as f32,
        swr_max: p.swr_max as f32,
        peak_w: p.peak_w as f32,
        modes: p.modes,
        bands: p.bands,
        radios: p.radios,
        all: p.all,
        radio_names: p.radio_names,
    }
}

/// One over in full (None: not this session's).
pub fn get(app: &App, session: &str, id: u64) -> Option<pb::TxOver> {
    app.station.db().tx_over(session, id as i64).map(|r| from_row(r, true))
}

pub fn delete(app: &App, session: &str, d: &pb::TxHistoryDelete) -> usize {
    let ids: Vec<i64> = d.ids.iter().map(|&i| i as i64).collect();
    app.station.db().delete_tx(session, &ids, d.all)
}

/// The live as-sent spectrum for the status: a byte a point, (dB + 120) × 2.
pub fn spectrum_bytes(v: &[f32]) -> Vec<u8> {
    v.iter().map(|d| ((d + 120.0) * 2.0).round().clamp(0.0, 255.0) as u8).collect()
}
