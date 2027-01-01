//! setting: the machine's settings (K150), from the shell.
//!
//!   setting list [PREFIX]          every setting, or those beginning so
//!   setting get NAME               one
//!   setting set NAME VALUE         changed, kept, and told to watchers
//!   setting watch PREFIX [COUNT]   each change, as it comes (COUNT of them)
//!
//! Its manifest gives it "settings" (settingsd's settings.change) and,
//! where the shell has it - an administrator's session, the machine's
//! shell - "settings.admin" (settings-guard-1), on which the guarded
//! settings (ssh.admins) are changed too. It asks on settings.admin when
//! it has it, else on "settings".

#![no_std]
#![no_main]

extern crate alloc;

use abi::settings::{CHANGED, GET, LIST, OK, REFUSED, SET, WATCH};
use servicefile::settings::GUARDED_REFUSAL;
use taaj::{eprintln, print, println, Handle};

taaj::program!(main);

/// Why settingsd did not do what was asked.
enum Why {
    /// Said here.
    Plain(&'static str),
    /// A guarded setting asked on settings.change (GUARDED_REFUSAL).
    Guarded,
}

fn ask(settings: Handle, op: u8, text: &str, also: Option<Handle>) -> Result<alloc::vec::Vec<u8>, Why> {
    use Why::Plain;
    let (answer, theirs) = taaj::channel_create().map_err(|_| Plain("no channel"))?;
    let mut request = alloc::vec![op];
    request.extend_from_slice(text.as_bytes());
    let mut handles = alloc::vec![theirs];
    handles.extend(also);
    if taaj::send(settings, &request, &handles).is_err() {
        for handle in handles {
            let _ = taaj::close(handle);
        }
        return Err(Plain("the settings service did not take the request"));
    }
    let mut reply = [0u8; abi::MESSAGE_MAX as usize];
    let got = taaj::receive_until(answer, &mut reply, &mut [], taaj::ticks() + 500);
    let _ = taaj::close(answer);
    match got {
        Ok((n, _)) if n >= 1 && reply[0] == OK => Ok(reply[1..n].to_vec()),
        Ok((n, _)) if n >= 1 && reply[0] == abi::settings::NO_SUCH => Err(Plain("no such setting")),
        Ok((n, _)) if n > 1 && reply[0] == REFUSED && &reply[1..n] == GUARDED_REFUSAL.as_bytes() => Err(Why::Guarded),
        Ok((n, _)) if n > 1 => Err(Plain("refused")),
        _ => Err(Plain("no answer from the settings service")),
    }
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let words: alloc::vec::Vec<&str> = arguments.iter().map(|w| w.as_str()).collect();
    // settings.admin first (settings-guard-1): every setting changed on it.
    let Some(settings) = taaj::services().and_then(|services| services.lookup("settings.admin").or_else(|_| services.lookup("settings")).ok()) else {
        eprintln!("setting: this program was not given the settings");
        return 1;
    };
    let text = |bytes: &[u8]| alloc::string::String::from_utf8_lossy(bytes).into_owned();
    let done = match words[..] {
        ["list"] | ["list", _] => ask(settings, LIST, words.get(1).copied().unwrap_or(""), None).map(|bytes| print!("{}", text(&bytes))),
        ["get", name] => ask(settings, GET, name, None).map(|bytes| println!("{}", text(&bytes))),
        ["set", name, value] => ask(settings, SET, &alloc::format!("{name}={value}"), None).map(|_| println!("setting: {name}={value}")),
        ["watch", prefix] | ["watch", prefix, _] => {
            let count = words.get(2).and_then(|n| n.parse::<u32>().ok()).unwrap_or(u32::MAX);
            let Ok((events, theirs)) = taaj::channel_create() else { return 1 };
            match ask(settings, WATCH, prefix, Some(theirs)) {
                Ok(_) => {
                    println!("setting: watching {prefix}");
                    for _ in 0..count {
                        let mut event = [0u8; 1 + abi::settings::NAME_MAX + 1 + abi::settings::VALUE_MAX];
                        match taaj::receive(events, &mut event, &mut []) {
                            Ok((n, _)) if n >= 1 && event[0] == CHANGED => println!("setting: changed {}", text(&event[1..n])),
                            _ => break,
                        }
                    }
                    Ok(())
                }
                Err(why) => Err(why),
            }
        }
        _ => {
            eprintln!("usage: setting list [PREFIX] | get NAME | set NAME VALUE | watch PREFIX [COUNT]");
            return 2;
        }
    };
    match done {
        Ok(()) => 0,
        Err(Why::Plain(why)) => {
            eprintln!("setting: {why}");
            1
        }
        // Only a Set is refused so: the name is the word after `set`.
        Err(Why::Guarded) => {
            eprintln!("setting: {} can be changed only in an administrator's session", words.get(1).copied().unwrap_or("it"));
            1
        }
    }
}
