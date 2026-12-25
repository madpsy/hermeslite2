//! The icon and its menu.

use crate::conf::{self, Files};
use crate::login;
use crate::newer::{self, Newer};
use crate::run::{self, Ask, Plan, State};
use rfd::{MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tao::event::Event;
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

const NAME: &str = "hl2trx server";

#[cfg_attr(target_os = "macos", allow(dead_code))]
enum Msg {
    Menu(String),
    /// The icon clicked (Windows), or the app opened again.
    Open,
    Server(State),
    /// Other computers were let in: the address and password, or why there's none; and whether to say them (not on the
    /// way to a phone's QR code).
    Address(Result<Address, String>, bool),
    /// Whether there's a newer hl2trx.
    Newer(Option<Newer>),
    Quit,
    /// The server has stopped, and so may this.
    Gone,
}

struct Address {
    page: String,
    password: Option<String>,
}

struct Items {
    status: MenuItem,
    open: MenuItem,
    others: CheckMenuItem,
    phone: MenuItem,
    address: MenuItem,
    login: CheckMenuItem,
}

struct App {
    files: Files,
    program: PathBuf,
    /// The database, when it isn't where the server keeps it by itself.
    db: Option<PathBuf>,
    options: Vec<String>,
    state: State,
    /// The page to be opened once the server's up, and whether to sign in a phone from it.
    open_when_up: bool,
    phone_when_up: bool,
    quitting: bool,
    server: Sender<Ask>,
    proxy: EventLoopProxy<Msg>,
    items: Items,
    /// The menu, and in it, only while there's a newer hl2trx, the item that says so.
    menu: Menu,
    update: MenuItem,
    newer: Option<Newer>,
    /// Where the server's page is, for the thread that asks it.
    page: Arc<Mutex<String>>,
    tray: Option<TrayIcon>,
}

fn say(level: MessageLevel, title: &str, text: &str) {
    MessageDialog::new().set_level(level).set_title(title).set_description(text).show();
}

fn icon() -> Icon {
    // (macOS: a shape, which it colours for the menu bar; Windows: the app's own icon)
    let png: &[u8] = if cfg!(target_os = "macos") {
        include_bytes!("../assets/menu-bar.png")
    } else {
        include_bytes!("../assets/tray.png")
    };
    let mut r = png::Decoder::new(std::io::Cursor::new(png)).read_info().expect("the icon");
    let mut rgba = vec![0; r.output_buffer_size().expect("the icon's size")];
    let i = r.next_frame(&mut rgba).expect("the icon");
    Icon::from_rgba(rgba, i.width, i.height).expect("the icon")
}

fn open_page(url: &str) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    let mut c = std::process::Command::new("/usr/bin/open");
    #[cfg(windows)]
    let mut c = {
        let mut c = run::command(Path::new("rundll32.exe"));
        c.arg("url.dll,FileProtocolHandler");
        c
    };
    c.arg(url).spawn().map(|_| ())
}

fn open_text(file: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    let mut c = {
        let mut c = std::process::Command::new("/usr/bin/open");
        c.arg("-t");
        c
    };
    #[cfg(windows)]
    let mut c = std::process::Command::new("notepad.exe");
    c.arg(file).spawn().map(|_| ())
}

impl App {
    /// The server started with the options as they are now (stopped first if it runs).
    fn start(&mut self) {
        self.options = match self.files.make().map_err(|e| e.to_string()).and_then(|()| self.files.read_options()) {
            Ok(o) => o,
            Err(e) => return self.now(State::Failed(e)),
        };
        let plan = Plan {
            program: self.program.clone(),
            arguments: conf::arguments(&self.options, self.db.as_deref(), self.files.others()),
            log: self.files.log(),
            page: conf::page_socket(&self.options),
        };
        *self.page.lock().expect("the page") = plan.page.clone();
        self.now(State::Starting);
        let _ = self.server.send(Ask::Start(plan));
    }

    fn now(&mut self, s: State) {
        self.state = s;
        let text = match &self.state {
            State::Starting => "Starting…",
            State::Running => "Running",
            State::Stopped => "Stopped",
            State::Failed(_) => "Not running: see the log",
        };
        self.items.status.set_text(format!("hl2trx {}: {text}", env!("CARGO_PKG_VERSION")));
        self.items.open.set_enabled(self.state == State::Running);
        self.items.address.set_enabled(conf::https_port(&self.options, self.files.others()).is_some());
        if let Some(t) = &self.tray {
            let _ = t.set_tooltip(Some(format!("{NAME}: {}", text.to_lowercase())));
        }
        match &self.state {
            State::Running if self.open_when_up => {
                self.open_when_up = false;
                if std::mem::take(&mut self.phone_when_up) { self.open_for_a_phone() } else { self.open() }
            }
            State::Failed(why) => {
                let why =
                    format!("{why}\n\nThe whole log, and the options it's started with, are in the menu of its icon.");
                (self.open_when_up, self.phone_when_up) = (false, false);
                say(MessageLevel::Error, "The hl2trx server isn't running", &why);
            }
            _ => {}
        }
    }

