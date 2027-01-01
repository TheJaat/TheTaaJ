//! What the Software window shows (appstore-1,
//! docs/design/software-window.md), made of what is on the disk: the
//! kept index and its `details`, and the packages in use. Pure, so that
//! it is tested on the host; the window only draws its lines and sends
//! the service the requests.
//!
//! Nothing here decides what may be installed: the service checks every
//! request again. Here is only what a person is told - and that must
//! be true: every permission line comes from [`crate::grants`], every
//! refusal says why.

use alloc::string::String;
use alloc::vec::Vec;

use crate::active::Active;
use crate::details::{self, Described, Details};
use crate::grants;
use crate::repo::{self, Index, Listed};
use crate::Version;

/// The categories as the menu names them (gui::apps::Category), in the
/// order the window lists them: each details word, and its title.
pub const TITLES: [(&str, &str); 9] = [
    ("accessories", "Accessories"),
    ("office", "Office"),
    ("graphics", "Graphics"),
    ("media", "Sound and video"),
    ("internet", "Internet"),
    ("games", "Games and demos"),
    ("development", "Development"),
    ("system", "System"),
    ("other", "Other"),
];

/// The title of a category's word ("other" for one not known).
pub fn title(word: &str) -> &'static str {
    TITLES.iter().find(|(known, _)| *known == word).map_or("Other", |(_, title)| *title)
}

/// A package in use, as the window knows it: its name and version from
/// `packages/active`; its summary from its file's header (unchecked, as
/// `pkg list` shows it); and, once the window has checked its file
/// against the system's keys, what that check gave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    pub name: String,
    pub version: Version,
    pub summary: String,
    pub checked: Option<Checked>,
}

/// What checking an installed package's file gave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Checked {
    /// Signed by a key the system trusts for its own programs (its id):
    /// the names its manifest gives ([`grants::given`]), and whether the
    /// manifest was refused; what its files carry ([`details::carries`]).
    System { signer: [u8; 32], uses: Vec<&'static str>, refused: bool, carries: Vec<&'static str> },
    /// It does not check against the system's keys: why.
    Not(String),
}

/// The kept index, as the window read it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kept {
    pub index: Index,
    /// The SHA-256 of its file: what a request names.
    pub digest: [u8; 32],
    /// The key that signed it (its id).
    pub signer: [u8; 32],
    /// Whether that key is one of the release line's (`release_trusted`).
    pub release: bool,
    /// Past its expiry: listed, but nothing installed from it.
    pub expired: bool,
}

/// The kept details, as the window read them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Descriptions {
    /// None kept.
    None,
    /// Read, signed by the index's key, bound to the kept index.
    Good(Details),
    /// Not taken: why (another index's, not signed by its key, not read).
    Refused(String),
}

/// Everything the window shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Catalog {
    pub kept: Option<Kept>,
    pub details: Descriptions,
    pub installed: Vec<Installed>,
    /// An update's set before is kept (J102): Keep or Go back.
    pub set_kept: bool,
    /// Whether the window may ask for changes ("software.admin").
    pub admin: bool,
}

/// One program, as the lists show it: listed by the index, described,
/// installed - any of those.
#[derive(Clone, Copy, Debug)]
pub struct Program<'a> {
    pub name: &'a str,
    pub listed: Option<&'a Listed>,
    pub described: Option<&'a Described>,
    pub installed: Option<&'a Installed>,
}

impl Program<'_> {
    /// Its category's word.
    pub fn category(&self) -> &'static str {
        self.described.map_or("other", Described::category)
    }

    /// Its summary: the repository's words, else its header's - only if
    /// it may be shown (`details::text_ok`: a header's is not checked for
    /// what hides or reorders text, the design review's).
    pub fn summary(&self) -> &str {
        let header = self.installed.map(|i| i.summary.as_str()).filter(|s| details::text_ok(s, crate::SUMMARY_MAX));
        self.described.map(|d| d.summary.as_str()).or(header).unwrap_or("")
    }

    /// Whether the index has a newer version than the one in use.
    pub fn updatable(&self) -> bool {
        matches!((self.listed, self.installed), (Some(listed), Some(installed)) if listed.version > installed.version)
    }
}

/// Said on a page, and before an install or a removal, while an
/// update's set is kept.
pub const NOT_YET_KEPT: &str = "An update is not yet kept: Go back would undo this too";

/// What the window says when softwared's end of a request's channel
/// closed with no last answer: it ended (crashed, was killed or
/// stopped) in the middle. init starts it again, so another try can
/// work.
pub const STOPPED: &str = "The installer service stopped before it finished; try again";

