//! Pools on the host (fs-pool-1, docs/design/taajfs-pools.md part 4):
//! a pool written `pool:a.img,b.img,...` wherever the tool takes an
//! image - or the name of a pool file, a line of that text, which
//! `mkpool` writes - its members found by their labels, in any order;
//! and `mkpool`, which makes one on images that exist (sparse files of
//! the sizes wanted).

use std::fs::{self, OpenOptions};

use taajfs::pool::{self, Options, Pool};

use crate::device::FileDevice;
use crate::random;
use crate::repro;

/// What a pool file's text, and a pool given in place of an image,
/// begin with.
pub const PREFIX: &str = "pool:";

/// The member images `image` names, if it is a pool: `pool:a,b,...`
/// itself (names as given, from the current directory), or a file
/// holding that text (a relative name from the pool file's directory, so
/// that it means the same from anywhere; `mkpool` writes full ones). An
/// image of a volume never begins so: its first block is a superblock or
/// a partition table.
pub fn members(image: &str) -> Option<Vec<String>> {
    let (text, base) = match image.strip_prefix(PREFIX) {
        Some(list) => (list.to_string(), None),
        None => {
            let mut head = [0u8; PREFIX.len()];
            let mut file = fs::File::open(image).ok()?;
            std::io::Read::read_exact(&mut file, &mut head).ok()?;
            if head != PREFIX.as_bytes() {
                return None;
            }
            let text = fs::read_to_string(image).ok()?;
            (text.trim_end().strip_prefix(PREFIX)?.to_string(), std::path::Path::new(image).parent().map(std::path::Path::to_path_buf))
        }
    };
    let name = |name: &str| match &base {
        Some(dir) if std::path::Path::new(name).is_relative() => dir.join(name).to_string_lossy().into_owned(),
        _ => name.to_string(),
    };
    Some(text.split(',').filter(|n| !n.is_empty()).map(name).collect())
}

