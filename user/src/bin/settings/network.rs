//! The Network page of the settings (settings-net-1): what `netinfo`,
//! `route`, `wifi` and `netfilter` show and change, in a window - asked
//! of the same services the same way: the network service on "net" to
//! look and "net.admin" to change, the Wi-Fi station on "wlan".
//!
//! Five views, one at a time (no tabs in this toolkit yet):
//! - Status: each interface - wired, a USB adapter, Wi-Fi - its link,
//!   address and how it came (DHCP's lease, or by hand), its router and
//!   name server, the machine's IPv6 addresses; looked at again every
//!   two seconds, so a cable pulled or a network joined shows.
//! - Addresses (of the interface chosen): DHCP, or by hand - the
//!   address, prefix, router and name server, read strictly
//!   (`net::addressing`). Applied on trial: the network service puts
//!   back what was there unless it is kept within TRIAL_SECONDS.
//! - Keep these settings?: the seconds left, the new router pinged, Keep
//!   and Go back now. If nobody answers - the window closed, the
//!   machine cut off - the service goes back by itself: the timer is
//!   the service's (`net::addressing`'s module comment says why). Keep
//!   also keeps it across a boot (net-keep-1): the interface's setting
//!   written to /etc/network by its card's MAC (`taaj::net::
//!   keep_interface`) - by hand, its line; DHCP's, none. Where that
//!   cannot be (a Wi-Fi interface, /etc not writable), the status line
//!   says it is kept until the machine restarts, and why.
//! - Wi-Fi: wlan's state, a scan, a network joined with its passphrase
//!   (kept or not), left; the networks kept, and forgotten.
//! - Firewall: the filter's rules as `netfilter` shows them, read-only,
//!   and what they dropped. The service has no on/off: its rules are
//!   `netfilter`'s.
//!
//! Who may: the page changes nothing the services would not let it. A
//! user's session (K108) gives Settings "net" alone - the page looks,
//! says it is read-only, and has no Apply; "net.admin" and "wlan" are an
//! administrator's session's (`net::page::Rights`). The service refuses
//! a change on "net" whatever the page shows (NOT_ALLOWED).
//!
//! The passphrase field shows a star for each character: the page keeps
//! the text itself (`secret`), takes typing and Backspace only, never
//! logs or says it, and wipes it once sent. The toolkit has no hidden
//! field of its own yet.
//!
//! Nothing here waits for an answer that may be slow: wlan's scan and
//! join take seconds, a ping up to two. Each is sent, and its answer
//! taken in the window's loop (`waits`, `turn`).

use alloc::string::String;
use alloc::vec::Vec;

use gui::toolkit::Button;
use gui::widgets::{column, inset, row, Form, List, Size, TextField, Widget};
use gui::text::Key;
use net::addressing::Manual;
use net::page::{Card, Found, Rights, Shown, TRIAL_SECONDS};
use taaj::app::App;
use taaj::net::{address_refusal, Ipv4, Ipv6, Net};
use taaj::Handle;

use super::Part;

/// As the settings' `log!`, with room for a long line (the firewall's
/// rules, a scan's names): 128 bytes cut them, and their line's end.
macro_rules! log {
    ($($arg:tt)*) => {{
        use core::fmt::Write;
        let mut line = taaj::Buffer::<512>::new();
        let _ = write!(line, "[settings] ");
        let _ = writeln!(line, $($arg)*);
        let _ = taaj::debug_write(line.as_bytes());
    }};
}

/// How often the page looks again: two seconds; half a second while a
/// change is on trial, for its countdown.
const LOOK_EVERY: u64 = 2 * abi::TICKS_PER_SECOND;
const LOOK_TRIAL: u64 = abi::TICKS_PER_SECOND / 2;
/// How long the new router is given to answer.
const PING_WAIT: u32 = 2 * abi::TICKS_PER_SECOND as u32;
/// How long wlan is given: a scan visits every channel, a join scans,
/// authenticates and shakes hands (as `wifi` waits).
const SCAN_WAIT: u64 = 30 * abi::TICKS_PER_SECOND;
const JOIN_WAIT: u64 = 60 * abi::TICKS_PER_SECOND;
const WLAN_WAIT: u64 = 5 * abi::TICKS_PER_SECOND;
/// A WPA2 passphrase's most characters.
const PASSPHRASE_MAX: usize = 63;
/// The labels beside the fields: "Address", 7 characters, and a little.
const FIELD_LABEL: u32 = 100;

/// What a widget of the page is (in `Part::Net`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Click {
    /// Status's buttons, and "Back" to Status from the others.
    Addresses,
    Wifi,
    Firewall,
    ToStatus,
    /// The interfaces' list.
    Interfaces,
    /// Addresses': the way, a field (address, prefix, router, name
    /// server), Apply.
    Dhcp,
    ByHand,
    Field(usize),
    Apply,
    /// Keep these settings?
    Keep,
    Undo,
    /// Wi-Fi's.
    Scan,
    Found,
    Passphrase,
    Join(bool),
    Leave,
    Known,
    Forget,
    /// The firewall's rules (a list to read).
    Rules,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum View {
    Status,
    Addresses,
    Confirm,
    Wifi,
    Firewall,
}

/// What a request to wlan asked.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Ask {
    Status,
    Scan,
    Kept,
    Join,
    Leave,
    Forget,
}

/// wlan's statuses (idl/wlan.idl).
const WLAN_OK: u8 = 0;
const WLAN_WRONG_KEY: u8 = 2;

/// A request to wlan, its answer still to come.
struct Out {
    answer: Handle,
    ask: Ask,
    until: u64,
}

/// A change on trial, on the Keep page.
struct Trial {
    on: usize,
    /// What was asked, in words.
    asked: String,
    /// What the interface had: shown if it goes back.
    before: Shown,
    /// What was asked: an address by hand, or DHCP's (None) - to tell
    /// a trial kept by another program from one gone back.
    wanted: Option<Manual>,
    /// The router pinged (once).
    pinged: bool,
}

