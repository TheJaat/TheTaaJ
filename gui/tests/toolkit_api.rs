//! The toolkit's stable interface, held to its lock (K275).
//!
//! An application is built against `gui::widgets`, part of
//! `gui::toolkit`, `gui::text::Key` and `taaj::app` (docs/app-guide.md).
//! What it may rely on is written out in `gui/toolkit.lock`, one line an
//! item, under the toolkit's version (`gui::toolkit::VERSION`) - as the
//! protocols' layouts are in `idl/abi.lock` under theirs (entries 303,
//! 304). This test reads the sources and fails when the interface and
//! the lock differ:
//!
//! - an item **added** needs the minor version raised;
//! - an item **taken away or changed** - a function's arguments, a
//!   field's type, an enum's variants - needs the major version raised:
//!   an application built for the old one may no longer build;
//! - either way the lock is then written again, by
//!   `TOOLKIT_LOCK=write cargo test --test toolkit_api` in `gui/`, which
//!   refuses a version that does not match the change.
//!
//! The sources are read as text, not compiled: what is compared is what
//! a person reads in them - each public item's signature, whitespace
//! made single spaces, comments left out.

use std::collections::BTreeSet;

/// Which items of a file are the stable interface.
enum Part {
    /// Every public item.
    All,
    /// Every public item but these (by name; "X.*" an impl's methods and
    /// a struct's fields, "X.fields" a struct's fields only, "X::f" one
    /// method of X): the window server's own drawing, and the theme's
    /// raw colours and its constructors but `of` - the window server's
    /// names, free to change. What an application asks the theme is a
    /// `Role` (`Theme::role`) or a `Metric` (k275-theme-1).
    Except(&'static [&'static str]),
    /// Only these.
    Only(&'static [&'static str]),
}

/// The files, by the module an application names them by.
const FILES: [(&str, &str, Part); 18] = [
    ("widgets", include_str!("../src/widgets.rs"), Part::All),
    // The elements of toolkit 3.3 (widgets-1): files of their own,
    // re-exported as gui::widgets.
    ("widgets", include_str!("../src/widgets/combo.rs"), Part::All),
    ("widgets", include_str!("../src/widgets/radio.rs"), Part::All),
    ("widgets", include_str!("../src/widgets/tabs.rs"), Part::All),
    ("widgets", include_str!("../src/widgets/check.rs"), Part::All),
    ("widgets", include_str!("../src/widgets/textarea.rs"), Part::All),
    ("widgets", include_str!("../src/widgets/scroll.rs"), Part::All),
    ("widgets", include_str!("../src/widgets/split.rs"), Part::All),
    ("widgets", include_str!("../src/widgets/progress.rs"), Part::All),
    ("widgets", include_str!("../src/widgets/slider.rs"), Part::All),
    ("widgets", include_str!("../src/widgets/spin.rs"), Part::All),
    ("widgets", include_str!("../src/widgets/toolbar.rs"), Part::All),
    ("widgets", include_str!("../src/widgets/date.rs"), Part::All),
    ("widgets", include_str!("../src/widgets/colour.rs"), Part::All),
    (
        "toolkit",
        include_str!("../src/toolkit.rs"),
        Part::Except(&["Theme.fields", "Theme::new", "Theme::light", "Theme::high_contrast", "Theme::chosen", "Theme::chosen_accented", "Theme::accented", "draw_grip", "grip_colour", "draw_notice_box"]),
    ),
    ("text", include_str!("../src/text.rs"), Part::Only(&["Key"])),
    ("app", include_str!("../../user/src/app.rs"), Part::All),
    // Translations (K307, i18n-1; toolkit 3.5): gui::intl, the macros and
    // lookups an app translates with.
    ("intl", include_str!("../../intl/src/lib.rs"), Part::All),
];

const LOCK: &str = include_str!("../toolkit.lock");

