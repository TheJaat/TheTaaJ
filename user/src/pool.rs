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
