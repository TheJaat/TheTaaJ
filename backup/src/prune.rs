//! Retention: which backups to keep (restic's rules), forgetting the
//! rest, and collecting the garbage - objects no kept backup uses.
//!
//! Safe when cut off at any step (design, "Retention"): the objects to
//! remove are listed first; then the snapshots being forgotten are
//! removed (only those); then every kept snapshot's trees are read to
//! find what is used - if any cannot be read, nothing is removed; then
//! only objects that were listed before and are not used are removed.
//! The repository is held alone throughout, and the lock checked at
//! every refresh, so no run is storing objects meanwhile.

use alloc::collections::BTreeSet;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::format::{hex, Id, Snapshot};
use crate::repo::{object_path, Repository};
use crate::verify::used;
use crate::{Env, Error, Target};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Keep {
    pub last: u32,
    pub daily: u32,
    pub weekly: u32,
    pub monthly: u32,
}

impl Keep {
    pub fn any(&self) -> bool {
        self.last + self.daily + self.weekly + self.monthly > 0
    }
}

const DAY_NS: u64 = 86_400 * 1_000_000_000;

/// Days since 1970 to (year, month): Howard Hinnant's civil_from_days.
fn year_month(days: i64) -> (i64, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let of_era = z - era * 146_097;
    let year_of_era = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let day_of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let m = (5 * day_of_year + 2) / 153;
    let month = if m < 10 { m + 3 } else { m - 9 } as u32;
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month)
}

/// The backups to keep, of those given (all of one group: the same
/// machine, user and source). Newest first: the newest `last`; the
/// newest of each of the `daily` most recent days that have one (UTC),
/// `weekly` weeks (from Monday) and `monthly` months. The newest always.
pub fn select(group: &[(Id, Snapshot)], keep: Keep) -> BTreeSet<Id> {
    let mut sorted: Vec<&(Id, Snapshot)> = group.iter().collect();
    sorted.sort_by(|a, b| (b.1.started, b.0).cmp(&(a.1.started, a.0)));
    let mut kept = BTreeSet::new();
    if let Some((id, _)) = sorted.first() {
        kept.insert(*id);
    }
    for (id, _) in sorted.iter().take(keep.last as usize) {
        kept.insert(*id);
    }
    let buckets: [(u32, &dyn Fn(u64) -> i64); 3] = [
        (keep.daily, &|t| (t / DAY_NS) as i64),
        // Days since a Monday: 1970-01-01 was a Thursday (3 days in).
        (keep.weekly, &|t| {
            let days = (t / DAY_NS) as i64;
            days - (days + 3).rem_euclid(7)
        }),
        (keep.monthly, &|t| {
            let (year, month) = year_month((t / DAY_NS) as i64);
            year * 12 + i64::from(month)
        }),
    ];
    for (count, bucket) in buckets {
        let mut last: Option<i64> = None;
        let mut taken = 0;
        for (id, snapshot) in &sorted {
            if taken == count {
                break;
            }
            let b = bucket(snapshot.started);
            if last != Some(b) {
                kept.insert(*id);
                last = Some(b);
                taken += 1;
            }
        }
    }
    kept
}

#[derive(Debug, Default)]
pub struct Report {
    pub kept: Vec<Id>,
    pub forgotten: Vec<Id>,
    pub removed: usize,
    pub unused_before: usize,
}

/// Which backups a prune keeps and forgets, grouped by machine, user and
/// source (design review, finding 22).
pub fn plan(all: &[(Id, Snapshot)], keep: Keep) -> (Vec<Id>, Vec<Id>) {
    let mut groups: Vec<(String, String, String)> = all.iter().map(|(_, s)| (s.machine.clone(), s.user.clone(), s.source.clone())).collect();
    groups.sort();
    groups.dedup();
    let mut kept = BTreeSet::new();
    for group in groups {
        let members: Vec<(Id, Snapshot)> = all.iter().filter(|(_, s)| (s.machine.clone(), s.user.clone(), s.source.clone()) == group).cloned().collect();
        kept.extend(select(&members, keep));
    }
    let forgotten = all.iter().map(|(id, _)| *id).filter(|id| !kept.contains(id)).collect();
    (kept.into_iter().collect(), forgotten)
}

/// A prune: the repository must be held exclusively by the caller. With
/// `dry_run`, only what it would do.
pub fn prune<T: Target>(repo: &mut Repository<T>, env: &mut dyn Env, keep: Keep, dry_run: bool) -> Result<Report, Error> {
    if !keep.any() {
        return Err(Error::Refused(String::from("say what to keep (--keep-last, --keep-daily, --keep-weekly, --keep-monthly): with none, every backup would go")));
    }
    if !dry_run && !repo.holds_exclusive() {
        return Err(Error::Refused(String::from("prune needs the repository to itself")));
    }
    let (good, bad) = repo.snapshots()?;
    if let Some((id, error)) = bad.first() {
        return Err(Error::Refused(format!("the backup {} cannot be read ({}): nothing pruned. `backup forget {}` removes it, if it is lost", hex(id), error.describe(), &hex(id)[..16])));
    }
    let (kept, forgotten) = plan(&good, keep);
    let mut report = Report { kept: kept.clone(), forgotten: forgotten.clone(), ..Report::default() };
    if dry_run {
        let used = used(repo, env, &kept)?;
        report.unused_before = repo.known()?.iter().filter(|id| !used.contains(*id)).count();
        return Ok(report);
    }
    gc_after(repo, env, &forgotten, &mut report)?;
    Ok(report)
}

/// `forget` these snapshots, then collect garbage.
pub fn gc_after<T: Target>(repo: &mut Repository<T>, env: &mut dyn Env, forget: &[Id], report: &mut Report) -> Result<(), Error> {
    // 1. What is there now: only these may be removed at the end, so an
    //    object a run stores later (it cannot, the lock held) is never.
    repo.forget_known();
    let listed: Vec<Id> = repo.known()?.iter().copied().collect();
    // 2. The backups forgotten.
    for id in forget {
        repo.forget(id)?;
        repo.refresh_lock(env)?;
    }
    // 3. Mark: every kept snapshot - as the directory lists them now -
    //    and all they use. Any that cannot be read stops it all.
    let remaining: Vec<Id> = repo.snapshot_ids()?;
    let used = used(repo, env, &remaining)?;
    // 4. Sweep - only while this process's lock is still there, looked
    //    at before each removal, whatever the time (code review 1,
    //    finding 2, and 2, finding 5: with the lock gone a run may have
    //    started, and be using what is about to go).
    for id in listed.iter().filter(|id| !used.contains(*id)) {
        repo.check_lock()?;
        let path = object_path(id);
        repo.target.remove(&path).map_err(|error| Error::Target { path: path.clone(), error })?;
        report.removed += 1;
        repo.refresh_lock(env)?;
    }
    repo.forget_known();
    // Temporary files of runs that were cut off.
    let _ = repo.clean_temporary();
    Ok(())
}