/// `source` without its comments, strings' and characters' contents
/// blanked, so that a brace in either is not counted. Lines kept.
fn code_of(source: &str) -> String {
    let chars: Vec<char> = source.chars().collect();
    let mut out = String::with_capacity(source.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if c == '/' && next == Some('/') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '"' {
            out.push('"');
            i += 1;
            while i < chars.len() && chars[i] != '"' {
                if chars[i] == '\\' {
                    i += 1;
                }
                if chars.get(i) == Some(&'\n') {
                    out.push('\n');
                }
                i += 1;
            }
            out.push('"');
            i += 1;
            continue;
        }
        // A character ('x', '\n', '\u{1F}') - not a lifetime ('a).
        if c == '\'' {
            let end = if next == Some('\\') { chars[i + 2..].iter().position(|&c| c == '\'').map(|p| i + 2 + p) } else { (chars.get(i + 2) == Some(&'\'')).then_some(i + 2) };
            if let Some(end) = end {
                out.push_str("' '");
                i = end + 1;
                continue;
            }
        }
        out.push(c);
        i += 1;
    }
    out
}

fn squeeze(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").replace("( ", "(").replace(" )", ")").replace(",)", ")").replace(", }", " }")
}

/// The name an item line declares: "fn new" -> "new", "struct List" ->
/// "List", "Theme.border" -> "Theme.*" when the owner is excluded whole.
fn name_of(item: &str) -> String {
    let words: Vec<&str> = item.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.' || c == ':')).filter(|w| !w.is_empty()).collect();
    for pair in words.windows(2) {
        if ["fn", "struct", "enum", "const", "static", "type", "trait"].contains(&pair[0]) {
            return pair[1].to_string();
        }
    }
    words.first().map(|w| w.to_string()).unwrap_or_default()
}

/// The public interface of one file: a line an item.
fn interface(module: &str, source: &str, part: &Part) -> BTreeSet<String> {
    // The tests at the end of a file are not its interface.
    let source = source.split("#[cfg(test)]").next().unwrap_or(source);
    let code = code_of(source);
    let mut items = BTreeSet::new();
    let mut depth = 0usize;
    // What the block at depth 1 is: an impl's type, a pub struct's or
    // enum's name - or nothing to look into.
    let mut owner: Option<(String, &str)> = None;
    let mut pending = String::new();
    // `#[non_exhaustive]` just above a top-level item: part of its line
    // in the lock (k275-theme-1), so taking it away is a change.
    // Only the exact attribute counts: `#[cfg_attr(X, non_exhaustive)]`
    // is non-exhaustive only sometimes, so the enum is taken as
    // exhaustive (the safe side: a variant added needs the major). The
    // mark lasts over doc comments, blank lines and other attributes -
    // one written over several lines too (`attribute` gathers it) - and
    // ends at the next item.
    let mut non_exhaustive = false;
    let mut attribute = String::new();
    let mut finish = |pending: &mut String, owner: &Option<(String, &str)>, field: bool| {
        let mut signature = pending.clone();
        pending.clear();
        if field {
            signature = signature.trim_end_matches(',').to_string();
        } else {
            signature = signature.split('{').next().unwrap_or("").to_string();
            // A constant's value is not its interface; its type is.
            signature = signature.split(" = ").next().unwrap_or("").trim_end_matches(';').to_string();
        }
        let signature = squeeze(&signature);
        let item = match owner {
            Some((name, "impl")) => format!("{name}::{signature}"),
            Some((name, _)) => format!("{name}.{signature}"),
            None => signature.clone(),
        };
        let name = name_of(&item);
        let owner_all = owner.as_ref().map(|(n, _)| format!("{n}.*"));
        // "Theme::new" for a method, "Theme.fields" for every field.
        let owner_one = owner.as_ref().map(|(n, kind)| if *kind == "impl" { format!("{n}::{name}") } else { format!("{n}.fields") });
        let wanted = match part {
            Part::All => true,
            Part::Except(names) => {
                !names.contains(&name.as_str()) && !owner_all.as_ref().is_some_and(|o| names.contains(&o.as_str())) && !owner_one.as_ref().is_some_and(|o| names.contains(&o.as_str()))
            }
            Part::Only(names) => names.contains(&name.as_str()) || owner.as_ref().is_some_and(|(o, _)| names.contains(&o.as_str())),
        };
        if wanted {
            items.insert(format!("{module}: {item}"));
        }
    };
    for line in code.lines() {
        let trimmed = line.trim();
        let opens = line.matches('{').count();
        let closes = line.matches('}').count();
        let was = depth;
        let inner = was == 1 && owner.is_some();
        // A field or a variant: a struct's or an enum's, not an impl's
        // methods, whose signatures end at their bodies as items' do.
        let field = inner && !matches!(owner, Some((_, "impl")));
        // The block's end, after a last variant with no comma.
        if field && !pending.is_empty() && trimmed.starts_with('}') {
            finish(&mut pending, &owner, true);
        } else if !pending.is_empty() {
            pending.push(' ');
            pending.push_str(trimmed);
        } else if (was == 0 && trimmed.starts_with("pub ") && !trimmed.starts_with("pub mod") && !trimmed.starts_with("pub use"))
            || (inner && matches!(owner, Some((_, "impl"))) && trimmed.starts_with("pub fn"))
            || (inner && matches!(owner, Some((_, "struct"))) && trimmed.starts_with("pub "))
            || (inner && matches!(owner, Some((_, "enum"))) && trimmed.chars().next().is_some_and(|c| c.is_ascii_uppercase()))
        {
            pending = trimmed.to_string();
            if was == 0 && non_exhaustive {
                pending = format!("#[non_exhaustive] {pending}");
            }
        }
        if was == 0 {
            let open = |text: &str| text.matches('[').count() > text.matches(']').count();
            if !attribute.is_empty() || trimmed.starts_with("#[") {
                attribute.push_str(trimmed);
                if !open(&attribute) {
                    let whole: String = attribute.chars().filter(|c| !c.is_whitespace()).collect();
                    non_exhaustive |= whole == "#[non_exhaustive]";
                    attribute.clear();
                }
            } else if !trimmed.is_empty() && !trimmed.starts_with("//") && !trimmed.starts_with("/*") && !trimmed.starts_with('*') {
                non_exhaustive = false;
            }
        }
        depth = (depth + opens).saturating_sub(closes);
        if !pending.is_empty() {
            let done = if field { depth <= 1 && pending.ends_with(',') } else { pending.contains('{') || pending.ends_with(';') };
            if done {
                finish(&mut pending, &if inner { owner.clone() } else { None }, field);
            }
        }
        if was == 0 && depth == 1 {
            owner = block_owner(trimmed, part);
        }
        if depth == 0 {
            owner = None;
        }
    }
    items
}

