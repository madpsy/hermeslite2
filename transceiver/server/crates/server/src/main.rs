//! hl2trx: the transceiver server (the name is a placeholder until the application has one).
//!
//! M1: one radio, given on the command line, bound to every client; the receive socket with spectrum views.

mod access;
mod activation;
mod adifcopy;
mod amp;
mod audio;
mod backup;
mod bookmarks;
mod browser;
mod cabrillo;
mod cat;
mod contests;
mod ctldev;
mod ctyfile;
mod data;
mod diversity;
mod dxped;
mod eibi;
mod encoders;
mod eq;
mod feeds;
mod fetch;
mod firmware;
mod fst4tx;
mod ftfiles;
mod hearing;
mod host;
mod hostaudio;
mod hostclock;
mod hpsdr;
mod invite;
mod iqrx;
mod kenwood;
mod kiwis;
mod links;
mod logbook;
mod lookup;
mod lotwusers;
mod macs;
mod mdns;
mod mqtt;
mod notify;
mod packet;
mod prop;
mod qrz;
mod radiorx;
mod redirect;
mod refs;
mod remotes;
mod report;
mod rotator;
mod rx;
mod scp;
mod sessions;
mod setpw;
mod sigscan;
mod so2r;
mod solar;
mod spectrogram;
mod spots;
mod sweep;
mod tci;
mod tls;
mod transcripts;
mod tunnel;
mod tx;
mod txlog;
mod updates;
mod upload;
mod usbsdrs;
mod visitors;
mod web;
mod whisper;

use axum::Router;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::serve::ListenerExt;
use clap::Parser;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use tower_http::services::ServeDir;

#[derive(Parser, Debug)]
#[command(name = "hl2trx", version, about = "HL2 transceiver server")]
struct Args {
    /// A radio's IP address (repeat for several), asked at every scan. Radios are also found by discovery, or added
    /// by address in the Radios window, and remembered by MAC.
    #[arg(long)]
    radio: Vec<Ipv4Addr>,
    /// Address and port to serve the web client on.
    #[arg(long, default_value = "127.0.0.1:8073")]
    listen: SocketAddr,
    /// Address and port to serve it over https too, for other computers (say 0.0.0.0:8443): browsers give a page from
    /// another computer the microphone only over https. The certificate is the server's own: a browser warns of it
    /// once, or not at all where http://ADDRESS:PORT/ca.crt has been installed. "off" for none.
    #[arg(long, default_value = "off")]
    https: String,
    /// Make the server reachable from the internet through a Cloudflare tunnel, which needs no account: its link is
    /// printed here, and shown in the list of sessions, where it's also switched on and off. It needs the
    /// remote-access password set (or --token). Cloudflare's program is downloaded the first time.
    #[arg(long)]
    tunnel: bool,
    /// Serve the web client from this directory (transceiver/web/dist) instead of the one built in.
    #[arg(long)]
    web: Option<PathBuf>,
    /// Don't open the page in this computer's browser on starting (it isn't over SSH, as a service, or without a
    /// desktop).
    #[arg(long)]
    no_open: bool,
    /// The server's database: its settings and the saved sessions (default: the platform's data directory,
    /// hl2trx/hl2trx.db). Everything in it is set from the pages.
    #[arg(long)]
    db: Option<PathBuf>,
    /// A fixed receive LNA gain, dB (−12..48), instead of the AGC.
    #[arg(long, allow_negative_numbers = true)]
    gain: Option<i32>,
    /// Keep no spectrogram (the last hour of each held radio's full-band spectrum, a row a second, about 71 MB of
    /// memory a radio and a little of a core): the Spectrogram panel then shows nothing.
    #[arg(long)]
    no_spectrogram: bool,
    /// The password remote clients sign in with, in place of the one set in Radios → Remote access (also from
    /// the HL2TRX_TOKEN environment variable, which keeps it out of the process list). Localhost needs none. Without
    /// one, a private network's clients may only listen, and the internet's get nothing.
    #[arg(long)]
    token: Option<String>,
    /// Set the remote-access password, then end (start the server again without it): asked for twice, not shown, or
    /// `--set-password auto` for a new one, shown once. The same rule as the page's. With --db for a database not in
    /// the usual place; as a service, run it as the service's user (sudo -u hl2trx ... --db /var/lib/hl2trx/hl2trx.db),
    /// with the service stopped.
    #[arg(long, value_name = "auto", num_args = 0..=1, default_missing_value = "ask")]
    set_password: Option<String>,
    /// Print the remote-access password in use (--token or HL2TRX_TOKEN when given, else the one kept in the
    /// database), then end: nothing printed, and exit code 3, when there's none (2 is a mistake in the options). It may be run while the server runs
    /// (as a service, as its user: sudo -u hl2trx ... --db /var/lib/hl2trx/hl2trx.db --show-password).
    #[arg(long)]
    show_password: bool,
    /// Answer for NAME.local on the network (multicast DNS, beside the computer's own responder), so that the pages
    /// are had at https://NAME.local:PORT/ whatever the computer is called; "off" for none. Linux's service has
    /// hl2trx (HL2TRX_MDNS=off in its options for none).
    #[arg(long, env = "HL2TRX_MDNS", value_name = "NAME", default_value = "off")]
    mdns: String,
    /// Don't say on the network that this server is here. By default, when its pages can be had from other computers,
    /// it does (multicast DNS), so that the desktop app and other programs that look find it.
    #[arg(long)]
    no_announce: bool,
    /// Stop, as at Ctrl-C, when standard input is closed, and on a restart asked for from a page (a restore) end with
    /// exit code 75 where the process can't replace itself (Windows): for a program that starts the server and looks
    /// after it, as the menu bar and tray app does.
    #[arg(long)]
    stop_with_stdin: bool,
    /// Trust nobody as the operator, this computer included: everyone signs in. For a reverse proxy on this computer
    /// that doesn't pass X-Forwarded-For (nginx's own settings don't), which would make every visitor look local.
    /// The password is then given with --token or HL2TRX_TOKEN (it's set from a page on this computer otherwise).
    #[arg(long)]
    no_local_trust: bool,
    /// The CAT (rigctld) port for digital-mode programs, fldigi and loggers, served by the operator's browser (it
    /// listens while a browser serves CAT: the CAT button); "off" for none. The first radio's: each radio has its own,
    /// this plus 10 for the second, 20 for the third (kept per radio), and so for the Kenwood and TCI ports.
    /// It listens on the network (programs on other computers too); it has no sign-in: 127.0.0.1:4532 keeps it to this
    /// computer, for a network that isn't yours.
    #[arg(long, default_value = "0.0.0.0:4532")]
    cat: String,
    /// The same in the Kenwood TS-2000 dialect (with the ZZ extensions), for loggers; "off" for none.
    /// (Not 4533: rotctld's own port, so a rotator's on this computer would have it.)
    #[arg(long, default_value = "0.0.0.0:4531")]
    cat_kenwood: String,
    /// The TCI (ExpertSDR3) WebSocket port: CAT with the receiver's audio and the program's own TX audio, for
    /// programs that speak it; "off" for none (the pages then can't switch it on). On the network too, with no sign-in
    /// either (web pages are refused): 127.0.0.1:40001 keeps it to this computer. Switched on and off from the pages
    /// (the TCI button).
    #[arg(long, default_value = "0.0.0.0:40001")]
    tci: String,
    /// The KISS TNC port (TCP), where packet programs (APRS clients, terminals, nodes) have a radio's AX.25 packet
    /// decoders as a KISS TNC's; "off" for none (the pages then can't switch it on). Each radio has its own, as CAT's.
    /// On the network too, with no sign-in: 127.0.0.1:8100 keeps it to this computer. It listens only while switched on
    /// from the pages, and programs transmit through it only if a switch of its own there says so.
    #[arg(long, default_value = "0.0.0.0:8100")]
    kiss: String,
    /// The HPSDR (openHPSDR Protocol 1) port, where programs that drive an HL2 find a radio here (one radio at a
    /// time, switched on from its pages: the HPSDR button); "off" for none. Programs find radios by broadcast, so it
    /// listens on the network: no sign-in is possible in the protocol, so a program on the network may use the
    /// radio while it's switched on (transmitting only while a browser serves it). 127.0.0.1:1024 keeps it local.
    #[arg(long, default_value = "0.0.0.0:1024")]
    hpsdr: String,
    /// The OTRSP port, where a contest program sets SO2R's TX and RX focus (it never keys); "off" for none. It listens
    /// only while SO2R is on (the SO2R panel), on the network with no sign-in as CAT's ports: 127.0.0.1:60000 keeps it
    /// to this computer.
    #[arg(long, default_value = "0.0.0.0:60000")]
    otrsp: String,
    /// Don't look for hardware controllers plugged into this computer (E-Coder panels, MIDI controllers): by
    /// default they're found as they're plugged in, and a page takes one for its radio in its Controllers window.
    #[arg(long)]
    no_controllers: bool,
}

