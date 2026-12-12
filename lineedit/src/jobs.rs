//! The shell's jobs, as the user names them (K45): job specs (`%1`,
//! `%%`, `%+`, `%-`, `%vi`, `%?notes`), the current and previous job
//! (`jobs`' `+` and `-`), which job `fg` and `bg` may take, which of a
//! job's programs a signal key reaches, and whether a job - one
//! program, or a pipeline's several - is running, stopped or over.
//!
//! Pure logic, so it is tested on the host. The shell keeps its jobs
//! itself (`Job` in shell.rs); it hands the parts that matter here as
//! slices - each job's number, its line, and whether it is over.
//!
//! What a job spec means, as POSIX's shell says (2.12, "Job Control"):
//!
//!   %N, N       job N
//!   %%, %+, %   the current job: here, the newest background job
//!   %-          the previous job: the one before it
//!   %TEXT       the job whose line starts with TEXT
//!   %?TEXT      the job whose line has TEXT in it
//!
//! A name that fits two jobs is refused (`Problem::Ambiguous`), as bash
//! does: the user meant one of them, and guessing could end the other.
//!
//! "Current" is the job with the highest number, the previous the one
//! below it. A job sent to the background, or stopped in the
//! foreground (Ctrl+Z), is given the next number, so it becomes the
//! current job - as POSIX's shell makes it (k45-shell-1).

use alloc::string::String;
use alloc::vec::Vec;

/// A job, as this module needs to see it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Listed<'a> {
    /// Its number: 1, 2, ... (0 is the job in the foreground, which
    /// these never name).
    pub number: usize,
    /// The line that started it.
    pub text: &'a str,
    /// Every program of it has ended.
    pub over: bool,
    /// It is stopped (`state` says `Stopped`).
    pub stopped: bool,
}

/// A job's state, from its programs'.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Running,
    /// Every program still there is stopped (at least one is).
    Stopped,
    /// Every program has ended.
    Over,
}

/// A job's state: `codes` its programs' exit codes (None while one is
/// there), `stopped` whether each is stopped now. A pipeline is
/// stopped only when every program that has not ended is stopped: one
/// stopped and one ended is stopped; one stopped and one still running
/// is running (the coordinator's rule, as bash's) - Ctrl+Z reaches
/// every program of the job, and the shell waits until all have
/// stopped before it gives the prompt back.
pub fn state(codes: &[Option<i64>], stopped: &[bool]) -> State {
    let mut there = codes.iter().zip(stopped.iter().chain(core::iter::repeat(&false))).filter(|(code, _)| code.is_none()).peekable();
    if there.peek().is_none() {
        return State::Over;
    }
    if there.all(|(_, &stopped)| stopped) {
        State::Stopped
    } else {
        State::Running
    }
}

/// A job spec, read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Spec {
    Number(usize),
    Current,
    Previous,
    Starting(String),
    Containing(String),
}

/// Why a spec names no job.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    /// Not a job spec at all (`kill x`, `fg %0`).
    NotASpec,
    /// No job of that number or name.
    NoSuch,
    /// More than one job fits the name.
    Ambiguous,
    /// No current (or previous) job: none in the background.
    NoCurrent,
    /// The job is over: `fg` cannot give it the keyboard. Its end is
    /// told at the next prompt, as any background job's.
    Over(usize),
    /// `bg` of a job that is running already.
    Running(usize),
}

/// Reads a job spec: `%N` or a bare `N` (the shell's `kill N` took a
/// number before K45), `%%`, `%+`, `%`, `%-`, `%TEXT`, `%?TEXT`.
pub fn parse(word: &str) -> Result<Spec, Problem> {
    let (with_percent, rest) = match word.strip_prefix('%') {
        Some(rest) => (true, rest),
        None => (false, word),
    };
    if let Ok(number) = rest.parse::<usize>() {
        return if number == 0 || rest.starts_with(['+', '-']) { Err(Problem::NotASpec) } else { Ok(Spec::Number(number)) };
    }
    if !with_percent {
        return Err(Problem::NotASpec);
    }
    match rest {
        "" | "%" | "+" => Ok(Spec::Current),
        "-" => Ok(Spec::Previous),
        _ => match rest.strip_prefix('?') {
            Some("") => Err(Problem::NotASpec),
            Some(text) => Ok(Spec::Containing(String::from(text))),
            None => Ok(Spec::Starting(String::from(rest))),
        },
    }
}

