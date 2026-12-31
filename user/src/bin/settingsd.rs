//! settingsd - the machine's settings (K150): keyboard layout, time zone,
//! screen, network - whatever is named, kept in /etc/settings and told
//! to whoever watches when one changes (abi::settings).
//!
//! Three channels: "settings", on which anyone given it reads and
//! watches; "settings.change", on which settings are also changed - all
//! but the guarded ones; and "settings.admin", on which the guarded ones
//! are changed too (settings-guard-1: `ssh.admins` and the rest of
//! servicefile::settings::GUARDED_PREFIXES). settings.change is held by
//! the terminal and the display, which read untrusted input all the
//! time; settings.admin only by the shell, which gives it on only in an
//! administrator's session. Which programs get which is their manifests'
//! (K105).

#![no_std]
#![no_main]

extern crate alloc;

use abi::settings::{NO_SUCH, OK, REFUSED};
use protocols::settings;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use servicefile::settings::{log_line, may_set, split, Channel, Settings};
use taaj::files::Files;
use taaj::sync::Mutex;
use taaj::{println, Handle};

taaj::program!(main);

/// Where they are kept on the disk.
const FILE: &str = "etc/settings";

/// Where they are written first (term-13), then renamed over FILE.
const NEW_FILE: &str = "etc/settings.new";

/// The settings written whole or not at all (term-13): to NEW_FILE,
/// then renamed over FILE - a rename replaces a file in one commit
/// (TaajFS's, as POSIX's) - so a crash or a full disk mid-write leaves
/// the settings as they were, never half of them. And across a restart
/// of the file service (durable-saves-1, `Files::save_whole`): NEW_FILE
/// is synced and renamed only if no service between lost its writes, so
/// a restart never renames a short copy over the settings; Ok means the
/// new settings are on the disk. A NEW_FILE left by a crash is written
/// over the next time.
fn save(files: &Files, text: &[u8]) -> Result<(), &'static str> {
    files.save_whole(FILE, NEW_FILE, text).map_err(|error| match error {
        taaj::files::FileError::Refused(fileserver::protocol::Status::DiskError) => "the new copy could not be kept on the disk",
        _ => "the new copy was not written, or could not replace it",
    })
}

/// How many requests are kept while the settings are read (beyond
/// pings): past that, the channels are not read until they are.
const PENDING_MAX: usize = 64;
/// The most watchers kept at once, and of them the most asked for on the
/// channel any program reading the settings is given: the rest are
/// settings.change's and settings.admin's (settingsescape-1, K248: one
/// program asking without end took every handle settingsd may hold, and
/// then it ended).
const WATCHERS_MAX: usize = 256;
const LOOK_WATCHERS_MAX: usize = 192;
/// Handles settingsd holds besides its watchers: its channels, the files,
/// a request's, the pending requests' while the settings are read.
const OWN_HANDLES_MAX: usize = 64;
const _: () = assert!(WATCHERS_MAX + PENDING_MAX * abi::MESSAGE_HANDLES_MAX as usize + OWN_HANDLES_MAX <= abi::HANDLES_MAX);
const _: () = assert!(LOOK_WATCHERS_MAX < WATCHERS_MAX);

/// A request received from `channel` into `message` and `handles`, which
/// hold the largest message and the most handles there may be: one that
/// did not fit would stay at the head of the queue, refused again
/// forever. None if there was none to receive; Err(()) if the channel
/// has no sender left - init holds them for good, so that is the end.
/// Any other failure must not end settingsd (it did: one message longer
/// than a request may be, from any program, ended it - settingsescape-1):
/// it is said, once, and tried again a tick later.
fn receive(channel: Handle, message: &mut [u8], handles: &mut [u64], told: &mut bool) -> Result<Option<(usize, usize)>, ()> {
    match taaj::receive(channel, message, handles) {
        Ok(got) => Ok(Some(got)),
        Err(taaj::Error::PeerClosed) => Err(()),
        Err(error) => {
            if !core::mem::replace(told, true) {
                println!("[settings] a request could not be received: {error:?}");
            }
            taaj::sleep(1);
            Ok(None)
        }
    }
}