/// A base port (the first radio's), if `spec` is an address (not "off").
fn base_port(name: &str, spec: &str) -> Option<SocketAddr> {
    if spec == "off" {
        return None;
    }
    spec.parse::<SocketAddr>().map_err(|_| tracing::warn!("{name}: \"{spec}\" is not an address:port (or off)")).ok()
}

pub struct App {
    pub station: Arc<station::Station>,
    /// Becomes true when the server is stopping: sessions close.
    pub stopping: tokio::sync::watch::Receiver<bool>,
    pub access: access::Access,
    /// Each radio's CAT, TCI and packet.
    pub links: Arc<links::Links>,
    /// Hardware controllers plugged into this computer.
    pub ctldevs: Arc<ctldev::CtlDevs>,
    /// The HPSDR server (one radio at a time).
    pub hpsdr: Arc<hpsdr::Hpsdr>,
    pub psk: spots::Psk,
    /// The activators' spot lists (POTA, SOTA, WWFF).
    pub feeds: feeds::Feeds,
    pub clusters: Arc<spots::Clusters>,
    /// Space weather for the propagation window (fetched while pages ask).
    pub solar: solar::Cache,
    /// Band openings: the prediction's answers kept, and its map's layers.
    pub prop: Arc<prop::Prop>,
    pub eibi: Arc<eibi::Cache>,
    /// The antenna rotator (rotctld).
    pub rotator: Arc<rotator::Rotator>,
    /// UberSDR instances: the saved list, and those found on the network and in the public list.
    pub remotes: Arc<remotes::Ubersdr>,
    /// KiwiSDR (Offload) boxes: the saved list, and those found on the network.
    pub kiwis: Arc<kiwis::Kiwis>,
    /// SDRs on this server's USB (SDRplay, Airspy HF+): saved settings, and the devices open.
    pub usb_sdrs: Arc<usbsdrs::UsbSdrs>,
    /// KiwiSDR (Offload) boxes this server's receivers are on: one attachment each, shared by every session.
    pub kiwi_boxes: Arc<engine::kiwi::Boxes>,
    /// FreeDV Reporter: each session's connection (its pages' RADE panels; the station while one is in RADE).
    pub freedv: Arc<report::freedv::Hub>,
    /// SO2R: two radios, two windows, one transmitter (and OTRSP).
    pub so2r: Arc<so2r::So2r>,
    /// Notifications: posted by the server's modules and the pages, kept per session, sent to its pages.
    pub notifier: Arc<notify::Notifier>,
    /// MQTT station automation.
    pub mqtt: Arc<mqtt::Mqtt>,
    /// QRZ.com lookups (the server's one account).
    pub lookup: Arc<lookup::Lookup>,
    pub country: ctyfile::Country,
    pub log: Arc<logbook::Log>,
    pub bookmarks: bookmarks::Bookmarks,
    pub uploads: Arc<upload::Uploads>,
    /// Gateware updates (one at a time).
    pub firmware: firmware::Firmware,
    pub updates: updates::Updates,
    pub macs: macs::Macs,
    /// The server computer's own audio devices in use (receivers played on them, a microphone taken from one).
    pub host_audio: Arc<hostaudio::HostAudio>,
    /// Spots to PSK Reporter and WSPRnet, from the pages' decoders.
    pub reporting: Arc<report::Reporting>,
    /// The FT decoders' ALL.TXT and periods' audio, kept in files.
    pub ftfiles: ftfiles::FtFiles,
    /// The pages' speech models (downloaded on first use).
    pub whisper: Arc<whisper::Whisper>,
    /// This computer's own figures (processor, memory, network, load, disks).
    pub host: Arc<host::Host>,
    /// The way in from the internet, if it's on.
    pub tunnel: Arc<tunnel::Tunnel>,
    /// Who uses the pages, who's blocked; and the passwords tried from outside, one at a time.
    pub visitors: Arc<visitors::Visitors>,
    pub trying: tokio::sync::Mutex<()>,
}

