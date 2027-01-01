use super::*;
use crate::Need;

fn v(major: u32, minor: u32, patch: u32) -> Version {
    Version { major, minor, patch }
}

fn listed(name: &str, version: Version, size: u64, needs: &[&str]) -> Listed {
    Listed { name: String::from(name), version, size, sha256: [1; 32], needs: needs.iter().map(|n| Need { name: String::from(*n), least: None }).collect() }
}

fn described(name: &str, version: Version, category: Option<&str>, summary: &str, uses: &[&'static str]) -> Described {
    Described { name: String::from(name), version, category: category.map(String::from), summary: String::from(summary), description: alloc::vec![String::from("More about it.")], uses: uses.to_vec(), carries: Vec::new() }
}

fn installed(name: &str, version: Version, uses: Option<&[&'static str]>) -> Installed {
    Installed { name: String::from(name), version, summary: String::from("header words"), checked: uses.map(|uses| Checked::System { signer: [2; 32], uses: uses.to_vec(), refused: false, carries: Vec::new() }) }
}

/// hello (accessories, needs base), notes 1.1.0 (office; 1.0.0 in use,
/// the new one gains net), base (other), games' chess; and, installed
/// only, old-tool.
fn catalog() -> Catalog {
    let index = Index {
        repository: String::from("test"),
        sequence: 2,
        expires: 1_800_000_000,
        packages: alloc::vec![
            listed("hello", v(2, 0, 0), 12_345, &["base"]),
            listed("base", v(1, 0, 0), 900, &[]),
            listed("notes", v(1, 1, 0), 2_500_000, &[]),
            listed("chess", v(3, 0, 0), 40_000, &[]),
        ],
    };
    let details = Details {
        repository: String::from("test"),
        index: [9; 32],
        packages: alloc::vec![
            described("hello", v(2, 0, 0), Some("accessories"), "Says hello", &["files.look", "windows"]),
            described("base", v(1, 0, 0), None, "The base", &[]),
            described("notes", v(1, 1, 0), Some("office"), "Keeps notes", &["files", "net", "windows"]),
            described("chess", v(3, 0, 0), Some("games"), "Plays chess against you", &["windows"]),
        ],
    };
    Catalog {
        kept: Some(Kept { index, digest: [9; 32], signer: [7; 32], release: false, expired: false }),
        details: Descriptions::Good(details),
        installed: alloc::vec![installed("notes", v(1, 0, 0), Some(&["files", "windows"])), installed("old-tool", v(0, 1, 0), None)],
        set_kept: false,
        admin: true,
    }
}

fn names(programs: &[Program]) -> Vec<String> {
    programs.iter().map(|p| String::from(p.name)).collect()
}

#[test]
fn programs_and_categories() {
    let c = catalog();
    assert_eq!(names(&c.programs()), ["base", "chess", "hello", "notes", "old-tool"]);
    assert_eq!(c.categories(), alloc::vec![("accessories", "Accessories", 1), ("office", "Office", 1), ("games", "Games and demos", 1), ("other", "Other", 2)]);
    assert_eq!(names(&c.in_category("other")), ["base", "old-tool"]);
    assert_eq!(names(&c.installed()), ["notes", "old-tool"]);
    assert_eq!(title("media"), "Sound and video");
    assert_eq!(title("weather"), "Other");
    // Every category the details know has a title, and the menu's words.
    for word in crate::details::CATEGORIES {
        assert_ne!(title(word), "Other", "{word}");
    }
}

#[test]
fn search_ranks_names_first() {
    let c = catalog();
    assert_eq!(names(&c.search("NOTES")), ["notes"]);
    assert_eq!(names(&c.search("o")), ["old-tool", "hello", "notes", "base", "chess"]);
    // A start ranks before inside, inside before the words.
    assert_eq!(names(&c.search("ch")), ["chess"]);
    assert_eq!(names(&c.search("against")), ["chess"], "a summary's words");
    assert_eq!(names(&c.search("more about")).len(), 4, "the descriptions' words");
    assert_eq!(names(&c.search("  ")).len(), 5, "nothing typed: everything");
    assert!(c.search("zzz").is_empty());
    assert_eq!(names(&c.search("e")), ["base", "chess", "hello", "notes", "old-tool"]);
    assert_eq!(names(&c.search("tool")), ["old-tool"]);
    assert_eq!(names(&c.search("not")), ["notes"]);
}

#[test]
fn rows() {
    let c = catalog();
    let row = |name| Catalog::row(&c.program(name).unwrap());
    assert_eq!(row("hello"), "hello 2.0.0: \u{201c}Says hello\u{201d}");
    assert_eq!(row("notes"), "notes 1.0.0 (update available): \u{201c}Keeps notes\u{201d}");
    assert_eq!(row("old-tool"), "old-tool 0.1.0 (installed): \u{201c}header words\u{201d}");
}

#[test]
fn updates_say_what_they_gain() {
    let mut c = catalog();
    assert_eq!(c.updates(), alloc::vec![Update { name: String::from("notes"), from: v(1, 0, 0), to: v(1, 1, 0), gains: Some(alloc::vec!["net"]) }]);
    // The one in use not checked yet: not known.
    c.installed[0].checked = None;
    assert_eq!(c.updates()[0].gains, None);
    // Not described: not known either.
    c.installed[0].checked = Some(Checked::System { signer: [2; 32], uses: alloc::vec!["windows"], refused: false, carries: Vec::new() });
    c.details = Descriptions::None;
    assert_eq!(c.updates()[0].gains, None);
    c.kept = None;
    assert!(c.updates().is_empty());
}

#[test]
fn what_an_install_brings_and_why_not() {
    let mut c = catalog();
    assert_eq!(c.brings("hello").map(|b| b.iter().map(|l| l.name.clone()).collect::<Vec<_>>()), Ok(alloc::vec![String::from("base")]));
    assert_eq!(c.refusal(&[String::from("hello")], false), None);
    assert_eq!(c.refusal(&[String::from("nope")], false), Some(String::from("nope is not in test's index")));
    // A need not described refuses the install: its permissions could not be shown.
    if let Descriptions::Good(d) = &mut c.details {
        d.packages.retain(|p| p.name != "base");
    }
    assert_eq!(c.refusal(&[String::from("hello")], false), Some(String::from("The repository has not described base 1.0.0: install it with pkg fetch at the shell")));
    let mut expired = catalog();
    expired.kept.as_mut().unwrap().expired = true;
    assert_eq!(expired.refusal(&[String::from("hello")], false), Some(String::from("The list of programs is out of date: Refresh")));
    assert!(expired.state().contains("out of date"));
    let mut user = catalog();
    user.admin = false;
    assert_eq!(user.refusal(&[String::from("hello")], false), Some(String::from("Only an administrator can install, update or remove programs")));
    let mut refused = catalog();
    refused.details = Descriptions::Refused(String::from("the details of another index"));
    assert!(refused.refusal(&[String::from("hello")], false).unwrap().contains("another index"));
    assert!(refused.state().contains("its descriptions not taken: the details of another index"));
    let mut none = catalog();
    none.kept = None;
    assert_eq!(none.refusal(&[String::from("hello")], false), Some(String::from("There is no list of programs yet: Refresh")));
    assert_eq!(none.state(), "No list of programs has been taken yet");
    assert!(none.brings("hello").is_err());
    // Offline, nothing listed: the installed are still there.
    assert_eq!(names(&none.installed()), ["notes", "old-tool"]);
}

#[test]
fn pages_put_the_permissions_first_and_apart() {
    let c = catalog();
    let page = c.page("hello");
    assert_eq!(page[0], Line::Heading(String::from("hello")));
    assert_eq!(page[1], Line::Fact(String::from("Version 2.0.0, 12.3 KB to download")));
    assert_eq!(page[2], Line::Fact(String::from("Category: Accessories")));
    assert!(matches!(&page[3], Line::Fact(from) if from.starts_with("From the repository test, signed by a key this computer trusts for its own programs (0707")));
    let may = page.iter().position(|l| *l == Line::Heading(String::from("What it may use"))).unwrap();
    let theirs = page.iter().position(|l| matches!(l, Line::Theirs(_))).unwrap();
    assert!(may < theirs, "the permissions before the repository's words");
    assert!(page.contains(&Line::May(grants::words("files.look").unwrap())));
    assert!(page.contains(&Line::May("Can open windows")));
    // What comes with it, with its own permissions.
    let with = page.iter().position(|l| *l == Line::Heading(String::from("Also installed with it"))).unwrap();
    assert_eq!(page[with + 1], Line::Fact(String::from("base 1.0.0, 900 bytes")));
    assert_eq!(page[with + 2], Line::May(grants::NOTHING));
    assert!(with < theirs);
    // An update: what the new version gains, then its permissions.
    let notes = c.page("notes");
    assert!(notes.contains(&Line::Fact(String::from("Version 1.0.0 installed; 1.1.0 available, 2.5 MB to download"))));
    assert!(notes.contains(&Line::Fact(String::from("The new version may also: Can use the network and the internet"))));
    assert!(notes.contains(&Line::May("Can use the network and the internet")));
    // Installed only, not checked: nothing claimed.
    let old = c.page("old-tool");
    assert!(old.contains(&Line::Fact(String::from("Not checked yet"))));
    assert!(!old.iter().any(|l| matches!(l, Line::May(_))));
    assert!(c.page("nope").is_empty());
    // Installed and checked: its own manifest, not the repository's.
    let mut checked = catalog();
    checked.installed.push(installed("chess", v(3, 0, 0), Some(&["net"])));
    let chess = checked.page("chess");
    assert!(chess.contains(&Line::May("Can use the network and the internet")));
    assert!(!chess.contains(&Line::May("Can open windows")), "the repository's words are not the installed package's");
    checked.installed.last_mut().unwrap().checked = Some(Checked::Not(String::from("signed by a key not trusted")));
    assert!(checked.page("chess").contains(&Line::Fact(String::from("Not signed by a key this computer trusts for its own programs (signed by a key not trusted)"))));
    // The release key, said only when it is one.
    let mut release = catalog();
    release.kept.as_mut().unwrap().release = true;
    assert!(matches!(&release.page("hello")[3], Line::Fact(from) if from.contains("TheTaaJ's release key")));
}

#[test]
fn dates_and_sizes() {
    assert_eq!(date(0), "1970-01-01");
    assert_eq!(date(951_782_400), "2000-02-29");
    assert_eq!(date(1_798_761_600), "2027-01-01");
    assert_eq!(date(1_800_000_000), "2027-01-15");
    assert_eq!(date(4_107_542_399), "2100-02-28");
    assert_eq!(size(999), "999 bytes");
    assert_eq!(size(1000), "1.0 KB");
    assert_eq!(size(12_345), "12.3 KB");
    assert_eq!(size(2_500_000), "2.5 MB");
}

#[test]
fn what_files_carry_is_shown_and_gained() {
    let mut c = catalog();
    if let Descriptions::Good(d) = &mut c.details {
        d.packages[1].carries = alloc::vec!["libraries"];
        d.packages[2].carries = alloc::vec!["menu"];
    }
    // base asks for no names, but carries libraries: not "asks for nothing".
    let page = c.page("base");
    assert!(page.contains(&Line::May("Carries libraries that other programs load; they run with that program's access - an administrator's, when an administrator runs it")));
    assert!(!page.contains(&Line::May(grants::NOTHING)));
    // notes' update gains net and a menu entry.
    let update = c.updates().into_iter().find(|u| u.name == "notes").unwrap();
    assert_eq!(update.gains, Some(alloc::vec!["net", "menu"]));
    assert!(c.page("notes").iter().any(|l| matches!(l, Line::Fact(f) if f == "The new version may also: Can use the network and the internet; Adds an entry to the menu, under a name of its own choosing")));
    assert_eq!(said("menu"), Some("Adds an entry to the menu, under a name of its own choosing"));
    assert_eq!(said("windows"), Some("Can open windows"));
    assert_eq!(said("everything"), None);
    // may(): nothing at all, names alone, carries alone, refused.
    assert_eq!(may(&[], false, &[]), alloc::vec![Line::May(grants::NOTHING)]);
    assert_eq!(may(&[], true, &["menu"]), alloc::vec![Line::May(grants::REFUSED), Line::May("Adds an entry to the menu, under a name of its own choosing")]);
    assert_eq!(may(&["windows"], false, &["shared"]), alloc::vec![Line::May("Can open windows"), Line::May("Carries files other programs may read")]);
}

#[test]
fn a_request_names_every_package_fetched() {
    let c = catalog();
    assert_eq!(c.fetches(&[String::from("hello")]), Ok(alloc::vec![(String::from("hello"), v(2, 0, 0)), (String::from("base"), v(1, 0, 0))]));
    assert_eq!(c.fetches(&[String::from("chess")]), Ok(alloc::vec![(String::from("chess"), v(3, 0, 0))]));
    assert!(c.fetches(&[String::from("nope")]).is_err());
}

#[test]
fn a_header_summary_is_shown_only_if_it_may_be() {
    let mut c = catalog();
    assert_eq!(c.program("old-tool").unwrap().summary(), "header words");
    c.installed[1].summary = String::from("looks \u{202e}fine");
    assert_eq!(c.program("old-tool").unwrap().summary(), "");
    c.installed[1].summary = String::new();
    assert_eq!(c.program("old-tool").unwrap().summary(), "");
}

#[test]
fn an_install_never_updates() {
    let mut c = catalog();
    // notes is in use: installing it again is not the window's.
    assert_eq!(c.refusal(&[String::from("notes")], false), Some(String::from("notes 1.0.0 is installed already")));
    assert_eq!(c.refusal(&[String::from("notes")], true), None);
    // hello needs base; base 0.9.0 in use is older than the 1.0.0 listed.
    c.installed.push(installed("base", v(0, 9, 0), Some(&[])));
    c.kept.as_mut().unwrap().index.packages[0].needs[0].least = Some(v(1, 0, 0));
    c.installed.sort_by(|a, b| a.name.cmp(&b.name));
    assert_eq!(c.refusal(&[String::from("hello")], false), Some(String::from("It needs base 1.0.0, newer than the 0.9.0 installed: update base first")));
}

#[test]
fn an_update_always_says_what_it_fetches() {
    let mut c = catalog();
    let notes = [String::from("notes")];
    assert_eq!(c.update_question(&notes).unwrap(), "Update? This fetches 1: notes 1.0.0 to 1.1.0, which may also: Can use the network and the internet.");
    // A need the new version brings, not in use: said with what it may do.
    let needs = c.kept.as_ref().unwrap().index.packages[0].needs.clone();
    c.kept.as_mut().unwrap().index.packages[2].needs = needs;
    let asked = c.update_question(&notes).unwrap();
    assert!(asked.starts_with("Update? This fetches 2: "), "{asked}");
    assert!(asked.contains("notes 1.0.0 to 1.1.0, which may also: Can use the network and the internet"), "{asked}");
    assert!(asked.contains("base 1.0.0, new, which may: "), "{asked}");
    // What the one in use may do not known: said so, never taken as nothing.
    c.installed[0].checked = None;
    assert!(c.update_question(&notes).unwrap().contains("notes 1.0.0 to 1.1.0: what it may use after the update is not known"));
    // No list: no question.
    c.kept = None;
    assert!(c.update_question(&notes).is_err());
}

#[test]
fn an_update_not_yet_kept_is_said_on_a_page() {
    let mut c = catalog();
    assert!(!c.page("chess").contains(&Line::Fact(String::from(NOT_YET_KEPT))));
    c.set_kept = true;
    assert!(c.page("chess").contains(&Line::Fact(String::from(NOT_YET_KEPT))));
    c.admin = false;
    assert!(!c.page("chess").contains(&Line::Fact(String::from(NOT_YET_KEPT))), "a user changes nothing");
}

#[test]
fn a_quiet_service_is_waited_for_from_its_last_word() {
    // Counted from the last word: a long install that keeps talking is
    // never cut off; one that says nothing for the limit is.
    assert!(!gone_quiet(1000, 1000));
    assert!(!gone_quiet(1000, 1000 + QUIET_SECONDS - 1));
    assert!(gone_quiet(1000, 1000 + QUIET_SECONDS));
    // Longer than the quietest step softwared has (an HTTPS fetch's 120 s).
    assert!(QUIET_SECONDS > 2 * 120);
    // A clock that went back is not a silence.
    assert!(!gone_quiet(1000, 10));
    assert!(QUIET.contains(&alloc::format!("{} minutes", QUIET_SECONDS / 60)));
}
