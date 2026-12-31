//! tfstool - make, inspect and populate a TaajFS image from the host.
//!
//! The Rust rewrite of tools/tfs/tfstool.c. The C tool stays as the
//! reference implementation, and `crosscheck.sh` checks that each tool
//! reads what the other writes - and that both write identical bytes.
//!
//!   tfstool mkfs  <image> [blocks] [--volume-id HEX | --volume-id-seed TEXT | --no-volume-id] [--encrypt[=SLOT]] [--version 26]
//!   tfstool --user NAME --password-file FILE ...      a system disk with user slots (K109):
//!                                             mkfs --encrypt=users, slot-add, slot-remove
//!                                             a random volume id (version 20, volid-1) unless told;
//!                                             encrypted (version 21, K184) under --key-file's key
//!   tfstool clone-id <image> [HEX]            a copied image given an id of its own (volid-1)
//!   tfstool dump  <image>
//!   tfstool fsck  <image> [--repair] [--upgrade]   check every block; exit 0 clean, 1 problems, 2 not checkable
//!   tfstool ls    <image> [dir]
//!   tfstool mkdir <image> <dir>               in a directory that exists
//!   tfstool put   <image> <name> <file>       create or replace, one commit
//!   tfstool get   <image> <name>              contents to stdout
//!   tfstool rm    <image> <name>
//!   tfstool touch <image> <name>              an empty file, or a newer stamp for one that is there
//!   tfstool attrs <image> <name>              its attributes: name, type, size, value (J111)
//!   tfstool setattr <image> <name> <attribute> <text>   a string attribute (version 10)
//!   tfstool indexes <image>                   the attributes indexed, and their types (J112)
//!   tfstool mkindex <image> <attribute> <type>  an index made (version 13; 14 for name, size, modified)
//!   tfstool query <image> <dir> <query>       the files under <dir> that match
//!   tfstool write <image> <name> <offset> <file>
//!   tfstool copies <image>                    a copy of every metadata block from now on (version 16, J116)
//!   tfstool damage <image> <name>             one byte of <name>'s inode block flipped on the disk, its copy
//!                                             kept: for the scrub to mend (M5's manual test, damage-1)
//!   tfstool grow <image> <blocks>             the volume made <blocks> long, the new blocks free (J118);
//!                                             an encrypted one's seal tree written past (--key-file, grow-crypt-1)
//!   tfstool trim <image>                      every free block's space given back to the host (J117)
//!   tfstool --key-file OLD rekey <image> <newkeyfile> [name]   an encrypted volume's key changed: the
//!                                             master key wrapped under the new key, the old slot retired (K184)
//!   tfstool compress <image> <name>           the file compressed: its clusters LZ4 where that saves a block (J117)
//!   tfstool quota <image> [<owner> <blocks> <files>]  each owner's limits and use; or one's limits set, 0 none (J117)
//!   tfstool shrink <image> <blocks>           the same, smaller: what is past the end moved below it;
//!                                             an encrypted one's seal tree after it (--key-file, shrink-2)
//!   tfstool snapshot <image> take|delete|rollback <snapshot>   (version 15, J114)
//!   tfstool snapshot <image> list                 the snapshots' names, and when each was taken
//!   tfstool snapshot <image> ls <snapshot> [dir]  a directory as the snapshot keeps it
//!   tfstool snapshot <image> get <snapshot> <name>  a file as the snapshot keeps it, to stdout
//!   tfstool snapshot <image> rollback <snapshot> [--keep NAME | --no-keep]
//!                                             the live tree kept as a snapshot by the time, or NAME (snap-2)
//!   tfstool snapshot <image> clone <snapshot> <name>   a writable clone of a snapshot (snap-2)
//!   tfstool snapshot <image> clones | delete-clone <name>
//!   tfstool snapshot <image> in <clone> put <name> <file> | get <name> | ls [dir] | rm <name> | mkdir <name>
//!   tfstool mkpool <out> --mirror A B [--mirror C D ...] | --stripe A B ... [--unit BLOCKS] [--blocks N]
//!                                             a pool on the images A B ... (fs-pool-1), its volume made;
//!                                             <out> a pool file naming them
//!   tfstool pool status <pool>                the pool's groups and members, as assembled
//!   tfstool gpt   <disk> <image> [esp]        a GPT disk whose TaajFS partition holds the volume (after an EFI system partition holding esp, a FAT image)
//!   tfstool bios  <disk> <mbr> <stage1> <stage2>  that GPT disk made to boot by BIOS too: the loader's boot code in the gap before its first partition (K134)
//!
//! `TAAJ_REPRODUCIBLE=1` in the environment (repro-2, src/repro.rs):
//! the same image from the same inputs - SOURCE_DATE_EPOCH for every
//! time written, a volume id not given made from the image's file name
//! (or `--volume-id-seed`), a GPT disk's GUIDs from its contents.
//!
//! A pool (fs-pool-1) is given wherever an image is, as
//! `pool:a.img,b.img` (its members found by their labels, in any order)
//! or as the pool file `mkpool` wrote. `--degraded` before the command
//! mounts it with an ONLINE member missing.
//!
//! `--key-file FILE` before the command: the 32-byte key an encrypted
//! volume's key slot is wrapped under (K184, src/sealed.rs). Every
//! command then opens the volume with it; without it, an encrypted
//! volume is not mounted.
//!
//! A name is a path from the root: `docs/notes`. The C tool knows no
//! directories; a volume that has had one made on it is marked (format
//! version 2), and the C tool then refuses it.

use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::process::ExitCode;

use tfstool::device::FileDevice;
use tfstool::sealed::{self, Disk};
use tfstool::dump::{dump, volume_id_text};
use tfstool::format::{BLOCK_SIZE, TYPE_DIR, TYPE_SOCKET, TYPE_SYMLINK};
use tfstool::repro::{self, Mode};
use tfstool::volume::{self, Volume};

const USAGE: &str = "\
usage: tfstool [--key-file FILE] <command> ...   FILE: the 32-byte key of an encrypted volume
       tfstool [--user NAME --password-file FILE] <command> ...   a system disk with user slots (K109)
       tfstool mkfs  <image> [blocks] [--volume-id HEX | --volume-id-seed TEXT | --no-volume-id] [--encrypt[=SLOT]] [--user-keys] [--version 26]
                                          (--encrypt=users: user slots, the first --user's;
                                          --user-keys: per-user keys, K184, with --encrypt)
       tfstool --user NAME --password-file FILE slot-add <image> <name> <passwordfile>
                                          a user's slot added, or their password changed
       tfstool --user NAME --password-file FILE slot-remove <image> <name>   (never the last)
       tfstool clone-id <image> [HEX]     a copy given a volume id of its own
       tfstool dump  <image>
       tfstool fsck  <image> [--repair] [--upgrade]
       tfstool ls    <image> [dir]
       tfstool mkdir <image> <dir>
       tfstool put   <image> <name> <file>
       tfstool get   <image> <name>
       tfstool rm    <image> <name>
       tfstool mv    <image> <from> <to>
       tfstool link  <image> <from> <to>   a second name for a file (version 9)
       tfstool touch <image> <name>
       tfstool attrs <image> <name>       its attributes (J111)
       tfstool setattr <image> <name> <attribute> <text>   a string attribute (version 10)
       tfstool indexes <image>            the attributes indexed (J112)
       tfstool mkindex <image> <attribute> <type>   an index made (version 13; 14 for name, size, modified)
       tfstool query <image> <dir> <query>   the files under <dir> that match
       tfstool write <image> <name> <offset> <file>
       tfstool copies <image>              a copy of every metadata block (version 16)
       tfstool grow <image> <blocks>       the volume made bigger (17 past 32 GiB)
       tfstool trim <image>                every free block's space given back (a hole in the image)
       tfstool --key-file OLD rekey <image> <newkeyfile> [name]   an encrypted volume moved to a new key (K184)
       tfstool compress <image> <name>     the file compressed, now and as it is written
       tfstool quota <image> [<owner> <blocks> <files>]
                                           each owner's limits and use; or one owner's limits set (0: none)
       tfstool shrink <image> <blocks>     the volume made smaller, what is past the end moved
                                           (encrypted: with --key-file; its seal tree moves too)
       tfstool snapshot <image> take|delete|rollback <snapshot>   (version 15)
       tfstool snapshot <image> list
       tfstool snapshot <image> ls <snapshot> [dir]
       tfstool snapshot <image> get <snapshot> <name>
       tfstool snapshot <image> rollback <snapshot> [--keep NAME | --no-keep]   the live tree kept (snap-2)
       tfstool snapshot <image> clone <snapshot> <name> | clones | delete-clone <name>
       tfstool snapshot <image> in <clone> put <name> <file> | get <name> | ls [dir] | rm <name> | mkdir <name>
       tfstool mkpool <out> --mirror A B [--mirror C D ...] | --stripe A B ... [--unit BLOCKS] [--blocks N]
                                           a pool on the images (which exist, sparse), <out> naming it
       tfstool pool status <pool>          <pool>: pool:a.img,b.img,... or mkpool's <out>, wherever an
                                           image is taken; [--degraded] before the command: a member missing
       tfstool pool replace <pool> <old> <new>   a member (its id, or its image) replaced by a new image
       tfstool pool attach <pool> <member> <new>   a side added to the member's column
       tfstool pool attach <image> <new>   a volume on one image made a mirror of two (offline)
       tfstool pool detach <pool> <member>       a side removed (its column keeps an ONLINE one)
       tfstool pool offline|online <pool> <member> [--discard]   a side taken out, or back
       tfstool pool add <pool> <image> | --mirror A B ... | --stripe A B ... [--unit BLOCKS]
                                           a new group (or the EMPTY one finished, given its images)
       tfstool pool scrub <pool>           every block read on every side, mended; a resilver finished
       tfstool pool import --only <member>... <pool>   a split brain settled: the others overwritten
                                           [--force] before the command: a new image that holds a volume,
                                           another pool's member or a partition table written over
       tfstool damage <pool> --member <member> <name>   a byte of one side's copy of the file's inode
       tfstool copies <image> --off        the copies of the metadata dropped
       tfstool gpt   <disk> <image> [esp]
       tfstool bios  <disk> <mbr> <stage1> <stage2>";