/// The current and previous jobs' numbers - `jobs`' `+` and `-`: the
/// newest background job and the one before it. A job that is over is
/// still listed until its end is told, and still counts: `jobs` shows
/// it with its mark, as bash does.
pub fn current_and_previous(jobs: &[Listed]) -> (Option<usize>, Option<usize>) {
    let mut numbers: Vec<usize> = jobs.iter().map(|job| job.number).filter(|&number| number != 0).collect();
    numbers.sort_unstable();
    let mut newest = numbers.into_iter().rev();
    (newest.next(), newest.next())
}

/// The job `spec` names.
pub fn find(spec: &Spec, jobs: &[Listed]) -> Result<usize, Problem> {
    let background = || jobs.iter().filter(|job| job.number != 0);
    let one = |mut fits: Vec<usize>| match fits.len() {
        0 => Err(Problem::NoSuch),
        1 => Ok(fits.remove(0)),
        _ => Err(Problem::Ambiguous),
    };
    match spec {
        Spec::Number(number) => background().find(|job| job.number == *number).map(|job| job.number).ok_or(Problem::NoSuch),
        Spec::Current => current_and_previous(jobs).0.ok_or(Problem::NoCurrent),
        Spec::Previous => current_and_previous(jobs).1.ok_or(Problem::NoCurrent),
        Spec::Starting(text) => one(background().filter(|job| job.text.starts_with(text.as_str())).map(|job| job.number).collect()),
        Spec::Containing(text) => one(background().filter(|job| job.text.contains(text.as_str())).map(|job| job.number).collect()),
    }
}

/// The job `bg` takes: what `words` names (`bg` alone: the current
/// job), and only if it is stopped.
pub fn for_background(words: &[&str], jobs: &[Listed]) -> Result<usize, Problem> {
    let number = named(words, jobs)?;
    match jobs.iter().find(|job| job.number == number) {
        Some(job) if job.over => Err(Problem::Over(number)),
        Some(job) if !job.stopped => Err(Problem::Running(number)),
        Some(_) => Ok(number),
        None => Err(Problem::NoSuch),
    }
}

/// The job `words` names: none, the current job; one, a spec.
fn named(words: &[&str], jobs: &[Listed]) -> Result<usize, Problem> {
    let spec = match words {
        [] => Spec::Current,
        [word] => parse(word)?,
        _ => return Err(Problem::NotASpec),
    };
    find(&spec, jobs)
}

/// The job `fg` takes: what `words` names (`fg` alone: the current
/// job), and only if it is not over - running, or stopped (it is then
/// continued).
///
/// A job that is over is never made the foreground. Its programs are
/// gone, so a Ctrl+C or Ctrl+Z would have nothing to reach. Worse, the
/// shell would wait for a foreground job that has already ended. Its
/// end is told at the next prompt instead.
pub fn for_foreground(words: &[&str], jobs: &[Listed]) -> Result<usize, Problem> {
    let number = named(words, jobs)?;
    match jobs.iter().find(|job| job.number == number) {
        Some(job) if job.over => Err(Problem::Over(number)),
        Some(_) => Ok(number),
        None => Err(Problem::NoSuch),
    }
}

/// Which of the foreground job's programs a signal key (Ctrl+C:
/// SIGINT, Ctrl+Z: SIGTSTP) is sent to, by their places in the job:
/// those still running. `codes` is the job's exit codes, None while a
/// program runs.
///
/// None for no foreground job: the key reaches nobody. The shell
/// itself, init, and a background job are never among them: the shell
/// sends only to its foreground job's own process handles.
pub fn signal_targets(foreground: Option<&[Option<i64>]>) -> Vec<usize> {
    match foreground {
        Some(codes) => codes.iter().enumerate().filter(|(_, code)| code.is_none()).map(|(n, _)| n).collect(),
        None => Vec::new(),
    }
}