/// What a block opened at the top level is, if its insides are part of
/// the interface: an inherent impl's methods, a pub struct's fields, a
/// pub enum's variants. A trait's impl is kept as its line.
fn block_owner(line: &str, _part: &Part) -> Option<(String, &'static str)> {
    let words: Vec<&str> = line.split(|c: char| c.is_whitespace() || c == '{').filter(|w| !w.is_empty()).collect();
    match words.as_slice() {
        ["impl", rest @ ..] if !rest.contains(&"for") => {
            let ty = rest.last()?;
            Some((ty.split('<').next()?.to_string(), "impl"))
        }
        ["pub", "struct", name, ..] => Some((name.split('<').next()?.to_string(), "struct")),
        ["pub", "enum", name, ..] => Some((name.split('<').next()?.to_string(), "enum")),
        _ => None,
    }
}

fn current() -> BTreeSet<String> {
    FILES.iter().flat_map(|(module, source, part)| interface(module, source, part)).collect()
}

/// The lock: its version and its items.
fn parse_lock(text: &str) -> ((u16, u16), BTreeSet<String>) {
    let mut lines = text.lines().filter(|l| !l.trim().is_empty() && !l.starts_with('#'));
    let version = lines.next().and_then(|l| l.strip_prefix("version ")).and_then(|v| v.split_once('.')).map(|(a, b)| (a.parse().unwrap(), b.parse().unwrap())).expect("the lock starts with \"version MAJOR.MINOR\"");
    (version, lines.map(str::to_string).collect())
}