    /// The page, with a one-time link and its QR code for a phone.
    fn open_for_a_phone(&mut self) {
        self.tried(open_page(&conf::phone_page(&self.options)));
    }

    /// A phone signed in by a QR code: other computers let in first, if they aren't.
    fn phone(&mut self) {
        if conf::https_port(&self.options, self.files.others()).is_some() {
            if self.state == State::Running {
                return self.open_for_a_phone();
            }
            (self.open_when_up, self.phone_when_up) = (true, true);
            if !matches!(self.state, State::Starting) {
                self.start();
            }
            return;
        }
        let mut text = String::from(
            "The server is only open to this computer. To sign in a phone, let other computers and phones on your network use it: they sign in with a password, or a QR code that works once.",
        );
        if cfg!(windows) {
            text += "\n\nIf Windows asks whether networks may reach hl2trx.exe, choose Allow: they can't connect otherwise.";
        }
        let r = MessageDialog::new()
            .set_title("Sign in a phone")
            .set_description(&text)
            .set_buttons(MessageButtons::OkCancelCustom("Let them".into(), "Cancel".into()))
            .show();
        if r != MessageDialogResult::Ok && r != MessageDialogResult::Custom("Let them".into()) {
            return;
        }
        if let Err(e) = self.files.set_others(true) {
            return say(MessageLevel::Error, NAME, &e.to_string());
        }
        self.items.others.set_checked(true);
        (self.open_when_up, self.phone_when_up) = (true, true);
        self.address(true, false);
    }

    fn open(&mut self) {
        match self.state {
            State::Running => self.tried(open_page(&conf::page(&self.options))),
            State::Starting => self.open_when_up = true,
            _ => {
                self.open_when_up = true;
                self.start();
            }
        }
    }

    fn tried(&self, r: std::io::Result<()>) {
        if let Err(e) = r {
            say(MessageLevel::Error, NAME, &e.to_string());
        }
    }

    /// The address and password for other computers, found on another thread; a password made first if there's none.
    /// `restart`: the server is started with the menu's new choice. `tell`: they're shown.
    fn address(&mut self, restart: bool, tell: bool) {
        let (program, ask) = (self.program.clone(), conf::password_arguments(&self.options, self.db.as_deref()));
        let (server, proxy) = (self.server.clone(), self.proxy.clone());
        let port = conf::https_port(&self.options, self.files.others()).unwrap_or(conf::HTTPS_PORT);
        std::thread::spawn(move || {
            let password = run::password(&program, &ask).and_then(|p| match p {
                None if restart => {
                    let (tx, rx) = channel();
                    let _ = server.send(Ask::Stop(tx));
                    let _ = rx.recv_timeout(Duration::from_secs(30));
                    run::make_password(&program, &ask)?;
                    run::password(&program, &ask)
                }
                p => Ok(p),
            });
            if restart {
                let _ = proxy.send_event(Msg::Menu("restart".into()));
            }
            let host = run::lan_address().map_or("this-computer".into(), |a| a.to_string());
            let _ = proxy.send_event(Msg::Address(
                password.map(|password| Address { page: format!("https://{host}:{port}"), password }),
                tell,
            ));
        });
    }

    fn show_address(&self, a: Address) {
        let Address { page, password } = a;
        let mut text = format!(
            "In a browser on another computer or a phone:\n{page}\n\n(It warns about the certificate the first time: the login page says how to end that.)\n\nThe hl2trx client app finds this computer by itself.\n\n"
        );
        if cfg!(windows) {
            text += "If Windows asks whether networks may reach hl2trx.exe, choose Allow: they can't connect otherwise.\n\n";
        }
        let Some(pw) = password else {
            text +=
                "There's no password: others may listen, not transmit. Set one in the page, in Radios, Remote access.";
            return say(MessageLevel::Info, "hl2trx on other computers", &text);
        };
        text += &format!("Password: {pw}");
        let copy = "Copy password";
        let r = MessageDialog::new()
            .set_title("hl2trx on other computers")
            .set_description(&text)
            .set_buttons(MessageButtons::OkCancelCustom("OK".into(), copy.into()))
            .show();
        if r == MessageDialogResult::Cancel || r == MessageDialogResult::Custom(copy.into()) {
            let done = arboard::Clipboard::new().and_then(|mut c| c.set_text(pw));
            if let Err(e) = done {
                say(MessageLevel::Error, NAME, &e.to_string());
            }
        }
    }

