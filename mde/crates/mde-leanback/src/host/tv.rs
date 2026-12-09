//! The host model: one [`Navigator`] over the screens of every hosted app, plus the [`Host`] that
//! serves `Effect::Open`. The GTK layer sends actions in and renders what comes back; it never decides
//! where a key goes (R5).

use crate::action::Action;
use crate::app::{AppId, Dispatch, Host, NowPlaying, RailEntry};
use crate::screen::{Effect, Legend, Navigator, Route, Screen};
use crate::settings::{pages, PinGate, Shell};
use std::cell::RefCell;
use std::rc::Rc;

pub struct Tv {
    host: Host,
    nav: Navigator,
    active: AppId,
    restricted: bool,
    /// The set-top box: Back at the root opens the Sleep / Restart / Power off prompt instead of "leaving".
    appliance: bool,
    /// The labels of the root rail, for the view (the rail itself is a screen on the stack).
    home_labels: Vec<String>,
    /// The Settings screen while it is open, so the window can draw it.
    settings: Option<Rc<RefCell<Shell>>>,
    pin: Option<Rc<RefCell<crate::settings::pin_entry::PinEntry>>>,
    wake: crate::wake::WakeDetector,
    home: Option<Rc<RefCell<crate::host::home::HomeScreen>>>,
    keyboard: Option<Rc<RefCell<crate::keyboard::KeyboardScreen>>>,
    /// A hint to show once when a keyboard step opens.
    pending_toast: Option<String>,
    /// The Settings text row the keyboard is editing.
    editing: Option<String>,
    /// The Wi-Fi networks the picker lists, the picker itself, and a join waiting for the window layer to run.
    wifi: Vec<crate::host::wifi::Network>,
    pick: Option<Rc<RefCell<crate::host::pick::PickScreen>>>,
    join: Option<Vec<String>>,
    /// The Bluetooth screen while it is open (the window feeds it events and runs its commands).
    bt: Option<Rc<RefCell<crate::host::btscreen::BtScreen>>>,
    /// The Remap buttons screen while it is open.
    remap: Option<Rc<RefCell<crate::host::remap::RemapScreen>>>,
    /// The state Settings was built from (so the Privacy rows can be rebuilt when the PIN changes), the PIN-set screen, the
    /// clock of the last key/tick, and whether Settings is waiting behind the PIN screen.
    settings_state: Option<crate::settings::pages::State>,
    pinset: Option<Rc<RefCell<crate::settings::pin_set::PinSet>>>,
    now_ms: u64,
    settings_pending: bool,
    pin_path: Option<std::path::PathBuf>,
    /// Setup is not finished: Home shows 'Set up this TV' and System offers 'Finish setup'.
    first_boot: bool,
    safe: Option<Rc<RefCell<crate::host::safemode::SafeMode>>>,
    diag: Option<Rc<RefCell<crate::host::pick::PickScreen>>>,
    /// The lines and journal text of the open Diagnostics page, for 'Save this report to a USB drive'.
    diag_report: String,
    usb_override: Option<Vec<std::path::PathBuf>>,
    keytest: Option<Rc<RefCell<crate::keytest::KeyTester>>>,
    setup_list: Option<Rc<RefCell<crate::host::pick::PickScreen>>>,
    /// A Settings row to put the focus on when Settings next opens (the setup checklist's choices).
    want_focus: Option<String>,
    /// Fixed IP: the wired connection's name, what has been typed so far (address, router, DNS), the checks' network facts, the
    /// menu and keep screens, the commands waiting for the window layer, and when an unconfirmed change reverts.
    net_conn: Option<String>,
    net_facts: Option<crate::host::netfacts::Net>,
    net_draft: Vec<String>,
    net_menu: Option<Rc<RefCell<crate::host::pick::PickScreen>>>,
    net_keep: Option<Rc<RefCell<crate::host::pick::PickScreen>>>,
    net_cmds: Option<(Vec<Vec<String>>, String)>,
    net_revert_at: Option<u64>,
    /// What the connection was before the change, to restore on revert.
    net_prev: Option<crate::host::staticip::Previous>,
    /// VPN: the connections listed, the two list screens, the files offered for import, and arguments waiting for the privileged helper.
    vpns: Vec<crate::host::vpn::Vpn>,
    vpn_override: Option<Vec<crate::host::vpn::Vpn>>,
    vpn_menu: Option<Rc<RefCell<crate::host::pick::PickScreen>>>,
    vpn_files: Vec<std::path::PathBuf>,
    vpn_files_screen: Option<Rc<RefCell<crate::host::pick::PickScreen>>>,
    ports_menu: Option<Rc<RefCell<crate::host::pick::PickScreen>>>,
    /// Labels for the ports list (service id + open/closed), kept so a choice can find the service.
    ports_items: Vec<(String, bool)>,
    /// Accounts > Choose / remove server: registry ids in the same order as the pick list.
    server_pick: Option<Rc<RefCell<crate::host::pick::PickScreen>>>,
    server_pick_ids: Vec<String>,
    /// When true, OK on the server pick list removes instead of setting the default.
    server_pick_remove: bool,
    priv_run: Option<(Vec<String>, String)>,
    safe_flag: Option<std::path::PathBuf>,
    setup_marker: Option<std::path::PathBuf>,
}

/// Rail routes the host itself serves (they belong to `AppId::Home`).
pub const ROUTE_LEAVE: &str = "tv.leave";
pub const ROUTE_SETTINGS: &str = "tv.settings";
/// The first-boot entry on Home: opens the guided checklist.
pub const ROUTE_SETUP: &str = "tv.setup";
const SETUP_LIST_ROUTE: &str = "tv.setup-list";
const NET_MENU_ROUTE: &str = "tv.net-menu";
const NET_KEEP_ROUTE: &str = "tv.net-keep";
const VPN_ROUTE: &str = "tv.vpn";
const VPN_FILES_ROUTE: &str = "tv.vpn-files";
const PORTS_ROUTE: &str = "tv.ports";
const SERVER_PICK_ROUTE: &str = "tv.server-pick";
pub const WIFI_ROUTE: &str = "tv.wifi";
pub const DIAG_ROUTE: &str = "tv.diag";

/// Lets the navigator own a screen while the host keeps a handle to read its state for drawing.
pub struct SharedScreen<T: Screen>(pub Rc<RefCell<T>>);

impl<T: Screen> Screen for SharedScreen<T> {
    fn route(&self) -> Route {
        self.0.borrow().route()
    }
    fn handle(&mut self, action: Action, now_ms: u64) -> Vec<Effect> {
        self.0.borrow_mut().handle(action, now_ms)
    }
    fn legend(&self) -> Legend {
        self.0.borrow().legend()
    }
    fn focused(&self) -> Option<u32> {
        self.0.borrow().focused()
    }
    fn tick(&mut self, now_ms: u64) -> Vec<Effect> {
        self.0.borrow_mut().tick(now_ms)
    }
    fn captures_back(&self) -> bool {
        self.0.borrow().captures_back()
    }
    fn browse_lines(&self) -> Option<(Vec<String>, Option<usize>)> {
        self.0.borrow().browse_lines()
    }
}

/// The deepest the screen stack may grow before it is cut back to Home.
const MAX_DEPTH: usize = 12;

impl Tv {
    /// `root` is the screen shown first (the startup screen, later Home).
    pub fn new(host: Host, root: Box<dyn Screen>) -> Self {
        Self { host, nav: Navigator::new(root), active: AppId::Home, restricted: false, appliance: false, home_labels: Vec::new(), settings: None, pin: None, wake: Default::default(), home: None, keyboard: None, pending_toast: None, editing: None, wifi: Vec::new(), bt: None, remap: None, pick: None, join: None, settings_state: None, pinset: None, now_ms: 0, settings_pending: false, first_boot: false, safe: None, diag: None, diag_report: String::new(), usb_override: None, keytest: None, setup_list: None, want_focus: None, net_conn: None, net_facts: None, net_draft: Vec::new(), net_menu: None, net_keep: None, net_cmds: None, net_revert_at: None, net_prev: None, vpns: Vec::new(), vpn_override: None, vpn_menu: None, vpn_files: Vec::new(), vpn_files_screen: None, ports_menu: None, ports_items: Vec::new(), server_pick: None, server_pick_ids: Vec::new(), server_pick_remove: false, priv_run: None, safe_flag: if cfg!(test) { None } else { crate::host::safeflag::flag_path() }, setup_marker: if cfg!(test) { None } else { crate::host::firstboot::marker_path() }, pin_path: if cfg!(test) { None } else { crate::host::pin_store::default_path() } }
    }

    /// A restricted profile hides rail entries the owner marked as not allowed (R7).
    pub fn set_restricted(&mut self, restricted: bool) {
        self.restricted = restricted;
    }

    pub fn set_home_labels(&mut self, labels: Vec<String>) {
        self.home_labels = labels;
    }

    pub fn home_labels(&self) -> &[String] {
        &self.home_labels
    }

    pub fn set_appliance(&mut self, appliance: bool) {
        self.appliance = appliance;
    }

    pub fn is_appliance(&self) -> bool {
        self.appliance
    }

    /// Open Settings with the box's real facts; one Settings screen at a time.
    fn open_settings(&mut self) {
        if self.nav.top().route() == Route::Settings {
            return;
        }
        let mut state = crate::host::settings_view::state_from(&crate::host::settings_view::read_facts());
        let prefs = crate::host::look::load();
        state.look_index = crate::access::Look::from_prefs(&prefs).index();
        crate::host::rowprefs::fill_state(&mut state, &prefs);
        // These must be known before the pages are built, or the rows are wrong on first sight.
        state.setup_pending = self.first_boot;
        state.pin_set = self.pin_path.as_deref().and_then(crate::host::pin_store::load_from).is_some();
        let reg = crate::host::serversel::load();
        let (labels, def) = crate::host::serversel::state_labels(&reg);
        state.servers = labels;
        state.default_server = def;
        let mut sections = pages::build(&state);
        crate::host::settings_view::mark_unconnected(&mut sections);
        let gate = PinGate::new(self.pin_path.as_deref().and_then(crate::host::pin_store::load_from));
        let shell = Rc::new(RefCell::new(Shell::new(sections, gate)));
        if let Some(id) = self.want_focus.take() {
            shell.borrow_mut().focus_row(&id);
        }
        self.settings_state = Some(state);
        self.settings = Some(shell.clone());
        // With a PIN set, Settings stays closed until it is typed.
        if shell.borrow_mut().gate().is_unlocked(self.now_ms) {
            self.nav.push(Box::new(SharedScreen(shell)));
        } else {
            self.settings_pending = true;
            self.open_pin("enter");
        }
    }

    /// Re-read the caching queue into the Caching page while Settings is open (the page shows live progress). Focus stays put.
    pub fn refresh_caching(&mut self) -> bool {
        if self.nav.top().route() != Route::Settings {
            return false;
        }
        let (Some(shell), Some(state)) = (self.settings.clone(), self.settings_state.as_mut()) else { return false };
        let (summary, jobs, paused) = crate::host::settings_view::cache_state(&crate::host::settings_view::cache_queue_path());
        if state.cache_summary == summary && state.cache_jobs == jobs && state.cache_paused == paused {
            return false;
        }
        state.cache_summary = summary;
        state.cache_jobs = jobs;
        state.cache_paused = paused;
        let rows = pages::caching(state);
        shell.borrow_mut().set_rows(crate::settings::Page::Caching, rows);
        true
    }

    /// Give the Media management page a fresh health check (the app polls the services off the UI thread). Focus stays put.
    pub fn refresh_media(&mut self, configured: bool, host: Vec<(String, String)>, services: Vec<(String, String)>, paused: bool, checked: String) -> bool {
        let (Some(shell), Some(state)) = (self.settings.clone(), self.settings_state.as_mut()) else { return false };
        if state.media_configured == configured && state.media_host == host && state.media_services == services && state.media_paused == paused && state.media_checked == checked {
            return false;
        }
        (state.media_configured, state.media_host, state.media_services, state.media_paused, state.media_checked) = (configured, host, services, paused, checked);
        let rows = pages::media(state);
        shell.borrow_mut().set_rows(crate::settings::Page::Media, rows);
        self.nav.top().route() == Route::Settings
    }

    /// What to draw when Settings is on top.
    pub fn settings_view(&self) -> Option<crate::host::settings_view::View> {
        self.settings_view_from(0, crate::host::settings_view::VISIBLE_ROWS)
    }

    /// Like [`Tv::settings_view`], scrolling from where the last frame started so the list moves by the least it can.
    pub fn settings_view_from(&self, start_hint: usize, visible: usize) -> Option<crate::host::settings_view::View> {
        if self.nav.top().route() != Route::Settings {
            return None;
        }
        self.settings.as_ref().map(|s| crate::host::settings_view::view_from(&s.borrow(), start_hint, visible))
    }

    /// The value of a Settings toggle row (the window layer needs it to turn `changed:<id>` into a command).
    pub fn settings_toggle(&self, row_id: &str) -> Option<bool> {
        let shell = self.settings.as_ref()?.borrow();
        shell.sections().iter().flat_map(|s| s.rows.iter()).find(|r| r.id == row_id).and_then(|r| match r.kind {
            crate::settings::RowKind::Toggle(on) => Some(on),
            _ => None,
        })
    }

    /// What to draw when the PIN screen is on top.
    pub fn pin_view(&self) -> Option<crate::settings::pin_entry::PinView> {
        if self.nav.top().route() != Route::Other(crate::settings::pin_entry::ROUTE.into()) {
            return None;
        }
        self.pin.as_ref().map(|p| p.borrow().view())
    }

    pub fn set_first_boot(&mut self, on: bool) {
        self.first_boot = on;
    }

    pub fn set_setup_marker(&mut self, p: Option<std::path::PathBuf>) {
        self.setup_marker = p;
    }

    pub fn first_boot(&self) -> bool {
        self.first_boot
    }

    /// "Finish setup": remember it and take the entry off Home.
    fn finish_setup(&mut self) -> Vec<Effect> {
        self.first_boot = false;
        let saved = self.setup_marker.as_deref().map(|p| crate::host::firstboot::mark_done_at(p).is_ok()).unwrap_or(true);
        if let Some(h) = &self.home {
            let labels = h.borrow_mut().remove_entry("setup");
            self.home_labels = labels;
        }
        if let (Some(shell), Some(state)) = (self.settings.clone(), self.settings_state.as_mut()) {
            state.setup_pending = false;
            shell.borrow_mut().set_rows(crate::settings::Page::System, pages::system(state));
        }
        vec![Effect::Toast(if saved { "Setup finished".into() } else { "Setup finished, but it could not be remembered".into() })]
    }

    /// For tests: pretend these VPN connections exist.
    pub fn set_vpns(&mut self, v: Vec<crate::host::vpn::Vpn>) {
        self.vpn_override = Some(v);
    }

    /// The privileged-helper arguments waiting to be run (`priv:run`), with the message to show when they succeed.
    pub fn take_priv(&mut self) -> Option<(Vec<String>, String)> {
        self.priv_run.take()
    }