fn main() -> i64 {
    let (Some(look), Some(change), Some(files)) = (taaj::startup_handle(0), taaj::startup_handle(1), taaj::startup_handle(2)) else {
        println!("[settings] started without its channels");
        return 1;
    };
    // settings.admin's (settings-guard-1), the 4th grant: after the
    // files, so the first three stay where they were. Without it (a
    // service file from before), nobody changes a guarded setting - it
    // fails closed, and says so once.
    let admin = taaj::startup_handle(3);
    if admin.is_none() {
        println!("[settings] started without settings.admin: the guarded settings cannot be changed");
    }
    let channels = Channels { look, change, admin };
    // The settings are read on a thread of their own, and pings are
    // answered meanwhile: init's watchdog asks from the start, and the
    // file service may still be mounting the disk - under load, longer
    // than the watchdog's patience. Read here first, as at first, a slow
    // mount stopped settingsd ("settingsd has not answered for 2 s",
    // aarch64-tcc-test, TheTaaJ test-day-fixes). Anything else asked
    // meanwhile is kept, and answered in order once they are read.
    let text = match load(files) {
        Some((loaded, done)) => {
            let mut pending: Vec<(Handle, Vec<u8>, Vec<u64>)> = Vec::new();
            let mut told = false;
            let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
            loop {
                let mut waiting: Vec<Handle> = alloc::vec![done];
                if pending.len() < PENDING_MAX {
                    waiting.extend(channels.all());
                }
                let Ok(index) = taaj::object_wait(&waiting) else { return 2 };
                if index == 0 {
                    break;
                }
                let channel = waiting[index];
                let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
                let (n, count) = match receive(channel, &mut message, &mut handles, &mut told) {
                    Ok(Some(got)) => got,
                    Ok(None) => continue,
                    Err(()) => return 0,
                };
                if matches!(settings::Request::decode(&message[..n]), Some(settings::Request::Ping(_))) {
                    if let Some(&answer) = handles[..count].first() {
                        let _ = taaj::send(answer, &[OK], &[]);
                    }
                    for &handle in &handles[..count] {
                        let _ = taaj::close(handle);
                    }
                } else {
                    pending.push((channel, message[..n].to_vec(), handles[..count].to_vec()));
                }
            }
            let _ = taaj::close(done);
            let text = loaded.lock().take().unwrap_or_default();
            let mut service = Service::new(&text, files, channels);
            for (channel, message, handles) in pending {
                service.serve(channel, &message, &handles);
            }
            return service.run();
        }
        // No thread: read here, as before.
        None => {
            let mut text = Vec::new();
            let _ = Files::new(files).read(FILE, |bytes| text.extend_from_slice(bytes));
            text
        }
    };
    Service::new(&text, files, channels).run()
}

/// settingsd's request channels, and which one a request came on.
#[derive(Clone, Copy)]
struct Channels {
    look: Handle,
    change: Handle,
    admin: Option<Handle>,
}

impl Channels {
    /// Every one, to wait on: look, change, and admin if there is one.
    fn all(&self) -> impl Iterator<Item = Handle> {
        [Some(self.look), Some(self.change), self.admin].into_iter().flatten()
    }

    /// What may be changed on `channel`: only the channel decides, never
    /// anything the request says.
    fn kind(&self, channel: Handle) -> Channel {
        if self.admin == Some(channel) {
            Channel::Admin
        } else if channel == self.change {
            Channel::Change
        } else {
            Channel::Look
        }
    }
}

/// The settings file, read by a thread: what it held (once read), and a
/// channel that has a message when it is. None if no thread could be
/// started.
fn load(files: Handle) -> Option<(Arc<Mutex<Option<Vec<u8>>>>, Handle)> {
    let (tell, done) = taaj::channel_create().ok()?;
    let loaded: Arc<Mutex<Option<Vec<u8>>>> = Arc::new(Mutex::new(None));
    let kept = Arc::clone(&loaded);
    let started = taaj::thread::spawn(move || {
        let mut text = Vec::new();
        let _ = Files::new(files).read(FILE, |bytes| text.extend_from_slice(bytes));
        // For the tests: settingsd made slow to start on purpose (term-wait-1:
        // the terminal must wait for it, not open without its kept layout).
        // Pings are answered meanwhile, on the main thread.
        let delay = start_delay(&text);
        if delay > 0 {
            println!("[settings] asked to start late: {delay} ms (a test)");
            taaj::sleep((delay * abi::TICKS_PER_SECOND).div_ceil(1000));
        }
        *kept.lock() = Some(text);
        let _ = taaj::send(tell, b"read", &[]);
        let _ = taaj::close(tell);
    });
    if started.is_err() {
        let _ = taaj::close(tell);
        let _ = taaj::close(done);
        return None;
    }
    Some((loaded, done))
}