/// Of the items `added`, the variants added to an enum that both sides
/// have and that is not `#[non_exhaustive]` (k275-theme-1): an addition
/// that breaks a program's `match` with no `_` arm, so a major change
/// (the guide's table; 2.0's `AppEvent::Chosen` was raised so by hand).
fn exhaustive_variants<'a>(old: &BTreeSet<String>, new: &BTreeSet<String>, added: &[&'a String]) -> Vec<&'a String> {
    added
        .iter()
        .copied()
        .filter(|item| {
            let Some((module, rest)) = item.split_once(": ") else { return false };
            let Some((owner, _)) = rest.split_once('.') else { return false };
            // Only "Enum.Variant": an impl's method "Owner::pub fn ..."
            // has no plain name before a '.', and a struct's field
            // ("Owner.pub name: T") has no `pub enum Owner` below.
            if !owner.chars().all(|c| c.is_alphanumeric() || c == '_') {
                return false;
            }
            let plain = format!("{module}: pub enum {owner}");
            old.contains(&plain) && new.contains(&plain)
        })
        .collect()
}

/// Whether going from `old` to `new` items is allowed by the versions:
/// the error says what must change.
fn bump_allowed(old: &BTreeSet<String>, new: &BTreeSet<String>, from: (u16, u16), to: (u16, u16)) -> Result<(), String> {
    let gone: Vec<&String> = old.difference(new).collect();
    let added: Vec<&String> = new.difference(old).collect();
    if !gone.is_empty() {
        if to.0 <= from.0 {
            return Err(format!("taken away or changed - the major version must go up (now {}.{}):\n  {}", to.0, to.1, gone.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("\n  ")));
        }
    } else if !added.is_empty() {
        let breaking = exhaustive_variants(old, new, &added);
        if !breaking.is_empty() && to.0 <= from.0 {
            return Err(format!(
                "a variant added to an enum without #[non_exhaustive] - a program's match on it no longer covers it, so the major version must go up (now {}.{}):\n  {}",
                to.0,
                to.1,
                breaking.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("\n  ")
            ));
        }
        if to <= from {
            return Err(format!("added - the minor version must go up (now {}.{}):\n  {}", to.0, to.1, added.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("\n  ")));
        }
    } else if to != from {
        return Err(format!("the version is {}.{} but the lock's {}.{}, and nothing changed", to.0, to.1, from.0, from.1));
    }
    Ok(())
}

#[test]
fn the_toolkit_is_as_its_lock_says() {
    let version = gui::toolkit::VERSION;
    let items = current();
    let (locked_version, locked) = parse_lock(LOCK);
    if std::env::var("TOOLKIT_LOCK").as_deref() == Ok("write") {
        // The first lock (an empty one) takes the interface as it is.
        if let Err(why) = bump_allowed(&locked, &items, locked_version, version).or_else(|why| if locked.is_empty() { Ok(()) } else { Err(why) }) {
            panic!("the lock is not written: {why}");
        }
        let mut text = String::from("# The toolkit's stable interface (K275): gui/tests/toolkit_api.rs. Written by\n# TOOLKIT_LOCK=write cargo test --test toolkit_api - never by hand.\n");
        text.push_str(&format!("version {}.{}\n", version.0, version.1));
        for item in &items {
            text.push_str(item);
            text.push('\n');
        }
        std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/toolkit.lock"), text).unwrap();
        return;
    }
    if items != locked || version != locked_version {
        let why = bump_allowed(&locked, &items, locked_version, version).err().unwrap_or_else(|| "the version was raised as it should be".into());
        panic!("the toolkit's interface is not its lock's: {why}\nThen: TOOLKIT_LOCK=write cargo test --test toolkit_api (in gui/), and say so in docs/app-guide.md's history.");
    }
}

/// Every file of `gui/src/widgets/` (widgets-1) is in FILES: one left
/// out would be public, and unlocked.
#[test]
fn every_widgets_file_is_read() {
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let listed = include_str!("toolkit_api.rs");
    let mut count = 0;
    for entry in std::fs::read_dir(here.join("src/widgets")).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        if name.ends_with(".rs") {
            count += 1;
            let wanted = format!("include_str!(\"../src/widgets/{name}\")");
            assert!(listed.contains(&wanted), "gui/src/widgets/{name} is not in FILES: its interface would not be locked");
        }
    }
    assert!(count >= 1);
}

