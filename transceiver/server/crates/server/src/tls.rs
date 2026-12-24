//! The page over https, for other computers: browsers give a microphone only to a secure page (https, or localhost).
//!
//! The server is its own certificate authority: on first use it makes one, and with it a certificate for this
//! computer's names and addresses, made again when those change or it nears its end. A browser warns of it once; or
//! never, where the authority (`/ca.crt`) has been installed.

use axum::extract::connect_info::Connected;
use axum::serve::{IncomingStream, Listener};
use parking_lot::Mutex;
use rcgen::{
    BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair, KeyUsagePurpose,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use time::OffsetDateTime;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_rustls::rustls::pki_types::pem::PemObject;
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer};
use tokio_rustls::rustls::server::{ClientHello, ResolvesServerCert};
use tokio_rustls::rustls::sign::CertifiedKey;
use tokio_rustls::rustls::{self, ServerConfig};
use tokio_rustls::{TlsAcceptor, server::TlsStream};

type Error = Box<dyn std::error::Error + Send + Sync>;

const DAY: i64 = 86_400;
/// The longest browsers take for a server's certificate (398 days), less one.
const LEAF_DAYS: i64 = 397;
const RENEW_DAYS: i64 = 30;
const CA_DAYS: i64 = 3650;
/// Addresses kept in the certificate from before (a laptop's other networks), so going back to one needs no new one.
const MOST_NAMES: usize = 24;
const HANDSHAKE: Duration = Duration::from_secs(10);

/// What the kept certificate is for.
#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
struct Made {
    names: Vec<String>,
    /// When it ends, Unix seconds.
    until: i64,
}

/// The names a page here may be asked by: localhost, the computer's, and its addresses (not IPv6: those change daily;
/// its name serves there).
fn names(host: Option<&str>, addrs: impl IntoIterator<Item = IpAddr>) -> Vec<String> {
    let mut v = vec!["localhost".to_string(), "127.0.0.1".into(), "::1".into()];
    // (a name with anything else in it can't be in a certificate or an address)
    if let Some(h) = host.map(|h| h.trim_end_matches('.').to_ascii_lowercase())
        && !h.is_empty()
        && h.split('.').all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
    {
        let bare = h.split('.').next().unwrap_or(&h);
        v.extend([h.clone(), bare.to_string(), format!("{bare}.local")]);
    }
    let addrs: BTreeSet<_> = addrs
        .into_iter()
        .filter(|a| matches!(a, IpAddr::V4(a) if !a.is_loopback() && !a.is_link_local() && !a.is_unspecified()))
        .collect();
    v.extend(addrs.iter().map(|a| a.to_string()));
    let mut seen = BTreeSet::new();
    v.retain(|n| seen.insert(n.clone()));
    v
}

pub fn host() -> Option<String> {
    sysinfo::System::host_name().ok()
}

/// A name the server answers for itself (--mdns: NAME.local), in the certificate too.
static ALSO: std::sync::OnceLock<String> = std::sync::OnceLock::new();

pub fn also_named(name: &str) {
    let _ = ALSO.set(name.to_ascii_lowercase());
}

fn here() -> Vec<String> {
    let nets = sysinfo::Networks::new_with_refreshed_list();
    let mut v = names(
        host().as_deref(),
        nets.iter().flat_map(|n| n.values()).flat_map(|n| n.ip_networks().iter().map(|i| i.addr)),
    );
    if let Some(n) = ALSO.get()
        && !v.contains(n)
    {
        v.insert(3, n.clone());
    }
    v
}

/// The names to make a new certificate for, or None while the one kept (`made`) does.
fn due(made: &Made, now_names: &[String], now: i64) -> Option<Vec<String>> {
    if made.until - now > RENEW_DAYS * DAY && now_names.iter().all(|n| made.names.contains(n)) {
        return None;
    }
    let mut v = now_names.to_vec();
    for n in &made.names {
        if v.len() < MOST_NAMES && !v.contains(n) {
            v.push(n.clone());
        }
    }
    Some(v)
}