    pub fn vpn_view(&self) -> Option<(Vec<String>, usize)> {
        if self.nav.top().route() != Route::Other(VPN_ROUTE.into()) {
            return None;
        }
        self.vpn_menu.as_ref().map(|m| (m.borrow().items().to_vec(), m.borrow().index()))
    }

    pub fn vpn_files_view(&self) -> Option<(Vec<String>, usize)> {
        if self.nav.top().route() != Route::Other(VPN_FILES_ROUTE.into()) {
            return None;
        }
        self.vpn_files_screen.as_ref().map(|m| (m.borrow().items().to_vec(), m.borrow().index()))
    }

    /// Network > VPN: the VPN connections (choose one to connect or disconnect it) and "Import from a USB drive".
    fn open_vpn(&mut self) -> Vec<Effect> {
        if self.nav.top().route() == Route::Other(VPN_ROUTE.into()) {
            return vec![];
        }
        self.vpns = self.vpn_override.clone().unwrap_or_else(crate::host::vpn::list);
        let mut items: Vec<String> = self.vpns.iter().map(crate::host::vpn::label).collect();
        items.push("Import from a USB drive\u{2026}".into());
        let menu = Rc::new(RefCell::new(crate::host::pick::PickScreen::new(VPN_ROUTE, items)));
        self.vpn_menu = Some(menu.clone());
        self.nav.push(Box::new(SharedScreen(menu)));
        vec![]
    }

    fn vpn_choice(&mut self, i: usize) -> Vec<Effect> {
        if let Some(v) = self.vpns.get(i).cloned() {
            self.nav.pop();
            self.priv_run = Some((crate::host::vpn::set_args(!v.active, &v.name), if v.active { format!("{} disconnected", v.name) } else { format!("{} connected", v.name) }));
            return vec![Effect::Custom("priv:run".into())];
        }
        // The last line: import a config from a USB drive.
        let mounts = self.usb_override.clone().unwrap_or_else(crate::host::usbexport::current_mounts);
        if mounts.is_empty() {
            return vec![Effect::Toast("Plug in a USB drive with a .conf or .ovpn file".into())];
        }
        let files = crate::host::vpn::find_configs(&mounts);
        if files.is_empty() {
            return vec![Effect::Toast("No VPN files (.conf or .ovpn) found on the drive".into())];
        }
        self.nav.pop(); // the VPN list
        let items: Vec<String> = files.iter().map(|f| crate::host::vpn::file_label(f, &mounts)).collect();
        self.vpn_files = files;
        let screen = Rc::new(RefCell::new(crate::host::pick::PickScreen::new(VPN_FILES_ROUTE, items)));
        self.vpn_files_screen = Some(screen.clone());
        self.nav.push(Box::new(SharedScreen(screen)));
        vec![]
    }

    fn vpn_import_choice(&mut self, i: usize) -> Vec<Effect> {
        let Some(path) = self.vpn_files.get(i).cloned() else { return vec![] };
        self.nav.pop();
        self.priv_run = Some((crate::host::vpn::import_args(&path), "VPN imported (not connected). Choose it in the VPN list to connect".into()));
        vec![Effect::Custom("priv:run".into())]
    }

    pub fn ports_view(&self) -> Option<(Vec<String>, usize)> {
        if self.nav.top().route() != Route::Other(PORTS_ROUTE.into()) {
            return None;
        }
        self.ports_menu.as_ref().map(|m| (m.borrow().items().to_vec(), m.borrow().index()))
    }

    /// Privacy > Open network ports: SSH and KDE Connect firewall rules (toggle open/closed via the privileged helper).
    fn open_ports(&mut self) -> Vec<Effect> {
        if self.nav.top().route() == Route::Other(PORTS_ROUTE.into()) {
            return vec![];
        }
        self.ports_items = vec![
            ("ssh".into(), crate::host::ports::is_open("ssh")),
            ("kdeconnect".into(), crate::host::ports::is_open("kdeconnect")),
        ];
        let items: Vec<String> = self.ports_items.iter().map(|(svc, open)| crate::host::ports::label(svc, *open)).collect();
        let menu = Rc::new(RefCell::new(crate::host::pick::PickScreen::new(PORTS_ROUTE, items)));
        self.ports_menu = Some(menu.clone());
        self.nav.push(Box::new(SharedScreen(menu)));
        vec![]
    }

    fn ports_choice(&mut self, i: usize) -> Vec<Effect> {
        let Some((svc, open)) = self.ports_items.get(i).cloned() else { return vec![] };
        self.nav.pop();
        let open_now = !open;
        let args = crate::host::ports::set_args(open_now, &svc);
        let ok = format!("{} port {}", crate::host::ports::nice_name(&svc), if open_now { "opened" } else { "closed" });
        self.priv_run = Some((args, ok));
        vec![Effect::Custom("priv:run".into())]
    }

    pub fn server_pick_view(&self) -> Option<(Vec<String>, usize)> {
        if self.nav.top().route() != Route::Other(SERVER_PICK_ROUTE.into()) {
            return None;
        }
        self.server_pick.as_ref().map(|m| (m.borrow().items().to_vec(), m.borrow().index()))
    }

    /// Refresh the Accounts rows after the registry changes (find / choose default).
    fn reload_accounts_rows(&mut self) {
        let reg = crate::host::serversel::load();
        let (labels, def) = crate::host::serversel::state_labels(&reg);
        if let Some(state) = self.settings_state.as_mut() {
            state.servers = labels;
            state.default_server = def;
            if let Some(shell) = &self.settings {
                shell.borrow_mut().set_rows(crate::settings::Page::Accounts, pages::accounts(state));
                // Apps "Choose default" stays an action; Accounts page carries the list.
                shell.borrow_mut().set_rows(crate::settings::Page::Apps, pages::apps(state));
            }
        }
    }

    fn open_server_pick(&mut self, remove: bool) -> Vec<Effect> {
        if self.nav.top().route() == Route::Other(SERVER_PICK_ROUTE.into()) {
            return vec![];
        }
        let reg = crate::host::serversel::load();
        let list = crate::host::serversel::listed(&reg);
        if list.is_empty() {
            return vec![Effect::Toast("No servers yet. Choose Find servers on this network first".into())];
        }
        self.server_pick_remove = remove;
        self.server_pick_ids = list.iter().map(|l| l.id.clone()).collect();
        let items: Vec<String> = list
            .iter()
            .map(|l| {
                if remove {
                    format!("Remove {}", l.label)
                } else if l.is_default {
                    format!("{} \u{b7} Default", l.label)
                } else {
                    format!("Use {}", l.label)
                }
            })
            .collect();
        let menu = Rc::new(RefCell::new(crate::host::pick::PickScreen::new(SERVER_PICK_ROUTE, items)));
        self.server_pick = Some(menu.clone());
        self.nav.push(Box::new(SharedScreen(menu)));
        vec![]
    }

    fn server_pick_choice(&mut self, i: usize) -> Vec<Effect> {
        let Some(id) = self.server_pick_ids.get(i).cloned() else { return vec![] };
        let remove = self.server_pick_remove;
        self.nav.pop();
        let mut reg = crate::host::serversel::load();
        if remove {
            let name = reg.servers().iter().find(|s| s.id == id).map(|s| s.name.clone()).unwrap_or_else(|| id.clone());
            if !reg.remove(&id) {
                return vec![Effect::Toast("Could not remove that server".into())];
            }
            let _ = crate::host::serversel::save(&reg);
            self.reload_accounts_rows();
            return vec![Effect::Toast(format!("Removed {name}"))];
        }
        match crate::host::serversel::set_default(&mut reg, &id) {
            Ok(msg) => {
                self.reload_accounts_rows();
                vec![Effect::Toast(msg)]
            }
            Err(e) => vec![Effect::Toast(e)],
        }
    }

    fn find_servers(&mut self) -> Vec<Effect> {
        let (_reg, msg) = crate::host::serversel::find_and_import();
        self.reload_accounts_rows();
        vec![Effect::Toast(msg)]
    }

    /// For tests: pretend the network facts are these instead of asking the machine.
    pub fn set_net_facts(&mut self, n: crate::host::netfacts::Net) {
        self.net_facts = Some(n);
    }

    /// The commands the window layer should run now (`net:run`), with the message to show when they succeed.
    pub fn take_net_cmds(&mut self) -> Option<(Vec<Vec<String>>, String)> {
        self.net_cmds.take()
    }

    /// For tests: the settings the connection had before a change.
    pub fn set_net_prev(&mut self, p: Option<crate::host::staticip::Previous>) {
        self.net_prev = p;
    }

    pub fn net_menu_view(&self) -> Option<(Vec<String>, usize)> {
        if self.nav.top().route() != Route::Other(NET_MENU_ROUTE.into()) {
            return None;
        }
        self.net_menu.as_ref().map(|m| (m.borrow().items().to_vec(), m.borrow().index()))
    }

    /// The keep-or-revert screen: its lines, the focus and the seconds left before the TV goes back to automatic.
    pub fn net_keep_view(&self) -> Option<(Vec<String>, usize, u64)> {
        if self.nav.top().route() != Route::Other(NET_KEEP_ROUTE.into()) {
            return None;
        }
        let left = self.net_revert_at.map(|t| t.saturating_sub(self.now_ms).div_ceil(1000)).unwrap_or(0);
        self.net_keep.as_ref().map(|m| (m.borrow().items().to_vec(), m.borrow().index(), left))
    }

    fn net(&self) -> crate::host::netfacts::Net {
        self.net_facts.clone().unwrap_or_else(crate::host::netfacts::read)
    }

    /// Network > IP address and DNS: automatic or a fixed address. Needs a cable (the connection to change).
    fn open_net_menu(&mut self) -> Vec<Effect> {
        if self.nav.top().route() == Route::Other(NET_MENU_ROUTE.into()) {
            return vec![];
        }
        let n = self.net();
        let Some(conn) = n.ethernet.clone() else {
            return vec![Effect::Toast("A fixed address is for the network cable: plug it in first".into())];
        };
        if self.net_prev.is_none() || !cfg!(test) {
            self.net_prev = crate::host::staticip::read_previous(&conn);
        }
        self.net_conn = Some(conn);
        self.net_facts = Some(n);
        let menu = Rc::new(RefCell::new(crate::host::pick::PickScreen::new(NET_MENU_ROUTE, vec!["Use automatic settings (DHCP)".to_string(), "Set a fixed address\u{2026}".to_string()])));
        self.net_menu = Some(menu.clone());
        self.nav.push(Box::new(SharedScreen(menu)));
        vec![]
    }

    fn net_menu_choice(&mut self, i: usize) -> Vec<Effect> {
        self.nav.pop(); // the menu
        let Some(conn) = self.net_conn.clone() else { return vec![] };
        if i == 0 {
            return match crate::host::staticip::automatic_commands(&conn) {
                Ok(c) => {
                    self.net_cmds = Some((c, "Using automatic network settings".into()));
                    vec![Effect::Custom("net:run".into())]
                }
                Err(why) => vec![Effect::Toast(why.into())],
            };
        }
        self.net_draft.clear();
        self.open_static_step(0);
        vec![]
    }

    /// The keyboard for one step of the fixed address: 0 address, 1 router, 2 DNS, each starting from what the TV has now.
    fn open_static_step(&mut self, step: usize) {
        let n = self.net();
        let (label, prefill) = match step {
            // The connection's own address (with its real size) when it has a fixed one; else the current address guessed as /24.
            0 => ("IP address (with its size, like 192.168.1.50/24)", self.net_prev.as_ref().and_then(|p| p.addresses.split(',').next().filter(|a| !a.is_empty())).map(str::to_string).or_else(|| n.ip.as_ref().map(|i| format!("{i}/24"))).unwrap_or_default()),
            1 => ("Router", n.gateway.clone().unwrap_or_default()),
            _ => ("DNS servers", n.dns.clone().unwrap_or_default()),
        };
        let mut k = crate::keyboard::KeyboardScreen::new(Box::new(|_| Vec::new()));
        k.set_text(&prefill);
        k.set_submit_label(if step == 2 { "Apply" } else { "Next" });
        let k = Rc::new(RefCell::new(k));
        self.keyboard = Some(k.clone());
        self.editing = Some(format!("static:{step}"));
        self.nav.push(Box::new(SharedScreen(k)));
        self.pending_toast = Some(format!("Type the {label}"));
    }

    /// One step of the fixed address was submitted: check it, then go on to the next, or apply after the last.
    fn static_step_done(&mut self, step: usize, text: &str) -> Vec<Effect> {
        use crate::host::staticip as ip;
        let checked = match step {
            0 => ip::parse_address(text).map(|_| ()),
            1 => ip::parse_address(self.net_draft.first().map(String::as_str).unwrap_or("")).and_then(|a| ip::parse_gateway(text, a).map(|_| ())),
            _ => ip::parse_dns(text).map(|_| ()),
        };
        if let Err(why) = checked {
            return vec![Effect::Toast(why.into())]; // the keyboard stays open
        }
        self.editing = None;
        self.nav.pop(); // the keyboard
        self.net_draft.truncate(step);
        self.net_draft.push(text.trim().to_string());
        if step < 2 {
            self.open_static_step(step + 1);
            return vec![];
        }
        let fixed = ip::validate(&self.net_draft[0], &self.net_draft[1], &self.net_draft[2]);
        let (Some(conn), Ok(f)) = (self.net_conn.clone(), fixed) else { return vec![Effect::Toast("Those settings do not fit together".into())] };
        match ip::apply_commands(&conn, &f) {
            Ok(c) => {
                self.net_cmds = Some((c, "New network settings applied".into()));
                // The safety net: nothing sticks unless the viewer says so within the countdown.
                let keep = Rc::new(RefCell::new(crate::host::pick::PickScreen::new(NET_KEEP_ROUTE, vec!["Keep these settings".to_string(), "Go back to the previous settings now".to_string()])));
                self.net_keep = Some(keep.clone());
                self.nav.push(Box::new(SharedScreen(keep)));
                self.net_revert_at = Some(self.now_ms + crate::host::staticip::KEEP_SECS * 1000);
                vec![Effect::Custom("net:run".into())]
            }
            Err(why) => vec![Effect::Toast(why.into())],
        }
    }

    /// Put the wired connection back on automatic settings (the countdown ran out, or the viewer chose it, or backed out).
    fn net_revert(&mut self, why: &str) -> Vec<Effect> {
        self.net_revert_at = None;
        let Some(conn) = self.net_conn.clone() else { return vec![] };
        // Put back exactly what was there before; if that could not be read, automatic is the safe default.
        let cmds = match &self.net_prev {
            Some(p) => crate::host::staticip::restore_commands(&conn, p),
            None => crate::host::staticip::automatic_commands(&conn),
        };
        match cmds {
            Ok(c) => {
                self.net_cmds = Some((c, why.to_string()));
                vec![Effect::Custom("net:run".into())]
            }
            Err(e) => vec![Effect::Toast(e.into())],
        }
    }