thread_local! {
    /// While `mkpool` makes a pool in the reproducible mode: the seed of
    /// its first epoch's id (repro-2). Only then: an epoch begun later,
    /// in another run - a degraded mount of each half of a mirror, say -
    /// must differ from every other, or a split brain would pass for one
    /// world (part 2, step 5).
    static FIXED_EPOCH: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// Random bytes for a new epoch's id: the system's, or while a pool is
/// made in the reproducible mode, its seed's digest.
fn epoch_random(out: &mut [u8]) {
    if let Some(seed) = FIXED_EPOCH.with(|fixed| fixed.borrow().clone()) {
        let id = repro::volume_id_from_seed(&seed);
        for (byte, from) in out.iter_mut().zip(id.iter().cycle()) {
            *byte = *from;
        }
        return;
    }
    random::fill(out).expect("the system's random bytes");
}

thread_local! {
    /// `--force` (fs-pool-1, phase 3): a new image that holds something
    /// else - a volume, another pool's member, a partition table - is
    /// written over. Never on its own.
    static FORCE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether images that hold something else may be written over, this run.
pub fn set_force(force: bool) {
    FORCE.with(|f| f.set(force));
}

pub fn force() -> bool {
    FORCE.with(|f| f.get())
}

/// The options a pool is assembled or made with.
pub fn options(degraded: bool) -> Options {
    Options { degraded, pool: None, random: epoch_random, overwrite: force() }
}

/// The pool on the member images `names`, assembled (part 2's mount,
/// steps 1 and 2): opened for writing unless `read_only`.
pub fn assemble(names: &[String], read_only: bool, degraded: bool) -> Result<Pool<FileDevice>, String> {
    if names.is_empty() {
        return Err(String::from("a pool names its member images: pool:a.img,b.img"));
    }
    let mut devices = Vec::with_capacity(names.len());
    for name in names {
        let file = OpenOptions::new().read(true).write(!read_only).open(name).map_err(|e| format!("cannot open {name}: {e}"))?;
        devices.push(FileDevice::member(file).map_err(|e| format!("cannot read {name}: {e}"))?);
    }
    Pool::assemble(devices, options(degraded)).map_err(|e| format!("pool: {e}"))
}

/// The shape `mkpool` is asked for: K columns of n sides, each column's
/// images.
#[derive(Debug, PartialEq, Eq)]
pub struct Shape {
    pub columns: Vec<Vec<String>>,
    pub unit: u32,
    pub most: Option<u64>,
}

/// `mkpool`'s options: `--mirror A B [--mirror C D ...]` (a column each,
/// every one the same number of sides) or `--stripe A B ...` (a column
/// of one side each); `--unit BLOCKS` (64), `--blocks N` (the size at
/// most).
pub fn parse_shape(options: &[&str]) -> Result<Shape, String> {
    let mut columns: Vec<Vec<String>> = Vec::new();
    let (mut unit, mut most) = (pool::UNIT, None);
    let mut striped = false;
    let mut at = 0;
    let number = |what: &str, text: &str| text.parse::<u64>().map_err(|_| format!("mkpool: {what} '{text}' is not a number"));
    while at < options.len() {
        match options[at] {
            "--mirror" | "--stripe" => {
                let images: Vec<String> = options[at + 1..].iter().take_while(|o| !o.starts_with("--")).map(|o| o.to_string()).collect();
                if options[at] == "--stripe" {
                    if striped || !columns.is_empty() || images.len() < 2 {
                        return Err(String::from("mkpool: one --stripe of two or more images, and no --mirror with it"));
                    }
                    striped = true;
                    columns.extend(images.iter().map(|image| vec![image.clone()]));
                } else {
                    if striped || images.len() < 2 {
                        return Err(String::from("mkpool: each --mirror names two or more images, and no --stripe with it"));
                    }
                    columns.push(images.clone());
                }
                at += 1 + images.len();
            }
            "--unit" if at + 1 < options.len() => {
                unit = u32::try_from(number("--unit", options[at + 1])?).map_err(|_| String::from("mkpool: --unit is at most 4096"))?;
                at += 2;
            }
            "--blocks" if at + 1 < options.len() => {
                most = Some(number("--blocks", options[at + 1])?);
                at += 2;
            }
            other => return Err(format!("mkpool: not an option: {other}")),
        }
    }
    if columns.is_empty() {
        return Err(String::from("mkpool: --mirror A B or --stripe A B is needed"));
    }
    if columns.iter().any(|c| c.len() != columns[0].len()) {
        return Err(String::from("mkpool: every --mirror names the same number of images"));
    }
    let mut all: Vec<&String> = columns.iter().flatten().collect();
    all.sort();
    if all.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(String::from("mkpool: an image named twice"));
    }
    Ok(Shape { columns, unit, most })
}

/// A pool made on the images `shape` names (which must exist: their
/// lengths are the members' sizes), its volume made on it, and the pool
/// file `out` written naming them. What the pool is, in words.
pub fn mkpool(out: &str, shape: &Shape, pool_id: [u8; 16], reproducible: bool) -> Result<String, String> {
    let names: Vec<&String> = shape.columns.iter().flatten().collect();
    // One file named twice (`a.img` and `./a.img`), or the pool file one
    // of the members: refused before anything is written.
    let mut seen = Vec::with_capacity(names.len() + 1);
    for name in &names {
        seen.push(fs::canonicalize(name.as_str()).map_err(|e| format!("mkpool: cannot open {name} (make it first, sparse: truncate -s SIZE {name}): {e}"))?);
    }
    if seen.iter().enumerate().any(|(n, path)| seen[..n].contains(path)) {
        return Err(String::from("mkpool: one image named twice"));
    }
    let mut full = Vec::with_capacity(seen.len());
    for path in &seen {
        match path.to_str() {
            Some(text) if !text.contains([',', '\n', '\r']) => full.push(text.to_string()),
            _ => return Err(format!("mkpool: {} cannot go in a pool file (a comma, a line break, or not UTF-8 in its name)", path.display())),
        }
    }
    let out_path = std::path::Path::new(out);
    let out_dir = match out_path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => std::path::Path::new("."),
    };
    let out_full = fs::canonicalize(out_dir).map_err(|e| format!("mkpool: cannot write {out}: {e}"))?.join(out_path.file_name().ok_or_else(|| format!("mkpool: {out} is not a file name"))?);
    if seen.contains(&out_full) || fs::canonicalize(out).is_ok_and(|full| seen.contains(&full)) {
        return Err(format!("mkpool: {out} is one of the members"));
    }
    let columns = u16::try_from(shape.columns.len()).map_err(|_| String::from("mkpool: too many columns"))?;
    let sides = u16::try_from(shape.columns[0].len()).map_err(|_| String::from("mkpool: too many sides"))?;
    let mut devices = Vec::with_capacity(names.len());
    let mut ids = Vec::with_capacity(names.len());
    for (place, name) in names.iter().enumerate() {
        let file = OpenOptions::new().read(true).write(true).open(name.as_str()).map_err(|e| format!("mkpool: cannot open {name}: {e}"))?;
        devices.push(FileDevice::member(file).map_err(|e| format!("mkpool: cannot read {name}: {e}"))?);
        ids.push(if reproducible {
            // Its place too: two images of one name in two directories
            // are two members.
            repro::volume_id_from_seed(&format!("member {place} {}", repro::seed_of_image(name)))
        } else {
            let mut id = [0u8; 16];
            random::fill(&mut id).map_err(|e| format!("mkpool: no random bytes for a member id: {e}"))?;
            id
        });
    }
    let mut pool = Pool::create(devices, columns, sides, shape.unit, shape.most, pool_id, &ids, options(false)).map_err(|e| format!("mkpool: {e}"))?;
    let total = pool.total();
    if reproducible {
        FIXED_EPOCH.with(|fixed| *fixed.borrow_mut() = Some(format!("epoch {}", repro::seed_of_image(out))));
    }
    let made = taajfs::format_pool(&mut pool, total, pool_id);
    FIXED_EPOCH.with(|fixed| *fixed.borrow_mut() = None);
    made.map_err(|e| format!("mkpool: {e}"))?;
    // The members' full names: the file means the same from any directory.
    let text = format!("{PREFIX}{}\n", full.join(","));
    fs::write(out, text).map_err(|e| format!("mkpool: cannot write {out}: {e}"))?;
    Ok(pool.status())
}