fn main() -> ExitCode {
    let owned: Vec<String> = env::args().skip(1).collect();
    let args: Vec<&str> = owned.iter().map(String::as_str).collect();
    // The reproducible mode (repro-2), from the environment once: a bad
    // value stops the tool before it writes anything.
    match Mode::from_env() {
        Ok(mode) => MODE.with(|m| m.set(mode)),
        Err(message) => {
            eprintln!("tfstool: {message}");
            return ExitCode::FAILURE;
        }
    }

    // Every failure comes back as a message. Printing happens in exactly
    // one place, and every failure exits non-zero - which the C tool
    // does not always do.
    match run(&args) {
        Ok(code) => code,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

/// Dispatches on the command line using *slice patterns*: each arm
/// matches the exact shape of the arguments and names the pieces. A
/// wrong number of arguments simply matches no arm and gets the usage.
fn run(args: &[&str]) -> Result<ExitCode, String> {
    // A pool mounted with an ONLINE member missing (fs-pool-1): only when
    // asked, each run; and in any place among the global options.
    DEGRADED.with(|d| d.set(false));
    tfstool::pool::set_force(false);
    let mut args = args;
    loop {
        match args {
            ["--degraded", ..] => DEGRADED.with(|d| d.set(true)),
            // A new image holding something else written over (fs-pool-1,
            // phase 3): only when asked, each run.
            ["--force", ..] => tfstool::pool::set_force(true),
            _ => break,
        }
        args = &args[1..];
    }
    let args = match args {
        ["--key-file", path, rest @ ..] => {
            let key = sealed::read_key_file(path)?;
            KEY.with(|k| k.set(Some(key)));
            rest
        }
        // A system disk with user slots (K109): opened by a user's
        // password, as the log-in opens it.
        ["--user", name, "--password-file", path, rest @ ..] => {
            sealed::set_user(name, sealed::read_password_file(path)?);
            rest
        }
        _ => args,
    };
    let mut args = args;
    loop {
        match args {
            ["--degraded", ..] => DEGRADED.with(|d| d.set(true)),
            ["--force", ..] => tfstool::pool::set_force(true),
            _ => break,
        }
        args = &args[1..];
    }
    match args {
        ["mkfs", image, options @ ..] if options.first().is_none_or(|o| o.starts_with("--")) => {
            let (encrypt, options) = encrypt_option(options);
            let (user_keys, options) = user_keys_option(options);
            let (big, options) = version_option(options)?;
            mkfs(image, 4096, volume_id_option(&options, image)?, encrypt, user_keys, big)
        }
        ["gpt", disk, image] => gpt(disk, image, None),
        ["gpt", disk, image, esp] => gpt(disk, image, Some(esp)),
        ["bios", disk, mbr, stage1, stage2] => bios(disk, mbr, stage1, stage2),
        ["mkfs", image, blocks, options @ ..] => {
            let blocks = blocks
                .parse::<u64>()
                .map_err(|_| format!("mkfs: '{blocks}' is not a block count"))?;
            let (encrypt, options) = encrypt_option(options);
            let (user_keys, options) = user_keys_option(options);
            let (big, options) = version_option(options)?;
            mkfs(image, blocks, volume_id_option(&options, image)?, encrypt, user_keys, big)
        }

        ["mkpool", out, options @ ..] => {
            let shape = tfstool::pool::parse_shape(options)?;
            let id = if mode().reproducible() { repro::volume_id_from_seed(repro::seed_of_image(out)) } else { random_volume_id()? };
            let status = tfstool::pool::mkpool(out, &shape, id, mode().reproducible())?;
            print!("{status}");
            println!("mkpool: {out} names the pool");
            Ok(ExitCode::SUCCESS)
        }
        // A pool is never encrypted: a key given with one is a mistake.
        [_, image, ..] if key().is_some() && tfstool::pool::members(image).is_some() => Err(String::from("--key-file given, but a pool is not encrypted")),
        ["pool", "status", image] => {
            let names = tfstool::pool::members(image).ok_or_else(|| format!("pool: {image} is not a pool (pool:a.img,b.img, or a pool file)"))?;
            let mut pool = tfstool::pool::assemble(&names, true, degraded())?;
            // Judged as a mount would judge it, nothing written.
            let judged = pool.inspect();
            print!("{}", pool.status());
            for note in pool.notes() {
                println!("note: {note}");
            }
            match judged {
                Ok(()) => Ok(ExitCode::SUCCESS),
                Err(why) => {
                    println!("pool: not mountable: {why}");
                    Ok(ExitCode::FAILURE)
                }
            }
        }

        ["pool", "import", "--only", rest @ ..] if rest.len() >= 2 => pool_import(rest[rest.len() - 1], &rest[..rest.len() - 1]),
        ["pool", "attach", image, new] if tfstool::pool::members(image).is_none() => pool_convert(image, new),
        ["pool", command @ ("replace" | "attach" | "detach" | "offline" | "online" | "add" | "scrub"), image, rest @ ..] => pool_command(command, image, rest),
        ["damage", image, "--member", member, name] => damage_member(image, member, name),
        ["copies", image, "--off"] => {
            let mut v = open(image)?;
            if !v.superblock().copies() {
                println!("copies: none to drop");
                return Ok(ExitCode::SUCCESS);
            }
            let free = v.free_blocks();
            v.drop_copies().map_err(|e| format!("copies: {e}"))?;
            println!("copies: dropped; version {} ({} blocks given back)", v.superblock().version, v.free_blocks() - free);
            Ok(ExitCode::SUCCESS)
        }

        // A pool's id is its members' too: not changed (fs-pool-1).
        ["clone-id", image, ..] if tfstool::pool::members(image).is_some() => Err(String::from("clone-id: a pool's volume id is its members' pool id: not changed")),
        ["grow" | "shrink", image, _] if tfstool::pool::members(image).is_some() => Err(format!("{}: a pool is not resized (its size is its groups')", args[0])),

        ["clone-id", image, given @ ..] if given.len() <= 1 => {
            // Random even in the reproducible mode: clone-id is asked for
            // to make a copy differ from its original (volid-1), and no
            // build makes a disk with it.
            let id = match given.first() {
                Some(hex) => parse_volume_id(hex)?,
                None => random_volume_id()?,
            };
            let mut v = open(image)?;
            let old = v.volume_id();
            v.set_volume_id(id).map_err(|e| format!("clone-id: {e}"))?;
            match old {
                Some(old) => println!("clone-id: {} -> {}", volume_id_text(&old), volume_id_text(&id)),
                None => println!("clone-id: none -> {}", volume_id_text(&id)),
            }
            Ok(ExitCode::SUCCESS)
        }

        // A pool's member alone: its blocks are a part of a volume.
        ["dump" | "fsck", image, ..] if tfstool::pool::members(image).is_none() && pool_member(image) => {
            Err(format!("{}: {image} is a member of a pool: give the pool (pool:a.img,b.img, or its pool file)", args[0]))
        }
        ["dump", image] => {
            let mut disk = match tfstool::pool::members(image) {
                // A pool: its members read, nothing written; judged as a
                // mount would judge it (a split brain is not reported as
                // one side's tree).
                Some(names) => Disk::Pool(Box::new(inspected(&names)?)),
                None => {
                    let file = File::open(image).map_err(|e| format!("cannot open {image}: {e}"))?;
                    Disk::open(FileDevice::new(file), key().as_ref())?
                }
            };
            let healthy = dump(&mut disk, &mut io::stdout().lock())
                .map_err(|e| format!("dump: {e}"))?;
            Ok(if healthy {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            })
        }

        ["fsck", image, flags @ ..] if flags.iter().all(|f| matches!(*f, "--repair" | "--upgrade")) => {
            fsck(image, flags.contains(&"--repair"), flags.contains(&"--upgrade"))
        }

        ["ls", image] => ls(image, ""),
        ["ls", image, directory] => ls(image, directory),

        ["snapshot", image, rest @ ..] => snapshot(image, rest),

        ["grow" | "shrink", image, blocks] => {
            let blocks = blocks.parse::<u64>().map_err(|_| format!("{}: '{blocks}' is not a block count", args[0]))?;
            resize(image, blocks, args[0] == "grow")
        }

        // A new key (K184's rotation): the master key wrapped under the
        // key in KEYFILE, in the empty slot; then the slot of the key that
        // opened the volume (--key-file's) emptied. A cut at any point
        // leaves one of the two keys opening it (taajfs::seal::rekey).
        // A user slot added or its password changed (K109): the volume
        // opened by --user's password, the new one from a file.
        ["slot-add", image, name, password_file] => {
            let password = sealed::read_password_file(password_file)?;
            let mut v = open(image)?;
            let sealed = v.device_mut().sealed().ok_or("slot-add: the volume is not encrypted")?;
            let mut salt = [0u8; 16];
            taajfs::seal::Crypto::random(&mut sealed::HostCrypto, &mut salt);
            let key = sealed::derive(&password, &sealed::NEW_COSTS, &salt);
            sealed.set_user_slot(name, &key, sealed::NEW_COSTS, salt).map_err(|e| format!("slot-add: {e}"))?;
            commit_slots(&mut v).map_err(|e| format!("slot-add: {e}"))?;
            println!("slot-add: {name}'s slot written");
            Ok(ExitCode::SUCCESS)
        }
        ["slot-remove", image, name] => {
            let mut v = open(image)?;
            v.device_mut().sealed().ok_or("slot-remove: the volume is not encrypted")?.remove_user_slot(name).map_err(|e| format!("slot-remove: {e}"))?;
            commit_slots(&mut v).map_err(|e| format!("slot-remove: {e}"))?;
            println!("slot-remove: {name}'s slot removed");
            Ok(ExitCode::SUCCESS)
        }
        ["rekey", image, new_key, name @ ..] if name.len() <= 1 => {
            let new_key = sealed::read_key_file(new_key)?;
            // The same key under a new name is the slot renamed: a
            // volume made with --encrypt given to the key ring
            // ("keyd:NAME", tfs-crypt-4) - as crash-safe as a new key.
            if key() == Some(new_key) && name.is_empty() {
                return Err("rekey: the new key is the old one (give a name to rename its slot)".to_string());
            }
            let mut v = open(image)?;
            let old = v.device().opened_by().ok_or("rekey: the volume is not encrypted (give its key with --key-file)")?.to_string();
            let name = match name.first() {
                Some(name) => name.to_string(),
                None if old == sealed::KEY_FILE_SLOT => format!("{}.2", sealed::KEY_FILE_SLOT),
                None => sealed::KEY_FILE_SLOT.to_string(),
            };
            let id = v.device_mut().sealed().expect("encrypted").volume_id();
            // The master key, from the superblock as the disk has it.
            let file = OpenOptions::new().read(true).open(image).map_err(|e| format!("cannot open {image}: {e}"))?;
            let (device, _) = FileDevice::find(file).map_err(|e| format!("cannot read {image}: {e}"))?;
            let old_key = key().expect("opened with a key");
            let mut master = None;
            let _ = taajfs::seal::Sealed::open(device, sealed::HostCrypto, |_, id, wrapped| {
                master = master.or_else(|| sealed::unwrap(&old_key, id, wrapped));
                master
            });
            let master = master.ok_or("rekey: the master key could not be unwrapped")?;
            let wrapped = sealed::wrap(&new_key, &id, &master);
            taajfs::seal::rekey(&mut v, &old, &name, &wrapped).map_err(|e| format!("rekey: {e}"))?;
            println!("rekey: the volume opens with the new key (slot {name}); the old one (slot {old}) is retired");
            Ok(ExitCode::SUCCESS)
        }

        ["trim", image] => {
            let mut v = open(image)?;
            let free = v.free_blocks();
            let told = v.trim().map_err(|e| format!("trim: {e}"))?;
            println!("trim: {told} of {free} free blocks given back to the host");
            Ok(ExitCode::SUCCESS)
        }

        ["compress", image, name] => {
            let mut v = open(image)?;
            let saved = v.compress_file(name).map_err(|e| format!("compress: {e}"))?;
            println!("compress: {name}: {saved} blocks saved");
            Ok(ExitCode::SUCCESS)
        }

        ["quota", image] => {
            let v = open(image)?;
            match v.quotas() {
                None => println!("quota: none kept"),
                Some(quotas) => {
                    let limit = |n: u64| if n == 0 { "-".to_string() } else { n.to_string() };
                    println!("{:>10} {:>12} {:>12} {:>10} {:>10}", "owner", "blocks", "limit", "files", "limit");
                    for (owner, q) in quotas {
                        let over = if q.over() { "  over" } else { "" };
                        println!("{owner:>10} {:>12} {:>12} {:>10} {:>10}{over}", q.blocks, limit(q.block_limit), q.files, limit(q.file_limit));
                    }
                }
            }
            Ok(ExitCode::SUCCESS)
        }

        ["quota", image, owner, blocks, files] => {
            let number = |what: &str, text: &str| text.parse::<u64>().map_err(|_| format!("quota: {what} {text:?} is not a number"));
            let owner = u32::try_from(number("owner", owner)?).map_err(|_| "quota: no such owner".to_string())?;
            let (blocks, files) = (number("blocks", blocks)?, number("files", files)?);
            let mut v = open(image)?;
            v.set_quota(owner, blocks, files).map_err(|e| format!("quota: {e}"))?;
            let q = v.quotas().and_then(|q| q.get(&owner).copied()).unwrap_or_default();
            println!("quota: owner {owner} uses {} blocks and {} files; limits {blocks} and {files} (0: none)", q.blocks, q.files);
            Ok(ExitCode::SUCCESS)
        }

        ["copies", image] => {
            let mut v = open(image)?;
            let free = v.free_blocks();
            v.allow_copies().map_err(|e| format!("copies: {e}"))?;
            println!("copies: version {}; every metadata block has its copy ({} blocks taken)", v.superblock().version, free - v.free_blocks());
            Ok(ExitCode::SUCCESS)
        }

        // M5's manual test: "corrupt a block from the host: the scrub mends
        // it". The block is the file's inode (a directory's for a
        // directory), the bit flipped where scrub-test.sh flips it; only
        // on a plain volume that keeps copies, so the damage can be mended.
        ["damage", image, name] => {
            let mut v = open(image)?;
            if !v.superblock().copies() {
                return Err(format!("damage: {image} keeps no copies of its metadata - nothing could mend it (tfstool copies {image} first)"));
            }
            let block = v.lookup(name).map_err(|e| format!("damage: {name}: {e}"))?.inode;
            let copy = tfstool::format::copy_of(v.superblock().total_blocks, block);
            drop(v);
            if encrypted(image) {
                return Err(format!("damage: {image} is encrypted - only a plain volume's block is damaged here"));
            }
            damage_block(image, block)?;
            println!("damage: {name}'s block {block} damaged (one byte); its copy at block {copy} kept - read the file, or run `scrub`, to mend it");
            Ok(ExitCode::SUCCESS)
        }

        ["mkdir", image, name] => {
            open(image)?
                .make_directory(name)
                .map_err(|e| format!("mkdir: {name}: {e}"))?;
            println!("mkdir: ok");
            Ok(ExitCode::SUCCESS)
        }

        ["put", image, name, source] => {
            let data = fs::read(source).map_err(|e| format!("cannot read {source}: {e}"))?;
            let mut v = open(image)?;
            v.put(name, &data).map_err(|e| format!("put: {e}"))?;
            println!("put: {} bytes -> {name} (ok)", data.len());
            Ok(ExitCode::SUCCESS)
        }

        ["get", image, name] => {
            let mut v = open(image)?;
            let file = v.lookup(name).map_err(|e| format!("get: {name}: {e}"))?;
            let data = v.read_all(&file).map_err(|e| format!("get: {e}"))?;
            io::stdout()
                .lock()
                .write_all(&data)
                .map_err(|e| format!("get: {e}"))?;
            Ok(ExitCode::SUCCESS)
        }

        ["rm", image, name] => {
            open(image)?
                .delete(name)
                .map_err(|e| format!("rm: {name}: {e}"))?;
            println!("rm: ok");
            Ok(ExitCode::SUCCESS)
        }

        ["mv", image, from, to] => {
            open(image)?
                .rename(from, to)
                .map_err(|e| format!("mv: {from} to {to}: {e}"))?;
            println!("mv: ok");
            Ok(ExitCode::SUCCESS)
        }

        // A second name for a file (J109): the volume becomes version 9.
        ["link", image, from, to] => {
            open(image)?
                .link(from, to)
                .map_err(|e| format!("link: {from} as {to}: {e}"))?;
            println!("link: ok");
            Ok(ExitCode::SUCCESS)
        }

        // A file's attributes (J111) - or a directory's (version 23) -
        // each one's name, type (its four letters), size and - text, or
        // hex - its value.
        ["attrs", image, name] => {
            let list = open(image)?.attributes(name).map_err(|e| format!("attrs: {name}: {e}"))?;
            for attribute in list {
                let kind: String = attribute.kind.to_be_bytes().iter().map(|&b| b as char).collect();
                let value = match core::str::from_utf8(&attribute.value) {
                    Ok(text) if attribute.kind == tfstool::format::attribute_type::STRING => String::from(text),
                    _ => attribute.value.iter().map(|b| format!("{b:02x}")).collect(),
                };
                println!("{}  {kind}  {}  {value}", attribute.name, attribute.value.len());
            }
            Ok(ExitCode::SUCCESS)
        }

        // A string attribute (J111): the volume becomes version 10 - 23
        // if it is a directory's.
        ["setattr", image, name, attribute, text] => {
            let given = tfstool::format::Attribute::new(attribute, tfstool::format::attribute_type::STRING, text.as_bytes());
            open(image)?.set_attribute(name, given).map_err(|e| format!("setattr: {name}: {attribute}: {e}"))?;
            println!("setattr: ok");
            Ok(ExitCode::SUCCESS)
        }

        // Indexes and queries (J112): the volume becomes version 13 at
        // its first index, 14 at its first of a file's own name, size or
        // time. A type is named as `attr set -t` names it.
        ["indexes", image] => {
            for (name, kind) in open(image)?.indexes().map_err(|e| format!("indexes: {e}"))? {
                println!("{name}  {}", tfstool::format::attribute_type::name_of(kind));
            }
            Ok(ExitCode::SUCCESS)
        }
        ["mkindex", image, attribute, kind] => {
            let kind = tfstool::format::attribute_type::named(kind).ok_or_else(|| format!("mkindex: {kind}: not a type (string, int32, int64, double, bool, time)"))?;
            open(image)?.make_index(attribute, kind).map_err(|e| format!("mkindex: {attribute}: {e}"))?;
            println!("mkindex: ok");
            Ok(ExitCode::SUCCESS)
        }
        ["query", image, dir, query] => {
            for path in open(image)?.query(dir, query).map_err(|e| format!("query: {e}"))? {
                println!("{path}");
            }
            Ok(ExitCode::SUCCESS)
        }

        ["touch", image, name] => {
            // As Unix's touch: a file that is there is marked changed (a
            // new stamp, on a volume that keeps them); one that is not is
            // made, empty.
            let mut volume = open(image)?;
            let done = match volume.lookup(name) {
                Ok(_) => volume.touch(name),
                Err(_) => volume.create(name),
            };
            done.map_err(|e| format!("touch: {name}: {e}"))?;
            println!("touch: ok");
            Ok(ExitCode::SUCCESS)
        }

        ["write", image, name, offset, source] => {
            let offset = offset
                .parse::<u64>()
                .map_err(|_| format!("write: '{offset}' is not an offset"))?;
            let data = fs::read(source).map_err(|e| format!("cannot read {source}: {e}"))?;
            let written = open(image)?
                .write_at(name, offset, &data)
                .map_err(|e| format!("write: {name}: {e}"))?;
            println!("write: {written} bytes at {offset} -> {name} (ok)");
            Ok(ExitCode::SUCCESS)
        }

        _ => Err(USAGE.to_string()),
    }
}

/// `tfstool fsck`: see tfstool::fsck. Read-only unless repairing or
/// upgrading; a volume in a partition is found as the other commands
/// find it.
fn fsck(image: &str, repair: bool, upgrade: bool) -> Result<ExitCode, String> {
    if let Some(names) = tfstool::pool::members(image) {
        let pool = if repair || upgrade { tfstool::pool::assemble(&names, false, degraded())? } else { inspected(&names)? };
        let device = Disk::Pool(Box::new(pool));
        let (_, status) = tfstool::fsck::fsck_with(device, None, repair, upgrade, &mut io::stdout().lock()).map_err(|e| format!("fsck: {e}"))?;
        return Ok(ExitCode::from(status));
    }
    let file = OpenOptions::new()
        .read(true)
        .write(repair || upgrade)
        .open(image)
        .map_err(|e| format!("cannot open {image}: {e}"))?;
    let (device, _) = FileDevice::find(file).map_err(|e| format!("cannot read {image}: {e}"))?;
    let mut device = Disk::open(device, key().as_ref())?;
    let slots = device.check_user_slots();
    if let (Disk::Plain(_), Some(slots)) = (&device, &slots) {
        // A system disk with no user given (K109): its slot block alone.
        let status = tfstool::fsck::slots_only(slots, repair || upgrade, &mut io::stdout().lock()).map_err(|e| format!("fsck: {e}"))?;
        return Ok(ExitCode::from(status));
    }
    let (_, status) = tfstool::fsck::fsck_with(device, slots, repair, upgrade, &mut io::stdout().lock()).map_err(|e| format!("fsck: {e}"))?;
    Ok(ExitCode::from(status))
}

/// What is in one directory. Without directories in it, the output is
/// what it always was - and what the C tool prints.
/// The snapshots of a volume (J114): taken, deleted, rolled back to,
/// listed, and read inside.
fn snapshot(image: &str, args: &[&str]) -> Result<ExitCode, String> {
    let mut v = open(image)?;
    match args {
        ["take", name] => {
            v.snapshot(name).map_err(|e| format!("snapshot: {name}: {e}"))?;
            println!("snapshot: {name} taken");
        }
        ["delete", name] => {
            v.delete_snapshot(name).map_err(|e| format!("snapshot: {name}: {e}"))?;
            println!("snapshot: {name} deleted, {} blocks free", v.free_blocks());
        }
        // The live tree as it was kept as a snapshot in the same commit
        // (snap-2): named by the time, or `--keep NAME`; `--no-keep` not.
        ["rollback", name, how @ ..] => {
            let keep = match how {
                [] => Some(v.rollback_name().map_err(|e| format!("snapshot: {e}"))?),
                ["--keep", keep] => Some(keep.to_string()),
                ["--no-keep"] => None,
                _ => return Err(USAGE.to_string()),
            };
            v.roll_back_keeping(name, keep.as_deref()).map_err(|e| format!("snapshot: {name}: {e}"))?;
            match keep {
                Some(keep) => println!("snapshot: the volume is {name} again; what it was is the snapshot {keep}"),
                None => println!("snapshot: the volume is {name} again"),
            }
        }
        // Writable clones (snap-2).
        ["clone", snapshot, name] => {
            v.clone_snapshot(snapshot, name).map_err(|e| format!("snapshot: clone {name} of {snapshot}: {e}"))?;
            println!("snapshot: {name} is a writable clone of {snapshot}");
        }
        ["clones"] => {
            let mut list = v.clone_times().map_err(|e| format!("snapshot: {e}"))?;
            list.sort();
            for (name, time) in &list {
                println!("  {name}  {}", when(*time, "made"));
            }
            println!("  {} clones", list.len());
        }
        ["delete-clone", name] => {
            v.delete_clone(name).map_err(|e| format!("snapshot: {name}: {e}"))?;
            println!("snapshot: the clone {name} deleted, {} blocks free", v.free_blocks());
        }
        ["in", name, command @ ..] => {
            let name = *name;
            let done = v.in_clone(name, |v| -> taajfs::volume::Result<Option<Vec<u8>>> {
                match command {
                    ["put", path, source] => {
                        let data = fs::read(source).map_err(|e| taajfs::Error::Corrupt(format!("cannot read {source}: {e}")))?;
                        v.put(path, &data).map(|()| None)
                    }
                    ["get", path] => {
                        let file = v.lookup(path)?;
                        v.read_all(&file).map(Some)
                    }
                    ["ls", directory @ ..] if directory.len() <= 1 => {
                        let mut entries = v.list_in(directory.first().copied().unwrap_or(""))?;
                        entries.sort_by(|a, b| a.name.cmp(&b.name));
                        let mut out = String::new();
                        for entry in &entries {
                            match entry.kind {
                                TYPE_DIR => out.push_str(&format!("  {:<24} {:>8}\n", format!("{}/", entry.name), "dir")),
                                TYPE_SOCKET => out.push_str(&format!("  {:<24} {:>8}\n", entry.name, "socket")),
                                _ => out.push_str(&format!("  {:<24} {:>8}\n", entry.name, entry.size)),
                            }
                        }
                        Ok(Some(out.into_bytes()))
                    }
                    ["rm", path] => v.delete(path).map(|()| None),
                    ["mkdir", path] => v.make_directory(path).map(|()| None),
                    _ => Err(taajfs::Error::Name),
                }
            });
            match done {
                Err(taajfs::Error::Name) if !matches!(command, ["put" | "get" | "rm" | "mkdir", ..] | ["ls", ..]) => return Err(USAGE.to_string()),
                Err(e) => return Err(format!("snapshot: in {name}: {e}")),
                Ok(Some(bytes)) => io::stdout().lock().write_all(&bytes).map_err(|e| format!("snapshot: {e}"))?,
                Ok(None) => {}
            }
        }
        ["list"] => {
            let mut list = v.snapshot_times().map_err(|e| format!("snapshot: {e}"))?;
            list.sort();
            for (name, time) in &list {
                println!("  {name}  {}", when(*time, "taken"));
            }
            println!("  {} snapshots", list.len());
        }
        ["ls", name, directory @ ..] if directory.len() <= 1 => {
            let directory = directory.first().copied().unwrap_or("");
            let mut entries = v.snapshot_list(name, directory).map_err(|e| format!("snapshot: {name}: {directory}: {e}"))?;
            entries.sort_by(|a, b| a.name.cmp(&b.name));
            for entry in &entries {
                match entry.kind {
                    TYPE_DIR => println!("  {:<24} {:>8}", format!("{}/", entry.name), "dir"),
                    TYPE_SYMLINK => println!("  {:<24} {:>8}", entry.name, "link"),
                    TYPE_SOCKET => println!("  {:<24} {:>8}", entry.name, "socket"),
                    _ => println!("  {:<24} {:>8}", entry.name, entry.size),
                }
            }
        }
        ["get", name, path] => {
            let file = v.snapshot_lookup(name, path).map_err(|e| format!("snapshot: {name}: {path}: {e}"))?;
            let mut data = vec![0; file.size as usize];
            let read = v.snapshot_read_at(&file, 0, &mut data).map_err(|e| format!("snapshot: {name}: {path}: {e}"))?;
            data.truncate(read);
            io::stdout().lock().write_all(&data).map_err(|e| format!("snapshot: {e}"))?;
        }
        _ => return Err(USAGE.to_string()),
    }
    Ok(ExitCode::SUCCESS)
}

fn ls(image: &str, directory: &str) -> Result<ExitCode, String> {
    let mut v = open(image)?;
    let entries = v.list_in(directory).map_err(|e| format!("ls: {directory}: {e}"))?;
    let mut directories = 0;
    for entry in &entries {
        if entry.kind == TYPE_DIR {
            println!("  {:<24} {:>8}", format!("{}/", entry.name), "dir");
            directories += 1;
        } else if entry.kind == TYPE_SYMLINK {
            // A symbolic link (version 8): what it names.
            let path = if directory.is_empty() { entry.name.clone() } else { format!("{directory}/{}", entry.name) };
            let target = v.read_link(&path).map_err(|e| format!("ls: {path}: {e}"))?;
            println!("  {:<24} {:>8} -> {}", entry.name, "link", String::from_utf8_lossy(&target));
        } else if entry.kind == TYPE_SOCKET {
            // A socket's node (version 25): a name, no bytes.
            println!("  {:<24} {:>8}", entry.name, "socket");
        } else {
            println!("  {:<24} {:>8}", entry.name, entry.size);
        }
    }
    let files = entries.len() - directories;
    if directories == 0 {
        println!("  {files} files, {} blocks free", v.free_blocks());
    } else {
        println!("  {directories} directories, {files} files, {} blocks free", v.free_blocks());
    }
    Ok(ExitCode::SUCCESS)
}

/// Makes `disk` a GPT disk (K11) with one partition, of TaajFS's type,
/// holding the volume in `image`: 1 MiB in, where partitioning tools put
/// the first one. TheTaaJ's file service finds the volume there, and so
/// do this tool's other commands (`taajfs::partition`). Its GUIDs - the
/// disk's and the partition's - are random, as every tool makes them.
///
/// With `esp`, an EFI system partition holding that FAT image comes
/// first, and TaajFS after it (at a whole MiB): the disk K12's installer
/// makes, made on the host - for K132's test of A and B kernels.
fn gpt(disk: &str, image: &str, esp: Option<&str>) -> Result<ExitCode, String> {
    use taajfs::partition::{gpt_table, Partition, ESP_GUID, GPT_FIRST, SECTOR, TAAJFS_GUID};
    let volume = fs::read(image).map_err(|e| format!("gpt: cannot read {image}: {e}"))?;
    let esp_image = match esp {
        Some(path) => Some(fs::read(path).map_err(|e| format!("gpt: cannot read {path}: {e}"))?),
        None => None,
    };
    let esp_count = esp_image.as_ref().map_or(0, |bytes| (bytes.len() as u64).div_ceil(SECTOR as u64));
    let first = if esp_image.is_some() { (GPT_FIRST + esp_count).div_ceil(GPT_FIRST) * GPT_FIRST } else { GPT_FIRST };
    let count = (volume.len() as u64).div_ceil(SECTOR as u64);
    // The partitions, then the copy of the table: 33 sectors at the end.
    let total = first + count + 33;
    // In the reproducible mode (repro-2) the GUIDs come from the disk's
    // contents, as mkiso's MBR signature does: one disk, one set of
    // GUIDs, whoever makes it; another disk, others.
    let random = if mode().reproducible() {
        repro::guid_seed(&[&volume, esp_image.as_deref().unwrap_or(&[])])
    } else {
        let mut random = [0u8; 48];
        tfstool::random::fill(&mut random)
            .map_err(|e| format!("gpt: no random numbers for the GUIDs: {e}"))?;
        random
    };
    // A version-4 GUID: random but for its version and variant bits (the
    // version in byte 7, the third field being stored little-endian).
    let guid = |bytes: &[u8]| {
        let mut g = [0u8; 16];
        g.copy_from_slice(bytes);
        g[7] = (g[7] & 0x0F) | 0x40;
        g[8] = (g[8] & 0x3F) | 0x80;
        g
    };
    let mut partitions = Vec::new();
    if esp_image.is_some() {
        partitions.push(Partition { kind: ESP_GUID, guid: guid(&random[32..]), first: GPT_FIRST, count: esp_count, name: "EFI system partition" });
    }
    partitions.push(Partition { kind: TAAJFS_GUID, guid: guid(&random[16..32]), first, count, name: "TaajFS" });
    let sectors = gpt_table(total, guid(&random[..16]), &partitions)
        .ok_or_else(|| format!("gpt: {image} does not fit a disk of {total} sectors"))?;
    let mut file = File::create(disk).map_err(|e| format!("gpt: cannot create {disk}: {e}"))?;
    file.set_len(total * SECTOR as u64).map_err(|e| format!("gpt: {e}"))?;
    let mut write_at = |offset: u64, bytes: &[u8]| file.seek(SeekFrom::Start(offset)).and_then(|_| file.write_all(bytes));
    for (lba, sector) in &sectors {
        write_at(lba * SECTOR as u64, sector).map_err(|e| format!("gpt: {e}"))?;
    }
    if let Some(bytes) = &esp_image {
        write_at(GPT_FIRST * SECTOR as u64, bytes).map_err(|e| format!("gpt: {e}"))?;
    }
    write_at(first * SECTOR as u64, &volume).map_err(|e| format!("gpt: {e}"))?;
    Ok(ExitCode::SUCCESS)
}

/// Puts the BIOS loader's boot code on a GPT disk (K134's BIOS half):
/// mbr.bin's code in the protective MBR, the disk's stage1 and stage2 in
/// the gap before the first partition (taajfs::partition::bios_boot,
/// which `install` uses too).
fn bios(disk: &str, mbr: &str, stage1: &str, stage2: &str) -> Result<ExitCode, String> {
    use taajfs::partition::{bios_boot, SECTOR};
    let read = |path: &str| fs::read(path).map_err(|e| format!("bios: cannot read {path}: {e}"));
    let (mbr, stage1, stage2) = (read(mbr)?, read(stage1)?, read(stage2)?);
    let mut file = File::options().read(true).write(true).open(disk).map_err(|e| format!("bios: cannot open {disk}: {e}"))?;
    let mut head = vec![0u8; 2 * SECTOR];
    file.read_exact(&mut head).map_err(|e| format!("bios: {disk}: {e}"))?;
    if &head[SECTOR..SECTOR + 8] != b"EFI PART" {
        return Err(format!("bios: {disk} has no GPT"));
    }
    let at = |o: usize, n: usize| head[SECTOR + o..SECTOR + o + n].iter().rev().fold(0u64, |v, &b| v << 8 | u64::from(b));
    let (table, count, size) = (at(72, 8), at(80, 4), at(84, 4));
    let mut entries = vec![0u8; (count * size) as usize];
    file.seek(SeekFrom::Start(table * SECTOR as u64))
        .and_then(|_| file.read_exact(&mut entries))
        .map_err(|e| format!("bios: {disk}: {e}"))?;
    // The first sector any partition uses: the boot code must end before it.
    let first = entries
        .chunks(size as usize)
        .filter(|e| e[..16].iter().any(|&b| b != 0))
        .map(|e| u64::from_le_bytes(e[32..40].try_into().unwrap()))
        .min()
        .ok_or_else(|| format!("bios: {disk} has no partitions"))?;
    let mut sector0: [u8; SECTOR] = head[..SECTOR].try_into().unwrap();
    let writes = bios_boot(&mut sector0, first, &mbr, &stage1, &stage2)
        .ok_or("bios: the boot code is not mbr.bin, diskboot.bin and stage2.bin, or does not fit before the first partition")?;
    let mut write_at = |lba: u64, bytes: &[u8]| file.seek(SeekFrom::Start(lba * SECTOR as u64)).and_then(|_| file.write_all(bytes));
    write_at(0, &sector0).map_err(|e| format!("bios: {e}"))?;
    for (lba, bytes) in &writes {
        write_at(*lba, bytes).map_err(|e| format!("bios: {e}"))?;
    }
    Ok(ExitCode::SUCCESS)
}

thread_local! {
    /// The key `--key-file` gave, for an encrypted volume.
    static KEY: std::cell::Cell<Option<[u8; 32]>> = const { std::cell::Cell::new(None) };
    /// The reproducible mode or not (repro-2): main sets it from the
    /// environment; a test sets its own, each on its thread.
    static MODE: std::cell::Cell<Mode> = const { std::cell::Cell::new(Mode::Ordinary) };
    /// `--degraded`: a pool mounted with a member missing (fs-pool-1).
    static DEGRADED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn degraded() -> bool {
    DEGRADED.with(|d| d.get())
}

fn key() -> Option<[u8; 32]> {
    KEY.with(|k| k.get())
}

fn mode() -> Mode {
    MODE.with(|m| m.get())
}

/// Whether the image holds an encrypted volume (version 21's feature),
/// by its superblocks' plaintext.
/// One byte of block `number` of the volume in `image` flipped (bit 6,
/// 100 bytes in, as scrub-test.sh does), written past the volume, on the
/// file itself: the block's checksum no longer matches.
fn damage_block(image: &str, number: u64) -> Result<(), String> {
    let file = OpenOptions::new().read(true).write(true).open(image).map_err(|e| format!("cannot open {image}: {e}"))?;
    let (_, first) = FileDevice::find(file.try_clone().map_err(|e| format!("cannot open {image}: {e}"))?).map_err(|e| format!("cannot read {image}: {e}"))?;
    let at = first.unwrap_or(0) * taajfs::partition::SECTOR as u64 + number * BLOCK_SIZE as u64 + 100;
    let mut file = file;
    let mut byte = [0u8; 1];
    file.seek(SeekFrom::Start(at)).and_then(|_| file.read_exact(&mut byte)).map_err(|e| format!("cannot read {image}: {e}"))?;
    byte[0] ^= 0x40;
    file.seek(SeekFrom::Start(at)).and_then(|_| file.write_all(&byte)).and_then(|_| file.sync_all()).map_err(|e| format!("cannot write {image}: {e}"))
}

/// Whether the image holds a pool's member (fs-pool-1, FEATURE_POOL), by
/// its superblocks.
fn pool_member(image: &str) -> bool {
    let Ok(file) = File::open(image) else { return false };
    let Ok((mut device, _)) = FileDevice::find(file) else { return false };
    (0..2).any(|slot| {
        let mut block = tfstool::format::empty_block();
        use taajfs::BlockDevice;
        device.read_block(slot, &mut block).is_ok()
            && tfstool::format::Superblock::block_is_valid(&block)
            && tfstool::format::Superblock::parse(&block).features() & tfstool::format::FEATURE_POOL != 0
    })
}

fn encrypted(image: &str) -> bool {
    let Ok(file) = File::open(image) else { return false };
    let Ok((mut device, _)) = FileDevice::find(file) else { return false };
    (0..2).any(|slot| {
        let mut block = tfstool::format::empty_block();
        use taajfs::BlockDevice;
        device.read_block(slot, &mut block).is_ok()
            && tfstool::format::Superblock::block_is_valid(&block)
            && tfstool::format::Superblock::parse(&block).features() & tfstool::format::FEATURE_ENCRYPTED != 0
    })
}

/// mkfs's `--encrypt`, taken out of its options: the name of the key
/// slot the key file's key opens - "key-file", or what `--encrypt=NAME`
/// says ("keyd:NAME" for a key the key ring is to keep, tfs-crypt-4).
fn encrypt_option<'a>(options: &[&'a str]) -> (Option<&'a str>, Vec<&'a str>) {
    let slot = options.iter().find_map(|&o| if o == "--encrypt" { Some(sealed::KEY_FILE_SLOT) } else { o.strip_prefix("--encrypt=") });
    (slot, options.iter().copied().filter(|&o| o != "--encrypt" && !o.starts_with("--encrypt=")).collect())
}

/// mkfs's `--user-keys` (K184), taken out of its options: an encrypted
/// volume whose files' data a user's key may seal.
fn user_keys_option(options: Vec<&str>) -> (bool, Vec<&str>) {
    let given = options.contains(&"--user-keys");
    (given, options.into_iter().filter(|&o| o != "--user-keys").collect())
}

/// mkfs's `--version 26`, taken out of its options: a volume of version
/// 26 from the start (fs-pool-1: block numbers past u32, a 64-bit
/// generation, files of four levels of index). The only version it
/// takes: without it mkfs makes version 1, raised by what needs more,
/// as the C tool's volumes are.
fn version_option(options: Vec<&str>) -> Result<(bool, Vec<&str>), String> {
    let Some(at) = options.iter().position(|&o| o == "--version") else {
        return Ok((false, options));
    };
    match options.get(at + 1) {
        Some(&"26") => Ok((true, options.iter().enumerate().filter(|&(i, _)| i != at && i != at + 1).map(|(_, &o)| o).collect())),
        Some(other) => Err(format!("mkfs: --version {other}: only 26 is asked for (without it, version 1, raised as needed)")),
        None => Err(String::from("mkfs: --version needs a version: 26")),
    }
}

/// The encrypted volume on `device` formatted: with per-user keys if
/// `--user-keys` was given (the device told first, before any write).
fn format_sealed<D: taajfs::BlockDevice>(device: &mut taajfs::seal::Sealed<D, sealed::HostCrypto>, id: [u8; 16], user_keys: bool) -> Result<u64, String> {
    let total = device.blocks();
    if user_keys {
        device.start_user_keys().map_err(|e| format!("mkfs: {e}"))?;
        taajfs::format_encrypted_with(device, total, id, taajfs::format::FEATURE_USER_KEYS).map_err(|e| format!("mkfs: {e}"))?;
    } else {
        taajfs::format_encrypted(device, total, id).map_err(|e| format!("mkfs: {e}"))?;
    }
    Ok(total)
}

/// mkfs's id option: `--volume-id HEX` that one, `--no-volume-id` none
/// (a volume of version 1, as the C tool makes - crosscheck.sh),
/// `--volume-id-seed TEXT` one made from TEXT (repro-2: a build's disk
/// the same in every build), nothing a random one - or, in the
/// reproducible mode, one made from the image's file name.
///
/// Random stays the default: two disks attached at once are told apart
/// by their ids (volid-1), and two people's run disks or sticks made
/// from one commit should not share one. A build asks for the same
/// bytes on purpose, and then names each disk.
fn volume_id_option(options: &[&str], image: &str) -> Result<Option<[u8; 16]>, String> {
    match options {
        [] if mode().reproducible() => Ok(Some(repro::volume_id_from_seed(repro::seed_of_image(image)))),
        [] => random_volume_id().map(Some),
        ["--no-volume-id"] => Ok(None),
        ["--volume-id", hex] => parse_volume_id(hex).map(Some),
        ["--volume-id-seed", seed] => Ok(Some(repro::volume_id_from_seed(seed))),
        _ => Err(format!("mkfs: not an option: {}", options.join(" "))),
    }
}

/// 16 random bytes from the system (tfstool::random: /dev/urandom on
/// the host, getrandom on TheTaaJ).
fn random_volume_id() -> Result<[u8; 16], String> {
    let mut id = [0u8; 16];
    tfstool::random::fill(&mut id).map_err(|e| format!("no random bytes for a volume id: {e}"))?;
    Ok(id)
}

/// A volume id from 32 hex digits, dashes anywhere among them allowed
/// (as `volume_id_text` writes it).
fn parse_volume_id(text: &str) -> Result<[u8; 16], String> {
    let digits: String = text.chars().filter(|&c| c != '-').collect();
    let bad = || format!("not a volume id (32 hex digits): {text}");
    if digits.len() != 32 {
        return Err(bad());
    }
    let mut id = [0u8; 16];
    for (i, byte) in id.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&digits[2 * i..2 * i + 2], 16).map_err(|_| bad())?;
    }
    if id == [0; 16] {
        return Err(String::from("a volume id of all zeros is none"));
    }
    Ok(id)
}