/// Written whole or not at all; a key readable by its owner only.
fn write(path: &Path, text: &str, secret: bool) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = path.with_extension("new");
    let _ = std::fs::remove_file(&tmp);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    if secret {
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    }
    // (on Windows the user's own data directory is closed to others already)
    #[cfg(not(unix))]
    let _ = secret;
    let mut f = o.open(&tmp)?;
    f.write_all(text.as_bytes())?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, path)
}

/// The authority and the certificate in use, kept in a directory.
pub struct Certs {
    dir: PathBuf,
    ca_pem: String,
    made: Mutex<Made>,
    current: Mutex<Arc<CertifiedKey>>,
}

impl std::fmt::Debug for Certs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Certs").field("dir", &self.dir).finish()
    }
}

impl ResolvesServerCert for Certs {
    fn resolve(&self, _: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        Some(self.current.lock().clone())
    }
}

impl Certs {
    pub fn open(dir: &Path) -> Result<Arc<Certs>, Error> {
        Self::open_for(dir, &here(), OffsetDateTime::now_utc())
    }

    fn open_for(dir: &Path, names: &[String], now: OffsetDateTime) -> Result<Arc<Certs>, Error> {
        std::fs::create_dir_all(dir)?;
        let (ca, key) = (dir.join("ca.crt"), dir.join("ca.key"));
        // (the key first: an authority is there when its certificate is)
        let ca_pem = if ca.exists() {
            std::fs::read_to_string(&ca)?
        } else {
            let k = KeyPair::generate()?;
            let pem = new_ca(&k, host().as_deref(), now)?;
            write(&key, &k.serialize_pem(), true)?;
            write(&ca, &pem, false)?;
            pem
        };
        let kept = || -> Option<(Made, Arc<CertifiedKey>)> {
            let made = serde_json::from_str(&std::fs::read_to_string(dir.join("server.json")).ok()?).ok()?;
            Some((made, load(&std::fs::read_to_string(dir.join("server.pem")).ok()?).ok()?))
        };
        let (made, current) = match kept() {
            Some((m, c)) if due(&m, names, now.unix_timestamp()).is_none() => (m, c),
            k => issue(
                dir,
                &ca_pem,
                due(&k.map(|k| k.0).unwrap_or_default(), names, now.unix_timestamp()).unwrap_or_else(|| names.to_vec()),
                now,
            )?,
        };
        Ok(Arc::new(Certs { dir: dir.to_path_buf(), ca_pem, made: Mutex::new(made), current: Mutex::new(current) }))
    }

    /// A new certificate if the one in use no longer does.
    fn renew(&self, names: &[String], now: OffsetDateTime) -> Result<bool, Error> {
        let Some(names) = due(&self.made.lock(), names, now.unix_timestamp()) else { return Ok(false) };
        let (made, current) = issue(&self.dir, &self.ca_pem, names, now)?;
        *self.made.lock() = made;
        *self.current.lock() = current;
        Ok(true)
    }

    pub fn ca_pem(&self) -> &str {
        &self.ca_pem
    }

    /// The authority's SHA-256 fingerprint, as browsers and systems show it.
    pub fn fingerprint(&self) -> String {
        let der = CertificateDer::from_pem_slice(self.ca_pem.as_bytes()).map(|d| d.to_vec()).unwrap_or_default();
        Sha256::digest(&der).iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":")
    }
}

fn new_ca(key: &KeyPair, host: Option<&str>, now: OffsetDateTime) -> Result<String, Error> {
    let mut p = CertificateParams::default();
    p.distinguished_name
        .push(DnType::CommonName, format!("hl2trx on {}", host.filter(|h| h.is_ascii()).unwrap_or("this computer")));
    p.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    p.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign, KeyUsagePurpose::DigitalSignature];
    p.not_before = now - time::Duration::days(1);
    p.not_after = now + time::Duration::days(CA_DAYS);
    Ok(p.self_signed(key)?.pem())
}

