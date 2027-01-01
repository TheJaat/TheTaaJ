//! @NAME@-read N - @NAME@'s client, made by `taaj-sdk driver new`: opens
//! the driver through `drivers` (its package's manifest gives it that
//! name, and no other) and prints N bytes of entropy in hex.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use taaj_ddk::protocol as ddk;
use taaj_ddk::rt::{self, println};

rt::program!(main);

fn main() -> i64 {
    let count = rt::arguments().first().and_then(|n| n.parse::<usize>().ok()).unwrap_or(16).clamp(1, 240);
    let Some(drivers) = rt::services().and_then(|services| services.lookup("drivers").ok()) else {
        println!("@NAME@-read: not given drivers");
        return 1;
    };
    // OPEN @NAME@: the driver's requests channel (to send on).
    let Ok((mine, theirs)) = rt::channel_create() else { return 1 };
    let mut open = alloc::vec![ddk::OPEN];
    open.extend_from_slice(b"@NAME@");
    if rt::send(drivers, &open, &[theirs]).is_err() {
        return 1;
    }
    let mut reply = [0u8; 256];
    let mut handles = [0u64; 4];
    let until = rt::ticks() + 5 * taaj_ddk::TICKS_PER_SECOND;
    let requests = match rt::receive_until(mine, &mut reply, &mut handles, until) {
        Ok((n, 1)) if n >= 1 && reply[0] == ddk::OK => handles[0],
        _ => {
            println!("@NAME@-read: @NAME@ is not running");
            return 1;
        }
    };
    let timeout = u64::from(reply[1]) * taaj_ddk::TICKS_PER_SECOND;
    // READ count: the reply comes on a channel of our own.
    let Ok((mine, theirs)) = rt::channel_create() else { return 1 };
    if rt::send(requests, &[0x10, count as u8], &[theirs]).is_err() {
        println!("@NAME@-read: the driver takes no requests (given up?)");
        return 1;
    }
    let mut answer = [0u8; 256];
    match rt::receive_until(mine, &mut answer, &mut [], rt::ticks() + timeout + 2 * taaj_ddk::TICKS_PER_SECOND) {
        Ok((n, _)) if n >= 1 && answer[0] == ddk::OK => {
            let mut text = String::new();
            for byte in &answer[1..n] {
                text.push_str(&alloc::format!("{byte:02x}"));
            }
            println!("[@NAME@-read] {} bytes: {text}", n - 1);
            0
        }
        Ok((n, _)) if n >= 1 => {
            println!("[@NAME@-read] the driver said status {}", answer[0]);
            1
        }
        other => {
            println!("[@NAME@-read] no answer ({other:?})");
            1
        }
    }
}
