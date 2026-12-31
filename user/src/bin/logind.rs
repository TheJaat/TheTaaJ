//! logind - logging in from another machine (K185 step 4, logind-1;
//! `docs/design/k185-terminal-and-login.md`, sections 4 and 5).
//!
//! A service of init's. It serves "login.remote" (idl/login.idl), which
//! init gives the machine's sshd only. sshd carries an SSH connection's
//! bytes; logind decides whose session it may start, and starts it. So
//! sshd holds no user's files, no `keyring.admin`, no `registry.give`:
//! a broken sshd can start no one's session without a fresh signature by
//! a key in that user's list (section 4.1).
//!
//! **Check** - would this key let this user in? - is answered from the
//! user list and their key list, at most `CHECKS_PER_MINUTE` a name.
//!
//! **Shell** and **Exec** start a session, only if:
//!   - users were made (U5: with none, nobody comes in), and the user is
//!     in the list;
//!   - an administrator only while the setting `ssh.admins` is `yes`
//!     (U2: off until a setting turns it on - read at each start, and
//!     off if settingsd does not answer);
//!   - the key is in `etc/ssh/authorized/NAME` (U1);
//!   - the proof - the bytes the client signed and its signature, which
//!     sshd passes on - names this user, `ssh-connection`, `publickey`
//!     and this key, and is the key's signature (`users::remote`);
//!   - its session id was not accepted before (a replay);
//!   - its session id was signed by this machine's host key just now:
//!     keyd's `Fresh` on keyring.admin (step 7, keyhost-1; T4) - yes once,
//!     for an exchange hash a key on keyring.host signed in the last 2
//!     minutes. No, keyd silent, or no keyring.admin: refused;
//!   - there is room: 4 sessions a user, 16 in all (U6).
//!
//! **The session** is the user's, as a console log-in's is
//! (`taaj::session`, one rule for both): their view of the disk as
//! `files` and `files.look`, their own `/tmp`, and of the rest only
//! REMOTE_NAMES (U3: a shell only - no windows, sound, sticks or battery
//! watch), started through init in their home, with no right to write
//! the kernel's log, in a group of its own among the sessions. It is not
//! written into `var/session` (who is at the keyboard). A Shell is the
//! built-in shell on the pty's two ends; an Exec is `sh -c COMMAND` on
//! three streams.
//!
//! **A sealed group** (login-followups-1, as the console's session since
//! login-screen-1): each session is a group of processes that logind
//! makes, and holds alone with KILL. Its `init` is a start channel init
//! binds to the group (BIND on "init.bind.remote", logind's alone), so
//! everything the session starts - and everything that starts - goes in
//! the group, a process group of its own (setpgid) among them. The group
//! is kept in logind's hold as "session.ID" before anything is started
//! in it: a logind started again after a crash ends what it finds there
//! before it serves anyone, and init does if it gives up on logind.
//!
//! **Its end**: the session's program ends (`exit`), or sshd closes the
//! session's channel (the client went, or sshd ended), or logind is
//! stopped. Its program's end is told at once (Ended, with its status).
//! Then, whatever is left of the session is ended in `users::logoff`'s
//! order, as a console Log off's: the start channel sealed (nothing more
//! started), the session's hold on the key ring let go of (keyd's Leave:
//! locked if no other session of the user holds it), SIGTERM to the
//! group, up to 2 s, then the group sealed and every process in it
//! killed - one that ignores SIGTERM, and one in a group set apart, too -
//! until it counts none. Only then is the session counted out and its
//! files' key taken back: nothing it started outlives it.
//!
//! **Their key ring and files' key** (step 6, logind-2; design 4.5):
//!   - their ring unlocked already (a session of theirs at the PC, or
//!     another over SSH): joined (keyd's Join on keyring.admin, no
//!     password) and given to the session as `keyring`;
//!   - locked, on a disk with per-user keys (K184), for a shell: their
//!     password asked on the session's own terminal, before the shell
//!     starts, no echo, PASSWORD_TRIES tries in PASSWORD_WAIT - their
//!     ring unlocked by it (keyd's Session) as the console's log-in does;
//!   - locked, for a command (no terminal): refused LOCKED (U4);
//!   - on a disk without per-user keys, a locked ring is not asked for:
//!     the session has no `keyring`, its files are readable as they are.
//!
//! With the ring, on a keyed disk, the key their files are sealed with
//! is given to the file service for the session (`taaj::session`'s
//! files_key_give, the console's code) and taken back at its end.
//!
//! **Fresh** (step 7, keyhost-1): the session id is the connection's
//! first exchange hash H, which only the machine's host key signs - in
//! keyd, through keyring.host, never in sshd. keyd remembers each H it
//! signed for 2 minutes and says yes to it once. So a proof captured
//! before logind started again, which its own list of used ids has
//! forgotten, is refused too - unless whoever shows it can have keyd
//! sign that H again, which only a holder of keyring.host (sshd) can
//! (the limit, in journal NNN-keyhost-1). The list is kept as well, as a
//! second line. The machine's sshd (sshd-4's `sshd` service) signs H
//! through keyring.host since sshd-k7; an sshd that signed any other way
//! would have no H recorded, and every log-in through it refused here:
//! fail closed.
//!
//! Not yet: a thread per session asked for a password. It is asked in
//! logind's one loop, so other requests wait while someone types (at
//! most PASSWORD_WAIT).
//!
//! Users are named in the log by their number, never their name: what
//! was typed at a log-in is nobody's business but the log-in's
//! (login.rs). An unknown name is "an unknown name".

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use protocols::login::{self as wire, Answer, Ended, Request};
use taaj::files::{FileError, Files, Status};
use taaj::keyring::Keyring;
use taaj::services::Services;
use taaj::start::{ForSession, Given};
use taaj::{println, Handle};
use users::logoff::{Do, LogOff};
use users::remote::{self, Checks, Refusal, Sessions, Used};
use users::{Read, Start, User};

taaj::program!(main);

/// What a remote session is given besides its files (U3, the user's
/// decision of 2026-12-21: a shell only): starting programs, their
/// prepared images, the network, /dev and the settings to read. Not
/// `windows`, `screen.text`, `audio`, `mnt.look` or `power.watch`: a
/// remote user does not draw on, sound in, or read the sticks of the PC
/// in front of someone else.
/// And /system, read-only (`packages`; the user's decision of
/// 2026-12-22, users-system-1): the signed packages in use, which a
/// developer's compiler over SSH needs (M4) and nobody can change.
const REMOTE_NAMES: &[&str] = &["init", "imaged", "net", "dev", "settings", "packages"];
// No name only an administrator's session has (settings-guard-1:
// settings.admin, which changes ssh.admins - an administrator over SSH
// too gets REMOTE_NAMES): checked as it is built.
const _: () = assert!(taaj::session::none_admin_only(REMOTE_NAMES));

