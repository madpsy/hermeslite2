//! What the server is started with: the options the user wrote in a text file, and the menu's own choice (other
//! computers let in), which gives way to the user's.

use std::path::{Path, PathBuf};

/// The page's own address, unless the options give another (the server's default).
const LISTEN: &str = "127.0.0.1:8073";
/// Where other computers get the page, when they're let in.
pub const HTTPS_PORT: u16 = 8443;

pub const OPTIONS_TEXT: &str = "\
# The hl2trx server's options, on one line or several. Lines that start with # are ignored.
# After a change: Restart, in the menu of hl2trx's icon.
#
# --radio 192.168.1.67          a radio that isn't found by itself (repeat for several)
# --listen 127.0.0.1:8073       the address and port of the page on this computer
# --https 0.0.0.0:8443          the page for other computers (\"Let other computers use it\" in the menu does this)
# --cat 127.0.0.1:4532          CAT for programs on this computer only (likewise --cat-kenwood, --tci, --hpsdr, --otrsp)
# --mdns hl2trx                 answer for hl2trx.local on the network
#
# All of them: https://github.com/madpsy/hermeslite2/blob/main/transceiver/README.md
";

/// The words of the options file: split at spaces, with \"...\" and '...' kept together. (A backslash is itself:
/// Windows' paths have them.)
pub fn words(text: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for line in text.trim_start_matches('\u{feff}').lines() {
        if line.trim_start().starts_with('#') {
            continue;
        }
        let (mut word, mut quote) = (None::<String>, None);
        for c in line.chars() {
            match quote {
                Some(q) if c == q => quote = None,
                Some(_) => word.get_or_insert_default().push(c),
                None if c == '"' || c == '\'' => {
                    quote = Some(c);
                    word.get_or_insert_default();
                }
                None if c.is_whitespace() => out.extend(word.take()),
                None => word.get_or_insert_default().push(c),
            }
        }
        if quote.is_some() {
            return Err(format!("a quote isn't closed in: {}", line.trim()));
        }
        out.extend(word);
    }
    Ok(out)
}

/// The value of `--name VALUE` or `--name=VALUE` in the options.
pub fn value<'a>(words: &'a [String], name: &str) -> Option<&'a str> {
    words.iter().enumerate().find_map(|(i, w)| match w.strip_prefix(name)? {
        "" => words.get(i + 1).map(String::as_str),
        rest => rest.strip_prefix('='),
    })
}

fn has(words: &[String], name: &str) -> bool {
    words.iter().any(|w| w.strip_prefix(name).is_some_and(|r| r.is_empty() || r.starts_with('=')))
}

/// The server's whole command line.
pub fn arguments(options: &[String], db: Option<&Path>, others: bool) -> Vec<String> {
    let mut a = options.to_vec();
    if let Some(db) = db.filter(|_| !has(options, "--db")) {
        a.extend(["--db".into(), db.display().to_string()]);
    }
    if others && !has(options, "--https") {
        a.extend(["--https".into(), format!("0.0.0.0:{HTTPS_PORT}")]);
    }
    for f in ["--no-open", "--stop-with-stdin"] {
        if !has(options, f) {
            a.push(f.into());
        }
    }
    a
}

/// The options that say which database and password are used, for asking about the password.
pub fn password_arguments(options: &[String], db: Option<&Path>) -> Vec<String> {
    let mut a = Vec::new();
    match (value(options, "--db"), db) {
        (Some(d), _) => a.extend(["--db".into(), d.to_string()]),
        (None, Some(d)) => a.extend(["--db".into(), d.display().to_string()]),
        _ => {}
    }
    if let Some(t) = value(options, "--token") {
        a.extend(["--token".into(), t.to_string()]);
    }
    a
}

fn listen(options: &[String]) -> (String, u16) {
    let a: Option<std::net::SocketAddr> = value(options, "--listen").unwrap_or(LISTEN).parse().ok();
    let a = a.unwrap_or_else(|| LISTEN.parse().expect("an address"));
    match a.ip() {
        ip if ip.is_unspecified() => ("127.0.0.1".into(), a.port()),
        std::net::IpAddr::V6(ip) => (format!("[{ip}]"), a.port()),
        ip => (ip.to_string(), a.port()),
    }
}

/// The page's address on this computer.
pub fn page(options: &[String]) -> String {
    let (host, port) = listen(options);
    format!("http://{host}:{port}/")
}

/// The same, with a one-time link for a phone made as it opens.
pub fn phone_page(options: &[String]) -> String {
    page(options) + "?connect"
}

pub fn page_socket(options: &[String]) -> String {
    let (host, port) = listen(options);
    format!("{host}:{port}")
}

/// The port other computers get the page at, if they can.
pub fn https_port(options: &[String], others: bool) -> Option<u16> {
    match value(options, "--https") {
        Some("off") => None,
        Some(a) => a.parse::<std::net::SocketAddr>().ok().filter(|a| !a.ip().is_loopback()).map(|a| a.port()),
        None => others.then_some(HTTPS_PORT),
    }
}