/// The test setting that makes settingsd answer late, at most 3 s (more
/// than the watchdog would ever wait on a ping, which is answered anyway,
/// but not long enough to stall a boot if it is left in a file).
const START_DELAY_SETTING: &str = "test.settingsd.start-delay-ms";
const START_DELAY_MAX: u64 = 3000;

/// The start delay the file asks for, in ms: 0 if none, clamped.
fn start_delay(text: &[u8]) -> u64 {
    let table = Settings::parse(core::str::from_utf8(text).unwrap_or(""));
    table.get(START_DELAY_SETTING).and_then(|v| v.trim().parse::<u64>().ok()).map_or(0, |ms| ms.min(START_DELAY_MAX))
}

/// How many guarded names refused on settings.change are said in the
/// log: enough to see who asked, not a log filled by a program asking
/// without end.
const GUARDED_TOLD_MAX: u32 = 8;

/// The settings and who watches them.
struct Service {
    table: Settings,
    /// Each its prefix, its channel, and whether it was asked for on
    /// settings.change or settings.admin.
    watchers: Vec<(String, Handle, bool)>,
    files: Files,
    channels: Channels,
    /// Guarded names refused on settings.change so far (for the log).
    guarded_refusals: u32,
}

impl Service {
    fn new(text: &[u8], files: Handle, channels: Channels) -> Service {
        let table = Settings::parse(core::str::from_utf8(text).unwrap_or(""));
        // Its private root (j115-13) opened now, as auditd's and
        // packages' are (m5-boot-1, bug 5), not at its fourth path
        // request, in its first save. A machine with a window saves the
        // terminal's directory before boot64-test's first `ps`; one on a
        // serial line (aarch64-keys-test) first saves at `setting set`,
        // and the twin then counted one handle more here, in fs and in
        // keeper (the hold) at the last `ps` (m5-boot-1, bug 9).
        let files = Files::new(files);
        files.open_private_root();
        println!("[settings] ready: {} settings from /{FILE}", table.list("").count());
        Service { table, watchers: Vec::new(), files, channels, guarded_refusals: 0 }
    }

    fn run(mut self) -> i64 {
        let mut told = false;
        let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
        loop {
            // The watchers' channels too: one is ready when its watcher has
            // gone (nobody sends on them), and is closed at once. Kept until
            // the next change of what it watched, as it was, each program
            // that watched and ended left a channel here - a display started
            // again did (night-b8: boot64-test's count of channels). As many
            // as one wait takes; the rest go at a change, as before.
            let mut waiting: Vec<Handle> = self.channels.all().collect();
            let fixed = waiting.len();
            waiting.extend(self.watchers.iter().map(|&(_, watcher, _)| watcher).take(abi::WAIT_HANDLES_MAX as usize - fixed));
            let Ok(index) = taaj::object_wait(&waiting) else { return 2 };
            if index >= fixed {
                let (_, gone, _) = self.watchers.remove(index - fixed);
                let _ = taaj::close(gone);
                continue;
            }
            let channel = waiting[index];
            let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
            let (n, count) = match receive(channel, &mut message, &mut handles, &mut told) {
                Ok(Some(got)) => got,
                Ok(None) => continue,
                Err(()) => return 0,
            };
            self.serve(channel, &message[..n], &handles[..count]);
        }
    }

