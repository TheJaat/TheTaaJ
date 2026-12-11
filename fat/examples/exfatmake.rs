//! exfatmake - the exFAT volume mnt-test serves at /mnt (J119), made by
//! the fat crate's own builder (exfat::make), so the test needs nothing
//! from exfatprogs:
//!
//!   exfatmake IMAGE
//!
//! IMAGE is written whole: an exFAT volume of 8 MiB, 512-byte sectors
//! and clusters of eight, labelled TAAJEXFAT, holding
//!
//!   hello.txt          "hello from the host", in one cluster
//!   alongername.text   a name longer than FAT's eight and three
//!   dir/note.txt       in a subdirectory
//!   big.txt            3000 numbered lines (78000 bytes), its clusters
//!                      apart and linked in the table
//!   straight.txt       the same lines, its clusters in a row with no
//!                      links (NoFatChain)
//!   ppp...p            100 p's (J118): "kept for the host"
//!   kkk...k            100 k's: "for the shell to remove"
//!
//! Built with: cargo run --release --features make --example exfatmake

use fat::exfat::make::{dir, file, Builder, Layout};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 2 {
        eprintln!("usage: exfatmake IMAGE");
        std::process::exit(2);
    }
    let lines: Vec<u8> = (0..3000).flat_map(|n| format!("line {n:04} of the big file\n").into_bytes()).collect();
    let root = [
        file("hello.txt", b"hello from the host\n".to_vec(), Layout::Contiguous),
        file("alongername.text", b"a name longer than eight and three\n".to_vec(), Layout::Chained),
        dir("dir", vec![file("note.txt", b"a note in a directory\n".to_vec(), Layout::Chained)]),
        file("big.txt", lines.clone(), Layout::Fragmented),
        file("straight.txt", lines, Layout::Contiguous),
        file(&"p".repeat(100), b"kept for the host\n".to_vec(), Layout::Contiguous),
        file(&"k".repeat(100), b"for the shell to remove\n".to_vec(), Layout::Chained),
    ];
    let mut builder = Builder::new(9, 3, 2048);
    builder.label = "TAAJEXFAT";
    let image = builder.image(&root);
    if let Err(error) = std::fs::write(&args[1], image) {
        eprintln!("exfatmake: {}: {error}", args[1]);
        std::process::exit(1);
    }
}
