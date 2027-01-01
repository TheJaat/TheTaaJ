//! fs_attr.h, fs_index.h and fs_query.h: attributes with their types,
//! indexes and queries from C (TheTaaJ J112, J113), after Haiku's calls
//! of the same names.
//!
//! Where Haiku names a volume by its device number, these take a path:
//! the directory a query is asked of (only what is under it is found,
//! as the file protocol's QUERY), or any path on the volume whose
//! indexes are meant. TheTaaJ has no device numbers a program could
//! give.
//!
//! A query is a DIR, as Haiku's: fs_read_query and readdir read it
//! alike, each name the path of a match from the directory asked (cut
//! at 255 bytes in d_name; get_path_for_dirent gives it whole, from the
//! root). A live one (B_LIVE_QUERY) reads the matches of when it was
//! opened the same way, then tells each change with
//! fs_read_query_update - where Haiku sends messages to a port.
//!
//! fs_read_attr and fs_write_attr keep a value's type, which setxattr
//! (sys/xattr.h) cannot say: what an index is of. A value is kept whole;
//! `pos` reads from inside it, and writes into a copy of it.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::{c_char, c_int, c_void};
use core::ptr;

use taaj::files::{valid_attribute_value, FileError, LiveEvent, Status, ATTRIBUTE_SENT_MAX};

use crate::at::AT_FDCWD;
use crate::descriptors::{fail, reason, text, with};
use crate::errno::{EFAULT, EINVAL, ENODATA, ERANGE, ETIMEDOUT};
use crate::status::{fail_null, Dir, Dirent, DT_REG};
use crate::xattr::{attribute_name, refused, Target};

/// fs_query.h's flag: the query stays open (J113).
pub const B_LIVE_QUERY: u32 = 1;

/// fs_query.h's update opcodes: Haiku's node monitor's two, and what
/// TheTaaJ says besides.
pub const B_ENTRY_CREATED: i32 = 1;
pub const B_ENTRY_REMOVED: i32 = 2;
pub const B_QUERY_OVERFLOWED: i32 = 100;
pub const B_QUERY_ENDED: i32 = 101;

/// fs_query.h's `struct query_update`.
#[repr(C)]
pub struct QueryUpdate {
    opcode: i32,
    path: [c_char; 4096],
}

/// fs_attr.h's `struct attr_info`.
#[repr(C)]
pub struct AttrInfo {
    kind: u32,
    size: i64,
}

/// fs_index.h's `struct index_info`.
#[repr(C)]
pub struct IndexInfo {
    kind: u32,
}

/// How long a live query's first answer may take to come, in ticks
/// (100 a second): as the client's own patience.
const FIRST_ANSWER: u64 = 1000;

/// `path`, placed in the namespace: the files to ask, the name to give
/// them, and the path from the root a DIR of it reads as.
///
/// # Safety
/// `path` must be null or a string ending in a zero byte.
unsafe fn placed(path: *const c_char) -> Result<(alloc::sync::Arc<taaj::files::Files>, String, String), c_int> {
    // SAFETY: the caller's promise.
    let name = unsafe { text(path) }?;
    let place = with(|state| crate::at::place(state, AT_FDCWD, name))?;
    let shown = format!("/{}", place.shown.trim_matches('/'));
    Ok((place.files, place.name, shown))
}

/// A query's text from C: EINVAL if it is not UTF-8.
///
/// # Safety
/// `query` must be null or a string ending in a zero byte.
unsafe fn query_text<'a>(query: *const c_char) -> Result<&'a str, c_int> {
    if query.is_null() {
        return Err(EFAULT);
    }
    // SAFETY: not null, and the caller's promise.
    unsafe { core::ffi::CStr::from_ptr(query) }.to_str().map_err(|_| EINVAL)
}

