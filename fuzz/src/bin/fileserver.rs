//! The file server (fileserver/src/lib.rs): requests from any program
//! with a handle to it. The input is a sequence of messages (a length
//! byte, then the message), served in turn by one store in memory - so
//! a request can find what the ones before it left. Paths too
//! (fileserver/src/path.rs). Each message is also read as a MAP
//! (`Nodes::map_target`, its length and flags: k212-images-2) on the
//! root's node, after the store's requests before it.
#![no_main]
use fileserver::protocol::MESSAGE_MAX;
use fileserver::ram::RamStore;
use fileserver::nodes::{Nodes, ROOT};
use fileserver::{serve, Access};

fuzz::fuzz_target!(|data: &[u8]| {
    let mut store = RamStore::new();
    let mut reply = [0u8; MESSAGE_MAX];
    let nodes = Nodes::new(&mut store);
    for message in fuzz::pieces(data) {
        let _ = serve(&mut store, Access::ReadWrite, message, &mut reply);
        if let Ok(target) = nodes.map_target(&mut store, ROOT, message, &mut reply) {
            assert!(target.key.length > 0 && target.key.length <= fileserver::protocol::MAP_MAX && target.key.offset % fileserver::protocol::MAP_ALIGN == 0);
            assert!(target.file_bytes <= target.key.length);
        }
    }
    let text = String::from_utf8_lossy(data);
    let (directory, path) = text.split_once('\n').unwrap_or(("", &text));
    let resolved = fileserver::path::resolve(directory, path);
    let _ = fileserver::path::display(&resolved);
});