/// The files the app keeps, in one folder.
pub struct Files {
    pub dir: PathBuf,
}

impl Files {
    pub fn options(&self) -> PathBuf {
        self.dir.join("server-options.txt")
    }
    pub fn log(&self) -> PathBuf {
        self.dir.join("server.log")
    }
    fn others_file(&self) -> PathBuf {
        self.dir.join("other-computers")
    }

    /// Whether other computers are let in (chosen in the menu, kept as a file that's there or not).
    pub fn others(&self) -> bool {
        self.others_file().exists()
    }
    pub fn set_others(&self, on: bool) -> std::io::Result<()> {
        if on {
            return std::fs::write(self.others_file(), "");
        }
        match std::fs::remove_file(self.others_file()) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    /// The folder and the options file, made if they aren't there.
    pub fn make(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        if !self.options().exists() {
            let nl = if cfg!(windows) { "\r\n" } else { "\n" };
            std::fs::write(self.options(), OPTIONS_TEXT.replace('\n', nl))?;
        }
        Ok(())
    }
    pub fn read_options(&self) -> Result<Vec<String>, String> {
        let text = std::fs::read_to_string(self.options()).map_err(|e| format!("{}: {e}", self.options().display()))?;
        words(&text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(s: &str) -> Vec<String> {
        words(s).unwrap()
    }

    #[test]
    fn the_options_files_words() {
        assert_eq!(w("--radio 10.0.0.2\r\n  --cat off\n"), ["--radio", "10.0.0.2", "--cat", "off"]);
        assert_eq!(w("\u{feff}# --radio 1.2.3.4\n   # x\n\n"), [""; 0]);
        assert_eq!(
            w(r#"--db "C:\My radio\a.db" --token 'a b' ''"#),
            ["--db", r"C:\My radio\a.db", "--token", "a b", ""]
        );
        assert!(words("--db \"C:\\x").is_err());
        // (what the file says to begin with changes nothing)
        assert!(w(OPTIONS_TEXT).is_empty());
    }

    #[test]
    fn the_command_line() {
        let run = ["--no-open", "--stop-with-stdin"];
        assert_eq!(arguments(&[], None, false), run);
        assert_eq!(arguments(&[], None, true), ["--https", "0.0.0.0:8443", run[0], run[1]]);
        // The user's own come first, and aren't given twice (the server would refuse that).
        assert_eq!(arguments(&w("--https=0.0.0.0:443 --no-open"), None, true), ["--https=0.0.0.0:443", run[0], run[1]]);
        assert_eq!(arguments(&w("--db x"), Some(Path::new("y")), false), ["--db", "x", run[0], run[1]]);
        assert_eq!(arguments(&[], Some(Path::new("y")), false), ["--db", "y", run[0], run[1]]);
        // (another option that starts the same isn't it)
        assert_eq!(arguments(&w("--https-x 1"), None, true)[2], "--https");
    }

    #[test]
    fn the_page_and_its_port_for_others() {
        assert_eq!(page(&[]), "http://127.0.0.1:8073/");
        assert_eq!(page(&w("--listen 0.0.0.0:80")), "http://127.0.0.1:80/");
        assert_eq!(page(&w("--listen=[::1]:9000")), "http://[::1]:9000/");
        assert_eq!(phone_page(&[]), "http://127.0.0.1:8073/?connect");
        assert_eq!(page_socket(&w("--listen 192.168.1.5:9")), "192.168.1.5:9");
        assert_eq!(https_port(&[], false), None);
        assert_eq!(https_port(&[], true), Some(8443));
        assert_eq!(https_port(&w("--https 0.0.0.0:443"), false), Some(443));
        assert_eq!(https_port(&w("--https 127.0.0.1:443"), true), None);
        assert_eq!(https_port(&w("--https off"), true), None);
    }

    #[test]
    fn the_password_asked_of_the_same_database() {
        assert_eq!(
            password_arguments(&w("--radio 1.2.3.4 --db x --token=t"), Some(Path::new("y"))),
            ["--db", "x", "--token", "t"]
        );
        assert_eq!(password_arguments(&[], Some(Path::new("y"))), ["--db", "y"]);
        assert!(password_arguments(&w("--no-controllers"), None).is_empty());
    }

    #[test]
    fn the_files() {
        let f = Files { dir: std::env::temp_dir().join(format!("hl2trx-tray-{}", std::process::id())) };
        f.make().unwrap();
        assert!(f.read_options().unwrap().is_empty());
        std::fs::write(f.options(), "--cat off").unwrap();
        f.make().unwrap();
        assert_eq!(f.read_options().unwrap(), ["--cat", "off"]);
        assert!(!f.others());
        f.set_others(true).unwrap();
        assert!(f.others());
        f.set_others(false).unwrap();
        f.set_others(false).unwrap();
        assert!(!f.others());
        std::fs::remove_dir_all(&f.dir).unwrap();
    }
}
