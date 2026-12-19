//! `--set-password`: the remote-access password set from the command line, asked for twice (not shown), or generated
//! (`--set-password auto`), checked against the same rule as the page's (`access::password_problem`), kept in the
//! database, and then the program ends: the server is started again without it.
//!
//! The server holds a lock beside its database while it runs ([`lock`]): it keeps its settings in memory and writes
//! them back whole, so a password set here while it ran would be overwritten. Setting one is refused then, and so is a
//! second server on the same database.

use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};

/// The lock file beside a database.
pub fn lock_path(db: &station::db::Db) -> Option<PathBuf> {
    db.dir().map(|d| d.join("hl2trx.lock"))
}

/// Hold the database's lock for as long as the file returned lives. None where there's nothing to lock (no folder, or
/// one where the file can't be made: then nothing stops a second user, as before). Err: another holds it.
pub fn lock(db: &station::db::Db) -> Result<Option<File>, String> {
    let Some(p) = lock_path(db) else { return Ok(None) };
    let f = match std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&p) {
        Ok(f) => f,
        Err(e) => {
            tracing::warn!("{}: {e}: two servers on this database won't be told apart", p.display());
            return Ok(None);
        }
    };
    match f.try_lock() {
        Ok(()) => Ok(Some(f)),
        Err(TryLockError::WouldBlock) => Err(format!(
            "another hl2trx is using the database {} (it holds {}): stop it first",
            db.path().map(|p| p.display().to_string()).unwrap_or_default(),
            p.display()
        )),
        Err(TryLockError::Error(e)) => {
            tracing::warn!("{}: {e}: two servers on this database won't be told apart", p.display());
            Ok(None)
        }
    }
}

/// How the password is to be had: asked for (the option alone) or generated ("auto"). Anything else is refused: a
/// password given on the command line would be kept in the shell's history and shown to every user in the process list.
pub fn how(given: &str) -> Result<bool, String> {
    match given {
        "ask" => Ok(false),
        "auto" => Ok(true),
        _ => Err("--set-password takes no value (you're asked for the password, twice) or auto (one is made): a password typed on the command line would be kept in the shell's history".into()),
    }
}

/// Set it, and say what to do next. The exit code: 0 set, 1 not.
pub fn run(db: std::sync::Arc<station::db::Db>, given: &str, overridden: bool) -> i32 {
    let auto = match how(given) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    if let Some(e) = owner_problem(db.path()) {
        eprintln!("{e}");
        return 1;
    }
    let pw = if auto {
        crate::access::generate_password()
    } else {
        match ask() {
            Some(p) => p,
            None => return 1,
        }
    };
    station::store_access_token(db.clone(), station::legacy_path(), Some(pw.clone()));
    let at = db.path().map(|p| p.display().to_string()).unwrap_or_default();
    if auto {
        println!(
            "The remote-access password is now:\n\n    {pw}\n\nKeep it somewhere safe (--show-password shows it again; --set-password sets another)."
        );
    } else {
        println!("The remote-access password is set.");
    }
    println!(
        "It's kept in {at}. Start the server again, without --set-password (as a service: sudo systemctl start hl2trx)."
    );
    if overridden {
        println!(
            "Note: a password is also given with --token or HL2TRX_TOKEN: while it is, it's that one the server uses, not this."
        );
    }
    0
}

/// Asked for twice, not shown; again (up to three times) when it breaks the rule or the two differ. None: given up, or
/// there's no terminal to ask on.
fn ask() -> Option<String> {
    println!("A new remote-access password: {}.", crate::access::RULE);
    for _ in 0..3 {
        let one = match rpassword::prompt_password("Password: ") {
            Ok(p) => p.trim().to_string(),
            Err(e) => {
                eprintln!("it can't be asked for here ({e}): run this in a terminal, or use --set-password auto");
                return None;
            }
        };
        if let Some(e) = crate::access::password_problem(&one) {
            eprintln!("It needs {e}. Again:");
            continue;
        }
        let two = rpassword::prompt_password("The same again: ").map(|p| p.trim().to_string()).unwrap_or_default();
        if one != two {
            eprintln!("The two weren't the same. Again:");
            continue;
        }
        return Some(one);
    }
    eprintln!("No password set.");
    None
}

/// Run by root on a database that's someone else's (a service's), it would leave files of root's beside it (the
/// database's journal, the lock) that the service can't open: refused, saying how to run it as that user instead.
#[cfg(unix)]
fn owner_problem(db: Option<&Path>) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    let db = db?;
    // SAFETY: geteuid has no preconditions.
    if unsafe { libc::geteuid() } != 0 {
        return None;
    }
    let owner = std::fs::metadata(db).ok()?.uid();
    if owner == 0 {
        return None;
    }
    // SAFETY: getpwuid returns null or a pointer to a static record, read at once.
    let name = unsafe {
        let p = libc::getpwuid(owner);
        if p.is_null() { None } else { std::ffi::CStr::from_ptr((*p).pw_name).to_str().ok().map(str::to_owned) }
    }
    .unwrap_or_else(|| owner.to_string());
    let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_else(|_| "hl2trx".into());
    Some(format!(
        "{} belongs to {name}: run this as {name}, so that the files it makes stay theirs:\n\n    sudo -u {name} {exe} --db {} --set-password",
        db.display(),
        db.display()
    ))
}

#[cfg(not(unix))]
fn owner_problem(_db: Option<&Path>) -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_asked_or_auto() {
        assert_eq!(how("ask"), Ok(false));
        assert_eq!(how("auto"), Ok(true));
        assert!(how("hunter2hunter2").is_err() && how("").is_err() && how("AUTO").is_err());
    }

    /// The lock: one holder at a time, free again when it goes; a password set while a server runs is refused.
    #[test]
    fn one_holder_of_a_database() {
        let dir = std::env::temp_dir().join(format!("hl2trx-lock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = std::sync::Arc::new(station::db::Db::open(Some(dir.join("hl2trx.db"))));
        let held = lock(&db).unwrap();
        assert!(held.is_some());
        let e = lock(&db).unwrap_err();
        assert!(e.contains("another hl2trx") && e.contains("hl2trx.db"), "{e}");
        drop(held);
        assert!(lock(&db).unwrap().is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Set, it's what the server reads at its next start.
    #[test]
    fn auto_sets_one_that_meets_the_rule() {
        let dir = std::env::temp_dir().join(format!("hl2trx-setpw-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("hl2trx.db");
        let db = std::sync::Arc::new(station::db::Db::open(Some(path.clone())));
        assert_eq!(run(db.clone(), "auto", false), 0);
        assert_eq!(run(db, "something", false), 1);
        let again = std::sync::Arc::new(station::db::Db::open(Some(path)));
        let st = station::Station::new(again, None, vec![], engine::Options::default());
        let pw = st.access_token().expect("kept");
        assert_eq!(crate::access::password_problem(&pw), None, "{pw}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
