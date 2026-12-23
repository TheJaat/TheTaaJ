//! taaj-sh-host - TheTaaJ's shell language (libc/src/sh.rs, the very
//! file `sh` on TheTaaJ is made of) running a script on the host, with
//! the host's programs (selfbuild-2).
//!
//!   taaj-sh-host FILE [ARGUMENT...]
//!
//! What it is for: a script written for TheTaaJ's sh - the C library's
//! build, tools/selfbuild-libc.py's - run on the host as TheTaaJ's sh
//! would read and expand it, so the host can show it does what the
//! Makefile does before a boot. The language is all sh.rs's; this file
//! is only the `System` it asks things of, and only what such a script
//! needs: one program at a time (a pipeline of more than one, `$(...)`,
//! wildcards and `&` are refused, by name), redirections to files,
//! `cd`, `test -d`. Built by make libc-build-host-test:
//!   rustc --edition 2021 -O tools/taaj-sh-host.rs -o build/selfbuild/taaj-sh-host

#[path = "../libc/src/sh.rs"]
#[allow(dead_code)]
mod sh;

use sh::{Command, Kind, Redirection, Shell, System};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::process::Stdio;

/// Where one of the shell's own descriptors writes: the host's, or a
/// file a redirection opened.
#[derive(Clone)]
enum Target {
    Host,
    To(std::sync::Arc<File>),
}

struct Host {
    out: [Target; 3],
}

impl Host {
    fn refuse(&mut self, what: &str) -> i32 {
        eprintln!("taaj-sh-host: {what}: not in this host runner (the script is meant to need none)");
        2
    }

    fn open(path: &str, append: bool) -> Result<File, String> {
        let mut options = OpenOptions::new();
        options.write(true).create(true);
        if append {
            options.append(true);
        } else {
            options.truncate(true);
        }
        options.open(path).map_err(|e| format!("{path}: {e}"))
    }
}

impl System for Host {
    type Saved = [Target; 3];

    fn pipeline(&mut self, commands: &[Command]) -> i32 {
        let [command] = commands else {
            return self.refuse("a pipeline");
        };
        if command.shell.is_some() {
            return self.refuse("a builtin or function run by a copy of the shell");
        }
        let Some((program, arguments)) = command.words.split_first() else {
            return 0;
        };
        let mut child = std::process::Command::new(program);
        child.args(arguments).env_clear();
        for entry in &command.environment {
            if let Some((name, value)) = entry.split_once('=') {
                child.env(name, value);
            }
        }
        let mut out = self.out.clone();
        let mut input: Option<File> = None;
        for redirection in &command.redirections {
            match redirection {
                Redirection::Out { fd: fd @ (1 | 2), path, append } => match Host::open(path, *append) {
                    Ok(file) => out[*fd as usize] = Target::To(std::sync::Arc::new(file)),
                    Err(e) => {
                        eprintln!("taaj-sh-host: {e}");
                        return 1;
                    }
                },
                Redirection::In { fd: 0, path } => match File::open(path) {
                    Ok(file) => input = Some(file),
                    Err(e) => {
                        eprintln!("taaj-sh-host: {path}: {e}");
                        return 1;
                    }
                },
                Redirection::Copy { fd: 2, to: 1 } => out[2] = out[1].clone(),
                Redirection::Copy { fd: 1, to: 2 } => out[1] = out[2].clone(),
                other => return self.refuse(&format!("the redirection {other:?}")),
            }
        }
        let stdio = |target: &Target| -> std::io::Result<Stdio> {
            Ok(match target {
                Target::Host => Stdio::inherit(),
                Target::To(file) => Stdio::from(file.try_clone()?),
            })
        };
        match (stdio(&out[1]), stdio(&out[2])) {
            (Ok(o), Ok(e)) => {
                child.stdout(o).stderr(e);
            }
            _ => return 1,
        }
        if let Some(file) = input {
            child.stdin(file);
        }
        match child.status() {
            Ok(status) => match status.code() {
                Some(code) => code & 255,
                None => {
                    use std::os::unix::process::ExitStatusExt;
                    128 + status.signal().unwrap_or(0)
                }
            },
            Err(e) => {
                eprintln!("taaj-sh-host: {program}: {e}");
                127
            }
        }
    }

