//! The Bluetooth screen: one place to add and look after speakers, headphones, remotes, game controllers (which then work as
//! remotes: the input hub already reads them) and keyboards. Headless: it holds what the viewer sees as a [`View`], takes
//! remote keys, and asks the session for work as [`Cmd`]s. The window layer runs the commands and feeds back [`Event`]s.
//!
//! The flow is short on purpose:
//!   Home (my devices, "Add a device")  ->  Scan (what is nearby, nearest first)  ->  one OK to set a device up
//!   -> Pairing -> Trusting -> Connecting (-> TV sound for speakers) -> "Ready", with what the device does now.
//! Anything that goes wrong ends on a plain sentence and a "Try again" that is already focused.

use crate::host::bluetooth::{self as bt, Adapter, Cmd, Device, Event, Kind, Role};
use crate::{Action, Effect, Route, Screen};

pub const ROUTE: &str = "tv.bluetooth";
const STEP_TIMEOUT_MS: u64 = 45_000;
const SCAN_TIMEOUT_MS: u64 = 180_000;

/// The pictures the view uses; the window maps each to an icon file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BtIcon {
    Bluetooth,
    BluetoothOff,
    Speaker,
    Headphones,
    Remote,
    Controller,
    Keyboard,
    Mouse,
    Phone,
    Computer,
    Other,
    Add,
    Check,
    Warning,
    Renew,
    Trash,
    Back,
}