/// Copies `text` into `out` (`length` bytes) with a zero after it, or
/// ERANGE.
///
/// # Safety
/// `out` must hold `length` bytes.
unsafe fn give_text(text: &str, out: *mut c_char, length: usize) -> Result<(), c_int> {
    if out.is_null() {
        return Err(EFAULT);
    }
    if text.len() >= length {
        return Err(ERANGE);
    }
    // SAFETY: the caller's promise: `length` bytes, and this is fewer.
    unsafe {
        ptr::copy_nonoverlapping(text.as_ptr(), out.cast::<u8>(), text.len());
        *out.add(text.len()) = 0;
    }
    Ok(())
}

// ---- fs_attr.h ----

/// `fs_read_attr(fd, attribute, type, pos, buffer, length)`: up to
/// `length` bytes of the attribute's value from `pos`; how many. `type`
/// is not looked at, as on Haiku (fs_stat_attr says it).
///
/// # Safety
/// `attribute` a string; `buffer` `length` bytes.
#[no_mangle]
pub unsafe extern "C" fn fs_read_attr(fd: c_int, attribute: *const c_char, _kind: u32, pos: i64, buffer: *mut c_void, length: usize) -> isize {
    // SAFETY: the caller's promise.
    let read = unsafe { attribute_name(attribute) }.and_then(|name| {
        let (kind, mut bytes) = Target::fd(fd)?.read(name).map_err(refused)?;
        native_order(kind, &mut bytes);
        let from = usize::try_from(pos).map_err(|_| EINVAL)?.min(bytes.len());
        Ok(bytes[from..].iter().copied().take(length).collect::<Vec<u8>>())
    });
    match read {
        Ok(bytes) if bytes.is_empty() => 0,
        Ok(_) if buffer.is_null() => fail(EFAULT),
        Ok(bytes) => {
            // SAFETY: the caller's promise: `length` bytes, and these are no more.
            unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), buffer.cast::<u8>(), bytes.len()) };
            bytes.len() as isize
        }
        Err(code) => fail(code),
    }
}

/// A number's value (int32, int64, time, double) is little-endian on
/// the disk (taajfs::format's index keys read it so), and the CPU's
/// order in a program's buffer, as Haiku's: turned between the two on a
/// big-endian CPU (s390x, k172-4: an int32 of 5 was an index key of
/// 0x05000000, and queries found the wrong files). The turn is its own
/// inverse; nothing on a little-endian CPU, or for any other type.
fn native_order(kind: u32, value: &mut [u8]) {
    use taaj::files::attribute_type::{DOUBLE, INT32, INT64, TIME};
    if cfg!(target_endian = "big") && matches!(kind, INT32 | INT64 | TIME | DOUBLE) && valid_attribute_value(kind, value.len()) {
        value.reverse();
    }
}

/// `fs_write_attr(fd, attribute, type, pos, buffer, length)`: the
/// attribute is `type` with `length` bytes at `pos` (what was before
/// `pos` kept, if it was of that type; zeros if there was less). How
/// many were written. EINVAL if the value is not one `type` can be (an
/// int32 is four bytes), E2BIG past ATTRIBUTE_SENT_MAX (what a request
/// carries: XATTR_SIZE_MAX).
///
/// # Safety
/// `attribute` a string; `buffer` `length` bytes.
#[no_mangle]
pub unsafe extern "C" fn fs_write_attr(fd: c_int, attribute: *const c_char, kind: u32, pos: i64, buffer: *const c_void, length: usize) -> isize {
    let new: &[u8] = if length == 0 {
        &[]
    } else if buffer.is_null() {
        return fail(EFAULT);
    } else {
        // SAFETY: the caller's promise: `length` bytes there.
        unsafe { core::slice::from_raw_parts(buffer.cast::<u8>(), length) }
    };
    // SAFETY: the caller's promise.
    let written = unsafe { attribute_name(attribute) }.and_then(|name| {
        let target = Target::fd(fd)?;
        let from = usize::try_from(pos).map_err(|_| EINVAL)?;
        let end = from.checked_add(length).ok_or(crate::errno::E2BIG)?;
        if end > ATTRIBUTE_SENT_MAX {
            return Err(crate::errno::E2BIG);
        }
        let mut value = if from == 0 {
            Vec::new()
        } else {
            match target.read(name) {
                Ok((had, mut bytes)) if had == kind => {
                    native_order(kind, &mut bytes);
                    bytes
                }
                Ok(_) | Err(FileError::Refused(Status::NoAttribute)) => Vec::new(),
                Err(error) => return Err(refused(error)),
            }
        };
        value.resize(value.len().max(end), 0);
        value[from..end].copy_from_slice(new);
        if !valid_attribute_value(kind, value.len()) {
            return Err(EINVAL);
        }
        native_order(kind, &mut value);
        target.write(name, kind, &value).map_err(refused)
    });
    match written {
        Ok(()) => length as isize,
        Err(code) => fail(code),
    }
}