/// A certificate for `names`, by the authority in `dir`, kept there.
fn issue(
    dir: &Path,
    ca_pem: &str,
    names: Vec<String>,
    now: OffsetDateTime,
) -> Result<(Made, Arc<CertifiedKey>), Error> {
    let issuer = Issuer::from_ca_cert_pem(ca_pem, KeyPair::from_pem(&std::fs::read_to_string(dir.join("ca.key"))?)?)?;
    let key = KeyPair::generate()?;
    let mut p = CertificateParams::new(names.clone())?;
    p.distinguished_name.push(DnType::CommonName, "hl2trx");
    p.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    p.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    p.use_authority_key_identifier_extension = true;
    p.not_before = now - time::Duration::days(1);
    p.not_after = now + time::Duration::days(LEAF_DAYS - 1);
    let pem = format!("{}{}", p.signed_by(&key, &issuer)?.pem(), key.serialize_pem());
    let made = Made { names, until: p.not_after.unix_timestamp() };
    let current = load(&pem)?;
    write(&dir.join("server.pem"), &pem, true)?;
    write(&dir.join("server.json"), &serde_json::to_string(&made)?, false)?;
    Ok((made, current))
}

/// A certificate and its key, from one PEM.
fn load(pem: &str) -> Result<Arc<CertifiedKey>, Error> {
    let cert = CertificateDer::from_pem_slice(pem.as_bytes())?;
    let key = PrivateKeyDer::from_pem_slice(pem.as_bytes())?;
    Ok(Arc::new(CertifiedKey::new(vec![cert], rustls::crypto::aws_lc_rs::sign::any_supported_type(&key)?)))
}

fn config(certs: Arc<Certs>) -> Result<ServerConfig, Error> {
    let mut c = ServerConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_cert_resolver(certs);
    // (WebSockets need HTTP/1.1)
    c.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(c)
}

/// Who asks, over https: axum's own only knows its own listeners.
#[derive(Clone, Copy, Debug)]
pub struct Peer(pub SocketAddr);

impl Connected<IncomingStream<'_, Https>> for Peer {
    fn connect_info(s: IncomingStream<'_, Https>) -> Self {
        Peer(*s.remote_addr())
    }
}

/// A port that speaks https, and sends a browser that came by http there.
pub struct Https {
    local: SocketAddr,
    ready: mpsc::Receiver<(TlsStream<TcpStream>, SocketAddr)>,
}

impl Https {
    pub async fn bind(addr: SocketAddr, certs: Arc<Certs>) -> Result<Https, Error> {
        let acceptor = TlsAcceptor::from(Arc::new(config(certs.clone())?));
        let tcp = TcpListener::bind(addr).await?;
        let local = tcp.local_addr()?;
        let (tx, ready) = mpsc::channel(16);
        let pem: Arc<str> = certs.ca_pem().into();
        tokio::spawn(async move {
            loop {
                let (s, peer) = tokio::select! {
                    _ = tx.closed() => return,
                    r = tcp.accept() => match r {
                        Ok(a) => a,
                        // (out of files, or the client left at once: not a reason to stop, nor to spin)
                        Err(_) => { tokio::time::sleep(Duration::from_millis(100)).await; continue }
                    },
                };
                // Each on its own: one slow to greet holds no one else up.
                let (tx, acceptor, pem) = (tx.clone(), acceptor.clone(), pem.clone());
                tokio::spawn(async move {
                    let _ = s.set_nodelay(true);
                    if let Ok(Some(s)) = tokio::time::timeout(HANDSHAKE, greet(s, acceptor, &pem)).await {
                        let _ = tx.send((s, peer)).await;
                    }
                });
            }
        });
        // The certificate follows the computer's addresses.
        let certs = Arc::downgrade(&certs);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(60)).await;
                let Some(c) = certs.upgrade() else { return };
                match tokio::task::spawn_blocking(move || c.renew(&here(), OffsetDateTime::now_utc())).await {
                    Ok(Ok(true)) => tracing::info!(
                        "https: a new certificate (this computer's addresses changed, or the old one was ending)"
                    ),
                    Ok(Err(e)) => tracing::warn!("https: no new certificate: {e}"),
                    _ => {}
                }
            }
        });
        Ok(Https { local, ready })
    }
}