/// The setting that lets administrators log in over SSH (U2): `yes`, or
/// they may not.
const ADMINS_SETTING: &str = "ssh.admins";
/// A password asked on a session's terminal (step 6): this many tries,
/// all within this long - then the log-in is refused.
const PASSWORD_TRIES: u32 = 3;
const PASSWORD_WAIT: u64 = 60 * abi::TICKS_PER_SECOND;
/// The longest password read (the console's log-in takes as long).
const PASSWORD_MAX: usize = 256;
/// How long settingsd is given to answer it at a start.
const SETTING_PATIENCE: u64 = abi::TICKS_PER_SECOND;

/// How long a keep of a session's group in the hold may stay owed (init's
/// queue full) before the session is refused (login-followups-1).
const KEEP_PATIENCE: u64 = 10 * abi::TICKS_PER_SECOND;
/// How long init's answer to BIND is waited for.
const BIND_PATIENCE: u64 = 10 * abi::TICKS_PER_SECOND;
/// The prefix of a session's record in the hold (login-followups-1):
/// "session.ID". init seals and ends the groups kept under it if it gives
/// up on logind (init.rs's SESSION_HELD).
const SESSION_KEPT: &str = "session.";
/// How many ticks `end_group` asks the kernel to kill a sealed group
/// again before it gives up (as init's own end_group).
const GROUP_END_LOOKS: u32 = 100;
/// How many times a hold that does not answer is asked about sessions a
/// logind before left (a second apart) before logind gives up and ends.
const LEFT_TRIES: u32 = 30;

/// The statuses of an Answer (idl/login.idl).
const OK: u8 = 0;
const REFUSED: u8 = 1;
const LOCKED: u8 = 2;
const BAD: u8 = 3;
const FAILED: u8 = 4;

/// The longest command taken (the rest of a 16 KiB message, less init's
/// own words around it).
const COMMAND_MAX: usize = 8 * 1024;

/// What a session is given of its user's keys (step 6): their ring's
/// channel, for its `keyring` (send only), logind's own copy of it, for
/// keyd's Leave at its end (login-followups-1), and their files' key's
/// hold and the file service's number for it, for `files_key_take`.
struct RingAndKey {
    given: Option<Handle>,
    own: Option<Handle>,
    files_key: Option<(Handle, u32)>,
}

/// A session's group and start channel, before its program is started
/// (login-followups-1, `Logind::seal_group`): the group, with KILL; the
/// start channel init bound to it; its control end (SEAL); and the name
/// it is kept under in the hold.
struct Bound {
    group: Handle,
    starts: Handle,
    control: Handle,
    record: String,
}

/// A session logind started and waits for.
struct Live {
    /// Its number in `Sessions`.
    id: u64,
    /// Whose.
    user: u32,
    /// Its program, until its end is told (Ended).
    process: Option<Handle>,
    /// The session's channel: Ended goes here; sshd closing it ends the
    /// session. None once sshd closed it.
    channel: Option<Handle>,
    /// Their files' key given for this session (step 6): the hold and
    /// the file service's number, taken back at its end.
    files_key: Option<(Handle, u32)>,
    /// The session's group (login-followups-1), with KILL: logind's alone.
    group: Handle,
    /// The control end of the start channel bound to the group, until
    /// SEAL is answered (or it could not be sent).
    control: Option<Handle>,
    /// logind's own copy of the session's ring channel: keyd's Leave on
    /// it at the end, then closed.
    ring: Option<Handle>,
    /// Its record in the hold ("session.ID"), forgotten once the group
    /// counts none.
    record: String,
    /// Its end, once begun: `users::logoff`'s steps, and the group's last
    /// count.
    off: Option<(LogOff, u32)>,
    /// A seal of the group refused was said (it is asked again).
    seal_failed_said: bool,
}

struct Logind {
    files: Files,
    services: Services,
    /// "init.bind.remote" (login-followups-1): each session's start
    /// channel bound to its group. None: nobody is let in.
    bind: Option<Handle>,
    /// logind's hold (K146): each session's group kept there for its
    /// life. None: nobody is let in.
    hold: Option<taaj::hold::Hold>,
    settings: Option<Handle>,
    /// keyd's keyring.admin (step 6): users' rings joined or unlocked,
    /// their files' keys. None: sessions go on without a ring.
    admin: Option<Keyring>,
    checks: Checks,
    used: Used,
    sessions: Sessions,
    live: Vec<Live>,
}

fn close_all(handles: impl IntoIterator<Item = Handle>) {
    for handle in handles {
        let _ = taaj::close(handle);
    }
}

fn answer(to: Handle, status: u8) {
    let mut out = [0u8; 4];
    if let Some(n) = (Answer { status }).encode(&mut out) {
        let _ = taaj::send(to, &out[..n], &[]);
    }
}

fn now_ms() -> u64 {
    taaj::monotonic_ns() / 1_000_000
}

/// `group` (with KILL) sealed and every process in it killed, asked
/// again a tick apart until it counts none: true then; false for a group
/// that cannot be sealed (not one, or no KILL), never taken for empty.
fn end_group(group: Handle) -> bool {
    let mut said = false;
    for _ in 0..GROUP_END_LOOKS {
        match taaj::job_terminal_seal(group) {
            Ok(0) => return true,
            Ok(left) => {
                if !core::mem::replace(&mut said, true) {
                    println!("[logind] a session's group: {left} processes still counted after the kill - asked again");
                }
                taaj::sleep(1);
            }
            Err(error) => {
                println!("[logind] WARNING: a session's group could not be sealed ({error:?})");
                return false;
            }
        }
    }
    // Never taken for ended: the caller keeps its record (a session not
    // begun stays in the hold for the next logind or init's give-up; a
    // session left by a logind before keeps this one from serving).
    println!("[logind] WARNING: a session's group still counts processes after {GROUP_END_LOOKS} ticks of kills - given up on here");
    false
}

/// A user, by name, for the log: their number, or "an unknown name".
fn said(start: &Start, name: &str) -> String {
    match start {
        Start::Login { users, .. } => users.iter().find(|user| user.name == name).map_or(String::from("an unknown name"), |user| format!("user {}", user.number)),
        _ => String::from("an unknown name"),
    }
}