/// `fs_remove_attr(fd, attribute)`: 0, or -1 with ENOENT if it has none
/// of that name (Haiku's B_ENTRY_NOT_FOUND).
///
/// # Safety
/// `attribute` a string.
#[no_mangle]
pub unsafe extern "C" fn fs_remove_attr(fd: c_int, attribute: *const c_char) -> c_int {
    // SAFETY: the caller's promise.
    let removed = unsafe { attribute_name(attribute) }.and_then(|name| match Target::fd(fd)?.remove(name) {
        Err(FileError::Refused(Status::NoAttribute)) => Err(crate::errno::ENOENT),
        done => done.map_err(refused),
    });
    match removed {
        Ok(()) => 0,
        Err(code) => fail(code),
    }
}

/// `fs_stat_attr(fd, attribute, info)`: the attribute's type and size.
///
/// # Safety
/// `attribute` a string; `info` an attr_info.
#[no_mangle]
pub unsafe extern "C" fn fs_stat_attr(fd: c_int, attribute: *const c_char, info: *mut AttrInfo) -> c_int {
    if info.is_null() {
        return fail(EFAULT);
    }
    // SAFETY: the caller's promise.
    let read = unsafe { attribute_name(attribute) }.and_then(|name| match Target::fd(fd)?.read(name) {
        Err(FileError::Refused(Status::NoAttribute)) => Err(crate::errno::ENOENT),
        done => done.map_err(refused),
    });
    match read {
        Ok((kind, bytes)) => {
            // SAFETY: the caller's promise.
            unsafe { *info = AttrInfo { kind, size: bytes.len() as i64 } };
            0
        }
        Err(code) => fail(code),
    }
}

/// The DIR of a file's attributes' names.
fn attr_dir(target: Result<Target, c_int>, shown: String) -> *mut Dir {
    match target.and_then(|target| target.names().map_err(refused)) {
        Ok(names) => Dir::listing(shown, names.into_iter().map(|name| (name, DT_REG)).collect(), None),
        Err(code) => fail_null(code),
    }
}

/// `fs_open_attr_dir(path)`: a DIR of the attributes' names of the file
/// at `path` (followed if it is a link), read with fs_read_attr_dir.
///
/// # Safety
/// `path` must be null or a string ending in a zero byte.
#[no_mangle]
pub unsafe extern "C" fn fs_open_attr_dir(path: *const c_char) -> *mut Dir {
    // SAFETY: the caller's promise.
    let target = unsafe { Target::path(path, false) }.and_then(|target| target.ok_or(ENODATA));
    attr_dir(target, String::from("/"))
}

/// `fs_fopen_attr_dir(fd)`: as fs_open_attr_dir, of an open file.
#[no_mangle]
pub extern "C" fn fs_fopen_attr_dir(fd: c_int) -> *mut Dir {
    attr_dir(Target::fd(fd), String::from("/"))
}

/// `fs_read_attr_dir(dir)`: the next name, or null at the end.
///
/// # Safety
/// `dir` must come from fs_open_attr_dir or fs_fopen_attr_dir.
#[no_mangle]
pub unsafe extern "C" fn fs_read_attr_dir(dir: *mut Dir) -> *mut Dirent {
    // SAFETY: the caller's promise.
    unsafe { crate::status::readdir(dir) }
}