#[tokio::main]
async fn main() -> anyhow_free::Result {
    let args = Args::parse();
    let log = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()));
    // (--show-password's output is the password alone: what's said on the way goes to stderr)
    if args.show_password {
        log.with_writer(std::io::stderr).init()
    } else {
        log.init()
    }
    // A panic (the release build aborts) must not leave radios streaming.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        engine::estop::stop_all();
        default_hook(info);
    }));
    let opts = engine::Options {
        lna_db: args.gain.unwrap_or(20),
        agc: args.gain.is_none(),
        spectrogram: !args.no_spectrogram,
        ..Default::default()
    };
    // (a password given on the command line refused before anything is opened)
    if let Some(e) = args.set_password.as_deref().and_then(|h| setpw::how(h).err()) {
        eprintln!("{e}");
        std::process::exit(1);
    }
    let mdns_name = match mdns::name(&args.mdns) {
        Ok(n) => n,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };
    // (started again by a restore: where the new server is started beside the old, it waits for the old to have let the
    // database go, as it puts the restore in place)
    if std::env::var_os(backup::RESTARTED_ENV).is_some() && !cfg!(unix) {
        std::thread::sleep(std::time::Duration::from_secs(3));
    }
    let db = Arc::new(station::Db::open(args.db.clone()));
    if args.show_password {
        let given = args.token.clone().or_else(|| std::env::var("HL2TRX_TOKEN").ok()).filter(|t| !t.trim().is_empty());
        match given.map(|t| t.trim().to_string()).or_else(|| station::stored_access_token(&db)) {
            Some(pw) => {
                println!("{pw}");
                if let Some(e) = access::password_problem(&pw) {
                    eprintln!("(it's weak: it should have {e}; it works all the same)");
                }
                std::process::exit(0);
            }
            None => std::process::exit(3),
        }
    }
    // (one server to a database: it writes its settings back whole; and no password set beside a running one)
    let _lock = match setpw::lock(&db) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };
    if let Some(how) = args.set_password.as_deref() {
        let overridden = args
            .token
            .as_deref()
            .or(std::env::var("HL2TRX_TOKEN").ok().as_deref())
            .is_some_and(|t| !t.trim().is_empty());
        std::process::exit(setpw::run(db, how, overridden));
    }
    let station = station::Station::new(db, station::legacy_path(), args.radio.clone(), opts);
    {
        let st = station.clone();
        tokio::task::spawn_blocking(move || st.scan()).await?;
    }
    for r in station.radios() {
        tracing::info!(
            "radio {}: {} {} {:?}{}",
            r.id,
            station::mac_string(&r.mac),
            r.address.map(|a| a.to_string()).unwrap_or_default(),
            r.availability,
            if r.receive_only { ", receive only" } else { "" }
        );
    }
    // Grace periods every second; discovery every 30 s.
    {
        let st = station.clone();
        tokio::spawn(async move {
            let mut t = tokio::time::interval(std::time::Duration::from_secs(1));
            let mut n = 0u32;
            loop {
                t.tick().await;
                let s2 = st.clone();
                n += 1;
                let scan = n.is_multiple_of(30);
                let _ = tokio::task::spawn_blocking(move || {
                    s2.tick();
                    if scan {
                        s2.scan();
                    }
                })
                .await;
            }
        });
    }
    let (stop_tx, stopping) = tokio::sync::watch::channel(false);
    let given = args.token.clone().or_else(|| std::env::var("HL2TRX_TOKEN").ok()).filter(|t| !t.trim().is_empty());
    let fixed = given.is_some();
    if let Some(e) = given.as_deref().and_then(|t| access::password_problem(t.trim())) {
        tracing::warn!(
            "the password given (--token or HL2TRX_TOKEN) is weak: it should have {e}; it's used all the same"
        );
    }
    access::set_local_trust(!args.no_local_trust);
    let access = access::Access::new(given.or_else(|| station.access_token()), fixed).kept_in(station.db().clone());
    if args.no_local_trust {
        if access.has_token() {
            tracing::info!("--no-local-trust: everyone signs in, on this computer too");
        } else {
            tracing::warn!(
                "--no-local-trust without a password: nobody can operate, and nobody can set one from a page: give it with --token or HL2TRX_TOKEN"
            );
        }
    }
    let https = match args.https.as_str() {
        "off" => None,
        a => Some(a.parse::<SocketAddr>().map_err(|_| format!("--https: \"{a}\" is not an address:port (or off)"))?),
    };
    if let Some(a) = https {
        let _ = HTTPS_PORT.set(a.port());
    }
    invite::listens(args.listen, https);
    if !args.listen.ip().is_loopback() || https.is_some_and(|a| !a.ip().is_loopback()) {
        if access.has_token() {
            tracing::info!("remote access: other computers sign in with the password");
        } else {
            tracing::warn!(
                "no password is set: other computers on this network may listen, not transmit, and the internet's get nothing (to set one, open the page on this computer, click the radio's name at the top left, then Remote access)"
            );
        }
    }
    let bases = links::Bases {
        rigctld: base_port("CAT (rigctld)", &args.cat),
        kenwood: base_port("CAT (Kenwood)", &args.cat_kenwood),
        tci: base_port("TCI", &args.tci),
        kiss: base_port("KISS", &args.kiss),
    };
    let links = links::Links::new(bases, station.db().clone(), stopping.clone());
    let hpsdr = hpsdr::Hpsdr::start(base_port("HPSDR", &args.hpsdr), links.clone(), station.clone(), stopping.clone());
    let lookup = Arc::new(lookup::Lookup::new(station.db().clone()));
    let log = Arc::new(logbook::Log::new(station.db().clone()));
    let bookmarks = bookmarks::Bookmarks::new(station.db().clone());
    // (WSPRnet's spool beside the database: what waits survives a restart)
    let spool = station.db().dir().unwrap_or_else(std::env::temp_dir).join("wsprnet");
    let cty = web::asset(args.web.as_deref(), "cty/cty.dat").map(|b| String::from_utf8_lossy(&b).into_owned());
    let country = ctyfile::Country::new(station.db().clone(), cty.as_deref());
    station.db().set_countries(station::cty::Countries::parse(&country.used().text));
    let reporting = Arc::new(report::Reporting::new(spool, Some(&country.used().text)));
    reporting.start();
    let whisper =
        Arc::new(whisper::Whisper::new(station.db().dir().unwrap_or_else(std::env::temp_dir).join("whisper")));
    let host = host::Host::start(station.db().dir().unwrap_or_else(std::env::temp_dir));
    let tunnel =
        tunnel::Tunnel::new(station.db().dir().unwrap_or_else(std::env::temp_dir).join("tunnel"), station.db().clone());
    let visitors = visitors::Visitors::new(station.db().clone());
    {
        let v = Arc::downgrade(&visitors);
        tokio::spawn(async move {
            let mut t = tokio::time::interval(std::time::Duration::from_secs(60));
            for n in 0u32.. {
                t.tick().await;
                let Some(v) = v.upgrade() else { return };
                let _ = tokio::task::spawn_blocking(move || {
                    v.tick();
                    if n.is_multiple_of(60) {
                        v.trim();
                    }
                })
                .await;
            }
        });
    }
    let ctldevs = ctldev::CtlDevs::new(Some(station.db().clone()), !args.no_controllers);
    if !args.no_controllers {
        ctldev::io::start(ctldevs.clone(), stopping.clone());
    }
    let kiwis = kiwis::Kiwis::new(station.db().clone());
    let app = Arc::new(App {
        station: station.clone(),
        stopping,
        access,
        links,
        ctldevs,
        hpsdr,
        psk: spots::Psk::default(),
        feeds: feeds::Feeds::default(),
        clusters: Arc::default(),
        solar: solar::Cache::default(),
        prop: Arc::default(),
        eibi: Arc::default(),
        rotator: rotator::Rotator::start(station.db().clone()),
        remotes: remotes::Ubersdr::new(station.db().clone()),
        kiwi_boxes: {
            let (a, i) = (kiwis.clone(), kiwis.clone());
            engine::kiwi::Boxes::with_hooks(
                Arc::new(move |key, on| a.set_attached(key, on)),
                Arc::new(move |id, key, info| i.info_refreshed(id, key, info)),
            )
        },
        kiwis,
        usb_sdrs: usbsdrs::UsbSdrs::new(station.db().clone()),
        so2r: so2r::So2r::new(station.db().clone(), engine::so2r::board(), base_port("OTRSP", &args.otrsp)),
        mqtt: mqtt::Mqtt::new(station.db().clone()),
        notifier: notify::Notifier::new(),
        lookup,
        country,
        log,
        bookmarks,
        uploads: Arc::default(),
        firmware: Default::default(),
        updates: updates::Updates::new(station.db().clone()),
        macs: Default::default(),
        host_audio: Arc::default(),
        reporting,
        ftfiles: ftfiles::FtFiles::new(station.db().dir().unwrap_or_else(std::env::temp_dir).join("decodes")),
        whisper,
        host,
        tunnel,
        visitors,
        trying: Default::default(),
        freedv: Arc::default(),
    });
    macs::follow(&app);
    scp::start(app.clone());
    lotwusers::start(app.clone());
    ctyfile::start(app.clone());
    updates::start(app.clone());
    refs::start(app.clone());
    dxped::start(app.clone());
    app.mqtt.start(app.station.clone(), app.links.clone());
    app.so2r.start(app.station.clone());
    notify::builtin(&app.notifier);
    sessions::hook_udp(&app);
    upload::start(app.clone());
    upload::confirm::start(app.clone());
    adifcopy::start(app.clone());
    logbook::start(app.clone());
    solar::start(app.clone());
    // (the sessions' WSJT-X UDP broadcasters kept as their settings say: started, changed, stopped, whatever changed
    // them, a session removed too)
    {
        let app = Arc::downgrade(&app);
        let _ = std::thread::Builder::new().name("wsjtx-udp-cfg".into()).spawn(move || {
            loop {
                let Some(app) = app.upgrade() else { return };
                if *app.stopping.borrow() {
                    return;
                }
                app.reporting.udp.reconcile(&sessions::udp_configs(&app));
                drop(app);
                std::thread::sleep(std::time::Duration::from_secs(2));
            }
        });
    }
    let router = Router::new()
        .route("/ws/rx", get(rx::upgrade))
        .route("/ws/tx", get(tx::upgrade))
        .route("/ws/hearing", get(hearing::upgrade))
        .route("/api/info", get(info))
        .route("/api/host", get(host::history))
        .route("/api/tunnel", get(tunnel::api::get).put(tunnel::api::put))
        .route("/api/access", get(visitors::api::get).put(visitors::api::put))
        .route("/api/tx/response", get(tx::response_api))
        .route("/api/audio/host", get(hostaudio::api::list))
        .route("/api/serial", get(serial_ports))
        .route("/api/serial/test", post(serial_test))
        .route("/api/amps", get(amps))
        .route("/api/version", get(updates::api::get).put(updates::api::put))
        .route("/api/version/check", post(updates::api::check))
        .route("/api/firmware", get(firmware::api::get))
        .route("/api/firmware/job", get(firmware::api::job))
        .route("/api/firmware/flash", post(firmware::api::flash))
        .route("/api/radio-mac", get(macs::api::job).post(macs::api::change))
        .route(
            "/api/firmware/flash-file",
            post(firmware::api::flash_file).layer(axum::extract::DefaultBodyLimit::max(2 << 20)),
        )
        .route("/api/spots/pskreporter", get(pskreporter))
        .route("/api/spots/activators", get(activators))
        .route("/api/spots/me", post(spot_me))
        .route("/api/solar", get(solar::solar))
        .route("/api/prop/path", get(prop::path_api))
        .route("/api/prop/reach", get(prop::reach_api))
        .route("/api/prop/layer/{name}", get(prop::layer_api))
        .route("/api/dxpeditions", get(dxped::list))
        .route("/api/eibi", get(eibi::get))
        .route("/api/eibi/refresh", post(eibi::refresh))
        .route("/api/rotator", get(rotator::get).put(rotator::put))
        .route("/api/rotator/move", post(rotator::move_))
        .route("/api/rotator/test", post(rotator::test))
        .route("/api/so2r", get(so2r::get).put(so2r::put))
        .route("/api/so2r/focus", post(so2r::focus))
        .route("/api/notify/chime.wav", get(notify::chime_wav))
        .route("/api/mqtt", get(mqtt::get).put(mqtt::put))
        .route("/api/mqtt/button", post(mqtt::button))
        .route("/api/whisper", get(whisper::api::get))
        .route("/api/whisper/download", post(whisper::api::download))
        .route("/api/whisper/cancel", post(whisper::api::cancel))
        .route("/api/whisper/model/{sha}", get(whisper::api::model))
        .route(
            "/api/transcripts",
            get(transcripts::list)
                .post(transcripts::create)
                .layer(axum::extract::DefaultBodyLimit::max(transcripts::MAX_BYTES)),
        )
        .route(
            "/api/transcripts/{id}",
            get(transcripts::get)
                .put(transcripts::update)
                .delete(transcripts::delete)
                .layer(axum::extract::DefaultBodyLimit::max(transcripts::MAX_BYTES)),
        )
        .route(
            "/api/bookmarks",
            get(bookmarks::list)
                .post(bookmarks::add)
                .patch(bookmarks::patch)
                .layer(axum::extract::DefaultBodyLimit::max(bookmarks::MAX_BYTES)),
        )
        .route("/api/bookmarks/delete", post(bookmarks::delete))
        .route("/api/bookmarks/group", post(bookmarks::group))
        .route("/api/bookmarks/used", post(bookmarks::used))
        .route("/api/sweeps", get(sweep::api::list))
        .route("/api/sweeps/{id}", get(sweep::api::get).patch(sweep::api::name).delete(sweep::api::delete))
        .route("/api/qrz", get(qrz::api::get).put(qrz::api::put))
        .route("/api/qrz/order", axum::routing::put(qrz::api::order))
        .route("/api/qrz/test", post(qrz::api::test))
        .route("/api/qrz/lookup", get(qrz::api::lookup))
        .route("/api/qrz/image", get(qrz::api::image))
        .route("/api/log/books", get(logbook::api::books).post(logbook::api::book_create))
        .route("/api/log/books/{id}", axum::routing::put(logbook::api::book_update).delete(logbook::api::book_delete))
        .route(
            "/api/log/books/{id}/history",
            get(contests::api::history)
                .put(contests::api::history_put)
                .delete(contests::api::history_delete)
                .layer(axum::extract::DefaultBodyLimit::max(contests::MAX_HISTORY)),
        )
        .route("/api/contests", get(contests::api::calendar))
        .route("/api/log/qsos", get(logbook::api::qsos).post(logbook::api::qso_add))
        .route("/api/log/qsos/{id}", axum::routing::put(logbook::api::qso_update).delete(logbook::api::qso_delete))
        .route("/api/log/index", get(logbook::api::index))
        .route(
            "/api/log/scp",
            get(scp::api::get)
                .put(scp::api::put)
                .delete(scp::api::delete)
                .layer(axum::extract::DefaultBodyLimit::max(16 << 20)),
        )
        .route("/api/log/scp/fetch", post(scp::api::fetch))
        .route("/api/cty", get(ctyfile::api::get).put(ctyfile::api::put).delete(ctyfile::api::delete))
        .route("/api/cty/file", get(ctyfile::api::file))
        .route("/api/cty/fetch", post(ctyfile::api::fetch))
        .route("/api/lotw-users", post(lotwusers::api::of))
        .route("/api/lotw-users/fetch", post(lotwusers::api::fetch))
        .route("/api/refs", get(refs::api::state))
        .route("/api/refs/fetch", post(refs::api::fetch))
        .route("/api/refs/{prog}", get(refs::api::search))
        .route("/api/refs/{prog}/{*reference}", get(refs::api::one))
        .route("/api/log/uploads", get(upload::api::get).put(upload::api::put))
        .route("/api/log/accounts", post(upload::api::account_create))
        .route("/api/log/accounts/test", post(upload::api::account_test))
        .route(
            "/api/log/accounts/{id}",
            axum::routing::put(upload::api::account_update).delete(upload::api::account_delete),
        )
        .route("/api/log/accounts/{id}/lotw-certs", post(upload::api::cert_add))
        .route("/api/log/accounts/{id}/lotw-certs/{cert}", axum::routing::delete(upload::api::cert_delete))
        .route("/api/log/uploads/retry", post(upload::api::retry))
        .route("/api/log/uploads/queue", post(upload::api::queue))
        .route("/api/log/uploads/drop", post(upload::api::drop))
        .route("/api/log/uploads/mark", post(upload::api::mark))
        .route("/api/log/uploads/seen", post(upload::api::seen))
        .route("/api/log/confirm", get(upload::confirm::api::get))
        .route("/api/log/confirm/{service}", post(upload::confirm::api::now))
        .route("/api/log/activation", get(activation::export))
        .route("/api/log/export", get(logbook::api::export).post(logbook::api::export_chosen))
        .route("/api/log/batch", post(logbook::api::batch))
        .route("/api/log/history", get(logbook::api::history))
        .route("/api/log/undo", post(logbook::api::undo))
        .route("/api/log/deleted", get(logbook::api::deleted))
        .route("/api/log/restore", post(logbook::api::restore))
        .route("/api/log/duplicates", get(logbook::api::duplicates))
        .route("/api/log/unmatched", get(logbook::api::unmatched))
        .route("/api/log/copies", get(adifcopy::api::get).put(adifcopy::api::put))
        .route("/api/log/copies/now", post(adifcopy::api::now))
        .route("/api/log/cabrillo", get(cabrillo::export))
        .route("/api/log/cabrillo/contests", get(cabrillo::contests))
        .route("/api/log/import", post(logbook::api::import).layer(axum::extract::DefaultBodyLimit::max(64 << 20)))
        .route("/api/sessions", get(sessions::list).post(sessions::create))
        .route("/api/sessions/{id}", get(sessions::get).patch(sessions::patch).delete(sessions::delete))
        .route("/api/sessions/{id}/name", axum::routing::put(sessions::rename))
        .route("/api/sessions/{id}/station", axum::routing::put(sessions::set_station))
        .route("/api/sessions/{id}/reporting", get(sessions::reporting))
        .route("/api/sessions/{id}/wsjtx-udp", get(sessions::get_udp).put(sessions::set_udp))
        .route("/api/sessions/{id}/ft-files", get(ftfiles::api::get))
        .route("/api/sessions/{id}/ft-files/all/{name}", get(ftfiles::api::text))
        .route(
            "/api/sessions/{id}/ft-files/wav",
            post(ftfiles::api::put_sound)
                .delete(ftfiles::api::clear)
                .layer(axum::extract::DefaultBodyLimit::max(ftfiles::api::MAX_WAV)),
        )
        .route("/api/sessions/{id}/ft-files/wav/{dial}/{name}", get(ftfiles::api::sound))
        .route("/api/sessions/{id}/blobs/{store}", get(sessions::blobs))
        .route(
            "/api/sessions/{id}/blobs/{store}/{key}",
            get(sessions::blob_get)
                .put(sessions::blob_put)
                .delete(sessions::blob_delete)
                .layer(axum::extract::DefaultBodyLimit::max(station::db::MAX_BLOB_BYTES)),
        )
        .route("/api/backup", post(backup::api::backup))
        .route(
            "/api/restore",
            post(backup::api::restore).layer(axum::extract::DefaultBodyLimit::max(backup::MAX_BACKUP)),
        )
        .route("/api/connected/{id}", axum::routing::delete(visitors::api::kick))
        .route("/api/invite", post(invite::make))
        .route("/api/invite/{id}", get(invite::get).delete(invite::end))
        .route("/api/login", post(login))
        .route("/api/logout", post(logout));
    let router = match &args.web {
        Some(dir) => {
            web::serve_from(dir);
            router.fallback_service(ServeDir::new(dir))
        }
        None => {
            if !web::embedded() {
                tracing::warn!("this build has no web client: build transceiver/web first, or pass --web");
            }
            router.fallback(web::serve)
        }
    }
    .layer(axum::middleware::from_fn(web::isolated))
    .layer(axum::middleware::from_fn_with_state(app.clone(), visitors::guard))
    .with_state(app.clone());
    // (each message goes as it's written: a small one, a meter reading or a bit of audio, isn't held for the page's
    // acknowledgement of the one before)
    let listener = tokio::net::TcpListener::bind(args.listen).await?.tap_io(|s| {
        let _ = s.set_nodelay(true);
    });
    tracing::info!("serving http://{}", args.listen);
    // The tunnel's visitors, on a port of their own (so they're told apart from the operator here).
    {
        let l = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        app.tunnel.serves_at(l.local_addr()?.port());
        let l = l.tap_io(|s| {
            let _ = s.set_nodelay(true);
        });
        let router = router.clone().layer(axum::middleware::from_fn(tunnel::mark));
        let mut stop = app.stopping.clone();
        tokio::spawn(async move {
            let _ = axum::serve(l, router.into_make_service_with_connect_info::<SocketAddr>())
                .with_graceful_shutdown(async move {
                    let _ = stop.wait_for(|s| *s).await;
                })
                .await;
        });
        if args.tunnel || app.tunnel.kept_on() {
            if app.access.has_token() {
                if app.access.weak() {
                    tracing::warn!(
                        "tunnel: the password is weaker than the rule asks (12 or more characters, three kinds): change it soon, the link is open to anyone"
                    );
                }
                app.tunnel.start();
            } else {
                tracing::warn!(
                    "tunnel: not started: it needs a remote-access password (open the page on this computer, click the radio's name at the top left, then Remote access; or --token)"
                );
            }
        }
    }
    if let Some(n) = &mdns_name {
        tls::also_named(&format!("{n}.local"));
    }
    let secure = match https {
        Some(addr) => {
            let certs = tls::Certs::open(&app.station.db().dir().unwrap_or_else(std::env::temp_dir).join("tls"))?;
            tracing::info!("serving https://{addr} (the certificate authority, SHA-256: {})", certs.fingerprint());
            let _ = CA.set((certs.ca_pem().to_string(), certs.fingerprint()));
            let listener = tls::Https::bind(addr, certs).await?;
            // Who asks, as the handlers know it, and that it's over https.
            let router = router.clone().route("/ca.crt", get(ca_crt)).layer(axum::middleware::from_fn(
                |ConnectInfo(p): ConnectInfo<tls::Peer>,
                 mut r: axum::extract::Request,
                 next: axum::middleware::Next| {
                    r.extensions_mut().insert(ConnectInfo(p.0));
                    r.extensions_mut().insert(access::Secure);
                    next.run(r)
                },
            ));
            let mut stop = app.stopping.clone();
            Some(tokio::spawn(async move {
                axum::serve(listener, router.into_make_service_with_connect_info::<tls::Peer>())
                    .with_graceful_shutdown(async move {
                        let _ = stop.wait_for(|s| *s).await;
                    })
                    .await
            }))
        }
        None => None,
    };
    // (kept until the server ends; it says goodbye on the network then)
    let mdns = mdns_name.as_deref().and_then(|n| mdns::start(n, Some(args.listen), https));
    let announced = (!args.no_announce)
        .then(|| mdns::announce(tls::host().as_deref(), Some(args.listen), https, CA.get().map(|c| c.1.as_str())))
        .flatten();
    if !args.no_open && std::env::var_os(backup::RESTARTED_ENV).is_none() {
        browser::open(args.listen);
    }
    let stop_with_stdin = args.stop_with_stdin;
    // (the authority's certificate over plain http too: a device has to have it before it trusts https)
    let router = if CA.get().is_some() { router.route("/ca.crt", get(ca_crt)) } else { router };
    // (over plain http, another computer's browser is sent to https, where it's reachable: see redirect.rs)
    let router = match https.filter(|a| !a.ip().is_loopback()) {
        Some(a) => router.layer(axum::middleware::from_fn(move |c, r, n| redirect::layer(a.port(), c, r, n))),
        None => router,
    };
    axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>())
        .with_graceful_shutdown(async move {
            // (or a restore staged: stopped the same way, then started again)
            tokio::select! {
                _ = shutdown_signal() => {}
                _ = stdin_closed(stop_with_stdin) => {}
                _ = backup::restart_wait() => {}
            }
            let _ = stop_tx.send(true);
        })
        .await?;
    {
        let t = app.tunnel.clone();
        let _ = tokio::task::spawn_blocking(move || t.halt()).await;
    }
    if let Some(s) = secure {
        let _ = s.await;
    }
    tracing::info!("stopping");
    for m in mdns.into_iter().chain(announced) {
        let _ = m.shutdown();
    }
    app.reporting.stop();
    station.stop_all();
    engine::estop::stop_all();
    if backup::restart_asked() {
        if stop_with_stdin && !cfg!(unix) {
            std::process::exit(backup::RESTART_CODE);
        }
        backup::restart_process();
    }
    Ok(())
}