    /// There's a newer hl2trx, or no longer: the item put in the menu, under the server's state, or taken out.
    fn found(&mut self, n: Option<Newer>) {
        if n.is_some() != self.newer.is_some() {
            let r = if n.is_some() { self.menu.insert(&self.update, 2) } else { self.menu.remove(&self.update) };
            if r.is_err() {
                return;
            }
        }
        if let Some(n) = &n {
            self.update.set_text(format!("Update available: {}…", n.version));
        }
        self.newer = n;
    }

    /// The newer one offered: downloaded by the browser, installed by the user.
    fn offer(&self) {
        let Some(n) = &self.newer else { return };
        let how = if cfg!(windows) {
            "Download it and run it: it stops this one and takes its place."
        } else {
            "Download it, quit hl2trx server from this menu, drag the new one into Applications, and open it."
        };
        let text = format!(
            "This is {}. {how}\n\nNot while you're transmitting: the server stops. The settings and logbooks stay.",
            env!("CARGO_PKG_VERSION")
        );
        let get = "Download";
        let r = MessageDialog::new()
            .set_title(format!("hl2trx {} is available", n.version))
            .set_description(&text)
            .set_buttons(MessageButtons::OkCancelCustom(get.into(), "Not now".into()))
            .show();
        if r == MessageDialogResult::Ok || r == MessageDialogResult::Custom(get.into()) {
            self.tried(open_page(&n.get));
        }
    }

    fn chosen(&mut self, id: &str) {
        match id {
            "open" => self.open(),
            "others" => {
                let on = self.items.others.is_checked();
                if let Err(e) = self.files.set_others(on) {
                    self.items.others.set_checked(!on);
                    return say(MessageLevel::Error, NAME, &e.to_string());
                }
                if on { self.address(true, true) } else { self.start() }
            }
            "update" => self.offer(),
            "phone" => self.phone(),
            "address" => self.address(false, true),
            "login" => {
                let on = self.items.login.is_checked();
                if let Err(e) = login::set(on) {
                    self.items.login.set_checked(login::is_on());
                    say(MessageLevel::Error, NAME, &e);
                }
            }
            "options" => {
                let r = self.files.make().and_then(|()| open_text(&self.files.options()));
                self.tried(r);
            }
            "log" => self.tried(open_text(&self.files.log())),
            "restart" => self.start(),
            "quit" => self.quit(),
            _ => {}
        }
    }

    fn quit(&mut self) {
        if self.quitting {
            return;
        }
        self.quitting = true;
        self.items.status.set_text("Stopping…");
        let (server, proxy) = (self.server.clone(), self.proxy.clone());
        std::thread::spawn(move || {
            stop(&server);
            let _ = proxy.send_event(Msg::Gone);
        });
    }
}

fn stop(server: &Sender<Ask>) {
    let (tx, rx) = channel();
    if server.send(Ask::Stop(tx)).is_ok() {
        let _ = rx.recv_timeout(Duration::from_secs(25));
    }
}

/// Opened from the disk image it came on, not yet copied to Applications.
#[cfg(target_os = "macos")]
fn on_its_disk(exe: &Path) -> bool {
    exe.starts_with("/Volumes") || exe.components().any(|c| c.as_os_str() == "AppTranslocation")
}