impl Listener for Https {
    type Io = TlsStream<TcpStream>;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        match self.ready.recv().await {
            Some(c) => c,
            None => std::future::pending().await,
        }
    }

    fn local_addr(&self) -> std::io::Result<Self::Addr> {
        Ok(self.local)
    }
}

/// The TLS greeting; or, to a browser that asked in plain http (an address typed without https://), where to go.
async fn greet(mut s: TcpStream, acceptor: TlsAcceptor, ca_pem: &str) -> Option<TlsStream<TcpStream>> {
    let mut first = [0u8; 1];
    if s.peek(&mut first).await.ok()? == 0 {
        return None;
    }
    // (22: a TLS handshake record)
    if first[0] == 22 {
        return acceptor.accept(s).await.ok();
    }
    let mut req = Vec::new();
    let mut buf = [0u8; 1024];
    while req.len() < 16_384 && !req.windows(4).any(|w| w == b"\r\n\r\n") {
        match s.read(&mut buf).await.ok()? {
            0 => return None,
            n => req.extend_from_slice(&buf[..n]),
        }
    }
    s.write_all(plain(&String::from_utf8_lossy(&req), ca_pem).as_bytes()).await.ok()?;
    let _ = s.shutdown().await;
    None
}

/// The answer to a plain http request on the https port: the authority's certificate (a device has to have it before
/// it trusts https), or the same address over https.
fn plain(req: &str, ca_pem: &str) -> String {
    let path =
        req.split(' ').nth(1).filter(|p| p.starts_with('/') && p.bytes().all(|b| b.is_ascii_graphic())).unwrap_or("/");
    if path == "/ca.crt" {
        return format!(
            "HTTP/1.1 200 OK\r\nContent-Type: {CA_TYPE}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{ca_pem}",
            ca_pem.len()
        );
    }
    let host = req
        .lines()
        .skip(1)
        .take_while(|l| !l.is_empty())
        .find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case("host")).map(|(_, v)| v.trim()))
        .filter(|h| !h.is_empty() && h.bytes().all(|b| b.is_ascii_alphanumeric() || b".-:[]".contains(&b)));
    match host {
        Some(h) => format!(
            "HTTP/1.1 307 Temporary Redirect\r\nLocation: https://{h}{path}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        ),
        None => "HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into(),
    }
}

