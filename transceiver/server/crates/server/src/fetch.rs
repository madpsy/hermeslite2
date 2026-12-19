//! A file downloaded whole and checked against the size and SHA-256 pinned for it, for what isn't in the build: the
//! speech models, the tunnel's helper.

use sha2::Digest;
use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;

/// What is being fetched, as the messages name it.
pub struct What {
    /// ("speech model")
    pub thing: &'static str,
    /// ("the models' site")
    pub site: &'static str,
}

pub fn hex(h: impl AsRef<[u8]>) -> String {
    h.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

pub fn file_sha(p: &Path) -> Option<String> {
    let mut f = std::fs::File::open(p).ok()?;
    let mut h = sha2::Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        match f.read(&mut buf).ok()? {
            0 => return Some(hex(h.finalize())),
            n => h.update(&buf[..n]),
        }
    }
}

impl What {
    fn http(&self, e: ureq::Error) -> String {
        let (site, thing) = (self.site, self.thing);
        match e {
            ureq::Error::StatusCode(c) => format!("{site} answered HTTP {c}"),
            ureq::Error::Timeout(_) => format!("{site} didn't answer in time"),
            ureq::Error::HostNotFound => {
                format!("{site} wasn't found: the server needs the internet once, to download the {thing}")
            }
            ureq::Error::ConnectionFailed => {
                format!("couldn't connect to {site}: the server needs the internet once, to download the {thing}")
            }
            _ => format!("couldn't reach {site}"),
        }
    }

    pub fn disk(&self, dir: &Path, e: std::io::Error) -> String {
        format!("the {} couldn't be kept in {}: {e}", self.thing, dir.display())
    }

    /// `url` into `to` (a name of its own while it arrives), if it's what it should be. `step` is told of each piece
    /// (its bytes) and says whether to go on.
    pub fn get(
        &self,
        url: &str,
        size: u64,
        sha256: &str,
        to: &Path,
        step: &mut dyn FnMut(u64) -> bool,
    ) -> Result<(), String> {
        let thing = self.thing;
        let disk = |e: std::io::Error| self.disk(to.parent().unwrap_or(to), e);
        // (no limit on the whole: it's tens of MB, over whatever the line is)
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
            .user_agent(concat!("hl2trx/", env!("CARGO_PKG_VERSION")))
            .build()
            .into();
        let mut r = agent.get(url).call().map_err(|e| self.http(e))?;
        let mut body = r.body_mut().as_reader();
        let mut out = std::fs::File::create(to).map_err(disk)?;
        let mut h = sha2::Sha256::new();
        let mut buf = vec![0u8; 1 << 16];
        let mut got = 0u64;
        loop {
            let k = body.read(&mut buf).map_err(|_| "The download was cut short. Try again.".to_string())?;
            if !step(k as u64) {
                return Err("cancelled".into());
            }
            if k == 0 {
                break;
            }
            got += k as u64;
            if got > size {
                return Err(format!("The download was larger than the {thing} should be, so it was thrown away."));
            }
            h.update(&buf[..k]);
            out.write_all(&buf[..k]).map_err(disk)?;
        }
        if got != size {
            return Err(format!("The download stopped short ({got} of {size} bytes). Try again."));
        }
        if hex(h.finalize()) != sha256 {
            return Err(format!(
                "The download did not match the {thing} it should be, so it was thrown away. Try again."
            ));
        }
        out.sync_all().map_err(disk)
    }
}