/// `fs_rewind_attr_dir(dir)`: from the first name again.
///
/// # Safety
/// `dir` must come from fs_open_attr_dir or fs_fopen_attr_dir.
#[no_mangle]
pub unsafe extern "C" fn fs_rewind_attr_dir(dir: *mut Dir) {
    // SAFETY: the caller's promise.
    unsafe { crate::status::rewinddir(dir) }
}

/// `fs_close_attr_dir(dir)`.
///
/// # Safety
/// `dir` must come from fs_open_attr_dir or fs_fopen_attr_dir, once.
#[no_mangle]
pub unsafe extern "C" fn fs_close_attr_dir(dir: *mut Dir) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { crate::status::closedir(dir) }
}

// ---- fs_index.h ----

/// `fs_create_index(path, name, type, flags)`: indexes the attribute
/// `name` of `type` on the volume `path` is on. EEXIST if it is;
/// EINVAL for a type that has no order (raw); ENOTSUP where the files
/// keep no indexes (/tmp). `flags` must be 0.
///
/// # Safety
/// `path` and `name` strings.
#[no_mangle]
pub unsafe extern "C" fn fs_create_index(path: *const c_char, name: *const c_char, kind: u32, flags: u32) -> c_int {
    if flags != 0 {
        return fail(EINVAL);
    }
    // SAFETY: the caller's promise.
    let made = unsafe { placed(path) }.and_then(|(files, at, _)| {
        // SAFETY: the caller's promise.
        let name = unsafe { attribute_name(name) }?;
        files.make_index(&at, name, kind).map_err(index_refused)
    });
    match made {
        Ok(()) => 0,
        Err(code) => fail(code),
    }
}

/// What an index request's refusal is, as errno: no index of the name
/// is ENOENT, a type that cannot be indexed EINVAL.
fn index_refused(error: FileError) -> c_int {
    match error {
        FileError::Refused(Status::NoAttribute) => crate::errno::ENOENT,
        FileError::Refused(Status::BadRequest | Status::BadName) => EINVAL,
        error => refused(error),
    }
}

/// `fs_remove_index(path, name)`: ENOENT if there is none.
///
/// # Safety
/// `path` and `name` strings.
#[no_mangle]
pub unsafe extern "C" fn fs_remove_index(path: *const c_char, name: *const c_char) -> c_int {
    // SAFETY: the caller's promise.
    let removed = unsafe { placed(path) }.and_then(|(files, at, _)| {
        // SAFETY: the caller's promise.
        let name = unsafe { attribute_name(name) }?;
        files.remove_index(&at, name).map_err(index_refused)
    });
    match removed {
        Ok(()) => 0,
        Err(code) => fail(code),
    }
}

/// `fs_stat_index(path, name, info)`: the type the index of `name`
/// holds; ENOENT if there is none.
///
/// # Safety
/// `path` and `name` strings; `info` an index_info.
#[no_mangle]
pub unsafe extern "C" fn fs_stat_index(path: *const c_char, name: *const c_char, info: *mut IndexInfo) -> c_int {
    if info.is_null() {
        return fail(EFAULT);
    }
    // SAFETY: the caller's promise.
    let found = unsafe { placed(path) }.and_then(|(files, at, _)| {
        // SAFETY: the caller's promise.
        let name = unsafe { attribute_name(name) }?;
        let indexes = files.indexes(&at).map_err(index_refused)?;
        indexes.into_iter().find(|(n, _)| n == name).map(|(_, kind)| kind).ok_or(crate::errno::ENOENT)
    });
    match found {
        Ok(kind) => {
            // SAFETY: the caller's promise.
            unsafe { *info = IndexInfo { kind } };
            0
        }
        Err(code) => fail(code),
    }
}