    /// One request, on `channel`, with its handles: answered on the first.
    fn serve(&mut self, channel: Handle, message: &[u8], handles: &[u64]) {
        let (table, watchers, files, refusals) = (&mut self.table, &mut self.watchers, &self.files, &mut self.guarded_refusals);
        let kind = self.channels.kind(channel);
        let count = handles.len();
        let Some(&answer) = handles.first() else { return };
        let n = message.len();
        let mut reply: Vec<u8> = Vec::new();
        // The protocol, written out from idl/settings.idl (K151).
        let request = settings::Request::decode(&message[..n]);
        let kept = if matches!(request, Some(settings::Request::Watch(_))) && count >= 2 { 2 } else { 1 };
        match request {
            Some(settings::Request::Ping(_)) => reply.push(OK),
            // Its version (K153), whatever the client's: there is one.
            Some(settings::Request::Version(_)) => {
                reply.push(OK);
                reply.extend_from_slice(&settings::VERSION.to_le_bytes());
            }
            Some(settings::Request::Get(settings::Get { name })) => match table.get(name) {
                Some(value) => {
                    reply.push(OK);
                    reply.extend_from_slice(value.as_bytes());
                }
                None => reply.push(NO_SUCH),
            },
            Some(settings::Request::List(settings::List { prefix })) => {
                reply.push(OK);
                for (name, value) in table.list(prefix) {
                    if reply.len() + name.len() + value.len() + 2 > abi::MESSAGE_MAX as usize {
                        break;
                    }
                    reply.extend_from_slice(name.as_bytes());
                    reply.push(b'=');
                    reply.extend_from_slice(value.as_bytes());
                    reply.push(b'\n');
                }
            }
            // Only what can be waited on is kept: `run` waits on every
            // watcher, and one bad handle would end that wait for all.
            Some(settings::Request::Watch(settings::Watch { prefix })) if count >= 2 => {
                // Room made first by those whose watcher has gone.
                watchers.retain(|&(_, watcher, _)| {
                    let gone = matches!(taaj::object_wait_until(&[watcher], taaj::ticks()), Ok(Some(_)));
                    if gone {
                        let _ = taaj::close(watcher);
                    }
                    !gone
                });
                let changes = kind != Channel::Look;
                let on_look = watchers.iter().filter(|&&(_, _, changes)| !changes).count();
                let room = watchers.len() < WATCHERS_MAX && (changes || on_look < LOOK_WATCHERS_MAX);
                if !room {
                    let _ = taaj::close(handles[1]);
                    reply.push(REFUSED);
                    reply.extend_from_slice(b"as many watching as settingsd keeps");
                } else if taaj::poll(&handles[1..2]).is_ok() {
                    watchers.push((String::from(prefix), handles[1], changes));
                    reply.push(OK);
                } else {
                    let _ = taaj::close(handles[1]);
                    reply.push(REFUSED);
                }
            }
            // A guarded name (settings-guard-1) asked on settings.change -
            // the terminal's and the display's channel, which read
            // untrusted input: refused with GUARDED_REFUSAL's words (the
            // `setting` program knows them), nothing changed or told, and
            // said in the log - a terminal or display asking is worth
            // knowing about - the first GUARDED_TOLD_MAX times.
            Some(settings::Request::Set(settings::Set { text })) if kind == Channel::Change && let Some((name, _)) = split(text) && let Err(why) = may_set(kind, name) => {
                *refusals = refusals.saturating_add(1);
                if *refusals <= GUARDED_TOLD_MAX {
                    println!("[settings] {name}: refused on settings.change - guarded, changed on settings.admin only{}", if *refusals == GUARDED_TOLD_MAX { " (more not logged)" } else { "" });
                }
                reply.push(REFUSED);
                reply.extend_from_slice(why.as_bytes());
            }
            // Asked again here, whatever the arm above caught: a guarded
            // name is never set on settings.change, should the arms be
            // reordered.
            Some(settings::Request::Set(settings::Set { text })) if kind != Channel::Look => match split(text).filter(|&(name, _)| may_set(kind, name).is_ok()).map(|(name, value)| (name, value, table.set(name, value))) {
                Some((name, value, Ok(changed))) => {
                    if changed {
                        // /etc may not be there yet; made if not.
                        let _ = files.make_directory("etc");
                        if let Err(why) = save(files, table.text().as_bytes()) {
                            println!("[settings] could not write /{FILE}: {why}");
                        }
                        // A private one's value is left out (PRIVATE_PREFIXES).
                        println!("{}", log_line(name, value));
                        let mut event = [0u8; 1 + abi::settings::NAME_MAX + 1 + abi::settings::VALUE_MAX];
                        let length = settings::Changed { text }.encode(&mut event).unwrap_or(0);
                        watchers.retain(|(prefix, watcher, _)| {
                            !name.starts_with(prefix.as_str()) || taaj::send(*watcher, &event[..length], &[]).is_ok() || {
                                let _ = taaj::close(*watcher);
                                false
                            }
                        });
                    }
                    reply.push(OK);
                }
                _ => {
                    reply.push(REFUSED);
                    reply.extend_from_slice(b"not name=value, with a valid name and value");
                }
            },
            Some(settings::Request::Set(_)) => {
                reply.push(REFUSED);
                reply.extend_from_slice(b"settings are changed on settings.change only");
            }
            _ => reply.push(REFUSED),
        }
        for &extra in handles.iter().skip(kept) {
            let _ = taaj::close(extra);
        }
        let _ = taaj::send(answer, &reply, &[]);
        let _ = taaj::close(answer);
    }
}