impl BtIcon {
    pub fn of(k: Kind) -> Self {
        match k {
            Kind::Speaker => BtIcon::Speaker,
            Kind::Headphones => BtIcon::Headphones,
            Kind::Remote => BtIcon::Remote,
            Kind::Controller => BtIcon::Controller,
            Kind::Keyboard => BtIcon::Keyboard,
            Kind::Mouse => BtIcon::Mouse,
            Kind::Phone => BtIcon::Phone,
            Kind::Computer => BtIcon::Computer,
            Kind::Other => BtIcon::Other,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ViewRow {
    pub icon: BtIcon,
    pub title: String,
    pub detail: String,
    /// A small right-hand tag: "Connected", "On", "Very close".
    pub badge: Option<String>,
    /// Greyed (not removed), like the navigation icons.
    pub dim: bool,
}

/// Everything the window draws.
#[derive(Debug, Clone, PartialEq)]
pub struct View {
    pub title: String,
    pub subtitle: String,
    pub icon: BtIcon,
    /// Paragraphs under the heading.
    pub body: Vec<String>,
    /// A number to show very large (the pairing code).
    pub big: Option<String>,
    /// Progress through setting a device up: the step names and the current one.
    pub steps: Option<(Vec<&'static str>, usize)>,
    pub rows: Vec<ViewRow>,
    pub focus: usize,
    /// The key line at the bottom.
    pub keys: String,
    /// Something is happening; show activity.
    pub busy: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Pairing,
    Trusting,
    Connecting,
    Sound,
}

#[derive(Debug, Clone, PartialEq)]
enum Mode {
    Home,
    Scan,
    /// Setting a device up (or reconnecting one: `pair` false).
    Working { step: Step, pair: bool },
    Confirm { code: String },
    ShowCode { code: String },
    Done { sound: Option<bool> },
    Failed { headline: &'static str, hint: &'static str },
    Menu,
    Forget,
}

#[derive(Debug, Clone, PartialEq)]
enum Item {
    Add,
    Power,
    Device(String),
    ScanAgain,
    ShowAll,
    Yes,
    No,
    Cancel,
    Finish,
    AddAnother,
    TryAgain,
    ToggleConnect,
    UseForSound,
    Rename,
    ForgetAsk,
    ForgetYes,
    Keep,
    Close,
}

pub struct BtScreen {
    adapter: Adapter,
    devices: Vec<Device>,
    mode: Mode,
    sel: usize,
    /// The device being set up or managed.
    target: Option<String>,
    show_all: bool,
    scanning: bool,
    scan_started: u64,
    step_started: u64,
    now: u64,
    /// The first look at the adapter has arrived (until then the screen says "Looking...", not "no adapter").
    seen: bool,
    out: Vec<Cmd>,
    toast: Option<String>,
    /// The viewer asked to rename the device (mac, current name); the host opens the keyboard.
    rename: Option<(String, String)>,
}

impl Default for BtScreen {
    fn default() -> Self {
        Self::new()
    }
}

impl BtScreen {
    pub fn new() -> Self {
        Self { adapter: Adapter::default(), devices: Vec::new(), mode: Mode::Home, sel: 0, target: None, show_all: false, scanning: false, scan_started: 0, step_started: 0, now: 0, seen: false, out: Vec::new(), toast: None, rename: None }
    }

    /// Commands waiting for the session, once.
    pub fn take_cmds(&mut self) -> Vec<Cmd> {
        std::mem::take(&mut self.out)
    }

    /// A rename the viewer asked for, once: (address, current name).
    pub fn take_rename_request(&mut self) -> Option<(String, String)> {
        self.rename.take()
    }

    /// The viewer typed a new name. Refused (with the reason) when it is not a usable name.
    pub fn rename_to(&mut self, mac: &str, name: &str) -> Result<(), &'static str> {
        if !bt::valid_alias(name) {
            return Err("A name has 1 to 48 characters");
        }
        let name = name.trim().to_string();
        if let Some(d) = self.devices.iter_mut().find(|d| d.mac == mac) {
            d.name = name.clone();
        }
        self.out.push(Cmd::Rename(mac.to_string(), name));
        Ok(())
    }

    /// Whether the radio is hunting for devices right now (the window keeps the scan going only while this is true).
    pub fn scanning(&self) -> bool {
        self.scanning
    }

    fn dev(&self, mac: &str) -> Option<&Device> {
        self.devices.iter().find(|d| d.mac == mac)
    }

    fn target_dev(&self) -> Option<Device> {
        self.target.as_deref().and_then(|m| self.dev(m)).cloned()
    }

    fn target_kind(&self) -> Kind {
        self.target_dev().map(|d| d.kind).unwrap_or(Kind::Other)
    }

    fn target_name(&self) -> String {
        self.target_dev().map(|d| d.name).unwrap_or_else(|| "the device".into())
    }

    // ---- what is on screen, as a list of items -------------------------------------------------------------------------

    fn items(&self) -> Vec<Item> {
        match &self.mode {
            Mode::Home => {
                if !self.adapter.present {
                    return vec![];
                }
                if !self.adapter.powered {
                    return vec![Item::Power];
                }
                let mut v = vec![Item::Add];
                v.extend(bt::mine(&self.devices).into_iter().map(|d| Item::Device(d.mac)));
                v.push(Item::Power);
                v
            }
            Mode::Scan => {
                let mut v: Vec<Item> = bt::nearby(&self.devices, self.show_all).into_iter().map(|d| Item::Device(d.mac)).collect();
                if !self.scanning {
                    v.push(Item::ScanAgain);
                }
                v.push(Item::ShowAll);
                v.push(Item::Close);
                v
            }
            Mode::Working { .. } | Mode::ShowCode { .. } => vec![Item::Cancel],
            Mode::Confirm { .. } => vec![Item::Yes, Item::No],
            Mode::Done { .. } => vec![Item::Finish, Item::AddAnother],
            Mode::Failed { .. } => vec![Item::TryAgain, Item::Close],
            Mode::Menu => {
                let mut v = vec![Item::ToggleConnect];
                if self.target_kind().role() == Role::Audio && self.target_dev().map(|d| d.connected).unwrap_or(false) {
                    v.push(Item::UseForSound);
                }
                v.push(Item::Rename);
                v.push(Item::ForgetAsk);
                v.push(Item::Close);
                v
            }
            Mode::Forget => vec![Item::Keep, Item::ForgetYes],
        }
    }

    fn clamp(&mut self) {
        let n = self.items().len();
        self.sel = self.sel.min(n.saturating_sub(1));
    }

    fn go(&mut self, mode: Mode, sel: usize) {
        self.mode = mode;
        self.sel = sel;
        self.step_started = self.now;
        self.clamp();
    }

    fn go_home(&mut self) {
        self.stop_scan();
        self.target = None;
        self.go(Mode::Home, 0);
    }

    fn start_scan(&mut self) {
        if !self.scanning {
            self.scanning = true;
            self.out.push(Cmd::Scan(true));
        }
        self.scan_started = self.now;
    }

    fn stop_scan(&mut self) {
        if self.scanning {
            self.scanning = false;
            self.out.push(Cmd::Scan(false));
        }
    }

    // ---- input ---------------------------------------------------------------------------------------------------------

    fn press(&mut self, a: Action) {
        let n = self.items().len();
        match a {
            Action::Up => self.sel = self.sel.saturating_sub(1),
            Action::Down => self.sel = (self.sel + 1).min(n.saturating_sub(1)),
            Action::PageUp => self.sel = self.sel.saturating_sub(4),
            Action::PageDown => self.sel = (self.sel + 4).min(n.saturating_sub(1)),
            Action::Ok => {
                if let Some(it) = self.items().get(self.sel).cloned() {
                    self.choose(it);
                }
            }
            Action::Back => self.back(),
            // Colour keys are shortcuts for what the legend says.
            Action::Yellow if self.mode == Mode::Scan => self.choose(Item::ShowAll),
            Action::Blue if self.mode == Mode::Scan => self.choose(Item::ScanAgain),
            Action::Green if self.mode == Mode::Home && self.adapter.present && self.adapter.powered => self.choose(Item::Add),
            _ => {}
        }
    }

    /// Back: one step toward Home. (At Home the navigator closes the screen: `captures_back` is false there.)
    fn back(&mut self) {
        match self.mode.clone() {
            Mode::Working { .. } | Mode::ShowCode { .. } | Mode::Confirm { .. } => self.cancel_pairing(),
            Mode::Forget => self.go(Mode::Menu, 0),
            Mode::Scan | Mode::Menu | Mode::Failed { .. } | Mode::Done { .. } | Mode::Home => self.go_home(),
        }
    }

    fn cancel_pairing(&mut self) {
        if let Some(m) = self.target.clone() {
            self.out.push(Cmd::CancelPair(m));
        }
        self.go_home();
    }

    fn begin(&mut self, mac: String, pair: bool) {
        self.stop_scan();
        self.target = Some(mac.clone());
        if pair {
            self.out.push(Cmd::Pair(mac));
            self.go(Mode::Working { step: Step::Pairing, pair: true }, 0);
        } else {
            self.out.push(Cmd::Connect(mac));
            self.go(Mode::Working { step: Step::Connecting, pair: false }, 0);
        }
    }

    fn choose(&mut self, it: Item) {
        match it {
            Item::Add => {
                self.start_scan();
                self.go(Mode::Scan, 0);
            }
            Item::Power => {
                let on = !self.adapter.powered;
                self.out.push(Cmd::Power(on));
                self.adapter.powered = on;
                self.clamp();
            }
            Item::Device(mac) => match self.mode {
                Mode::Scan => self.begin(mac, true),
                _ => {
                    self.target = Some(mac);
                    self.go(Mode::Menu, 0);
                }
            },
            Item::ScanAgain => self.start_scan(),
            Item::ShowAll => self.show_all = !self.show_all,
            Item::Yes => self.out.push(Cmd::Confirm(true)),
            Item::No => {
                self.out.push(Cmd::Confirm(false));
                self.cancel_pairing();
            }
            Item::Cancel => self.cancel_pairing(),
            Item::Finish | Item::Close => self.go_home(),
            Item::AddAnother => {
                self.target = None;
                self.start_scan();
                self.go(Mode::Scan, 0);
            }
            Item::TryAgain => {
                if let Some(m) = self.target.clone() {
                    let pair = !self.dev(&m).map(|d| d.paired).unwrap_or(false);
                    self.begin(m, pair);
                }
            }
            Item::ToggleConnect => {
                if let Some(d) = self.target_dev() {
                    if d.connected {
                        self.out.push(Cmd::Disconnect(d.mac.clone()));
                        self.toast = Some(format!("{} disconnected", d.name));
                        self.go_home();
                    } else {
                        self.begin(d.mac, false);
                    }
                }
            }
            Item::UseForSound => {
                if let Some(m) = self.target.clone() {
                    self.out.push(Cmd::UseForSound(m));
                    self.go(Mode::Working { step: Step::Sound, pair: false }, 0);
                }
            }
            Item::Rename => {
                if let Some(d) = self.target_dev() {
                    self.rename = Some((d.mac, d.name));
                }
            }
            Item::ForgetAsk => self.go(Mode::Forget, 0),
            Item::Keep => self.go(Mode::Menu, 0),
            Item::ForgetYes => {
                if let Some(m) = self.target.clone() {
                    self.toast = Some(format!("Forgot {}", self.target_name()));
                    self.out.push(Cmd::Remove(m.clone()));
                    self.devices.retain(|d| d.mac != m);
                }
                self.go_home();
            }
        }
    }

    // ---- what comes back from bluetoothctl -----------------------------------------------------------------------------

    pub fn apply(&mut self, ev: Event) {
        let working = matches!(self.mode, Mode::Working { .. } | Mode::Confirm { .. } | Mode::ShowCode { .. });
        match ev {
            Event::Snapshot(a, devices) => {
                self.seen = true;
                self.adapter = a;
                self.devices = devices;
                // A device we were connecting shows as connected: we are done, whatever the agent said.
                if let (Mode::Working { step: Step::Connecting, .. }, Some(d)) = (&self.mode, self.target_dev()) {
                    if d.connected && d.paired {
                        self.connected_now();
                    }
                }
                if matches!(self.mode, Mode::Menu | Mode::Forget) && self.target_dev().is_none() {
                    self.go_home();
                }
                self.clamp();
            }
            Event::Ready => {}
            Event::NoAdapter => {
                self.seen = true;
                self.adapter.present = false;
            }
            Event::Confirm(code) => {
                // Only for a pairing we started. A stranger's pairing request is refused.
                if working {
                    self.go(Mode::Confirm { code }, 0);
                } else {
                    self.out.push(Cmd::Confirm(false));
                }
            }
            Event::ShowPasskey(code) if working => self.go(Mode::ShowCode { code }, 0),
            Event::ShowPasskey(_) => {}
            Event::PinRequest => self.out.push(Cmd::Pin("0000".into())),
            Event::Authorize => self.out.push(Cmd::Confirm(working)),
            Event::PairOk if working => {
                if let Some(m) = self.target.clone() {
                    self.out.push(Cmd::Trust(m));
                }
                self.go(Mode::Working { step: Step::Trusting, pair: true }, 0);
            }
            Event::TrustOk => {
                if let (Mode::Working { step: Step::Trusting, .. }, Some(m)) = (&self.mode, self.target.clone()) {
                    self.out.push(Cmd::Connect(m));
                    self.go(Mode::Working { step: Step::Connecting, pair: true }, 0);
                }
            }
            Event::ConnectOk if matches!(self.mode, Mode::Working { step: Step::Connecting, .. }) => self.connected_now(),
            Event::PairFail(r) | Event::ConnectFail(r) if working => {
                let (headline, hint) = bt::friendly_failure(&r, self.target_kind());
                self.go(Mode::Failed { headline, hint }, 0);
            }
            Event::Gone if working => {
                let (headline, hint) = bt::friendly_failure("page timeout", self.target_kind());
                self.go(Mode::Failed { headline, hint }, 0);
            }
            Event::SinkSet(ok) if matches!(self.mode, Mode::Working { step: Step::Sound, .. }) => {
                self.go(Mode::Done { sound: Some(ok) }, 0);
            }
            _ => {}
        }
    }

    /// Connected: speakers get the TV's sound next; everything else is ready.
    fn connected_now(&mut self) {
        if self.target_kind().role() == Role::Audio {
            if let Some(m) = self.target.clone() {
                self.out.push(Cmd::UseForSound(m));
            }
            self.go(Mode::Working { step: Step::Sound, pair: true }, 0);
        } else {
            self.go(Mode::Done { sound: None }, 0);
        }
    }

    /// Timeouts. Called about four times a second.
    fn clock(&mut self, now: u64) {
        self.now = now;
        match self.mode.clone() {
            Mode::Working { step, .. } if now.saturating_sub(self.step_started) > STEP_TIMEOUT_MS => {
                if step == Step::Sound {
                    // The pairing worked; only the switch of sound did not. Say so rather than failing.
                    self.go(Mode::Done { sound: Some(false) }, 0);
                } else {
                    if let Some(m) = self.target.clone() {
                        self.out.push(Cmd::CancelPair(m));
                    }
                    let (headline, hint) = bt::friendly_failure("page timeout", self.target_kind());
                    self.go(Mode::Failed { headline, hint }, 0);
                }
            }
            Mode::Scan if self.scanning && now.saturating_sub(self.scan_started) > SCAN_TIMEOUT_MS => {
                self.stop_scan();
                self.clamp();
            }
            _ => {}
        }
    }

    // ---- what the viewer sees ------------------------------------------------------------------------------------------

    pub fn view(&self) -> View {
        let items = self.items();
        let row_of = |it: &Item| self.row(it);
        let mut v = View {
            title: "Bluetooth".into(),
            subtitle: String::new(),
            icon: BtIcon::Bluetooth,
            body: vec![],
            big: None,
            steps: None,
            rows: items.iter().map(row_of).collect(),
            focus: self.sel.min(items.len().saturating_sub(1)),
            keys: "Up / Down  choose      OK  select      Back  close".into(),
            busy: false,
        };
        let name = self.target_name();
        match &self.mode {
            Mode::Home => {
                if !self.seen {
                    v.subtitle = "Looking for the Bluetooth adapter\u{2026}".into();
                    v.busy = true;
                } else if !self.adapter.present {
                    v.icon = BtIcon::BluetoothOff;
                    v.subtitle = "No Bluetooth adapter found".into();
                    v.body = vec!["Plug in a Bluetooth adapter, or use a model that has one built in. This screen will pick it up by itself.".into()];
                } else if !self.adapter.powered {
                    v.icon = BtIcon::BluetoothOff;
                    v.subtitle = "Bluetooth is off".into();
                    v.body = vec!["Turn it on to add speakers, headphones, remotes and game controllers.".into()];
                } else {
                    let n = bt::mine(&self.devices).len();
                    v.subtitle = if n == 0 { "Nothing added yet. Choose Add a device to begin.".into() } else { format!("{n} device{} added", if n == 1 { "" } else { "s" }) };
                }
            }
            Mode::Scan => {
                v.title = "Add a device".into();
                v.icon = BtIcon::Add;
                v.busy = self.scanning;
                let any = items.iter().any(|i| matches!(i, Item::Device(_)));
                if any {
                    v.subtitle = if self.scanning { "Choose your device. Nearest first.".into() } else { "Scan paused. Choose your device or scan again.".into() };
                    v.body = vec![];
                } else {
                    v.subtitle = if self.scanning { "Looking for devices\u{2026}".into() } else { "Nothing found".into() };
                    v.body = vec![
                        "Put your device in pairing mode so it can be found:".into(),
                        "Speakers and headphones: hold the Bluetooth button until the light flashes.".into(),
                        "Remotes: hold the pairing buttons (often Back + Home).".into(),
                        "Game controllers: hold the pairing button until the light flashes fast.".into(),
                    ];
                }
                v.keys = "Up / Down  choose      OK  set up      Yellow  other devices      Blue  scan again      Back  cancel".into();
            }
            Mode::Working { step, pair } => {
                v.title = if *pair { format!("Setting up {name}") } else { format!("Connecting {name}") };
                v.icon = BtIcon::of(self.target_kind());
                v.busy = true;
                let names: Vec<&'static str> = if *pair {
                    if self.target_kind().role() == Role::Audio { vec!["Pair", "Trust", "Connect", "TV sound"] } else { vec!["Pair", "Trust", "Connect"] }
                } else if matches!(step, Step::Sound) {
                    vec!["TV sound"]
                } else {
                    vec!["Connect"]
                };
                let cur = match (step, *pair) {
                    (Step::Pairing, _) => 0,
                    (Step::Trusting, _) => 1,
                    (Step::Connecting, true) => 2,
                    (Step::Connecting, false) => 0,
                    (Step::Sound, true) => 3,
                    (Step::Sound, false) => 0,
                };
                v.steps = Some((names, cur));
                v.subtitle = match step {
                    Step::Pairing => "Pairing\u{2026} keep the device close and switched on".into(),
                    Step::Trusting => "Remembering it for next time\u{2026}".into(),
                    Step::Connecting => "Connecting\u{2026}".into(),
                    Step::Sound => "Switching the TV's sound to it\u{2026}".into(),
                };
                v.keys = "Back  cancel".into();
            }
            Mode::Confirm { code } => {
                v.title = format!("Pair with {name}?");
                v.icon = BtIcon::of(self.target_kind());
                v.subtitle = "Is this the same number the device shows?".into();
                v.big = Some(code.clone());
                v.body = vec!["If the device has no screen, choose Yes.".into()];
                v.keys = "Up / Down  choose      OK  select      Back  cancel".into();
            }
            Mode::ShowCode { code } => {
                v.title = format!("Pair with {name}");
                v.icon = BtIcon::of(self.target_kind());
                v.subtitle = "Type this number on the device, then press Enter".into();
                v.big = Some(code.clone());
                v.busy = true;
                v.keys = "Back  cancel".into();
            }
            Mode::Done { sound } => {
                let k = self.target_kind();
                v.title = format!("{name} is ready");
                v.icon = BtIcon::Check;
                v.subtitle = done_line(k, *sound).into();
                v.body = done_help(k);
                v.keys = "Up / Down  choose      OK  select".into();
            }
            Mode::Failed { headline, hint } => {
                v.title = format!("{name} did not connect");
                v.icon = BtIcon::Warning;
                v.subtitle = (*headline).into();
                v.body = vec![(*hint).into()];
            }
            Mode::Menu => {
                let d = self.target_dev();
                v.title = name.clone();
                v.icon = BtIcon::of(self.target_kind());
                v.subtitle = d.map(|d| d.status_line()).unwrap_or_default();
            }
            Mode::Forget => {
                v.title = format!("Forget {name}?");
                v.icon = BtIcon::Trash;
                v.subtitle = "It will have to be paired again to be used.".into();
            }
        }
        v
    }

    fn row(&self, it: &Item) -> ViewRow {
        let r = |icon, title: &str, detail: &str| ViewRow { icon, title: title.into(), detail: detail.into(), badge: None, dim: false };
        match it {
            Item::Add => r(BtIcon::Add, "Add a device", "Speakers, headphones, remotes, game controllers, keyboards"),
            Item::Power => {
                let mut x = r(if self.adapter.powered { BtIcon::Bluetooth } else { BtIcon::BluetoothOff }, "Bluetooth", if self.adapter.powered { "Turn off" } else { "Turn on" });
                x.badge = Some(if self.adapter.powered { "On" } else { "Off" }.into());
                x
            }
            Item::Device(mac) => match self.dev(mac) {
                Some(d) => {
                    let mut x = r(BtIcon::of(d.kind), &d.name, &if matches!(self.mode, Mode::Scan) { scan_detail(d) } else { d.status_line() });
                    x.badge = match self.mode {
                        Mode::Scan => d.signal_word().map(str::to_string),
                        _ => d.connected.then(|| "Connected".to_string()),
                    };
                    // A device that reports a flat battery is worth a nudge.
                    if matches!(d.battery, Some(b) if b <= 15) && !matches!(self.mode, Mode::Scan) {
                        x.badge = Some(format!("Low battery {}%", d.battery.unwrap_or(0)));
                    }
                    x
                }
                None => r(BtIcon::Other, "Device", ""),
            },
            Item::ScanAgain => r(BtIcon::Renew, "Scan again", "Look for devices for another few minutes"),
            Item::ShowAll => {
                let mut x = r(BtIcon::Other, "Other devices", if self.show_all { "Showing phones, computers and more" } else { "Hidden: phones, computers and more" });
                x.badge = Some(if self.show_all { "Shown" } else { "Hidden" }.into());
                x
            }
            Item::Yes => r(BtIcon::Check, "Yes, they match", "Pair"),
            Item::No => r(BtIcon::Back, "No", "Cancel the pairing"),
            Item::Cancel => r(BtIcon::Back, "Cancel", ""),
            Item::Finish => r(BtIcon::Check, "Done", ""),
            Item::AddAnother => r(BtIcon::Add, "Add another device", ""),
            Item::TryAgain => r(BtIcon::Renew, "Try again", ""),
            Item::ToggleConnect => {
                if self.target_dev().map(|d| d.connected).unwrap_or(false) {
                    r(BtIcon::Back, "Disconnect", "Keep it paired but stop using it now")
                } else {
                    r(BtIcon::Bluetooth, "Connect", "Use it now")
                }
            }
            Item::Rename => r(BtIcon::Other, "Rename", "Give it a name you will recognise"),
            Item::UseForSound => r(BtIcon::Speaker, "Use for TV sound", "Play the TV's sound through it"),
            Item::ForgetAsk => r(BtIcon::Trash, "Forget this device", "Remove its pairing"),
            Item::ForgetYes => r(BtIcon::Trash, "Forget it", ""),
            Item::Keep => r(BtIcon::Back, "Keep it", ""),
            Item::Close => r(BtIcon::Back, "Back", ""),
        }
    }
}

fn scan_detail(d: &Device) -> String {
    let mut s = d.kind.label().to_string();
    if let Some(b) = d.battery {
        s.push_str(&format!("  \u{b7}  Battery {b}%"));
    }
    s
}

fn done_line(k: Kind, sound: Option<bool>) -> &'static str {
    match (k.role(), sound) {
        (Role::Audio, Some(true)) => "The TV's sound now plays through it.",
        (Role::Audio, Some(false)) => "Connected. The TV's sound has not moved to it yet.",
        (Role::Audio, None) => "Connected.",
        (Role::Control, _) => match k {
            Kind::Controller => "It works as a remote now.",
            Kind::Remote => "The remote is ready to use.",
            Kind::Keyboard => "Start typing: it works anywhere you can type.",
            _ => "It is ready to use.",
        },
        _ => "Connected.",
    }
}

fn done_help(k: Kind) -> Vec<String> {
    match k {
        Kind::Controller => vec![
            "Try it now: press Down on the D-pad.".into(),
            "D-pad  move      A  OK      B  Back      Menu button  Menu".into(),
            "X  Info      Y  Search      Bumpers  channel up / down      Triggers  skip".into(),
        ],
        Kind::Remote => vec!["Try it now: press an arrow key and OK.".into()],
        Kind::Headphones | Kind::Speaker => vec!["Change the volume with the TV's volume keys. If the picture and sound drift apart, tell us in Settings > Sound.".into()],
        _ => vec![],
    }
}

impl Screen for BtScreen {
    fn route(&self) -> Route {
        Route::Other(ROUTE.into())
    }

