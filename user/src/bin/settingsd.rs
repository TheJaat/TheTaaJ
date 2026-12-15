//! settingsd - the machine's settings (K150): keyboard layout, time zone,
//! screen, network - whatever is named, kept in /etc/settings and told
//! to whoever watches when one changes (abi::settings).
//!
//! Two channels: "settings", on which anyone given it reads and watches,
//! and "settings.change", on which settings are also changed. Which
//! programs get which is their manifests' (K105).

#![no_std]
#![no_main]

extern crate alloc;

use abi::settings::{NO_SUCH, OK, REFUSED};
use protocols::settings;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use servicefile::settings::{log_line, split, Settings};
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
/// the settings as they were, never half of them. A NEW_FILE left by
/// such a crash is written over the next time.
fn save(files: &Files, text: &[u8]) -> Result<(), &'static str> {
    match files.write(NEW_FILE, text) {
        Ok(written) if written == text.len() as u64 => {}
        _ => {
            let _ = files.remove(NEW_FILE);
            return Err("the new copy was not written");
        }
    }
    files.rename(NEW_FILE, FILE).map_err(|_| {
        let _ = files.remove(NEW_FILE);
        "the new copy could not replace it"
    })
}

/// How many requests are kept while the settings are read (beyond
/// pings): past that, the channels are not read until they are.
const PENDING_MAX: usize = 64;

fn main() -> i64 {
    let (Some(look), Some(change), Some(files)) = (taaj::startup_handle(0), taaj::startup_handle(1), taaj::startup_handle(2)) else {
        println!("[settings] started without its channels");
        return 1;
    };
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
            loop {
                let waiting: &[Handle] = if pending.len() < PENDING_MAX { &[done, look, change] } else { &[done] };
                let Ok(index) = taaj::object_wait(waiting) else { return 2 };
                if index == 0 {
                    break;
                }
                let channel = waiting[index];
                let mut message = [0u8; MESSAGE_MAX];
                let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
                let Ok((n, count)) = taaj::receive(channel, &mut message, &mut handles) else { return 0 };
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
            let mut service = Service::new(&text, files, change);
            for (channel, message, handles) in pending {
                service.serve(channel, &message, &handles);
            }
            return service.run(look, change);
        }
        // No thread: read here, as before.
        None => {
            let mut text = Vec::new();
            let _ = Files::new(files).read(FILE, |bytes| text.extend_from_slice(bytes));
            text
        }
    };
    Service::new(&text, files, change).run(look, change)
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

/// The longest request.
const MESSAGE_MAX: usize = 1 + abi::settings::NAME_MAX + 1 + abi::settings::VALUE_MAX;

/// The settings and who watches them.
struct Service {
    table: Settings,
    watchers: Vec<(String, Handle)>,
    files: Files,
    change: Handle,
}

impl Service {
    fn new(text: &[u8], files: Handle, change: Handle) -> Service {
        let table = Settings::parse(core::str::from_utf8(text).unwrap_or(""));
        println!("[settings] ready: {} settings from /{FILE}", table.list("").count());
        Service { table, watchers: Vec::new(), files: Files::new(files), change }
    }

    fn run(mut self, look: Handle, change: Handle) -> i64 {
        loop {
            // The watchers' channels too: one is ready when its watcher has
            // gone (nobody sends on them), and is closed at once. Kept until
            // the next change of what it watched, as it was, each program
            // that watched and ended left a channel here - a display started
            // again did (night-b8: boot64-test's count of channels). As many
            // as one wait takes; the rest go at a change, as before.
            let mut waiting: Vec<Handle> = alloc::vec![look, change];
            waiting.extend(self.watchers.iter().map(|&(_, watcher)| watcher).take(abi::WAIT_HANDLES_MAX as usize - 2));
            let Ok(index) = taaj::object_wait(&waiting) else { return 2 };
            if index >= 2 {
                let (_, gone) = self.watchers.remove(index - 2);
                let _ = taaj::close(gone);
                continue;
            }
            let channel = waiting[index];
            let mut message = [0u8; MESSAGE_MAX];
            let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
            let Ok((n, count)) = taaj::receive(channel, &mut message, &mut handles) else { return 0 };
            self.serve(channel, &message[..n], &handles[..count]);
        }
    }

    /// One request, on `channel`, with its handles: answered on the first.
    fn serve(&mut self, channel: Handle, message: &[u8], handles: &[u64]) {
        let (table, watchers, files, change) = (&mut self.table, &mut self.watchers, &self.files, self.change);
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
                if taaj::poll(&handles[1..2]).is_ok() {
                    watchers.push((String::from(prefix), handles[1]));
                    reply.push(OK);
                } else {
                    let _ = taaj::close(handles[1]);
                    reply.push(REFUSED);
                }
            }
            Some(settings::Request::Set(settings::Set { text })) if channel == change => match split(text).map(|(name, value)| (name, value, table.set(name, value))) {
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
                        watchers.retain(|(prefix, watcher)| {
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