pub fn run(at_login: bool) -> ! {
    #[allow(unused_mut)]
    let mut events = EventLoopBuilder::<Msg>::with_user_event().build();
    #[cfg(target_os = "macos")]
    {
        use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
        events.set_activation_policy(ActivationPolicy::Accessory);
    }
    let exe = std::env::current_exe().unwrap_or_default();
    #[cfg(target_os = "macos")]
    if on_its_disk(&exe) {
        say(MessageLevel::Info, NAME, "Drag hl2trx server into the Applications folder, and open it from there.");
        std::process::exit(0);
    }
    let proxy = events.create_proxy();
    #[cfg(windows)]
    {
        let p = proxy.clone();
        let first = crate::once::first(move |s| {
            let _ = p.send_event(match s {
                crate::once::Said::Open => Msg::Open,
                crate::once::Said::Quit => Msg::Quit,
            });
        });
        if !first {
            std::process::exit(0);
        }
    }
    let given = std::env::var_os("HL2TRX_SERVER_DIR").map(PathBuf::from);
    let db = given.as_ref().map(|d| d.join("hl2trx.db"));
    let dir = given.or_else(|| dirs::data_dir().map(|d| d.join("hl2trx"))).unwrap_or_else(|| "hl2trx".into());
    let files = Files { dir };

    let item = |id: &str, text: &str| MenuItem::with_id(id, text, true, None);
    let items = Items {
        status: MenuItem::with_id("status", "", false, None),
        open: item("open", "Open in browser"),
        others: CheckMenuItem::with_id("others", "Let other computers use it", true, files.others(), None),
        phone: item("phone", "Sign in a phone…"),
        address: item("address", "Address and password…"),
        login: CheckMenuItem::with_id("login", "Start when I sign in", true, login::is_on(), None),
    };
    let line = PredefinedMenuItem::separator;
    let menu = Menu::with_items(&[
        &items.open,
        &items.status,
        &line(),
        &items.others,
        &items.phone,
        &items.address,
        &line(),
        &items.login,
        &item("options", "Options…"),
        &item("log", "Log…"),
        &item("restart", "Restart"),
        &line(),
        &item("quit", "Quit hl2trx server"),
    ])
    .expect("the menu");
    {
        let p = proxy.clone();
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| {
            let _ = p.send_event(Msg::Menu(e.id.0));
        })));
        #[cfg(windows)]
        {
            use tray_icon::{MouseButton, MouseButtonState, TrayIconEvent};
            let p = proxy.clone();
            TrayIconEvent::set_event_handler(Some(move |e| {
                if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                    let _ = p.send_event(Msg::Open);
                }
            }));
        }
    }
    let server = {
        let p = proxy.clone();
        run::look_after(move |s| {
            let _ = p.send_event(Msg::Server(s));
        })
    };
    let page = Arc::new(Mutex::new(String::new()));
    {
        let (page, p) = (page.clone(), proxy.clone());
        std::thread::spawn(move || {
            let mut said = None;
            loop {
                std::thread::sleep(newer::EVERY);
                let at = page.lock().expect("the page").clone();
                // (a server that doesn't say, stopped or starting, changes nothing)
                if let Some(n) = newer::ask(&at).filter(|n| *n != said) {
                    said.clone_from(&n);
                    if p.send_event(Msg::Newer(n)).is_err() {
                        return;
                    }
                }
            }
        });
    }
    let mut app = App {
        program: exe.with_file_name(format!("hl2trx{}", std::env::consts::EXE_SUFFIX)),
        files,
        db,
        options: Vec::new(),
        state: State::Stopped,
        open_when_up: !at_login,
        phone_when_up: false,
        quitting: false,
        server,
        proxy,
        items,
        menu,
        update: item("update", ""),
        newer: None,
        page,
        tray: None,
    };
    events.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        match event {
            Event::NewEvents(tao::event::StartCause::Init) => {
                // (made once the loop runs: macOS shows no icon made before)
                let t = TrayIconBuilder::new()
                    .with_menu(Box::new(app.menu.clone()))
                    .with_menu_on_left_click(cfg!(target_os = "macos"))
                    .with_tooltip(NAME);
                #[cfg(target_os = "macos")]
                let t = t.with_icon_templated(icon());
                #[cfg(windows)]
                let t = t.with_icon(icon());
                match t.build() {
                    Ok(t) => app.tray = Some(t),
                    Err(e) => say(MessageLevel::Error, NAME, &format!("its icon can't be shown: {e}")),
                }
                app.start();
            }
            Event::UserEvent(m) => match m {
                Msg::Menu(id) => app.chosen(&id),
                Msg::Open => app.open(),
                Msg::Server(s) if !app.quitting => app.now(s),
                Msg::Server(_) => {}
                Msg::Address(Ok(a), tell) => {
                    if tell {
                        app.show_address(a);
                    }
                }
                Msg::Address(Err(e), _) => {
                    (app.open_when_up, app.phone_when_up) = (false, false);
                    say(MessageLevel::Error, NAME, &format!("The password can't be had: {e}"));
                }
                Msg::Newer(n) => app.found(n),
                Msg::Quit => app.quit(),
                Msg::Gone => *flow = ControlFlow::Exit,
            },
            #[cfg(target_os = "macos")]
            Event::Reopen { .. } => app.open(),
            // (the computer shutting down, or the user signing out: the radio let go first)
            Event::LoopDestroyed => {
                if !app.quitting {
                    stop(&app.server);
                }
                app.tray = None;
            }
            _ => {}
        }
    })
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn opened_from_its_disk() {
        let p = "/hl2trx server.app/Contents/MacOS/hl2trx-server";
        assert!(on_its_disk(Path::new(&format!("/Volumes/hl2trx server{p}"))));
        assert!(on_its_disk(Path::new(&format!("/private/var/folders/x/AppTranslocation/ABC/d{p}"))));
        assert!(!on_its_disk(Path::new(&format!("/Applications{p}"))));
    }

    #[test]
    fn the_icon_reads() {
        icon();
    }
}