pub(super) struct Page {
    rights: Rights,
    net: Option<Net>,
    admin: Option<Net>,
    wlan: Option<Handle>,
    /// The files, to keep a setting in /etc/network (net-keep-1):
    /// writable there in an administrator's session.
    files: Option<Handle>,
    view: View,
    shown: Vec<Shown>,
    /// The machine's IPv6 addresses, a line.
    six: String,
    /// Why the interfaces could not be looked at, if they could not.
    why_not: Option<&'static str>,
    selected: usize,
    /// The Addresses view's: by hand or DHCP, and the fields' text.
    by_hand: bool,
    fields: [String; 4],
    trial: Option<Trial>,
    ping: Option<(Handle, Ipv4, u64)>,
    router_said: String,
    wifi: Option<Out>,
    /// What to ask wlan next, once the request out has its answer.
    wifi_next: Vec<Ask>,
    /// The network a join is for.
    joining: String,
    /// The network kept being forgotten: its name for the answer.
    forgetting: String,
    /// The rule chosen in the Firewall view's list.
    rules_selected: usize,
    wifi_line: String,
    found: Vec<Found>,
    found_selected: usize,
    kept_line: String,
    known: Vec<(String, bool)>,
    known_selected: usize,
    /// The passphrase typed: never shown, logged or said; wiped once
    /// sent or the page closes. Room for the longest from the start, so
    /// it is never moved (leaving a copy behind).
    secret: Vec<u8>,
    rules: Vec<String>,
    filtered: u64,
    /// The status line.
    said: String,
    next_look: u64,
}

/// The widget for `click`, if the form has it.
fn find(what: &[Part], click: Click) -> Option<usize> {
    what.iter().position(|part| matches!(part, Part::Net(c) if *c == click))
}

fn card_of(code: u8) -> Card {
    match code {
        abi::net::CARD_USB => Card::Usb,
        abi::net::CARD_WIFI => Card::Wifi,
        abi::net::CARD_TUNNEL => Card::Tunnel,
        _ => Card::Wired,
    }
}

/// `request` sent on `to` with a channel for its answer: the channel.
fn ask(to: Handle, request: &[u8]) -> Option<Handle> {
    let (answer, theirs) = taaj::channel_create().ok()?;
    if taaj::send(to, request, &[theirs]).is_err() {
        let _ = (taaj::close(answer), taaj::close(theirs));
        return None;
    }
    Some(answer)
}

/// The answer on `answer`, if it has come (or its channel closed: an
/// empty one).
fn taken(answer: Handle) -> Option<Vec<u8>> {
    if !matches!(taaj::poll(&[answer]), Ok(Some(_))) {
        return None;
    }
    let mut reply = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    match taaj::receive(answer, &mut reply, &mut []) {
        Ok((n, _)) => {
            reply.truncate(n);
            Some(reply)
        }
        Err(_) => Some(Vec::new()),
    }
}

impl Page {
    /// The page, with what this program was given, and a first look.
    pub(super) fn open() -> Page {
        let services = taaj::services();
        let lookup = |name: &str| services.as_ref().and_then(|services| services.lookup(name).ok());
        let net = lookup("net").map(Net::new);
        let admin = lookup("net.admin").map(Net::new);
        let wlan = lookup("wlan");
        let files = lookup("files");
        let rights = Rights { net: net.is_some(), admin: admin.is_some(), wifi: wlan.is_some() };
        let mut page = Page {
            rights,
            net,
            admin,
            wlan,
            files,
            view: View::Status,
            shown: Vec::new(),
            six: String::new(),
            why_not: None,
            selected: 0,
            by_hand: false,
            fields: Default::default(),
            trial: None,
            ping: None,
            router_said: String::new(),
            wifi: None,
            wifi_next: Vec::new(),
            joining: String::new(),
            forgetting: String::new(),
            rules_selected: 0,
            wifi_line: String::new(),
            found: Vec::new(),
            found_selected: 0,
            kept_line: String::new(),
            known: Vec::new(),
            known_selected: 0,
            secret: Vec::with_capacity(PASSPHRASE_MAX + 1),
            rules: Vec::new(),
            filtered: 0,
            said: String::new(),
            next_look: 0,
        };
        page.look();
        for shown in &page.shown {
            let [router, dns, how] = shown.details();
            log!("network: {}; {router}; {dns}; {how}", shown.row());
        }
        if let Some(why) = page.why_not {
            log!("network: {why}");
        }
        log!("network: {}", if rights.changes() { "changes allowed (net.admin)" } else { "read-only (no net.admin)" });
        page
    }

    /// The first words said as the page opens.
    pub(super) fn opening(&self) -> String {
        match (self.why_not, self.shown.len()) {
            (Some(why), _) => alloc::format!("Network: {why}"),
            (None, n) => alloc::format!("Network: {n} interface{}", if n == 1 { "" } else { "s" }),
        }
    }

    /// Everything let go: the passphrase wiped, the channels closed. A
    /// change on trial is left to the service, which puts it back.
    pub(super) fn close(mut self) {
        wipe(&mut self.secret);
        if let Some(trial) = &self.trial {
            log!("network: closed with interface {}'s change on trial: the network service puts it back unless it is kept", trial.on);
        }
        for handle in [self.wlan, self.files, self.ping.map(|(answer, _, _)| answer), self.wifi.as_ref().map(|out| out.answer)].into_iter().flatten() {
            let _ = taaj::close(handle);
        }
        // (The network service's channels close with their `Net`s.)
    }