/// How long the window waits with no word at all from softwared before
/// it stops waiting. softwared says something at every step - each
/// second of a wait for the lock, each part of a download - and its
/// longest quiet step is one HTTPS fetch's patience (120 s, `https.rs`).
/// So it is counted from the last word, never from the start: an
/// install of any length that keeps talking is never cut off.
pub const QUIET_SECONDS: u64 = 300;

/// What the window says when softwared said nothing for QUIET_SECONDS.
/// softwared may still be working (a change is never undone half way),
/// so it is not called a failure.
pub const QUIET: &str = "The installer service has said nothing for 5 minutes, so the window stopped waiting. It may still be working: look again later";

/// Whether a request's wait is over for want of any word: `heard`, the
/// second of softwared's last word (or of the request), `now` this one.
pub fn gone_quiet(heard: u64, now: u64) -> bool {
    now.saturating_sub(heard) >= QUIET_SECONDS
}

/// An update the Updates view lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Update {
    pub name: String,
    pub from: Version,
    pub to: Version,
    /// The names the new version is given, and the kinds of files it
    /// carries, that the one in use is not and does not - known only when
    /// both are: the one in use checked, the new one described. Each
    /// said by [`said`].
    pub gains: Option<Vec<&'static str>>,
}

/// A line of a page: what it is, so the window draws a permission line
/// apart from the repository's words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Line {
    /// The window's own heading.
    Heading(String),
    /// The window's own words: versions, sizes, where it comes from.
    Fact(String),
    /// A permission line ([`grants::WORDS`] or its two others).
    May(&'static str),
    /// The repository's words (or a header's): summary, description.
    Theirs(String),
}

/// A name's or a kind's words: [`grants::words`], else
/// [`details::KINDS`]'.
pub fn said(word: &str) -> Option<&'static str> {
    grants::words(word).or_else(|| details::kind(word).map(|(_, words)| words))
}

/// A permission section: the names' words (or the refused or nothing
/// line), then what the files carry. "Asks for nothing" only when it
/// carries nothing either.
pub fn may(uses: &[&'static str], refused: bool, carries: &[&'static str]) -> Vec<Line> {
    let mut lines: Vec<Line> = if uses.is_empty() && !refused && !carries.is_empty() { Vec::new() } else { grants::lines(uses, refused).into_iter().map(Line::May).collect() };
    lines.extend(carries.iter().filter_map(|kind| details::kind(kind)).map(|(_, words)| Line::May(words)));
    lines
}

/// A date, `YYYY-MM-DD`, from seconds since 1970 (UTC).
pub fn date(seconds: u64) -> String {
    // Howard Hinnant's days_from_civil, backwards (civil_from_days).
    let days = (seconds / 86_400) as i64 + 719_468;
    let era = days.div_euclid(146_097);
    let of_era = days.rem_euclid(146_097);
    let year_of_era = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * of_year + 2) / 153;
    let day = of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 { shifted + 3 } else { shifted - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    alloc::format!("{year:04}-{month:02}-{day:02}")
}

/// A size as a person reads it: bytes, KB or MB (1000s).
pub fn size(bytes: u64) -> String {
    match bytes {
        0..=999 => alloc::format!("{bytes} bytes"),
        1000..=999_999 => alloc::format!("{}.{} KB", bytes / 1000, bytes % 1000 / 100),
        _ => alloc::format!("{}.{} MB", bytes / 1_000_000, bytes % 1_000_000 / 100_000),
    }
}

impl Catalog {
    fn details(&self) -> Option<&Details> {
        match &self.details {
            Descriptions::Good(details) => Some(details),
            _ => None,
        }
    }

    /// The packages in use, as a list.
    pub fn active(&self) -> Active {
        Active { packages: self.installed.iter().map(|i| (i.name.clone(), i.version)).collect() }
    }

