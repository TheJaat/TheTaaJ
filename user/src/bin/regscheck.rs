//! regscheck: K251's register messages (channel_call_regs and
//! channel_reply_receive_regs) checked by the kernel's own self-test on
//! the CPUs whose boots run no ipcbench (ports-32-jit-1: i686, ARMv7,
//! RV32 - their "registers" are the argument block's words 1 to 5).
//!
//! One program, two threads and one channel: a server thread answering
//! in registers (channel_reply_receive_regs), and this thread asking -
//! in registers (channel_call_regs) and through memory (channel_call) -
//! with requests of 0 to 32 bytes. Each answer is a function of its
//! request filling the rest of the 32 bytes, so every word of the
//! message has bytes of its own both ways: a word written back to the
//! wrong place, or not at all, is a wrong answer. The length's word must
//! come back SENT after a call that went and NOT_SENT after one refused
//! (a request of 33 bytes: InvalidArgument) - a kernel that wrote
//! nothing back would leave the length there.
//!
//! Exits 0 when every check passed, else the number of the first that
//! failed (and a line saying which).

#![no_std]
#![no_main]

use taaj::{call, println, Error, Handle};

taaj::program!(main);

const MAX: usize = abi::regs::MAX as usize;

/// The server's answer to `request`: 32 - n bytes (so 32 for an empty
/// request, none for a full one), each from the request's bytes and its
/// place.
fn answer_to(request: &[u8], out: &mut [u8; MAX]) -> usize {
    let n = request.len();
    let length = MAX - n;
    for (i, byte) in out[..length].iter_mut().enumerate() {
        let from = if n == 0 { 0x11 } else { request[i % n] };
        *byte = from ^ (i as u8).wrapping_mul(13).wrapping_add(n as u8);
    }
    length
}

/// The request of `n` bytes this side sends.
fn request_of(n: usize) -> [u8; MAX] {
    core::array::from_fn(|i| if i < n { (i as u8).wrapping_mul(7).wrapping_add(3 + n as u8) } else { 0 })
}

fn serve(end: Handle) {
    let mut request = [0u8; MAX];
    let mut answer = [0u8; MAX];
    let mut length = None;
    loop {
        match taaj::reply_receive_regs(end, length.map(|n| &answer[..n]), &mut request) {
            Ok(taaj::RegsReceived::Request(n)) => length = Some(answer_to(&request[..n.min(MAX)], &mut answer)),
            // The client's end closed: done.
            _ => return,
        }
    }
}

fn main() -> i64 {
    let Ok((client, server)) = taaj::channel_create() else {
        println!("[regscheck] FAILED (1): no channel");
        return 1;
    };
    let Ok(thread) = taaj::thread::spawn(move || serve(server)) else {
        println!("[regscheck] FAILED (2): no server thread");
        return 2;
    };
    let status = match checks(client) {
        Ok(()) => {
            println!("[regscheck] register messages of 0 to 32 bytes answered in registers, the same as through memory; SENT and NOT_SENT written back");
            0
        }
        Err(n) => n,
    };
    let _ = taaj::close(client);
    thread.join();
    let _ = taaj::close(server);
    status
}

fn checks(client: Handle) -> Result<(), i64> {
    let check = |n: i64, good: bool, what: &dyn core::fmt::Display| -> Result<(), i64> {
        if good {
            Ok(())
        } else {
            println!("[regscheck] FAILED ({n}): {what}");
            Err(n)
        }
    };
    for n in 0..=MAX {
        let request = request_of(n);
        let mut wanted = [0u8; MAX];
        let length = answer_to(&request[..n], &mut wanted);
        // In registers both ways.
        let mut reply = [0xEEu8; MAX];
        match taaj::call_regs(client, &request[..n], &mut reply) {
            Ok(got) => {
                check(10, got == length, &format_args!("{n} bytes: an answer of {got} bytes, not {length}"))?;
                check(11, reply[..length] == wanted[..length], &format_args!("{n} bytes: the answer's bytes are wrong: {:?}", &reply[..length]))?;
            }
            Err(taaj::CallReplyError { error: Error::UnknownCall, .. }) => {
                check(12, false, &"the kernel does not answer register messages (UnknownCall)")?;
            }
            Err(error) => check(13, false, &format_args!("{n} bytes: channel_call_regs: {:?}", error.error))?,
        }
        // Through memory, to the same server in registers.
        let mut reply = [0xEEu8; MAX];
        match taaj::call_in_memory(client, &request[..n], &[], &mut reply, &mut [], None) {
            Ok((got, 0)) => check(14, got == length && reply[..length] == wanted[..length], &format_args!("{n} bytes: channel_call's answer differs"))?,
            other => check(15, false, &format_args!("{n} bytes: channel_call: {other:?}"))?,
        }
    }
    // The length's word, written back: SENT after a call that went (a
    // request of 2 bytes, not 1 - SENT's own value).
    let words = abi::regs::pack(&request_of(2)[..2]);
    let (made, out) = taaj::syscall6_regs(call::CHANNEL_CALL_REGS, [client, 2, words[0], words[1], words[2], words[3]]);
    check(16, abi::decode(made) == Ok(30) && out[0] == abi::regs::SENT, &format_args!("a call that went: {made:#x}, length word {:#x}", out[0]))?;
    // ... and NOT_SENT after one refused, before anything was sent.
    let (made, out) = taaj::syscall6_regs(call::CHANNEL_CALL_REGS, [client, MAX as u64 + 1, 0, 0, 0, 0]);
    check(17, abi::decode(made) == Err(Error::InvalidArgument) && out[0] == abi::regs::NOT_SENT, &format_args!("a request too long: {made:#x}, length word {:#x}", out[0]))?;
    Ok(())
}