#[test]
fn the_interface_is_read_whole() {
    let items = current();
    // Some of each kind, as they are written.
    for wanted in [
        "widgets: pub fn column(area: Rect, sizes: &[Size], gap: u32) -> Vec<Rect>",
        "widgets: Form::pub fn new(widgets: Vec<Widget>) -> Form",
        "widgets: Form.pub widgets: Vec<Widget>",
        "text: Key.Char(char)",
        "app: AppEvent.Pointer { x: i32, y: i32, buttons: u8 }",
        "app: App::pub fn next(&mut self) -> AppEvent",
        "toolkit: pub struct Theme",
        // The theme's stable part (k275-theme-1): roles and metrics, by
        // number, and what asks for them.
        "toolkit: #[non_exhaustive] pub enum Role",
        "toolkit: Role.Window = 0",
        "toolkit: Role.Focus = 7",
        "toolkit: #[non_exhaustive] pub enum Metric",
        "toolkit: Theme::pub fn role(&self, role: Role) -> u32",
        "toolkit: Theme::pub fn metric(&self, metric: Metric) -> u32",
        "toolkit: Theme::pub fn of(format: Format, looks: Looks) -> Theme",
        // toolkit 3.3 (widgets-1): the elements' own files, and what
        // the form and the App gained.
        "widgets: ComboBox::pub fn new(rect: Rect, items: &[&str]) -> ComboBox",
        "widgets: #[non_exhaustive] pub enum Control",
        "widgets: Form::pub fn add(&mut self, control: Control) -> usize",
        "app: App.pub control: bool",
        "app: App::pub fn handle(&mut self, form: &mut Form, event: &AppEvent) -> FormEvent",
    ] {
        assert!(items.contains(wanted), "{wanted} is not read; read: {items:#?}");
    }
    // What is left out.
    assert!(!items.iter().any(|i| i.contains("draw_frame") || i.contains("Theme.pub border")), "the server's own drawing and the theme's colours are not stable");
    assert!(!items.iter().any(|i| i.contains("Theme::pub fn new") || i.contains("Theme::pub fn light") || i.contains("Theme::pub fn chosen")), "the theme's other constructors are not stable");
    assert!(items.contains("widgets: List::pub fn new(rect: Rect) -> List"), "another type's `new` is not left out with the theme's");
    assert!(!items.iter().any(|i| i.contains("enum State")), "only Key of gui::text");
    assert!(!items.iter().any(|i| i.contains("read_last")), "private fields are not the interface");
}

#[test]
fn a_change_needs_its_version() {
    let set = |items: &[&str]| items.iter().map(|s| s.to_string()).collect::<BTreeSet<String>>();
    let old = set(&["a: fn f()", "a: fn g()"]);
    // Nothing changed: the same version.
    assert!(bump_allowed(&old, &old, (1, 0), (1, 0)).is_ok());
    assert!(bump_allowed(&old, &old, (1, 0), (1, 1)).is_err());
    // Added: a minor version.
    let more = set(&["a: fn f()", "a: fn g()", "a: fn h()"]);
    assert!(bump_allowed(&old, &more, (1, 0), (1, 0)).is_err());
    assert!(bump_allowed(&old, &more, (1, 0), (1, 1)).is_ok());
    // Changed or taken away: a major one.
    let changed = set(&["a: fn f(x: u32)", "a: fn g()"]);
    assert!(bump_allowed(&old, &changed, (1, 0), (1, 1)).is_err());
    assert!(bump_allowed(&old, &changed, (1, 0), (2, 0)).is_ok());
    // A variant added to an exhaustive enum: a major one (k275-theme-1);
    // to a #[non_exhaustive] one, or a new enum's, a minor one.
    let e = set(&["a: pub enum E", "a: E.One"]);
    let e_more = set(&["a: pub enum E", "a: E.One", "a: E.Two"]);
    assert!(bump_allowed(&e, &e_more, (1, 0), (1, 1)).unwrap_err().contains("non_exhaustive"));
    assert!(bump_allowed(&e, &e_more, (1, 0), (2, 0)).is_ok());
    let n = set(&["a: #[non_exhaustive] pub enum E", "a: E.One = 0"]);
    let n_more = set(&["a: #[non_exhaustive] pub enum E", "a: E.One = 0", "a: E.Two = 1"]);
    assert!(bump_allowed(&n, &n_more, (1, 0), (1, 1)).is_ok());
    assert!(bump_allowed(&old, &set(&["a: fn f()", "a: fn g()", "a: pub enum F", "a: F.One"]), (1, 0), (1, 1)).is_ok());
    // A field added to a struct is not a variant.
    let st = set(&["a: pub struct S", "a: S.pub x: u32"]);
    assert!(bump_allowed(&st, &set(&["a: pub struct S", "a: S.pub x: u32", "a: S.pub y: u32"]), (1, 0), (1, 1)).is_ok());
    // A role renumbered, or #[non_exhaustive] taken away: changes.
    assert!(bump_allowed(&n, &set(&["a: #[non_exhaustive] pub enum E", "a: E.One = 1"]), (1, 0), (1, 1)).is_err());
    assert!(bump_allowed(&n, &set(&["a: pub enum E", "a: E.One = 0"]), (1, 0), (1, 1)).is_err());
}