/// A line typed on a session's terminal (step 6's password): the pieces
/// on its keys channel until one ends with Enter, before `deadline`.
/// None for Ctrl+C or Ctrl+D, a line over PASSWORD_MAX, the terminal
/// gone, or no line in time. Marks (a piece starting with a zero byte,
/// RESIZED) are not typing and are passed over; handles are closed. What
/// was read is wiped, but for the line given back.
fn read_line(keys: Handle, deadline: u64) -> Option<Vec<u8>> {
    let mut line: Vec<u8> = Vec::new();
    let mut piece = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    let mut handles = [0 as Handle; abi::MESSAGE_HANDLES_MAX as usize];
    let result = loop {
        let Ok((n, count)) = taaj::receive_until(keys, &mut piece, &mut handles, deadline) else { break None };
        close_all(handles[..count].iter().copied());
        // A raw mode's Ctrl+C or Ctrl+D comes marked (LITERAL): the
        // mark off; any other mark (RESIZED) is not typing.
        let typed = abi::stream::as_typed(&piece[..n]);
        if typed.first().is_none_or(|&byte| byte == 0) {
            continue;
        }
        let mut ended = false;
        for &byte in typed {
            match byte {
                b'\r' | b'\n' => {
                    ended = true;
                    break;
                }
                3 | 4 => {
                    crypto::ct::wipe(&mut line);
                    crypto::ct::wipe(&mut piece);
                    return None;
                }
                byte => line.push(byte),
            }
        }
        if line.len() > PASSWORD_MAX {
            break None;
        }
        if ended {
            break Some(core::mem::take(&mut line));
        }
    };
    crypto::ct::wipe(&mut piece);
    crypto::ct::wipe(&mut line);
    result
}

impl Logind {
    fn read(&self, path: &str, most: usize) -> Read {
        let mut bytes = Vec::new();
        let mut over = false;
        let got = self.files.read(path, |piece| {
            if bytes.len() + piece.len() > most {
                over = true;
            } else {
                bytes.extend_from_slice(piece);
            }
        });
        let read = match got {
            Ok(_) if !over => String::from_utf8(core::mem::take(&mut bytes)).map_or(Read::Unreadable, Read::Text),
            Ok(_) => Read::Unreadable,
            Err(FileError::Refused(Status::NotFound)) => Read::Missing,
            Err(_) => Read::Unreadable,
        };
        // The list's hashes are not kept past this.
        crypto::ct::wipe(&mut bytes);
        read
    }

    /// The user list as the console's log-in reads it: the list, its
    /// previous version, the mark that one was ever made.
    fn users(&self) -> Start {
        // A list of USERS_MAX lines of a few hundred bytes each, at most.
        const LIST_MAX: usize = 1 << 20;
        let made = self.read(&format!("/{}", users::MADE), 4096) != Read::Missing;
        users::start(&self.read(&format!("/{}", users::USERS), LIST_MAX), &self.read(&format!("/{}", users::OLD), LIST_MAX), made)
    }

    /// The keys in `name`'s list: none if it is not there or cannot be
    /// read (fail closed).
    fn listed(&self, name: &str) -> Vec<ssh::keys::PublicKey> {
        let Some(path) = remote::authorized_path(name) else { return Vec::new() };
        match self.read(&format!("/{path}"), remote::FILE_MAX) {
            Read::Text(text) => remote::listed(&text),
            _ => Vec::new(),
        }
    }

    /// Whether the setting lets administrators in: `yes`. Anything else
    /// - no such setting, no settingsd, no answer within SETTING_PATIENCE
    /// - is no.
    fn admins_allowed(&self) -> bool {
        let Some(settings) = self.settings else { return false };
        let mut message = [0u8; 4 + abi::settings::NAME_MAX];
        let Some(n) = (protocols::settings::Get { name: ADMINS_SETTING }).encode(&mut message) else { return false };
        let Ok((ours, theirs)) = taaj::channel_create() else { return false };
        if taaj::send(settings, &message[..n], &[theirs]).is_err() {
            close_all([ours, theirs]);
            return false;
        }
        let mut reply = [0u8; 256];
        let got = taaj::receive_until(ours, &mut reply, &mut [], taaj::ticks() + SETTING_PATIENCE);
        let _ = taaj::close(ours);
        matches!(got, Ok((n, _)) if n >= 1 && reply[0] == abi::settings::OK && reply[1..n].trim_ascii() == b"yes")
    }

    fn check(&mut self, request: &wire::Check) -> u8 {
        // 32 bytes an Ed25519 key, 65 a P-256 point (ssh-ecdsa-1).
        let Some(key) = ssh::keys::PublicKey::from_raw(request.key) else { return BAD };
        if !self.checks.allow(request.user, now_ms()) {
            println!("[logind] check: too many for one name in a minute: refused");
            return REFUSED;
        }
        let start = self.users();
        // Administrators are told no while the setting is off: the client
        // would only be refused at its start.
        let admins = self.admins_allowed();
        match remote::may_log_in(&start, request.user, &key, &self.listed(request.user), admins) {
            Ok(_) => OK,
            Err(_) => REFUSED,
        }
    }

    /// The checks every start makes (the module's header): the user, or
    /// why not - in the log, with the peer, never to the client.
    fn admit(&mut self, user: &str, peer: &str, key: &[u8], signature: &[u8], proof: &[u8]) -> Result<(User, u64), u8> {
        // The key: 32 bytes Ed25519, 65 a P-256 point on the curve; the
        // signature 64 raw bytes either way (ssh-ecdsa-1).
        let (Some(key), Ok(signature)) = (ssh::keys::PublicKey::from_raw(key), <[u8; 64]>::try_from(signature)) else { return Err(BAD) };
        // The peer is sshd's text: shown only as an address may be
        // written, never as lines of its own in the log.
        let peer = if !peer.is_empty() && peer.bytes().all(|b| b.is_ascii_alphanumeric() || b".:[]%-".contains(&b)) { peer } else { "an address not shown" };
        let start = self.users();
        let refused = |why: Refusal| {
            println!("[logind] {} from {peer}, key {}: refused - {}", said(&start, user), key.fingerprint(), why.describe());
            REFUSED
        };
        let admins = self.admins_allowed();
        let found = remote::may_log_in(&start, user, &key, &self.listed(user), admins).map_err(refused)?.clone();
        let id = remote::check_proof(user, &key, proof, &signature).map_err(|why| refused(Refusal::Proof(why)))?;
        if !self.used.take(&id) {
            return Err(refused(Refusal::Replayed));
        }
        // Step 7 (T4): signed by this machine's host key just now, in
        // keyd. Asked after the local list, so a replay logind still
        // remembers costs keyd nothing; keyd's record is used up here.
        remote::signed_just_now(self.admin.as_ref().map(|admin| admin.fresh(&id))).map_err(refused)?;
        let session = self.sessions.begin(found.number).map_err(refused)?;
        println!("[logind] user {} from {peer}, key {}: logged in (session {session}){}", found.number, key.fingerprint(), if found.admin { ", an administrator" } else { "" });
        Ok((found, session))
    }