fn mkfs(image: &str, blocks: u64, id: Option<[u8; 16]>, encrypt: Option<&str>, user_keys: bool, big: bool) -> Result<ExitCode, String> {
    // Past MAX_BLOCKS17 a volume is of version 26 (fs-pool-1), which an
    // encrypted one never is.
    let big = big || blocks > taajfs::format::MAX_BLOCKS17;
    if let Some(slot) = encrypt {
        if big {
            return Err(String::from("mkfs: an encrypted volume is not of version 26: at most about 10.6 TiB, without --version 26"));
        }
        return mkfs_encrypted(image, blocks, id, slot, user_keys);
    }
    if user_keys {
        return Err(String::from("mkfs: --user-keys is for an encrypted volume (--encrypt): its seals carry the keys"));
    }
    // Each format checks the size before anything is made or written:
    // version 26's own limit (`max_blocks`), or version 1's.
    let most = if big { taajfs::format::max_blocks(taajfs::format::VERSION_BIG) } else { taajfs::format::MAX_BLOCKS };
    if !(8..=most).contains(&blocks) {
        return Err(format!("mkfs: {}", volume::Error::BadSize));
    }
    let file = File::create(image).map_err(|e| format!("mkfs: cannot create {image}: {e}"))?;
    let mut device = FileDevice::new(file);

    if big {
        volume::format26(&mut device, blocks).map_err(|e| format!("mkfs: {e}"))?;
    } else {
        volume::format(&mut device, blocks).map_err(|e| format!("mkfs: {e}"))?;
    }

    // Size the image to the full volume. Unlike the C tool, which writes
    // every zero block, `set_len` makes a sparse file: it reads as zeros
    // but takes no disk space until a block is actually written.
    let file = File::options()
        .write(true)
        .open(image)
        .map_err(|e| format!("mkfs: {e}"))?;
    file.set_len(blocks * BLOCK_SIZE as u64)
        .map_err(|e| format!("mkfs: {e}"))?;
    // The volume's id (volid-1): version 20, in both slots - on the image
    // opened again for reading too.
    if let Some(id) = id {
        let mut v = open(image)?;
        v.set_volume_id(id).map_err(|e| format!("mkfs: the volume id: {e}"))?;
    }

    let version = if big { ", version 26" } else { "" };
    match id {
        Some(id) => println!("mkfs: ok, {blocks} blocks of {BLOCK_SIZE} bytes -> {image}{version}, volume id {}", volume_id_text(&id)),
        None => println!("mkfs: ok, {blocks} blocks of {BLOCK_SIZE} bytes -> {image}{version}"),
    }
    Ok(ExitCode::SUCCESS)
}