/// GET /api/serial: the server computer's serial ports, for an amplifier's link (signed in, or on this computer).
async fn serial_ports(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    h: HeaderMap,
) -> Response {
    if app.access.level(peer, &h) < access::Level::Full {
        return (
            StatusCode::FORBIDDEN,
            axum::Json(serde_json::json!({ "error": "sign in to see the server computer's serial ports" })),
        )
            .into_response();
    }
    match tokio::task::spawn_blocking(engine::amp::ports).await {
        Ok(Ok(ports)) => axum::Json(serde_json::json!({ "ports": ports })).into_response(),
        Ok(Err(e)) => axum::Json(serde_json::json!({ "ports": [], "error": e })).into_response(),
        Err(e) => axum::Json(serde_json::json!({ "ports": [], "error": e.to_string() })).into_response(),
    }
}

#[derive(serde::Deserialize)]
struct SerialTest {
    port: String,
    /// The amplifier family to ask as ("" or absent: ACOM, as before families).
    #[serde(default)]
    kind: String,
    /// The speed to ask at (0: the family's own, or each in turn where it finds its speed).
    #[serde(default)]
    baud: u32,
}

/// GET /api/amps: the amplifier families there are drivers for, and what each can do.
async fn amps() -> axum::Json<serde_json::Value> {
    axum::Json(amp::caps_json())
}