    /// Looks at the interfaces again: whether anything shown changed.
    fn look(&mut self) -> bool {
        self.next_look = taaj::ticks() + if self.trial.is_some() { LOOK_TRIAL } else { LOOK_EVERY };
        let Some(net) = self.net.as_ref() else {
            self.why_not = self.rights.read_only();
            return false;
        };
        let interfaces = match net.interfaces() {
            Ok(interfaces) => interfaces,
            Err(error) => {
                let changed = self.why_not != Some(error.describe());
                self.why_not = Some(error.describe());
                return changed;
            }
        };
        // A service before ADDRESSING answers BAD_REQUEST: DHCP's then.
        let addressing = net.addressing().unwrap_or_default();
        let shown: Vec<Shown> = interfaces
            .iter()
            .enumerate()
            .map(|(number, card)| {
                let how = addressing.get(number).copied().unwrap_or_default();
                Shown {
                    number,
                    card: card_of(how.card),
                    up: card.up,
                    address: Ipv4(card.address),
                    prefix: card.prefix,
                    router: Ipv4(card.gateway),
                    manual: how.mode == abi::net::ADDRESSING_MANUAL,
                    name_server: Ipv4(how.name_server),
                    lease: (how.lease_seconds != 0).then_some((Ipv4(how.lease_server), how.lease_seconds)),
                    trial_left: how.trial_left,
                }
            })
            .collect();
        let six = match net.info6() {
            Ok(six) => {
                let addresses: Vec<String> = six.addresses[..six.count].iter().filter(|(_, _, state)| *state == abi::net::ADDRESS_PREFERRED).map(|(address, prefix, _)| alloc::format!("{}/{prefix}", Ipv6(*address))).collect();
                if addresses.is_empty() {
                    String::from("IPv6: none yet")
                } else {
                    alloc::format!("IPv6: {}", addresses.join(", "))
                }
            }
            Err(_) => String::from("IPv6: not known"),
        };
        let changed = shown != self.shown || six != self.six || self.why_not.is_some();
        // A link that went down or came up is said.
        for (old, new) in self.shown.iter().zip(&shown) {
            if old.up != new.up || old.address != new.address || old.manual != new.manual {
                log!("network now: {}", new.row());
            }
        }
        // And one that came (a USB adapter, the Wi-Fi station) - not the
        // first look's, which `open` says.
        if !self.shown.is_empty() {
            for new in shown.iter().skip(self.shown.len()) {
                log!("network now: {}", new.row());
            }
        }
        self.shown = shown;
        self.six = six;
        self.why_not = None;
        self.selected = self.selected.min(self.shown.len().saturating_sub(1));
        changed
    }

    /// What the window's loop waits on for the page: its answers, and
    /// when it next looks.
    pub(super) fn waits(&self) -> (Vec<Handle>, Option<u64>) {
        let mut handles = Vec::new();
        let mut until = self.next_look;
        if let Some((answer, _, due)) = self.ping {
            handles.push(answer);
            until = until.min(due);
        }
        if let Some(out) = &self.wifi {
            handles.push(out.answer);
            until = until.min(out.until);
        }
        (handles, Some(until))
    }