#[test]
fn non_exhaustive_is_read_with_its_enum() {
    let source = "#[non_exhaustive]\n#[derive(Clone, Copy)]\npub enum R {\n    /// A.\n    A = 0,\n    B = 1,\n}\n\n#[derive(Clone)]\npub enum P {\n    X,\n}\npub fn after() {}\n";
    let items = interface("m", source, &Part::All);
    let want: BTreeSet<String> = ["m: #[non_exhaustive] pub enum R", "m: R.A = 0", "m: R.B = 1", "m: pub enum P", "m: P.X", "m: pub fn after()"].iter().map(|s| s.to_string()).collect();
    assert_eq!(items, want);
    // An item right after a non_exhaustive one's end, no line between:
    // not marked.
    let source = "#[non_exhaustive]\npub enum R {\n    A = 0,\n}\npub enum P {\n    X,\n}\n";
    let items = interface("m", source, &Part::All);
    assert!(items.contains("m: pub enum P"), "{items:?}");
    // The mark kept over a doc comment (here as written, before
    // code_of; and a block comment's lines) and over a derive written
    // on several lines, before or after it.
    for source in [
        "#[non_exhaustive]\n/// What R is.\n/// More.\npub enum R {\n    A = 0,\n}\n",
        "#[non_exhaustive]\n/** What R is.\n * More.\n */\npub enum R {\n    A = 0,\n}\n",
        "#[non_exhaustive]\n#[derive(\n    Clone,\n    Copy,\n)]\npub enum R {\n    A = 0,\n}\n",
        "#[derive(\n    Clone,\n)]\n#[non_exhaustive]\n\npub enum R {\n    A = 0,\n}\n",
        "#[ non_exhaustive ]\npub enum R {\n    A = 0,\n}\n",
    ] {
        let items = interface("m", source, &Part::All);
        assert!(items.contains("m: #[non_exhaustive] pub enum R"), "{source:?}: {items:?}");
    }
    // Non-exhaustive only under a cfg, or a word inside another
    // attribute: taken as exhaustive.
    for source in [
        "#[cfg_attr(feature = \"x\", non_exhaustive)]\npub enum R {\n    A = 0,\n}\n",
        "#[cfg_attr(\n    not(test),\n    non_exhaustive\n)]\npub enum R {\n    A = 0,\n}\n",
        "#[doc = \"non_exhaustive\"]\npub enum R {\n    A = 0,\n}\n",
    ] {
        let items = interface("m", source, &Part::All);
        assert!(items.contains("m: pub enum R"), "{source:?}: {items:?}");
        let more = |items: &BTreeSet<String>| {
            let mut more = items.clone();
            more.insert("m: R.B = 1".into());
            more
        };
        assert!(bump_allowed(&items, &more(&items), (1, 0), (1, 1)).is_err(), "{source:?}: a variant added under a minor");
    }
}

#[test]
fn braces_in_strings_and_characters_are_not_counted() {
    let source = "pub fn a() -> u8 {\n    let s = \"{\";\n    let c = '{';\n    let l: &'static str = \"}\";\n    0\n}\npub fn b<'a>(x: &'a str) {}\n";
    let items = interface("m", source, &Part::All);
    assert_eq!(items, ["m: pub fn a() -> u8", "m: pub fn b<'a>(x: &'a str)"].iter().map(|s| s.to_string()).collect());
}
