//! Bulk changes, undo, the deleted QSOs and duplicates: each on its own, then long random runs of all of them by two
//! pages and an upload worker, held after every step against a plain model of what the log should be.

use super::*;
use crate::upload::{Job, qsl_id};

fn f(p: &[(&str, &str)]) -> Fields {
    p.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

fn qso(call: &str, time: &str) -> Fields {
    f(&[
        ("CALL", call),
        ("QSO_DATE", "20261211"),
        ("TIME_ON", time),
        ("BAND", "20m"),
        ("MODE", "CW"),
        ("FREQ", "14.025"),
    ])
}

fn book(d: &Db, name: &str, call: &str) -> i64 {
    d.logbook_create(&Logbook { name: name.into(), station_call: call.into(), ..Default::default() }).unwrap()
}

fn on(d: &Db, b: i64, service: &str, delay: i64) {
    let acc = d.log_account_create(service, "M9PSY", "", &Map::new()).unwrap();
    let m = json!({ "enabled": true, "delay_s": delay, "account": acc });
    d.log_service_save(b, service, m.as_object().unwrap()).unwrap();
}

/// The services with a logbook of their own (the rest are the operator's other loggers).
const FOUR: &[&str] = &["qrz", "clublog", "eqsl", "lotw"];

/// A log with two books of one callsign, the first sending to every service at once.
fn setup() -> (Db, i64, i64) {
    let d = Db::memory();
    let (a, b) = (book(&d, "Main", "M9PSY"), book(&d, "Other", "M9PSY"));
    for s in FOUR {
        on(&d, a, s, 0);
    }
    (d, a, b)
}

fn ids(v: &[i64]) -> Select {
    Select::Ids { ids: v.to_vec() }
}

fn set(p: &[(&str, &str)]) -> Action {
    Action::Set { set: f(p), only_empty: false }
}

/// Looked at, then done, as a page does.
fn go(d: &Db, sel: &Select, a: &Action) -> Outcome {
    let look = d.log_batch(sel, a, None, true).unwrap();
    let did = d.log_batch(sel, a, Some(&look.stamp), false).unwrap();
    assert_eq!((look.changed, look.skipped, look.same), (did.changed, did.skipped, did.same), "as it said it would");
    assert_eq!(look.uploads, did.uploads, "as it said it would");
    did
}

/// The fields of a QSO that are the operator's (not the uploader's).
fn own(x: &Fields) -> Fields {
    x.iter().filter(|(k, _)| !upload::owned(k)).map(|(k, v)| (k.clone(), v.clone())).collect()
}

/// The services, as they behave: what each has.
#[derive(Default)]
struct World {
    next: usize,
    /// logid: the fields.
    qrz: BTreeMap<String, Fields>,
    /// Found by call, time and band.
    clublog: BTreeMap<String, Fields>,
    /// Every QSO ever sent (which, and as what): they keep them all.
    lotw: Vec<(i64, String)>,
    eqsl: Vec<(i64, String)>,
    /// The other loggers: the QSOs each was sent.
    once: BTreeMap<String, HashSet<i64>>,
}

impl World {
    fn place(x: &Value) -> String {
        let g = |k: &str| x[k].as_str().unwrap_or("").to_string();
        format!("{} {} {} {}", g("call"), g("qso_date"), g("time_on").get(..4).unwrap_or(""), g("band"))
    }

    /// A piece of the queue done there: the entry it answers with.
    fn take(&mut self, j: &Job) -> Sync {
        if std::env::var("HL2TRX_LOG_TRACE").is_ok_and(|s| s == j.service) {
            println!(
                "TAKE {} {:?} {} {} {}",
                j.kind,
                j.qso,
                j.data["qso"],
                Self::place(if j.kind == "delete" { &j.data["sent"] } else { &j.sent }),
                place(&j.fields).map_or("".into(), |p| format!("{} {:?}", p.0, adif::date_time(p.1 * 60_000)))
            );
        }
        if j.kind == "delete" {
            let was = &j.data["sent"];
            match j.service.as_str() {
                "qrz" => assert!(
                    self.qrz.remove(was["logid"].as_str().unwrap()).is_some(),
                    "deleted there twice: {:?}",
                    j.data
                ),
                // (one that isn't there is no matter: another at its minute may have been moved from there)
                "clublog" => drop(self.clublog.remove(&Self::place(was))),
                s => panic!("{s} can't delete"),
            }
            return Map::new();
        }
        let g = |k: &str| j.fields.get(k).cloned().unwrap_or_default();
        let e = match j.service.as_str() {
            "qrz" => {
                let id = match j.sent["logid"].as_str() {
                    Some(i) => i.to_string(),
                    None => {
                        self.next += 1;
                        format!("L{}", self.next)
                    }
                };
                self.qrz.insert(id.clone(), own(&j.fields));
                json!({ "logid": id })
            }
            "clublog" => {
                if j.sent.is_object() {
                    self.clublog.remove(&Self::place(&j.sent));
                }
                let e = json!({ "call": g("CALL"), "qso_date": g("QSO_DATE"), "time_on": g("TIME_ON"), "band": g("BAND"),
                    "station_call": g("STATION_CALLSIGN") });
                self.clublog.insert(Self::place(&e), own(&j.fields));
                e
            }
            s if !FOUR.contains(&s) => {
                let id = j.qso.unwrap();
                assert!(
                    self.once.entry(s.into()).or_default().insert(id),
                    "{s} was sent QSO {id} twice: {:?}",
                    j.fields
                );
                json!({})
            }
            s => {
                let v = if s == "lotw" { &mut self.lotw } else { &mut self.eqsl };
                // (a copy edited to what the other was once is the one way to send it twice: not looked for, they take
                // it for the one they have)
                let id = (j.qso.unwrap(), qsl_id(&j.fields));
                assert!(!v.contains(&id), "{s} was sent a QSO it has: {:?} {:?}", j.qso, j.fields);
                v.push(id);
                json!({})
            }
        };
        e.as_object().cloned().unwrap()
    }

    /// All that's queued sent.
    fn run(&mut self, d: &Db) -> usize {
        let mut n = 0;
        loop {
            // (by number, not by the millisecond: a run goes the same way each time)
            let Some(j) = d.log_jobs_due(i64::MAX, 5000).into_iter().min_by_key(|j| j.id) else { return n };
            assert!(!upload::one_way(&j.service) || d.log_job_begin(&j));
            let e = self.take(&j);
            d.log_job_done(&j, &j.fields, e);
            n += 1;
            assert!(n < 10_000, "the queue never ends");
        }
    }
}

fn status(d: &Db, id: i64, k: &str) -> String {
    d.qso(id).unwrap().fields.get(k).cloned().unwrap_or_default()
}

#[test]
fn a_field_set_on_many_says_first_what_it_will_do_and_undoes() {
    let (d, a, _) = setup();
    let mut w = World::default();
    let one = d.qso_add(a, &qso("G4ABC", "120000")).unwrap().id;
    let two = d.qso_add(a, &qso("K1ABC", "121000")).unwrap().id;
    let three = d
        .qso_add(a, &{
            let mut q = qso("JA1ABC", "122000");
            q.insert("TX_PWR".into(), "5".into());
            q
        })
        .unwrap()
        .id;
    w.run(&d);
    let all = Select::Matching { book: a, q: String::new(), filter: Filter::default(), except: vec![] };
    let before: Vec<QsoRow> = d.qsos(a, "", 10, None);
    let look = d.log_batch(&all, &set(&[("TX_PWR", "5")]), None, true).unwrap();
    assert_eq!((look.asked, look.changed, look.same, look.batch), (3, 2, 1, None));
    assert_eq!(look.sample[0].qso, "K1ABC 20m CW");
    assert_eq!((&look.sample[0].was["TX_PWR"], &look.sample[0].is["TX_PWR"]), (&None, &Some("5".to_string())));
    // (QRZ.com and Club Log are sent it again; LoTW and eQSL don't know a QSO by its power)
    assert_eq!(
        serde_json::to_value(&look.uploads).unwrap(),
        json!({ "qrz": { "replace": 2 }, "clublog": { "replace": 2 } })
    );
    assert_eq!(d.qsos(a, "", 10, None), before, "looking changes nothing");
    assert!(d.log_jobs_due(i64::MAX, 10).is_empty());
    assert!(d.log_history(10).is_empty());

    let did = d.log_batch(&all, &set(&[("TX_PWR", "5")]), Some(&look.stamp), false).unwrap();
    assert_eq!(did.what, "TX_PWR set to 5 on 2 QSOs");
    assert_eq!(status(&d, one, "TX_PWR"), "5");
    // undone before it went: nothing goes
    let u = d.log_undo(did.batch.unwrap()).unwrap();
    assert_eq!((u.undone, u.refused), (2, 0));
    assert!(d.log_jobs_due(i64::MAX, 10).is_empty(), "the services have it as it is");
    assert_eq!(status(&d, one, "QRZCOM_QSO_UPLOAD_STATUS"), "Y");
    assert_eq!(own(&d.qso(two).unwrap().fields), own(&before.iter().find(|q| q.id == two).unwrap().fields));
    assert_eq!(d.log_undo(did.batch.unwrap()).unwrap_err(), "undone already");
    assert_eq!(d.log_history(10)[0].left, 0);
    // undone after it went: sent in its place, and none twice
    let did = go(&d, &all, &set(&[("TX_PWR", "50")]));
    assert_eq!(w.run(&d), 6);
    d.log_undo(did.batch.unwrap()).unwrap();
    assert_eq!(w.run(&d), 6);
    assert_eq!((w.qrz.len(), w.clublog.len(), w.lotw.len(), w.eqsl.len()), (3, 3, 3, 3));
    assert_eq!(status(&d, three, "TX_PWR"), "5");
}

#[test]
fn what_lotw_knows_a_qso_by_goes_again_only_if_it_hasnt_it() {
    let (d, a, _) = setup();
    let mut w = World::default();
    let id = d.qso_add(a, &qso("G4ABC", "120000")).unwrap().id;
    w.run(&d);
    let day = status(&d, id, "LOTW_QSLSDATE");
    let look = d.log_batch(&ids(&[id]), &set(&[("MODE", "FT4")]), None, true).unwrap();
    assert_eq!(look.uploads["lotw"]["again"], 1);
    assert_eq!(look.uploads["qrz"]["replace"], 1);
    let did = go(&d, &ids(&[id]), &set(&[("MODE", "FT4")]));
    let q = d.qso(id).unwrap().fields;
    assert_eq!((q["MODE"].as_str(), q["SUBMODE"].as_str(), q["LOTW_QSL_SENT"].as_str()), ("MFSK", "FT4", "N"));
    // before it goes: put back, nothing is sent
    d.log_undo(did.batch.unwrap()).unwrap();
    assert_eq!((status(&d, id, "LOTW_QSL_SENT"), status(&d, id, "LOTW_QSLSDATE")), ("Y".into(), day.clone()));
    assert_eq!(w.run(&d), 0);
    // after it went: LoTW has both, is sent neither again, and the QSO says it keeps another
    let did = go(&d, &ids(&[id]), &set(&[("MODE", "FT4")]));
    w.run(&d);
    assert_eq!(w.lotw.len(), 2);
    d.log_undo(did.batch.unwrap()).unwrap();
    w.run(&d);
    assert_eq!(w.lotw.len(), 2, "World refuses one it has");
    assert_eq!(status(&d, id, "LOTW_QSL_SENT"), "Y");
    assert_eq!(d.qso(id).unwrap().up["lotw"]["state"], "changed");
    // and done again: it has that too
    go(&d, &ids(&[id]), &set(&[("MODE", "FT4")]));
    w.run(&d);
    assert_eq!(w.lotw.len(), 2);
}

#[test]
fn a_set_keeps_what_goes_together_together() {
    let (d, a, _) = setup();
    let q = |more: &[(&str, &str)]| {
        let mut x = qso("G4ABC", "235900");
        x.extend(f(more));
        d.qso_add(a, &x).unwrap().id
    };
    let one = q(&[("QSO_DATE_OFF", "20261212"), ("TIME_OFF", "000100"), ("SUBMODE", "PCW")]);
    go(&d, &ids(&[one]), &set(&[("QSO_DATE", "20261231"), ("FREQ", "7.030")]));
    let x = d.qso(one).unwrap().fields;
    assert_eq!((x["QSO_DATE_OFF"].as_str(), x["BAND"].as_str()), ("20270101", "40m"));
    go(&d, &ids(&[one]), &set(&[("MODE", "usb")]));
    let x = d.qso(one).unwrap().fields;
    assert_eq!((x["MODE"].as_str(), x["SUBMODE"].as_str()), ("SSB", "USB"));
    // a band its frequency isn't in: refused, with which QSO and why, and none of the others done
    let two = d
        .qso_add(
            a,
            &f(&[("CALL", "K1ABC"), ("QSO_DATE", "20261211"), ("TIME_ON", "1300"), ("BAND", "20m"), ("MODE", "CW")]),
        )
        .unwrap()
        .id;
    let look = d.log_batch(&ids(&[one, two]), &set(&[("BAND", "15m")]), None, true).unwrap();
    assert_eq!((look.changed, look.refused), (1, 1));
    assert_eq!(look.problems[0].why, "its frequency, 7.030 MHz, is in 40m: set FREQ instead");
    let e = d.log_batch(&ids(&[one, two]), &set(&[("BAND", "15m")]), Some(&look.stamp), false).unwrap_err();
    assert!(e.starts_with("nothing was changed: 1 QSO can't be. G4ABC"), "{e}");
    assert_eq!(status(&d, two, "BAND"), "20m");
    // only where there's none, taken off, and what can't be set
    go(&d, &ids(&[one, two]), &set(&[("NAME", "Bob")]));
    let look = d
        .log_batch(&ids(&[one, two]), &Action::Set { set: f(&[("NAME", "Al")]), only_empty: true }, None, true)
        .unwrap();
    assert_eq!((look.changed, look.same), (0, 2));
    go(&d, &ids(&[one]), &set(&[("NAME", "")]));
    assert_eq!(status(&d, one, "NAME"), "");
    for (k, v) in
        [("CALL", ""), ("QSO_DATE", "2026"), ("FREQ", "20m"), ("STATION_CALLSIGN", "G1XYZ"), ("BAD NAME", "x")]
    {
        let r = d.log_batch(&ids(&[one]), &set(&[(k, v)]), None, true).unwrap();
        assert_eq!(r.refused, 1, "{k}={v}");
    }
    assert!(d.log_batch(&ids(&[one]), &set(&[("LOTW_QSL_SENT", "Y")]), None, true).unwrap_err().contains("own"));
}

#[test]
fn a_batch_is_refused_once_the_log_has_moved_on() {
    let (d, a, _) = setup();
    let one = d.qso_add(a, &qso("G4ABC", "120000")).unwrap();
    let all = Select::Matching { book: a, q: String::new(), filter: Filter::default(), except: vec![] };
    let look = d.log_batch(&all, &Action::Delete, None, true).unwrap();
    // (another page logs one more, or edits one: they aren't deleted unseen)
    let two = d.qso_add(a, &qso("K1ABC", "121000")).unwrap();
    assert_eq!(d.log_batch(&all, &Action::Delete, Some(&look.stamp), false).unwrap_err(), MOVED_ON);
    let look = d.log_batch(&ids(&[one.id, two.id]), &Action::Delete, None, true).unwrap();
    let mut x = two.fields.clone();
    x.insert("NAME".into(), "Ann".into());
    d.qso_update(two.id, None, &x, None).unwrap();
    assert_eq!(d.log_batch(&ids(&[one.id, two.id]), &Action::Delete, Some(&look.stamp), false).unwrap_err(), MOVED_ON);
    d.qso_delete(one.id).unwrap();
    assert_eq!(d.log_batch(&ids(&[one.id, two.id]), &Action::Delete, None, true).unwrap_err(), MOVED_ON);
    assert_eq!(d.qsos(a, "", 10, None).len(), 1);
}

#[test]
fn moved_and_copied_ones_are_never_doubled_nor_sent_again() {
    let (d, a, b) = setup();
    for s in SERVICES {
        on(&d, b, s, 0);
    }
    let mut w = World::default();
    let one = d.qso_add(a, &qso("G4ABC", "120000")).unwrap().id;
    let two = d.qso_add(a, &qso("K1ABC", "121000")).unwrap().id;
    w.run(&d);
    let three = d.qso_add(a, &qso("JA1ABC", "122000")).unwrap().id; // (still to go)
    let c = go(&d, &ids(&[one, three]), &Action::Copy { to: b });
    assert_eq!(c.what, "2 QSOs copied to Other");
    assert_eq!((d.qsos(a, "", 10, None).len(), d.qsos(b, "", 10, None).len()), (3, 2));
    let m = go(&d, &ids(&[one, two, three]), &Action::Move { to: b });
    assert_eq!((m.changed, m.skipped, m.what.as_str()), (1, 2, "1 QSO moved from Main to Other"));
    assert_eq!(m.skips[0].why, "already in Other");
    assert_eq!(d.qso(two).unwrap().book, b);
    assert_eq!(w.run(&d), 4, "only the one not yet sent, once to each");
    // back again
    assert_eq!(d.log_undo(m.batch.unwrap()).unwrap().undone, 1);
    assert_eq!(d.qso(two).unwrap().book, a);
    assert_eq!(d.log_undo(c.batch.unwrap()).unwrap().undone, 2);
    assert_eq!(d.qsos(b, "", 10, None).len(), 0);
    assert_eq!(w.run(&d), 0, "nothing sent, nor deleted there: the QSOs are still in the log");
    assert_eq!(w.qrz.len(), 3);
    // another callsign's logbook takes none of them
    let g = book(&d, "Club", "G1CLB");
    let look = d.log_batch(&ids(&[one]), &Action::Move { to: g }, None, true).unwrap();
    assert_eq!(look.refused, 1);
    // one still to go when it moves goes by the logbook it's in now
    let four = d.qso_add(a, &qso("VK2ABC", "123000")).unwrap().id;
    go(&d, &ids(&[four]), &Action::Move { to: b });
    assert!(d.log_jobs_due(i64::MAX, 10).iter().all(|j| j.book == b));
    assert_eq!(w.run(&d), 4);
}

#[test]
fn deleted_and_restored_with_what_the_services_have() {
    let (d, a, _) = setup();
    let mut w = World::default();
    let one = d.qso_add(a, &qso("G4ABC", "120000")).unwrap().id;
    w.run(&d);
    let was = d.qso(one).unwrap();
    let look = d.log_batch(&ids(&[one]), &Action::Delete, None, true).unwrap();
    assert_eq!(
        serde_json::to_value(&look.uploads).unwrap(),
        json!({ "qrz": { "delete": 1 }, "clublog": { "delete": 1 } })
    );
    // restored before the services heard of it: as if never deleted
    let b = d.qso_delete(one).unwrap();
    assert_eq!(d.log_trash("", 10).1, 1);
    assert_eq!(d.log_jobs_due(i64::MAX, 10).len(), 2);
    assert_eq!(d.log_undo(b).unwrap().undone, 1);
    assert_eq!(d.qso(one).unwrap(), was, "the same QSO, number and revision and all");
    assert_eq!((w.run(&d), d.log_trash("", 10).1), (0, 0));
    // restored after they deleted it: sent to those again, and to no other
    d.qso_delete(one).unwrap();
    assert_eq!(w.run(&d), 2);
    assert_eq!((w.qrz.len(), w.clublog.len()), (0, 0));
    assert_eq!(d.log_restore(&[one], None).unwrap().undone, 1);
    assert_eq!(w.run(&d), 2);
    assert_eq!((w.qrz.len(), w.clublog.len(), w.lotw.len()), (1, 1, 1));
    assert_eq!(status(&d, one, "QRZCOM_QSO_UPLOAD_STATUS"), "Y");
    let r = d.log_restore(&[one], None).unwrap();
    assert_eq!((r.undone, r.why[0].why.as_str()), (0, "in the log already"));
    // deleted before it was ever sent, and restored: it still goes
    let two = d.qso_add(a, &qso("K1ABC", "121000")).unwrap().id;
    d.qso_delete(two).unwrap();
    assert_eq!(w.run(&d), 0);
    d.log_restore(&[two], None).unwrap();
    assert_eq!(w.run(&d), 4);
}

#[test]
fn a_qso_deleted_or_put_back_while_it_is_being_sent() {
    let (d, a, _) = setup();
    let mut w = World::default();
    let one = d.qso_add(a, &qso("G4ABC", "120000")).unwrap().id;
    let find = |s: &str| d.log_jobs_due(i64::MAX, 10).into_iter().find(|j| j.service == s).unwrap();
    // deleted while QRZ.com was taking it: deleted there too, then
    let j = find("qrz");
    let e = w.take(&j);
    d.qso_delete(one).unwrap();
    d.log_job_done(&j, &j.fields, e);
    assert_eq!(w.run(&d), 1);
    assert!(w.qrz.is_empty());
    // restored while QRZ.com was deleting it: sent again
    d.log_restore(&[one], None).unwrap();
    w.run(&d);
    d.qso_delete(one).unwrap();
    let j = find("qrz");
    w.take(&j);
    d.log_restore(&[one], None).unwrap();
    d.log_job_done(&j, &j.fields, Map::new());
    w.run(&d);
    assert_eq!((w.qrz.len(), w.clublog.len(), w.lotw.len()), (1, 1, 1));
    // edited, and put back while the edit was going: what it has now is put right
    let did = go(&d, &ids(&[one]), &set(&[("NAME", "Bob")]));
    let j = find("qrz");
    let e = w.take(&j);
    d.log_undo(did.batch.unwrap()).unwrap();
    d.log_job_done(&j, &j.fields, e);
    assert_eq!(status(&d, one, "QRZCOM_QSO_UPLOAD_STATUS"), "M");
    w.run(&d);
    assert!(!w.qrz.values().next().unwrap().contains_key("NAME"));
}

#[test]
fn an_undo_leaves_what_another_page_changed_since() {
    let (d, a, _) = setup();
    let v: Vec<i64> =
        ["G4ABC", "K1ABC", "JA1ABC"].iter().map(|c| d.qso_add(a, &qso(c, "120000")).unwrap().id).collect();
    let did = go(&d, &ids(&v), &set(&[("COMMENT", "contest")]));
    let mut x = d.qso(v[1]).unwrap();
    x.fields.insert("NAME".into(), "Ann".into());
    d.qso_update(v[1], None, &x.fields, Some(x.updated_ms)).unwrap();
    d.qso_delete(v[2]).unwrap();
    let u = d.log_undo(did.batch.unwrap()).unwrap();
    assert_eq!((u.undone, u.refused), (1, 2));
    assert_eq!(u.why.iter().find(|w| w.id == v[1]).unwrap().why, CHANGED_SINCE);
    assert_eq!((status(&d, v[0], "COMMENT"), status(&d, v[1], "COMMENT")), ("".into(), "contest".into()));
    assert_eq!(status(&d, v[1], "NAME"), "Ann");
    // the later change undone first, the earlier one can be too
    let later = d.log_history(10).into_iter().find(|b| b.what.ends_with(": NAME")).unwrap();
    d.log_undo(later.id).unwrap();
    assert_eq!(d.log_undo(did.batch.unwrap()).unwrap().undone, 1);
    assert_eq!(status(&d, v[1], "COMMENT"), "");
    // (one whose logbook is gone)
    let g = book(&d, "Gone", "M9PSY");
    let m = go(&d, &ids(&[v[0]]), &Action::Move { to: g });
    d.logbook_delete(g, "Gone").unwrap();
    assert_eq!(d.log_undo(m.batch.unwrap()).unwrap().refused, 1);
    let y = d.qso_add(book(&d, "Gone2", "M9PSY"), &qso("ZL1ABC", "130000")).unwrap();
    d.qso_delete(y.id).unwrap();
    d.logbook_delete(y.book, "Gone2").unwrap();
    let t = d.log_trash("zl1", 10).0;
    assert_eq!((t[0].book_there, t[0].book_name.as_str()), (false, "Gone2"));
    assert!(d.log_restore(&[y.id], None).unwrap().why[0].why.contains("Gone2, has been deleted"));
    assert_eq!(d.log_restore(&[y.id], Some(a)).unwrap().undone, 1);
    assert_eq!(d.qso(y.id).unwrap().book, a);
}

#[test]
fn duplicates_found_and_what_only_looks_like_them_left() {
    let (d, a, _) = setup();
    let add = |call: &str, time: &str, more: &[(&str, &str)]| {
        let mut x = qso(call, time);
        x.extend(f(more));
        d.qso_add(a, &x).unwrap().id
    };
    let one = add("G4ABC", "120000", &[("NAME", "Bob")]);
    let two = add("G4ABC", "120430", &[("QSL_RCVD", "Y")]);
    add("G4ABC", "121500", &[]);
    add("G4ABC", "120100", &[("BAND", "40m"), ("FREQ", "7.030")]);
    add("G4ABC", "120100", &[("MODE", "FT8")]);
    // (two parks, a county line, two callsigns: contacts of their own)
    add("K1ABC", "120000", &[("POTA_REF", "US-0001")]);
    add("K1ABC", "120000", &[("POTA_REF", "US-0002")]);
    add("W2ABC", "120000", &[("CNTY", "NY,Erie")]);
    add("W2ABC", "120100", &[("CNTY", "NY,Niagara")]);
    // SSB and USB are one; an exact copy
    let u = add("JA1ABC", "120000", &[("MODE", "SSB"), ("SUBMODE", "USB")]);
    let s = add("JA1ABC", "120000", &[("MODE", "SSB")]);
    let x = add("VK2ABC", "130000", &[]);
    let y = add("VK2ABC", "130000", &[("LOTW_QSL_RCVD", "Y"), ("APP_OTHER_ID", "77")]);
    let (g, n) = d.log_duplicates(a, 5, 100).unwrap();
    let got: Vec<(Vec<i64>, i64, bool)> =
        g.iter().map(|g| (g.qsos.iter().map(|q| q.id).collect(), g.keep, g.exact)).collect();
    assert_eq!(got, [(vec![x, y], y, true), (vec![one, two], two, false), (vec![u, s], u, false)]);
    assert_eq!(n, 3);
    assert_eq!(d.log_duplicates(a, 1, 100).unwrap().1, 2);
    assert_eq!(d.log_duplicates(a, 5, 1).unwrap().0.len(), 1);
}

#[test]
fn duplicates_merged_keep_every_confirmation_and_what_the_services_have() {
    let (d, a, b) = setup();
    let mut w = World::default();
    let mut x = qso("G4ABC", "120000");
    x.extend(f(&[("NOTES", "good signal")]));
    let sent = d.qso_add(a, &x).unwrap().id;
    w.run(&d);
    let mut y = qso("G4ABC", "120200");
    y.extend(f(&[
        ("NOTES", "from the file"),
        ("NAME", "Bob"),
        ("QSL_RCVD", "Y"),
        ("QSLRDATE", "20261220"),
        ("TIME_OFF", "1204"),
    ]));
    d.qso_import(a, &[y]).unwrap();
    let theirs = d.qsos(a, "from the file", 1, None)[0].id;
    let before = (d.qso(sent).unwrap(), d.qso(theirs).unwrap());
    // kept: the imported one, which no service has; it takes the other's place there
    let m = go(&d, &ids(&[]), &Action::Merge { groups: vec![vec![theirs, sent]] });
    assert_eq!(m.what, "1 duplicate merged into 1 QSO");
    let k = d.qso(theirs).unwrap();
    assert_eq!((k.fields["QSL_RCVD"].as_str(), k.fields["QSLRDATE"].as_str()), ("Y", "20261220"));
    assert_eq!(k.fields["NOTES"], "from the file\ngood signal");
    assert_eq!(k.fields["FREQ"], "14.025");
    assert_eq!(k.fields["LOTW_QSL_SENT"], "Y");
    assert_eq!(k.up["lotw"]["state"], "changed", "LoTW has it at another time");
    w.run(&d);
    assert_eq!((w.qrz.len(), w.clublog.len(), w.lotw.len()), (1, 1, 1), "one QSO there, as here");
    assert_eq!(w.qrz.values().next().unwrap(), &own(&k.fields));
    // undone: both as they were, and each service with the one it had
    let u = d.log_undo(m.batch.unwrap()).unwrap();
    assert_eq!((u.undone, u.refused), (2, 0));
    assert_eq!(own(&d.qso(theirs).unwrap().fields), own(&before.1.fields));
    assert_eq!(own(&d.qso(sent).unwrap().fields), own(&before.0.fields));
    assert!(d.qso(theirs).unwrap().up.is_empty(), "{:?}", d.qso(theirs).unwrap().up);
    w.run(&d);
    assert_eq!((w.qrz.len(), w.clublog.len(), w.lotw.len()), (1, 1, 1));
    assert_eq!(w.qrz.values().next().unwrap(), &own(&before.0.fields));
    // a merge whose kept QSO was edited since stays, all of it
    let m = go(&d, &ids(&[]), &Action::Merge { groups: vec![vec![theirs, sent]] });
    let mut k = d.qso(theirs).unwrap();
    k.fields.insert("QTH".into(), "Leeds".into());
    d.qso_update(theirs, None, &k.fields, None).unwrap();
    let u = d.log_undo(m.batch.unwrap()).unwrap();
    assert_eq!((u.undone, u.refused), (0, 2));
    assert!(d.qso(sent).is_none());
    // not what a merge is for
    let other = d.qso_add(b, &qso("G4ABC", "120000")).unwrap().id;
    for g in [vec![vec![theirs]], vec![vec![theirs, theirs]], vec![vec![theirs, other]]] {
        assert!(d.log_batch(&ids(&[]), &Action::Merge { groups: g }, None, true).is_err());
    }
}

#[test]
fn a_merge_undone_after_the_other_was_restored_and_sent_leaves_what_was_sent() {
    let (d, a, _) = setup();
    let mut w = World::default();
    let sent = d.qso_add(a, &qso("G4ABC", "120000")).unwrap().id;
    w.run(&d);
    d.qso_import(a, &[qso("G4ABC", "120200")]).unwrap();
    let theirs = d.qsos(a, "", 1, None)[0].id;
    assert_ne!(theirs, sent);
    let m = go(&d, &ids(&[]), &Action::Merge { groups: vec![vec![theirs, sent]] });
    // the other restored, changed (so it's a QSO of its own there) and sent, then the merge undone
    assert_eq!(d.log_restore(&[sent], None).unwrap().undone, 1);
    go(&d, &ids(&[sent]), &set(&[("TIME_ON", "120100")]));
    w.run(&d);
    let had = (w.lotw.len(), d.qso(sent).unwrap().up["lotw"].clone());
    d.log_undo(m.batch.unwrap()).unwrap();
    assert_eq!(d.qso(sent).unwrap().up["lotw"], had.1, "as it was sent since");
    w.run(&d);
    // and back at the time it went as: LoTW has that (World refuses one it has)
    go(&d, &ids(&[sent]), &set(&[("TIME_ON", "120000")]));
    go(&d, &ids(&[sent]), &set(&[("TIME_ON", "120100")]));
    w.run(&d);
    assert_eq!(w.lotw.len(), had.0);
}

#[test]
fn a_merge_undone_while_it_is_being_sent_gives_each_its_own_record() {
    merge_undone_while_sent(false);
    merge_undone_while_sent(true);
}

/// (`and_deleted`: the one that had the record then deleted, and restored once the send is done)
fn merge_undone_while_sent(and_deleted: bool) {
    let (d, a, _) = setup();
    let mut w = World::default();
    let one = d.qso_add(a, &qso("G4ABC", "120000")).unwrap().id;
    w.run(&d);
    let two = d.qso_add(a, &qso("G4ABC", "120200")).unwrap().id;
    // the second kept: the first's records are made its own
    let m = go(&d, &ids(&[]), &Action::Merge { groups: vec![vec![two, one]] });
    let flying: Vec<(Job, Sync)> = d.log_jobs_due(i64::MAX, 50).into_iter().map(|j| (j.clone(), w.take(&j))).collect();
    assert!(flying.iter().any(|(j, _)| j.service == "clublog" && j.sent.is_object()));
    d.log_undo(m.batch.unwrap()).unwrap();
    if and_deleted {
        go(&d, &ids(&[one]), &Action::Delete);
    }
    for (j, e) in flying {
        d.log_job_done(&j, &j.fields, e);
    }
    if and_deleted {
        d.log_restore(&[one], None).unwrap();
    }
    w.run(&d);
    assert_eq!((w.qrz.len(), w.clublog.len()), (2, 2));
    for id in [one, two] {
        let q = d.qso(id).unwrap();
        let s = stored(&d.c.lock(), id).unwrap().unwrap().sync;
        assert_eq!(w.qrz[s["qrz"]["logid"].as_str().unwrap()], own(&q.fields));
        assert_eq!(w.clublog[&World::place(&s["clublog"])], own(&q.fields));
    }
}

#[test]
fn one_deleted_while_its_edit_was_on_its_way_is_deleted_as_it_was_sent() {
    let (d, a, _) = setup();
    let mut w = World::default();
    let id = d.qso_add(a, &qso("G4ABC", "120000")).unwrap().id;
    w.run(&d);
    // (its call put right: Club Log knows it by that, so its record is another)
    go(&d, &ids(&[id]), &set(&[("CALL", "G5ABC")]));
    let j = d.log_jobs_due(i64::MAX, 50).into_iter().find(|j| j.service == "clublog").unwrap();
    let e = w.take(&j);
    go(&d, &ids(&[id]), &Action::Delete);
    d.log_job_done(&j, &j.fields, e);
    w.run(&d);
    assert_eq!((w.qrz.len(), w.clublog.len()), (0, 0));
}

#[test]
fn an_edit_taken_back_while_on_its_way_goes_again_even_after_a_delete_and_restore() {
    let (d, a, _) = setup();
    let mut w = World::default();
    let id = d.qso_add(a, &qso("G4ABC", "120000")).unwrap().id;
    w.run(&d);
    let did = go(&d, &ids(&[id]), &set(&[("NAME", "Bob")]));
    let flying: Vec<(Job, Sync)> = d.log_jobs_due(i64::MAX, 50).into_iter().map(|j| (j.clone(), w.take(&j))).collect();
    assert_eq!(flying.len(), 2);
    d.log_undo(did.batch.unwrap()).unwrap();
    go(&d, &ids(&[id]), &Action::Delete);
    for (j, e) in flying {
        d.log_job_done(&j, &j.fields, e);
    }
    d.log_restore(&[id], None).unwrap();
    w.run(&d);
    let now = own(&d.qso(id).unwrap().fields);
    assert_eq!((w.qrz.values().next(), w.clublog.values().next()), (Some(&now), Some(&now)));
}

#[test]
fn one_waiting_to_go_again_isnt_sent_once_its_copy_was_and_knows_what_lotw_has() {
    let (d, a, b) = setup();
    on(&d, b, "lotw", 0);
    let mut w = World::default();
    let one = d.qso_add(a, &qso("G4ABC", "120000")).unwrap().id;
    w.run(&d);
    let was = d.qso(one).unwrap().fields;
    // changed, and the same QSO logged in the other logbook: whichever goes first is that one there
    go(&d, &ids(&[one]), &set(&[("MODE", "SSB")]));
    let mut q = qso("G4ABC", "120000");
    q.insert("MODE".into(), "SSB".into());
    let two = d.qso_add(b, &q).unwrap().id;
    let j = d.log_jobs_due(i64::MAX, 50).into_iter().find(|j| j.service == "lotw" && j.qso == Some(two)).unwrap();
    let e = w.take(&j);
    d.log_job_done(&j, &j.fields, e);
    w.run(&d);
    assert_eq!(w.lotw.len(), 2);
    let now = stored(&d.c.lock(), one).unwrap().unwrap();
    assert_eq!(now.sync["lotw"]["id"], json!(qsl_id(&now.row.fields)));
    // back to what it was: LoTW has that too
    go(&d, &ids(&[one]), &set(&[("MODE", was["MODE"].as_str())]));
    w.run(&d);
    assert_eq!(w.lotw.len(), 2);
}

#[test]
fn two_that_are_one_to_club_log_deleted_and_restored() {
    let (d, a, _) = setup();
    let mut w = World::default();
    // (one call, minute and band in two modes: one QSO there)
    let mut q = qso("G4ABC", "120000");
    let one = d.qso_add(a, &q).unwrap().id;
    q.insert("MODE".into(), "SSB".into());
    let two = d.qso_add(a, &q).unwrap().id;
    w.run(&d);
    assert_eq!(w.clublog.len(), 1);
    // one deleted, not yet there; the other made another there; the first restored: it goes again
    let took = go(&d, &ids(&[two]), &Action::Delete);
    go(&d, &ids(&[one]), &set(&[("TIME_ON", "120500")]));
    let j = d.log_jobs_due(i64::MAX, 50).into_iter().find(|j| j.service == "clublog" && j.kind == "send").unwrap();
    let e = w.take(&j);
    d.log_job_done(&j, &j.fields, e);
    d.log_undo(took.batch.unwrap()).unwrap();
    w.run(&d);
    assert_eq!((w.clublog.len(), w.qrz.len()), (2, 2));
}

#[test]
fn an_edit_taken_back_as_it_goes_to_lotw_then_a_delete_and_restore() {
    let (d, a, _) = setup();
    let mut w = World::default();
    let id = d.qso_add(a, &qso("G4ABC", "120000")).unwrap().id;
    w.run(&d);
    let did = go(&d, &ids(&[id]), &set(&[("MODE", "SSB")]));
    let j = d.log_jobs_due(i64::MAX, 50).into_iter().find(|j| j.service == "lotw").unwrap();
    let e = w.take(&j);
    d.log_undo(did.batch.unwrap()).unwrap();
    go(&d, &ids(&[id]), &Action::Delete);
    d.log_job_done(&j, &j.fields, e);
    d.log_restore(&[id], None).unwrap();
    // (it has both; what's said to be there is this one, and that there's another)
    let q = d.qso(id).unwrap();
    assert_eq!(q.up["lotw"]["state"], "changed");
    let s = stored(&d.c.lock(), id).unwrap().unwrap();
    assert_eq!(s.sync["lotw"]["id"], json!(qsl_id(&s.row.fields)));
    w.run(&d);
    assert_eq!(w.lotw.len(), 2);
}

#[test]
fn one_restored_from_a_merge_still_knows_what_lotw_had_of_it() {
    let (d, a, _) = setup();
    let mut w = World::default();
    let one = d.qso_add(a, &qso("G4ABC", "120000")).unwrap().id;
    w.run(&d);
    let two = d.qso_add(a, &qso("G4ABC", "120200")).unwrap().id;
    go(&d, &ids(&[]), &Action::Merge { groups: vec![vec![two, one]] });
    // the kept one made another station's, the other restored, changed and changed back: LoTW has it
    go(&d, &ids(&[two]), &set(&[("CALL", "G5ABC")]));
    d.log_restore(&[one], None).unwrap();
    go(&d, &ids(&[one]), &set(&[("MODE", "SSB")]));
    w.run(&d);
    go(&d, &ids(&[one]), &set(&[("MODE", "CW")]));
    w.run(&d);
    assert_eq!(status(&d, one, "LOTW_QSL_SENT"), "Y");
}

#[test]
fn one_marked_sent_by_another_program_edited_and_taken_back_as_it_goes() {
    for deleted in [false, true] {
        let (d, a, _) = setup();
        let mut w = World::default();
        let mut q = qso("G4ABC", "120000");
        q.insert("LOTW_QSL_SENT".into(), "Y".into());
        q.insert("LOTW_QSLSDATE".into(), "20261201".into());
        d.qso_import(a, &[q]).unwrap();
        let id = d.qsos(a, "", 1, None)[0].id;
        let did = go(&d, &ids(&[id]), &set(&[("MODE", "SSB")]));
        let j = d.log_jobs_due(i64::MAX, 50).into_iter().find(|j| j.service == "lotw").unwrap();
        let e = w.take(&j);
        d.log_undo(did.batch.unwrap()).unwrap();
        if deleted {
            go(&d, &ids(&[id]), &Action::Delete);
        }
        d.log_job_done(&j, &j.fields, e);
        if deleted {
            d.log_restore(&[id], None).unwrap();
        }
        w.run(&d);
        assert_eq!((status(&d, id, "LOTW_QSL_SENT"), status(&d, id, "LOTW_QSLSDATE")), ("Y".into(), "20261201".into()));
        assert_eq!(w.lotw.len(), 1);
        // it has both: neither goes again
        for mode in ["SSB", "CW"] {
            go(&d, &ids(&[id]), &set(&[("MODE", mode)]));
            w.run(&d);
        }
        assert_eq!(w.lotw.len(), 1);
    }
}

#[test]
fn a_record_deleted_there_as_its_qso_was_restored_and_merged_is_made_again() {
    let (d, a, _) = setup();
    let mut w = World::default();
    let one = d.qso_add(a, &qso("G4ABC", "120000")).unwrap().id;
    w.run(&d);
    let two = d.qso_add(a, &qso("G4ABC", "120200")).unwrap().id;
    go(&d, &ids(&[one]), &Action::Delete);
    let flying: Vec<(Job, Sync)> = d
        .log_jobs_due(i64::MAX, 50)
        .into_iter()
        .filter(|j| j.kind == "delete")
        .map(|j| (j.clone(), w.take(&j)))
        .collect();
    assert_eq!((flying.len(), w.qrz.len()), (2, 0));
    d.log_restore(&[one], None).unwrap();
    go(&d, &ids(&[]), &Action::Merge { groups: vec![vec![two, one]] });
    for (j, e) in flying {
        d.log_job_done(&j, &j.fields, e);
    }
    w.run(&d);
    let now = own(&d.qso(two).unwrap().fields);
    assert_eq!((w.qrz.values().collect::<Vec<_>>(), w.clublog.values().collect::<Vec<_>>()), (vec![&now], vec![&now]));
}

#[test]
fn one_of_two_that_are_one_to_club_log_leaves_it_the_others() {
    for deleted in [false, true] {
        let (d, a, _) = setup();
        let mut w = World::default();
        let mut q = qso("G4ABC", "120000");
        let one = d.qso_add(a, &q).unwrap().id;
        q.insert("MODE".into(), "SSB".into());
        let two = d.qso_add(a, &q).unwrap().id;
        w.run(&d);
        // (what's there is the second's; it goes, one way or the other)
        go(&d, &ids(&[two]), &if deleted { Action::Delete } else { set(&[("TIME_ON", "120500")]) });
        w.run(&d);
        assert_eq!(w.clublog["G4ABC 20261211 1200 20m"], own(&d.qso(one).unwrap().fields));
        assert_eq!(w.clublog.len(), if deleted { 1 } else { 2 });
    }
}

#[test]
fn a_first_send_done_after_a_merge_and_a_delete_leaves_nothing_there() {
    let (d, a, _) = setup();
    let mut w = World::default();
    let one = d.qso_add(a, &qso("G4ABC", "120000")).unwrap().id;
    w.run(&d);
    let two = d.qso_add(a, &qso("G4ABC", "120200")).unwrap().id;
    let flying: Vec<(Job, Sync)> = d.log_jobs_due(i64::MAX, 50).into_iter().map(|j| (j.clone(), w.take(&j))).collect();
    go(&d, &ids(&[]), &Action::Merge { groups: vec![vec![two, one]] });
    go(&d, &ids(&[two]), &Action::Delete);
    for (j, e) in flying {
        d.log_job_done(&j, &j.fields, e);
    }
    w.run(&d);
    assert_eq!((w.qrz.len(), w.clublog.len()), (0, 0));
}

#[test]
fn a_merge_with_one_marked_sent_by_another_program_doesnt_claim_more_than_was() {
    let (d, a, _) = setup();
    let mut w = World::default();
    let mut q = qso("G4ABC", "120000");
    let mut mine = q.clone();
    mine.insert("GRIDSQUARE".into(), "JO00".into());
    let one = d.qso_add(a, &mine).unwrap().id;
    q.insert("LOTW_QSL_SENT".into(), "Y".into());
    q.insert("TIME_ON".into(), "120200".into());
    d.qso_import(a, &[q]).unwrap();
    let two = d.qsos(a, "", 5, None).iter().find(|q| q.id != one).unwrap().id;
    go(&d, &ids(&[]), &Action::Merge { groups: vec![vec![one, two]] });
    // LoTW has it two minutes later, without the square: said so, and not sent (it would be there twice), till the operator edits it
    assert_eq!(d.qso(one).unwrap().up["lotw"]["state"], "changed");
    w.run(&d);
    assert!(w.lotw.is_empty());
    go(&d, &ids(&[one]), &set(&[("GRIDSQUARE", "JO01")]));
    w.run(&d);
    go(&d, &ids(&[one]), &set(&[("GRIDSQUARE", "JO00")]));
    w.run(&d);
    assert_eq!((w.lotw.len(), status(&d, one, "LOTW_QSL_SENT")), (2, "Y".into()));
    go(&d, &ids(&[one]), &set(&[("GRIDSQUARE", ""), ("TIME_ON", "120200")]));
    w.run(&d);
    assert_eq!((w.lotw.len(), status(&d, one, "LOTW_QSL_SENT")), (2, "Y".into()));
}

#[test]
fn a_copy_of_one_changed_since_it_was_sent_doesnt_say_it_was_sent_so() {
    let (d, a, b) = setup();
    let mut w = World::default();
    let id = d.qso_add(a, &qso("G4ABC", "120000")).unwrap().id;
    let j = d.log_jobs_due(i64::MAX, 50).into_iter().find(|j| j.service == "lotw").unwrap();
    let e = w.take(&j);
    // (changed as it went)
    go(&d, &ids(&[id]), &set(&[("MODE", "SSB")]));
    d.log_job_done(&j, &j.fields, e);
    assert_eq!(status(&d, id, "LOTW_QSL_SENT"), "N", "one ADIF knows");
    go(&d, &ids(&[id]), &Action::Copy { to: b });
    let c = d.qsos(b, "", 1, None)[0].id;
    assert_eq!(d.qso(c).unwrap().up["lotw"]["state"], "changed");
    w.run(&d);
    assert_eq!(w.lotw.len(), 2, "sent once as each, and not for the copy");
    // the copy put back as it was sent: LoTW has that
    go(&d, &ids(&[c]), &set(&[("MODE", "CW")]));
    assert_eq!((status(&d, c, "LOTW_QSL_SENT"), d.log_jobs_due(i64::MAX, 50).len()), ("Y".into(), 0));
}

#[test]
fn one_made_as_it_was_sent_again_by_a_merge_isnt_sent_twice() {
    let (d, a, _) = setup();
    let mut w = World::default();
    let mut q = qso("G4ABC", "120000");
    q.insert("GRIDSQUARE".into(), "JO00".into());
    let one = d.qso_add(a, &q).unwrap().id;
    let j = d.log_jobs_due(i64::MAX, 50).into_iter().find(|j| j.service == "lotw").unwrap();
    let e = w.take(&j);
    go(&d, &ids(&[one]), &set(&[("GRIDSQUARE", "")]));
    d.log_job_done(&j, &j.fields, e);
    // the duplicate has the square: the kept one is as it went
    q.insert("TIME_ON".into(), "120200".into());
    let two = d.qso_add(a, &q).unwrap().id;
    go(&d, &ids(&[]), &Action::Merge { groups: vec![vec![one, two]] });
    w.run(&d);
    assert_eq!((w.lotw.len(), status(&d, one, "LOTW_QSL_SENT")), (1, "Y".into()));
}

#[test]
fn one_changed_on_its_way_then_made_as_another_lotw_has_is_marked_sent() {
    let (d, a, _) = setup();
    let mut w = World::default();
    let one = d.qso_add(a, &qso("G4ABC", "120000")).unwrap().id;
    w.run(&d);
    let two = d.qso_add(a, &qso("G4ABC", "120200")).unwrap().id;
    let j = d.log_jobs_due(i64::MAX, 50).into_iter().find(|j| j.service == "lotw").unwrap();
    let e = w.take(&j);
    go(&d, &ids(&[two]), &set(&[("MODE", "SSB")]));
    d.log_job_done(&j, &j.fields, e);
    go(&d, &ids(&[two]), &set(&[("MODE", "CW"), ("TIME_ON", "120000")]));
    w.run(&d);
    assert_eq!((status(&d, one, "LOTW_QSL_SENT"), status(&d, two, "LOTW_QSL_SENT")), ("Y".into(), "Y".into()));
    assert_eq!(w.lotw.len(), 2);
}

#[test]
fn a_failure_half_way_through_leaves_the_log_as_it_was() {
    let (d, a, b) = setup();
    let v: Vec<i64> = (0..50).map(|i| d.qso_add(a, &qso("G4ABC", &format!("12{i:02}00"))).unwrap().id).collect();
    let snap = |d: &Db| {
        let c = d.c.lock();
        let all = |t: &str| -> Vec<String> {
            let mut s = c.prepare(&format!("SELECT * FROM {t}")).unwrap();
            let n = s.column_count();
            s.query_map([], |r| {
                Ok((0..n).map(|i| format!("{:?}", r.get_ref(i).unwrap())).collect::<Vec<_>>().join("|"))
            })
            .unwrap()
            .map(Result::unwrap)
            .collect()
        };
        ["qso_log", "qso_trash", "log_uploads", "log_batches", "log_changes"].map(all)
    };
    let done = go(&d, &ids(&v), &set(&[("NAME", "Bob")])).batch.unwrap();
    let was = snap(&d);
    for (on, sql) in
        [("update", "BEFORE UPDATE ON qso_log WHEN NEW.id"), ("delete", "BEFORE DELETE ON qso_log WHEN OLD.id")]
    {
        d.c.lock()
            .execute_batch(&format!(
                "CREATE TEMP TRIGGER stop_{on} {sql} = {} BEGIN SELECT RAISE(ABORT, 'disk I/O error'); END;",
                v[25]
            ))
            .unwrap();
        let acts = [
            set(&[("TX_PWR", "5")]),
            Action::Move { to: b },
            Action::Delete,
            Action::Merge { groups: vec![vec![v[0], v[25]], vec![v[1], v[2]]] },
        ];
        let mut failed = 0;
        for act in &acts {
            let look = d.log_batch(&ids(&v), act, None, true);
            assert_eq!(snap(&d), was, "{act:?} looked at");
            if d.log_batch(&ids(&v), act, None, false).is_err() {
                failed += 1;
                assert!(look.is_err());
                assert_eq!(snap(&d), was, "{act:?} failed");
            } else {
                // (this trigger doesn't stop it: put back)
                d.log_undo(d.log_history(1)[0].id).unwrap();
                d.c.lock()
                    .execute_batch("DELETE FROM log_batches WHERE id = (SELECT MAX(id) FROM log_batches)")
                    .unwrap();
                return;
            }
            if on == "update" && failed == 2 {
                break;
            }
        }
        assert!(failed >= 2, "{on}");
        if on == "update" {
            assert!(d.log_undo(done).is_err());
            assert_eq!(snap(&d), was, "an undo that failed");
        }
        d.c.lock().execute_batch(&format!("DROP TRIGGER stop_{on}")).unwrap();
        if on == "update" {
            break;
        }
    }
}

#[test]
fn a_full_disk_half_way_through_leaves_the_log_as_it_was() {
    let dir = std::env::temp_dir().join(format!("hl2trx-logfull-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let d = Db::open(Some(dir.join("t.db")));
    let a = book(&d, "Main", "");
    let recs: Vec<Fields> = (0..1000).map(|i| qso(&format!("G4A{:03}", i), "120000")).collect();
    assert_eq!(d.qso_import(a, &recs).unwrap().added, 1000);
    let all = Select::Matching { book: a, q: String::new(), filter: Filter::default(), except: vec![] };
    let was = d.qsos(a, "", 2000, None);
    {
        let c = d.c.lock();
        let n: i64 = c.query_row("PRAGMA page_count", [], |r| r.get(0)).unwrap();
        c.query_row(&format!("PRAGMA max_page_count = {}", n + 5), [], |r| r.get::<_, i64>(0)).unwrap();
    }
    for act in [set(&[("COMMENT", &"long ".repeat(200))]), Action::Delete] {
        let e = d.log_batch(&all, &act, None, false).unwrap_err();
        assert!(e.contains("full"), "{e}");
        assert_eq!(d.qsos(a, "", 2000, None), was);
        assert!(d.log_history(10).is_empty() && d.log_trash("", 1).1 == 0);
    }
    drop(d);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_database_from_before_opens_with_every_qso_as_it_was_and_again() {
    let dir = std::env::temp_dir().join(format!("hl2trx-logold-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("old.db");
    let rows = |c: &Connection| -> Vec<String> {
        let mut out = Vec::new();
        for t in ["logbooks", "qso_log", "log_uploads", "log_services", "log_accounts"] {
            let mut s = c.prepare(&format!("SELECT * FROM {t} ORDER BY 1, 2")).unwrap();
            let n = s.column_count();
            out.extend(
                s.query_map([], |r| {
                    Ok((0..n).map(|i| format!("{:?}", r.get_ref(i).unwrap())).collect::<Vec<_>>().join("|"))
                })
                .unwrap()
                .map(Result::unwrap),
            );
        }
        out
    };
    let was = {
        let c = Connection::open(&p).unwrap();
        c.execute_batch(include_str!("../../tests/data/log-before-history.sql")).unwrap();
        rows(&c)
    };
    assert_eq!(was.len(), 2 + 8 + 22 + 4 + 4);
    for _ in 0..2 {
        let d = Db::open(Some(p.clone()));
        assert!(!d.fresh);
        assert_eq!(rows(&d.c.lock()), was);
        assert!(d.log_history(1).is_empty());
    }
    // and it works on: a QSO sent before the versions of it were kept, edited and put back, is sent nothing twice
    let d = Db::open(Some(p));
    let queued = d.log_jobs_due(i64::MAX, 100).len();
    let q = d.qso(6).unwrap();
    for act in [set(&[("CALL", "ZS6XXX")]), set(&[("NAME", "Ed")])] {
        let did = go(&d, &ids(&[6]), &act);
        assert!(d.log_jobs_due(i64::MAX, 100).len() > queued);
        d.log_undo(did.batch.unwrap()).unwrap();
        assert_eq!(d.log_jobs_due(i64::MAX, 100).len(), queued);
        assert_eq!(d.qso(6).unwrap().fields, q.fields);
    }
    // the deletes queued before go as they would have
    let mut w = World { next: 100, ..Default::default() };
    for j in d.log_jobs_due(i64::MAX, 100).iter().filter(|j| j.kind == "delete") {
        let s = &j.data["sent"];
        w.qrz.insert(s["logid"].as_str().unwrap().into(), Fields::new());
        w.clublog.insert(World::place(s), Fields::new());
    }
    for j in d.log_jobs_due(i64::MAX, 100).iter().filter(|j| j.kind == "delete") {
        w.take(j);
        d.log_job_done(j, &j.fields, Map::new());
    }
    assert!(d.log_jobs_due(i64::MAX, 100).iter().all(|j| j.kind == "send"));
    drop(d);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn changes_and_deleted_ones_forgotten_after_a_month() {
    let (d, a, _) = setup();
    let one = d.qso_add(a, &qso("G4ABC", "120000")).unwrap().id;
    let b = d.qso_delete(one).unwrap();
    d.log_forget_old(now_ms() + KEEP_MS - 60_000);
    assert_eq!((d.log_trash("", 1).1, d.log_history(9).len()), (1, 1));
    d.log_forget_old(now_ms() + KEEP_MS + 60_000);
    assert_eq!((d.log_trash("", 1).1, d.log_history(9).len()), (0, 0));
    assert!(d.log_undo(b).unwrap_err().contains("a month"));
    let n: i64 = d.c.lock().query_row("SELECT COUNT(*) FROM log_changes", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 0);
}

// ---------------------------------------------------------------------------------------------------------------
// Long random runs

struct Rng(u64);

impl Rng {
    fn n(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % n.max(1)
    }
    fn pick(&mut self, v: &[i64], most: usize) -> Vec<i64> {
        let k = 1 + self.n(most);
        let mut out = Vec::new();
        for _ in 0..k {
            if !v.is_empty() {
                let x = v[self.n(v.len())];
                if !out.contains(&x) {
                    out.push(x);
                }
            }
        }
        out
    }
}

/// What a QSO should be.
#[derive(Clone, Debug, PartialEq)]
struct M {
    book: i64,
    f: Fields,
    /// Which of its states it's in: an undo of a change is for the state that change left.
    state: u64,
    /// Every change by anyone: a page's copy is old once it differs.
    touch: u64,
    /// The services are to have it (logged here, not imported nor copied).
    sent: bool,
    /// It has been merged: LoTW may have it as the other was.
    merged: bool,
}

#[derive(Clone, Debug)]
enum Was {
    Edit { before: M, after: u64 },
    Add { after: u64 },
    Gone,
}

#[derive(Default)]
struct Model {
    log: BTreeMap<i64, M>,
    trash: BTreeMap<i64, (M, i64)>,
    /// Batch: each QSO's change, not yet undone.
    changes: BTreeMap<i64, BTreeMap<i64, Was>>,
    /// Merges: the batch's groups (kept first).
    merges: BTreeMap<i64, Vec<Vec<i64>>>,
    next: u64,
}

impl Model {
    fn new_state(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    fn edit(&mut self, batch: Option<i64>, id: i64, change: impl FnOnce(&mut M)) {
        let s = self.new_state();
        let m = self.log.get_mut(&id).unwrap();
        let before = m.clone();
        change(m);
        m.state = s;
        m.touch = s;
        if let Some(b) = batch {
            self.changes.entry(b).or_default().insert(id, Was::Edit { before, after: s });
        }
    }

    fn delete(&mut self, batch: i64, id: i64) {
        let m = self.log.remove(&id).unwrap();
        self.trash.insert(id, (m, batch));
        self.changes.entry(batch).or_default().insert(id, Was::Gone);
    }

    fn restore(&mut self, id: i64) -> bool {
        let Some((m, b)) = self.trash.remove(&id) else { return false };
        self.log.insert(id, m);
        self.changes.get_mut(&b).unwrap().remove(&id);
        true
    }

    /// Undone: how many, and how many refused.
    fn undo(&mut self, batch: i64) -> (usize, usize) {
        let list = self.changes.get(&batch).cloned().unwrap_or_default();
        let mut held = HashSet::new();
        for g in self.merges.get(&batch).cloned().unwrap_or_default() {
            if let Some(Was::Edit { after, .. }) = list.get(&g[0])
                && self.log.get(&g[0]).is_none_or(|m| m.state != *after)
            {
                held.extend(g);
            }
        }
        let (mut yes, mut no) = (0, 0);
        for (id, w) in list.iter().filter(|(_, w)| matches!(w, Was::Gone)) {
            let _ = w;
            if !held.contains(id) && self.restore(*id) { yes += 1 } else { no += 1 }
        }
        for (id, w) in &list {
            let s = self.new_state();
            let done = match w {
                Was::Gone => continue,
                Was::Add { after } => match self.log.get(id) {
                    None => true,
                    Some(m) if m.state == *after => {
                        self.log.remove(id);
                        true
                    }
                    Some(_) => false,
                },
                Was::Edit { before, after } => match self.log.get_mut(id) {
                    Some(m) if m.state == *after => {
                        let merged = m.merged;
                        *m = M { touch: s, merged, ..before.clone() };
                        true
                    }
                    _ => false,
                },
            };
            if done {
                self.changes.get_mut(&batch).unwrap().remove(id);
                yes += 1;
            } else {
                no += 1;
            }
        }
        (yes, no)
    }

    fn check(&self, d: &Db, what: &str) {
        let c = d.c.lock();
        let read = |sql: &str| -> BTreeMap<i64, (i64, Fields)> {
            let mut s = c.prepare(sql).unwrap();
            s.query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get::<_, String>(2)?))))
                .unwrap()
                .map(|r| {
                    let (id, (b, j)) = r.unwrap();
                    (id, (b, own(&serde_json::from_str(&j).unwrap())))
                })
                .collect()
        };
        let log = read("SELECT id, book, fields FROM qso_log");
        let want: BTreeMap<i64, (i64, Fields)> = self.log.iter().map(|(i, m)| (*i, (m.book, m.f.clone()))).collect();
        assert_eq!(log, want, "the log after {what}");
        let trash = read("SELECT id, book, fields FROM qso_trash");
        let want: BTreeMap<i64, (i64, Fields)> =
            self.trash.iter().map(|(i, (m, _))| (*i, (m.book, m.f.clone()))).collect();
        assert_eq!(trash, want, "the deleted ones after {what}");
        // (a QSO's columns are what its fields say, and nothing is queued for a QSO that isn't there)
        let stray: i64 = c
            .query_row(
                "SELECT (SELECT COUNT(*) FROM log_uploads WHERE kind = 'send' AND qso NOT IN (SELECT id FROM qso_log))
                      + (SELECT COUNT(*) FROM qso_log WHERE call != json_extract(fields, '$.CALL') OR band != json_extract(fields, '$.BAND'))",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(stray, 0, "after {what}");
    }

    /// With the queue empty: each service has each QSO it should, once, as it is; and no other.
    fn check_services(&self, d: &Db, w: &World, what: &str) {
        let (mut qrz, mut club) = (HashSet::new(), HashSet::new());
        let there = |f: &Fields| place(f).map(|(call, minute, band, _)| (call, minute, band));
        for (id, m) in &self.log {
            let s = stored(&d.c.lock(), *id).unwrap().unwrap();
            if !m.sent {
                // (a copy, marked as LoTW and eQSL have it, goes to them once it's another QSO to them)
                // (one a merge had sent stays there if the merge is undone once the other has a record of its own)
                let to = |k: &str| s.sync.contains_key(k);
                assert!(m.merged || (!to("qrz") && !to("clublog")), "{what}: {id} was never to be sent: {:?}", s.sync);
                assert!(m.merged || !w.once.values().any(|x| x.contains(id)), "{what}: {id} was never to be sent");
            }
            // (the other loggers: each has it, or may have and is never sent it again)
            for name in SERVICES.iter().filter(|s| m.sent && !m.merged && !FOUR.contains(s)) {
                let had = w.once.get(*name).is_some_and(|x| x.contains(id));
                let up = d.qso(*id).unwrap().up;
                let state = up.get(*name).and_then(|u| u["state"].as_str()).unwrap_or("").to_string();
                assert!(
                    had && matches!(state.as_str(), "sent" | "changed" | "unsure"),
                    "{what}: {id} at {name}: {state:?}"
                );
            }
            for name in ["qrz", "clublog"] {
                let Some(e) = s.sync.get(name) else {
                    if !m.sent {
                        continue;
                    }
                    // (merged into another, and restored by itself: what was its record there is that one's)
                    let st = upload::status_fields(name).unwrap().0;
                    assert!(m.merged && s.row.fields[st] == "Y", "{what}: {id} isn't at {name}");
                    continue;
                };
                let (key, has, seen) = match name {
                    "qrz" => (e["logid"].as_str().unwrap().to_string(), &w.qrz, &mut qrz),
                    _ => (World::place(e), &w.clublog, &mut club),
                };
                // (two QSOs edited to one call and minute are one to Club Log, as either is)
                let mut all = self.log.iter().chain(self.trash.iter().map(|(i, x)| (i, &x.0)));
                let twin = name == "clublog" && all.any(|(i, x)| i != id && there(&x.f) == there(&m.f));
                assert!(has.contains_key(&key) && (twin || has[&key] == m.f), "{what}: {id} at {name}");
                assert!(seen.insert(key) || twin, "{what}: two QSOs with one record at {name}: {id} {e}");
            }
            if !m.sent {
                continue;
            }
            for (name, have) in [("lotw", &w.lotw), ("eqsl", &w.eqsl)] {
                let Some(e) = s.sync.get(name) else {
                    assert!(
                        m.merged || have.iter().any(|x| x.1 == qsl_id(&m.f)),
                        "{what}: {id} at {name}, as its copy"
                    );
                    continue;
                };
                let has = e["id"].as_str().unwrap();
                // (merged with one only marked sent, by a file: a day is all that's known of it, and what it was then isn't)
                let marked = m.merged && e["at"].as_i64().is_some_and(|at| at % 86_400_000 == 0);
                assert!(marked || have.iter().any(|x| x.1 == has), "{what}: {id} at {name}");
                assert!(
                    has == qsl_id(&m.f) || (m.merged && e["changed"] == json!(true)),
                    "{what}: {id} at {name}: {e} {m:?}"
                );
            }
            for k in ["QRZCOM_QSO_UPLOAD_STATUS", "CLUBLOG_QSO_UPLOAD_STATUS", "LOTW_QSL_SENT", "EQSL_QSL_SENT"] {
                assert_eq!(s.row.fields.get(k).map(String::as_str), Some("Y"), "{what}: {id} {k}");
            }
        }
        let stray: Vec<&String> = w.clublog.keys().filter(|k| !club.contains(*k)).collect();
        assert!(
            stray.is_empty() && w.qrz.len() == qrz.len(),
            "{what}: records of no QSO: {stray:?} {:?}",
            w.qrz.keys().filter(|k| !qrz.contains(*k)).collect::<Vec<_>>()
        );
    }
}

/// A page's copy of a QSO: its revision there, and the model's.
type Seen = HashMap<i64, (i64, Fields, u64)>;

fn run(seed: u64, steps: usize) {
    let (d, a, b) = setup();
    for s in SERVICES {
        on(&d, b, s, 0);
        if !FOUR.contains(s) {
            on(&d, a, s, 0);
        }
    }
    let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut m = Model::default();
    let mut w = World::default();
    let mut pages: [Seen; 2] = Default::default();
    let mut flying: Option<(Job, Sync)> = None;
    let mut minute = 0;
    for step in 0..steps {
        let live: Vec<i64> = m.log.keys().copied().collect();
        let page = r.n(2);
        let kind = r.n(16);
        let what = format!("seed {seed} step {step} kind {kind}");
        match kind {
            // logged by a page
            0..=2 => {
                minute += 7;
                let q = qso(&format!("G{}ABC", r.n(6)), &format!("{:02}{:02}00", minute / 60 % 24, minute % 60));
                let mut q = q;
                q.insert("QSO_DATE".into(), adif::date_time(1_796_000_000_000 + minute as i64 * 60_000).0);
                let to = if r.n(4) == 0 { b } else { a };
                let x = d.qso_add(to, &q).unwrap();
                let s = m.new_state();
                m.log.insert(x.id, M { book: to, f: own(&x.fields), state: s, touch: s, sent: true, merged: false });
            }
            // imported: often one that's here already, a little later
            3 => {
                let mut q = match live.is_empty() {
                    true => qso("DL1ABC", "0100"),
                    false => m.log[&live[r.n(live.len())]].f.clone(),
                };
                let ms = adif::when(&q["QSO_DATE"], &q["TIME_ON"]).unwrap() + 60_000 * (1 + r.n(3) as i64);
                let (day, time) = adif::date_time(ms);
                q.insert("QSO_DATE".into(), day);
                q.insert("TIME_ON".into(), time);
                q.insert("NOTES".into(), format!("imported {step}"));
                if r.n(2) == 0 {
                    q.insert("QSL_RCVD".into(), "Y".into());
                }
                let had: HashSet<i64> = m.log.keys().copied().collect();
                let n = d.qso_import(a, &[q.clone()]).unwrap().added;
                let new: Vec<QsoRow> = d.qsos(a, "", 5000, None).into_iter().filter(|x| !had.contains(&x.id)).collect();
                assert_eq!(new.len(), n, "{what}");
                for x in new {
                    let s = m.new_state();
                    m.log
                        .insert(x.id, M { book: a, f: own(&x.fields), state: s, touch: s, sent: false, merged: false });
                }
            }
            // a page reads the log
            4 => {
                pages[page] = m
                    .log
                    .iter()
                    .map(|(id, x)| (*id, (d.qso(*id).unwrap().updated_ms, d.qso(*id).unwrap().fields, x.touch)))
                    .collect();
            }
            // a page saves one QSO, from its copy, old or not
            5 | 6 => {
                let have: Vec<i64> = pages[page].keys().copied().collect();
                if have.is_empty() {
                    continue;
                }
                let mut have = have;
                have.sort_unstable();
                let id = have[r.n(have.len())];
                let (rev, mut q, touch) = pages[page][&id].clone();
                match r.n(4) {
                    0 => drop(q.insert("CALL".into(), format!("G{}ABC", r.n(6)))),
                    1 => drop(q.insert("NAME".into(), format!("Bob {}", r.n(3)))),
                    2 => drop(q.remove("NAME")),
                    _ => drop(q.insert("GRIDSQUARE".into(), format!("IO9{}", r.n(3)))),
                }
                let kept = r.n(5) > 0;
                let res = d.qso_update_kept(id, None, &q, Some(rev), kept);
                match m.log.get(&id) {
                    None => assert!(res.is_err(), "{what}: saved a deleted QSO"),
                    Some(x) if x.touch != touch => assert_eq!(res.unwrap_err(), crate::logbook::CONFLICT, "{what}"),
                    Some(x) => {
                        let (row, batch) = res.unwrap();
                        let same = x.f == own(&q);
                        assert_eq!(batch.is_some(), kept && !same, "{what}");
                        m.edit(batch, id, |x| x.f = own(&q));
                        let t = m.log[&id].touch;
                        pages[page].insert(id, (row.updated_ms, row.fields, t));
                    }
                }
            }
            // many at once
            7 | 8 => {
                let v = r.pick(&live, 6);
                if v.is_empty() {
                    continue;
                }
                let (k, val) = match r.n(4) {
                    0 => ("COMMENT", format!("contest {}", r.n(3))),
                    1 => ("NAME", String::new()),
                    2 => ("GRIDSQUARE", format!("JO0{}", r.n(3))),
                    _ => ("MODE", ["CW", "SSB"][r.n(2)].to_string()),
                };
                let o = go(&d, &ids(&v), &set(&[(k, &val)]));
                for id in v {
                    if m.log[&id].f.get(k).cloned().unwrap_or_default() != val {
                        m.edit(o.batch, id, |x| {
                            if val.is_empty() {
                                x.f.remove(k)
                            } else {
                                x.f.insert(k.into(), val.clone())
                            };
                        });
                    }
                }
            }
            // deleted: one, or many
            9 => {
                let v = r.pick(&live, 3);
                if let [id] = v[..] {
                    let b = d.qso_delete(id).unwrap();
                    m.delete(b, id);
                } else if !v.is_empty() {
                    let o = go(&d, &ids(&v), &Action::Delete);
                    for id in v {
                        m.delete(o.batch.unwrap(), id);
                    }
                }
            }
            // moved
            10 => {
                let v = r.pick(&live, 4);
                let to = [a, b][r.n(2)];
                let o = d.log_batch(&ids(&v), &Action::Move { to }, None, false).unwrap();
                let left: HashSet<i64> = o.skips.iter().map(|x| x.id).collect();
                for id in v {
                    if m.log[&id].book != to && !left.contains(&id) {
                        m.edit(o.batch, id, |x| x.book = to);
                    }
                }
            }
            // copied, and put back or not
            11 => {
                let v = r.pick(&live, 2);
                let to = [a, b][r.n(2)];
                let had: HashSet<i64> = m.log.keys().copied().collect();
                let o = d.log_batch(&ids(&v), &Action::Copy { to }, None, false).unwrap();
                let new: Vec<QsoRow> =
                    d.qsos(to, "", 5000, None).into_iter().filter(|x| !had.contains(&x.id)).collect();
                assert_eq!(new.len(), o.changed, "{what}");
                for x in new {
                    let s = m.new_state();
                    m.log.insert(
                        x.id,
                        M { book: to, f: own(&x.fields), state: s, touch: s, sent: false, merged: false },
                    );
                    m.changes.entry(o.batch.unwrap()).or_default().insert(x.id, Was::Add { after: s });
                }
            }
            // duplicates merged
            12 => {
                let bk = [a, b][r.n(2)];
                let (g, _) = d.log_duplicates(bk, 5, 100).unwrap();
                if g.is_empty() {
                    continue;
                }
                let g = &g[r.n(g.len())];
                let mut group: Vec<i64> = g.qsos.iter().map(|q| q.id).collect();
                let keep = group.remove(r.n(group.len()));
                group.insert(0, keep);
                let o = go(&d, &ids(&[]), &Action::Merge { groups: vec![group.clone()] });
                let batch = o.batch.unwrap();
                let now = own(&d.qso(keep).unwrap().fields);
                for id in &group {
                    let was = &m.log[id].f;
                    for (k, v) in was {
                        let kept = now.get(k);
                        match k.as_str() {
                            "NOTES" | "COMMENT" => assert!(kept.unwrap().contains(v.as_str()), "{what}: {k}"),
                            "QSL_RCVD" if v == "Y" => assert_eq!(kept.unwrap(), "Y", "{what}"),
                            _ if *id == keep => assert_eq!(kept, Some(v), "{what}: {k}"),
                            _ => assert!(kept.is_some(), "{what}: {k} lost"),
                        }
                    }
                }
                let sent = group.iter().any(|i| m.log[i].sent);
                m.edit(Some(batch), keep, |x| {
                    x.f = now;
                    x.sent = sent;
                    x.merged = true;
                });
                m.merges.insert(batch, vec![group.clone()]);
                for id in &group[1..] {
                    m.log.get_mut(id).unwrap().merged = true;
                    m.delete(batch, *id);
                }
            }
            // undone
            13 => {
                let h = d.log_history(12);
                if h.is_empty() {
                    continue;
                }
                let h = &h[r.n(h.len())];
                assert_eq!(h.left as usize, m.changes.get(&h.id).map_or(0, |c| c.len()), "{what}: left of {h:?}");
                let trashed: HashSet<i64> = m.trash.keys().copied().collect();
                match d.log_undo(h.id) {
                    Err(e) => assert!(h.left == 0 && e == "undone already", "{what}: {e}"),
                    Ok(u) => {
                        let copies: Vec<(i64, M)> = m.log.iter().map(|(i, x)| (*i, x.clone())).collect();
                        assert_eq!((u.undone, u.refused), m.undo(h.id), "{what}: {h:?} {:?}", u.why);
                        // (a copy taken back that had been sent is among the deleted ones)
                        for (id, _, _) in trash_of(&d) {
                            if !trashed.contains(&id) && !m.trash.contains_key(&id) {
                                let x = copies.iter().find(|c| c.0 == id).unwrap().1.clone();
                                let b = trash_of(&d).into_iter().find(|t| t.0 == id).unwrap().1;
                                m.trash.insert(id, (x, b));
                                m.changes.entry(b).or_default().insert(id, Was::Gone);
                            }
                        }
                    }
                }
            }
            // restored
            14 => {
                let t: Vec<i64> = m.trash.keys().copied().collect();
                let v = r.pick(&t, 3);
                assert_eq!(d.log_restore(&v, None).unwrap().undone, v.len(), "{what}");
                for id in v {
                    m.restore(id);
                }
            }
            // the uploader: takes one, and hears back a few steps later; or catches up
            _ => {
                if let Some((j, e)) = flying.take() {
                    // (a logger that never answers: now and then it isn't known how that went)
                    match upload::one_way(&j.service) && r.n(4) == 0 {
                        true => d.log_job_unsure(&j, "cut off"),
                        false => d.log_job_done(&j, &j.fields, e),
                    }
                } else if r.n(3) > 0 {
                    let mut due = d.log_jobs_due(i64::MAX, 5000);
                    due.sort_by_key(|j| j.id);
                    if !due.is_empty() {
                        let j = due.remove(r.n(due.len()));
                        assert!(!upload::one_way(&j.service) || d.log_job_begin(&j));
                        let e = w.take(&j);
                        flying = Some((j, e));
                    }
                } else {
                    w.run(&d);
                    m.check_services(&d, &w, &what);
                }
            }
        }
        m.check(&d, &what);
        // (HL2TRX_LOG_TRACE=qrz: where each record there is claimed, step by step)
        if let Ok(service) = std::env::var("HL2TRX_LOG_TRACE") {
            let c = d.c.lock();
            for t in ["qso_log", "qso_trash"] {
                let mut s = c
                    .prepare(&format!(
                        "SELECT id, COALESCE(json_extract(sync, '$.{service}'), '-') || COALESCE('+' || json_extract(sync, '$._had.{service}'), ''), COALESCE((SELECT kind || rev FROM log_uploads u WHERE u.qso = {t}.id AND service = '{service}'), '') FROM {t}"
                    ))
                    .unwrap();
                let rows = s
                    .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))
                    .unwrap()
                    .map(Result::unwrap)
                    .collect::<Vec<_>>();
                for (id, e, u) in rows {
                    println!("TRACE {step} {kind} {t} {id} {e} {u}");
                }
            }
        }
    }
    if let Some((j, e)) = flying.take() {
        d.log_job_done(&j, &j.fields, e);
    }
    w.run(&d);
    m.check(&d, "the end");
    m.check_services(&d, &w, &format!("seed {seed}, the end"));
}

fn trash_of(d: &Db) -> Vec<(i64, i64, i64)> {
    let c = d.c.lock();
    let mut s = c.prepare("SELECT id, batch, book FROM qso_trash").unwrap();
    s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(Result::unwrap).collect()
}

#[test]
fn long_random_runs_lose_double_and_send_nothing_wrong() {
    // (HL2TRX_LOG_SEEDS=1000: many more, for a change here)
    let n = std::env::var("HL2TRX_LOG_SEEDS").ok().and_then(|v| v.parse().ok()).unwrap_or(25);
    let from = std::env::var("HL2TRX_LOG_SEED").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
    for seed in from..from + n {
        // (which run it was: a service's own refusal doesn't say)
        println!("seed {seed}");
        run(seed, 400);
    }
}

/// How long a log of 100,000 takes, on a file as the server's (run by hand: cargo test --release -p station --lib --
/// --ignored --nocapture a_log_of_100_000).
#[test]
#[ignore = "takes a while: for its times"]
fn a_log_of_100_000_is_quick() {
    let dir = std::env::temp_dir().join(format!("hl2trx-log-times-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let d = Db::open(Some(dir.join("log.db")));
    d.set_countries(crate::cty::Countries::parse(include_str!("../../../../../web/public/cty/cty.dat")));
    let (a, b) = (book(&d, "Main", "M9PSY"), book(&d, "Other", "M9PSY"));
    let mut t0 = std::time::Instant::now();
    let mut lap = |what: &str| {
        println!("{what}: {} ms", t0.elapsed().as_millis());
        t0 = std::time::Instant::now();
    };
    let pre = ["DL", "K", "VK", "JA", "G", "F", "I", "SP", "PY", "ZS"];
    let bands = [("20m", "14.074"), ("40m", "7.074"), ("15m", "21.074"), ("80m", "3.573")];
    let recs: Vec<Fields> = (0..100_000usize)
        .map(|i| {
            let (day, time) = crate::adif::date_time(1_600_000_000_000 + i as i64 * 1_800_000);
            let (band, mhz) = bands[i % 4];
            let call = format!(
                "{}{}{}{}",
                pre[i % 10],
                i % 9,
                (b'A' + (i % 26) as u8) as char,
                (b'A' + (i / 26 % 26) as u8) as char
            );
            f(&[
                ("CALL", &call),
                ("QSO_DATE", &day),
                ("TIME_ON", &time),
                ("BAND", band),
                ("FREQ", mhz),
                ("MODE", ["FT8", "CW", "SSB"][i % 3]),
                ("GRIDSQUARE", "JO31"),
                ("RST_SENT", "-10"),
                ("RST_RCVD", "-12"),
                ("NAME", "Some Name"),
                ("QTH", "Somewhere"),
                ("COMMENT", if i % 100 == 0 { "portable" } else { "" }),
                ("LOTW_QSL_RCVD", if i % 3 == 0 { "Y" } else { "N" }),
                ("STATION_CALLSIGN", "M9PSY"),
            ])
        })
        .collect();
    lap("made");
    d.qso_import(a, &recs).unwrap();
    lap("imported");
    let c = |field: &str, op: &str, value: &str| crate::logfilter::Cond {
        field: field.into(),
        op: op.into(),
        value: value.into(),
    };
    for (what, conds) in [
        ("no filter", vec![]),
        ("band", vec![c("band", "is", "20m")]),
        ("country", vec![c("country", "is", "Australia")]),
        ("CQ zone", vec![c("cq", "is", "14-16")]),
        ("not confirmed", vec![c("confirmed", "not", "any")]),
        ("comment", vec![c("comment", "has", "port")]),
        ("ADIF field", vec![c("QTH", "is", "nowhere")]),
        (
            "six together",
            vec![
                c("band", "is", "20m,40m"),
                c("mode", "is", "CW"),
                c("cont", "is", "EU"),
                c("date", "from", "2021-01-01"),
                c("confirmed", "not", "award"),
                c("grid", "is", "JO"),
            ],
        ),
    ] {
        let x = Filter(conds);
        let n = d.qsos_where(a, "", &x, 200, None).unwrap().len();
        lap(&format!("filter, {what}: a page ({n})"));
        let n = d.qsos_count(a, "", &x).unwrap();
        lap(&format!("filter, {what}: counted ({n})"));
    }
    let all = Select::Matching { book: a, q: String::new(), filter: Filter::default(), except: vec![] };
    let act = set(&[("TX_PWR", "5")]);
    let look = d.log_batch(&all, &act, None, true).unwrap();
    lap("a field set on all, looked at");
    let did = d.log_batch(&all, &act, Some(&look.stamp), false).unwrap();
    lap("... done");
    assert_eq!(d.log_undo(did.batch.unwrap()).unwrap().undone, 100_000);
    lap("... undone");
    let one = Select::Matching {
        book: a,
        q: String::new(),
        filter: Filter(vec![c("country", "is", "Australia")]),
        except: vec![],
    };
    let left = 100_000 - d.qsos_count(a, "", &Filter(vec![c("country", "is", "Australia")])).unwrap();
    go(&d, &one, &Action::Move { to: b });
    lap("a tenth moved (looked at and done)");
    let (g, n) = d.log_duplicates(a, 5, 200).unwrap();
    lap(&format!("duplicates looked for ({}, {n})", g.len()));
    let did = go(&d, &all, &Action::Delete);
    lap("the rest deleted (looked at and done)");
    assert_eq!(d.log_undo(did.batch.unwrap()).unwrap().undone as i64, left as i64);
    lap("... undone");
    // as much again with QRZ.com and Club Log on: all waiting to go, all sent, all to be deleted there
    on(&d, a, "qrz", 0);
    on(&d, a, "clublog", 0);
    go(&d, &all, &set(&[("TX_PWR", "6")]));
    lap("uploads on: a field set on all (looked at and done)");
    for s in ["qrz", "clublog"] {
        assert_eq!(d.log_queue_unsent(a, s).unwrap() as i64, left as i64);
    }
    lap("... all queued");
    let did = go(&d, &all, &Action::Delete);
    lap("... all deleted while they wait (looked at and done)");
    d.log_undo(did.batch.unwrap()).unwrap();
    lap("... undone");
    let mut w = World::default();
    let mut n = 0;
    loop {
        let jobs = d.log_jobs_due(i64::MAX, 500);
        if jobs.is_empty() {
            break;
        }
        for j in jobs {
            let e = w.take(&j);
            d.log_job_done(&j, &j.fields, e);
            n += 1;
        }
    }
    lap(&format!("... {n} sent"));
    let did = go(&d, &all, &Action::Delete);
    lap("... all deleted, there too (looked at and done)");
    d.log_undo(did.batch.unwrap()).unwrap();
    lap("... undone");
    assert!(d.log_jobs_due(i64::MAX, 5).is_empty(), "nothing to send for it");
    assert_eq!(d.qsos_count(a, "", &Filter::default()).unwrap(), left);
    drop(d);
    std::fs::remove_dir_all(&dir).unwrap();
}

fn at(d: &Db, id: i64, service: &str) -> String {
    d.qso(id).unwrap().up.get(service).and_then(|u| u["state"].as_str()).unwrap_or("").to_string()
}

/// The operator's other loggers can't replace a QSO, nor delete one: whatever is undone, restored or merged here,
/// each is sent it once, and one that may have it is never sent it again by itself.
#[test]
fn the_other_loggers_are_sent_a_qso_once_whatever_is_undone() {
    let d = Db::memory();
    let (a, b) = (book(&d, "Main", "M9PSY"), book(&d, "Other", "M9PSY"));
    for s in ["cloudlog", "dxkeeper"] {
        on(&d, a, s, 0);
        on(&d, b, s, 0);
    }
    let mut w = World::default();
    let due = || d.log_jobs_due(i64::MAX, 50).len();
    // one that may have arrived (the server stopped as it was going): deleted and restored, it still only may have
    let x = d.qso_add(a, &qso("G4ABC", "1200")).unwrap().id;
    let j = d.log_jobs_due(i64::MAX, 50).into_iter().find(|j| j.service == "dxkeeper").unwrap();
    assert!(d.log_job_begin(&j));
    w.take(&j);
    let gone = d.qso_delete(x).unwrap();
    d.log_undo(gone).unwrap();
    assert_eq!((at(&d, x, "dxkeeper").as_str(), at(&d, x, "cloudlog").as_str(), due()), ("unsure", "pending", 1));
    // ...and it did arrive, the answer late
    d.log_job_done(&j, &j.fields, Map::new());
    assert_eq!(at(&d, x, "dxkeeper"), "sent");
    w.run(&d);
    assert_eq!(at(&d, x, "cloudlog"), "sent");
    // an edit there's no sending: marked changed; undone: as sent
    let o = go(&d, &ids(&[x]), &set(&[("CALL", "G4ABD")]));
    assert_eq!((at(&d, x, "cloudlog").as_str(), due()), ("changed", 0));
    d.log_undo(o.batch.unwrap()).unwrap();
    assert_eq!((at(&d, x, "cloudlog").as_str(), due()), ("sent", 0));
    // a duplicate logged a minute later, both waiting; the first sent, then the two merged: the one kept isn't sent
    let y = d.qso_add(a, &qso("G4ABC", "1201")).unwrap().id;
    let o = go(&d, &ids(&[]), &Action::Merge { groups: vec![vec![y, x]] });
    assert_eq!((at(&d, y, "cloudlog"), at(&d, y, "dxkeeper"), due()), ("changed".into(), "changed".into(), 0));
    // ...and undone: each as it was, the second to go
    d.log_undo(o.batch.unwrap()).unwrap();
    assert_eq!((at(&d, x, "cloudlog"), at(&d, y, "cloudlog"), due()), ("sent".into(), "pending".into(), 2));
    w.run(&d);
    // merged into one that may have arrived elsewhere: so may the one kept
    let p = d.qso_add(a, &qso("G4XYZ", "1300")).unwrap().id;
    let q = d.qso_add(a, &qso("G4XYZ", "1301")).unwrap().id;
    let j = d.log_jobs_due(i64::MAX, 50).into_iter().find(|j| j.service == "dxkeeper" && j.qso == Some(q)).unwrap();
    assert!(d.log_job_begin(&j));
    w.take(&j);
    d.log_job_unsure(&j, "cut off");
    let o = go(&d, &ids(&[]), &Action::Merge { groups: vec![vec![p, q]] });
    assert_eq!(at(&d, p, "dxkeeper"), "unsure");
    d.log_undo(o.batch.unwrap()).unwrap();
    assert_eq!((at(&d, p, "dxkeeper"), at(&d, q, "dxkeeper")), ("pending".into(), "unsure".into()));
    w.run(&d);
    // a copy in another logbook says they have it, and isn't sent
    go(&d, &ids(&[x]), &Action::Copy { to: b });
    let c = d.qsos(b, "", 10, None)[0].id;
    assert_eq!((at(&d, c, "cloudlog").as_str(), due()), ("sent", 0));
    // one that may have arrived is the one kept, of one that did: undone, it still only may have
    let u = d.qso_add(a, &qso("G4RST", "1500")).unwrap().id;
    let j = d.log_jobs_due(i64::MAX, 50).into_iter().find(|j| j.service == "dxkeeper").unwrap();
    assert!(d.log_job_begin(&j));
    d.log_job_unsure(&j, "cut off");
    let v = d.qso_add(a, &qso("G4RST", "1501")).unwrap().id;
    w.run(&d);
    let o = go(&d, &ids(&[]), &Action::Merge { groups: vec![vec![u, v]] });
    assert_eq!(at(&d, u, "dxkeeper"), "changed");
    d.log_undo(o.batch.unwrap()).unwrap();
    assert_eq!((at(&d, u, "dxkeeper"), at(&d, v, "dxkeeper"), due()), ("unsure".into(), "sent".into(), 0));
    // deleted, restored and edited, all as it was going: it's there, as it was
    let e = d.qso_add(a, &qso("G4UVW", "1600")).unwrap().id;
    let j = d.log_jobs_due(i64::MAX, 50).into_iter().find(|j| j.service == "dxkeeper").unwrap();
    assert!(d.log_job_begin(&j));
    d.log_undo(d.qso_delete(e).unwrap()).unwrap();
    go(&d, &ids(&[e]), &set(&[("CALL", "G4UVX")]));
    d.log_job_done(&j, &j.fields, Map::new());
    assert_eq!(at(&d, e, "dxkeeper"), "changed");
    w.run(&d);
    // deleted as it was going, and it's known it never got there: restored, it goes
    let z = d.qso_add(a, &qso("G4LMN", "1400")).unwrap().id;
    let j = d.log_jobs_due(i64::MAX, 50).into_iter().find(|j| j.service == "dxkeeper").unwrap();
    assert!(d.log_job_begin(&j));
    let gone = d.qso_delete(z).unwrap();
    d.log_job_failed(&j, "refused", false, 0);
    d.log_undo(gone).unwrap();
    assert_eq!(at(&d, z, "dxkeeper"), "pending");
}
