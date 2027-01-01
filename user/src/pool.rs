//! Services with several threads (K73): a pool of threads that wait on
//! one port (K?-port) and serve whichever client is ready.
//!
//! A service that serves one request at a time keeps every client
//! waiting for the slowest. With a pool, each thread takes the next ready
//! key from the port, serves that client, and binds its channel again.
//! A key handed out sleeps until it is bound again, so one client is
//! served by one thread at a time, its requests in the order it sent
//! them, while other clients are served by the other threads - on other
//! CPUs, if the machine has them.
//!
//! What the threads share - the service's state - is the service's to
//! lock: `work` is called from all of them at once.

use alloc::sync::Arc;
use alloc::vec::Vec;

use crate::thread::{self, JoinHandle};
use crate::{Error, Handle};

/// The key the pool keeps for itself: its threads' signal to end.
pub const STOP: u64 = u64::MAX;

/// Threads serving one port.
pub struct Pool {
    threads: Vec<JoinHandle>,
    /// A message here ends the threads, one after another.
    stop: Handle,
    stopped: Handle,
}

/// Starts `threads` threads, each waiting on `port` and calling `work`
/// with each key it is handed. `work` binds the key's channel again when
/// it wants to hear of it again (`port_bind`). Key STOP is the pool's.
pub fn serve(threads: usize, port: Handle, work: impl Fn(u64) + Send + Sync + 'static) -> Result<Pool, Error> {
    let (stop, stopped) = crate::channel_create()?;
    crate::port_bind(port, stopped, STOP, abi::wait::READY)?;
    let work = Arc::new(work);
    let mut started = Vec::with_capacity(threads);
    for _ in 0..threads.max(1) {
        let work = Arc::clone(&work);
        started.push(thread::spawn(move || {
            let mut keys = [0u64; 1];
            loop {
                match crate::port_wait(port, &mut keys, None) {
                    // Bound again, still ready: the next thread hears it.
                    Ok(Some(_)) if keys[0] == STOP => {
                        let _ = crate::port_bind(port, stopped, STOP, abi::wait::READY);
                        return;
                    }
                    Ok(Some(_)) => work(keys[0]),
                    Ok(None) => {}
                    Err(_) => return,
                }
            }
        })?);
    }
    Ok(Pool { threads: started, stop, stopped })
}

/// What `serve_answering`'s work says to do once it has served a key: the
/// answer it wrote and the channel it goes on, and the key to arm again
/// with the channel it is bound to, if it is to be heard of again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Next {
    /// (the channel the answer goes on, its length in the answer buffer).
    pub answer: Option<(Handle, usize)>,
    /// (the key, the channel it was bound to READY by this program).
    pub rearm: Option<(u64, Handle)>,
}

/// `serve`, each thread's answer and its next wait one system call
/// (`port_reply_receive`, K251, k251-port-1): the answer sent, its key
/// armed again and the next key's message taken, in one entry into the
/// kernel instead of four (send, port_bind, port_wait, receive).
///
/// `work` is given each key with its message and handles when the kernel
/// took them - into a buffer of `size` bytes and room for
/// abi::MESSAGE_HANDLES_MAX handles - or None for the key alone (then it
/// receives on the key's channel itself, as `serve`'s work would: that
/// receive says why there was nothing to take). The handles it is given
/// are its own to keep or close. It writes its answer (no handles) into
/// the third argument (`size` bytes) and says what is next. A key armed
/// again is bound as it was (the same channel, READY, through the same
/// handle): a work that wants another binding calls `port_bind` itself
/// and says no `rearm`.
///
/// An answer refused (its client gone) is its client's loss: the thread
/// goes on with the arming and the wait; so with an arming refused (the
/// key's channel closed). A kernel without the call (UnknownCall): each
/// thread goes on as `serve`'s, by plain calls. Key STOP is the pool's.
pub fn serve_answering(
    threads: usize,
    port: Handle,
    size: usize,
    work: impl Fn(u64, Option<(&[u8], &mut [Handle])>, &mut [u8]) -> Next + Send + Sync + 'static,
) -> Result<Pool, Error> {
    let (stop, stopped) = crate::channel_create()?;
    crate::port_bind(port, stopped, STOP, abi::wait::READY)?;
    let work = Arc::new(work);
    let mut started = Vec::with_capacity(threads);
    for _ in 0..threads.max(1) {
        let work = Arc::clone(&work);
        started.push(thread::spawn(move || {
            // On the heap: a thread's stack may be small (MaK-WSL's bug
            // 13), and `size` may be MESSAGE_MAX.
            let mut request = alloc::vec![0u8; size];
            let mut answer = alloc::vec![0u8; size];
            let mut handles = [0 as Handle; abi::MESSAGE_HANDLES_MAX as usize];
            let mut next = Next::default();
            let mut plain = false;
            loop {
                let (reply_end, length) = next.answer.unwrap_or((0, 0));
                let length = length.min(size);
                let handed = if plain {
                    // As `serve`'s threads: the answer and the arming by
                    // plain calls, then the wait.
                    if reply_end != 0 {
                        let _ = crate::send(reply_end, &answer[..length], &[]);
                    }
                    if let Some((key, channel)) = next.rearm {
                        let _ = crate::port_bind(port, channel, key, abi::wait::READY);
                    }
                    let mut keys = [0u64; 1];
                    match crate::port_wait(port, &mut keys, None) {
                        Ok(Some(_)) => crate::PortReceived { key: keys[0], message: None },
                        Ok(None) => {
                            // (No deadline: never. Sent and armed once.)
                            next = Next::default();
                            continue;
                        }
                        Err(_) => return,
                    }
                } else {
                    match crate::port_reply_receive(port, reply_end, &answer[..length], &[], next.rearm.map(|(key, _)| key), &mut request, &mut handles, None) {
                        Ok(handed) => handed,
                        Err(crate::CallReplyError { error: Error::UnknownCall, .. }) => {
                            // Nothing done: `next` as it was, by plain calls.
                            plain = true;
                            continue;
                        }
                        // The answer refused: nothing after it was done.
                        Err(crate::CallReplyError { sent: false, .. }) if reply_end != 0 => {
                            next.answer = None;
                            continue;
                        }
                        // After the answer: the arming refused, or the
                        // wait cut short - again, with neither.
                        Err(crate::CallReplyError { sent: true, .. }) if next.answer.is_some() || next.rearm.is_some() => {
                            next = Next::default();
                            continue;
                        }
                        // The port itself refused.
                        Err(_) => return,
                    }
                };
                if handed.key == STOP {
                    // Its message, if the kernel took it, put back for
                    // the next thread; the key armed again; this thread
                    // done.
                    if handed.message.is_some() {
                        let _ = crate::send(stop, b"stop", &[]);
                    }
                    let _ = crate::port_bind(port, stopped, STOP, abi::wait::READY);
                    return;
                }
                let taken = handed.message.map(|(length, count)| (&request[..length.min(size)], &mut handles[..count.min(abi::MESSAGE_HANDLES_MAX as usize)]));
                next = work(handed.key, taken, &mut answer);
            }
        })?);
    }
    Ok(Pool { threads: started, stop, stopped })
}

impl Pool {
    /// Ends the threads, once each has finished what it is serving, and
    /// waits for them.
    pub fn stop(self) {
        let _ = crate::send(self.stop, b"stop", &[]);
        for thread in self.threads {
            thread.join();
        }
        let _ = crate::close(self.stop);
        let _ = crate::close(self.stopped);
    }
}