    /// First boot: the guided checklist. Each item jumps to the right Settings row; the last one finishes setup.
    fn open_setup(&mut self) {
        if self.setup_view().is_some() {
            return;
        }
        let facts = crate::host::settings_view::read_facts();
        let net = match (&facts.net.ssid, &facts.net.ethernet) {
            (Some(s), _) => format!("Connected to {s}"),
            (None, Some(_)) => "Wired connection".to_string(),
            _ => "Not connected".to_string(),
        };
        let pin = if self.pin_path.as_deref().and_then(crate::host::pin_store::load_from).is_some() { "Set" } else { "Not set" };
        let name = if facts.hostname.is_empty() { "mde-leanback".to_string() } else { facts.hostname.clone() };
        // Wired-only boxes never see Wi-Fi: say "network" so Ethernet looks finished, not missing.
        let items = vec![format!("1. Connect to a network   ({net})"), format!("2. Name this TV   ({name})"), "3. Set the time zone".to_string(), format!("4. Set an admin PIN   ({pin})"), "5. Finish setup".to_string()];
        let screen = Rc::new(RefCell::new(crate::host::pick::PickScreen::new(SETUP_LIST_ROUTE, items)));
        self.setup_list = Some(screen.clone());
        self.nav.push(Box::new(SharedScreen(screen)));
    }

    /// The checklist lines and the focused one, when it is on top.
    pub fn setup_view(&self) -> Option<(Vec<String>, usize)> {
        if self.nav.top().route() != Route::Other(SETUP_LIST_ROUTE.into()) {
            return None;
        }
        self.setup_list.as_ref().map(|d| (d.borrow().items().to_vec(), d.borrow().index()))
    }

    fn setup_choice(&mut self, i: usize) -> Vec<Effect> {
        self.nav.pop(); // the checklist
        if i == 4 {
            return self.finish_setup();
        }
        // Only steps that lead to a working row belong here (adding servers and pairing a phone are not connected yet).
        self.want_focus = Some(["network.join", "system.hostname", "system.timezone", "privacy.change_pin"][i.min(3)].to_string());
        self.open_settings();
        vec![]
    }

    /// The id of the focused Settings row (for tests and the state file).
    pub fn focused_settings_row(&self) -> Option<String> {
        self.settings.as_ref()?.borrow().focused_row().map(|r| r.id.clone())
    }

    /// A remote key the TV has nothing assigned to, for the remote tester (ignored anywhere else).
    pub fn note_unassigned(&mut self, code: u16) {
        if self.keytest_view().is_some() {
            if let Some(k) = &self.keytest {
                k.borrow_mut().note_unassigned(code);
            }
        }
    }

    /// A keyboard-style key with nothing assigned, for the remote tester (ignored anywhere else).
    pub fn note_unassigned_key(&mut self, name: &str, keycode: u32) {
        if self.keytest_view().is_some() {
            if let Some(k) = &self.keytest {
                k.borrow_mut().note_unassigned_key(name, keycode);
            }
        }
    }

    /// The raw key code of the press about to arrive, for the remote tester (ignored anywhere else).
    pub fn note_raw(&mut self, raw: String) {
        if self.keytest_view().is_some() {
            if let Some(k) = &self.keytest {
                k.borrow_mut().note_raw(raw);
            }
        }
    }

    /// Open the remote tester (Settings > Remotes > Test your remote).
    pub fn open_keytest(&mut self) {
        if self.keytest_view().is_some() {
            return;
        }
        let screen = Rc::new(RefCell::new(crate::keytest::KeyTester::new()));
        self.keytest = Some(screen.clone());
        self.nav.push(Box::new(SharedScreen(screen)));
    }

    /// The tester's lines (newest first), when it is on top.
    pub fn keytest_view(&self) -> Option<Vec<String>> {
        if self.nav.top().route() != Route::Other(crate::keytest::ROUTE.into()) {
            return None;
        }
        self.keytest.as_ref().map(|k| k.borrow().lines())
    }

    /// Open the read-only diagnostics list (from Settings or safe mode). `lines` are `label  value` rows.
    pub fn open_diagnostics(&mut self, lines: Vec<String>) {
        if self.nav.top().route() == Route::Other(DIAG_ROUTE.into()) {
            return;
        }
        // The report is what is on the page, written out; the last line saves it.
        self.diag_report = lines.join("\n") + "\n";
        let mut shown = lines;
        shown.push(" \u{2193}  Save this report to a USB drive".into());
        let screen = Rc::new(RefCell::new(crate::host::pick::PickScreen::new(DIAG_ROUTE, shown)));
        self.diag = Some(screen.clone());
        self.nav.push(Box::new(SharedScreen(screen)));
    }

    /// The diagnostics lines and the focused one, when that screen is on top.
    pub fn diag_view(&self) -> Option<(Vec<String>, usize)> {
        if self.nav.top().route() != Route::Other(DIAG_ROUTE.into()) {
            return None;
        }
        self.diag.as_ref().map(|d| (d.borrow().items().to_vec(), d.borrow().index()))
    }

    /// For tests: pretend these are the removable-media mounts.
    pub fn set_usb_mounts(&mut self, m: Vec<std::path::PathBuf>) {
        self.usb_override = Some(m);
    }

    /// Write the open Diagnostics report (plus the recent journal) to the first USB drive.
    fn save_report(&mut self) -> Vec<Effect> {
        let mounts = self.usb_override.clone().unwrap_or_else(crate::host::usbexport::current_mounts);
        let Some(dir) = mounts.first().cloned() else {
            return vec![Effect::Toast("Plug in a USB drive first".into())];
        };
        let journal = if self.usb_override.is_some() { String::new() } else { crate::host::diag::journal_text(300) };
        let text = format!("MDE Leanback support report\n\n{}\n--- journal (recent warnings and errors) ---\n{journal}", self.diag_report);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
        match crate::host::usbexport::write_report(&dir, &mounts, &text, now) {
            Ok(p) => vec![Effect::Toast(format!("Saved {} to {}", p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()))],
            Err(why) => vec![Effect::Toast(why)],
        }
    }

    /// Gather the facts and open the list.
    fn show_diagnostics(&mut self) {
        let facts = crate::host::settings_view::read_facts();
        let lines = crate::host::diag::lines(&facts.hostname, &facts.version, facts.net.ip.as_deref(), &crate::host::soundfacts::read(), &crate::host::hwdecode::probe(), facts.net.traffic);
        self.open_diagnostics(lines);
    }

    /// Show the safe-mode screen over Home (the session found the host crash-looping). Back and Home cannot leave it.
    pub fn open_safe_mode(&mut self) {
        if self.safe_active() {
            return;
        }
        let has_pin = self.pin_path.as_deref().and_then(crate::host::pin_store::load_from).is_some();
        let screen = Rc::new(RefCell::new(crate::host::safemode::SafeMode::new(false, has_pin)));
        self.safe = Some(screen.clone());
        self.nav.push(Box::new(SharedScreen(screen)));
    }

    pub fn set_safe_flag(&mut self, p: Option<std::path::PathBuf>) {
        self.safe_flag = p;
    }

    pub fn safe_active(&self) -> bool {
        self.nav.top().route() == Route::Other(crate::host::safemode::ROUTE_KEY.into())
    }

    /// What to draw in safe mode: the option labels, the focused one, and a line when a confirmation or the PIN is pending.
    pub fn safe_view(&self) -> Option<(Vec<&'static str>, usize, Option<&'static str>)> {
        if !self.safe_active() {
            return None;
        }
        let s = self.safe.as_ref()?.borrow();
        let note = if s.waiting_for_pin() {
            Some("Enter the admin PIN to continue")
        } else if s.is_confirming() {
            Some("Are you sure? Press OK to confirm, Back to cancel")
        } else {
            None
        };
        Some((s.options().iter().map(|o| o.label()).collect(), s.focused().unwrap_or(0) as usize, note))
    }

    fn safe_effect(&mut self, what: &str) -> Vec<Effect> {
        match what {
            "continue" | "reset" => {
                let mut msg = "Starting normally".to_string();
                if what == "reset" {
                    let n = crate::keymap_file::config_dir().filter(|_| !cfg!(test)).map(|c| crate::host::safeflag::reset_settings_in(&c)).unwrap_or(0);
                    msg = format!("Settings reset ({n} file{} removed)", if n == 1 { "" } else { "s" });
                }
                let cleared = self.safe_flag.as_deref().map(|p| crate::host::safeflag::clear_at(p).is_ok()).unwrap_or(true);
                self.nav.pop();
                vec![Effect::Toast(if cleared { msg } else { "Could not clear safe mode".into() })]
            }
            "diagnostics" => {
                self.show_diagnostics();
                vec![]
            }
            "ask-pin" => {
                self.open_pin("safemode");
                vec![]
            }
            _ => vec![],
        }
    }

    /// Where the admin PIN is kept (tests point it at a temp file; `None` keeps it in memory only).
    pub fn set_pin_path(&mut self, p: Option<std::path::PathBuf>) {
        self.pin_path = p;
    }

    pub fn set_home_screen(&mut self, home: Rc<RefCell<crate::host::home::HomeScreen>>) {
        self.home = Some(home);
    }

    /// Give Home the newest videos to show beside the Video entry.
    pub fn set_shelf(&mut self, items: Vec<crate::host::preview::Item>) {
        if let Some(h) = &self.home {
            h.borrow_mut().set_shelf(items);
        }
    }

    /// The Video shelf and where the focus is in it, when Home is on top and Video is the focused entry.
    pub fn shelf_view(&self) -> Option<(Vec<String>, Option<usize>)> {
        if self.nav.top().route() != Route::Home || self.depth() != 1 {
            return None;
        }
        self.home.as_ref().and_then(|h| h.borrow().shelf_view())
    }

    /// The picker's lines and the focused one, when it is on top.
    pub fn pick_view(&self) -> Option<(Vec<String>, usize)> {
        if self.nav.top().route() != Route::Other(WIFI_ROUTE.into()) {
            return None;
        }
        self.pick.as_ref().map(|p| (p.borrow().items().to_vec(), p.borrow().index()))
    }

    /// Show the networks in range. `networks` comes from a scan (the window layer runs it, tests pass a list).
    pub fn open_wifi(&mut self, networks: Vec<crate::host::wifi::Network>) {
        if self.nav.top().route() == Route::Other(WIFI_ROUTE.into()) {
            return;
        }
        if networks.is_empty() {
            return;
        }
        let lines = networks.iter().map(crate::host::wifi::label).collect();
        self.wifi = networks;
        let screen = Rc::new(RefCell::new(crate::host::pick::PickScreen::new(WIFI_ROUTE, lines)));
        self.pick = Some(screen.clone());
        self.nav.push(Box::new(SharedScreen(screen)));
    }

    /// The `nmcli` arguments of a join the viewer has finished choosing, once (the window runs them).
    pub fn take_join(&mut self) -> Option<Vec<String>> {
        self.join.take()
    }

    fn pick_network(&mut self, i: usize) -> Vec<Effect> {
        let Some(n) = self.wifi.get(i).cloned() else { return vec![] };
        if n.in_use {
            return vec![Effect::Toast(format!("Already connected to {}", n.ssid))];
        }
        if !n.secure {
            return match crate::host::wifi::join_args(&n.ssid, false, "") {
                Ok(args) => {
                    self.nav.pop();
                    self.join = Some(args);
                    vec![Effect::Custom("wifi:join".into())]
                }
                Err(why) => vec![Effect::Toast(why.into())],
            };
        }
        // A secured network: ask for the password on the keyboard (the picker stays underneath for Back).
        let mut k = crate::keyboard::KeyboardScreen::new(Box::new(|_| Vec::new()));
        k.set_submit_label("Join");
        let k = Rc::new(RefCell::new(k));
        self.keyboard = Some(k.clone());
        self.editing = Some(format!("wifi:{}", n.ssid));
        self.nav.push(Box::new(SharedScreen(k)));
        vec![Effect::Toast(format!("Password for {}", n.ssid))]
    }

    /// What to draw while the PIN-set screen is on top.
    pub fn pinset_view(&self) -> Option<crate::settings::pin_set::SetView> {
        if self.nav.top().route() != Route::Other(crate::settings::pin_set::ROUTE.into()) {
            return None;
        }
        self.pinset.as_ref().map(|p| p.borrow().view())
    }

    /// Open the Bluetooth screen (Settings > Remotes / Sound, or a hotkey). The window starts the session on `bt:open`.
    pub fn open_bluetooth(&mut self) {
        if self.bluetooth_on_top() {
            return;
        }
        let screen = Rc::new(RefCell::new(crate::host::btscreen::BtScreen::new()));
        self.bt = Some(screen.clone());
        self.nav.push(Box::new(SharedScreen(screen)));
    }

    /// Open Remap buttons (Settings > Remotes).
    pub fn open_remap(&mut self) {
        if self.remap_view().is_some() {
            return;
        }
        let screen = Rc::new(RefCell::new(crate::host::remap::RemapScreen::new()));
        self.remap = Some(screen.clone());
        self.nav.push(Box::new(SharedScreen(screen)));
    }

    /// What to draw while Remap buttons is on top: (heading, sentence, lines, focused line).
    pub fn remap_view(&self) -> Option<(String, String, Vec<String>, usize)> {
        if self.nav.top().route() != Route::Other(crate::host::remap::ROUTE.into()) {
            return None;
        }
        self.remap.as_ref().map(|r| r.borrow().view())
    }

    /// True while Remap buttons waits for a button: the window then gives it the next raw key code instead of acting on it.
    pub fn remap_waiting(&self) -> bool {
        self.remap_view().is_some() && self.remap.as_ref().is_some_and(|r| r.borrow().waiting())
    }

    /// The raw code of the button the viewer pressed: written to the shared keymap file (not in tests).
    pub fn remap_capture(&mut self, code: u16) -> Vec<Effect> {
        let Some((code, action)) = self.remap.as_ref().and_then(|r| r.borrow_mut().capture(code)) else { return vec![] };
        if cfg!(test) {
            return vec![];
        }
        match crate::keymap_file::config_dir().ok_or_else(|| "no config folder".to_string()).and_then(|c| crate::host::remap::save(&c, code, action)) {
            Ok(()) => vec![],
            Err(e) => vec![Effect::Toast(format!("Could not save: {e}"))],
        }
    }

    /// Ask for a new name for the device the Bluetooth screen is showing.
    fn open_bt_rename(&mut self) -> Vec<Effect> {
        let Some((mac, current)) = self.bt.as_ref().and_then(|b| b.borrow_mut().take_rename_request()) else { return vec![] };
        if self.keyboard().is_some() {
            return vec![];
        }
        let mut k = crate::keyboard::KeyboardScreen::new(Box::new(|_| Vec::new()));
        k.set_text(&current);
        k.set_submit_label("Save");
        let k = Rc::new(RefCell::new(k));
        self.keyboard = Some(k.clone());
        self.editing = Some(format!("bt-rename:{mac}"));
        self.nav.push(Box::new(SharedScreen(k)));
        vec![Effect::Toast("Type a new name".into())]
    }

    /// True while the Bluetooth screen is the one showing (the session lives exactly that long).
    pub fn bluetooth_on_top(&self) -> bool {
        self.bt.is_some() && self.nav.top().route() == Route::Other(crate::host::btscreen::ROUTE.into())
    }