/// `fs_open_index_dir(path)`: a DIR of the names of the indexes on the
/// volume `path` is on, read with fs_read_index_dir.
///
/// # Safety
/// `path` must be null or a string ending in a zero byte.
#[no_mangle]
pub unsafe extern "C" fn fs_open_index_dir(path: *const c_char) -> *mut Dir {
    // SAFETY: the caller's promise.
    let listed = unsafe { placed(path) }.and_then(|(files, at, shown)| Ok((files.indexes(&at).map_err(index_refused)?, shown)));
    match listed {
        Ok((indexes, shown)) => Dir::listing(shown, indexes.into_iter().map(|(name, _)| (name, DT_REG)).collect(), None),
        Err(code) => fail_null(code),
    }
}

/// `fs_read_index_dir(dir)`: the next index's name, or null at the end.
///
/// # Safety
/// `dir` must come from fs_open_index_dir.
#[no_mangle]
pub unsafe extern "C" fn fs_read_index_dir(dir: *mut Dir) -> *mut Dirent {
    // SAFETY: the caller's promise.
    unsafe { crate::status::readdir(dir) }
}

/// `fs_rewind_index_dir(dir)`.
///
/// # Safety
/// `dir` must come from fs_open_index_dir.
#[no_mangle]
pub unsafe extern "C" fn fs_rewind_index_dir(dir: *mut Dir) {
    // SAFETY: the caller's promise.
    unsafe { crate::status::rewinddir(dir) }
}

/// `fs_close_index_dir(dir)`.
///
/// # Safety
/// `dir` must come from fs_open_index_dir, once.
#[no_mangle]
pub unsafe extern "C" fn fs_close_index_dir(dir: *mut Dir) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { crate::status::closedir(dir) }
}

// ---- fs_query.h ----

/// `fs_open_query(directory, query, flags)`: the files under
/// `directory` that match `query` (`rating > 3 && MAIL:from == "a*"`), a
/// DIR whose names are their paths from it. With B_LIVE_QUERY it stays
/// open: fs_read_query_update tells what changes. EINVAL if it is not a
/// query; ENOTSUP if no index answers it, or the files keep none;
/// ENOTDIR if `directory` is a file.
///
/// # Safety
/// `directory` and `query` strings.
#[no_mangle]
pub unsafe extern "C" fn fs_open_query(directory: *const c_char, query: *const c_char, flags: u32) -> *mut Dir {
    if flags & !B_LIVE_QUERY != 0 {
        return fail_null(EINVAL);
    }
    // SAFETY: the caller's promise.
    let opened = unsafe { placed(directory) }.and_then(|(files, at, shown)| {
        // SAFETY: the caller's promise.
        let query = unsafe { query_text(query) }?;
        if flags & B_LIVE_QUERY == 0 {
            let found = files.query(&at, query).map_err(reason)?;
            return Ok((shown, found, None));
        }
        // Live: the matches of now, as the service sends them first,
        // up to CURRENT; what comes after is change.
        let live = files.live_query(&at, query).map_err(reason)?;
        let mut found = Vec::new();
        loop {
            match live.next(FIRST_ANSWER) {
                Some(LiveEvent::Entered(path)) => found.push(path),
                Some(LiveEvent::Current) => break,
                Some(LiveEvent::Left(path)) => found.retain(|p| *p != path),
                // Never before Current, nor asked for (live_query, not
                // live_query_moves): kept true all the same.
                Some(LiveEvent::Moved(from, to)) => {
                    found.retain(|p| *p != from);
                    found.push(to);
                }
                Some(LiveEvent::Overflowed | LiveEvent::Ended) => return Err(crate::errno::EIO),
                None => return Err(ETIMEDOUT),
            }
        }
        found.sort();
        Ok((shown, found, Some(live)))
    });
    match opened {
        Ok((shown, found, live)) => Dir::listing(shown, found.into_iter().map(|path| (path, DT_REG)).collect(), live),
        Err(code) => fail_null(code),
    }
}

/// `fs_read_query(query)`: the next match, or null at the end (of the
/// first answer, for a live query).
///
/// # Safety
/// `query` must come from fs_open_query.
#[no_mangle]
pub unsafe extern "C" fn fs_read_query(query: *mut Dir) -> *mut Dirent {
    // SAFETY: the caller's promise.
    unsafe { crate::status::readdir(query) }
}