    fn capture(&mut self, _command: &Command) -> (String, i32) {
        (String::new(), self.refuse("$(...)"))
    }

    // None found: the word stays as it is, as POSIX has it. (`[ -d x ]`
    // asks this of `[`.) A script for this runner has no wildcards.
    fn glob(&mut self, pattern: &str) -> Vec<String> {
        if pattern.contains(['*', '?']) {
            eprintln!("taaj-sh-host: the wildcard {pattern} is left as it is");
        }
        Vec::new()
    }

    fn chdir(&mut self, path: &str) -> Result<(), String> {
        std::env::set_current_dir(path).map_err(|e| format!("{path}: {e}"))
    }

    fn cwd(&mut self) -> String {
        std::env::current_dir().map(|p| p.display().to_string()).unwrap_or_default()
    }

    fn kind(&mut self, path: &str) -> Option<Kind> {
        let meta = std::fs::metadata(path).ok()?;
        Some(if meta.is_dir() { Kind::Directory } else { Kind::File { size: meta.len() } })
    }

    fn write(&mut self, fd: u32, text: &str) {
        self.write_bytes(fd, text.as_bytes());
    }

    fn write_bytes(&mut self, fd: u32, bytes: &[u8]) {
        let target = self.out.get(fd as usize).cloned().unwrap_or(Target::Host);
        let _ = match target {
            Target::Host if fd == 2 => std::io::stderr().write_all(bytes),
            Target::Host => std::io::stdout().write_all(bytes),
            Target::To(file) => (&*file).write_all(bytes),
        };
    }

    fn read_line(&mut self) -> Option<String> {
        let mut line = String::new();
        match std::io::stdin().read_line(&mut line) {
            Ok(0) | Err(_) => None,
            Ok(_) => Some(line.trim_end_matches('\n').to_string()),
        }
    }

    fn redirect(&mut self, redirections: &[Redirection], save: bool) -> Result<Self::Saved, String> {
        let saved = self.out.clone();
        for redirection in redirections {
            match redirection {
                Redirection::Out { fd: fd @ (1 | 2), path, append } => match Host::open(path, *append) {
                    Ok(file) => self.out[*fd as usize] = Target::To(std::sync::Arc::new(file)),
                    Err(e) => {
                        if save {
                            self.out = saved;
                        }
                        return Err(e);
                    }
                },
                Redirection::Copy { fd: 2, to: 1 } => self.out[2] = self.out[1].clone(),
                Redirection::Copy { fd: 1, to: 2 } => self.out[1] = self.out[2].clone(),
                other => {
                    if save {
                        self.out = saved;
                    }
                    return Err(format!("the redirection {other:?} is not in this host runner"));
                }
            }
        }
        Ok(saved)
    }

    fn restore(&mut self, saved: Self::Saved) {
        self.out = saved;
    }

    fn pid(&self) -> i32 {
        std::process::id() as i32
    }
}

fn main() {
    let mut arguments: Vec<String> = std::env::args().skip(1).collect();
    if arguments.is_empty() {
        eprintln!("usage: taaj-sh-host FILE [ARGUMENT...]");
        std::process::exit(2);
    }
    let file = arguments.remove(0);
    let script = match std::fs::read(&file) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(e) => {
            eprintln!("taaj-sh-host: {file}: {e}");
            std::process::exit(2);
        }
    };
    let environment: Vec<String> = std::env::vars().map(|(name, value)| format!("{name}={value}")).collect();
    let mut shell = Shell::new(Host { out: [Target::Host, Target::Host, Target::Host] }, &environment, file, arguments);
    let status = shell.run(&script);
    std::process::exit(status);
}