/// `mkfs --encrypt` (K184): a volume of version 21 on an image of
/// `blocks`, its seal tree after its last block. The master key is new
/// and random, wrapped under the key file's key in the first key slot,
/// named `slot`.
fn mkfs_encrypted(image: &str, blocks: u64, id: Option<[u8; 16]>, slot: &str, user_keys: bool) -> Result<ExitCode, String> {
    if slot == sealed::USERS_SLOT {
        return mkfs_users(image, blocks, id, user_keys);
    }
    let key = key().ok_or("mkfs: --encrypt needs a key: tfstool --key-file FILE mkfs ...")?;
    if slot.is_empty() || slot.len() > taajfs::seal::KEY_NAME_MAX {
        return Err(format!("mkfs: a key slot's name is 1 to {} bytes", taajfs::seal::KEY_NAME_MAX));
    }
    let id = id.ok_or("mkfs: an encrypted volume has a volume id (not --no-volume-id)")?;
    let mut master = [0u8; 32];
    taajfs::seal::Crypto::random(&mut sealed::HostCrypto, &mut master);
    let wrapped = sealed::wrap(&key, &id, &master);
    let file = File::create(image).map_err(|e| format!("mkfs: cannot create {image}: {e}"))?;
    file.set_len(blocks * BLOCK_SIZE as u64).map_err(|e| format!("mkfs: {e}"))?;
    let mut device = taajfs::seal::Sealed::create(FileDevice::new(file), sealed::HostCrypto, blocks, &master, id, slot, &wrapped)
        .map_err(|e| format!("mkfs: {e:?}"))?;
    let total = format_sealed(&mut device, id, user_keys)?;
    println!(
        "mkfs: ok, {blocks} blocks of {BLOCK_SIZE} bytes -> {image}, encrypted: {total} for the volume, {} for its seals; volume id {}",
        blocks - total,
        volume_id_text(&id)
    );
    Ok(ExitCode::SUCCESS)
}

/// `mkfs --encrypt=users` (K109): a system disk whose master key each
/// user's password opens. The first user's slot is --user's, under
/// --password-file's password, with a new slot's costs.
fn mkfs_users(image: &str, blocks: u64, id: Option<[u8; 16]>, user_keys: bool) -> Result<ExitCode, String> {
    let (name, password) = sealed::user().ok_or("mkfs: --encrypt=users needs its first user: tfstool --user NAME --password-file FILE mkfs ...")?;
    let id = id.ok_or("mkfs: an encrypted volume has a volume id (not --no-volume-id)")?;
    let mut master = [0u8; 32];
    let mut salt = [0u8; 16];
    taajfs::seal::Crypto::random(&mut sealed::HostCrypto, &mut master);
    taajfs::seal::Crypto::random(&mut sealed::HostCrypto, &mut salt);
    let key = sealed::derive(&password, &sealed::NEW_COSTS, &salt);
    let file = File::create(image).map_err(|e| format!("mkfs: cannot create {image}: {e}"))?;
    file.set_len(blocks * BLOCK_SIZE as u64).map_err(|e| format!("mkfs: {e}"))?;
    let mut device = taajfs::seal::Sealed::create_with_users(FileDevice::new(file), sealed::HostCrypto, blocks, &master, id, &name, &key, sealed::NEW_COSTS, salt)
        .map_err(|e| format!("mkfs: {e:?}"))?;
    master.fill(0);
    let total = format_sealed(&mut device, id, user_keys)?;
    println!(
        "mkfs: ok, {blocks} blocks of {BLOCK_SIZE} bytes -> {image}, encrypted for users ({name} first): {total} for the volume, {} for its seals and slots; volume id {}",
        blocks - total,
        volume_id_text(&id)
    );
    Ok(ExitCode::SUCCESS)
}

/// `grow` and `shrink` (J118): the volume in a whole image (not one in
/// a partition, whose table would need changing too) made `blocks`
/// long, after a check: a volume with copies has them dropped and made
/// again, and a block whose copy alone was good then would be lost.
fn resize(image: &str, blocks: u64, grow: bool) -> Result<ExitCode, String> {
    let command = if grow { "grow" } else { "shrink" };
    let file = OpenOptions::new().read(true).write(true).open(image).map_err(|e| format!("cannot open {image}: {e}"))?;
    let (device, partition) = FileDevice::find(file).map_err(|e| format!("cannot read {image}: {e}"))?;
    if partition.is_some() {
        return Err(format!("{command}: {image} holds the volume in a partition; only a whole image is resized"));
    }
    // An encrypted volume, with its key: its seal tree moves to just
    // after the new end - inside the old end (shrink-2), or past the old
    // tree (grow-crypt-1).
    if encrypted(image) {
        if key().is_none() && sealed::user().is_none() {
            return Err(format!("{command}: {image} is encrypted: give its key (tfstool --key-file FILE ..., or --user NAME --password-file FILE ...)"));
        }
    }
    let mut device = Disk::open(device, key().as_ref())?;
    let report = taajfs::check::check(&mut device).map_err(|e| format!("{command}: {e}"))?;
    if !report.is_clean() {
        return Err(format!("{command}: the volume has problems: `tfstool fsck {image} --repair` first"));
    }
    let mut v = Volume::mount(device).map_err(|e| format!("mount: {e}"))?;
    let old = v.superblock().total_blocks;
    if grow != (blocks > old) {
        return Err(format!("{command}: the volume is {old} blocks; {blocks} is not {}", if grow { "more" } else { "fewer" }));
    }
    // (Past what any volume may be, refused before the image is made
    // that long: as `resize` would refuse it after.)
    if blocks > taajfs::format::max_blocks(taajfs::format::VERSION_NEWEST) {
        return Err(format!("{command}: {}", volume::Error::BadSize));
    }
    let set_length = |bytes: u64| File::options().write(true).open(image).and_then(|f| f.set_len(bytes)).map_err(|e| format!("{command}: {e}"));
    // The image first, when growing (sparse: no disk space until used),
    // to the new volume's end - an encrypted one's seal tree after it,
    // and never shorter than it was; after, when shrinking. Back to its
    // old length if the volume could not change.
    let was = fs::metadata(image).map_err(|e| format!("{command}: {e}"))?.len();
    if grow {
        let end = v.device_mut().sealed().map_or(blocks, |s| s.device_end_at(blocks));
        set_length(was.max(end * BLOCK_SIZE as u64))?;
    }
    if let Err(error) = v.resize(blocks) {
        if grow && v.superblock().total_blocks == old {
            set_length(was)?;
        }
        return Err(format!("{command}: {error}"));
    }
    if !grow {
        // An encrypted volume's image keeps its seal tree, after the end.
        let end = v.device_mut().sealed().map_or(blocks, |s| s.device_end());
        File::options().write(true).open(image).and_then(|f| f.set_len(end * BLOCK_SIZE as u64)).map_err(|e| format!("{command}: {e}"))?;
    }
    println!("{command}: {old} -> {blocks} blocks; version {}; {} free", v.superblock().version, v.free_blocks());
    Ok(ExitCode::SUCCESS)
}

/// A pool assembled to be read (`fsck`, `dump`): judged as a mount would
/// judge it - a split brain, a degraded pool without `--degraded`, refused
/// as the mount refuses them - and nothing written.
fn inspected(names: &[String]) -> Result<taajfs::Pool<FileDevice>, String> {
    let mut pool = tfstool::pool::assemble(names, true, degraded())?;
    pool.inspect().map_err(|why| format!("pool: {why}"))?;
    Ok(pool)
}

/// A pool's volume mounted to be changed, its id and its images.
type OpenPool = (Volume<Disk>, [u8; 16], Vec<String>);

/// The pool's volume, mounted to be changed, its id and its images.
fn open_pool(image: &str) -> Result<OpenPool, String> {
    let names = tfstool::pool::members(image).ok_or_else(|| format!("pool: {image} is not a pool (pool:a.img,b.img, or a pool file)"))?;
    let mut v = open(image)?;
    let id = v.device_mut().pool().map(|p| p.id()).ok_or("pool: not a pool")?;
    Ok((v, id, names))
}

/// The members being rebuilt rebuilt: walks run until none is (each walk
/// after a change of them starts from nothing), at most four. What to
/// tell.
fn resilver_all(v: &mut Volume<Disk>) -> Result<String, String> {
    let mut said = String::new();
    for _ in 0..4 {
        let scrub = v.scrub_whole().map_err(|e| format!("pool: scrub: {e}"))?;
        let c = scrub.counts();
        said = format!("scrub: {} blocks read on every side, {} mended, {} lost, {} unknown, {} not read", c.pairs, c.mended, c.lost, c.unknown, c.errors);
        if scrub.resilvered() {
            said.push_str("; the members being rebuilt are ONLINE");
        }
        if taajfs::BlockDevice::resilver_stamp(v.device()).is_none() {
            return Ok(said);
        }
        if scrub.waits() && c.errors > 0 {
            return Err(format!("{said}; members are still being rebuilt (blocks not read): run `tfstool pool scrub` again"));
        }
    }
    Err(format!("{said}; members are still being rebuilt: run `tfstool pool scrub` again"))
}

/// `tfstool pool replace|attach|detach|offline|online|add|scrub POOL ...`
/// (fs-pool-1, taajfs-pools.md parts 2 and 4): each change one commit of
/// the tree unchanged (two for `add`); then a member made RESILVERING is
/// rebuilt before the command ends. A new image is put in the pool file
/// before the change's commit (so a cut leaves it named), and an image
/// the pool let go is taken out after.
fn pool_command(command: &str, image: &str, rest: &[&str]) -> Result<ExitCode, String> {
    let (mut v, pool_id, names) = open_pool(image)?;
    let named = |text: &str| tfstool::pool::member_named(text, &pool_id);
    let reproducible = mode().reproducible();
    let mut added: Vec<String> = Vec::new();
    let told = (|| -> Result<String, String> {
    Ok(match (command, rest) {
        ("replace", [old, new]) => {
            let old = named(old)?;
            let id = tfstool::pool::new_member_id(new, reproducible)?;
            let device = tfstool::pool::open_new(new, &names)?;
            added.push(new.to_string());
            name_with(image, &names, &added)?;
            v.pool_change(|d| d.pool().ok_or("not a pool")?.replace(&old, device, id)).map_err(|e| format!("pool replace: {e}"))?;
            format!("pool replace: {new} is member {} in its place, being rebuilt", volume_id_text(&id))
        }
        ("attach", [existing, new]) => {
            let existing = named(existing)?;
            let id = tfstool::pool::new_member_id(new, reproducible)?;
            let device = tfstool::pool::open_new(new, &names)?;
            added.push(new.to_string());
            name_with(image, &names, &added)?;
            v.pool_change(|d| d.pool().ok_or("not a pool")?.attach(&existing, device, id)).map_err(|e| format!("pool attach: {e}"))?;
            format!("pool attach: {new} is member {}, being rebuilt", volume_id_text(&id))
        }
        ("detach", [member]) => {
            let member = named(member)?;
            v.pool_change(|d| d.pool().ok_or("not a pool")?.detach(&member)).map_err(|e| format!("pool detach: {e}"))?;
            format!("pool detach: member {} removed", volume_id_text(&member))
        }
        ("offline", [member]) => {
            let member = named(member)?;
            v.pool_change(|d| d.pool().ok_or("not a pool")?.offline(&member)).map_err(|e| format!("pool offline: {e}"))?;
            format!("pool offline: member {} taken out", volume_id_text(&member))
        }
        ("online", [member, flags @ ..]) if flags.iter().all(|f| *f == "--discard") => {
            let member = named(member)?;
            let discard = !flags.is_empty();
            v.pool_change(|d| d.pool().ok_or("not a pool")?.online(&member, discard)).map_err(|e| format!("pool online: {e}"))?;
            format!("pool online: member {} back, being rebuilt", volume_id_text(&member))
        }
        ("add", options) if !options.is_empty() => {
            let (columns, unit) = if options[0].starts_with("--") {
                let shape = tfstool::pool::parse_shape(options).map_err(|e| e.replacen("mkpool", "pool add", 1))?;
                if shape.most.is_some() {
                    return Err(String::from("pool add: --blocks is not taken (a group is as big as its devices)"));
                }
                (shape.columns, shape.unit)
            } else {
                match options {
                    [one] => (vec![vec![one.to_string()]], taajfs::pool::UNIT),
                    [one, "--unit", unit] => (vec![vec![one.to_string()]], unit.parse::<u32>().map_err(|_| format!("pool add: --unit '{unit}' is not a number"))?),
                    _ => return Err(USAGE.to_string()),
                }
            };
            let images: Vec<String> = columns.iter().flatten().cloned().collect();
            // One file named twice, or the pool file itself: refused
            // before anything is written (two members on one file).
            let mut seen = Vec::with_capacity(images.len());
            for new in &images {
                let full = fs::canonicalize(new).map_err(|e| format!("pool add: cannot open {new} (make it first, sparse: truncate -s SIZE {new}): {e}"))?;
                if seen.contains(&full) || fs::canonicalize(image).is_ok_and(|own| own == full) {
                    return Err(format!("pool add: {new} named twice, or the pool file"));
                }
                seen.push(full);
            }
            let (k, n) = (u16::try_from(columns.len()).map_err(|_| "pool add: too many columns")?, u16::try_from(columns[0].len()).map_err(|_| "pool add: too many sides")?);
            let waiting = v.device_mut().pool().is_some_and(|p| p.config().groups.iter().any(|g| g.state == taajfs::pool::GroupState::Empty));
            // Assembled as a member already: not given twice.
            let listed = |name: &str, v: &mut Volume<Disk>| {
                tfstool::pool::label_of(name).is_some_and(|(pool, member)| pool == pool_id && v.device_mut().pool().is_some_and(|p| p.is_here(&member)))
            };
            let mut devices = Vec::with_capacity(images.len());
            let mut ids = Vec::with_capacity(images.len());
            for new in &images {
                if waiting {
                    // The EMPTY group's images given again: one assembled
                    // as its member already is not given twice; the others
                    // (named in the pool file by the first try, perhaps)
                    // are opened.
                    if listed(new, &mut v) {
                        continue;
                    }
                    let file = OpenOptions::new().read(true).write(true).open(new).map_err(|e| format!("pool add: cannot open {new}: {e}"))?;
                    devices.push(FileDevice::member(file).map_err(|e| format!("pool add: cannot read {new}: {e}"))?);
                } else {
                    devices.push(tfstool::pool::open_new(new, &names)?);
                    ids.push(tfstool::pool::new_member_id(new, reproducible)?);
                }
                if !names.iter().any(|m| fs::canonicalize(m).is_ok_and(|full| fs::canonicalize(new).is_ok_and(|other| other == full))) {
                    added.push(new.to_string());
                }
            }
            name_with(image, &names, &added)?;
            let total = v
                .pool_add(|d| {
                    let pool = d.pool().ok_or("not a pool")?;
                    if waiting {
                        // The EMPTY group finished: its devices given again.
                        pool.finish_add(devices)
                    } else {
                        Ok((pool.add(devices, &ids, k, n, unit)?, true))
                    }
                })
                .map_err(|e| format!("pool add: {e}"))?;
            format!("pool add: the volume is {total} blocks")
        }
        ("scrub", []) => String::from("pool scrub:"),
        _ => return Err(USAGE.to_string()),
    })
    })();
    let told = match told {
        Ok(told) => told,
        Err(why) => {
            // Refused, or its commit failed: the pool file names what
            // may hold the pool's slots - not a new image that got none.
            if !added.is_empty() {
                drop(v);
                let mut all = names.clone();
                all.extend(added.iter().cloned());
                if let Ok(said) = tfstool::pool::rename(image, &tfstool::pool::still_members(&all, &pool_id)) {
                    return Err(format!("{why}\n{said}"));
                }
            }
            return Err(why);
        }
    };
    println!("{told}");
    let mut resilvered = resilver_all(&mut v);
    // Devices that left wait for one more commit to have their slots
    // cleared (the slot of the commit before keeps a copy for the mount
    // until then): made now, the tree unchanged.
    if resilvered.is_ok() && v.device_mut().pool().is_some_and(|p| p.clears_waiting()) {
        if let Err(why) = v.pool_change(|_| Ok(())) {
            resilvered = Err(format!("pool: the commit that clears what left failed: {why}"));
        }
    }
    let mut all = names.clone();
    all.extend(added);
    drop(v);
    // The images the pool still holds named (a replaced or detached one's
    // slots were cleared), whatever the walk said.
    let kept = tfstool::pool::still_members(&all, &pool_id);
    if kept.len() != names.len() || !added_named(&names, &kept) {
        println!("{}", tfstool::pool::rename(image, &kept)?);
    }
    println!("{}", resilvered?);
    Ok(ExitCode::SUCCESS)
}

