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
use alloc::vec::Vec;
use servicefile::settings::{split, Settings};
use taaj::files::Files;
use taaj::{println, Handle};

taaj::program!(main);

/// Where they are kept on the disk.
const FILE: &str = "etc/settings";

fn main() -> i64 {
    let (Some(look), Some(change), Some(files)) = (taaj::startup_handle(0), taaj::startup_handle(1), taaj::startup_handle(2)) else {
        println!("[settings] started without its channels");
        return 1;
    };
    let files = Files::new(files);
    let mut text = Vec::new();
    let _ = files.read(FILE, |bytes| text.extend_from_slice(bytes));
    let mut table = Settings::parse(core::str::from_utf8(&text).unwrap_or(""));
    println!("[settings] ready: {} settings from /{FILE}", table.list("").count());
    let mut watchers: Vec<(String, Handle)> = Vec::new();
    loop {
        let Ok(index) = taaj::object_wait(&[look, change]) else { return 2 };
        let channel = if index == 0 { look } else { change };
        let mut message = [0u8; 1 + abi::settings::NAME_MAX + 1 + abi::settings::VALUE_MAX];
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        let Ok((n, count)) = taaj::receive(channel, &mut message, &mut handles) else { return 0 };
        let Some(&answer) = handles[..count].first() else { continue };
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
            Some(settings::Request::Watch(settings::Watch { prefix })) if count >= 2 => {
                watchers.push((String::from(prefix), handles[1]));
                reply.push(OK);
            }
            Some(settings::Request::Set(settings::Set { text })) if channel == change => match split(text).map(|(name, value)| (name, value, table.set(name, value))) {
                Some((name, value, Ok(changed))) => {
                    if changed {
                        // /etc may not be there yet; made if not.
                        let _ = files.make_directory("etc");
                        if files.write(FILE, table.text().as_bytes()).is_err() {
                            println!("[settings] could not write /{FILE}");
                        }
                        println!("[settings] {name}={value}");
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
        for &extra in handles[..count].iter().skip(kept) {
            let _ = taaj::close(extra);
        }
        let _ = taaj::send(answer, &reply, &[]);
        let _ = taaj::close(answer);
    }
}