    /// The page as it is now: its form and what each widget is.
    pub(super) fn form(&self, bounds: gfx::Rect) -> (Form, Vec<Part>) {
        let mut widgets = Vec::new();
        let mut what = Vec::new();
        let label = |widgets: &mut Vec<Widget>, what: &mut Vec<Part>, rect, text: String| {
            widgets.push(Widget::Label { rect, text });
            what.push(Part::Text);
        };
        let button = |widgets: &mut Vec<Widget>, what: &mut Vec<Part>, rect, word: &'static [u8], click: Click| {
            widgets.push(Widget::Button(Button::new(rect, word)));
            what.push(Part::Net(click));
        };
        let list = |widgets: &mut Vec<Widget>, what: &mut Vec<Part>, rect, items: Vec<String>, selected: usize, click: Click| {
            let mut list = List::new(rect);
            let rows = items.len();
            list.set_items(items);
            if selected < rows {
                list.select_row(selected);
            }
            widgets.push(Widget::List(list));
            what.push(Part::Net(click));
        };
        let area = inset(bounds, 16);
        match self.view {
            View::Status => {
                let parts = column(area, &[Size::Fixed(24), Size::Fill(1), Size::Fixed(20), Size::Fixed(20), Size::Fixed(20), Size::Fixed(20), Size::Fixed(28), Size::Fixed(24)], 6);
                let title = match (self.why_not, self.rights.read_only()) {
                    (Some(why), _) => alloc::format!("Network: {why}"),
                    (None, Some(read_only)) => String::from(read_only),
                    (None, None) => String::from("Network: choose an interface"),
                };
                label(&mut widgets, &mut what, parts[0], title);
                list(&mut widgets, &mut what, parts[1], self.shown.iter().map(Shown::row).collect(), self.selected, Click::Interfaces);
                let details = self.shown.get(self.selected).map(Shown::details).unwrap_or_default();
                for (n, line) in details.into_iter().enumerate() {
                    label(&mut widgets, &mut what, parts[2 + n], line);
                }
                label(&mut widgets, &mut what, parts[5], self.six.clone());
                let places = row(parts[6], &[Size::Fill(1), Size::Fill(1), Size::Fill(1), Size::Fixed(80)], 8);
                button(&mut widgets, &mut what, places[0], b"Addresses", Click::Addresses);
                button(&mut widgets, &mut what, places[1], b"Wi-Fi", Click::Wifi);
                button(&mut widgets, &mut what, places[2], b"Firewall", Click::Firewall);
                widgets.push(Widget::Button(Button::new(places[3], b"Back")));
                what.push(Part::Back);
            }
            View::Addresses => {
                let parts = column(area, &[Size::Fixed(24), Size::Fixed(28), Size::Fixed(28), Size::Fixed(28), Size::Fixed(28), Size::Fixed(28), Size::Fixed(20), Size::Fill(1), Size::Fixed(28), Size::Fixed(24)], 8);
                let now = self.shown.get(self.selected);
                let title = now.map_or_else(|| String::from("No such interface"), |shown| alloc::format!("Interface {}", shown.row()));
                label(&mut widgets, &mut what, parts[0], title);
                let way = row(parts[1], &[Size::Fixed(FIELD_LABEL), Size::Fill(1), Size::Fill(1)], 8);
                label(&mut widgets, &mut what, way[0], String::from(if self.by_hand { "Way: by hand" } else { "Way: DHCP" }));
                let changes = self.rights.changes();
                if changes {
                    button(&mut widgets, &mut what, way[1], b"DHCP", Click::Dhcp);
                    button(&mut widgets, &mut what, way[2], b"By hand", Click::ByHand);
                }
                for (n, name) in ["Address", "Prefix", "Router", "DNS"].into_iter().enumerate() {
                    let places = row(parts[2 + n], &[Size::Fixed(FIELD_LABEL), Size::Fill(1)], 8);
                    label(&mut widgets, &mut what, places[0], String::from(name));
                    if changes {
                        let mut field = TextField::new(places[1], 15);
                        field.set_text(&self.fields[n]);
                        widgets.push(Widget::Field(field));
                        what.push(Part::Net(Click::Field(n)));
                    } else {
                        label(&mut widgets, &mut what, places[1], self.fields[n].clone());
                    }
                }
                let hint = match self.rights.read_only() {
                    Some(read_only) => String::from(read_only),
                    None if self.by_hand => alloc::format!("Router, DNS: empty for none. On trial {TRIAL_SECONDS} s"),
                    None => alloc::format!("DHCP asks the network. On trial {TRIAL_SECONDS} s"),
                };
                label(&mut widgets, &mut what, parts[6], hint);
                let places = row(parts[8], &[Size::Fill(1), Size::Fixed(100), Size::Fixed(80)], 8);
                if changes {
                    button(&mut widgets, &mut what, places[1], b"Apply", Click::Apply);
                }
                button(&mut widgets, &mut what, places[2], b"Back", Click::ToStatus);
            }
            View::Confirm => {
                let parts = column(area, &[Size::Fixed(24), Size::Fixed(20), Size::Fixed(20), Size::Fixed(20), Size::Fill(1), Size::Fixed(28), Size::Fixed(24)], 8);
                label(&mut widgets, &mut what, parts[0], String::from("Keep these network settings?"));
                let (asked, left) = match &self.trial {
                    Some(trial) => (trial.asked.clone(), self.shown.get(trial.on).map_or(0, |shown| shown.trial_left)),
                    None => (String::new(), 0),
                };
                label(&mut widgets, &mut what, parts[1], asked);
                label(&mut widgets, &mut what, parts[2], alloc::format!("Going back in {left} s unless kept"));
                label(&mut widgets, &mut what, parts[3], self.router_said.clone());
                let places = row(parts[5], &[Size::Fill(1), Size::Fixed(100), Size::Fixed(140)], 8);
                button(&mut widgets, &mut what, places[1], b"Keep", Click::Keep);
                button(&mut widgets, &mut what, places[2], b"Go back now", Click::Undo);
            }
            View::Wifi => {
                let parts = column(area, &[Size::Fixed(24), Size::Fill(2), Size::Fixed(28), Size::Fixed(28), Size::Fixed(28), Size::Fixed(20), Size::Fill(1), Size::Fixed(28), Size::Fixed(24)], 6);
                label(&mut widgets, &mut what, parts[0], self.rights.no_wifi().map_or_else(|| self.wifi_line.clone(), String::from));
                list(&mut widgets, &mut what, parts[1], self.found.iter().map(Found::row).collect(), self.found_selected, Click::Found);
                if self.rights.wifi {
                    let places = row(parts[2], &[Size::Fill(1), Size::Fill(1)], 8);
                    button(&mut widgets, &mut what, places[0], b"Scan", Click::Scan);
                    button(&mut widgets, &mut what, places[1], b"Leave", Click::Leave);
                    let places = row(parts[3], &[Size::Fixed(FIELD_LABEL + 20), Size::Fill(1)], 8);
                    label(&mut widgets, &mut what, places[0], String::from("Passphrase"));
                    let mut field = TextField::new(places[1], PASSPHRASE_MAX);
                    field.set_text(&"*".repeat(self.secret.len()));
                    widgets.push(Widget::Field(field));
                    what.push(Part::Net(Click::Passphrase));
                    let places = row(parts[4], &[Size::Fill(1), Size::Fill(1)], 8);
                    button(&mut widgets, &mut what, places[0], b"Connect", Click::Join(false));
                    button(&mut widgets, &mut what, places[1], b"Connect, keep", Click::Join(true));
                }
                label(&mut widgets, &mut what, parts[5], if self.kept_line.is_empty() { String::from("Networks kept:") } else { self.kept_line.clone() });
                list(&mut widgets, &mut what, parts[6], self.known.iter().map(|(name, open)| if *open { alloc::format!("{name} (open)") } else { name.clone() }).collect(), self.known_selected, Click::Known);
                let places = row(parts[7], &[Size::Fill(1), Size::Fixed(100), Size::Fixed(80)], 8);
                if self.rights.wifi {
                    button(&mut widgets, &mut what, places[1], b"Forget", Click::Forget);
                }
                button(&mut widgets, &mut what, places[2], b"Back", Click::ToStatus);
            }
            View::Firewall => {
                let parts = column(area, &[Size::Fixed(24), Size::Fill(1), Size::Fixed(20), Size::Fixed(20), Size::Fixed(28), Size::Fixed(24)], 6);
                let count = self.rules.len();
                label(&mut widgets, &mut what, parts[0], alloc::format!("Firewall: {count} rule{}, each drops what it names", if count == 1 { "" } else { "s" }));
                list(&mut widgets, &mut what, parts[1], self.rules.clone(), self.rules_selected, Click::Rules);
                label(&mut widgets, &mut what, parts[2], alloc::format!("Dropped by them so far: {} packets", self.filtered));
                label(&mut widgets, &mut what, parts[3], String::from("Changed with netfilter in a terminal"));
                let places = row(parts[4], &[Size::Fill(1), Size::Fixed(80)], 8);
                button(&mut widgets, &mut what, places[1], b"Back", Click::ToStatus);
            }
        }
        // The status line, last.
        let last = column(area, &[Size::Fill(1), Size::Fixed(24)], 0)[1];
        label(&mut widgets, &mut what, last, self.said.clone());
        let mut form = Form::new(widgets);
        // Keep these settings?: the safe answer has the focus - Enter
        // goes back.
        if self.view == View::Confirm {
            if let Some(at) = find(&what, Click::Undo) {
                form.set_focus(at);
            }
        }
        (form, what)
    }

    /// The fields' text taken from the form, before it is made again.
    fn keep_fields(&mut self, form: &Form, what: &[Part]) {
        for n in 0..self.fields.len() {
            if let Some(field) = find(what, Click::Field(n)).and_then(|at| form.field(at)) {
                self.fields[n] = field.text();
            }
        }
    }

    /// The form made again for the view now, the focus kept if the view
    /// is the same.
    fn remake(&mut self, app: &App, form: &mut Form, what: &mut Vec<Part>, same_view: bool) {
        self.keep_fields(form, what);
        let focus = form.focus();
        let (new, parts) = self.form(app.bounds());
        *form = new;
        *what = parts;
        if let (true, Some(focus)) = (same_view, focus) {
            form.set_focus(focus);
        }
    }

    /// Goes to `view`: made, what it needs asked. A passphrase typed and
    /// not sent is wiped on leaving the Wi-Fi view.
    fn show(&mut self, view: View, app: &mut App, form: &mut Form, what: &mut Vec<Part>) {
        if view != View::Wifi {
            wipe(&mut self.secret);
            self.secret.clear();
        }
        self.keep_fields(form, what);
        self.view = view;
        self.said.clear();
        match view {
            View::Addresses => {
                if let Some(shown) = self.shown.get(self.selected) {
                    self.by_hand = shown.manual;
                    let text = |address: Ipv4| if address == Ipv4::NONE { String::new() } else { alloc::format!("{address}") };
                    self.fields = [text(shown.address), alloc::format!("{}", shown.prefix), text(shown.router), text(shown.name_server)];
                }
            }
            View::Wifi if self.rights.wifi => {
                self.wifi_next = alloc::vec![Ask::Kept];
                self.wifi_ask(Ask::Status);
            }
            View::Firewall => self.look_at_rules(true),
            _ => {}
        }
        self.remake(app, form, what, false);
        log!("network view: {}", match view {
            View::Status => "Status",
            View::Addresses => "Addresses",
            View::Confirm => "Confirm",
            View::Wifi => "Wi-Fi",
            View::Firewall => "Firewall",
        });
        let said = match view {
            View::Status => self.opening(),
            View::Addresses => self.shown.get(self.selected).map_or_else(String::new, |shown| alloc::format!("Addresses of interface {}", shown.row())),
            View::Confirm => String::from("Keep these network settings?"),
            View::Wifi => String::from(self.rights.no_wifi().unwrap_or("Wi-Fi")),
            View::Firewall => alloc::format!("Firewall: {} rules", self.rules.len()),
        };
        app.say(&said);
    }

    /// The filter's rules and what they dropped (FILTER_GET, INFO):
    /// logged on opening the view (`said`), and when they change - not at
    /// each look.
    fn look_at_rules(&mut self, said: bool) {
        let Some(net) = self.net.as_ref() else { return };
        match net.filter() {
            Ok(rules) => {
                let rules: Vec<String> = rules.iter().map(|rule| net::page::rule(Ipv4(rule.address), rule.prefix, rule.protocol, rule.port)).collect();
                let filtered = net.info().map_or(0, |info| info.counters[abi::net::FILTERED]);
                if !said && rules == self.rules && filtered == self.filtered {
                    return;
                }
                self.rules = rules;
                self.filtered = filtered;
                self.rules_selected = self.rules_selected.min(self.rules.len().saturating_sub(1));
                log!("firewall: {} rule{}{}{}; {} packets dropped", self.rules.len(), if self.rules.len() == 1 { "" } else { "s" }, if self.rules.is_empty() { "" } else { ": " }, self.rules.join(", "), self.filtered);
            }
            Err(error) => {
                self.rules.clear();
                self.said = alloc::format!("The rules: {}", error.describe());
            }
        }
    }

    /// A list's row chosen (`activated`: Enter or a second click).
    pub(super) fn selected(&mut self, click: Click, at: usize, activated: bool, app: &mut App, form: &mut Form, what: &mut Vec<Part>) {
        match click {
            Click::Interfaces => {
                self.selected = at;
                if activated {
                    return self.show(View::Addresses, app, form, what);
                }
                self.remake(app, form, what, true);
                if let Some(shown) = self.shown.get(at) {
                    app.say(&shown.row());
                }
            }
            Click::Found => {
                self.found_selected = at;
                if activated {
                    if let Some(at) = find(what, Click::Passphrase) {
                        form.set_focus(at);
                    }
                }
            }
            Click::Known => self.known_selected = at,
            Click::Rules => self.rules_selected = at,
            _ => {}
        }
    }

    /// A button clicked, or Enter in a field.
    pub(super) fn click(&mut self, click: Click, app: &mut App, form: &mut Form, what: &mut Vec<Part>) {
        match click {
            Click::Addresses => self.show(View::Addresses, app, form, what),
            Click::Wifi => self.show(View::Wifi, app, form, what),
            Click::Firewall => self.show(View::Firewall, app, form, what),
            Click::ToStatus => {
                self.look();
                self.show(View::Status, app, form, what);
            }
            Click::Dhcp | Click::ByHand => {
                self.by_hand = click == Click::ByHand;
                log!("network: way: {}", if self.by_hand { "by hand" } else { "DHCP" });
                self.remake(app, form, what, true);
                app.say(if self.by_hand { "Way: by hand" } else { "Way: DHCP" });
            }
            Click::Field(_) | Click::Apply => {
                self.keep_fields(form, what);
                self.apply(app, form, what);
            }
            Click::Keep | Click::Undo => self.confirm(click == Click::Keep, app, form, what),
            // Nothing else asked of wlan while a join is out: it would give
            // up the join's answer and what follows it (one out at once).
            Click::Scan | Click::Leave | Click::Forget if self.wifi.as_ref().is_some_and(|out| out.ask == Ask::Join) => {
                let text = alloc::format!("Joining {}: wait for its answer", self.joining);
                self.say(app, form, text);
            }
            Click::Scan => {
                self.found.clear();
                self.wifi_ask(Ask::Scan);
                self.say(app, form, String::from("Scanning: a few seconds"));
            }
            Click::Passphrase | Click::Join(_) => self.join(matches!(click, Click::Join(true)), app, form, what),
            Click::Leave => {
                self.wifi_next = alloc::vec![Ask::Status];
                self.wifi_ask(Ask::Leave);
            }
            Click::Forget => match self.known.get(self.known_selected) {
                Some((name, _)) => {
                    self.forgetting = name.clone();
                    self.wifi_next = alloc::vec![Ask::Kept];
                    self.wifi_ask(Ask::Forget);
                }
                None => self.say(app, form, String::from("No network kept is chosen")),
            },
            Click::Interfaces | Click::Found | Click::Known | Click::Rules => {}
        }
    }

    /// `text` on the status line, and said.
    fn say(&mut self, app: &mut App, form: &mut Form, text: String) {
        if let Some(Widget::Label { text: line, .. }) = form.widgets.last_mut() {
            line.clone_from(&text);
        }
        app.say(&text);
        self.said = text;
    }

    /// Apply: the setting checked here, then asked of the service on
    /// trial - the Keep view, or why not.
    fn apply(&mut self, app: &mut App, form: &mut Form, what: &mut Vec<Part>) {
        let (Some(admin), Some(shown)) = (self.admin.as_ref(), self.shown.get(self.selected).copied()) else {
            return self.say(app, form, String::from(self.rights.read_only().unwrap_or("No such interface")));
        };
        let manual = if self.by_hand {
            match Manual::from_text(&self.fields[0], &self.fields[1], &self.fields[2], &self.fields[3]) {
                Ok(manual) => Some(manual),
                Err(problem) => {
                    let text = alloc::format!("Not applied: {}", problem.describe());
                    log!("network: {text}");
                    return self.say(app, form, text);
                }
            }
        } else {
            None
        };
        let asked = match manual {
            Some(manual) => alloc::format!(
                "{}/{} by hand, router {}, DNS {}",
                manual.address,
                manual.prefix,
                if manual.router == Ipv4::NONE { String::from("none") } else { alloc::format!("{}", manual.router) },
                if manual.name_server == Ipv4::NONE { String::from("none") } else { alloc::format!("{}", manual.name_server) }
            ),
            None => String::from("DHCP"),
        };
        match admin.set_address(shown.number as u8, manual, TRIAL_SECONDS) {
            Ok(()) => {
                log!("network: interface {} set to {asked}, on trial for {TRIAL_SECONDS} s", shown.number);
                self.trial = Some(Trial { on: shown.number, asked: alloc::format!("Interface {}: {asked}", shown.number), before: shown, wanted: manual, pinged: false });
                self.router_said = String::from("Looking at the new settings...");
                self.look();
                self.show(View::Confirm, app, form, what);
                self.check_router();
            }
            Err(error) => {
                // (TIMED_OUT: /etc/network not read yet, net-keep-1.)
                let text = alloc::format!("Not applied: {}", taaj::net::change_refusal(error));
                log!("network: {text}");
                self.say(app, form, text);
            }
        }
    }

    /// On trial, once the interface has a router: pinged, once, to say
    /// whether the new settings reach it.
    fn check_router(&mut self) {
        let Some(trial) = self.trial.as_mut() else { return };
        let Some(shown) = self.shown.get(trial.on).copied() else { return };
        // DHCP's: once its answer has come (a lease, or a new address).
        let settled = shown.manual || shown.lease.is_some() && shown.address != Ipv4::NONE;
        if trial.pinged || !settled || self.ping.is_some() {
            return;
        }
        if shown.router == Ipv4::NONE {
            trial.pinged = true;
            self.router_said = String::from("No router: this network alone is reached");
            return;
        }
        let Some(net) = self.net.as_ref() else { return };
        trial.pinged = true;
        match net.ping_start(shown.router, 1, PING_WAIT) {
            Ok(answer) => {
                self.ping = Some((answer, shown.router, taaj::ticks() + u64::from(PING_WAIT) + abi::TICKS_PER_SECOND));
                self.router_said = alloc::format!("Asking the router {} to answer...", shown.router);
            }
            Err(error) => self.router_said = alloc::format!("The router could not be asked: {}", error.describe()),
        }
    }

    /// Keep, or Go back now.
    fn confirm(&mut self, keep: bool, app: &mut App, form: &mut Form, what: &mut Vec<Part>) {
        let Some(trial) = self.trial.take() else { return };
        let Some(admin) = self.admin.as_ref() else { return };
        let text = match admin.confirm_address(trial.on as u8, keep) {
            // Across a boot too (net-keep-1).
            Ok(()) if keep => alloc::format!("Kept: {}; {}", trial.asked, self.keep_across(trial.on)),
            Ok(()) => alloc::format!("Gone back: interface {} as before", trial.before.row()),
            Err(error) => alloc::format!("{}: {}", if keep { "Not kept" } else { "Not undone" }, address_refusal(error)),
        };
        log!("network: {text}");
        self.look();
        self.show(View::Status, app, form, what);
        self.say(app, form, text);
    }

    /// Interface `on`'s setting, just kept, kept in /etc/network too
    /// (net-keep-1): the words for the status line.
    fn keep_across(&self, on: usize) -> String {
        let (Some(admin), Some(files)) = (self.admin.as_ref(), self.files) else {
            return String::from("until the machine restarts: no files for this page");
        };
        match taaj::net::keep_interface(admin, &taaj::files::Files::new(files), on as u8) {
            Ok(done) if done.routes.is_some() => String::from("also after a restart"),
            Ok(_) => String::from("DHCP's also after a restart"),
            Err(why) => alloc::format!("until the machine restarts: {}", why.describe()),
        }
    }

    /// The Wi-Fi join: the network chosen in the scan, with the
    /// passphrase typed (none for an open one).
    fn join(&mut self, keep: bool, app: &mut App, form: &mut Form, what: &mut Vec<Part>) {
        // One join at once: a second would give up the first's answer.
        if self.wifi.as_ref().is_some_and(|out| out.ask == Ask::Join) {
            let text = alloc::format!("Joining {}: wait for its answer", self.joining);
            return self.say(app, form, text);
        }
        let Some(found) = self.found.get(self.found_selected).cloned() else {
            return self.say(app, form, String::from("Scan, then choose a network"));
        };
        if !found.joinable() {
            return self.say(app, form, String::from("Enterprise networks: wifi enterprise or wifi password in a terminal"));
        }
        let mut request = [0u8; abi::MESSAGE_MAX as usize];
        let length = if found.open {
            protocols::wlan::JoinOpen { ssid: found.name.as_bytes(), keep: u8::from(keep) }.encode(&mut request)
        } else {
            let typed = core::str::from_utf8(&self.secret).unwrap_or("");
            if !net::page::passphrase_ok(typed) {
                return self.say(app, form, String::from("A passphrase is 8 to 63 letters, digits and signs"));
            }
            if keep {
                protocols::wlan::JoinKeep { ssid: found.name.as_bytes(), passphrase: &self.secret }.encode(&mut request)
            } else {
                protocols::wlan::Join { ssid: found.name.as_bytes(), passphrase: &self.secret }.encode(&mut request)
            }
        };
        let sent = length.and_then(|n| self.wlan.and_then(|wlan| ask(wlan, &request[..n])));
        // Wiped, sent or not: wlan has it now, or nobody does.
        wipe(&mut request);
        wipe(&mut self.secret);
        self.secret.clear();
        let Some(answer) = sent else {
            return self.say(app, form, String::from("wlan did not take the request"));
        };
        self.cancel_wifi();
        self.wifi = Some(Out { answer, ask: Ask::Join, until: taaj::ticks() + JOIN_WAIT });
        self.wifi_next = alloc::vec![Ask::Status, Ask::Kept];
        self.joining = found.name.clone();
        log!("wifi: joining {}{}", found.name, if keep { ", to be kept" } else { "" });
        self.remake(app, form, what, true);
        let text = alloc::format!("Joining {}{}", found.name, if found.open { ": an open network, nothing encrypted" } else { "" });
        self.say(app, form, text);
    }

    /// The request out to wlan given up.
    fn cancel_wifi(&mut self) {
        if let Some(out) = self.wifi.take() {
            let _ = taaj::close(out.answer);
        }
    }

    /// `ask` sent to wlan (one at a time: one out is given up).
    fn wifi_ask(&mut self, what: Ask) {
        let Some(wlan) = self.wlan else { return };
        let mut request = [0u8; 64];
        let (length, wait) = match what {
            Ask::Status => (protocols::wlan::Status.encode(&mut request), WLAN_WAIT),
            Ask::Scan => (protocols::wlan::Scan.encode(&mut request), SCAN_WAIT),
            Ask::Kept => (protocols::wlan::Kept.encode(&mut request), WLAN_WAIT),
            Ask::Leave => (protocols::wlan::Leave.encode(&mut request), WLAN_WAIT),
            Ask::Forget => (protocols::wlan::Forget { ssid: self.forgetting.as_bytes() }.encode(&mut request), WLAN_WAIT),
            Ask::Join => return,
        };
        self.cancel_wifi();
        if let Some(answer) = length.and_then(|n| ask(wlan, &request[..n])) {
            self.wifi = Some(Out { answer, ask: what, until: taaj::ticks() + wait });
        }
    }

    /// A key, if it is the passphrase field's: taken here, so the text
    /// is never the field's. Whether it was taken.
    pub(super) fn key(&mut self, key: Key, app: &mut App, form: &mut Form, what: &mut Vec<Part>) -> bool {
        let Some(at) = find(what, Click::Passphrase) else { return false };
        if form.focus() != Some(at) {
            return false;
        }
        match key {
            Key::Char(c) if (' '..='~').contains(&c) => {
                if self.secret.len() < PASSPHRASE_MAX {
                    self.secret.push(c as u8);
                }
            }
            Key::Backspace => {
                if let Some(last) = self.secret.last_mut() {
                    *last = 0;
                }
                self.secret.pop();
            }
            Key::Enter => {
                self.join(false, app, form, what);
                return true;
            }
            // Moving in it means nothing: it is typed at its end. A paste
            // (Ctrl+V) would put its text in the field in the open, past
            // the page: not taken.
            Key::Left | Key::Right | Key::Home | Key::End | Key::Delete | Key::Up | Key::Down | Key::Char(_) | Key::Control(b'v') => {}
            _ => return false,
        }
        if let Some(field) = form.field_mut(at) {
            field.set_text(&"*".repeat(self.secret.len()));
        }
        true
    }

    /// What has come, and what is due: answers taken, the interfaces
    /// looked at again. Whether the form changed.
    pub(super) fn turn(&mut self, app: &mut App, form: &mut Form, what: &mut Vec<Part>) -> bool {
        let mut changed = false;
        let now = taaj::ticks();
        if let Some((answer, router, due)) = self.ping {
            let reply = taken(answer);
            if reply.is_some() || now >= due {
                let _ = taaj::close(answer);
                self.ping = None;
                self.router_said = match reply.as_deref().map(Net::pong) {
                    Some(Ok(_)) => alloc::format!("The router {router} answered"),
                    Some(Err(error)) => alloc::format!("The router {router} did not answer ({}): keep only if sure", error.describe()),
                    None => alloc::format!("The router {router} did not answer: keep only if sure"),
                };
                log!("network: {}", self.router_said);
                app.say(&self.router_said.clone());
                changed = true;
            }
        }
        if let Some(out) = self.wifi.as_ref() {
            let (answer, asked, until) = (out.answer, out.ask, out.until);
            let reply = taken(answer);
            if reply.is_some() || now >= until {
                let _ = taaj::close(answer);
                self.wifi = None;
                self.wifi_answer(asked, reply.as_deref(), app);
                if let Some(next) = (!self.wifi_next.is_empty()).then(|| self.wifi_next.remove(0)) {
                    self.wifi_ask(next);
                }
                changed = true;
            }
        }
        if now >= self.next_look {
            let trial_before = self.trial.as_ref().and_then(|trial| self.shown.get(trial.on)).map(|shown| shown.trial_left);
            changed |= self.look();
            changed |= self.trial_turn(trial_before, app, form, what);
            if self.view == View::Firewall {
                let (rules, filtered) = (self.rules.clone(), self.filtered);
                self.look_at_rules(false);
                changed |= rules != self.rules || filtered != self.filtered;
            }
        }
        if changed {
            // The Addresses view keeps what is typed; the others show
            // what was looked at.
            if self.view != View::Addresses {
                self.remake(app, form, what, true);
            }
        }
        changed
    }

    /// On trial: the router checked once settled; the trial gone by
    /// itself - the service put back what was there.
    fn trial_turn(&mut self, left_before: Option<u16>, app: &mut App, form: &mut Form, what: &mut Vec<Part>) -> bool {
        let Some(on) = self.trial.as_ref().map(|trial| trial.on) else { return false };
        self.check_router();
        let left = self.shown.get(on).map_or(0, |shown| shown.trial_left);
        if left > 0 {
            return left_before != Some(left);
        }
        let Some(trial) = self.trial.take() else { return false };
        // Gone back (run out, or undone by another program: `route
        // address N undo`) - or kept by another (`route address N keep`):
        // told by what was asked, not by what was before (DHCP asked
        // again after a trial undone may give another address). A DHCP
        // trial from DHCP's cannot be told either way: said plainly.
        let text = match self.shown.get(on) {
            None => String::from("The interface on trial has gone"),
            Some(shown) => {
                let row = shown.row();
                let before = &trial.before;
                // What was asked, as the page sees it: the same as before
                // (asked again) cannot be told from gone back.
                let asked = |shown: &Shown, manual: &Manual| shown.manual && shown.address == manual.address && shown.prefix == manual.prefix && shown.router == manual.router && shown.name_server == manual.name_server;
                match trial.wanted {
                    None if !before.manual => alloc::format!("The trial ended: interface {row}"),
                    Some(manual) if asked(before, &manual) => alloc::format!("The trial ended: interface {row}"),
                    Some(manual) if asked(shown, &manual) => alloc::format!("Kept by another program: interface {row}"),
                    None if !shown.manual => alloc::format!("Kept by another program: interface {row}"),
                    _ => alloc::format!("Not kept in time: interface {row}"),
                }
            }
        };
        log!("network: {text}");
        self.show(View::Status, app, form, what);
        self.say(app, form, text);
        true
    }

    /// wlan's answer to `asked` (None: none came in time).
    fn wifi_answer(&mut self, asked: Ask, reply: Option<&[u8]>, app: &mut App) {
        let decoded = reply.and_then(protocols::wlan::Answer::decode);
        let Some(protocols::wlan::Answer { status, text }) = decoded else {
            self.said = String::from(if reply.is_none() { "No answer from wlan" } else { "wlan's answer was not one" });
            log!("wifi: {}", self.said);
            return;
        };
        match asked {
            Ask::Status => {
                self.wifi_line = String::from(text.lines().next().unwrap_or(""));
                log!("wifi: {}", self.wifi_line);
            }
            Ask::Scan if status == WLAN_OK => {
                self.found = net::page::scanned(text);
                self.found_selected = 0;
                let names: Vec<&str> = self.found.iter().map(|found| found.name.as_str()).collect();
                self.said = alloc::format!("{} network{} found", names.len(), if names.len() == 1 { "" } else { "s" });
                log!("wifi: {} networks: {}", names.len(), names.join(", "));
            }
            Ask::Kept => {
                let (line, known) = net::page::kept(text);
                self.kept_line = line;
                self.known = known;
                self.known_selected = self.known_selected.min(self.known.len().saturating_sub(1));
                let names: Vec<&str> = self.known.iter().map(|(name, _)| name.as_str()).collect();
                log!("wifi: kept: {}", if names.is_empty() { String::from("none") } else { names.join(", ") });
            }
            Ask::Join if status == WLAN_OK => {
                self.said = alloc::format!("Joined {}", self.joining);
                log!("wifi: joined {}", self.joining);
            }
            Ask::Join => {
                let why = text.lines().next().unwrap_or("");
                self.said = if status == WLAN_WRONG_KEY { alloc::format!("Not joined: the passphrase is probably wrong") } else { alloc::format!("Not joined: {why}") };
                log!("wifi: not joined {}: {why}", self.joining);
            }
            Ask::Leave => {
                self.said = String::from("Left the network");
                log!("wifi: left");
            }
            Ask::Forget if status == WLAN_OK => {
                self.said = alloc::format!("{} is no longer kept", self.forgetting);
                log!("wifi: forgot {}", self.forgetting);
            }
            Ask::Scan | Ask::Forget => {
                self.said = String::from(text.lines().next().unwrap_or("wlan refused"));
                log!("wifi: refused: {}", self.said);
            }
        }
        if matches!(asked, Ask::Scan | Ask::Join | Ask::Leave | Ask::Forget) {
            app.say(&self.said.clone());
        }
    }
}

/// Overwrites `bytes` (a passphrase, the request that carried it):
/// volatile, so the compiler does not drop the writes as dead - the
/// buffer is not read again (as `taaj::hold`'s).
fn wipe(bytes: &mut [u8]) {
    for byte in bytes.iter_mut() {
        // SAFETY: a plain write through a valid &mut u8.
        unsafe { core::ptr::write_volatile(byte, 0) };
    }
}