/// Whether `kept` names exactly the images `names` does.
fn added_named(names: &[String], kept: &[String]) -> bool {
    let full = |n: &String| fs::canonicalize(n).map_or_else(|_| n.clone(), |p| p.to_string_lossy().into_owned());
    names.iter().map(full).all(|n| kept.contains(&n))
}

/// The pool file naming the new images too, before the commit that takes
/// them: a cut then leaves every image that may hold a slot named.
fn name_with(image: &str, names: &[String], added: &[String]) -> Result<(), String> {
    if image.starts_with(tfstool::pool::PREFIX) {
        return Ok(());
    }
    let mut all = names.to_vec();
    all.extend(added.iter().cloned());
    tfstool::pool::rename(image, &all).map(|_| ())
}

/// `tfstool pool attach IMAGE NEW` on a volume on one image (part 2, "One
/// device made a pool"): offline, the image unmounted. Refused for copies
/// (`copies --off` first), an unchecked pointer (`fsck --upgrade` first),
/// a volume that is not clean, encrypted, or in a partition. A volume id
/// given first if it has none; then the volume made a one-device pool
/// (two commits, version 26 with FEATURE_POOL), NEW attached, rebuilt.
fn pool_convert(image: &str, new: &str) -> Result<ExitCode, String> {
    if pool_member(image) {
        return Err(format!("pool attach: {image} is a member of a pool: give the pool and a member"));
    }
    if encrypted(image) {
        return Err(format!("pool attach: {image} is encrypted: a pool is not, in this lane"));
    }
    {
        let file = File::open(image).map_err(|e| format!("cannot open {image}: {e}"))?;
        if FileDevice::find(file).map_err(|e| format!("cannot read {image}: {e}"))?.1.is_some() {
            return Err(format!("pool attach: {image} holds its volume in a partition: not made a pool here"));
        }
    }
    // NEW checked before anything is written, the volume id included: one
    // that holds something else is written over only with --force.
    if !tfstool::pool::force() {
        let mut device = tfstool::pool::open_new(new, &[image.to_string()])?;
        if let Some(what) = taajfs::pool::foreign_contents(&mut device, &[0; 16]).map_err(|e| format!("pool attach: {new}: {e}"))? {
            return Err(format!("pool attach: {new} holds {what}: not written over without --force"));
        }
    }
    let reproducible = mode().reproducible();
    let mut v = open(image)?;
    if v.superblock().copies() {
        return Err(format!("pool attach: {image} keeps copies of its metadata; a pool does not: `tfstool copies {image} --off` first"));
    }
    let report = taajfs::check::check(v.device_mut()).map_err(|e| format!("pool attach: not checkable: {e}"))?;
    if !report.is_clean() {
        return Err(format!("pool attach: {image} is not clean: `tfstool fsck {image}` first"));
    }
    if report.unchecked > 0 {
        return Err(format!("pool attach: {} pointers in {image} carry no check: `tfstool fsck {image} --upgrade` first", report.unchecked));
    }
    if v.volume_id().is_none() {
        let id = if reproducible { repro::volume_id_from_seed(repro::seed_of_image(image)) } else { random_volume_id()? };
        v.set_volume_id(id).map_err(|e| format!("pool attach: a volume id: {e}"))?;
        println!("pool attach: {image} given volume id {}", volume_id_text(&id));
    }
    drop(v);
    let member = tfstool::pool::new_member_id(image, reproducible)?;
    let id = tfstool::pool::new_member_id(new, reproducible)?;
    let device = tfstool::pool::open_new(new, &[image.to_string()])?;
    let file = OpenOptions::new().read(true).write(true).open(image).map_err(|e| format!("cannot open {image}: {e}"))?;
    let old = FileDevice::member(file).map_err(|e| format!("cannot read {image}: {e}"))?;
    let pool = taajfs::Pool::convert(old, member, tfstool::pool::options(false)).map_err(|e| format!("pool attach: {e}"))?;
    let mut v = Volume::mount(Disk::Pool(Box::new(pool))).map_err(|e| format!("mount: {e}"))?;
    v.make_pool().map_err(|e| format!("pool attach: {e}"))?;
    println!("pool attach: {image} is a pool of one, member {}", volume_id_text(&member));
    // Named before the commit that takes NEW.
    println!("{}", tfstool::pool::rename("pool:", &[image.to_string(), new.to_string()])?);
    v.pool_change(|d| d.pool().ok_or("not a pool")?.attach(&member, device, id)).map_err(|e| format!("pool attach: {e}"))?;
    println!("pool attach: {new} is member {}, being rebuilt", volume_id_text(&id));
    let said = resilver_all(&mut v)?;
    println!("{said}");
    Ok(ExitCode::SUCCESS)
}

/// `tfstool pool import --only MEMBER... POOL` (part 2, step 5): a split
/// brain settled - the members named assemble as the pool; every other
/// image's slots are compared with nothing, and those the pool lists are
/// taken back as new disks and rebuilt (what they held apart is lost).
fn pool_import(image: &str, only: &[&str]) -> Result<ExitCode, String> {
    let names = tfstool::pool::members(image).ok_or_else(|| format!("pool: {image} is not a pool (pool:a.img,b.img, or a pool file)"))?;
    let pool_id = names.iter().find_map(|n| tfstool::pool::label_of(n)).map(|(pool, _)| pool).ok_or("pool import: no image holds a slot of a pool")?;
    let chosen: Vec<[u8; 16]> = only.iter().map(|m| tfstool::pool::member_named(m, &pool_id)).collect::<Result<_, _>>()?;
    let mut devices = Vec::with_capacity(names.len());
    for name in &names {
        let file = OpenOptions::new().read(true).write(true).open(name).map_err(|e| format!("cannot open {name}: {e}"))?;
        devices.push(FileDevice::member(file).map_err(|e| format!("cannot read {name}: {e}"))?);
    }
    let pool = taajfs::Pool::import_only(devices, tfstool::pool::options(degraded()), &chosen).map_err(|e| format!("pool import: {e}"))?;
    let mut v = Volume::mount(Disk::Pool(Box::new(pool))).map_err(|e| format!("mount: {e}"))?;
    // The choice committed: the others' slots written over by the pool's.
    v.pool_change(|_| Ok(())).map_err(|e| format!("pool import: {e}"))?;
    println!("pool import: the pool is the side of {}", only.join(", "));
    let resilvered = resilver_all(&mut v);
    // The images the chosen side does not list hold another world's
    // slots: no longer named (every later assembly would refuse them).
    let listed: Vec<[u8; 16]> = v.device_mut().pool().map(|p| p.config().members.iter().map(|m| m.id).collect()).unwrap_or_default();
    let here_ids: Vec<[u8; 16]> = v.device_mut().pool().map(|p| listed.iter().copied().filter(|id| p.is_here(id)).collect()).unwrap_or_default();
    drop(v);
    // (One the chosen side lists as JOINING but that was set aside holds
    // the other world's slots too: dropped, and given again to `pool add`,
    // which wipes it.)
    let here: Vec<[u8; 16]> = listed.iter().copied().filter(|id| here_ids.contains(id)).collect();
    let kept: Vec<String> = names.iter().filter(|n| File::open(n).is_err() || tfstool::pool::label_of(n).is_some_and(|(pool, member)| pool == pool_id && here.contains(&member))).cloned().collect();
    if kept.len() != names.len() {
        println!("{}", tfstool::pool::rename(image, &kept)?);
    }
    println!("{}", resilvered?);
    Ok(ExitCode::SUCCESS)
}

/// `tfstool damage POOL --member M NAME` (part 4): one byte of the file's
/// inode block flipped on member M's copy alone, on its image - for a
/// test by hand of a scrub or a read that mends it from another side.
fn damage_member(image: &str, member: &str, name: &str) -> Result<ExitCode, String> {
    let names = tfstool::pool::members(image).ok_or_else(|| format!("damage: {image} is not a pool"))?;
    let (block, place, target) = {
        let mut v = open(image)?;
        let pool_id = v.device_mut().pool().map(|p| p.id()).ok_or("damage: not a pool")?;
        let member = tfstool::pool::member_named(member, &pool_id)?;
        let block = v.lookup(name).map_err(|e| format!("damage: {name}: {e}"))?.inode;
        let place = v.device_mut().pool().and_then(|p| p.place_of(block, &member)).ok_or_else(|| format!("damage: member {} holds no copy of block {block}", volume_id_text(&member)))?;
        let target = names.iter().find(|n| tfstool::pool::label_of(n).is_some_and(|(p, m)| p == pool_id && m == member)).cloned().ok_or("damage: no image given is that member")?;
        (block, place, target)
    };
    let mut file = OpenOptions::new().read(true).write(true).open(&target).map_err(|e| format!("cannot open {target}: {e}"))?;
    let at = place * BLOCK_SIZE as u64 + 100;
    let mut byte = [0u8; 1];
    file.seek(SeekFrom::Start(at)).and_then(|_| file.read_exact(&mut byte)).map_err(|e| format!("cannot read {target}: {e}"))?;
    byte[0] ^= 0x40;
    file.seek(SeekFrom::Start(at)).and_then(|_| file.write_all(&byte)).and_then(|_| file.sync_all()).map_err(|e| format!("cannot write {target}: {e}"))?;
    println!("damage: {name}'s block {block} damaged on {target} (its block {place}); the other sides kept - read the file, or `pool scrub`, to mend it");
    Ok(ExitCode::SUCCESS)
}

fn open(image: &str) -> Result<Volume<Disk>, String> {
    if let Some(names) = tfstool::pool::members(image) {
        let device = Disk::Pool(Box::new(tfstool::pool::assemble(&names, false, degraded())?));
        let mut volume = Volume::mount(device).map_err(|e| format!("mount: {e}"))?;
        volume.set_clock(tool_time);
        return Ok(volume);
    }
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(image)
        .map_err(|e| format!("cannot open {image}: {e}"))?;
    // A USB stick's image holds the volume in a partition.
    let (device, _) = FileDevice::find(file).map_err(|e| format!("cannot read {image}: {e}"))?;
    if key().is_none() && sealed::user().is_none() && encrypted(image) {
        return Err(format!("mount: {image} is encrypted: give its key (tfstool --key-file FILE ..., or --user NAME --password-file FILE ...)"));
    }
    let device = Disk::open(device, key().as_ref())?;
    let mut volume = Volume::mount(device).map_err(|e| format!("mount: {e}"))?;
    // The host's clock for the times of files written here - or, in the
    // reproducible mode, SOURCE_DATE_EPOCH (tool_time). Only a
    // volume that already keeps times (version 6: TheTaaJ raised it)
    // gets them; the tool never raises the version itself, so what it
    // writes on a fresh volume stays what the C tool writes.
    volume.set_clock(tool_time);
    Ok(volume)
}

/// When a snapshot was taken or a clone made (j114-rest-1): "taken
/// 2026-12-19 10:00:00 UTC", or that it is not known - one from before
/// times were kept, or taken with no clock.
fn when(nanoseconds: u64, what: &str) -> String {
    match nanoseconds / 1_000_000_000 {
        0 => format!("{what} at a time not kept"),
        seconds => format!("{what} {} UTC", date(seconds)),
    }
}

/// `seconds` since 1970 as a UTC date and time, by Howard Hinnant's
/// days-to-civil reckoning (as TheTaaJ's ls).
fn date(seconds: u64) -> String {
    let days = seconds / 86_400;
    let second = seconds % 86_400;
    let z = days + 719_468; // days since 0000-03-01
    let era = z / 146_097;
    let of_era = z - era * 146_097;
    let year_of_era = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let day_of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let m = (5 * day_of_year + 2) / 153; // 0 = March
    let day = day_of_year - (153 * m + 2) / 5 + 1;
    let month = if m < 10 { m + 3 } else { m - 9 };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}", second / 3600, second / 60 % 60, second % 60)
}

/// The time of what is written now, in nanoseconds since 1970: the
/// host's clock, or SOURCE_DATE_EPOCH's in the reproducible mode
/// (repro-2). A function, not a closure: the volume keeps a `fn()`.
fn tool_time() -> u64 {
    mode().fixed_time().unwrap_or_else(host_time)
}