/// POST /api/serial/test {port, kind, baud}: is an amplifier of that family there? It's asked what it is, as the
/// family asks (nothing that changes it is sent); or, if a running radio's link has the port open, what that link knows.
async fn serial_test(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    h: HeaderMap,
    axum::Json(t): axum::Json<SerialTest>,
) -> Response {
    if app.access.level(peer, &h) < access::Level::Full {
        return (
            StatusCode::FORBIDDEN,
            axum::Json(serde_json::json!({ "error": "sign in to test the server computer's serial ports" })),
        )
            .into_response();
    }
    let port = t.port.trim().to_string();
    if port.is_empty() || port.len() > 200 {
        return (StatusCode::BAD_REQUEST, axum::Json(serde_json::json!({ "error": "a serial port, please" })))
            .into_response();
    }
    let kind = match amp::kind(if t.kind.is_empty() { "acom" } else { &t.kind }) {
        Ok(Some(k)) => k,
        Ok(None) | Err(_) => {
            return (
                StatusCode::BAD_REQUEST,
                axum::Json(serde_json::json!({ "error": format!("no amplifier family \"{}\" here", t.kind) })),
            )
                .into_response();
        }
    };
    if t.baud != 0 && !kind.caps().bauds.contains(&t.baud) {
        return (
            StatusCode::BAD_REQUEST,
            axum::Json(serde_json::json!({ "error": format!("{} bit/s isn't one of its speeds", t.baud) })),
        )
            .into_response();
    }
    use engine::amp::{self as eamp, Link};
    if let Some(s) = app.station.amp_on(&port) {
        return axum::Json(match s.link {
            Link::Up => serde_json::json!({ "ok": true, "live": true, "model": s.model, "firmware": s.firmware, "serial": s.serial, "baud": s.baud, "mode": if s.state_name.is_empty() { s.state.name().to_string() } else { s.state_name.clone() }, "band": eamp::bands_name(s.band) }),
            _ if !s.error.is_empty() => serde_json::json!({ "ok": false, "live": true, "error": format!("{port}: {}", s.error) }),
            _ => serde_json::json!({ "ok": false, "live": true, "error": format!("{port}: open, but the amplifier doesn't answer (is it on?)") }),
        })
        .into_response();
    }
    let p = port.clone();
    let wait = std::time::Duration::from_secs(if t.baud == 0 && kind.caps().baud_auto { 4 } else { 2 });
    match tokio::task::spawn_blocking(move || eamp::probe(kind, &p, t.baud, wait)).await {
        Ok(Ok(r)) => axum::Json(serde_json::json!({ "ok": true, "live": false, "model": r.model, "firmware": r.firmware, "serial": r.serial, "baud": r.baud, "mode": r.mode, "band": r.band })).into_response(),
        Ok(Err(e)) => axum::Json(serde_json::json!({ "ok": false, "live": false, "error": e })).into_response(),
        Err(e) => axum::Json(serde_json::json!({ "ok": false, "live": false, "error": e.to_string() })).into_response(),
    }
}