    fn handle(&mut self, action: Action, now_ms: u64) -> Vec<Effect> {
        self.now = now_ms;
        self.press(action);
        self.effects()
    }

    fn tick(&mut self, now_ms: u64) -> Vec<Effect> {
        self.clock(now_ms);
        self.effects()
    }

    fn captures_back(&self) -> bool {
        self.mode != Mode::Home
    }

    fn focused(&self) -> Option<u32> {
        Some(self.sel as u32)
    }
}

impl BtScreen {
    fn effects(&mut self) -> Vec<Effect> {
        let mut fx = Vec::new();
        if let Some(t) = self.toast.take() {
            fx.push(Effect::Toast(t));
        }
        if self.rename.is_some() {
            fx.push(Effect::Custom("bt:rename".into()));
        }
        if !self.out.is_empty() {
            fx.push(Effect::Custom("bt:cmds".into()));
        }
        fx
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(mac: &str, name: &str, kind: Kind, paired: bool, connected: bool, rssi: Option<i32>) -> Device {
        Device { mac: mac.into(), name: name.into(), kind, paired, trusted: paired, connected, rssi, battery: None }
    }

    const PAD: &str = "11:22:33:44:55:66";
    const BUDS: &str = "AA:BB:CC:DD:EE:01";
    const ON: fn() -> Adapter = || Adapter { present: true, name: "tv".into(), powered: true, discovering: false };

    fn screen(devs: Vec<Device>) -> BtScreen {
        let mut s = BtScreen::new();
        s.apply(Event::Snapshot(ON(), devs));
        s
    }

    fn press(s: &mut BtScreen, a: Action) {
        s.handle(a, 1000);
    }

    #[test]
    fn a_first_run_home_offers_one_obvious_thing() {
        let s = screen(vec![]);
        let v = s.view();
        assert_eq!(v.rows[0].title, "Add a device");
        assert!(v.subtitle.contains("Nothing added yet"));
        assert_eq!(v.focus, 0);
        assert!(!s.captures_back(), "Back at Home leaves the screen");
    }

    #[test]
    fn before_the_first_look_it_says_looking_and_without_an_adapter_it_says_so() {
        let s = BtScreen::new();
        assert!(s.view().subtitle.contains("Looking"));
        let mut s = BtScreen::new();
        s.apply(Event::NoAdapter);
        let v = s.view();
        assert!(v.subtitle.contains("No Bluetooth adapter") && v.rows.is_empty());
    }

    #[test]
    fn with_bluetooth_off_the_only_row_turns_it_on() {
        let mut s = BtScreen::new();
        s.apply(Event::Snapshot(Adapter { present: true, name: "x".into(), powered: false, discovering: false }, vec![]));
        assert_eq!(s.view().rows.len(), 1);
        press(&mut s, Action::Ok);
        assert_eq!(s.take_cmds(), vec![Cmd::Power(true)]);
        assert_eq!(s.view().rows.last().unwrap().badge.as_deref(), Some("On"), "shown at once, before the next look");
    }

    #[test]
    fn my_devices_are_listed_with_state_and_ok_opens_a_menu() {
        let mut s = screen(vec![dev(BUDS, "Buds", Kind::Headphones, true, true, None), dev(PAD, "Pad", Kind::Controller, true, false, None)]);
        let v = s.view();
        assert_eq!(v.rows.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(), ["Add a device", "Buds", "Pad", "Bluetooth"]);
        assert_eq!(v.rows[1].badge.as_deref(), Some("Connected"));
        press(&mut s, Action::Down);
        press(&mut s, Action::Ok);
        let m = s.view();
        assert_eq!(m.title, "Buds");
        assert_eq!(m.rows.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(), ["Disconnect", "Use for TV sound", "Rename", "Forget this device", "Back"]);
        press(&mut s, Action::Back);
        assert_eq!(s.view().title, "Bluetooth");
    }

    #[test]
    fn adding_scans_lists_what_is_set_up_able_nearest_first_and_stops_when_you_leave() {
        let mut s = screen(vec![dev(PAD, "Pad", Kind::Controller, false, false, Some(-50)), dev("00:00:00:00:00:09", "Phone", Kind::Phone, false, false, Some(-30))]);
        press(&mut s, Action::Ok);
        assert_eq!(s.take_cmds(), vec![Cmd::Scan(true)]);
        let v = s.view();
        assert_eq!(v.title, "Add a device");
        assert_eq!(v.rows[0].title, "Pad");
        assert_eq!(v.rows[0].badge.as_deref(), Some("Very close"), "signal in words");
        assert!(v.rows.iter().all(|r| r.title != "Phone"), "phones stay hidden until asked");
        press(&mut s, Action::Yellow);
        assert!(s.view().rows.iter().any(|r| r.title == "Phone"));
        press(&mut s, Action::Back);
        assert_eq!(s.take_cmds(), vec![Cmd::Scan(false)]);
        assert_eq!(s.view().title, "Bluetooth");
    }

    #[test]
    fn an_empty_scan_teaches_how_to_put_a_device_in_pairing_mode() {
        let mut s = screen(vec![]);
        press(&mut s, Action::Ok);
        let v = s.view();
        assert!(v.subtitle.contains("Looking") && v.busy);
        assert!(v.body.iter().any(|l| l.contains("Game controllers")));
    }

    fn pick_pad(s: &mut BtScreen) {
        press(s, Action::Ok); // Add a device
        s.take_cmds();
        press(s, Action::Ok); // the pad
    }

    #[test]
    fn a_game_controller_goes_pair_trust_connect_and_becomes_a_remote() {
        let mut s = screen(vec![dev(PAD, "Pad", Kind::Controller, false, false, Some(-50))]);
        pick_pad(&mut s);
        let cmds = s.take_cmds();
        assert_eq!(cmds, vec![Cmd::Scan(false), Cmd::Pair(PAD.into())], "the scan stops, then pairing starts");
        let v = s.view();
        assert_eq!(v.steps.as_ref().unwrap().0, vec!["Pair", "Trust", "Connect"]);
        s.apply(Event::PairOk);
        assert_eq!(s.take_cmds(), vec![Cmd::Trust(PAD.into())]);
        s.apply(Event::TrustOk);
        assert_eq!(s.take_cmds(), vec![Cmd::Connect(PAD.into())]);
        assert_eq!(s.view().steps.unwrap().1, 2);
        s.apply(Event::ConnectOk);
        let v = s.view();
        assert_eq!(v.title, "Pad is ready");
        assert_eq!(v.subtitle, "It works as a remote now.");
        assert!(v.body.iter().any(|l| l.contains("A  OK")), "what the buttons do");
        assert_eq!(v.rows[0].title, "Done");
        press(&mut s, Action::Ok);
        assert_eq!(s.view().title, "Bluetooth");
    }

    #[test]
    fn a_speaker_also_gets_the_tv_sound_and_says_so() {
        let mut s = screen(vec![dev(BUDS, "Buds", Kind::Headphones, false, false, Some(-60))]);
        pick_pad(&mut s);
        assert_eq!(s.view().steps.as_ref().unwrap().0, vec!["Pair", "Trust", "Connect", "TV sound"]);
        s.take_cmds();
        s.apply(Event::PairOk);
        s.apply(Event::TrustOk);
        s.take_cmds();
        s.apply(Event::ConnectOk);
        assert_eq!(s.take_cmds(), vec![Cmd::UseForSound(BUDS.into())]);
        assert!(s.view().subtitle.contains("Switching"));
        s.apply(Event::SinkSet(true));
        assert_eq!(s.view().subtitle, "The TV's sound now plays through it.");
    }

    #[test]
    fn a_connection_that_shows_in_the_next_look_finishes_the_flow_even_if_the_agent_was_silent() {
        let mut s = screen(vec![dev(PAD, "Pad", Kind::Controller, false, false, Some(-50))]);
        pick_pad(&mut s);
        s.apply(Event::PairOk);
        s.apply(Event::TrustOk);
        s.apply(Event::Snapshot(ON(), vec![dev(PAD, "Pad", Kind::Controller, true, true, None)]));
        assert_eq!(s.view().title, "Pad is ready");
    }

    #[test]
    fn a_passkey_is_shown_and_yes_answers_the_agent() {
        let mut s = screen(vec![dev(PAD, "Pad", Kind::Controller, false, false, Some(-50))]);
        pick_pad(&mut s);
        s.take_cmds();
        s.apply(Event::Confirm("123456".into()));
        let v = s.view();
        assert_eq!(v.big.as_deref(), Some("123456"));
        assert_eq!(v.rows[0].title, "Yes, they match");
        press(&mut s, Action::Ok);
        assert_eq!(s.take_cmds(), vec![Cmd::Confirm(true)]);
        s.apply(Event::PairOk);
        assert!(matches!(s.mode, Mode::Working { step: Step::Trusting, .. }));
    }

    #[test]
    fn saying_no_to_the_passkey_cancels_and_goes_home() {
        let mut s = screen(vec![dev(PAD, "Pad", Kind::Controller, false, false, Some(-50))]);
        pick_pad(&mut s);
        s.take_cmds();
        s.apply(Event::Confirm("1".into()));
        press(&mut s, Action::Down);
        press(&mut s, Action::Ok);
        assert_eq!(s.take_cmds(), vec![Cmd::Confirm(false), Cmd::CancelPair(PAD.into())]);
        assert_eq!(s.view().title, "Bluetooth");
    }

    #[test]
    fn a_stranger_asking_to_pair_is_refused_and_a_pin_request_gets_0000() {
        let mut s = screen(vec![]);
        s.apply(Event::Confirm("999999".into()));
        s.apply(Event::Authorize);
        assert_eq!(s.take_cmds(), vec![Cmd::Confirm(false), Cmd::Confirm(false)]);
        assert_eq!(s.view().title, "Bluetooth", "nothing opened");
        s.apply(Event::PinRequest);
        assert_eq!(s.take_cmds(), vec![Cmd::Pin("0000".into())]);
    }

    #[test]
    fn a_failure_says_why_in_plain_words_and_try_again_is_ready() {
        let mut s = screen(vec![dev(PAD, "Pad", Kind::Controller, false, false, Some(-50))]);
        pick_pad(&mut s);
        s.take_cmds();
        s.apply(Event::PairFail("org.bluez.Error.AuthenticationFailed".into()));
        let v = s.view();
        assert_eq!(v.title, "Pad did not connect");
        assert!(v.body[0].contains("0000"));
        assert_eq!(v.rows[0].title, "Try again");
        assert_eq!(v.focus, 0);
        assert!(s.captures_back());
        press(&mut s, Action::Ok);
        assert_eq!(s.take_cmds(), vec![Cmd::Pair(PAD.into())]);
    }

    #[test]
    fn a_pairing_that_hangs_times_out_with_help_and_cancels() {
        let mut s = screen(vec![dev(PAD, "Pad", Kind::Controller, false, false, Some(-50))]);
        pick_pad(&mut s);
        s.take_cmds();
        s.tick(1000 + 44_000);
        assert!(matches!(s.mode, Mode::Working { .. }));
        s.tick(1000 + 46_000);
        assert_eq!(s.take_cmds(), vec![Cmd::CancelPair(PAD.into())]);
        assert!(s.view().subtitle.contains("could not be reached"));
    }

    #[test]
    fn the_scan_stops_itself_and_offers_to_start_again() {
        let mut s = screen(vec![]);
        press(&mut s, Action::Ok);
        s.take_cmds();
        s.tick(1000 + SCAN_TIMEOUT_MS + 1);
        assert_eq!(s.take_cmds(), vec![Cmd::Scan(false)]);
        assert!(s.view().rows.iter().any(|r| r.title == "Scan again"));
        press(&mut s, Action::Blue);
        assert_eq!(s.take_cmds(), vec![Cmd::Scan(true)]);
    }

    #[test]
    fn reconnecting_and_disconnecting_a_known_device() {
        let mut s = screen(vec![dev(PAD, "Pad", Kind::Controller, true, false, None)]);
        press(&mut s, Action::Down);
        press(&mut s, Action::Ok);
        assert_eq!(s.view().rows[0].title, "Connect");
        press(&mut s, Action::Ok);
        assert_eq!(s.take_cmds(), vec![Cmd::Connect(PAD.into())]);
        assert_eq!(s.view().steps.as_ref().unwrap().0, vec!["Connect"]);
        s.apply(Event::ConnectOk);
        assert_eq!(s.view().title, "Pad is ready");
        press(&mut s, Action::Ok);
        press(&mut s, Action::Down);
        press(&mut s, Action::Ok);
        s.apply(Event::Snapshot(ON(), vec![dev(PAD, "Pad", Kind::Controller, true, true, None)]));
        assert_eq!(s.view().rows[0].title, "Disconnect");
        let fx = s.handle(Action::Ok, 2000);
        assert_eq!(s.take_cmds(), vec![Cmd::Disconnect(PAD.into())]);
        assert!(fx.iter().any(|e| matches!(e, Effect::Toast(t) if t == "Pad disconnected")));
    }

    #[test]
    fn rename_asks_the_host_for_the_keyboard_then_applies_the_name_at_once() {
        let mut s = screen(vec![dev(PAD, "Pad", Kind::Controller, true, false, None)]);
        press(&mut s, Action::Down);
        press(&mut s, Action::Ok);
        let v = s.view();
        let i = v.rows.iter().position(|r| r.title == "Rename").unwrap();
        for _ in 0..i {
            press(&mut s, Action::Down);
        }
        let fx = s.handle(Action::Ok, 10);
        assert!(fx.contains(&Effect::Custom("bt:rename".into())));
        assert_eq!(s.take_rename_request(), Some((PAD.to_string(), "Pad".to_string())));
        assert!(s.rename_to(PAD, "  ").is_err());
        s.rename_to(PAD, "Player one").unwrap();
        assert_eq!(s.take_cmds(), vec![Cmd::Rename(PAD.into(), "Player one".into())]);
        assert_eq!(s.view().title, "Player one");
    }

    #[test]
    fn forgetting_asks_first_and_keeping_is_the_default() {
        let mut s = screen(vec![dev(PAD, "Pad", Kind::Controller, true, false, None)]);
        press(&mut s, Action::Down);
        press(&mut s, Action::Ok);
        press(&mut s, Action::Down);
        press(&mut s, Action::Down);
        press(&mut s, Action::Ok);
        let v = s.view();
        assert_eq!(v.title, "Forget Pad?");
        assert_eq!(v.rows[v.focus].title, "Keep it");
        press(&mut s, Action::Back);
        assert_eq!(s.view().title, "Pad");
        press(&mut s, Action::Down);
        press(&mut s, Action::Down);
        press(&mut s, Action::Ok);
        press(&mut s, Action::Down);
        let fx = s.handle(Action::Ok, 3000);
        assert_eq!(s.take_cmds(), vec![Cmd::Remove(PAD.into())]);
        assert!(fx.iter().any(|e| matches!(e, Effect::Toast(t) if t == "Forgot Pad")));
        assert_eq!(s.view().title, "Bluetooth");
        assert_eq!(s.view().rows.len(), 2, "gone from the list at once");
    }

    #[test]
    fn effects_ask_the_window_to_run_commands_only_when_there_are_some() {
        let mut s = screen(vec![]);
        assert!(s.handle(Action::Down, 5).is_empty());
        let fx = s.handle(Action::Ok, 6);
        assert_eq!(fx, vec![Effect::Custom("bt:cmds".into())]);
    }
}