/// Nanoseconds since 1970, from the host's clock (0 if it says the
/// time is before then).
fn host_time() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| u64::try_from(since.as_nanos()).unwrap_or(u64::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An image in the host's temporary directory, removed when dropped.
    struct Image(String);

    impl Drop for Image {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }

    #[test]
    fn a_time_is_said_as_a_utc_date() {
        assert_eq!(when(0, "taken"), "taken at a time not kept");
        assert_eq!(when(999_999_999, "made"), "made at a time not kept");
        assert_eq!(when(1_765_000_000_000_000_000, "taken"), "taken 2025-12-06 05:46:40 UTC");
        assert_eq!(date(951_782_400), "2000-02-29 00:00:00", "a leap day of a year divisible by 400");
        assert_eq!(date(4_107_542_399), "2100-02-28 23:59:59", "no leap day in 2100");
        assert_eq!(date(1), "1970-01-01 00:00:01");
    }

    fn image(name: &str) -> Image {
        Image(std::env::temp_dir().join(format!("tfstool-volid-{}-{name}.img", std::process::id())).to_string_lossy().into_owned())
    }

    fn id_of(image: &Image) -> Option<[u8; 16]> {
        open(&image.0).unwrap().volume_id()
    }

    #[test]
    fn damage_flips_a_byte_of_a_files_inode_and_its_copy_mends_the_read() {
        let (image, file) = (super::tests::image("damage"), super::tests::image("damage-file"));
        KEY.with(|k| k.set(None));
        run(&["mkfs", &image.0, "512"]).unwrap();
        fs::write(&file.0, b"kept through a damaged block").unwrap();
        run(&["mkdir", &image.0, "d"]).unwrap();
        run(&["put", &image.0, "d/kept.txt", &file.0]).unwrap();
        // No copies yet: refused, nothing written.
        let before = fs::read(&image.0).unwrap();
        assert!(run(&["damage", &image.0, "d/kept.txt"]).is_err());
        assert_eq!(fs::read(&image.0).unwrap(), before, "a refused damage changed the image");
        run(&["copies", &image.0]).unwrap();
        assert!(run(&["damage", &image.0, "d/none"]).is_err());
        let mut v = open(&image.0).unwrap();
        let block = v.lookup("d/kept.txt").unwrap().inode;
        let copy = tfstool::format::copy_of(v.superblock().total_blocks, block);
        drop(v);
        let bytes = |n: u64| fs::read(&image.0).unwrap()[n as usize * 4096..(n as usize + 1) * 4096].to_vec();
        assert_eq!(bytes(block), bytes(copy), "the copy is not the block before damage");
        run(&["damage", &image.0, "d/kept.txt"]).unwrap();
        let damaged = bytes(block);
        assert_ne!(damaged, bytes(copy), "the block was not damaged");
        assert_eq!(damaged.iter().zip(bytes(copy)).filter(|(a, b)| **a != *b).count(), 1, "more than one byte changed");
        // Read through the damage: the copy answers.
        let mut v = open(&image.0).unwrap();
        let kept = v.lookup("d/kept.txt").unwrap();
        assert_eq!(v.read_all(&kept).unwrap(), b"kept through a damaged block");
        drop(v);
        // A directory's block too.
        run(&["damage", &image.0, "d"]).unwrap();
        let mut v = open(&image.0).unwrap();
        assert_eq!(v.list_in("d").unwrap().len(), 1);
    }

    /// A directory's attributes (TaajFS version 23, taajfs-attrs-2): given
    /// by `setattr`, read by `attrs` and the volume, checked by `fsck`.
    #[test]
    fn setattr_gives_a_directory_the_root_and_a_long_value_attributes_and_fsck_passes() {
        let (image, file) = (super::tests::image("dir-attrs"), super::tests::image("dir-attrs-file"));
        KEY.with(|k| k.set(None));
        run(&["mkfs", &image.0, "512"]).unwrap();
        run(&["mkdir", &image.0, "docs"]).unwrap();
        fs::write(&file.0, b"x").unwrap();
        run(&["put", &image.0, "docs/f", &file.0]).unwrap();
        run(&["setattr", &image.0, "docs", "window", "10,10"]).unwrap();
        run(&["setattr", &image.0, "", "volume", "home"]).unwrap();
        run(&["attrs", &image.0, "docs"]).unwrap();
        run(&["fsck", &image.0]).unwrap();
        let mut v = open(&image.0).unwrap();
        assert_eq!(v.superblock().version, tfstool::format::VERSION_DIR_ATTRIBUTES);
        let window = tfstool::format::Attribute::new("window", tfstool::format::attribute_type::STRING, b"10,10");
        assert_eq!(v.attributes("docs").unwrap(), [window]);
        assert_eq!(v.attributes("").unwrap().len(), 1);
        let f = v.lookup("docs/f").unwrap();
        assert_eq!(v.read_all(&f).unwrap(), b"x");
        drop(v);
        // A value past one block (version 24): tfstool writes and reads
        // it whole, as the file protocol does not yet.
        let long = "0123456789abcdef".repeat(1250);
        run(&["setattr", &image.0, "docs/f", "long", &long]).unwrap();
        run(&["fsck", &image.0]).unwrap();
        let mut v = open(&image.0).unwrap();
        assert_eq!(v.superblock().version, tfstool::format::VERSION_BIG_ATTRIBUTES);
        assert_eq!(v.attribute("docs/f", "long").unwrap().unwrap().value, long.as_bytes());
    }

    #[test]
    fn a_clone_is_written_in_and_a_roll_back_keeps_the_live_tree() {
        let (image, file) = (super::tests::image("clones"), super::tests::image("clone-file"));
        KEY.with(|k| k.set(None));
        run(&["mkfs", &image.0, "512"]).unwrap();
        fs::write(&file.0, b"one").unwrap();
        run(&["put", &image.0, "a", &file.0]).unwrap();
        run(&["snapshot", &image.0, "take", "s"]).unwrap();
        fs::write(&file.0, b"two").unwrap();
        run(&["put", &image.0, "a", &file.0]).unwrap();
        run(&["snapshot", &image.0, "clone", "s", "c"]).unwrap();
        run(&["snapshot", &image.0, "in", "c", "put", "new", &file.0]).unwrap();
        run(&["snapshot", &image.0, "in", "c", "mkdir", "d"]).unwrap();
        run(&["snapshot", &image.0, "in", "c", "rm", "a"]).unwrap();
        assert!(run(&["snapshot", &image.0, "in", "c", "frob"]).is_err());
        assert!(run(&["snapshot", &image.0, "in", "none", "get", "a"]).is_err());
        run(&["snapshot", &image.0, "rollback", "s", "--keep", "updated"]).unwrap();
        run(&["snapshot", &image.0, "rollback", "updated", "--no-keep"]).unwrap();
        run(&["snapshot", &image.0, "rollback", "s"]).unwrap();
        let mut v = open(&image.0).unwrap();
        let file_a = v.lookup("a").unwrap();
        assert_eq!(v.read_all(&file_a).unwrap(), b"one");
        let mut names = v.snapshots().unwrap();
        names.sort();
        assert_eq!(names.len(), 3, "{names:?}");
        assert!(names[0].starts_with("rolled-back-"), "{names:?}");
        assert_eq!(&names[1..], ["s", "updated"]);
        let clone: Vec<String> = v.in_clone("c", |v| Ok(v.list_in("")?.into_iter().map(|f| f.name).collect())).unwrap();
        assert_eq!(clone.len(), 2, "{clone:?}");
        drop(v);
        run(&["snapshot", &image.0, "clones"]).unwrap();
        // When each was taken or made (j114-rest-1): by the host's clock.
        let mut v = open(&image.0).unwrap();
        let now = host_time();
        for (name, time) in v.snapshot_times().unwrap().into_iter().chain(v.clone_times().unwrap()) {
            assert!(time > 0 && time <= now && now - time < 600_000_000_000, "{name}: {time} (now {now})");
        }
        drop(v);
        run(&["snapshot", &image.0, "delete-clone", "c"]).unwrap();
        run(&["fsck", &image.0]).unwrap();
    }

    #[test]
    fn a_shrink_moves_what_is_past_the_new_end_and_the_image_follows() {
        let (image, file) = (super::tests::image("shrink"), super::tests::image("shrink-file"));
        KEY.with(|k| k.set(None));
        run(&["mkfs", &image.0, "2048"]).unwrap();
        // A file low, one after it, the low one deleted: the second is
        // past where the volume will end.
        fs::write(&file.0, vec![1u8; 1200 * BLOCK_SIZE]).unwrap();
        run(&["put", &image.0, "low", &file.0]).unwrap();
        let high: Vec<u8> = (0..200 * BLOCK_SIZE).map(|i| (i % 251) as u8).collect();
        fs::write(&file.0, &high).unwrap();
        run(&["put", &image.0, "high", &file.0]).unwrap();
        run(&["snapshot", &image.0, "take", "s"]).unwrap();
        run(&["rm", &image.0, "low"]).unwrap();
        // Not past what it holds: refused, the image as it was.
        assert!(run(&["shrink", &image.0, "100"]).is_err());
        assert_eq!(fs::metadata(&image.0).unwrap().len(), 2048 * BLOCK_SIZE as u64);
        // The snapshot keeps "low": too big for 1000 blocks.
        assert!(run(&["shrink", &image.0, "1000"]).is_err());
        run(&["snapshot", &image.0, "delete", "s"]).unwrap();
        run(&["shrink", &image.0, "1000"]).unwrap();
        assert_eq!(fs::metadata(&image.0).unwrap().len(), 1000 * BLOCK_SIZE as u64);
        let mut v = open(&image.0).unwrap();
        let high_file = v.lookup("high").unwrap();
        assert_eq!(v.read_all(&high_file).unwrap(), high);
        drop(v);
        run(&["fsck", &image.0]).unwrap();
    }

    #[test]
    fn mkfs_user_keys_makes_an_encrypted_volume_with_them_and_refuses_a_plain_one() {
        let (image, key) = (super::tests::image("user-keys"), super::tests::image("user-keys-key"));
        fs::write(&key.0, [0x5b; 32]).unwrap();
        KEY.with(|k| k.set(None));
        assert!(run(&["mkfs", &image.0, "1024", "--user-keys"]).unwrap_err().contains("--encrypt"));
        run(&["--key-file", key.0.as_str(), "mkfs", &image.0, "2048", "--encrypt", "--user-keys"]).unwrap();
        KEY.with(|k| k.set(Some([0x5b; 32])));
        let v = open(&image.0).unwrap();
        assert!(v.has_user_keys(), "the feature on the volume");
        drop(v);
        // And without --user-keys: none.
        KEY.with(|k| k.set(None));
        run(&["--key-file", key.0.as_str(), "mkfs", &image.0, "2048", "--encrypt"]).unwrap();
        KEY.with(|k| k.set(Some([0x5b; 32])));
        assert!(!open(&image.0).unwrap().has_user_keys());
        KEY.with(|k| k.set(None));
    }

    #[test]
    fn an_encrypted_volume_shrinks_with_its_key_and_its_image_keeps_the_seal_tree() {
        let (image, file, key) = (super::tests::image("shrink-crypt"), super::tests::image("shrink-crypt-file"), super::tests::image("shrink-crypt-key"));
        fs::write(&key.0, [0x5a; 32]).unwrap();
        KEY.with(|k| k.set(None));
        let with_key = |args: &[&str]| {
            let mut all = vec!["--key-file", key.0.as_str()];
            all.extend_from_slice(args);
            let result = run(&all);
            KEY.with(|k| k.set(None));
            result
        };
        with_key(&["mkfs", &image.0, "2048", "--encrypt"]).unwrap();
        fs::write(&file.0, vec![1u8; 1200 * BLOCK_SIZE]).unwrap();
        with_key(&["put", &image.0, "low", &file.0]).unwrap();
        let high: Vec<u8> = (0..200 * BLOCK_SIZE).map(|i| (i % 251) as u8).collect();
        fs::write(&file.0, &high).unwrap();
        with_key(&["put", &image.0, "high", &file.0]).unwrap();
        with_key(&["rm", &image.0, "low"]).unwrap();
        // Without the key: refused. Grown by too little for the new seal
        // tree to lie past the old one: refused, the image as it was.
        assert!(run(&["shrink", &image.0, "1000"]).unwrap_err().contains("give its key"));
        assert!(run(&["grow", &image.0, "4000"]).unwrap_err().contains("give its key"));
        assert!(with_key(&["grow", &image.0, "2000"]).unwrap_err().contains("seal tree"));
        // Too little smaller for the seal tree to move: refused.
        assert!(with_key(&["shrink", &image.0, "1975"]).unwrap_err().contains("seal tree"));
        assert_eq!(fs::metadata(&image.0).unwrap().len(), 2048 * BLOCK_SIZE as u64);
        with_key(&["shrink", &image.0, "1000"]).unwrap();
        let length = fs::metadata(&image.0).unwrap().len() / BLOCK_SIZE as u64;
        assert!(length > 1000 && length < 1100, "the volume and its seal tree: {length} blocks");
        KEY.with(|k| k.set(Some([0x5a; 32])));
        let mut v = open(&image.0).unwrap();
        assert_eq!(v.superblock().total_blocks, 1000);
        let high_file = v.lookup("high").unwrap();
        assert_eq!(v.read_all(&high_file).unwrap(), high);
        drop(v);
        KEY.with(|k| k.set(None));
        with_key(&["fsck", &image.0]).unwrap();
        // Grown back past where it began (grow-crypt-1): the image made
        // as long as the volume and its new seal tree.
        with_key(&["grow", &image.0, "3000"]).unwrap();
        let length = fs::metadata(&image.0).unwrap().len() / BLOCK_SIZE as u64;
        assert!(length > 3000 && length <= 3100, "the volume and its seal tree: {length} blocks");
        KEY.with(|k| k.set(Some([0x5a; 32])));
        let mut v = open(&image.0).unwrap();
        assert_eq!(v.superblock().total_blocks, 3000);
        assert_eq!(u64::from(length), v.device_mut().sealed().unwrap().device_end());
        let high_file = v.lookup("high").unwrap();
        assert_eq!(v.read_all(&high_file).unwrap(), high);
        drop(v);
        KEY.with(|k| k.set(None));
        with_key(&["fsck", &image.0]).unwrap();
        // A wrong key opens nothing.
        fs::write(&key.0, [0x5b; 32]).unwrap();
        assert!(with_key(&["ls", &image.0]).is_err());
    }

    #[test]
    fn mkfs_version_26_makes_a_volume_of_26_that_fsck_finds_clean() {
        let (image, big) = (image("v26"), image("v26-big"));
        assert_eq!(run(&["mkfs", &image.0, "2048", "--version", "26"]).unwrap(), ExitCode::SUCCESS);
        {
            let mut v = open(&image.0).unwrap();
            assert_eq!(v.superblock().version, taajfs::format::VERSION_BIG);
            assert!(v.volume_id().is_some(), "an id, as any mkfs gives");
            v.put("hello.txt", b"version 26").unwrap();
        }
        assert_eq!(run(&["fsck", &image.0]).unwrap(), ExitCode::SUCCESS);
        let mut v = open(&image.0).unwrap();
        let file = v.lookup("hello.txt").unwrap();
        assert_eq!(v.read_all(&file).unwrap(), b"version 26");
        // Without it, version 1 (20 with an id) as always; only 26 is asked for; never
        // with --encrypt; and past what 26 makes, refused before an
        // image is made.
        assert_eq!(run(&["mkfs", &image.0, "512", "--no-volume-id"]).unwrap(), ExitCode::SUCCESS);
        assert_eq!(open(&image.0).unwrap().superblock().version, 1);
        assert!(run(&["mkfs", &image.0, "512", "--version", "25"]).unwrap_err().contains("only 26"));
        assert!(run(&["mkfs", &image.0, "512", "--version"]).is_err());
        assert!(run(&["mkfs", &image.0, "512", "--version", "26", "--encrypt"]).unwrap_err().contains("encrypted"));
        let blocks = (taajfs::format::MAX_BLOCKS26 + 1).to_string();
        assert!(run(&["mkfs", &big.0, &blocks]).is_err());
        assert!(fs::metadata(&big.0).is_err(), "no image made");
    }

    /// An image of a big volume, sparse, in the tree's build directory
    /// (never the temporary one, which may be in memory): removed when
    /// dropped.
    fn big_image(name: &str) -> Image {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../build");
        fs::create_dir_all(dir).unwrap();
        Image(format!("{dir}/tfstool-{}-{name}.img", std::process::id()))
    }

    /// The bytes an image takes on its disk, not its length.
    fn taken(image: &Image) -> u64 {
        use std::os::unix::fs::MetadataExt;
        fs::metadata(&image.0).unwrap().blocks() * 512
    }

    /// What `dump` says of an image.
    fn dumped(image: &Image) -> String {
        let file = File::open(&image.0).unwrap();
        let mut out = Vec::new();
        assert!(tfstool::dump::dump(&mut FileDevice::new(file), &mut out).unwrap(), "dump finds it healthy");
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn a_volume_of_12_tib_is_made_checked_and_dumped_on_a_sparse_image() {
        // Past MAX_BLOCKS17: version 26 on its own, a JAMA map.
        let image = big_image("12tib");
        let blocks = 12u64 << 28;
        assert_eq!(run(&["mkfs", &image.0, &blocks.to_string()]).unwrap(), ExitCode::SUCCESS);
        assert_eq!(fs::metadata(&image.0).unwrap().len(), blocks * BLOCK_SIZE as u64);
        {
            let mut v = open(&image.0).unwrap();
            assert_eq!((v.superblock().version, v.superblock().total_blocks), (taajfs::format::VERSION_BIG, blocks));
            v.put("hello.txt", b"12 TiB").unwrap();
        }
        assert_eq!(run(&["fsck", &image.0]).unwrap(), ExitCode::SUCCESS);
        let text = dumped(&image);
        assert!(text.contains("free map: JAMA, root at block"), "{text}");
        assert!(text.contains(&format!("of {blocks}")), "{text}");
        let taken = taken(&image);
        assert!(taken < 1 << 20, "{taken} bytes taken by an image of 12 TiB");
    }

    #[test]
    fn grow_and_shrink_take_a_volume_across_max_blocks17_and_its_map_stays_jama() {
        let image = big_image("across");
        let line = taajfs::format::MAX_BLOCKS17;
        assert_eq!(run(&["mkfs", &image.0, "1000000", "--version", "26"]).unwrap(), ExitCode::SUCCESS);
        open(&image.0).unwrap().put("kept.txt", b"across the line").unwrap();
        assert!(!dumped(&image).contains("free map: JAMA"), "below the line: JAM9");
        assert_eq!(run(&["grow", &image.0, &(line + 1000).to_string()]).unwrap(), ExitCode::SUCCESS);
        assert_eq!(run(&["fsck", &image.0]).unwrap(), ExitCode::SUCCESS);
        assert!(dumped(&image).contains("free map: JAMA"));
        assert_eq!(run(&["shrink", &image.0, "1000000"]).unwrap(), ExitCode::SUCCESS);
        assert_eq!(run(&["fsck", &image.0]).unwrap(), ExitCode::SUCCESS);
        assert!(dumped(&image).contains("free map: JAMA"), "once JAMA, JAMA below the line too");
        let mut v = open(&image.0).unwrap();
        assert_eq!(v.superblock().total_blocks, 1_000_000);
        let file = v.lookup("kept.txt").unwrap();
        assert_eq!(v.read_all(&file).unwrap(), b"across the line");
        drop(v);
        assert!(taken(&image) < 1 << 20);
    }

    #[test]
    fn mkfs_gives_each_volume_a_random_id_of_its_own() {
        let (a, b, c) = (image("a"), image("b"), image("c"));
        mkfs(&a.0, 256, Some(random_volume_id().unwrap()), None, false, false).unwrap();
        mkfs(&b.0, 256, volume_id_option(&[], "x.img").unwrap(), None, false, false).unwrap();
        let (ida, idb) = (id_of(&a).unwrap(), id_of(&b).unwrap());
        assert_ne!(ida, idb, "two mkfs, two ids");
        assert_ne!(ida, [0; 16]);
        // Given, and none.
        mkfs(&c.0, 256, volume_id_option(&["--volume-id", "00112233-4455-6677-8899-aabbccddeeff"], "x.img").unwrap(), None, false, false).unwrap();
        assert_eq!(volume_id_text(&id_of(&c).unwrap()), "00112233-4455-6677-8899-aabbccddeeff");
        mkfs(&c.0, 256, volume_id_option(&["--no-volume-id"], "x.img").unwrap(), None, false, false).unwrap();
        assert_eq!(id_of(&c), None);
        assert_eq!(open(&c.0).unwrap().superblock().version, 1, "as the C tool makes");
        // Wrong forms.
        assert!(parse_volume_id("0011").is_err());
        assert!(parse_volume_id(&"0".repeat(32)).is_err());
        assert!(parse_volume_id(&"g".repeat(32)).is_err());
        assert!(volume_id_option(&["--sideways"], "x.img").is_err());
    }

    #[test]
    fn an_encrypted_volume_is_made_and_opened_with_its_key_file_and_not_without() {
        let (image, key_file) = (image("sealed"), image("key"));
        fs::write(&key_file.0, [5u8; 32]).unwrap();
        // Without a key, --encrypt is refused.
        KEY.with(|k| k.set(None));
        assert!(mkfs(&image.0, 512, Some([1; 16]), Some(sealed::KEY_FILE_SLOT), false, false).is_err());
        KEY.with(|k| k.set(Some(sealed::read_key_file(&key_file.0).unwrap())));
        mkfs(&image.0, 512, Some([1; 16]), Some(sealed::KEY_FILE_SLOT), false, false).unwrap();
        assert!(mkfs(&image.0, 512, None, Some(sealed::KEY_FILE_SLOT), false, false).is_err(), "an encrypted volume has an id");
        {
            let mut v = open(&image.0).unwrap();
            assert!(v.encrypted());
            v.put("hello.txt", b"from the host, sealed").unwrap();
        }
        let raw = fs::read(&image.0).unwrap();
        assert!(!raw.windows(13).any(|w| w == b"from the host"), "plaintext on the disk");
        assert!(encrypted(&image.0));
        let mut v = open(&image.0).unwrap();
        let file = v.lookup("hello.txt").unwrap();
        assert_eq!(v.read_all(&file).unwrap(), b"from the host, sealed");
        drop(v);
        // Without the key: refused, saying why; with another: refused.
        KEY.with(|k| k.set(None));
        assert!(open(&image.0).err().unwrap().contains("is encrypted"));
        KEY.with(|k| k.set(Some([6; 32])));
        assert!(open(&image.0).err().unwrap().contains("opens none"));
        // fsck with the key: clean.
        KEY.with(|k| k.set(Some([5; 32])));
        assert_eq!(fsck(&image.0, false, false).unwrap(), ExitCode::SUCCESS);
        // A new key: the old one no longer opens it, the new one does.
        let new_key = super::tests::image("newkey");
        fs::write(&new_key.0, [7u8; 32]).unwrap();
        run(&["rekey", &image.0, &new_key.0]).unwrap();
        assert!(open(&image.0).err().unwrap().contains("opens none"), "the old key still opens it");
        KEY.with(|k| k.set(Some([7; 32])));
        let mut v = open(&image.0).unwrap();
        let file = v.lookup("hello.txt").unwrap();
        assert_eq!(v.read_all(&file).unwrap(), b"from the host, sealed");
        assert_eq!(v.device_mut().sealed().unwrap().key_names(), vec!["key-file.2".to_string()]);
        drop(v);
        // Rekeyed again: back to the name "key-file".
        run(&["rekey", &image.0, &key_file.0]).unwrap();
        KEY.with(|k| k.set(Some([5; 32])));
        assert!(open(&image.0).is_ok());
        assert!(run(&["rekey", &image.0, &key_file.0]).is_err(), "the same key again");
        // The same key under a new name: the slot renamed for the key
        // ring (tfs-crypt-4), and the volume opens with it as before.
        run(&["rekey", &image.0, &key_file.0, "keyd:disk"]).unwrap();
        let mut v = open(&image.0).unwrap();
        assert_eq!(v.device_mut().sealed().unwrap().key_names(), vec!["keyd:disk".to_string()]);
        drop(v);
        // Made so: `--encrypt=SLOT` names the first slot.
        let named = super::tests::image("sealed-keyd");
        run(&["mkfs", &named.0, "512", "--encrypt=keyd:volume"]).unwrap();
        let mut v = open(&named.0).unwrap();
        assert_eq!(v.device_mut().sealed().unwrap().key_names(), vec!["keyd:volume".to_string()]);
        drop(v);
        assert!(run(&["mkfs", &named.0, "512", "--encrypt="]).is_err(), "an empty slot name");
        // Short key files are refused.
        fs::write(&key_file.0, [5u8; 31]).unwrap();
        assert!(sealed::read_key_file(&key_file.0).is_err());
    }

    /// K109: a system disk with user slots, made, opened and changed by
    /// users' passwords (real Argon2id, a new slot's costs), and nothing
    /// of it in the clear.
    #[test]
    fn a_system_disk_with_user_slots_is_opened_by_each_users_password() {
        let names = ["users-img", "users-note", "users-ann", "users-bob", "users-bad", "users-empty"];
        let [image, note, ann, bob, bad, empty] = names.map(super::tests::image);
        fs::write(&note.0, b"words for no thief").unwrap();
        fs::write(&ann.0, b"ann's pass\n").unwrap();
        fs::write(&bob.0, b"bob's pass").unwrap();
        fs::write(&bad.0, b"ann's pass!").unwrap();
        fs::write(&empty.0, b"\n").unwrap();
        KEY.with(|k| k.set(None));
        let by = |user: &str, password: &Image, args: &[&str]| {
            let mut all = vec!["--user", user, "--password-file", password.0.as_str()];
            all.extend_from_slice(args);
            let result = run(&all);
            KEY.with(|k| k.set(None));
            sealed::clear_user();
            result
        };
        // mkfs needs its first user; an empty password is refused.
        assert!(run(&["mkfs", &image.0, "1024", "--encrypt=users"]).unwrap_err().contains("first user"));
        assert!(by("ann", &empty, &["mkfs", &image.0, "1024", "--encrypt=users"]).unwrap_err().contains("empty"));
        by("ann", &ann, &["mkfs", &image.0, "1024", "--encrypt=users"]).unwrap();
        assert!(encrypted(&image.0));
        by("ann", &ann, &["put", &image.0, "note", &note.0]).unwrap();
        // Refused: no password, a wrong one, an unknown name - the last
        // two with the same words.
        assert!(run(&["ls", &image.0]).unwrap_err().contains("--user NAME"));
        assert_eq!(by("ann", &bad, &["ls", &image.0]).unwrap_err(), "wrong name or password");
        assert_eq!(by("zed", &ann, &["ls", &image.0]).unwrap_err(), "wrong name or password");
        // Not by a key: slot 1 is the users' binding.
        let key = super::tests::image("users-key");
        fs::write(&key.0, [0x5a; 32]).unwrap();
        assert!(run(&["--key-file", &key.0, "ls", &image.0]).is_err());
        KEY.with(|k| k.set(None));
        // Bob added; Ann removed; the last never.
        by("ann", &ann, &["slot-add", &image.0, "bob", &bob.0]).unwrap();
        by("bob", &bob, &["slot-remove", &image.0, "ann"]).unwrap();
        assert_eq!(by("ann", &ann, &["ls", &image.0]).unwrap_err(), "wrong name or password");
        assert!(by("bob", &bob, &["slot-remove", &image.0, "bob"]).unwrap_err().contains("last"));
        // Bob's password changed: the old one opens it no more.
        by("bob", &bob, &["slot-add", &image.0, "bob", &ann.0]).unwrap();
        assert!(by("bob", &bob, &["ls", &image.0]).is_err());
        // Checked, shrunk (the slot places move with the seal tree), and
        // read back.
        by("bob", &ann, &["fsck", &image.0]).unwrap();
        by("bob", &ann, &["shrink", &image.0, "700"]).unwrap();
        assert_eq!(by("bob", &ann, &["fsck", &image.0]).unwrap(), ExitCode::SUCCESS);
        // With no user: the slot block alone, clean. One byte of the copy
        // the newest superblock names changed: 1, and a repair cannot.
        assert_eq!(run(&["fsck", &image.0]).unwrap(), ExitCode::SUCCESS);
        let mut bytes = fs::read(&image.0).unwrap();
        let superblock = |n: usize| tfstool::format::Superblock::parse(&bytes[n * BLOCK_SIZE..(n + 1) * BLOCK_SIZE]);
        let newest = usize::from(superblock(1).generation > superblock(0).generation);
        let binding = taajfs::seal::user_slot_binding(&bytes[newest * BLOCK_SIZE..(newest + 1) * BLOCK_SIZE]).unwrap();
        let saved = bytes.clone();
        bytes[binding.place() as usize * BLOCK_SIZE + 30] ^= 1;
        fs::write(&image.0, &bytes).unwrap();
        assert_eq!(run(&["fsck", &image.0]).unwrap(), ExitCode::from(1));
        assert_eq!(run(&["fsck", &image.0, "--repair"]).unwrap(), ExitCode::from(2));
        assert_eq!(fs::read(&image.0).unwrap(), bytes, "not repaired without the key: nothing written");
        fs::write(&image.0, &saved).unwrap();
        assert_eq!(run(&["fsck", &image.0]).unwrap(), ExitCode::SUCCESS);
        // The older superblock's copy damaged: opened by bob, repaired (1),
        // then clean with no key and with it (k109-repair-1). First a slot
        // change, so that the older superblock is from after the shrink.
        by("bob", &ann, &["slot-add", &image.0, "bob", &ann.0]).unwrap();
        let changed = fs::read(&image.0).unwrap();
        let sb = |n: usize| tfstool::format::Superblock::parse(&changed[n * BLOCK_SIZE..(n + 1) * BLOCK_SIZE]);
        let newer = usize::from(sb(1).generation > sb(0).generation);
        let older = taajfs::seal::user_slot_binding(&changed[(1 - newer) * BLOCK_SIZE..(2 - newer) * BLOCK_SIZE]).unwrap();
        let mut bytes = changed.clone();
        bytes[older.place() as usize * BLOCK_SIZE + 30] ^= 1;
        fs::write(&image.0, &bytes).unwrap();
        assert_eq!(run(&["fsck", &image.0]).unwrap(), ExitCode::from(1));
        assert_eq!(by("bob", &ann, &["fsck", &image.0]).unwrap(), ExitCode::from(1));
        assert_eq!(by("bob", &ann, &["fsck", &image.0, "--repair"]).unwrap(), ExitCode::from(1));
        assert_eq!(run(&["fsck", &image.0]).unwrap(), ExitCode::SUCCESS);
        assert_eq!(by("bob", &ann, &["fsck", &image.0]).unwrap(), ExitCode::SUCCESS);
        sealed::set_user("bob", b"ann's pass".to_vec());
        let mut v = open(&image.0).unwrap();
        let file = v.lookup("note").unwrap();
        assert_eq!(v.read_all(&file).unwrap(), b"words for no thief");
        assert_eq!(v.device().opened_by(), Some("users:bob"));
        drop(v);
        sealed::clear_user();
        // Nothing in the clear: not the file, a password or a name.
        let bytes = fs::read(&image.0).unwrap();
        for clear in [&b"words for no"[..], b"ann's", b"bob's", b"bob\0", b"ann\0"] {
            assert!(!bytes.windows(clear.len()).any(|w| w == clear), "{:?}", String::from_utf8_lossy(clear));
        }
    }

    /// Two places for one disk name (repro-2), removed when dropped.
    struct Places(std::path::PathBuf);

    impl Drop for Places {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn places(name: &str) -> (Places, String, String) {
        let top = std::env::temp_dir().join(format!("tfstool-repro-{}-{name}", std::process::id()));
        let (one, two) = (top.join("one"), top.join("two/a/longer/place"));
        fs::create_dir_all(&one).unwrap();
        fs::create_dir_all(&two).unwrap();
        let (one, two) = (one.join("disk.img").to_string_lossy().into_owned(), two.join("disk.img").to_string_lossy().into_owned());
        (Places(top), one, two)
    }

    const EPOCH: u64 = 1_797_811_496;

    /// What a build does to a disk: made, a directory, files, one put
    /// again, a snapshot - each written at "now".
    fn a_build_on(image: &str, file: &str) {
        run(&["mkfs", image, "512"]).unwrap();
        run(&["mkdir", image, "docs"]).unwrap();
        fs::write(file, b"read me").unwrap();
        run(&["put", image, "docs/readme", file]).unwrap();
        run(&["put", image, "welcome", file]).unwrap();
        run(&["touch", image, "empty"]).unwrap();
        run(&["put", image, "welcome", file]).unwrap();
        run(&["snapshot", image, "take", "made"]).unwrap();
    }

    /// The reproducible mode (repro-2): one disk made twice, in two
    /// places and a second apart, is the same bytes - its volume id from
    /// its name, every time SOURCE_DATE_EPOCH's. Without the mode the two
    /// differ (the volume id, at least).
    #[test]
    fn the_reproducible_mode_makes_one_disk_twice_the_same() {
        let (_places, one, two) = places("same");
        let file = super::tests::image("same-file");
        KEY.with(|k| k.set(None));
        MODE.with(|m| m.set(Mode::Reproducible { epoch: EPOCH }));
        a_build_on(&one, &file.0);
        std::thread::sleep(std::time::Duration::from_millis(1100));
        a_build_on(&two, &file.0);
        let (a, b) = (fs::read(&one).unwrap(), fs::read(&two).unwrap());
        let first = a.iter().zip(&b).position(|(x, y)| x != y);
        assert!(a == b, "two builds differ, first at byte {first:?}");
        let mut v = open(&one).unwrap();
        assert_eq!(v.volume_id(), Some(repro::volume_id_from_seed("disk.img")));
        assert_eq!(v.snapshot_times().unwrap(), [(String::from("made"), EPOCH * 1_000_000_000)]);
        drop(v);
        MODE.with(|m| m.set(Mode::Ordinary));
        a_build_on(&one, &file.0);
        a_build_on(&two, &file.0);
        assert_ne!(fs::read(&one).unwrap(), fs::read(&two).unwrap(), "random ids without the mode");
        assert_ne!(open(&one).unwrap().volume_id(), open(&two).unwrap().volume_id());
    }

    /// mkfs's `--volume-id-seed` (repro-2): the id made from the text, in
    /// either mode; another text, another id; it and the other id options
    /// are one or the other.
    #[test]
    fn a_volume_id_seed_gives_its_id() {
        let (a, b) = (super::tests::image("seed-a"), super::tests::image("seed-b"));
        KEY.with(|k| k.set(None));
        MODE.with(|m| m.set(Mode::Ordinary));
        run(&["mkfs", &a.0, "256", "--volume-id-seed", "boot64.disk"]).unwrap();
        run(&["mkfs", &b.0, "256", "--volume-id-seed", "boot64.disk"]).unwrap();
        assert_eq!(id_of(&a), Some(repro::volume_id_from_seed("boot64.disk")));
        assert_eq!(fs::read(&a.0).unwrap(), fs::read(&b.0).unwrap(), "a fresh volume: the id was the only thing apart");
        run(&["mkfs", &b.0, "256", "--volume-id-seed", "ahci64.disk"]).unwrap();
        assert_ne!(id_of(&a), id_of(&b));
        assert!(run(&["mkfs", &a.0, "256", "--volume-id-seed"]).is_err());
        assert!(run(&["mkfs", &a.0, "256", "--volume-id-seed", "x", "--volume-id", "11223344556677889900aabbccddeeff"]).is_err());
        // In the mode an explicit id still wins over the name's.
        MODE.with(|m| m.set(Mode::Reproducible { epoch: EPOCH }));
        run(&["mkfs", &a.0, "256", "--volume-id", "11223344556677889900aabbccddeeff"]).unwrap();
        assert_eq!(id_of(&a).unwrap()[0], 0x11);
        run(&["mkfs", &a.0, "256", "--no-volume-id"]).unwrap();
        assert_eq!(id_of(&a), None);
        MODE.with(|m| m.set(Mode::Ordinary));
    }

    /// `gpt` (repro-2): in the mode the GUIDs follow the disk's contents -
    /// the same disk twice the same bytes; without it, random.
    #[test]
    fn a_gpt_disk_is_the_same_in_the_mode() {
        let (volume, d1, d2) = (super::tests::image("gpt-volume"), super::tests::image("gpt-1"), super::tests::image("gpt-2"));
        KEY.with(|k| k.set(None));
        MODE.with(|m| m.set(Mode::Ordinary));
        run(&["mkfs", &volume.0, "256", "--volume-id-seed", "v"]).unwrap();
        run(&["gpt", &d1.0, &volume.0]).unwrap();
        run(&["gpt", &d2.0, &volume.0]).unwrap();
        assert_ne!(fs::read(&d1.0).unwrap(), fs::read(&d2.0).unwrap(), "random GUIDs without the mode");
        MODE.with(|m| m.set(Mode::Reproducible { epoch: EPOCH }));
        run(&["gpt", &d1.0, &volume.0]).unwrap();
        run(&["gpt", &d2.0, &volume.0]).unwrap();
        assert_eq!(fs::read(&d1.0).unwrap(), fs::read(&d2.0).unwrap());
        // Still a disk the tool finds its volume on.
        assert_eq!(open(&d1.0).unwrap().volume_id(), Some(repro::volume_id_from_seed("v")));
        MODE.with(|m| m.set(Mode::Ordinary));
    }
}

/// Pools on member images (fs-pool-1): sparse files in the build
/// directory, removed when the test ends.
#[cfg(test)]
mod pool_tests {
    use super::*;

    /// A file in the worktree's build/, removed when dropped.
    struct Scratch(String);

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }

    /// A sparse member image of `blocks` blocks.
    fn member(name: &str, blocks: u64) -> Scratch {
        let scratch = scratch(name);
        File::create(&scratch.0).unwrap().set_len(blocks * BLOCK_SIZE as u64).unwrap();
        scratch
    }

    fn scratch(name: &str) -> Scratch {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../build");
        fs::create_dir_all(dir).unwrap();
        Scratch(format!("{dir}/tfstool-pool-{}-{name}", std::process::id()))
    }

    fn get(image: &str, name: &str) -> Vec<u8> {
        let mut v = open(image).unwrap();
        let file = v.lookup(name).unwrap();
        v.read_all(&file).unwrap()
    }

    #[test]
    fn mkpool_makes_a_mirror_that_takes_files_and_checks_clean_from_its_members_in_any_order() {
        DEGRADED.with(|d| d.set(false));
        let (a, b, out, file) = (member("m-a", 2048), member("m-b", 3000), scratch("m.pool"), scratch("m-file"));
        let data: Vec<u8> = (0..300_000u32).map(|n| (n * 7 % 251) as u8).collect();
        fs::write(&file.0, &data).unwrap();
        assert_eq!(run(&["mkpool", &out.0, "--mirror", &a.0, &b.0]).unwrap(), ExitCode::SUCCESS);
        assert!(fs::read_to_string(&out.0).unwrap().starts_with("pool:"));
        assert_eq!(run(&["put", &out.0, "f", &file.0]).unwrap(), ExitCode::SUCCESS);
        assert_eq!(get(&out.0, "f"), data);
        // Its size: 2 + the smaller member's room after block 256.
        assert_eq!(open(&out.0).unwrap().superblock().total_blocks, 2 + 2048 - 256);
        let reversed = format!("pool:{},{}", b.0, a.0);
        assert_eq!(get(&reversed, "f"), data);
        assert_eq!(run(&["fsck", &reversed]).unwrap(), ExitCode::SUCCESS);
        assert_eq!(run(&["dump", &out.0]).unwrap(), ExitCode::SUCCESS);
        assert_eq!(run(&["pool", "status", &out.0]).unwrap(), ExitCode::SUCCESS);
        // The images stay sparse: a few MiB at most.
        use std::os::unix::fs::MetadataExt;
        assert!(fs::metadata(&b.0).unwrap().blocks() * 512 < 4 << 20);
        // A member alone is not a volume; with --degraded it is the pool.
        let alone = format!("pool:{}", a.0);
        assert!(run(&["ls", &a.0]).unwrap_err().contains("a member of pool"));
        assert!(run(&["ls", &alone]).unwrap_err().contains("degraded"));
        assert_eq!(run(&["--degraded", "ls", &alone]).unwrap(), ExitCode::SUCCESS);
        DEGRADED.with(|d| d.set(true));
        assert_eq!(get(&alone, "f"), data);
        DEGRADED.with(|d| d.set(false));
        // The pool file names its members in full: it means the same
        // from any directory.
        let text = fs::read_to_string(&out.0).unwrap();
        assert!(text.trim_end().strip_prefix("pool:").unwrap().split(',').all(|n| n.starts_with('/')), "{text}");
    }

    #[test]
    fn mkpool_makes_stripes_and_stripes_of_mirrors_cut_to_whole_units() {
        DEGRADED.with(|d| d.set(false));
        let images: Vec<Scratch> = (0..4).map(|n| member(&format!("s-{n}"), 1000 + n * 10)).collect();
        let out = scratch("s.pool");
        let data: Vec<u8> = (0..100_000u32).map(|n| (n % 253) as u8).collect();
        let file = scratch("s-file");
        fs::write(&file.0, &data).unwrap();
        assert_eq!(run(&["mkpool", &out.0, "--stripe", &images[0].0, &images[1].0, &images[2].0, "--unit", "16"]).unwrap(), ExitCode::SUCCESS);
        // C: (1000 - 256) rounded down to 16.
        assert_eq!(open(&out.0).unwrap().superblock().total_blocks, 2 + 3 * 736);
        assert_eq!(run(&["put", &out.0, "f", &file.0]).unwrap(), ExitCode::SUCCESS);
        assert_eq!(get(&out.0, "f"), data);
        assert_eq!(run(&["fsck", &out.0]).unwrap(), ExitCode::SUCCESS);
        // The images hold the stripe now: a new pool on them refused,
        // naming it, unless --force.
        let why = run(&["mkpool", &out.0, "--mirror", &images[0].0, &images[1].0, "--mirror", &images[2].0, &images[3].0, "--blocks", "500"]).unwrap_err();
        assert!(why.contains("a member of another pool") && why.contains("--force"), "{why}");
        assert_eq!(run(&["--force", "mkpool", &out.0, "--mirror", &images[0].0, &images[1].0, "--mirror", &images[2].0, &images[3].0, "--blocks", "500"]).unwrap(), ExitCode::SUCCESS);
        // --blocks caps C: (500 - 2) / 2 = 249, down to 64's: 192.
        assert_eq!(open(&out.0).unwrap().superblock().total_blocks, 2 + 2 * 192);
        assert_eq!(run(&["put", &out.0, "f", &file.0]).unwrap(), ExitCode::SUCCESS);
        let shuffled = format!("pool:{},{},{},{}", images[3].0, images[0].0, images[2].0, images[1].0);
        assert_eq!(get(&shuffled, "f"), data);
        assert_eq!(run(&["fsck", &shuffled]).unwrap(), ExitCode::SUCCESS);
    }

    #[test]
    fn what_a_pool_cannot_do_is_refused() {
        DEGRADED.with(|d| d.set(false));
        let (a, b, out) = (member("r-a", 1024), member("r-b", 1024), scratch("r.pool"));
        assert!(run(&["mkpool", &out.0, "--mirror", &a.0]).is_err());
        assert!(run(&["mkpool", &out.0, "--mirror", &a.0, &a.0]).is_err());
        assert!(run(&["mkpool", &out.0, "--stripe", &a.0, &b.0, "--mirror", &a.0, &b.0]).is_err());
        assert!(run(&["mkpool", &out.0, "--mirror", &a.0, &b.0, "--unit", "3"]).is_err());
        assert!(run(&["mkpool", &out.0, "--mirror", &a.0, "nowhere.img"]).is_err());
        // One file under two names; the pool file one of the members.
        let dotted = a.0.replace("/build/", "/build/./");
        assert!(run(&["mkpool", &out.0, "--mirror", &a.0, &dotted]).unwrap_err().contains("twice"));
        assert!(run(&["mkpool", &a.0, "--mirror", &a.0, &b.0]).unwrap_err().contains("one of the members"));
        assert_eq!(run(&["mkpool", &out.0, "--mirror", &a.0, &b.0]).unwrap(), ExitCode::SUCCESS);
        assert!(run(&["grow", &out.0, "5000"]).unwrap_err().contains("not resized"));
        assert!(run(&["shrink", &out.0, "500"]).unwrap_err().contains("not resized"));
        assert!(run(&["clone-id", &out.0]).unwrap_err().contains("pool id"));
        assert!(run(&["copies", &out.0]).is_err());
        // A member alone is not checked or dumped as a volume.
        assert!(run(&["fsck", &a.0]).unwrap_err().contains("member of a pool"));
        assert!(run(&["dump", &b.0]).unwrap_err().contains("member of a pool"));
        // Still whole.
        assert_eq!(run(&["fsck", &out.0]).unwrap(), ExitCode::SUCCESS);
    }

    /// A command that must succeed.
    fn must(args: &[&str]) {
        assert_eq!(run(args).unwrap(), ExitCode::SUCCESS, "{args:?}");
    }

    fn status_text(image: &str) -> String {
        let names = tfstool::pool::members(image).unwrap();
        let mut pool = tfstool::pool::assemble(&names, true, false).unwrap();
        pool.inspect().unwrap();
        pool.status()
    }

    #[test]
    fn damage_scrub_replace_and_status_round_trip_on_a_mirror() {
        DEGRADED.with(|d| d.set(false));
        let (a, b, c, out, file) = (member("rt-a", 2048), member("rt-b", 2048), member("rt-c", 2100), scratch("rt.pool"), scratch("rt-file"));
        let data: Vec<u8> = (0..200_000u32).map(|n| (n * 13 % 247) as u8).collect();
        fs::write(&file.0, &data).unwrap();
        must(&["mkpool", &out.0, "--mirror", &a.0, &b.0]);
        must(&["put", &out.0, "f", &file.0]);
        // One side's copy of f's inode damaged: the read mends it, or the
        // scrub does.
        must(&["damage", &out.0, "--member", &a.0, "f"]);
        assert!(run(&["damage", &out.0, "--member", "00", "f"]).is_err());
        must(&["pool", "scrub", &out.0]);
        let mut v = open(&out.0).unwrap();
        let again = v.scrub_whole().unwrap();
        assert_eq!((again.counts().mended, again.counts().lost), (0, 0));
        drop(v);
        // B replaced by C: the pool file names A and C after.
        let before = status_text(&out.0);
        must(&["pool", "replace", &out.0, &b.0, &c.0]);
        let names = tfstool::pool::members(&out.0).unwrap();
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(names.iter().any(|n| n.ends_with("rt-c")) && !names.iter().any(|n| n.ends_with("rt-b")), "{names:?}");
        assert!(tfstool::pool::label_of(&b.0).is_none(), "OLD's slots cleared");
        assert_ne!(status_text(&out.0), before);
        assert_eq!(get(&out.0, "f"), data);
        assert_eq!(run(&["fsck", &out.0]).unwrap(), ExitCode::SUCCESS);
        assert_eq!(run(&["pool", "status", &out.0]).unwrap(), ExitCode::SUCCESS);
        // C alone holds it all.
        DEGRADED.with(|d| d.set(true));
        assert_eq!(get(&format!("pool:{}", c.0), "f"), data);
        DEGRADED.with(|d| d.set(false));
        // Refused: a NEW too small, an image of the pool, a member unknown.
        let small = member("rt-small", 300);
        assert!(run(&["pool", "replace", &out.0, &a.0, &small.0]).is_err());
        assert!(run(&["pool", "attach", &out.0, &a.0, &c.0]).unwrap_err().contains("already"));
        assert!(run(&["pool", "detach", &out.0, "00112233445566778899aabbccddeeff"]).is_err());
    }

    #[test]
    fn attach_detach_offline_online_and_add_round_trip() {
        DEGRADED.with(|d| d.set(false));
        let images: Vec<Scratch> = (0..5).map(|n| member(&format!("ad-{n}"), 1500)).collect();
        let (out, file) = (scratch("ad.pool"), scratch("ad-file"));
        let data: Vec<u8> = (0..150_000u32).map(|n| (n % 241) as u8).collect();
        fs::write(&file.0, &data).unwrap();
        must(&["mkpool", &out.0, "--mirror", &images[0].0, &images[1].0]);
        must(&["put", &out.0, "f", &file.0]);
        must(&["pool", "attach", &out.0, &images[0].0, &images[2].0]);
        assert_eq!(tfstool::pool::members(&out.0).unwrap().len(), 3);
        must(&["pool", "detach", &out.0, &images[0].0]);
        assert_eq!(tfstool::pool::members(&out.0).unwrap().len(), 2);
        must(&["pool", "offline", &out.0, &images[1].0]);
        assert!(status_text(&out.0).contains("OFFLINE"), "{}", status_text(&out.0));
        assert!(run(&["pool", "offline", &out.0, &images[2].0]).is_err(), "the last ONLINE side");
        must(&["put", &out.0, "g", &file.0]);
        must(&["pool", "online", &out.0, &images[1].0]);
        assert!(!status_text(&out.0).contains("OFFLINE"));
        // A group added: the volume grows over it.
        let total = open(&out.0).unwrap().superblock().total_blocks;
        must(&["pool", "add", &out.0, "--mirror", &images[3].0, &images[4].0]);
        assert_eq!(open(&out.0).unwrap().superblock().total_blocks, total + 1500 - 256);
        assert_eq!(tfstool::pool::members(&out.0).unwrap().len(), 4);
        assert!(run(&["pool", "add", &out.0, "--blocks", "9"]).is_err());
        assert_eq!(get(&out.0, "f"), data);
        assert_eq!(get(&out.0, "g"), data);
        assert_eq!(run(&["fsck", &out.0]).unwrap(), ExitCode::SUCCESS);
    }

    #[test]
    fn a_volume_on_one_image_is_made_a_mirror_by_attach() {
        DEGRADED.with(|d| d.set(false));
        let (plain, new, file) = (scratch("cv-plain"), member("cv-new", 1200), scratch("cv-file"));
        let data: Vec<u8> = (0..120_000u32).map(|n| (n * 3 % 239) as u8).collect();
        fs::write(&file.0, &data).unwrap();
        must(&["mkfs", &plain.0, "1000"]);
        must(&["put", &plain.0, "f", &file.0]);
        match run(&["pool", "attach", &plain.0, &new.0]) {
            Ok(_) => {}
            // A volume whose pointers lack checks, or that keeps copies:
            // told what to run first.
            Err(why) if why.contains("--upgrade") => {
                must(&["fsck", &plain.0, "--upgrade"]);
                must(&["pool", "attach", &plain.0, &new.0]);
            }
            Err(why) if why.contains("--off") => {
                must(&["copies", &plain.0, "--off"]);
                must(&["pool", "attach", &plain.0, &new.0]);
            }
            Err(why) => panic!("{why}"),
        }
        let pool = format!("pool:{},{}", plain.0, new.0);
        assert_eq!(get(&pool, "f"), data);
        assert_eq!(run(&["fsck", &pool]).unwrap(), ExitCode::SUCCESS);
        assert!(run(&["ls", &plain.0]).unwrap_err().contains("a member of pool"));
        DEGRADED.with(|d| d.set(true));
        assert_eq!(get(&format!("pool:{}", new.0), "f"), data);
        DEGRADED.with(|d| d.set(false));
        // Made twice: refused, a member.
        assert!(run(&["pool", "attach", &plain.0, &new.0]).is_err());
    }

    #[test]
    fn a_split_brain_is_reported_without_a_mount_and_settled_by_import_only() {
        DEGRADED.with(|d| d.set(false));
        let (a, b, out, one, two) = (member("sb-a", 1024), member("sb-b", 1024), scratch("sb.pool"), scratch("sb-one"), scratch("sb-two"));
        fs::write(&one.0, b"A's world").unwrap();
        fs::write(&two.0, b"B's world").unwrap();
        must(&["mkpool", &out.0, "--mirror", &a.0, &b.0]);
        must(&["--degraded", "put", &format!("pool:{}", a.0), "w", &one.0]);
        must(&["--degraded", "put", &format!("pool:{}", b.0), "w", &two.0]);
        // Read-only reports refuse it as the mount does.
        assert!(run(&["fsck", &out.0]).unwrap_err().contains("split brain"));
        assert!(run(&["dump", &out.0]).unwrap_err().contains("split brain"));
        assert!(run(&["pool", "status", &out.0]).unwrap_err().contains("split brain"));
        assert!(run(&["ls", &out.0]).unwrap_err().contains("split brain"));
        must(&["pool", "import", "--only", &a.0, &out.0]);
        assert_eq!(get(&out.0, "w"), b"A's world");
        assert_eq!(run(&["fsck", &out.0]).unwrap(), ExitCode::SUCCESS);
        DEGRADED.with(|d| d.set(true));
        assert_eq!(get(&format!("pool:{}", b.0), "w"), b"A's world");
        DEGRADED.with(|d| d.set(false));
    }

    #[test]
    fn a_new_image_holding_a_volume_is_refused_unless_forced() {
        DEGRADED.with(|d| d.set(false));
        let (a, b) = (member("f-a", 1024), member("f-b", 1024));
        let out = scratch("f.pool");
        assert_eq!(run(&["mkpool", &out.0, "--mirror", &a.0, &b.0]).unwrap(), ExitCode::SUCCESS);
        let plain = scratch("f-plain");
        run(&["mkfs", &plain.0, "1024"]).unwrap();
        let file = scratch("f-file");
        fs::write(&file.0, b"precious").unwrap();
        run(&["put", &plain.0, "precious", &file.0]).unwrap();
        let before = fs::read(&plain.0).unwrap();
        for words in [vec!["pool", "attach", &out.0, &a.0, &plain.0], vec!["pool", "replace", &out.0, &b.0, &plain.0], vec!["pool", "add", &out.0, &plain.0]] {
            let why = run(&words).unwrap_err();
            assert!(why.contains("a TaajFS volume") && why.contains("--force"), "{words:?}: {why}");
            assert_eq!(fs::read(&plain.0).unwrap(), before, "{words:?}: written");
            assert!(!fs::read_to_string(&out.0).unwrap().contains("f-plain"), "{words:?}: named in the pool file");
        }
        // A volume on one image made a mirror: NEW checked before anything.
        let single = scratch("f-single");
        run(&["mkfs", &single.0, "1024"]).unwrap();
        let single_before = fs::read(&single.0).unwrap();
        let why = run(&["pool", "attach", &single.0, &plain.0]).unwrap_err();
        assert!(why.contains("a TaajFS volume"), "{why}");
        assert_eq!(fs::read(&single.0).unwrap(), single_before, "the volume changed by a refused attach");
        assert_eq!(run(&["--force", "pool", "attach", &out.0, &a.0, &plain.0]).unwrap(), ExitCode::SUCCESS);
        assert_eq!(run(&["fsck", &out.0]).unwrap(), ExitCode::SUCCESS);
    }

    #[test]
    fn pool_add_finishes_an_empty_group_and_refuses_one_image_twice() {
        DEGRADED.with(|d| d.set(false));
        let images: Vec<Scratch> = (0..4).map(|n| member(&format!("fe-{n}"), 1200)).collect();
        let out = scratch("fe.pool");
        must(&["mkpool", &out.0, "--mirror", &images[0].0, &images[1].0]);
        assert!(run(&["pool", "add", &out.0, "--stripe", &images[2].0, &images[2].0]).unwrap_err().contains("twice"));
        assert!(run(&["pool", "add", &out.0, &out.0]).is_err());
        assert_eq!(tfstool::pool::members(&out.0).unwrap().len(), 2, "nothing named after a refusal");
        // Commit A alone (as if commit B was cut): the group EMPTY, its
        // images named in the pool file.
        let total = {
            let mut v = open(&out.0).unwrap();
            let total = v.superblock().total_blocks;
            let devices: Vec<FileDevice> = images[2..].iter().map(|i| FileDevice::member(OpenOptions::new().read(true).write(true).open(&i.0).unwrap()).unwrap()).collect();
            v.pool_change(|d| d.pool().unwrap().add(devices, &[[7; 16], [8; 16]], 1, 2, 64).map(|_| ())).unwrap();
            total
        };
        let mut all = tfstool::pool::members(&out.0).unwrap();
        all.extend(images[2..].iter().map(|i| i.0.clone()));
        tfstool::pool::rename(&out.0, &all).unwrap();
        assert!(status_text(&out.0).contains("EMPTY"), "{}", status_text(&out.0));
        assert_eq!(open(&out.0).unwrap().superblock().total_blocks, total);
        // The same command finishes it.
        must(&["pool", "add", &out.0, "--mirror", &images[2].0, &images[3].0]);
        assert_eq!(open(&out.0).unwrap().superblock().total_blocks, total + 1200 - 256);
        assert!(!status_text(&out.0).contains("EMPTY"));
        assert_eq!(tfstool::pool::members(&out.0).unwrap().len(), 4);
        assert_eq!(run(&["fsck", &out.0]).unwrap(), ExitCode::SUCCESS);
    }

    #[test]
    fn pool_files_parse_as_the_design_writes_them() {
        assert_eq!(tfstool::pool::members("pool:a.img,b.img"), Some(vec!["a.img".to_string(), "b.img".to_string()]));
        assert_eq!(tfstool::pool::members("plain.img"), None);
        let shape = tfstool::pool::parse_shape(&["--mirror", "a", "b", "--mirror", "c", "d", "--unit", "8", "--blocks", "99"]).unwrap();
        assert_eq!(shape, tfstool::pool::Shape { columns: vec![vec!["a".into(), "b".into()], vec!["c".into(), "d".into()]], unit: 8, most: Some(99) });
        assert!(tfstool::pool::parse_shape(&["--mirror", "a", "b", "--mirror", "c"]).is_err());
        assert!(tfstool::pool::parse_shape(&[]).is_err());
    }
}

/// A user slot change committed: twice when the first commit only caught
/// the other superblock up (`Sealed::user_slots_pending`: a new slot
/// block goes only where neither superblock names one).
fn commit_slots(v: &mut Volume<Disk>) -> Result<(), String> {
    for _ in 0..2 {
        v.commit_superblock().map_err(|e| e.to_string())?;
        if !v.device_mut().sealed().is_some_and(|s| s.user_slots_pending()) {
            return Ok(());
        }
    }
    Err("a user slot change still not written after two commits".into())
}