    /// Sessions a logind before this one left running (it crashed, and
    /// init started this one; login-followups-1): every group kept in the
    /// hold as "session.ID" sealed and every process in it ended, before
    /// anyone is let in: true once none is left. Fail closed: a hold that
    /// does not answer is asked again (LEFT_TRIES times, a second apart),
    /// never taken for "nothing kept"; a record without its group, or a
    /// group that cannot be sealed, is false - logind then ends without
    /// letting anyone in, and init, starting it again until it gives up,
    /// seals and kills every group its hold kept (`let_go_of_hold`).
    fn end_left_sessions(&self) -> bool {
        // No hold: what a logind before left cannot be looked for - and
        // nobody is let in without one anyway (`seal_group`). Ending,
        // init's restarts run out and its give-up ends them.
        let Some(hold) = self.hold.as_ref() else { return false };
        let mut tries = 0;
        let names = loop {
            match hold.list_answered(SESSION_KEPT) {
                Ok(names) => break names,
                Err(error) => {
                    tries += 1;
                    println!("[logind] the hold did not answer ({error:?}): sessions left running are looked for again");
                    if tries >= LEFT_TRIES || taaj::stop::asked() {
                        return false;
                    }
                    taaj::sleep(abi::TICKS_PER_SECOND);
                }
            }
        };
        for name in names {
            let mut tries = 0;
            let kept = loop {
                match hold.take_answered(&name) {
                    Ok(kept) => break kept,
                    Err(error) => {
                        tries += 1;
                        println!("[logind] the hold did not answer for {name} ({error:?}): asked again");
                        if tries >= LEFT_TRIES || taaj::stop::asked() {
                            return false;
                        }
                        taaj::sleep(abi::TICKS_PER_SECOND);
                    }
                }
            };
            // Forgotten meanwhile: nothing of it is kept.
            let Some((data, handles)) = kept else { continue };
            let number = data.get(..4).and_then(|bytes| bytes.try_into().ok()).map(u32::from_le_bytes);
            let ended = !handles.is_empty() && handles.iter().all(|&group| end_group(group));
            close_all(handles);
            if !ended {
                println!("[logind] WARNING: {name}, left running, could not be ended: nobody is let in over SSH");
                return false;
            }
            hold.forget(&name);
            println!("[logind] user {}'s {name}, left running by the logind before this one, ended: every process of it", number.unwrap_or(0));
        }
        true
    }