/// What the shell says for a problem with `word`, after the command's
/// name: as `describe`, but a job number that is not there is named
/// ("no job 9 (see jobs)", as `kill N` said before K45).
pub fn describe_for(word: &str, problem: Problem) -> String {
    match (problem, parse(word)) {
        (Problem::NoSuch, Ok(Spec::Number(number))) => alloc::format!("no job {number} (see jobs)"),
        _ => describe(problem),
    }
}

/// What the shell says for a problem, after the command's name.
pub fn describe(problem: Problem) -> String {
    match problem {
        Problem::NotASpec => String::from("not a job (a number, %N, %%, %-, %NAME or %?TEXT: see jobs)"),
        Problem::NoSuch => String::from("no such job (see jobs)"),
        Problem::Ambiguous => String::from("more than one job fits that name (see jobs)"),
        Problem::NoCurrent => String::from("no current job (see jobs)"),
        Problem::Over(number) => alloc::format!("job {number} has already ended"),
        Problem::Running(number) => alloc::format!("job {number} is running already"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed<'a>(jobs: &'a [(usize, &'a str, bool)]) -> Vec<Listed<'a>> {
        jobs.iter().map(|&(number, text, over)| Listed { number, text, over, stopped: false }).collect()
    }

    #[test]
    fn specs_are_read_as_posix_writes_them() {
        assert_eq!(parse("%1"), Ok(Spec::Number(1)));
        assert_eq!(parse("12"), Ok(Spec::Number(12)));
        for current in ["%", "%%", "%+"] {
            assert_eq!(parse(current), Ok(Spec::Current));
        }
        assert_eq!(parse("%-"), Ok(Spec::Previous));
        assert_eq!(parse("%vi"), Ok(Spec::Starting(String::from("vi"))));
        assert_eq!(parse("%?notes"), Ok(Spec::Containing(String::from("notes"))));
        for bad in ["", "x", "%0", "0", "%?", "+1", "-1"] {
            assert_eq!(parse(bad), Err(Problem::NotASpec), "{bad:?}");
        }
    }

    #[test]
    fn the_current_job_is_the_newest_and_the_previous_the_one_before() {
        let jobs = [(1, "sleep 50", false), (3, "make", false), (2, "cat notes", true)];
        let jobs = listed(&jobs);
        assert_eq!(current_and_previous(&jobs), (Some(3), Some(2)));
        assert_eq!(find(&Spec::Current, &jobs), Ok(3));
        assert_eq!(find(&Spec::Previous, &jobs), Ok(2));
        // The foreground job (0) is never current.
        let alone = [(0, "", false)];
        assert_eq!(find(&Spec::Current, &listed(&alone)), Err(Problem::NoCurrent));
        assert_eq!(find(&Spec::Previous, &listed(&[(1, "a", false)])), Err(Problem::NoCurrent));
    }

    #[test]
    fn names_find_one_job_or_say_why_not() {
        let jobs = [(1, "sleep 50", false), (2, "sleep 60", false), (3, "cat notes.txt", false)];
        let jobs = listed(&jobs);
        assert_eq!(find(&parse("%cat").unwrap(), &jobs), Ok(3));
        assert_eq!(find(&parse("%?60").unwrap(), &jobs), Ok(2));
        assert_eq!(find(&parse("%sleep").unwrap(), &jobs), Err(Problem::Ambiguous));
        assert_eq!(find(&parse("%vi").unwrap(), &jobs), Err(Problem::NoSuch));
        assert_eq!(find(&parse("%7").unwrap(), &jobs), Err(Problem::NoSuch));
    }

    /// The coordinator's condition (c): `fg` never makes a job that is
    /// over the foreground - the keys would then reach nobody, and the
    /// shell wait for nothing.
    #[test]
    fn fg_never_takes_a_job_that_is_over() {
        let jobs = [(1, "sleep 50", false), (2, "echo hi", true)];
        let jobs = listed(&jobs);
        assert_eq!(for_foreground(&[], &jobs), Err(Problem::Over(2)));
        assert_eq!(for_foreground(&["%2"], &jobs), Err(Problem::Over(2)));
        assert_eq!(for_foreground(&["%1"], &jobs), Ok(1));
        assert_eq!(for_foreground(&["%-"], &jobs), Ok(1));
        assert_eq!(for_foreground(&["%1", "%2"], &jobs), Err(Problem::NotASpec));
        assert_eq!(for_foreground(&[], &[]), Err(Problem::NoCurrent));
    }

    /// The coordinator's condition (a) and (c): a signal key reaches
    /// only the foreground job's programs still running - none with no
    /// foreground job (the shell at its prompt), and none once its
    /// programs have all ended.
    #[test]
    fn a_signal_key_reaches_only_running_foreground_programs() {
        assert!(signal_targets(None).is_empty());
        assert_eq!(signal_targets(Some(&[None, Some(0), None])), vec![0, 2]);
        assert!(signal_targets(Some(&[Some(0), Some(130)])).is_empty());
        assert!(signal_targets(Some(&[])).is_empty());
    }

    /// The coordinator's rule (k45-shell-1): a pipeline is stopped only
    /// when every program still there has stopped.
    #[test]
    fn a_pipeline_is_stopped_only_when_all_its_programs_still_there_are() {
        // One program.
        assert_eq!(state(&[None], &[false]), State::Running);
        assert_eq!(state(&[None], &[true]), State::Stopped);
        assert_eq!(state(&[Some(0)], &[false]), State::Over);
        // One stopped, one ended: stopped.
        assert_eq!(state(&[None, Some(0)], &[true, false]), State::Stopped);
        assert_eq!(state(&[Some(141), None], &[false, true]), State::Stopped);
        // One stopped, one still running: running.
        assert_eq!(state(&[None, None], &[true, false]), State::Running);
        assert_eq!(state(&[None, None, None], &[true, true, false]), State::Running);
        // All stopped; all ended.
        assert_eq!(state(&[None, None], &[true, true]), State::Stopped);
        assert_eq!(state(&[Some(0), Some(1)], &[true, true]), State::Over);
        // Nothing said of a program: running.
        assert_eq!(state(&[None, None], &[true]), State::Running);
        assert_eq!(state(&[], &[]), State::Over);
    }

    #[test]
    fn bg_takes_only_a_stopped_job_and_fg_a_stopped_or_running_one() {
        let jobs = [
            Listed { number: 1, text: "sleep 50", over: false, stopped: true },
            Listed { number: 2, text: "make", over: false, stopped: false },
            Listed { number: 3, text: "echo hi", over: true, stopped: false },
        ];
        assert_eq!(for_background(&["%1"], &jobs), Ok(1));
        assert_eq!(for_background(&["%2"], &jobs), Err(Problem::Running(2)));
        assert_eq!(for_background(&["%3"], &jobs), Err(Problem::Over(3)));
        assert_eq!(for_background(&[], &jobs), Err(Problem::Over(3)));
        assert_eq!(for_background(&[], &jobs[..2]), Err(Problem::Running(2)));
        assert_eq!(for_background(&["%-"], &jobs[..2]), Ok(1));
        assert_eq!(for_foreground(&["%1"], &jobs), Ok(1));
        assert_eq!(for_foreground(&["%2"], &jobs), Ok(2));
        assert_eq!(for_background(&["%9"], &jobs), Err(Problem::NoSuch));
    }

    #[test]
    fn every_problem_is_said() {
        for problem in [Problem::NotASpec, Problem::NoSuch, Problem::Ambiguous, Problem::NoCurrent, Problem::Over(4), Problem::Running(2)] {
            assert!(!describe(problem).is_empty());
        }
        assert_eq!(describe(Problem::Over(4)), "job 4 has already ended");
        assert_eq!(describe_for("9", Problem::NoSuch), "no job 9 (see jobs)");
        assert_eq!(describe_for("%9", Problem::NoSuch), "no job 9 (see jobs)");
        assert_eq!(describe_for("%vi", Problem::NoSuch), "no such job (see jobs)");
    }
}