pub const CA_TYPE: &str = "application/x-x509-ca-cert";

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hl2trx-tls-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn v(n: &[&str]) -> Vec<String> {
        n.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_names_it_is_for() {
        let ips = ["192.168.9.54", "127.0.0.1", "169.254.3.4", "fe80::1", "2001:db8::5", "10.0.0.2", "192.168.9.54"]
            .map(|a| a.parse().unwrap());
        assert_eq!(
            names(Some("Shack-PC.lan"), ips),
            v(&[
                "localhost",
                "127.0.0.1",
                "::1",
                "shack-pc.lan",
                "shack-pc",
                "shack-pc.local",
                "10.0.0.2",
                "192.168.9.54"
            ])
        );
        assert_eq!(names(Some("mac.local"), []), v(&["localhost", "127.0.0.1", "::1", "mac.local", "mac"]));
        assert_eq!(names(Some("Bob’s PC"), []).len(), 3);
        assert_eq!(names(None, []).len(), 3);
    }

    #[test]
    fn made_again_only_when_needed() {
        let made = Made { names: v(&["localhost", "a", "10.0.0.1"]), until: 100 * DAY };
        assert_eq!(due(&made, &v(&["localhost", "a"]), 0), None, "fewer addresses");
        assert_eq!(
            due(&made, &v(&["localhost", "a", "10.0.0.2"]), 0),
            Some(v(&["localhost", "a", "10.0.0.2", "10.0.0.1"]))
        );
        assert!(due(&made, &v(&["localhost"]), 69 * DAY).is_none());
        assert!(due(&made, &v(&["localhost"]), 70 * DAY).is_some());
        let many = Made { names: (0..40).map(|i| format!("n{i}")).collect(), until: 100 * DAY };
        assert_eq!(due(&many, &v(&["new"]), 0).unwrap().len(), MOST_NAMES);
    }

    #[test]
    fn kept_and_renewed_by_the_same_authority() {
        let d = dir("kept");
        let t = OffsetDateTime::now_utc();
        let a = Certs::open_for(&d, &v(&["localhost", "10.0.0.1"]), t).unwrap();
        let leaf = |c: &Certs| c.current.lock().cert[0].to_vec();
        let b = Certs::open_for(&d, &v(&["localhost", "10.0.0.1"]), t).unwrap();
        assert_eq!(leaf(&a), leaf(&b), "the same one after a restart");
        assert!(!b.renew(&v(&["localhost"]), t).unwrap());
        assert!(b.renew(&v(&["localhost", "10.0.0.2"]), t).unwrap());
        assert_ne!(leaf(&a), leaf(&b));
        assert_eq!(a.fingerprint(), b.fingerprint());
        assert_eq!(b.fingerprint().len(), 95);
        #[cfg(unix)]
        for f in ["ca.key", "server.pem"] {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(d.join(f)).unwrap().permissions().mode() & 0o777, 0o600, "{f}");
        }
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn plain_http_is_sent_to_https() {
        let r = |s: &str| plain(s, "PEM");
        assert!(
            r("GET /?s=1 HTTP/1.1\r\nHost: 192.168.9.54:8443\r\n\r\n")
                .contains("\r\nLocation: https://192.168.9.54:8443/?s=1\r\n")
        );
        assert!(r("GET /ca.crt HTTP/1.1\r\nHost: x\r\n\r\n").ends_with("\r\n\r\nPEM"));
        assert!(r("GET / HTTP/1.1\r\n\r\n").starts_with("HTTP/1.1 400"));
        assert!(r("GET / HTTP/1.1\r\nHost: a/b\r\n\r\n").starts_with("HTTP/1.1 400"));
        assert!(r("rubbish").starts_with("HTTP/1.1 400"));
    }

    /// A client that trusts only the authority gets the page, by name and by address, and who asked is known; one
    /// asking by a name the certificate isn't for is put off; a silent one holds nobody up.
    #[tokio::test]
    async fn served_to_a_client_that_trusts_the_authority() {
        use axum::extract::ConnectInfo;
        let d = dir("served");
        let certs =
            Certs::open_for(&d, &v(&["localhost", "127.0.0.1", "shack.local"]), OffsetDateTime::now_utc()).unwrap();
        let https = Https::bind("127.0.0.1:0".parse().unwrap(), certs.clone()).await.unwrap();
        let addr = https.local_addr().unwrap();
        let app = axum::Router::new().route(
            "/",
            axum::routing::get(|ConnectInfo(p): ConnectInfo<Peer>| async move { format!("hello {}", p.0.ip()) }),
        );
        tokio::spawn(async move { axum::serve(https, app.into_make_service_with_connect_info::<Peer>()).await });
        let _silent = TcpStream::connect(addr).await.unwrap();

        let mut roots = rustls::RootCertStore::empty();
        roots.add(CertificateDer::from_pem_slice(certs.ca_pem().as_bytes()).unwrap()).unwrap();
        let client =
            rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_root_certificates(roots)
                .with_no_client_auth();
        let client = tokio_rustls::TlsConnector::from(Arc::new(client));
        let connect = |name: &'static str| {
            let c = client.clone();
            async move { c.connect(name.try_into().unwrap(), TcpStream::connect(addr).await.unwrap()).await }
        };
        for name in ["shack.local", "127.0.0.1"] {
            let mut s = connect(name).await.unwrap();
            s.write_all(b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").await.unwrap();
            let mut out = Vec::new();
            let _ = s.read_to_end(&mut out).await;
            assert!(String::from_utf8_lossy(&out).ends_with("hello 127.0.0.1"), "{name}");
        }
        assert!(connect("other.example").await.is_err());
        let _ = std::fs::remove_dir_all(d);
    }
}