    /// The session's group, its start channel bound to it on
    /// init.bind.remote, and its record in the hold (login-followups-1) -
    /// or why not, nothing left made.
    fn seal_group(&self, user: &User, session: u64) -> Result<Bound, &'static str> {
        let (Some(bind), Some(hold)) = (self.bind, self.hold.as_ref()) else { return Err("no init.bind.remote or no hold to keep it in") };
        // Beside logind, never around it; logind alone holds it with KILL.
        let group = taaj::sched_group_create(None).map_err(|_| "no group of processes for it")?;
        let fail = |why: &'static str, handles: &[Handle]| {
            close_all(handles.iter().copied());
            let _ = end_group(group);
            let _ = taaj::close(group);
            Err(why)
        };
        let Ok(copy) = taaj::duplicate(group, taaj::rights::DUPLICATE | taaj::rights::TRANSFER) else { return fail("the group could not be copied", &[]) };
        let Ok((answer, theirs)) = taaj::channel_create() else { return fail("no channel for init's answer", &[copy]) };
        if taaj::send(bind, abi::init::BIND, &[copy, theirs]).is_err() {
            return fail("init did not take its start channel", &[copy, theirs, answer]);
        }
        let mut reply = [0u8; 64];
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        let got = taaj::receive_until(answer, &mut reply, &mut handles, taaj::ticks() + BIND_PATIENCE);
        let _ = taaj::close(answer);
        let (starts, control) = match got {
            Ok((n, 2)) if &reply[..n] == abi::init::BOUND => (handles[0], handles[1]),
            Ok((_, count)) => return fail("init refused its start channel", &handles[..count]),
            Err(_) => return fail("init did not answer for its start channel", &[]),
        };
        // Kept before anything is started in it; kept means sent and read
        // back with this very group in it (the console's rule).
        let record = format!("{SESSION_KEPT}{session}");
        let kept = hold.keep_checked(&record, &user.number.to_le_bytes(), &[group]) && {
            let until = taaj::ticks() + KEEP_PATIENCE;
            loop {
                hold.flush_owed();
                if !hold.owes(&record) {
                    break match hold.take_answered(&record) {
                        Ok(Some((_, kept))) => {
                            let same = matches!(kept[..], [copy] if taaj::job_terminal_within(copy, group) == Ok(true) && taaj::job_terminal_within(group, copy) == Ok(true));
                            close_all(kept);
                            same
                        }
                        _ => false,
                    };
                }
                if taaj::ticks() >= until {
                    break false;
                }
                taaj::sleep(1);
            }
        };
        if !kept {
            hold.forget(&record);
            return fail("its group could not be kept in the hold", &[starts, control]);
        }
        Ok(Bound { group, starts, control, record })
    }

    /// The session's names and its program started in its group (`bound`):
    /// the process, or why not (and the session counted out, its group
    /// ended and forgotten). `given`'s handles are handed over whatever
    /// happens; `bound`'s start channel is closed, and its group and
    /// control end are the caller's again only on success.
    /// `command` None starts their shell; `term` is a shell's TERM; `extra`
    /// are names the session gets besides REMOTE_NAMES (its key ring).
    #[allow(clippy::too_many_arguments)]
    fn start(&mut self, user: &User, session: u64, bound: &Bound, command: Option<&str>, term: &str, given: Given, mut extra: Vec<(&'static str, Handle)>) -> Result<Handle, &'static str> {
        let fail = |this: &mut Self, why: &'static str| {
            this.sessions.end(session);
            println!("[logind] user {}'s session {session}: not started - {why}", user.number);
            Err(why)
        };
        let home = user.home();
        let who = taaj::session::Who { number: user.number, home: &home };
        let label = format!("ssh-{}-{session}", user.number);
        // Its `init` is the start channel bound to its group, never
        // logind's own (login-followups-1).
        let Ok(init) = taaj::duplicate(bound.starts, taaj::rights::SEND | taaj::rights::DUPLICATE | taaj::rights::TRANSFER) else {
            close_all([given.input, given.output, given.error].into_iter().flatten().chain(extra.iter().map(|&(_, handle)| handle)));
            return fail(self, "its start channel could not be copied");
        };
        extra.push(("init", init));
        let wanted: Vec<&str> = REMOTE_NAMES.iter().copied().filter(|&name| name != "init").collect();
        let names = match taaj::session::names(&self.files, &self.services, who, extra, &wanted, &label, "logind") {
            Ok(names) => names,
            Err(why) => {
                close_all([given.input, given.output, given.error].into_iter().flatten());
                return fail(self, why);
            }
        };
        let directory = format!("/{home}");
        // What a log-in sets (OpenSSH's sshd too): who and where.
        let mut environment = alloc::vec![format!("HOME={directory}"), format!("USER={}", user.name), format!("LOGNAME={}", user.name)];
        if command.is_none() && !term.is_empty() {
            environment.push(format!("TERM={term}"));
        }
        let words: Vec<&str> = environment.iter().map(String::as_str).collect();
        let for_session = ForSession { init: bound.starts, names, directory: &directory };
        let started = match command {
            None => taaj::start::start_for_session("shell", None, &[], &words, given, for_session),
            Some(command) => taaj::start::start_for_session("sh", Some(&self.files), &["-c", command], &words, given, for_session),
        };
        match started {
            Ok(process) => Ok(process),
            Err(why) => {
                println!("[logind] user {}'s session {session}: init: {why}", user.number);
                fail(self, "its program did not start")
            }
        }
    }

    /// The user's key ring and files' key for a session (step 6; design
    /// 4.5): their ring's channel for the session's `keyring` (send only)
    /// and the files' key's hold, or LOCKED for a command whose files
    /// cannot be opened, REFUSED for a password not given. `terminal` is
    /// a shell's (keys, screen): where a password may be asked.
    fn ring(&mut self, user: &User, terminal: Option<(Handle, Handle)>) -> Result<RingAndKey, u8> {
        let none = RingAndKey { given: None, own: None, files_key: None };
        let Some(admin) = self.admin.as_ref() else { return Ok(none) };
        let keyed = taaj::session::keyed_volume(&self.files, user.number, "logind");
        let ring = match admin.join(user.number) {
            Ok(ring) => {
                println!("[logind] user {}'s key ring: joined (it was unlocked)", user.number);
                Some(ring)
            }
            Err(error) if error.status() == Some(taaj::keyring::LOCKED) => match (keyed, terminal) {
                // Their files are sealed and need it: asked for.
                (Some(_), Some((keys, screen))) => match self.ask_password(user, keys, screen) {
                    Some(ring) => Some(ring),
                    None => return Err(REFUSED),
                },
                (Some(_), None) => {
                    println!("[logind] user {}'s files are locked, and a command has no terminal to ask on: refused (U4)", user.number);
                    return Err(LOCKED);
                }
                // A plain disk: their files are readable without it.
                (None, _) => {
                    println!("[logind] user {}'s key ring is locked: the session goes on without it", user.number);
                    None
                }
            },
            // No ring yet (they never logged in at the PC): nothing sealed
            // with one either.
            Err(error) if error.status() == Some(taaj::keyring::NO_SUCH) => None,
            Err(error) => {
                println!("[logind] user {}'s key ring: keyd: {}", user.number, error.describe());
                None
            }
        };
        let Some(ring) = ring else { return Ok(none) };
        let files_key = keyed.and_then(|volume| taaj::session::files_key_give(&self.files, admin, user.number, &volume, "logind"));
        // The session may only send on it (as the console's log-in gives
        // it). logind keeps the channel itself, for keyd's Leave at the
        // session's end (login-followups-1).
        let channel = ring.into_channel();
        let given = taaj::duplicate(channel, taaj::rights::SEND | taaj::rights::DUPLICATE | taaj::rights::TRANSFER).ok();
        if given.is_none() {
            println!("[logind] user {}'s key ring: its channel could not be copied", user.number);
        }
        Ok(RingAndKey { given, own: Some(channel), files_key })
    }

    /// Their password asked on the session's own terminal (step 6), its
    /// ring unlocked by it with keyd's Session: the ring, or None (wrong
    /// PASSWORD_TRIES times, not typed in PASSWORD_WAIT, Ctrl+C or
    /// Ctrl+D, or keyd refused). The terminal is put back as a terminal
    /// starts before the shell gets it. The password is wiped.
    fn ask_password(&self, user: &User, keys: Handle, screen: Handle) -> Option<Keyring> {
        let admin = self.admin.as_ref()?;
        let deadline = taaj::ticks() + PASSWORD_WAIT;
        let say = |text: &str| taaj::write_to_display(screen, text.as_bytes());
        let mut ring = None;
        for _ in 0..PASSWORD_TRIES {
            say(&format!("Password for {}'s files: ", user.name));
            // A line, not shown, Ctrl+C still a signal (as the console's).
            let _ = taaj::send(screen, &[abi::display::MODE, abi::display::MODE_CANONICAL | abi::display::MODE_SIGNALS], &[]);
            let _ = taaj::send(screen, &[abi::display::READ], &[]);
            let typed = read_line(keys, deadline);
            let _ = taaj::send(screen, &[abi::display::MODE, abi::display::MODE_DEFAULT], &[]);
            say("\n");
            let Some(mut password) = typed else {
                println!("[logind] user {}'s password: not typed", user.number);
                break;
            };
            let unlocked = admin.session(user.number, &password);
            crypto::ct::wipe(&mut password);
            match unlocked {
                Ok((got, made)) => {
                    println!("[logind] user {}'s key ring {} by the password typed", user.number, if made { "made" } else { "unlocked" });
                    ring = Some(got);
                    break;
                }
                Err(error) if error.status() == Some(taaj::keyring::FORGED) => {
                    println!("[logind] user {}'s password: wrong", user.number);
                    say("Wrong password.\n");
                }
                // keyd's wait after a wrong password ("too soon after a
                // wrong password": 1 s, doubled for each one after) - a
                // try spent, not the log-in ended.
                Err(error) if error.status() == Some(taaj::keyring::REFUSED) => {
                    println!("[logind] user {}'s key ring: keyd: {}", user.number, error.describe());
                    say(&format!("Not now: {}. Try again.\n", error.describe()));
                }
                Err(error) => {
                    println!("[logind] user {}'s key ring: keyd: {}", user.number, error.describe());
                    say(&format!("Your files cannot be unlocked now: {}.\n", error.describe()));
                    break;
                }
            }
        }
        ring
    }

    /// A Shell request: its status. Every handle but the answer is taken
    /// here, whatever the status: the shell's two ends handed to init
    /// (started or not), the session's channel kept with the session -
    /// or all closed if it was refused first.
    fn shell(&mut self, request: &wire::Shell, keys: Handle, screen: Handle, channel: Handle) -> u8 {
        let (user, session) = match self.admit(request.user, request.peer, request.key, request.signature, request.proof) {
            Ok(admitted) => admitted,
            Err(status) => {
                close_all([keys, screen, channel]);
                return status;
            }
        };
        // TERM: a word of the client's - printable, no '=', at most 64
        // bytes; anything else is not passed on.
        let term = if request.term.len() <= 64 && request.term.bytes().all(|b| b.is_ascii_graphic() && b != b'=') { request.term } else { "" };
        let keys_of = match self.ring(&user, Some((keys, screen))) {
            Ok(got) => got,
            Err(status) => {
                self.sessions.end(session);
                close_all([keys, screen, channel]);
                return status;
            }
        };
        let given = Given { input: Some(keys), output: Some(screen), no_log: true, ..Default::default() };
        self.begin(&user, session, None, term, given, keys_of, channel)
    }

    /// A session's group made and kept, and its program started in it
    /// (`seal_group`, `start`): OK, the session live - or FAILED, and
    /// everything of it let go of. Every handle is taken.
    #[allow(clippy::too_many_arguments)]
    fn begin(&mut self, user: &User, session: u64, command: Option<&str>, term: &str, given: Given, keys_of: RingAndKey, channel: Handle) -> u8 {
        let RingAndKey { given: ring, own, files_key } = keys_of;
        let undo = |this: &mut Self| {
            if let Some(held) = files_key {
                taaj::session::files_key_take(&this.files, user.number, held, "logind");
            }
            if let Some(own) = own {
                // Their ring let go of by this session (it never began).
                let ring = Keyring::on(own);
                let _ = ring.leave();
                let _ = taaj::close(ring.into_channel());
            }
            let _ = taaj::close(channel);
            FAILED
        };
        let bound = match self.seal_group(user, session) {
            Ok(bound) => bound,
            Err(why) => {
                self.sessions.end(session);
                println!("[logind] user {}'s session {session}: not started - {why}", user.number);
                close_all([given.input, given.output, given.error].into_iter().flatten().chain(ring));
                return undo(self);
            }
        };
        let extra = ring.map(|ring| ("keyring", ring)).into_iter().collect();
        let started = self.start(user, session, &bound, command, term, given, extra);
        // logind's own copy of the start channel: the session's names hold
        // theirs.
        let _ = taaj::close(bound.starts);
        match started {
            Ok(process) => {
                println!("[logind] user {}'s session {session}: in a sealed group of its own", user.number);
                self.live.push(Live {
                    id: session,
                    user: user.number,
                    process: Some(process),
                    channel: Some(channel),
                    files_key,
                    group: bound.group,
                    control: Some(bound.control),
                    ring: own,
                    record: bound.record,
                    off: None,
                    seal_failed_said: false,
                });
                OK
            }
            Err(_) => {
                // Anything that came up in the group meanwhile, ended.
                let _ = taaj::close(bound.control);
                if end_group(bound.group) {
                    if let Some(hold) = self.hold.as_ref() {
                        hold.forget(&bound.record);
                    }
                }
                let _ = taaj::close(bound.group);
                undo(self)
            }
        }
    }

    /// An Exec request: its status, its handles taken as Shell's.
    fn exec(&mut self, request: &wire::Exec, input: Handle, output: Handle, errors: Handle, channel: Handle) -> u8 {
        let refuse = |status: u8| {
            close_all([input, output, errors, channel]);
            status
        };
        // A command is text with no NUL (init's arguments end in one).
        let Ok(command) = core::str::from_utf8(request.command) else { return refuse(BAD) };
        if command.is_empty() || command.len() > COMMAND_MAX || command.contains('\0') {
            return refuse(BAD);
        }
        let (user, session) = match self.admit(request.user, request.peer, request.key, request.signature, request.proof) {
            Ok(admitted) => admitted,
            Err(status) => return refuse(status),
        };
        let keys_of = match self.ring(&user, None) {
            Ok(got) => got,
            Err(status) => {
                self.sessions.end(session);
                return refuse(status);
            }
        };
        let given = Given { input: Some(input), output: Some(output), error: Some(errors), no_log: true, ..Default::default() };
        self.begin(&user, session, Some(command), "", given, keys_of, channel)
    }

    /// A request: answered, and every handle it brought taken - kept for
    /// a started session, handed to init, or closed.
    fn serve(&mut self, message: &[u8], given: &[Handle]) {
        let Some(&answer_to) = given.first() else { return };
        let status = match (Request::decode(message), given) {
            (Some(Request::Version(_)), [_]) => {
                let mut out = [0u8; 3];
                out[1..].copy_from_slice(&wire::VERSION.to_le_bytes());
                let _ = taaj::send(answer_to, &out, &[]);
                let _ = taaj::close(answer_to);
                return;
            }
            (Some(Request::Check(request)), [_]) => self.check(&request),
            (Some(Request::Shell(request)), &[_, keys, screen, channel]) => self.shell(&request, keys, screen, channel),
            (Some(Request::Exec(request)), &[_, input, output, errors, channel]) => self.exec(&request, input, output, errors, channel),
            // Not a request of this protocol, or not its handles.
            _ => {
                close_all(given[1..].iter().copied());
                BAD
            }
        };
        answer(answer_to, status);
        let _ = taaj::close(answer_to);
    }

    /// A session's program ended: Ended sent with its status, and the
    /// rest of the session ended (`end`).
    fn ended(&mut self, at: usize) {
        let live = &mut self.live[at];
        let Some(process) = live.process.take() else { return };
        let status = taaj::wait_any(&[process]).map(|(_, code)| code).unwrap_or(-1);
        let _ = taaj::close(process);
        if let Some(channel) = live.channel {
            let mut out = [0u8; 16];
            if let Some(n) = (Ended { status }).encode(&mut out) {
                let _ = taaj::send(channel, &out[..n], &[]);
            }
        }
        println!("[logind] user {}'s session {} ended, status {status}", live.user, live.id);
        self.end(at, "its program ended");
    }

    /// sshd closed a session's channel (or sent on it, which it never
    /// should): the session ended (`end`) - its program and all it
    /// started, a shell hung up by sshd's pty included.
    fn gone(&mut self, at: usize) {
        let Some(channel) = self.live[at].channel else { return };
        // Whatever sshd sent is let go of - only what is waiting: a
        // receive on an empty channel whose peer is still there would wait
        // for ever, and logind with it.
        let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
        let mut handles = [0 as Handle; abi::MESSAGE_HANDLES_MAX as usize];
        while let Ok(Some(_)) = taaj::poll(&[channel]) {
            match taaj::receive(channel, &mut message, &mut handles) {
                Ok((_, count)) => close_all(handles[..count].iter().copied()),
                Err(_) => break,
            }
        }
        // Closed, or sent on (which sshd never should): either way the
        // session is over, and nothing more is told on it.
        let _ = taaj::close(channel);
        self.live[at].channel = None;
        self.end(at, "its connection went");
    }

    /// The session's end begun (login-followups-1), if it was not:
    /// `users::logoff`'s steps from the start channel's seal, as a console
    /// session whose shell ended.
    fn end(&mut self, at: usize, why: &str) {
        if self.live[at].off.is_some() {
            return;
        }
        println!("[logind] user {}'s session {}: ending every process of it ({why})", self.live[at].user, self.live[at].id);
        let (off, steps) = LogOff::start(false, now_ms());
        self.live[at].off = Some((off, 0));
        self.run(at, steps);
    }

    /// `steps` of session `at`'s end done, and those they lead to.
    fn run(&mut self, at: usize, mut steps: Vec<Do>) {
        while !steps.is_empty() {
            let mut next = Vec::new();
            for step in steps.drain(..) {
                let now = now_ms();
                let live = &mut self.live[at];
                let Some((off, left)) = live.off.as_mut() else { return };
                match step {
                    // A session over SSH has no windows, nothing to cover.
                    Do::CloseWindows | Do::Cover => {}
                    Do::SealStarts => {
                        let sent = live.control.is_some_and(|control| taaj::send(control, abi::init::SEAL, &[]).is_ok());
                        // Not sent: init seals the channel when its control
                        // end closes - closed now.
                        if !sent {
                            if let Some(control) = live.control.take() {
                                let _ = taaj::close(control);
                            }
                            next.extend(off.sealed(now));
                        }
                    }
                    Do::LockRing => {
                        if let Some(own) = live.ring.take() {
                            let ring = Keyring::on(own);
                            match ring.leave() {
                                Ok(()) => println!("[logind] user {}'s key ring let go of by session {} (locked unless another session of theirs holds it)", live.user, live.id),
                                Err(error) => println!("[logind] WARNING: user {}'s key ring was not let go of by session {}: {}", live.user, live.id, error.describe()),
                            }
                            let _ = taaj::close(ring.into_channel());
                        }
                    }
                    Do::Term => {
                        let _ = taaj::job_terminal_signal(live.group, abi::signal::SIGTERM);
                    }
                    Do::Count => {
                        *left = taaj::job_terminal_count(live.group).map_or(*left, |n| u32::try_from(n).unwrap_or(u32::MAX));
                        next.extend(off.counted(*left, now));
                    }
                    Do::KillAll => {
                        // An error is never taken for none: asked again.
                        *left = match taaj::job_terminal_seal(live.group) {
                            Ok(n) => u32::try_from(n).unwrap_or(u32::MAX),
                            Err(error) => {
                                if !core::mem::replace(&mut live.seal_failed_said, true) {
                                    println!("[logind] WARNING: user {}'s session {}: its group could not be sealed ({error:?}) - asked again", live.user, live.id);
                                }
                                u32::MAX
                            }
                        };
                        next.extend(off.counted(*left, now_ms()));
                    }
                    Do::Stuck { left } => println!("[logind] WARNING: user {}'s session {}: {left} processes still counted after they were killed - asked again", live.user, live.id),
                    Do::Finished => {}
                }
            }
            steps = next;
        }
        if self.live[at].off.as_ref().is_some_and(|(off, _)| off.finished()) {
            self.finish(at);
        }
    }

    /// Session `at`'s group counts none: counted out, its files' key taken
    /// back, its record forgotten, and everything of it let go of.
    fn finish(&mut self, at: usize) {
        // Its program ended with the rest, its end perhaps not yet told.
        if self.live[at].process.is_some() {
            self.ended(at);
        }
        let live = self.live.remove(at);
        println!("[logind] user {}'s session {}: every process of it ended", live.user, live.id);
        self.sessions.end(live.id);
        if let Some(held) = live.files_key {
            taaj::session::files_key_take(&self.files, live.user, held, "logind");
        }
        if let Some(hold) = self.hold.as_ref() {
            hold.forget(&live.record);
        }
        close_all([Some(live.group), live.control, live.ring, live.channel].into_iter().flatten());
    }

    /// Each session's end taken on: its deadlines and its polls (the
    /// group counted again while SIGTERM's grace runs, killed again until
    /// it counts none).
    fn tick(&mut self) {
        let mut at = 0;
        while at < self.live.len() {
            let now = now_ms();
            let steps = match self.live[at].off.as_mut() {
                // Every wake: LogOff::tick keeps its own deadlines, and its
                // Count and KillAll are asked again at each (as the log-in
                // does); `due` only says when to wake next.
                Some((off, left)) => off.tick(now, *left),
                _ => Vec::new(),
            };
            let before = self.live.len();
            self.run(at, steps);
            // `run` may have finished it (removed): the next is at `at`.
            if self.live.len() == before {
                at += 1;
            }
        }
    }

    /// A session's control end spoke (SEALED) or closed: nothing more is
    /// started on its start channel.
    fn sealed(&mut self, at: usize) {
        let Some(control) = self.live[at].control.take() else { return };
        let mut answer = [0u8; 16];
        let mut handles = [0 as Handle; abi::MESSAGE_HANDLES_MAX as usize];
        if let Ok((_, count)) = taaj::receive(control, &mut answer, &mut handles) {
            close_all(handles[..count].iter().copied());
        }
        let _ = taaj::close(control);
        let steps = self.live[at].off.as_mut().map(|(off, _)| off.sealed(now_ms())).unwrap_or_default();
        self.run(at, steps);
    }
}