    /// What to draw while the Bluetooth screen is on top.
    pub fn bluetooth_view(&self) -> Option<crate::host::btscreen::View> {
        if !self.bluetooth_on_top() {
            return None;
        }
        self.bt.as_ref().map(|b| b.borrow().view())
    }

    /// Feed the screen what bluetoothctl said.
    pub fn bluetooth_event(&mut self, ev: crate::host::bluetooth::Event) {
        if let Some(b) = &self.bt {
            b.borrow_mut().apply(ev);
        }
    }

    /// The commands the Bluetooth screen is waiting to have run, once.
    pub fn take_bluetooth_cmds(&mut self) -> Vec<crate::host::bluetooth::Cmd> {
        self.bt.as_ref().map(|b| b.borrow_mut().take_cmds()).unwrap_or_default()
    }

    fn open_pin_set(&mut self) {
        if self.pinset_view().is_some() {
            return;
        }
        let screen = Rc::new(RefCell::new(crate::settings::pin_set::PinSet::new()));
        self.pinset = Some(screen.clone());
        self.nav.push(Box::new(SharedScreen(screen)));
    }

    /// Rebuild the Privacy rows after the PIN was set or removed (the rows differ: Change vs Set, Remove vs "Not set").
    fn refresh_privacy_rows(&mut self, pin_set: bool) {
        let (Some(shell), Some(state)) = (self.settings.clone(), self.settings_state.as_mut()) else { return };
        state.pin_set = pin_set;
        shell.borrow_mut().set_rows(crate::settings::Page::Privacy, pages::privacy(state));
    }

    /// The viewer typed a new PIN twice: store a salted hash (never the digits) and say so.
    fn store_pin(&mut self, pin: &str) -> Vec<Effect> {
        let Some(shell) = self.settings.clone() else { return vec![] };
        let salt = crate::host::pin_store::new_salt();
        let mut sh = shell.borrow_mut();
        if !sh.gate().set_pin(pin, &salt) {
            return vec![Effect::Toast("That PIN is not valid".into())];
        }
        // The viewer just proved they know it: keep this Settings visit open.
        let _ = sh.gate().verify(pin, self.now_ms);
        let stored = sh.gate().stored().cloned();
        drop(sh);
        let saved = match (&self.pin_path, stored) {
            (Some(p), Some(s)) => crate::host::pin_store::save_to(p, &s).is_ok(),
            _ => false,
        };
        self.refresh_privacy_rows(true);
        vec![Effect::Toast(if saved { "Admin PIN set".into() } else { "PIN set for now, but it could not be saved".into() })]
    }

    fn drop_pin(&mut self) -> Vec<Effect> {
        let Some(shell) = self.settings.clone() else { return vec![] };
        shell.borrow_mut().gate().clear();
        let removed = self.pin_path.as_deref().map(|p| crate::host::pin_store::remove_at(p).is_ok()).unwrap_or(true);
        self.refresh_privacy_rows(false);
        vec![Effect::Toast(if removed { "Admin PIN removed".into() } else { "PIN cleared, but its file could not be removed".into() })]
    }

    /// The value of a Settings slider row.
    pub fn settings_slider(&self, row_id: &str) -> Option<i32> {
        let shell = self.settings.as_ref()?.borrow();
        shell.sections().iter().flat_map(|s| s.rows.iter()).find(|r| r.id == row_id).and_then(|r| match r.kind {
            crate::settings::RowKind::Slider { value, .. } => Some(value),
            _ => None,
        })
    }

    /// For tests in other modules: run effects through the host as the window layer would hand them back.
    #[cfg(test)]
    pub fn resolve_for_test(&mut self, effects: Vec<Effect>) -> Vec<Effect> {
        self.resolve(effects)
    }

    /// For tests in other modules: open the keyboard / PIN screens as the effects would.
    #[cfg(test)]
    pub fn test_open_keyboard(&mut self, row: &str) {
        self.open_keyboard(row);
    }

    #[cfg(test)]
    pub fn test_open_pin(&mut self, purpose: &str) {
        self.open_pin(purpose);
    }

    /// The keyboard, when it is on top (the window draws it).
    pub fn keyboard(&self) -> Option<Rc<RefCell<crate::keyboard::KeyboardScreen>>> {
        if self.nav.top().route() == Route::Keyboard { self.keyboard.clone() } else { None }
    }

    fn settings_text(&self, row_id: &str) -> Option<String> {
        let shell = self.settings.as_ref()?.borrow();
        shell.sections().iter().flat_map(|s| s.rows.iter()).find(|r| r.id == row_id).and_then(|r| match &r.kind {
            crate::settings::RowKind::Text { value, .. } => Some(value.clone()),
            _ => None,
        })
    }

    /// Open the on-screen keyboard on a Settings text row, starting from its current value.
    fn open_keyboard(&mut self, row_id: &str) {
        if self.keyboard().is_some() {
            return;
        }
        let Some(current) = self.settings_text(row_id) else { return };
        let mut k = crate::keyboard::KeyboardScreen::new(Box::new(|_| Vec::new()));
        k.set_text(&current);
        k.set_submit_label("Done");
        let k = Rc::new(RefCell::new(k));
        self.keyboard = Some(k.clone());
        self.editing = Some(row_id.to_string());
        self.nav.push(Box::new(SharedScreen(k)));
    }

    /// Type a YouTube channel link / @handle / UC… id (W1224).
    fn open_yt_add_channel(&mut self) -> Vec<Effect> {
        if self.keyboard().is_some() {
            return vec![];
        }
        let mut k = crate::keyboard::KeyboardScreen::new(Box::new(|_| Vec::new()));
        k.set_submit_label("Add");
        let k = Rc::new(RefCell::new(k));
        self.keyboard = Some(k.clone());
        self.editing = Some("yt-add-channel".into());
        self.nav.push(Box::new(SharedScreen(k)));
        vec![Effect::Toast("Type a channel link, @name, or UC… id".into())]
    }

    /// Look for a Takeout export on a USB stick and hand it to neighbourhood-video (W1224).
    fn import_yt_takeout(&mut self) -> Vec<Effect> {
        let mounts = self.usb_override.clone().unwrap_or_else(crate::host::usbexport::current_mounts);
        if mounts.is_empty() {
            return vec![Effect::Toast("Plug in a USB drive with your Takeout export first".into())];
        }
        let Some(file) = crate::host::yttakeout::find_on_mounts(&mounts) else {
            return vec![Effect::Toast("No subscriptions.csv or Takeout archive found on the USB drive".into())];
        };
        vec![Effect::Custom(format!("yt:import-takeout:{}", file.display()))]
    }

    /// The keyboard submitted: close it, store the text in the row and tell the window layer what was typed.
    fn finish_edit(&mut self, text: &str) -> Vec<Effect> {
        let Some(row) = self.editing.clone() else { return vec![] };
        if let Some(step) = row.strip_prefix("static:").and_then(|s| s.parse::<usize>().ok()) {
            return self.static_step_done(step, text);
        }
        if let Some(mac) = row.strip_prefix("bt-rename:") {
            let result = self.bt.as_ref().map(|b| b.borrow_mut().rename_to(mac, text)).unwrap_or(Err("Bluetooth is not open"));
            return match result {
                Ok(()) => {
                    self.editing = None;
                    self.nav.pop();
                    vec![Effect::Custom("bt:cmds".into())]
                }
                Err(why) => vec![Effect::Toast(why.into())],
            };
        }
        if row == "yt-add-channel" {
            let t = text.trim();
            if t.is_empty() {
                return vec![Effect::Toast("Type a channel link or @name".into())];
            }
            self.editing = None;
            self.nav.pop();
            return vec![Effect::Custom(format!("yt:add-channel:{t}"))];
        }
        if let Some(ssid) = row.strip_prefix("wifi:") {
            return match crate::host::wifi::join_args(ssid, true, text) {
                Ok(args) => {
                    self.editing = None;
                    self.nav.pop(); // the keyboard
                    self.nav.pop(); // the picker
                    self.join = Some(args);
                    vec![Effect::Custom("wifi:join".into())]
                }
                Err(why) => vec![Effect::Toast(why.into())],
            };
        }
        if let Some(why) = crate::host::settings_view::refuse_text(&row, text) {
            return vec![Effect::Toast(why.into())];
        }
        self.editing = None;
        self.nav.pop();
        if let Some(s) = &self.settings {
            s.borrow_mut().set_text(&row, text);
        }
        vec![Effect::Custom(format!("settings:text:{row}:{text}"))]
    }

    /// The selected option of a Settings choice row.
    pub fn settings_choice(&self, row_id: &str) -> Option<usize> {
        let shell = self.settings.as_ref()?.borrow();
        shell.sections().iter().flat_map(|s| s.rows.iter()).find(|r| r.id == row_id).and_then(|r| match &r.kind {
            crate::settings::RowKind::Choice { selected, .. } => Some(*selected),
            _ => None,
        })
    }

    /// Push the PIN screen, checking against the Settings shell's own gate so its lockout and unlock window apply.
    fn open_pin(&mut self, purpose: &str) {
        if self.nav.routes().last() == Some(&Route::Other(crate::settings::pin_entry::ROUTE.into())) {
            return;
        }
        // Settings' own gate when there is one (its lockout and unlock window apply); in safe mode there is no Settings, so
        // a gate loaded from the stored PIN.
        let verify: crate::settings::pin_entry::Verifier = match self.settings.clone() {
            Some(shell) if purpose != "safemode" => Box::new(move |attempt: &str, now: u64| shell.borrow_mut().verify_pin(attempt, now)),
            _ => {
                let gate = Rc::new(RefCell::new(PinGate::new(self.pin_path.as_deref().and_then(crate::host::pin_store::load_from))));
                Box::new(move |attempt: &str, now: u64| gate.borrow_mut().verify(attempt, now))
            }
        };
        let screen = Rc::new(RefCell::new(crate::settings::pin_entry::PinEntry::new(verify, purpose)));
        self.pin = Some(screen.clone());
        self.nav.push(Box::new(SharedScreen(screen)));
    }

    /// Ask what to do with the TV (Sleep / Restart / Power off, each confirmed with a second OK). Settings' own power rows
    /// come here instead of acting on one press.
    pub fn ask_power(&mut self) {
        self.open_leave_prompt();
    }

    /// Open the PIN entry screen (Settings rows that need the admin PIN, e.g. privacy.ssh).
    pub fn ask_pin(&mut self) {
        self.open_pin("enter");
    }

    fn open_leave_prompt(&mut self) {
        if self.nav.routes().last() != Some(&Route::Other(crate::leave::ROUTE_KEY.into())) {
            self.nav.push(Box::new(crate::leave::LeavePrompt::new()));
        }
    }

    /// True when the screen on top does not use the Menu key itself, so the key may open Settings.
    fn menu_opens_settings(&self) -> bool {
        match self.nav.top().route() {
            Route::Settings | Route::Keyboard | Route::Playback | Route::LiveGuide | Route::YouTubeGuide | Route::Shows => false,
            Route::Other(k) => !(k == crate::leave::ROUTE_KEY || k == crate::settings::pin_entry::ROUTE || k == crate::host::safemode::ROUTE_KEY || k.starts_with("settings:") || k.starts_with("tv.")),
            _ => true,
        }
    }

    pub fn active(&self) -> AppId {
        self.active
    }

    pub fn depth(&self) -> usize {
        self.nav.depth()
    }

    pub fn routes(&self) -> Vec<Route> {
        self.nav.routes()
    }

    pub fn top(&self) -> &dyn Screen {
        self.nav.top()
    }

    pub fn rail(&self) -> Vec<RailEntry> {
        self.host.rail(self.restricted)
    }

    pub fn now_playing(&self) -> Option<(AppId, NowPlaying)> {
        self.host.now_playing()
    }

    pub fn host_mut(&mut self) -> &mut Host {
        &mut self.host
    }

    /// Whether an app is hosted in-process (not spawn).
    pub fn host_hosts(&self, id: AppId) -> bool {
        self.host.hosts(id)
    }

    /// Open a hosted app route (used for tune:/deep links from the window layer).
    /// A Home card names the Settings row that deals with it (e.g. "storage.fill"): the next time Settings opens the focus is there.
    pub fn focus_settings_row(&mut self, row: &str) {
        self.want_focus = Some(row.to_string());
    }

    pub fn open_app_route(&mut self, app: AppId, route: Route) -> Vec<Effect> {
        self.resolve(vec![Effect::Open(app, route)])
    }

    /// Send a key in. Returns the effects the window layer still has to carry out (audio, OSD, leave...);
    /// opening another app or a route is handled here.
    pub fn handle(&mut self, action: Action, now_ms: u64) -> Vec<Effect> {
        self.now_ms = now_ms;
        // On the box there is no desktop to toggle to: the remote's Home / green Start button (which the desktop apps read
        // as "toggle Lean Back") means Home.
        let action = if action == Action::ToggleLeanBack { Action::Home } else { action };
        // On the box, Back at the very top asks what to do with the TV straight away (no "press Back again").
        if self.appliance && action == Action::Back && self.nav.depth() == 1 && !self.nav.top().captures_back() {
            self.open_leave_prompt();
            return Vec::new();
        }
        // The Menu key always opens Settings (a fixed key; it is not in the Remap list). Screens that use it themselves keep it:
        // typing, PIN, playback, the guides (Info gives them Options too), the TV-show page, Settings itself, the Power prompt.
        if action == Action::Menu && !self.restricted && self.menu_opens_settings() {
            self.open_settings();
            return Vec::new();
        }
        // The Search key opens Search from Home (the rail no longer has a Search entry).
        if action == Action::Search && self.nav.depth() == 1 && self.nav.top().route() == Route::Home {
            return self.resolve(vec![Effect::Open(AppId::Video, Route::Search)]);
        }
        // Safe mode cannot be left with Home either, even with Diagnostics open above it.
        if action == Action::Home && self.nav.routes().contains(&Route::Other(crate::host::safemode::ROUTE_KEY.into())) {
            return Vec::new();
        }
        let fx = self.nav.dispatch(action, now_ms);
        // Back on Home is Home again, whichever key got there (Home or Back out of an app's first page): otherwise the
        // next Home-owned screen (the Power prompt) was drawn as the app last left (WNY Now's map over the prompt).
        if self.nav.depth() == 1 {
            self.active = AppId::Home;
        }
        self.resolve(fx)
    }

    /// Timers (about 4 a second).
    pub fn tick(&mut self, now_ms: u64) -> Vec<Effect> {
        self.now_ms = now_ms;
        let fx = self.nav.tick(now_ms);
        let mut out = self.resolve(fx);
        // A long gap between ticks means the box slept: hand the window layer the steps to redo, as `wake:<Step>` effects.
        if let Some(away) = self.wake.tick(now_ms) {
            // Coming back from sleep, the TV is on Home: whatever was open when it went to sleep (above all the Sleep / Restart /
            // Power off prompt, where the next OK would put it straight back to sleep) is closed. Safe mode stays.
            if !self.nav.routes().contains(&Route::Other(crate::host::safemode::ROUTE_KEY.into())) {
                self.nav.pop_to_root();
                self.active = AppId::Home;
            }
            for step in crate::wake::plan(away, self.host.now_playing().is_some()) {
                out.push(Effect::Custom(format!("wake:{step:?}")));
            }
        }
        // An unconfirmed fixed address goes back to automatic when the countdown runs out.
        if self.net_revert_at.is_some_and(|at| now_ms >= at) && self.nav.top().route() == Route::Other(NET_KEEP_ROUTE.into()) {
            self.nav.pop();
            out.extend(self.net_revert("No answer in time: went back to your previous network settings"));
        }
        out
    }