/// The port it serves https on (none: --https off).
static HTTPS_PORT: std::sync::OnceLock<u16> = std::sync::OnceLock::new();

/// The certificate authority https is served with: its certificate (PEM) and SHA-256 fingerprint (none: --https off).
static CA: std::sync::OnceLock<(String, String)> = std::sync::OnceLock::new();

/// The authority's certificate, for a device to trust.
async fn ca_crt() -> impl IntoResponse {
    ([(header::CONTENT_TYPE, tls::CA_TYPE)], CA.get().map_or("", |c| c.0.as_str()))
}

async fn info(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    secure: Option<axum::Extension<access::Secure>>,
    h: HeaderMap,
) -> axum::Json<serde_json::Value> {
    let level = app.access.level(peer, &h);
    axum::Json(serde_json::json!({
        "server": concat!("hl2trx ", env!("CARGO_PKG_VERSION")),
        // Which build of the page it serves (a page that isn't it says the server has a newer one).
        "web": web::build(),
        "subprotocols": [wire::SUBPROTOCOL_RX],
        // How this client gets in: "local" (open), "token" (signs in), "listen" (a private network's, no token set:
        // listen only), "closed" (the internet's, no token set: nothing).
        "auth": if access::is_local(peer, &h) { "local" } else if app.access.has_token() { "token" } else if access::closed(peer, &h) { "closed" } else { "listen" },
        // The remote-access password, to this machine's pages (they set it): whether one is set, whether it was
        // given on the command line (then not changed from the pages), and whether it's weaker than the rule asks.
        "password": if access::is_local(peer, &h) { serde_json::json!({ "set": app.access.has_token(), "fixed": app.access.fixed(), "weak": app.access.weak() }) } else { serde_json::Value::Null },
        // May decide who gets in: not one signed in by a one-time link.
        "trusted": app.access.trusted(peer, &h),
        "access": match level { access::Level::Full => "full", access::Level::Listen => "listen", access::Level::None => "none" },
        "setup": { "users_exist": false, "radio_configured": true },
        "tls": secure.is_some(),
        // The https port, when it serves one (a page over http says to come back on it: browsers give http pages no
        // audio).
        "httpsPort": HTTPS_PORT.get(),
        // The authority's fingerprint, when the page's certificate is the server's own (null: plain http, or a proxy
        // or the tunnel in front with its own): installing the page as an app needs it trusted first.
        "ca": CA.get().filter(|_| secure.is_some() && !access::proxied(&h)).map(|c| &c.1),
        // Whether this page came through the Cloudflare tunnel.
        "tunnel": access::through_tunnel(&h),
    }))
}