fn main() -> i64 {
    let Some(requests) = taaj::startup_handle(0) else {
        println!("[logind] started without its channel");
        return 1;
    };
    let Some(services) = taaj::startup_handle(1).map(Services::new) else {
        println!("[logind] started without its names");
        return 1;
    };
    let Ok(files) = services.lookup("files").map(Files::new) else {
        println!("[logind] no files: nobody can log in from another machine");
        return 1;
    };
    // Each session a sealed group (login-followups-1): without its start
    // channels or its hold, nobody is let in (said once here).
    let bind = services.lookup("init.bind.remote").ok();
    let hold = taaj::hold::Hold::find();
    if bind.is_none() || hold.is_none() {
        println!("[logind] no init.bind.remote or no hold: no session could be sealed, so nobody logs in over SSH");
    }
    let settings = services.lookup("settings").ok();
    let admin = services.lookup("keyring.admin").ok().map(Keyring::on);
    if admin.is_none() {
        // Without it keyd cannot be asked whether a session id is fresh
        // (step 7), so every start is refused: said once here.
        println!("[logind] no keyring.admin: no session id can be checked with keyd, so nobody logs in over SSH");
    }
    let mut logind = Logind { files, services, bind, hold, settings, admin, checks: Checks::new(), used: Used::new(), sessions: Sessions::new(), live: Vec::new() };
    // Stopped (shutdown, `service stop logind`): every session ended first.
    let caught = taaj::stop::catch() && taaj::stop::serve_here();
    if !caught {
        println!("[logind] SIGTERM cannot be caught: a stop ends logind before its sessions, and the next logind ends them");
    }
    if !logind.end_left_sessions() {
        println!("[logind] sessions left running by the logind before could not all be ended: ending, nobody let in");
        return 1;
    }
    println!("[logind] ready: logging in over SSH by a key in etc/ssh/authorized/NAME (K185)");
    let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    let mut stopping = false;
    loop {
        if !stopping && taaj::stop::asked() {
            stopping = true;
            println!("[logind] stopping: every session over SSH is ended first");
            for at in (0..logind.live.len()).rev() {
                logind.end(at, "logind is stopping");
            }
        }
        if stopping && logind.live.is_empty() {
            if let Some(hold) = logind.hold.as_ref() {
                hold.flush_owed();
            }
            println!("[logind] stopped: no session over SSH left");
            return 0;
        }
        // Each session's process, channel and start channel's control end
        // while sealing - first, so that a flood of requests never keeps
        // a session's end waiting (the wait answers the first ready) -
        // then the requests (none taken once stopping).
        let mut waits: Vec<Handle> = Vec::new();
        for live in &logind.live {
            waits.extend(live.process);
            waits.extend(live.channel.filter(|_| live.off.is_none()));
            waits.extend(live.control.filter(|_| live.off.is_some()));
        }
        if !stopping {
            waits.push(requests);
        }
        let now = now_ms();
        let due = logind.live.iter().filter_map(|live| live.off.as_ref().and_then(|(off, _)| off.due(now))).min();
        // Keeps and forgets the hold still owes (init's queue was full):
        // tried again at their time - a session's forgotten record too.
        if let Some(hold) = logind.hold.as_ref().filter(|hold| hold.owed_deadline().is_some_and(|when| taaj::ticks() >= when)) {
            hold.flush_owed();
        }
        let owed = logind.hold.as_ref().and_then(taaj::hold::Hold::owed_deadline).unwrap_or(u64::MAX);
        let deadline = due.map_or(u64::MAX, |due| taaj::ticks() + due.saturating_sub(now).div_ceil(1000 / abi::TICKS_PER_SECOND).max(1)).min(owed);
        // Nothing to wait on (stopping, and every session left only
        // ending - its program gone, its channel sealed): the time alone.
        if waits.is_empty() {
            taaj::sleep(deadline.saturating_sub(taaj::ticks()).clamp(1, abi::TICKS_PER_SECOND));
            logind.tick();
            continue;
        }
        // Once stopping, a plain wait: taaj::stop's answers Stop at once
        // from then on, which would spin and wait on nothing.
        let woke = if caught && !stopping { taaj::stop::wait_until(&waits, deadline) } else { taaj::object_wait_until(&waits, deadline).map(|got| got.map_or(taaj::stop::Waited::TimedOut, taaj::stop::Waited::Ready)) };
        let index = match woke {
            Ok(taaj::stop::Waited::Ready(index)) => index,
            // The SIGTERM's interrupt of a wait under way: looked at above.
            Ok(taaj::stop::Waited::TimedOut | taaj::stop::Waited::Stop) | Err(taaj::Error::Interrupted) => {
                logind.tick();
                continue;
            }
            // Not a wait the kernel takes (a handle gone bad): not tried
            // again at once, in a loop that would take the CPU.
            Err(error) => {
                println!("[logind] its wait failed: {error:?}");
                taaj::sleep(abi::TICKS_PER_SECOND / 10);
                logind.tick();
                continue;
            }
        };
        if !stopping && waits[index] == requests {
            let mut handles = [0 as Handle; abi::MESSAGE_HANDLES_MAX as usize];
            match taaj::receive(requests, &mut message, &mut handles) {
                Ok((n, count)) => logind.serve(&message[..n], &handles[..count]),
                Err(_) => {
                    println!("[logind] its requests' channel failed: ending");
                    return 2;
                }
            }
            // The sessions' ends go on between requests too.
            logind.tick();
            continue;
        }
        let woken = waits[index];
        if let Some(at) = logind.live.iter().position(|live| live.process == Some(woken)) {
            logind.ended(at);
        } else if let Some(at) = logind.live.iter().position(|live| live.channel == Some(woken)) {
            logind.gone(at);
        } else if let Some(at) = logind.live.iter().position(|live| live.control == Some(woken)) {
            logind.sealed(at);
        }
        // A deadline passed while handles were ready is taken too.
        logind.tick();
    }
}