    /// Turn `Open` and `Push` into screens on the stack; pass everything else on.
    fn resolve(&mut self, effects: Vec<Effect>) -> Vec<Effect> {
        let mut out = Vec::new();
        let mut effects_pre: Vec<Effect> = Vec::new();
        // A safe-mode option that was waiting for the PIN, whose PIN screen was backed out of, is cancelled.
        if self.nav.top().route() != Route::Other(crate::settings::pin_entry::ROUTE.into()) {
            if let Some(s) = &self.safe {
                s.borrow_mut().pin_cancelled();
            }
        }
        // Leaving the keep-or-revert screen any other way than choosing (Back, Home) is not a confirmation: go back to automatic.
        if self.net_revert_at.is_some() && self.nav.top().route() != Route::Other(NET_KEEP_ROUTE.into()) {
            let r = self.net_revert("Went back to your previous network settings");
            effects_pre = r;
        }
        out.extend(effects_pre);
        // An edit the viewer backed out of (the keyboard was closed with Back) is over.
        if self.editing.is_some() && self.nav.top().route() != Route::Keyboard {
            self.editing = None;
        }
        for e in effects {
            // Routes the host serves itself.
            if let Effect::Open(AppId::Home, Route::Other(key)) = &e {
                if key == ROUTE_LEAVE {
                    self.open_leave_prompt();
                    continue;
                }
                if key == ROUTE_SETUP {
                    self.open_setup();
                    continue;
                }
                if key == ROUTE_SETTINGS {
                    self.open_settings();
                    continue;
                }
            }
            if let Effect::Custom(key) = &e {
                if let Some(what) = key.strip_prefix("safemode:") {
                    let what = what.to_string();
                    out.extend(self.safe_effect(&what));
                    continue;
                }
                if key == "pin-ok:safemode" {
                    if let Some(s) = &self.safe {
                        s.borrow_mut().pin_ok();
                    }
                    continue;
                }
                if key == "pin-ok:enter" && self.settings_pending {
                    // The PIN opened the gate: now show Settings.
                    self.settings_pending = false;
                    if let Some(shell) = self.settings.clone() {
                        self.nav.push(Box::new(SharedScreen(shell)));
                    }
                    continue;
                }
                if let Some(pin) = key.strip_prefix("pin-set:") {
                    let pin = pin.to_string();
                    out.extend(self.store_pin(&pin));
                    continue;
                }
                if key == "settings:run:network.vpn" {
                    out.extend(self.open_vpn());
                    continue;
                }
                if self.nav.top().route() == Route::Other(VPN_ROUTE.into()) {
                    if let Some(i) = key.strip_prefix("pick:").and_then(|n| n.parse::<usize>().ok()) {
                        out.extend(self.vpn_choice(i));
                        continue;
                    }
                }
                if self.nav.top().route() == Route::Other(VPN_FILES_ROUTE.into()) {
                    if let Some(i) = key.strip_prefix("pick:").and_then(|n| n.parse::<usize>().ok()) {
                        out.extend(self.vpn_import_choice(i));
                        continue;
                    }
                }
                if key == "settings:run:network.static" {
                    out.extend(self.open_net_menu());
                    continue;
                }
                if self.nav.top().route() == Route::Other(NET_MENU_ROUTE.into()) {
                    if let Some(i) = key.strip_prefix("pick:").and_then(|n| n.parse::<usize>().ok()) {
                        out.extend(self.net_menu_choice(i));
                        continue;
                    }
                }
                if self.nav.top().route() == Route::Other(NET_KEEP_ROUTE.into()) {
                    if let Some(i) = key.strip_prefix("pick:").and_then(|n| n.parse::<usize>().ok()) {
                        self.nav.pop();
                        if i == 0 {
                            self.net_revert_at = None;
                            out.push(Effect::Toast("Network settings kept".into()));
                        } else {
                            out.extend(self.net_revert("Went back to your previous network settings"));
                        }
                        continue;
                    }
                }
                if key == "settings:run:remotes.keytest" {
                    self.open_keytest();
                    continue;
                }
                if key == "settings:run:system.diagnostics" {
                    self.show_diagnostics();
                    continue;
                }
                if key == "settings:run:system.finish_setup" {
                    out.extend(self.finish_setup());
                    continue;
                }
                if key == "settings:run:system.reset" {
                    // Factory settings: prefs, keymap and setup-done only (PIN and media stay). Already behind needs_pin.
                    let n = crate::keymap_file::config_dir().filter(|_| !cfg!(test)).map(|c| crate::host::safeflag::reset_settings_in(&c)).unwrap_or(0);
                    self.first_boot = true;
                    if let Some(p) = &self.setup_marker {
                        let _ = std::fs::remove_file(p);
                    }
                    if let Some(h) = &self.home {
                        self.home_labels = h.borrow_mut().ensure_setup_entry();
                    }
                    if let (Some(shell), Some(state)) = (self.settings.clone(), self.settings_state.as_mut()) {
                        state.setup_pending = true;
                        shell.borrow_mut().set_rows(crate::settings::Page::System, pages::system(state));
                    }
                    out.push(Effect::Toast(format!("Reset {n} setting file{}; Set up this TV is back on Home", if n == 1 { "" } else { "s" })));
                    continue;
                }
                if key == "settings:run:privacy.ports" {
                    out.extend(self.open_ports());
                    continue;
                }
                if self.nav.top().route() == Route::Other(PORTS_ROUTE.into()) {
                    if let Some(i) = key.strip_prefix("pick:").and_then(|n| n.parse::<usize>().ok()) {
                        out.extend(self.ports_choice(i));
                        continue;
                    }
                }
                if key == "settings:run:apps.yt_add_channel" {
                    out.extend(self.open_yt_add_channel());
                    continue;
                }
                if key == "settings:run:apps.yt_import_takeout" {
                    out.extend(self.import_yt_takeout());
                    continue;
                }
                if key == "settings:run:accounts.find" {
                    out.extend(self.find_servers());
                    continue;
                }
                if key == "settings:run:accounts.pick_default" || key == "settings:run:apps.default_server" {
                    out.extend(self.open_server_pick(false));
                    continue;
                }
                if key == "settings:run:accounts.remove" {
                    out.extend(self.open_server_pick(true));
                    continue;
                }
                if self.nav.top().route() == Route::Other(SERVER_PICK_ROUTE.into()) {
                    if let Some(i) = key.strip_prefix("pick:").and_then(|n| n.parse::<usize>().ok()) {
                        out.extend(self.server_pick_choice(i));
                        continue;
                    }
                }
                if key == "settings:run:remotes.bluetooth" || key == "settings:run:sound.bluetooth" {
                    self.open_bluetooth();
                    out.push(Effect::Custom("bt:open".into()));
                    continue;
                }
                if key == "settings:run:remotes.remap" {
                    self.open_remap();
                    continue;
                }
                if key == "bt:rename" {
                    out.extend(self.open_bt_rename());
                    continue;
                }
                if key == "settings:run:privacy.change_pin" {
                    self.open_pin_set();
                    continue;
                }
                if key == "settings:run:privacy.remove_pin" {
                    out.extend(self.drop_pin());
                    continue;
                }
                if let Some(row) = key.strip_prefix("settings:edit:") {
                    self.open_keyboard(row);
                    continue;
                }
                if self.nav.top().route() == Route::Other(SETUP_LIST_ROUTE.into()) {
                    if let Some(i) = key.strip_prefix("pick:").and_then(|n| n.parse::<usize>().ok()) {
                        out.extend(self.setup_choice(i));
                        continue;
                    }
                }
                if self.nav.top().route() == Route::Other(DIAG_ROUTE.into()) {
                    if let Some(i) = key.strip_prefix("pick:").and_then(|n| n.parse::<usize>().ok()) {
                        // Only the last line does anything; the facts above it are read-only.
                        let last = self.diag.as_ref().map(|d| d.borrow().items().len().saturating_sub(1)).unwrap_or(0);
                        if i == last {
                            out.extend(self.save_report());
                        }
                        continue;
                    }
                }
                if self.nav.top().route() == Route::Other(WIFI_ROUTE.into()) {
                    if let Some(i) = key.strip_prefix("pick:").and_then(|n| n.parse::<usize>().ok()) {
                        out.extend(self.pick_network(i));
                        continue;
                    }
                }
                if self.editing.is_some() {
                    if let Some(text) = key.strip_prefix("submit:") {
                        let text = text.to_string();
                        out.extend(self.finish_edit(&text));
                        continue;
                    }
                    if key.starts_with("changed:") {
                        continue;
                    }
                }
                if let Some(purpose) = key.strip_prefix("settings:ask-pin:") {
                    self.open_pin(purpose);
                    continue;
                }
            }
            if e == Effect::LeaveLeanBack && self.appliance {
                self.open_leave_prompt();
                continue;
            }
            let request = match &e {
                Effect::Push(route) => Some(Effect::Open(self.active, route.clone())),
                Effect::Open(..) | Effect::Custom(_) => Some(e.clone()),
                _ => None,
            };
            let Some(request) = request else {
                out.push(e);
                continue;
            };
            // An old-style Custom that is not a launch request is the app's own business.
            if matches!(e, Effect::Custom(_)) && crate::app::open_from_effect(&e).is_none() {
                out.push(e);
                continue;
            }
            match self.host.dispatch(&request) {
                Dispatch::Opened { app, screen } => {
                    // Loop guard: a screen the app already has open is returned to, never nested inside itself
                    // (an app's menu that re-opens its own home, or an unknown route that falls back to the
                    // app root, must not stack copies without end).
                    if app == self.active {
                        let route = screen.route();
                        if let Some(i) = self.nav.routes().iter().skip(1).position(|r| *r == route) {
                            self.nav.truncate_to(i + 2);
                            continue;
                        }
                    }
                    // Hard ceiling: past MAX_DEPTH start again from Home rather than grow forever.
                    if self.nav.depth() >= MAX_DEPTH {
                        self.nav.pop_to_root();
                    }
                    // Q11: when Video gains focus (from Home or Music), pause Music. Music focus pauses Video.
                    if app == AppId::Video && self.active != AppId::Video {
                        out.push(Effect::Custom("pause:music".into()));
                    } else if app == AppId::Music && self.active != AppId::Music {
                        out.push(Effect::Custom("pause:video".into()));
                    }
                    self.nav.push(screen);
                    self.active = app;
                    // Hosted YouTube: the screen is the playback surface; the window resolves and plays the id.
                    if let Effect::Open(_, Route::Other(route)) = &request {
                        if let Some(id) = route.strip_prefix("youtube:watch:") {
                            if id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
                                out.push(Effect::Custom(format!("play:youtube:{id}")));
                            }
                        }
                    }
                }
                // Not hosted here: let the window layer start the sibling binary.
                Dispatch::Spawn(app) => {
                    // Keep the item the viewer asked for (a shared YouTube link, a Home tile) when the app can open it.
                    let key = match &request {
                        Effect::Open(_, Route::Other(route)) => crate::launch::deep_link_key(app, route),
                        _ => None,
                    };
                    out.push(Effect::Custom(key.unwrap_or_else(|| app.effect_key().into())));
                }
                Dispatch::Unhandled(Some(msg)) => out.push(Effect::Toast(msg)),
                Dispatch::Unhandled(None) => {}
            }
        }
        if let Some(m) = self.pending_toast.take() {
            out.push(Effect::Toast(m));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_vpn_list_connects_and_disconnects_and_imports_a_config_from_a_usb_drive() {
        use crate::host::vpn::Vpn;
        let d = std::env::temp_dir().join(format!("mde-tv-vpnflow-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("home.conf"), "[Interface]\n").unwrap();
        let mut tv = tv_with_settings();
        tv.set_vpns(vec![Vpn { name: "Work VPN".into(), active: false }, Vpn { name: "wg0".into(), active: true }]);
        tv.resolve(vec![Effect::Custom("settings:run:network.vpn".into())]);
        let (lines, _) = tv.vpn_view().unwrap();
        assert_eq!(lines, ["Work VPN   Off", "wg0   Connected", "Import from a USB drive\u{2026}"]);
        tv.resolve(vec![Effect::Custom("settings:run:network.vpn".into())]);
        assert_eq!(tv.depth(), 3, "never two lists");
        // OK on a VPN that is off connects it; the helper gets a fixed-shape request.
        let fx = tv.handle(Action::Ok, 1);
        let fx = tv.resolve(fx);
        assert_eq!(fx, vec![Effect::Custom("priv:run".into())]);
        let (args, ok) = tv.take_priv().unwrap();
        assert_eq!((args, ok.as_str()), (vec!["tv".to_string(), "vpn-set".into(), "up".into(), "Work VPN".into()], "Work VPN connected"));
        // A connected one is disconnected.
        tv.resolve(vec![Effect::Custom("settings:run:network.vpn".into())]);
        tv.handle(Action::Down, 2);
        let fx = tv.handle(Action::Ok, 3);
        tv.resolve(fx);
        assert_eq!(tv.take_priv().unwrap().0[2], "down");
        // Import: no drive says so; with a drive the files are listed and the choice goes to the helper.
        tv.set_usb_mounts(vec![]);
        tv.resolve(vec![Effect::Custom("settings:run:network.vpn".into())]);
        tv.handle(Action::Down, 4);
        tv.handle(Action::Down, 5);
        let fx = tv.handle(Action::Ok, 6);
        let fx = tv.resolve(fx);
        assert!(matches!(fx.as_slice(), [Effect::Toast(m)] if m.contains("USB drive")), "{fx:?}");
        tv.set_usb_mounts(vec![d.clone()]);
        let fx = tv.handle(Action::Ok, 7);
        tv.resolve(fx);
        assert_eq!(tv.vpn_files_view().unwrap().0, ["home.conf"]);
        let fx = tv.handle(Action::Ok, 8);
        let fx = tv.resolve(fx);
        assert_eq!(fx, vec![Effect::Custom("priv:run".into())]);
        let (args, ok) = tv.take_priv().unwrap();
        assert_eq!(args[..2], ["tv", "vpn-import"]);
        assert!(args[2].ends_with("/home.conf") && ok.contains("imported"));
        assert_eq!(tv.depth(), 2, "back on Settings");
        // A drive with no VPN files says so.
        std::fs::remove_file(d.join("home.conf")).unwrap();
        tv.resolve(vec![Effect::Custom("settings:run:network.vpn".into())]);
        tv.handle(Action::Down, 9);
        tv.handle(Action::Down, 10);
        let fx = tv.handle(Action::Ok, 11);
        let fx = tv.resolve(fx);
        assert!(matches!(fx.as_slice(), [Effect::Toast(m)] if m.contains("No VPN files")), "{fx:?}");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn the_last_diagnostics_line_saves_a_report_to_a_usb_drive_and_the_facts_above_it_do_nothing() {
        let d = std::env::temp_dir().join(format!("mde-tv-diagusb-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let mut tv = tv_with_settings();
        tv.open_diagnostics(vec!["Version  1".into(), "Name  tv".into()]);
        assert_eq!(tv.diag_view().unwrap().0.len(), 3, "two facts and the save line");
        // OK on a fact does nothing.
        let fx = tv.handle(Action::Ok, 1);
        assert!(tv.resolve(fx).is_empty());
        // The last line with no drive says so.
        tv.set_usb_mounts(vec![]);
        tv.handle(Action::Down, 2);
        tv.handle(Action::Down, 3);
        let fx = tv.handle(Action::Ok, 4);
        let fx = tv.resolve(fx);
        assert!(matches!(fx.as_slice(), [Effect::Toast(m)] if m.contains("USB drive")), "{fx:?}");
        // With a drive: written, named in the message, and the report holds the lines.
        tv.set_usb_mounts(vec![d.clone()]);
        let fx = tv.handle(Action::Ok, 5);
        let fx = tv.resolve(fx);
        assert!(matches!(fx.as_slice(), [Effect::Toast(m)] if m.starts_with("Saved mde-tv-report-")), "{fx:?}");
        let files: Vec<_> = std::fs::read_dir(&d).unwrap().flatten().collect();
        assert_eq!(files.len(), 1);
        let text = std::fs::read_to_string(files[0].path()).unwrap();
        assert!(text.contains("Version  1") && text.contains("Name  tv") && text.contains("support report"), "{text}");
        let _ = std::fs::remove_dir_all(d);
    }

    fn wired() -> crate::host::netfacts::Net {
        crate::host::netfacts::Net { ethernet: Some("Wired connection 1".into()), ip: Some("172.20.0.21".into()), gateway: Some("172.20.0.1".into()), dns: Some("8.8.8.8".into()), ..Default::default() }
    }

    fn type_text(tv: &mut Tv, text: &str, now: u64) -> Vec<Effect> {
        let k = tv.keyboard().expect("keyboard is up");
        k.borrow_mut().set_text(text);
        let fx = tv.resolve(vec![Effect::Custom(format!("submit:{text}"))]);
        let _ = now;
        fx
    }

    #[test]
    fn a_fixed_address_is_checked_step_by_step_applied_with_a_countdown_and_reverts_unless_kept() {
        let mut tv = tv_with_settings();
        tv.set_net_facts(wired());
        tv.resolve(vec![Effect::Custom("settings:run:network.static".into())]);
        assert_eq!(tv.net_menu_view().unwrap().0.len(), 2);
        tv.resolve(vec![Effect::Custom("settings:run:network.static".into())]);
        assert_eq!(tv.depth(), 3, "never two menus");
        // Choose "Set a fixed address": the first keyboard starts from what the TV has now.
        tv.handle(Action::Down, 1);
        let fx = tv.handle(Action::Ok, 2);
        let fx = tv.resolve(fx);
        assert!(fx.iter().any(|e| matches!(e, Effect::Toast(m) if m.contains("IP address"))), "{fx:?}");
        assert_eq!(tv.keyboard().unwrap().borrow().text(), "172.20.0.21/24");
        // Bad input keeps the keyboard and says why; nothing is run.
        let fx = type_text(&mut tv, "172.20.0.21", 3);
        assert!(matches!(fx.as_slice(), [Effect::Toast(m)] if m.contains("size")), "{fx:?}");
        assert!(tv.take_net_cmds().is_none());
        type_text(&mut tv, "172.20.0.50/16", 4);
        assert_eq!(tv.keyboard().unwrap().borrow().text(), "172.20.0.1", "step 2 starts from the current router");
        let fx = type_text(&mut tv, "10.0.0.1", 5);
        assert!(matches!(fx.as_slice(), [Effect::Toast(m)] if m.contains("same network")), "{fx:?}");
        type_text(&mut tv, "172.20.0.1", 6);
        assert_eq!(tv.keyboard().unwrap().borrow().text(), "8.8.8.8");
        assert_eq!(tv.keyboard().unwrap().borrow().submit_label(), "Apply");
        // The last step applies and starts the countdown.
        tv.handle(Action::Back, 7);
        let fx = type_text(&mut tv, "8.8.8.8, 172.20.0.1", 8);
        assert_eq!(fx, vec![Effect::Custom("net:run".into())]);
        let (cmds, ok) = tv.take_net_cmds().unwrap();
        assert_eq!(cmds[0][..6], ["connection", "modify", "Wired connection 1", "ipv4.method", "manual", "ipv4.addresses"]);
        assert!(cmds[0].contains(&"172.20.0.50/16".to_string()) && cmds[0].contains(&"8.8.8.8,172.20.0.1".to_string()));
        assert_eq!(ok, "New network settings applied");
        assert_eq!(tv.net_keep_view().unwrap().2, 30);
        // Nobody answers: after 30 s it goes back to automatic by itself.
        // (the timer ticks about twice a second: a bigger jump would count as waking from sleep)
        let mut now = 8;
        let mut fx = vec![];
        while now < 8 + 29_000 {
            now += 500;
            fx.extend(tv.tick(now));
        }
        assert!(tv.net_keep_view().is_some() && fx.is_empty(), "still counting at 29 s: {fx:?}");
        let fx = tv.tick(now + 1_500);
        assert!(fx.contains(&Effect::Custom("net:run".into())), "{fx:?}");
        let (back, _) = tv.take_net_cmds().unwrap();
        assert_eq!(back[0][3..5], ["ipv4.method", "auto"]);
        assert!(tv.net_keep_view().is_none());
    }

    #[test]
    fn the_safety_net_restores_the_previous_fixed_settings_not_automatic_and_the_first_step_offers_its_real_size() {
        let mut tv = tv_with_settings();
        tv.set_net_facts(wired());
        tv.set_net_prev(Some(crate::host::staticip::Previous { method: "manual".into(), addresses: "172.20.0.21/16".into(), gateway: "172.20.0.1".into(), dns: "8.8.8.8".into() }));
        tv.resolve(vec![Effect::Custom("settings:run:network.static".into())]);
        tv.handle(Action::Down, 1);
        let fx = tv.handle(Action::Ok, 2);
        tv.resolve(fx);
        assert_eq!(tv.keyboard().unwrap().borrow().text(), "172.20.0.21/16", "the real size, not a guessed /24");
        type_text(&mut tv, "172.20.0.50/16", 3);
        type_text(&mut tv, "172.20.0.1", 4);
        type_text(&mut tv, "8.8.8.8", 5);
        tv.take_net_cmds().unwrap();
        tv.handle(Action::Back, 6); // not confirmed
        let (cmds, _) = tv.take_net_cmds().unwrap();
        assert_eq!(cmds[0], ["connection", "modify", "Wired connection 1", "ipv4.method", "manual", "ipv4.addresses", "172.20.0.21/16", "ipv4.gateway", "172.20.0.1", "ipv4.dns", "8.8.8.8"], "put back exactly as it was");
    }

    #[test]
    fn keeping_confirms_and_backing_out_or_choosing_automatic_reverts_and_automatic_works_from_the_menu() {
        let setup = |tv: &mut Tv| {
            tv.set_net_facts(wired());
            tv.resolve(vec![Effect::Custom("settings:run:network.static".into())]);
            tv.handle(Action::Down, 1);
            let fx = tv.handle(Action::Ok, 2);
            tv.resolve(fx);
            type_text(tv, "172.20.0.50/16", 3);
            type_text(tv, "172.20.0.1", 4);
            type_text(tv, "8.8.8.8", 5);
            tv.take_net_cmds().unwrap();
        };
        // Keep.
        let mut tv = tv_with_settings();
        setup(&mut tv);
        let fx = tv.handle(Action::Ok, 6);
        let fx = tv.resolve(fx);
        assert!(fx.contains(&Effect::Toast("Network settings kept".into())) && tv.take_net_cmds().is_none());
        assert_eq!(tv.depth(), 2);
        tv.tick(100_000);
        assert!(tv.take_net_cmds().is_none(), "kept means kept: the countdown is over");
        // Back reverts.
        let mut tv = tv_with_settings();
        setup(&mut tv);
        tv.handle(Action::Back, 7);
        assert_eq!(tv.take_net_cmds().unwrap().0[0][3..5], ["ipv4.method", "auto"]);
        // "Go back to the previous settings now".
        let mut tv = tv_with_settings();
        setup(&mut tv);
        tv.handle(Action::Down, 6);
        let fx = tv.handle(Action::Ok, 7);
        tv.resolve(fx);
        assert_eq!(tv.take_net_cmds().unwrap().0[0][3..5], ["ipv4.method", "auto"]);
        // Automatic from the menu, and no cable: nothing to change.
        let mut tv = tv_with_settings();
        tv.set_net_facts(wired());
        tv.resolve(vec![Effect::Custom("settings:run:network.static".into())]);
        let fx = tv.handle(Action::Ok, 1);
        let fx = tv.resolve(fx);
        assert_eq!(fx, vec![Effect::Custom("net:run".into())]);
        assert_eq!(tv.take_net_cmds().unwrap().1, "Using automatic network settings");
        let mut tv = tv_with_settings();
        tv.set_net_facts(crate::host::netfacts::Net::default());
        let fx = tv.resolve(vec![Effect::Custom("settings:run:network.static".into())]);
        assert!(matches!(fx.as_slice(), [Effect::Toast(m)] if m.contains("cable")), "{fx:?}");
    }

    #[test]
    fn waking_from_sleep_closes_the_power_prompt_and_settings_so_the_next_ok_cannot_sleep_the_tv_again() {
        let mut host = Host::new();
        host.add(Box::new(Fake { id: AppId::Video, playing: false }));
        let mut tv = Tv::new(host, Box::new(Opener { route: Route::Home, on_ok: None }));
        tv.set_appliance(true);
        tv.tick(0);
        tv.handle(Action::Back, 1000); // the prompt opens
        assert_eq!(tv.top().route(), Route::Other(crate::leave::ROUTE_KEY.into()));
        // Hours pass (the TV slept); the first tick afterwards is a wake.
        tv.tick(6 * 3_600_000);
        assert_eq!((tv.depth(), tv.top().route()), (1, Route::Home), "back on Home");
        // Safe mode is not something sleep may dismiss.
        let mut tv2 = Tv::new(Host::new(), Box::new(Opener { route: Route::Home, on_ok: None }));
        tv2.set_safe_flag(None);
        tv2.open_safe_mode();
        tv2.tick(0);
        tv2.tick(6 * 3_600_000);
        assert!(tv2.safe_active(), "still in safe mode after a wake");
    }

    fn settings_row_ids(tv: &Tv) -> Vec<String> {
        tv.settings.as_ref().map(|s| s.borrow().sections().iter().flat_map(|sec| sec.rows.iter().map(|r| r.id.clone()).collect::<Vec<_>>()).collect()).unwrap_or_default()
    }

    #[test]
    fn settings_is_built_knowing_whether_setup_is_pending_and_whether_a_pin_exists() {
        // First boot: Finish setup is on the System page from the first sight.
        let mut tv = tv_with_settings();
        tv.handle(Action::Back, 1);
        tv.set_first_boot(true);
        tv.resolve(vec![Effect::Open(AppId::Home, Route::Other(ROUTE_SETTINGS.into()))]);
        assert!(settings_row_ids(&tv).contains(&"system.finish_setup".to_string()));
        // Not first boot: it is not.
        let tv2 = tv_with_settings();
        assert!(!settings_row_ids(&tv2).contains(&"system.finish_setup".to_string()));
        // A stored PIN: Privacy offers to change/remove it, not to set one, from the first sight.
        let dir = std::env::temp_dir().join(format!("mde-tv-order-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("pin.json");
        let mut gate = crate::settings::PinGate::new(None);
        gate.set_pin("1357", &crate::host::pin_store::new_salt());
        crate::host::pin_store::save_to(&file, gate.stored().unwrap()).unwrap();
        let mut tv3 = tv_with_settings();
        tv3.handle(Action::Back, 1);
        tv3.set_pin_path(Some(file));
        tv3.resolve(vec![Effect::Open(AppId::Home, Route::Other(ROUTE_SETTINGS.into()))]);
        // With a PIN the PIN screen comes first; the shell behind it was built with the right rows.
        let ids = settings_row_ids(&tv3);
        assert!(ids.contains(&"privacy.remove_pin".to_string()) && !ids.contains(&"privacy.pin_state".to_string()), "{ids:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_remote_tester_lists_every_key_including_back_and_leaves_on_a_double_back() {
        let mut tv = tv_with_settings();
        tv.resolve(vec![Effect::Custom("settings:run:remotes.keytest".into())]);
        assert_eq!(tv.keytest_view(), Some(vec![]));
        tv.resolve(vec![Effect::Custom("settings:run:remotes.keytest".into())]);
        assert_eq!(tv.depth(), 3, "never two testers");
        tv.handle(Action::Ok, 1);
        tv.handle(Action::Down, 2);
        tv.handle(Action::Back, 3);
        assert_eq!(tv.depth(), 3, "one Back is just a key");
        let lines = tv.keytest_view().unwrap();
        assert_eq!(lines.len(), 3);
        assert!(lines[0].contains("press Back again"), "{lines:?}");
        tv.handle(Action::Back, 500);
        assert_eq!((tv.depth(), tv.top().route()), (2, Route::Settings), "the second Back leaves");
    }

    #[test]
    fn safe_mode_cannot_be_left_with_back_or_home_continue_clears_the_flag_and_reset_asks_twice() {
        let dir = std::env::temp_dir().join(format!("mde-tv-safetv-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let flag = dir.join("tv-safe-mode");
        std::fs::write(&flag, "1\n").unwrap();
        let mut host = Host::new();
        host.add(Box::new(Fake { id: AppId::Video, playing: false }));
        let mut tv = Tv::new(host, Box::new(Opener { route: Route::Home, on_ok: None }));
        tv.set_appliance(true);
        tv.set_safe_flag(Some(flag.clone()));
        tv.open_safe_mode();
        assert!(tv.safe_active());
        let (labels, focus, note) = tv.safe_view().unwrap();
        assert_eq!((labels.as_slice(), focus, note), (&["Try starting normally", "View diagnostics", "Reset settings"][..], 0, None));
        // Neither Back nor Home gets out.
        tv.handle(Action::Back, 1);
        tv.handle(Action::Home, 2);
        assert!(tv.safe_active() && tv.depth() == 2);
        // Diagnostics only says what it can do.
        tv.handle(Action::Down, 3);
        let fx = tv.handle(Action::Ok, 4);
        let fx = tv.resolve(fx);
        assert!(fx.is_empty() && tv.diag_view().is_some(), "diagnostics opens a list above safe mode: {fx:?}");
        // Home still cannot escape past safe mode from there; Back returns to the safe-mode options.
        tv.handle(Action::Home, 4);
        assert!(tv.diag_view().is_some());
        tv.handle(Action::Back, 4);
        assert!(tv.safe_active(), "back in safe mode");
        // Reset needs a second OK (no PIN is set in this test), and Back cancels the confirmation.
        tv.handle(Action::Down, 5);
        tv.handle(Action::Ok, 6);
        assert!(tv.safe_view().unwrap().2.unwrap().contains("Are you sure"));
        tv.handle(Action::Back, 7);
        assert!(tv.safe_view().unwrap().2.is_none());
        tv.handle(Action::Ok, 8);
        let fx = tv.handle(Action::Ok, 9);
        let fx = tv.resolve(fx);
        assert!(matches!(fx.as_slice(), [Effect::Toast(m)] if m.starts_with("Settings reset")), "{fx:?}");
        assert!(!flag.exists() && !tv.safe_active(), "the flag is cleared and Home is back");
        // Continue works the same way.
        std::fs::write(&flag, "1\n").unwrap();
        tv.open_safe_mode();
        let fx = tv.handle(Action::Ok, 10);
        let fx = tv.resolve(fx);
        assert_eq!(fx, vec![Effect::Toast("Starting normally".into())]);
        assert!(!flag.exists() && !tv.safe_active());
        let _ = std::fs::remove_dir_all(dir);
    }

    fn type_digits(tv: &mut Tv, pin: &str, now: u64) {
        for c in pin.chars() {
            tv.handle(Action::Digit(c.to_digit(10).unwrap() as u8), now);
        }
    }

    #[test]
    fn setting_a_pin_stores_only_a_hash_and_from_then_on_settings_opens_only_after_the_pin() {
        let dir = std::env::temp_dir().join(format!("mde-tv-tvpin-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("pin.json");
        let mut tv = tv_with_settings();
        tv.set_pin_path(Some(file.clone()));
        // Set one: the row asks for it twice.
        tv.resolve(vec![Effect::Custom("settings:run:privacy.change_pin".into())]);
        assert_eq!(tv.pinset_view().unwrap().dots, 0);
        tv.resolve(vec![Effect::Custom("settings:run:privacy.change_pin".into())]);
        assert_eq!(tv.depth(), 3, "never two PIN-set screens");
        type_digits(&mut tv, "4829", 1);
        tv.handle(Action::Ok, 2);
        type_digits(&mut tv, "4829", 3);
        let fx = tv.handle(Action::Ok, 4);
        assert!(fx.contains(&Effect::Toast("Admin PIN set".into())), "{fx:?}");
        assert_eq!(tv.depth(), 2, "back on Settings");
        let saved = std::fs::read_to_string(&file).unwrap();
        // Only a salt and a hash are stored: parse it, and the PIN itself is neither value (a bare substring test is flaky,
        // since a random hex string can contain any four digits).
        let v: serde_json::Value = serde_json::from_str(&saved).unwrap();
        let keys: Vec<&String> = v.as_object().unwrap().keys().collect();
        assert_eq!(keys.len(), 2, "{saved}");
        assert!(v["salt"].as_str().unwrap() != "4829" && v["hash"].as_str().unwrap() != "4829" && v["hash"].as_str().unwrap().len() == 64);
        // Close Settings and open it again: the PIN screen comes first and Settings is not on screen.
        tv.handle(Action::Back, 5);
        assert_eq!(tv.depth(), 1);
        // Advance the clock past the unlock window so the gate is closed again.
        let later = 10 * 60_000;
        tv.handle(Action::Down, later);
        tv.handle(Action::Down, later);
        tv.resolve(vec![Effect::Open(AppId::Home, Route::Other(ROUTE_SETTINGS.into()))]);
        assert_eq!(tv.top().route(), Route::Other(crate::settings::pin_entry::ROUTE.into()));
        assert!(tv.settings_view().is_none(), "Settings is not shown behind the PIN");
        type_digits(&mut tv, "0000", later + 1);
        tv.handle(Action::Ok, later + 2);
        assert_eq!(tv.depth(), 2, "a wrong PIN keeps the PIN screen");
        assert_eq!(tv.top().route(), Route::Other(crate::settings::pin_entry::ROUTE.into()));
        type_digits(&mut tv, "4829", later + 3);
        tv.handle(Action::Ok, later + 4);
        assert_eq!(tv.top().route(), Route::Settings, "the right PIN opens Settings");
        // Backing out of the PIN screen never shows Settings.
        tv.handle(Action::Back, later + 5);
        let later2 = later * 2;
        tv.handle(Action::Down, later2);
        tv.resolve(vec![Effect::Open(AppId::Home, Route::Other(ROUTE_SETTINGS.into()))]);
        tv.handle(Action::Back, later2 + 1);
        assert_eq!((tv.depth(), tv.top().route()), (1, Route::Home));
        // Remove it: no PIN file, and Settings opens straight away again.
        tv.resolve(vec![Effect::Open(AppId::Home, Route::Other(ROUTE_SETTINGS.into()))]);
        type_digits(&mut tv, "4829", later2 + 2);
        tv.handle(Action::Ok, later2 + 3);
        let fx = tv.resolve(vec![Effect::Custom("settings:run:privacy.remove_pin".into())]);
        assert_eq!(fx, vec![Effect::Toast("Admin PIN removed".into())]);
        assert!(!file.exists());
        tv.handle(Action::Back, later2 + 4);
        tv.resolve(vec![Effect::Open(AppId::Home, Route::Other(ROUTE_SETTINGS.into()))]);
        assert_eq!(tv.top().route(), Route::Settings, "no PIN: straight in");
        let _ = std::fs::remove_dir_all(dir);
    }

    fn nets() -> Vec<crate::host::wifi::Network> {
        use crate::host::wifi::Network;
        vec![
            Network { ssid: "Home".into(), signal: 70, secure: true, in_use: true },
            Network { ssid: "Neighbour".into(), signal: 60, secure: true, in_use: false },
            Network { ssid: "Cafe".into(), signal: 40, secure: false, in_use: false },
        ]
    }

    fn tv_with_settings() -> Tv {
        let mut host = Host::new();
        host.add(Box::new(Fake { id: AppId::Video, playing: false }));
        let root = Opener { route: Route::Home, on_ok: Some(Effect::Open(AppId::Home, Route::Other(ROUTE_SETTINGS.into()))) };
        let mut tv = Tv::new(host, Box::new(root));
        tv.handle(Action::Ok, 0);
        tv
    }

    #[test]
    fn choosing_an_open_network_joins_it_a_joined_one_says_so_and_nothing_scanned_opens_nothing() {
        let mut tv = tv_with_settings();
        tv.open_wifi(vec![]);
        assert_eq!(tv.depth(), 2, "an empty scan opens no picker");
        tv.open_wifi(nets());
        assert_eq!((tv.depth(), tv.pick_view().unwrap().1), (3, 0));
        tv.open_wifi(nets());
        assert_eq!(tv.depth(), 3, "never two pickers");
        let fx = tv.handle(Action::Ok, 1); // the joined network
        assert!(matches!(fx.as_slice(), [Effect::Toast(m)] if m.contains("Already connected to Home")), "{fx:?}");
        tv.handle(Action::Down, 2);
        tv.handle(Action::Down, 3);
        let fx = tv.handle(Action::Ok, 4); // the open cafe
        assert_eq!(fx, vec![Effect::Custom("wifi:join".into())]);
        assert_eq!(tv.depth(), 2, "the picker closed");
        let args = tv.take_join().unwrap();
        assert_eq!(args, ["dev", "wifi", "connect", "Cafe"]);
        assert!(tv.take_join().is_none(), "taken once");
    }

    #[test]
    fn a_secured_network_asks_for_the_password_checks_it_and_only_then_joins() {
        let mut tv = tv_with_settings();
        tv.open_wifi(nets());
        tv.handle(Action::Down, 1);
        let fx = tv.handle(Action::Ok, 2);
        assert!(matches!(fx.as_slice(), [Effect::Toast(m)] if m.contains("Password for Neighbour")), "{fx:?}");
        assert_eq!((tv.depth(), tv.top().route()), (4, Route::Keyboard));
        assert_eq!(tv.keyboard().unwrap().borrow().submit_label(), "Join");
        // Too short: refused, the keyboard stays.
        let fx = tv.resolve(vec![Effect::Custom("submit:short".into())]);
        assert!(matches!(fx.as_slice(), [Effect::Toast(m)] if m.contains("8 to 63")), "{fx:?}");
        assert_eq!(tv.depth(), 4);
        assert!(tv.take_join().is_none());
        let fx = tv.resolve(vec![Effect::Custom("submit:correct horse".into())]);
        assert_eq!(fx, vec![Effect::Custom("wifi:join".into())]);
        assert_eq!(tv.depth(), 2, "keyboard and picker both closed");
        assert_eq!(tv.take_join().unwrap(), ["dev", "wifi", "connect", "Neighbour", "password", "correct horse"]);
    }

    #[test]
    fn backing_out_of_the_password_keyboard_ends_the_edit_and_returns_to_the_picker() {
        let mut tv = tv_with_settings();
        tv.open_wifi(nets());
        tv.handle(Action::Down, 1);
        tv.handle(Action::Ok, 2);
        tv.handle(Action::Back, 3); // empty text: Back closes the keyboard
        assert_eq!(tv.top().route(), Route::Other(WIFI_ROUTE.into()));
        tv.resolve(vec![]);
        assert!(tv.editing.is_none(), "the abandoned edit is forgotten");
        // A stray submit from nowhere is not swallowed as a Wi-Fi join.
        let fx = tv.resolve(vec![Effect::Custom("submit:x".into())]);
        assert_eq!(fx, vec![Effect::Custom("submit:x".into())]);
        assert!(tv.take_join().is_none());
    }

    #[test]
    fn ask_pin_opens_the_pin_entry_screen() {
        let mut host = Host::new();
        host.add(Box::new(Fake { id: AppId::Video, playing: false }));
        let mut tv = Tv::new(host, Box::new(Opener { route: Route::Home, on_ok: None }));
        assert_ne!(tv.top().route(), Route::Other(crate::settings::pin_entry::ROUTE.into()));
        tv.ask_pin();
        assert_eq!(tv.top().route(), Route::Other(crate::settings::pin_entry::ROUTE.into()));
        assert!(tv.pin_view().is_some());
        tv.ask_pin();
        assert_eq!(tv.depth(), 2, "a second ask does not stack another PIN screen");
    }

    #[test]
    fn ask_power_opens_the_confirming_prompt_once() {
        let mut host = Host::new();
        host.add(Box::new(Fake { id: AppId::Video, playing: false }));
        let mut tv = Tv::new(host, Box::new(Opener { route: Route::Home, on_ok: None }));
        tv.ask_power();
        tv.ask_power();
        assert_eq!((tv.depth(), tv.top().route()), (2, Route::Other(crate::leave::ROUTE_KEY.into())));
        assert!(tv.handle(Action::Ok, 1).iter().all(|e| !matches!(e, Effect::Custom(_))), "OK on the prompt's default (Stay here) never powers anything");
    }

    #[test]
    fn a_shared_youtube_link_for_an_app_that_is_not_hosted_keeps_its_video_id_through_the_spawn() {
        let host = Host::new(); // no hosted apps: Video must be spawned
        let root = Opener { route: Route::Home, on_ok: None };
        let mut tv = Tv::new(host, Box::new(root));
        let fx = tv.resolve(vec![Effect::Open(AppId::Video, Route::Other("youtube:watch:dQw4w9WgXcQ".into()))]);
        assert_eq!(fx, vec![Effect::Custom("launch:video:youtube:watch:dQw4w9WgXcQ".into())]);
        // A route Video cannot open directly just opens Video.
        let fx = tv.resolve(vec![Effect::Open(AppId::Video, Route::Other("youtube:watch:bad id".into()))]);
        assert_eq!(fx, vec![Effect::Custom("launch:video".into())]);
        let fx = tv.resolve(vec![Effect::Open(AppId::Video, Route::Home)]);
        assert_eq!(fx, vec![Effect::Custom("launch:video".into())]);
    }

    #[test]
    fn a_hosted_youtube_link_plays_in_process() {
        let mut tv = tv_with(&[AppId::Video]);
        let fx = tv.resolve(vec![Effect::Open(AppId::Video, Route::Other("youtube:watch:dQw4w9WgXcQ".into()))]);
        assert!(fx.iter().any(|e| matches!(e, Effect::Custom(k) if k == "play:youtube:dQw4w9WgXcQ")), "{fx:?}");
        assert!(fx.iter().all(|e| !matches!(e, Effect::Custom(k) if k.starts_with("launch:"))), "hosted video must not spawn");
        assert_eq!(tv.top().route(), Route::Other("youtube:watch:dQw4w9WgXcQ".into()));
    }

    #[test]
    fn editing_the_hostname_opens_the_keyboard_on_the_current_name_and_submit_stores_it_and_asks_for_the_change() {
        let mut host = Host::new();
        host.add(Box::new(Fake { id: AppId::Video, playing: false }));
        let root = Opener { route: Route::Home, on_ok: Some(Effect::Open(AppId::Home, Route::Other(ROUTE_SETTINGS.into()))) };
        let mut tv = Tv::new(host, Box::new(root));
        tv.handle(Action::Ok, 0);
        assert!(tv.keyboard().is_none());
        tv.resolve(vec![Effect::Custom("settings:edit:system.hostname".into())]);
        assert_eq!((tv.depth(), tv.top().route()), (3, Route::Keyboard));
        let k = tv.keyboard().expect("keyboard on top");
        assert_eq!(k.borrow().text(), tv.settings_text("system.hostname").unwrap(), "starts from the current name");
        tv.resolve(vec![Effect::Custom("settings:edit:system.hostname".into())]);
        assert_eq!(tv.depth(), 3, "asking again does not stack a second keyboard");
        // A name the helper would refuse keeps the keyboard open and says why.
        let fx = tv.resolve(vec![Effect::Custom("submit:bad name!".into())]);
        assert!(matches!(fx.as_slice(), [Effect::Toast(m)] if m.contains("letters, numbers and dashes")), "{fx:?}");
        assert_eq!(tv.depth(), 3);
        // A good one closes it, fills the row and asks the window layer to apply it.
        let fx = tv.resolve(vec![Effect::Custom("submit:LIVING-ROOM".into())]);
        assert_eq!(fx, vec![Effect::Custom("settings:text:system.hostname:LIVING-ROOM".into())]);
        assert_eq!(tv.depth(), 2);
        assert_eq!(tv.settings_text("system.hostname").as_deref(), Some("LIVING-ROOM"));
        assert!(tv.keyboard().is_none());
        // Typing events outside an edit are not swallowed.
        let fx = tv.resolve(vec![Effect::Custom("changed:x".into())]);
        assert_eq!(fx, vec![Effect::Custom("changed:x".into())]);
    }

    #[test]
    fn a_long_gap_between_ticks_asks_for_the_wake_steps_and_normal_ticks_do_not() {
        let mut host = Host::new();
        host.add(Box::new(Fake { id: AppId::Video, playing: false }));
        let root = Opener { route: Route::Home, on_ok: None };
        let mut tv = Tv::new(host, Box::new(root));
        assert!(tv.tick(0).is_empty());
        assert!(tv.tick(500).is_empty());
        let fx = tv.tick(30_000);
        assert!(fx.contains(&Effect::Custom("wake:RefreshFacts".into())), "{fx:?}");
        assert!(!fx.contains(&Effect::Custom("wake:ReprobeOutputs".into())), "30 s is a nap, not a sleep");
        assert!(tv.tick(30_500).is_empty());
        let fx = tv.tick(30_500 + 3_600_000);
        for step in ["ReprobeOutputs", "AnnounceCec", "ReconnectServers", "RefreshFacts"] {
            assert!(fx.contains(&Effect::Custom(format!("wake:{step}"))), "{step}: {fx:?}");
        }
    }

    use super::*;
    use crate::host::startup::StartupScreen;
    use crate::app::{LeanbackApp, SettingsPageRef};
    use crate::launch::App;

    /// A screen that asks to open things when OK is pressed, to drive the host.
    struct Opener {
        route: Route,
        on_ok: Option<Effect>,
    }
    impl Screen for Opener {
        fn route(&self) -> Route {
            self.route.clone()
        }
        fn handle(&mut self, a: Action, _now: u64) -> Vec<Effect> {
            if a == Action::Ok {
                self.on_ok.clone().into_iter().collect()
            } else {
                Vec::new()
            }
        }
    }

    struct Fake {
        id: AppId,
        playing: bool,
    }
    impl LeanbackApp for Fake {
        fn id(&self) -> AppId {
            self.id
        }
        fn root_screen(&mut self) -> Box<dyn Screen> {
            Box::new(Opener { route: Route::Other(format!("{}.root", self.id.label())), on_ok: Some(Effect::Push(Route::Movies)) })
        }
        fn open(&mut self, route: &Route) -> Option<Box<dyn Screen>> {
            if *route == Route::Movies && self.id == AppId::Video {
                return Some(Box::new(Opener { route: Route::Movies, on_ok: None }));
            }
            if self.id == AppId::Video {
                if let Route::Other(s) = route {
                    if s.starts_with("youtube:") {
                        return Some(Box::new(Opener { route: route.clone(), on_ok: None }));
                    }
                }
            }
            None
        }
        fn rail_entries(&self) -> Vec<RailEntry> {
            vec![RailEntry { id: self.id.label().into(), label: self.id.label().into(), app: self.id, route: Route::Home, allowed_when_restricted: self.id == AppId::Video }]
        }
        fn now_playing(&self) -> Option<NowPlaying> {
            self.playing.then(|| NowPlaying { title: "T".into(), subtitle: "S".into(), playing: true, art: None })
        }
        fn settings_pages(&self) -> Vec<SettingsPageRef> {
            Vec::new()
        }
    }

    fn tv_with(apps: &[AppId]) -> Tv {
        let mut host = Host::new();
        for a in apps {
            host.add(Box::new(Fake { id: *a, playing: *a == AppId::Music }));
        }
        let root = Opener { route: Route::Home, on_ok: Some(Effect::Open(AppId::Video, Route::Home)) };
        Tv::new(host, Box::new(root))
    }

    #[test]
    fn back_out_of_an_app_is_home_again_so_the_power_prompt_is_not_drawn_as_that_app() {
        let mut tv = tv_with(&[AppId::Video, AppId::Music]);
        tv.handle(Action::Ok, 0);
        assert_eq!((tv.active(), tv.depth()), (AppId::Video, 2));
        tv.handle(Action::Back, 10);
        assert_eq!((tv.active(), tv.depth()), (AppId::Home, 1), "Back to Home, not only the Home key, makes Home active");
        tv.ask_power();
        assert_eq!(tv.top().route(), Route::Other(crate::leave::ROUTE_KEY.into()));
        assert_eq!(tv.active(), AppId::Home, "the Power prompt opened from Home belongs to Home");
    }

    #[test]
    fn it_starts_on_the_given_root_in_home() {
        let tv = Tv::new(Host::new(), Box::new(StartupScreen));
        assert_eq!(tv.active(), AppId::Home);
        assert_eq!(tv.depth(), 1);
        assert_eq!(tv.routes(), [Route::Other("tv.startup".into())]);
    }

    #[test]
    fn ok_on_home_opens_a_hosted_app_in_process_and_home_goes_back() {
        let mut tv = tv_with(&[AppId::Video, AppId::Music]);
        // Q11: Video gaining focus from Home pauses Music.
        assert_eq!(tv.handle(Action::Ok, 0), vec![Effect::Custom("pause:music".into())]);
        assert_eq!((tv.active(), tv.depth()), (AppId::Video, 2));
        assert_eq!(tv.top().route(), Route::Other("Video.root".into()));
        // The app's own screen pushes a route of its app, resolved against the active app.
        assert!(tv.handle(Action::Ok, 10).is_empty());
        assert_eq!((tv.active(), tv.depth()), (AppId::Video, 3));
        assert_eq!(tv.top().route(), Route::Movies);
        // Home returns to the root and to the Home app.
        tv.handle(Action::Home, 20);
        assert_eq!((tv.active(), tv.depth()), (AppId::Home, 1));
    }

    #[test]
    fn an_app_that_reopens_its_own_screen_never_nests_it() {
        let mut tv = tv_with(&[AppId::Video]);
        tv.handle(Action::Ok, 0);
        assert_eq!(tv.depth(), 2);
        // Opening the screen already shown, or the app root again and again, must not stack copies.
        for _ in 0..30 {
            tv.resolve(vec![Effect::Open(AppId::Video, Route::Home)]);
            assert!(tv.depth() <= 2, "depth {}", tv.depth());
        }
        tv.resolve(vec![Effect::Open(AppId::Video, Route::Movies)]);
        assert_eq!(tv.depth(), 3);
        for _ in 0..30 {
            tv.resolve(vec![Effect::Open(AppId::Video, Route::Movies)]);
            tv.resolve(vec![Effect::Push(Route::Movies)]);
        }
        assert_eq!(tv.depth(), 3);
        // Going back to an earlier screen closes what was above it.
        tv.resolve(vec![Effect::Open(AppId::Video, Route::Home)]);
        assert_eq!(tv.depth(), 2);
    }

    #[test]
    fn back_pops_one_screen_at_a_time_and_at_the_root_asks_before_leaving() {
        let mut tv = tv_with(&[AppId::Video]);
        tv.handle(Action::Ok, 0);
        assert_eq!(tv.depth(), 2);
        tv.handle(Action::Back, 1);
        assert_eq!(tv.depth(), 1);
        assert_eq!(tv.handle(Action::Back, 2), [Effect::AskLeave]);
        assert_eq!(tv.handle(Action::Back, 3), [Effect::LeaveLeanBack]);
    }

    #[test]
    fn an_app_that_is_not_hosted_is_spawned_by_the_window_layer() {
        let mut tv = tv_with(&[AppId::Music]);
        // Home asks for Video, which this host does not have.
        let fx = tv.handle(Action::Ok, 0);
        assert_eq!(fx, [Effect::Custom(App::Video.effect_key().into())]);
        assert_eq!(tv.depth(), 1);
    }

    #[test]
    fn an_unopenable_route_becomes_a_toast_and_other_custom_effects_pass_through() {
        let mut host = Host::new();
        host.add(Box::new(Fake { id: AppId::Music, playing: false }));
        let root = Opener { route: Route::Home, on_ok: Some(Effect::Open(AppId::Music, Route::Bookmarks)) };
        let mut tv = Tv::new(host, Box::new(root));
        assert_eq!(tv.handle(Action::Ok, 0), [Effect::Toast("Music cannot open that".into())]);
        let mut tv2 = Tv::new(Host::new(), Box::new(Opener { route: Route::Home, on_ok: Some(Effect::Custom("bookmark".into())) }));
        assert_eq!(tv2.handle(Action::Ok, 0), [Effect::Custom("bookmark".into())]);
    }

    #[test]
    fn on_the_box_back_at_the_top_opens_the_power_prompt_straight_away_and_stay_closes_it() {
        let mut tv = tv_with(&[AppId::Video]);
        tv.set_appliance(true);
        assert!(tv.handle(Action::Back, 0).is_empty());
        assert_eq!(tv.depth(), 2);
        assert_eq!(tv.top().route(), Route::Other("tv.leave".into()));
        // A second Back at depth 2 just closes it again (the navigator pops it).
        tv.handle(Action::Back, 1);
        assert_eq!(tv.depth(), 1);
        // Not on the box: the old two-step "press Back again to leave" is unchanged.
        let mut desk = tv_with(&[AppId::Video]);
        assert_eq!(desk.handle(Action::Back, 0), [Effect::AskLeave]);
    }

    #[test]
    fn the_power_rail_entry_opens_the_prompt_and_a_choice_comes_out_as_a_power_effect() {
        let mut host = Host::new();
        host.add(Box::new(Fake { id: AppId::Video, playing: false }));
        let root = Opener { route: Route::Home, on_ok: Some(Effect::Open(AppId::Home, Route::Other(ROUTE_LEAVE.into()))) };
        let mut tv = Tv::new(host, Box::new(root));
        assert!(tv.handle(Action::Ok, 0).is_empty());
        assert_eq!(tv.top().route(), Route::Other("tv.leave".into()));
        // The prompt opens on "Stay here"; Sleep is three Ups away and, like the others, needs a second OK.
        for _ in 0..3 {
            tv.handle(Action::Up, 1);
        }
        assert!(tv.handle(Action::Ok, 1).is_empty());
        assert_eq!(tv.handle(Action::Ok, 2), [Effect::Custom("power:sleep".into())]);
        // Asking for it twice never stacks two prompts.
        tv.handle(Action::Back, 3);
        tv.handle(Action::Ok, 3);
        tv.handle(Action::Ok, 4);
        assert!(tv.routes().iter().filter(|r| **r == Route::Other("tv.leave".into())).count() <= 1);
    }

    #[test]
    fn an_ask_pin_effect_pushes_the_pin_screen_once_and_back_cancels_it_and_toggle_values_are_readable() {
        let mut host = Host::new();
        host.add(Box::new(Fake { id: AppId::Video, playing: false }));
        let root = Opener { route: Route::Home, on_ok: Some(Effect::Open(AppId::Home, Route::Other(ROUTE_SETTINGS.into()))) };
        let mut tv = Tv::new(host, Box::new(root));
        tv.handle(Action::Ok, 0);
        assert_eq!(tv.depth(), 2, "Settings is open");
        assert_eq!(tv.settings_toggle("privacy.ssh"), Some(false), "an off toggle reads as off");
        assert_eq!(tv.settings_toggle("system.version"), None, "an info row is not a toggle");
        assert_eq!(tv.settings_toggle("nope"), None);
        let out = tv.resolve(vec![Effect::Custom("settings:ask-pin:privacy.ssh".into())]);
        assert!(out.is_empty(), "the host serves it itself");
        assert_eq!((tv.depth(), tv.top().route()), (3, Route::Other(crate::settings::pin_entry::ROUTE.into())));
        tv.resolve(vec![Effect::Custom("settings:ask-pin:privacy.ssh".into())]);
        assert_eq!(tv.depth(), 3, "asking twice does not stack two PIN screens");
        tv.handle(Action::Digit(1), 1);
        tv.handle(Action::Back, 2);
        assert_eq!(tv.depth(), 3, "Back first deletes the digit");
        tv.handle(Action::Back, 3);
        assert_eq!(tv.depth(), 2, "then cancels back to Settings");
    }

    #[test]
    fn the_start_button_always_returns_home_even_when_it_arrives_as_toggle_lean_back() {
        let mut host = Host::new();
        host.add(Box::new(Fake { id: AppId::Video, playing: false }));
        let root = Opener { route: Route::Home, on_ok: Some(Effect::Open(AppId::Home, Route::Other(ROUTE_SETTINGS.into()))) };
        let mut tv = Tv::new(host, Box::new(root));
        tv.handle(Action::Ok, 0);
        assert_eq!(tv.depth(), 2);
        tv.handle(Action::ToggleLeanBack, 1);
        assert_eq!((tv.depth(), tv.active()), (1, AppId::Home), "from Settings straight back to Home");
        tv.handle(Action::Ok, 2);
        tv.handle(Action::Home, 3);
        assert_eq!(tv.depth(), 1, "and the plain Home action does the same");
    }

    #[test]
    fn the_settings_rail_entry_opens_the_settings_screen_and_back_closes_it() {
        let mut host = Host::new();
        host.add(Box::new(Fake { id: AppId::Video, playing: false }));
        let root = Opener { route: Route::Home, on_ok: Some(Effect::Open(AppId::Home, Route::Other(ROUTE_SETTINGS.into()))) };
        let mut tv = Tv::new(host, Box::new(root));
        assert!(tv.settings_view().is_none());
        assert!(tv.handle(Action::Ok, 0).is_empty());
        assert_eq!(tv.top().route(), Route::Settings);
        let v = tv.settings_view().expect("the view is available while Settings is open");
        assert_eq!(v.categories.len(), 11);
        assert!(!v.in_rows);
        // Asking again never stacks a second Settings screen.
        tv.handle(Action::Back, 1);
        assert_eq!(tv.depth(), 1);
        assert!(tv.settings_view().is_none(), "closed again");
    }

    #[test]
    fn keys_inside_settings_reach_the_shell_and_a_power_row_comes_out_as_an_effect() {
        let mut host = Host::new();
        host.add(Box::new(Fake { id: AppId::Video, playing: false }));
        let root = Opener { route: Route::Home, on_ok: Some(Effect::Open(AppId::Home, Route::Other(ROUTE_SETTINGS.into()))) };
        let mut tv = Tv::new(host, Box::new(root));
        tv.handle(Action::Ok, 0);
        for _ in 0..4 {
            tv.handle(Action::Down, 1); // System
        }
        assert_eq!(tv.settings_view().map(|v| v.category), Some(4));
        tv.handle(Action::Right, 2); // into the rows
        assert!(tv.settings_view().unwrap().in_rows);
        // Back inside the rows returns to the category list; the screen stays open.
        tv.handle(Action::Back, 3);
        assert_eq!(tv.depth(), 2);
        assert!(!tv.settings_view().unwrap().in_rows);
        tv.handle(Action::Right, 4);
        let mut got = None;
        for _ in 0..20 {
            let v = tv.settings_view().unwrap();
            if v.rows.get(v.row).map(|r| r.0.as_str()) == Some("Sleep") {
                got = Some(tv.handle(Action::Ok, 5));
                break;
            }
            tv.handle(Action::Down, 5);
        }
        assert_eq!(got, Some(vec![Effect::Custom("settings:run:system.sleep".into())]));
    }

    #[test]
    fn the_rail_and_now_playing_come_from_the_hosted_apps_and_restricted_hides_entries() {
        let mut tv = tv_with(&[AppId::Video, AppId::Music]);
        assert_eq!(tv.rail().len(), 2);
        assert_eq!(tv.now_playing().map(|(a, n)| (a, n.title)), Some((AppId::Music, "T".into())));
        tv.set_restricted(true);
        assert_eq!(tv.rail().iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["Video"]);
    }
}