async fn pskreporter(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    h: HeaderMap,
    q: axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Response {
    if app.access.level(peer, &h) < access::Level::Listen {
        return StatusCode::FORBIDDEN.into_response();
    }
    spots::pskreporter(State(app), q).await
}

async fn activators(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    h: HeaderMap,
    q: axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Response {
    if app.access.level(peer, &h) < access::Level::Listen {
        return StatusCode::FORBIDDEN.into_response();
    }
    feeds::activators(&app.feeds, &q).await
}

/// The operator spotted on POTA: only for those who may operate, from this server's own page.
async fn spot_me(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    h: HeaderMap,
    axum::Json(s): axum::Json<feeds::SelfSpot>,
) -> Response {
    if app.access.level(peer, &h) < access::Level::Full || !access::same_origin(&h) {
        return StatusCode::FORBIDDEN.into_response();
    }
    feeds::spot_me(s).await
}

/// The first remote-access password, set by a page on this computer that needs there to be one.
fn first_password(app: &App, peer: SocketAddr, h: &HeaderMap, pw: String) -> Result<(), (StatusCode, String)> {
    if !access::is_local(peer, h) {
        return Err((StatusCode::FORBIDDEN, "the remote-access password is set from the server's own machine".into()));
    }
    if let Some(e) = access::password_problem(&pw) {
        return Err((StatusCode::BAD_REQUEST, format!("the password needs {e}")));
    }
    app.access.set_token(Some(pw.clone())).map_err(|e| (StatusCode::CONFLICT, e.to_string()))?;
    app.station.set_access_token(Some(pw));
    tracing::info!("remote access: password set");
    // (a private network's pages, listening without one, sign in now)
    app.visitors.sign_out();
    Ok(())
}

/// A sign-in with the token: a session cookie, or 401 (after a pause, against guessing), or 429 after too many wrong
/// ones from an address, with how long it waits (`Retry-After`, s). Or with a one-time link's code: a cookie, or 410
/// (used, or run out). Those aren't counted: they can't be guessed, and an old link opened again isn't an attack.
async fn login(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    secure: Option<axum::Extension<access::Secure>>,
    h: HeaderMap,
    body: String,
) -> Response {
    if !access::same_origin(&h) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if !app.access.has_token() {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let sent = serde_json::from_str::<serde_json::Value>(&body).unwrap_or_default();
    let text = |k: &str| sent.get(k).and_then(|v| v.as_str()).map(str::to_owned);
    let who = visitors::Visitor::of(peer, &h);
    if let Some(code) = text("code") {
        let trusted = app.access.sign_ins(&h).iter().any(|k| !app.access.by_link(k));
        let Some(id) = app.access.redeem(&code, &who, trusted) else {
            return StatusCode::GONE.into_response();
        };
        instead(&app, &h, &id);
        app.visitors.signed_in(&who);
        let cookie = access::Access::session_cookie(&id, secure.is_some());
        return ([(header::SET_COOKIE, cookie)], StatusCode::NO_CONTENT).into_response();
    }
    let token = text("token").unwrap_or_default();
    let mut id = None;
    let tried = visitors::attempt(&app, &who, || {
        id = app.access.login(&token);
        id.is_some()
    })
    .await;
    match (tried, id) {
        (visitors::Tried::Wait(s), _) => visitors::wait(s),
        (_, Some(id)) => {
            instead(&app, &h, &id);
            app.visitors.signed_in(&who);
            ([(header::SET_COOKIE, access::Access::session_cookie(&id, secure.is_some()))], StatusCode::NO_CONTENT)
                .into_response()
        }
        _ => StatusCode::UNAUTHORIZED.into_response(),
    }
}

/// A browser signed in again: by this one, `id`, instead of what it had.
fn instead(app: &App, h: &HeaderMap, id: &str) {
    let old = app.access.sign_ins(h);
    if !old.is_empty() {
        app.visitors.renewed(&old, app.access.kept_as(id).into_iter().collect());
        app.access.logout(h);
    }
}

async fn logout(
    State(app): State<Arc<App>>,
    secure: Option<axum::Extension<access::Secure>>,
    h: HeaderMap,
) -> Response {
    let own = app.access.sign_ins(&h);
    app.access.logout(&h);
    // (its other windows too)
    for k in &own {
        app.visitors.end(k);
    }
    ([(header::SET_COOKIE, access::Access::no_cookie(secure.is_some()))], StatusCode::NO_CONTENT).into_response()
}

/// Errors as boxed std errors, without a dependency for it.
mod anyhow_free {
    pub type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
}

/// Resolves when standard input ends (`--stop-with-stdin`; never without it).
async fn stdin_closed(watched: bool) {
    if !watched {
        return std::future::pending().await;
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    // (a thread of its own: a read of standard input can't be cancelled, and the runtime would wait for its own)
    let _ = std::thread::Builder::new().name("stdin".into()).spawn(move || {
        let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
        let _ = tx.send(());
    });
    let _ = rx.await;
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut term = signal(SignalKind::terminate()).expect("SIGTERM handler");
        let mut hup = signal(SignalKind::hangup()).expect("SIGHUP handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
            _ = hup.recv() => {}
        }
    }
    // (its window closed, or the computer shut down, stops it as Ctrl-C does: Windows waits a few seconds for it)
    #[cfg(windows)]
    {
        use tokio::signal::windows;
        let mut brk = windows::ctrl_break().expect("Ctrl-Break handler");
        let mut close = windows::ctrl_close().expect("window close handler");
        let mut down = windows::ctrl_shutdown().expect("shutdown handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = brk.recv() => {}
            _ = close.recv() => {}
            _ = down.recv() => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The ports given to CAT, TCI and KISS for a station's first radios, and a rotator's rotctld on the same computer.
    #[test]
    fn the_programs_ports_are_apart_from_each_other_and_from_rotctlds() {
        let a = Args::parse_from(["hl2trx"]);
        let port = |s: &str| s.parse::<std::net::SocketAddr>().unwrap().port();
        let mut all: Vec<u16> = [&a.cat, &a.cat_kenwood, &a.tci, &a.kiss]
            .iter()
            .flat_map(|s| (0..10).map(move |slot| port(s) + 10 * slot))
            .collect();
        all.push(rotator::DEFAULT_PORT);
        let n = all.len();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), n);
        assert_eq!((port(&a.cat), port(&a.cat_kenwood)), (4532, 4531));
    }
}