    /// The program of this name, if any part knows it.
    pub fn program(&self, name: &str) -> Option<Program<'_>> {
        let listed = self.kept.as_ref().and_then(|kept| kept.index.find(name));
        let described = self.details().and_then(|details| details.find(name));
        let installed = self.installed.iter().find(|i| i.name == name);
        (listed.is_some() || installed.is_some()).then(|| Program { name: listed.map_or_else(|| installed.map_or("", |i| i.name.as_str()), |l| l.name.as_str()), listed, described, installed })
    }

    /// Every program listed or installed, by name.
    pub fn programs(&self) -> Vec<Program<'_>> {
        let mut names: Vec<&str> = self.installed.iter().map(|i| i.name.as_str()).collect();
        if let Some(kept) = &self.kept {
            names.extend(kept.index.packages.iter().map(|l| l.name.as_str()));
        }
        names.sort_unstable();
        names.dedup();
        names.into_iter().filter_map(|name| self.program(name)).collect()
    }

    /// Each category with a program in it: its word, its title and how
    /// many - in TITLES' order.
    pub fn categories(&self) -> Vec<(&'static str, &'static str, usize)> {
        let programs = self.programs();
        TITLES.iter().map(|&(word, title)| (word, title, programs.iter().filter(|p| p.category() == word).count())).filter(|&(_, _, n)| n > 0).collect()
    }

    /// The programs of a category.
    pub fn in_category(&self, word: &str) -> Vec<Program<'_>> {
        self.programs().into_iter().filter(|p| p.category() == word).collect()
    }

    /// The installed programs.
    pub fn installed(&self) -> Vec<Program<'_>> {
        self.programs().into_iter().filter(|p| p.installed.is_some()).collect()
    }

    /// What `query` finds, case ignored: names that start with it, then
    /// names with it inside, then summaries and descriptions with it.
    /// Empty: every program.
    pub fn search(&self, query: &str) -> Vec<Program<'_>> {
        let query = query.trim().to_lowercase();
        let programs = self.programs();
        if query.is_empty() {
            return programs;
        }
        let rank = |p: &Program| -> Option<u8> {
            let name = p.name.to_lowercase();
            if name.starts_with(&query) {
                return Some(0);
            }
            if name.contains(&query) {
                return Some(1);
            }
            let words = p.summary().to_lowercase().contains(&query) || p.described.is_some_and(|d| d.description.iter().any(|line| line.to_lowercase().contains(&query)));
            words.then_some(2)
        };
        let mut found: Vec<(u8, Program)> = programs.into_iter().filter_map(|p| rank(&p).map(|r| (r, p))).collect();
        found.sort_by_key(|(r, _)| *r);
        found.into_iter().map(|(_, p)| p).collect()
    }

    /// A list's row for a program: the window's words (name, version,
    /// state) before the repository's summary, so a summary ending in
    /// "(installed)" cannot pass for the window's (code review round 1).
    pub fn row(program: &Program) -> String {
        let version = program.installed.map(|i| i.version).or(program.listed.map(|l| l.version));
        let mut row = String::from(program.name);
        if let Some(version) = version {
            row.push_str(&alloc::format!(" {version}"));
        }
        if program.updatable() {
            row.push_str(" (update available)");
        } else if program.installed.is_some() {
            row.push_str(" (installed)");
        }
        let summary = program.summary();
        if !summary.is_empty() {
            row.push_str(": \u{201c}");
            row.push_str(summary);
            row.push('\u{201d}');
        }
        row
    }

    /// What an Update all, or an update of `name`, would fetch - by the
    /// rule `pkg update` follows ([`repo::newer`]).
    pub fn updates(&self) -> Vec<Update> {
        let Some(kept) = &self.kept else { return Vec::new() };
        repo::newer(&kept.index, &self.active())
            .into_iter()
            .filter_map(|name| {
                let installed = self.installed.iter().find(|i| i.name == name)?;
                let listed = kept.index.find(&name)?;
                let had = match &installed.checked {
                    Some(Checked::System { uses, refused: false, carries, .. }) => Some(uses.iter().chain(carries).copied().collect::<Vec<_>>()),
                    Some(Checked::System { refused: true, carries, .. }) => Some(carries.clone()),
                    _ => None,
                };
                let will = self.details().and_then(|d| d.find(&name)).filter(|d| d.version == listed.version).map(|d| d.uses.iter().chain(&d.carries).copied().collect::<Vec<_>>());
                let gains = had.zip(will).map(|(had, will)| will.into_iter().filter(|n| !had.contains(n)).collect());
                Some(Update { name, from: installed.version, to: listed.version, gains })
            })
            .collect()
    }

    /// The packages an install of `name` fetches besides it (those it
    /// needs that are not in use): `with_needs`, as the service fetches.
    pub fn brings(&self, name: &str) -> Result<Vec<&Listed>, String> {
        let kept = self.kept.as_ref().ok_or_else(|| String::from("no list of programs yet: Refresh"))?;
        let wanted = repo::with_needs(&kept.index, &self.active(), &[String::from(name)])?;
        Ok(wanted.iter().filter(|l| l.name != name).filter_map(|l| kept.index.find(&l.name)).collect())
    }

    /// Why `names` cannot be installed (`update` false) or updated from
    /// the window, if one of them, or of what they bring, cannot: each
    /// must be listed and described; an install only of what is not in
    /// use, and bringing nothing in use (a need newer than the one
    /// installed is an update: it keeps the set before, and says what it
    /// gains - the design review's); an update brings no newer version of
    /// a package in use it does not name. The service checks all of it
    /// again.
    pub fn refusal(&self, names: &[String], update: bool) -> Option<String> {
        if !self.admin {
            return Some(String::from("Only an administrator can install, update or remove programs"));
        }
        let Some(kept) = &self.kept else { return Some(String::from("There is no list of programs yet: Refresh")) };
        if kept.expired {
            return Some(String::from("The list of programs is out of date: Refresh"));
        }
        match &self.details {
            Descriptions::None => return Some(String::from("The repository has not described its programs: install them with pkg fetch at the shell")),
            Descriptions::Refused(why) => return Some(alloc::format!("The repository's descriptions were not taken ({why}): Refresh")),
            Descriptions::Good(_) => {}
        }
        let wanted = match repo::with_needs(&kept.index, &self.active(), names) {
            Ok(wanted) => wanted,
            Err(why) => return Some(why),
        };
        let active = self.active();
        for l in &wanted {
            let Some(have) = active.version(&l.name) else { continue };
            let named = names.contains(&l.name);
            if !update && named {
                return Some(alloc::format!("{} {have} is installed already", l.name));
            }
            if !named {
                return Some(alloc::format!("It needs {} {}, newer than the {have} installed: update {} first", l.name, l.version, l.name));
            }
        }
        let details = self.details()?;
        wanted.iter().find(|l| details.find(&l.name).is_none_or(|d| d.version != l.version)).map(|l| alloc::format!("The repository has not described {} {}: install it with pkg fetch at the shell", l.name, l.version))
    }

    /// What a request names (the design review's): every package an
    /// install or update of `names` fetches - those and each that comes
    /// with them - at the index's versions, as the page listed them. The
    /// service works it out again and refuses if it differs.
    pub fn fetches(&self, names: &[String]) -> Result<Vec<(String, Version)>, String> {
        let kept = self.kept.as_ref().ok_or_else(|| String::from("no list of programs yet: Refresh"))?;
        Ok(repo::with_needs(&kept.index, &self.active(), names)?.into_iter().map(|l| (l.name, l.version)).collect())
    }

    /// The question an update of `names` asks before anything is sent -
    /// always asked (design review round 6): every package it fetches,
    /// each in use with what it gains ("not known" when either side is
    /// unknown, never taken as nothing), each new one it brings with
    /// everything it may use, as the page's "Also installed with it".
    pub fn update_question(&self, names: &[String]) -> Result<String, String> {
        let fetches = self.fetches(names)?;
        let active = self.active();
        let updates = self.updates();
        let mut parts = Vec::new();
        for (name, version) in &fetches {
            let words: Vec<&str> = match active.version(name) {
                Some(have) => match updates.iter().find(|u| u.name == *name).and_then(|u| u.gains.clone()) {
                    Some(gains) if gains.is_empty() => {
                        parts.push(alloc::format!("{name} {have} to {version}: nothing more than before"));
                        continue;
                    }
                    Some(gains) => {
                        let words: Vec<&str> = gains.iter().filter_map(|g| said(g)).collect();
                        parts.push(alloc::format!("{name} {have} to {version}, which may also: {}", words.join("; ")));
                        continue;
                    }
                    None => {
                        parts.push(alloc::format!("{name} {have} to {version}: what it may use after the update is not known"));
                        continue;
                    }
                },
                None => Self::described_may(self.details().and_then(|d| d.find(name)).filter(|d| d.version == *version))
                    .into_iter()
                    .map(|line| match line {
                        Line::May(words) => words,
                        _ => "what it may use is not known",
                    })
                    .collect(),
            };
            parts.push(alloc::format!("{name} {version}, new, which may: {}", words.join("; ")));
        }
        Ok(alloc::format!("Update? This fetches {}: {}.", fetches.len(), parts.join(". ")))
    }

    /// A permission section: its lines, from what `described` says.
    fn described_may(described: Option<&Described>) -> Vec<Line> {
        match described {
            Some(d) => may(&d.uses, false, &d.carries),
            None => alloc::vec![Line::Fact(String::from("Not described by the repository: what it may use is not known"))],
        }
    }

    /// A program's page, top to bottom (the design's order): its name,
    /// version and size; where it comes from; what it may use; what
    /// comes with it, with what each may use; then the repository's
    /// words. Empty if no program has this name.
    pub fn page(&self, name: &str) -> Vec<Line> {
        let Some(p) = self.program(name) else { return Vec::new() };
        let mut lines = alloc::vec![Line::Heading(String::from(p.name))];
        match (p.installed, p.listed) {
            (Some(i), Some(l)) if l.version > i.version => lines.push(Line::Fact(alloc::format!("Version {} installed; {} available, {} to download", i.version, l.version, size(l.size)))),
            (Some(i), _) => lines.push(Line::Fact(alloc::format!("Version {} installed", i.version))),
            (None, Some(l)) => lines.push(Line::Fact(alloc::format!("Version {}, {} to download", l.version, size(l.size)))),
            (None, None) => {}
        }
        lines.push(Line::Fact(alloc::format!("Category: {}", title(p.category()))));
        // An install or a removal now is undone by a Go back too (the
        // design's Updates section).
        if self.set_kept && self.admin && (p.listed.is_some() || p.installed.is_some()) {
            lines.push(Line::Fact(String::from(NOT_YET_KEPT)));
        }
        // Where it comes from.
        if let (Some(_), Some(kept)) = (p.listed, &self.kept) {
            let key = if kept.release { String::from("TheTaaJ's release key") } else { String::from("a key this computer trusts for its own programs") };
            lines.push(Line::Fact(alloc::format!("From the repository {}, signed by {key} ({})", kept.index.repository, grants::hex(&kept.signer))));
        }
        // What it may use: the installed one's, from its own check, if it
        // is installed and not updatable; else the description's.
        lines.push(Line::Heading(String::from("What it may use")));
        match (p.installed.and_then(|i| i.checked.as_ref()), p.updatable() || p.installed.is_none()) {
            (Some(Checked::System { signer, uses, refused, carries }), false) => {
                lines.push(Line::Fact(alloc::format!("Installed, signed by a key this computer trusts for its own programs ({})", grants::hex(signer))));
                lines.extend(may(uses, *refused, carries));
            }
            (Some(Checked::Not(why)), false) => lines.push(Line::Fact(alloc::format!("Not signed by a key this computer trusts for its own programs ({why})"))),
            (None, false) => lines.push(Line::Fact(String::from("Not checked yet"))),
            (_, true) => {
                if let Some(Update { gains: Some(gains), .. }) = self.updates().into_iter().find(|u| u.name == name).filter(|u| u.gains.as_ref().is_some_and(|g| !g.is_empty())) {
                    let more: Vec<&str> = gains.iter().filter_map(|n| said(n)).collect();
                    lines.push(Line::Fact(alloc::format!("The new version may also: {}", more.join("; "))));
                }
                lines.extend(Self::described_may(p.described));
            }
        }
        // What comes with it.
        if p.installed.is_none() || p.updatable() {
            let brings = self.kept.as_ref().map(|kept| repo::with_needs(&kept.index, &self.active(), &[String::from(name)]));
            if let Some(Ok(brings)) = brings {
                let others: Vec<&Listed> = brings.iter().filter(|l| l.name != name).collect();
                if !others.is_empty() {
                    lines.push(Line::Heading(String::from("Also installed with it")));
                    for other in others {
                        lines.push(Line::Fact(alloc::format!("{} {}, {}", other.name, other.version, size(other.size))));
                        lines.extend(Self::described_may(self.details().and_then(|d| d.find(&other.name))));
                    }
                }
            }
        }
        // Their words, last.
        let summary = p.summary();
        if !summary.is_empty() || p.described.is_some() {
            lines.push(Line::Heading(String::from("About it, in the repository's words")));
        }
        if !summary.is_empty() {
            lines.push(Line::Theirs(String::from(summary)));
        }
        if let Some(d) = p.described {
            lines.extend(d.description.iter().cloned().map(Line::Theirs));
        }
        lines
    }

    /// The status line: the list of programs' state.
    pub fn state(&self) -> String {
        let list = match &self.kept {
            None => String::from("No list of programs has been taken yet"),
            Some(kept) if kept.expired => alloc::format!("The list of programs ({}) is out of date: Refresh", kept.index.repository),
            Some(kept) => alloc::format!("The list of programs ({}), good until {}", kept.index.repository, date(kept.index.expires)),
        };
        match (&self.details, &self.kept) {
            (Descriptions::Refused(why), Some(_)) => alloc::format!("{list}; its descriptions not taken: {why}"),
            _ => list,
        }
    }
}

#[cfg(test)]
mod tests;