/// `fs_close_query(query)`: done with it (a live one too: the service
/// lets it go).
///
/// # Safety
/// `query` must come from fs_open_query, once.
#[no_mangle]
pub unsafe extern "C" fn fs_close_query(query: *mut Dir) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { crate::status::closedir(query) }
}

/// `get_path_for_dirent(entry, buffer, length)`: the whole path, from
/// the root, of what `entry` names - an entry fs_read_query (or
/// readdir on a query) just gave, which d_name holds only 255 bytes of.
/// ERANGE if it does not fit in `length`.
///
/// # Safety
/// `entry` must be the last one read from a DIR still open; `buffer`
/// `length` bytes.
#[no_mangle]
pub unsafe extern "C" fn get_path_for_dirent(entry: *mut Dirent, buffer: *mut c_char, length: usize) -> c_int {
    if entry.is_null() {
        return fail(EFAULT);
    }
    // SAFETY: the caller's promise: the entry is a DIR's own, so the DIR
    // is where it sits, at the offset of `entry` in it.
    let dir = unsafe { &*entry.cast::<u8>().sub(core::mem::offset_of!(Dir, entry)).cast::<Dir>() };
    let Some((name, _)) = dir.next.checked_sub(1).and_then(|at| dir.entries.get(at)) else {
        return fail(EINVAL);
    };
    let whole = if dir.path == "/" { format!("/{name}") } else { format!("{}/{name}", dir.path) };
    // SAFETY: the caller's promise.
    match unsafe { give_text(&whole, buffer, length) } {
        Ok(()) => 0,
        Err(code) => fail(code),
    }
}

/// `fs_read_query_update(query, update, timeout)`: the next change to a
/// live query - B_ENTRY_CREATED and the path of a file that now
/// matches, B_ENTRY_REMOVED and one that no longer does, B_QUERY_
/// OVERFLOWED when changes were lost (ask again), B_QUERY_ENDED when it
/// cannot be answered any more (its index or directory went). 1 if one
/// came, 0 if none within `timeout` milliseconds (-1: wait for one),
/// -1 with errno: EINVAL if the query is not live.
///
/// # Safety
/// `query` must come from fs_open_query; `update` a query_update.
#[no_mangle]
pub unsafe extern "C" fn fs_read_query_update(query: *mut Dir, update: *mut QueryUpdate, timeout: c_int) -> c_int {
    if query.is_null() || update.is_null() {
        return fail(EFAULT);
    }
    // SAFETY: the caller's promise.
    let dir = unsafe { &mut *query };
    let Some(live) = dir.live.as_ref() else {
        return fail(EINVAL);
    };
    // Ticks of 10 ms, rounded up; none given: as long as it takes.
    let ticks = if timeout < 0 { u64::MAX } else { (timeout as u64).div_ceil(10) };
    let (opcode, path) = match live.next(ticks) {
        None => return 0,
        Some(LiveEvent::Entered(path)) => (B_ENTRY_CREATED, path),
        Some(LiveEvent::Left(path)) => (B_ENTRY_REMOVED, path),
        Some(LiveEvent::Overflowed) => (B_QUERY_OVERFLOWED, String::new()),
        Some(LiveEvent::Current) => return 0,
        Some(LiveEvent::Ended) => (B_QUERY_ENDED, String::new()),
        // Haiku's live query has no move (B_ENTRY_MOVED is the node
        // monitor's), so fs_open_query asks for none (live_query, not
        // live_query_moves, live-links-1) and none comes. Were one to,
        // one update cannot say two paths: the caller is told to ask
        // the whole query again, as after lost changes.
        Some(LiveEvent::Moved(..)) => (B_QUERY_OVERFLOWED, String::new()),
    };
    // SAFETY: the caller's promise: an update, 4096 bytes of path.
    let update = unsafe { &mut *update };
    update.opcode = opcode;
    let n = path.len().min(update.path.len() - 1);
    for (to, from) in update.path.iter_mut().zip(path.bytes().take(n)) {
        *to = from as c_char;
    }
    update.path[n] = 0;
    1
}