// ---- managing a pool (fs-pool-1, phase 2b) ---------------------------------

/// The pool and member ids the newest valid slot of image `name` names,
/// if it holds a pool's slot.
pub fn label_of(name: &str) -> Option<([u8; 16], [u8; 16])> {
    let file = fs::File::open(name).ok()?;
    let mut device = FileDevice::member(file).ok()?;
    let mut newest: Option<(u64, [u8; 16], [u8; 16])> = None;
    for number in [crate::format::SUPER_A, crate::format::SUPER_B] {
        let mut block = crate::format::empty_block();
        if taajfs::BlockDevice::read_block(&mut device, number, &mut block).is_err() {
            continue;
        }
        if let Some((sb, label)) = pool::parse_slot(&block) {
            if newest.is_none_or(|(g, _, _)| sb.generation > g) {
                newest = Some((sb.generation, label.pool, label.member));
            }
        }
    }
    newest.map(|(_, pool, member)| (pool, member))
}

/// An id from 32 hex digits, dashes anywhere among them allowed.
pub fn parse_id(text: &str) -> Option<[u8; 16]> {
    let digits: Vec<u8> = text.bytes().filter(|&b| b != b'-').collect();
    if digits.len() != 32 {
        return None;
    }
    let mut id = [0u8; 16];
    for (n, pair) in digits.chunks(2).enumerate() {
        id[n] = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(id)
}

/// The member `text` names: its id in hex (`pool status` shows it), or
/// the name of its image.
pub fn member_named(text: &str, pool_id: &[u8; 16]) -> Result<[u8; 16], String> {
    if let Some(id) = parse_id(text) {
        return Ok(id);
    }
    match label_of(text) {
        Some((pool, member)) if &pool == pool_id => Ok(member),
        Some(_) => Err(format!("pool: {text} is a member of another pool")),
        None => Err(format!("pool: {text} is neither a member's id (32 hex digits) nor an image holding a slot of the pool")),
    }
}

/// A new member's id: random, or in the reproducible mode its image's
/// seed's digest.
pub fn new_member_id(name: &str, reproducible: bool) -> Result<[u8; 16], String> {
    if reproducible {
        return Ok(repro::volume_id_from_seed(&format!("member {}", repro::seed_of_image(name))));
    }
    let mut id = [0u8; 16];
    random::fill(&mut id).map_err(|e| format!("pool: no random bytes for a member id: {e}"))?;
    Ok(id)
}

/// Image `name`, which exists (its length the device's size), opened to
/// be a new member: refused if it is one of `members` already.
pub fn open_new(name: &str, members: &[String]) -> Result<FileDevice, String> {
    let full = fs::canonicalize(name).map_err(|e| format!("pool: cannot open {name} (make it first, sparse: truncate -s SIZE {name}): {e}"))?;
    if members.iter().any(|m| fs::canonicalize(m).is_ok_and(|other| other == full)) {
        return Err(format!("pool: {name} is one of the pool's images already"));
    }
    let file = OpenOptions::new().read(true).write(true).open(name).map_err(|e| format!("pool: cannot open {name}: {e}"))?;
    FileDevice::member(file).map_err(|e| format!("pool: cannot read {name}: {e}"))
}

/// The images of `names` that hold a slot of pool `pool_id`, or cannot
/// be opened (a member away, still named) - the others were removed from
/// it (their slots cleared), or never got one - each named in full.
pub fn still_members(names: &[String], pool_id: &[u8; 16]) -> Vec<String> {
    names
        .iter()
        .filter(|name| fs::File::open(name).is_err() || label_of(name).is_some_and(|(pool, _)| &pool == pool_id))
        .map(|name| fs::canonicalize(name).map_or_else(|_| name.clone(), |full| full.to_string_lossy().into_owned()))
        .collect()
}

/// The pool `image` names, now on `names`: its pool file written again
/// (a relative name kept relative to the file is not needed: full ones),
/// or for a `pool:` list given on the command line, the list to use from
/// now on. What to tell.
pub fn rename(image: &str, names: &[String]) -> Result<String, String> {
    let mut full = Vec::with_capacity(names.len());
    for name in names {
        let path = fs::canonicalize(name).map_or_else(|_| name.clone(), |p| p.to_string_lossy().into_owned());
        if path.contains([',', '\n', '\r']) {
            return Err(format!("pool: {path} cannot go in a pool file (a comma or a line break in its name)"));
        }
        full.push(path);
    }
    let text = format!("{PREFIX}{}", full.join(","));
    if image.starts_with(PREFIX) {
        return Ok(format!("pool: give it as {text} from now on"));
    }
    // Whole or not at all, and on the disk before the device commit that
    // needs it: a file beside it, flushed, renamed over it.
    let temporary = format!("{image}.new");
    let written = (|| {
        let mut file = fs::File::create(&temporary)?;
        std::io::Write::write_all(&mut file, format!("{text}\n").as_bytes())?;
        file.sync_all()?;
        fs::rename(&temporary, image)?;
        match std::path::Path::new(image).parent().filter(|d| !d.as_os_str().is_empty()) {
            Some(dir) => fs::File::open(dir)?.sync_all(),
            None => fs::File::open(".")?.sync_all(),
        }
    })();
    written.map_err(|e| format!("pool: cannot write {image}: {e}"))?;
    Ok(format!("pool: {image} names {} images", full.len()))
}
