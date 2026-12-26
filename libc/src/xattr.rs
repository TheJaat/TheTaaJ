//! sys/xattr.h: a file's extended attributes (J111), on the file
//! protocol's ATTRS, ATTR_READ, ATTR_WRITE and ATTR_REMOVE.
//!
//! TaajFS keeps each attribute with a type (taajfs::format::
//! attribute_type); these calls see bytes. A new attribute is of type
//! raw; one there already keeps its type if the new bytes suit it (four
//! for an int32), and is raw otherwise. XATTR_CREATE and XATTR_REPLACE
//! are looked at before the write: two requests, so a program changing
//! the same attribute in between could slip through - the file service
//! has no "only if" for attributes.
//!
//! A symbolic link has no attributes here (TaajFS could keep them; the
//! protocol reaches what a link points to): the l- forms on a link say
//! ENODATA, list none, and refuse to set one with EPERM, as Linux does
//! for user attributes on links.

use alloc::vec::Vec;
use core::ffi::{c_char, c_int, c_void};

use taaj::files::{attribute_type, valid_attribute_value, File, FileError, Files, Kind, Status, ATTRIBUTE_SENT_MAX};

use crate::at::AT_FDCWD;
use crate::descriptors::{fail, reason, text, with, Open};
use crate::errno::{EBADF, EEXIST, EINVAL, ENODATA, ENOSPC, ENOTSUP, EPERM, ERANGE};

pub const XATTR_CREATE: c_int = 1;
pub const XATTR_REPLACE: c_int = 2;

/// What an attribute request's refusal is, as errno: as `reason`, but
/// TooBig is the file's attributes full (ENOSPC, as ext4 says), and the
/// two statuses only attributes have.
pub(crate) fn refused(error: FileError) -> c_int {
    match error {
        FileError::Refused(Status::NoAttribute) => ENODATA,
        FileError::Refused(Status::NotSupported) => ENOTSUP,
        FileError::Refused(Status::TooBig) => ENOSPC,
        FileError::Refused(Status::BadRequest) => EINVAL,
        FileError::Refused(Status::IsDirectory) => EPERM,
        error => reason(error),
    }
}

/// Where the attributes are asked for: a path in the namespace (or from
/// a directory descriptor), or an open file.
pub(crate) enum Target {
    Path { files: alloc::sync::Arc<Files>, name: alloc::string::String },
    Open(crate::descriptors::SharedFile),
}

impl Target {
    /// `path`, placed; `link`: the l- forms, whose answer for a
    /// symbolic link is `Ok(None)`.
    ///
    /// # Safety
    /// `path` must be null or a string ending in a zero byte.
    pub(crate) unsafe fn path(path: *const c_char, link: bool) -> Result<Option<Target>, c_int> {
        // SAFETY: the caller's promise.
        let name = unsafe { text(path) }?;
        let place = with(|state| crate::at::place(state, AT_FDCWD, name))?;
        if link && matches!(place.files.lstat(&place.name), Ok((Kind::Symlink, _))) {
            return Ok(None);
        }
        Ok(Some(Target::Path { files: place.files.clone(), name: place.name.clone() }))
    }

    pub(crate) fn fd(fd: c_int) -> Result<Target, c_int> {
        with(|state| match usize::try_from(fd).ok().and_then(|fd| state.table.get(fd)).and_then(Option::as_ref) {
            Some(Open::File(file)) => Ok(Target::Open(file.clone())),
            Some(_) => Err(ENOTSUP),
            None => Err(EBADF),
        })
    }

    fn on_file<R>(file: &crate::descriptors::SharedFile, f: impl FnOnce(&File) -> R) -> R {
        f(&file.lock().file)
    }

    pub(crate) fn names(&self) -> Result<Vec<alloc::string::String>, FileError> {
        let infos = match self {
            Target::Path { files, name } => files.attributes(name)?,
            Target::Open(file) => Target::on_file(file, |file| file.attributes())?,
        };
        Ok(infos.into_iter().map(|info| info.name).collect())
    }

    pub(crate) fn read(&self, attribute: &str) -> Result<(u32, Vec<u8>), FileError> {
        match self {
            Target::Path { files, name } => files.read_attribute(name, attribute),
            Target::Open(file) => Target::on_file(file, |file| file.read_attribute(attribute)),
        }
    }

    pub(crate) fn write(&self, attribute: &str, kind: u32, value: &[u8]) -> Result<(), FileError> {
        match self {
            Target::Path { files, name } => files.write_attribute(name, attribute, kind, value),
            Target::Open(file) => Target::on_file(file, |file| file.write_attribute(attribute, kind, value)),
        }
    }

    pub(crate) fn remove(&self, attribute: &str) -> Result<(), FileError> {
        match self {
            Target::Path { files, name } => files.remove_attribute(name, attribute),
            Target::Open(file) => Target::on_file(file, |file| file.remove_attribute(attribute)),
        }
    }
}

/// An attribute's name from C: ERANGE past XATTR_NAME_MAX, as Linux.
///
/// # Safety
/// `name` must be null or a string ending in a zero byte.
pub(crate) unsafe fn attribute_name<'a>(name: *const c_char) -> Result<&'a str, c_int> {
    if name.is_null() {
        return Err(crate::errno::EFAULT);
    }
    // SAFETY: not null, and the caller's promise.
    let name = unsafe { core::ffi::CStr::from_ptr(name) }.to_str().map_err(|_| EINVAL)?;
    match name.len() {
        0 => Err(EINVAL),
        1..=255 => Ok(name),
        _ => Err(ERANGE),
    }
}

/// Copies `bytes` out as getxattr and listxattr do: with `size` 0, only
/// how many there are; ERANGE if they do not fit.
///
/// # Safety
/// `out` must hold `size` bytes, or be anything if `size` is 0.
unsafe fn give(bytes: &[u8], out: *mut c_void, size: usize) -> isize {
    if size == 0 {
        return bytes.len() as isize;
    }
    if bytes.len() > size {
        return fail(ERANGE);
    }
    if out.is_null() {
        return fail(crate::errno::EFAULT);
    }
    // SAFETY: the caller's promise: `size` bytes, and these are fewer.
    unsafe { core::ptr::copy_nonoverlapping(bytes.as_ptr(), out.cast::<u8>(), bytes.len()) };
    bytes.len() as isize
}

/// # Safety
/// `name` a string; `value` `size` bytes.
unsafe fn get(target: Result<Option<Target>, c_int>, name: *const c_char, value: *mut c_void, size: usize) -> isize {
    // SAFETY: the caller's promise.
    let attribute = match unsafe { attribute_name(name) } {
        Ok(name) => name,
        Err(code) => return fail(code),
    };
    let target = match target {
        Ok(Some(target)) => target,
        Ok(None) => return fail(ENODATA),
        Err(code) => return fail(code),
    };
    match target.read(attribute) {
        // SAFETY: the caller's promise.
        Ok((_, bytes)) => unsafe { give(&bytes, value, size) },
        Err(error) => fail(refused(error)),
    }
}

/// # Safety
/// `name` a string; `value` `size` bytes.
unsafe fn set(target: Result<Option<Target>, c_int>, name: *const c_char, value: *const c_void, size: usize, flags: c_int) -> c_int {
    // SAFETY: the caller's promise.
    let attribute = match unsafe { attribute_name(name) } {
        Ok(name) => name,
        Err(code) => return fail(code),
    };
    if flags & !(XATTR_CREATE | XATTR_REPLACE) != 0 || flags == XATTR_CREATE | XATTR_REPLACE {
        return fail(EINVAL);
    }
    // What one request carries (XATTR_SIZE_MAX): TaajFS keeps longer
    // values (version 24), but the file protocol does not send them yet.
    if size > ATTRIBUTE_SENT_MAX {
        return fail(crate::errno::E2BIG);
    }
    let bytes: &[u8] = if size == 0 {
        &[]
    } else if value.is_null() {
        return fail(crate::errno::EFAULT);
    } else {
        // SAFETY: the caller's promise: `size` bytes there.
        unsafe { core::slice::from_raw_parts(value.cast::<u8>(), size) }
    };
    let target = match target {
        Ok(Some(target)) => target,
        Ok(None) => return fail(EPERM),
        Err(code) => return fail(code),
    };
    // The type it has, kept if the value fits it. A file's channel opened
    // to write only (O_WRONLY: the file service refuses it the
    // attributes, NotPermitted - they are user data, k275-chooser-1)
    // cannot say: the value is written as given, raw - unless the caller
    // asked that it be there already or not (XATTR_CREATE, XATTR_REPLACE),
    // which cannot be told either: EPERM.
    let had = match target.read(attribute) {
        Ok((kind, _)) => Some(kind),
        Err(FileError::Refused(Status::NoAttribute)) => None,
        Err(FileError::Refused(Status::NotPermitted)) if flags == 0 => None,
        Err(error) => return fail(refused(error)),
    };
    match (had, flags) {
        (Some(_), XATTR_CREATE) => return fail(EEXIST),
        (None, XATTR_REPLACE) => return fail(ENODATA),
        _ => {}
    }
    let kind = had.filter(|&kind| valid_attribute_value(kind, bytes.len())).unwrap_or(attribute_type::RAW);
    match target.write(attribute, kind, bytes) {
        Ok(()) => 0,
        Err(error) => fail(refused(error)),
    }
}

/// # Safety
/// `list` `size` bytes.
unsafe fn list(target: Result<Option<Target>, c_int>, out: *mut c_char, size: usize) -> isize {
    let target = match target {
        Ok(Some(target)) => target,
        Ok(None) => return 0,
        Err(code) => return fail(code),
    };
    match target.names() {
        Ok(names) => {
            let mut bytes = Vec::new();
            for name in names {
                bytes.extend_from_slice(name.as_bytes());
                bytes.push(0);
            }
            // SAFETY: the caller's promise.
            unsafe { give(&bytes, out.cast(), size) }
        }
        Err(error) => fail(refused(error)),
    }
}

/// # Safety
/// `name` a string.
unsafe fn remove(target: Result<Option<Target>, c_int>, name: *const c_char) -> c_int {
    // SAFETY: the caller's promise.
    let attribute = match unsafe { attribute_name(name) } {
        Ok(name) => name,
        Err(code) => return fail(code),
    };
    match target {
        Ok(Some(target)) => match target.remove(attribute) {
            Ok(()) => 0,
            Err(error) => fail(refused(error)),
        },
        Ok(None) => fail(ENODATA),
        Err(code) => fail(code),
    }
}

/// `getxattr(path, name, value, size)`: the attribute's bytes into
/// `value`, how many; with `size` 0, only how many. ENODATA if there is
/// no such attribute, ERANGE if `size` is too small.
///
/// # Safety
/// `path` and `name` null or strings; `value` `size` bytes.
#[no_mangle]
pub unsafe extern "C" fn getxattr(path: *const c_char, name: *const c_char, value: *mut c_void, size: usize) -> isize {
    // SAFETY: the caller's promise, passed on.
    unsafe { get(Target::path(path, false), name, value, size) }
}

/// `lgetxattr`: as getxattr, of a symbolic link itself.
///
/// # Safety
/// As getxattr.
#[no_mangle]
pub unsafe extern "C" fn lgetxattr(path: *const c_char, name: *const c_char, value: *mut c_void, size: usize) -> isize {
    // SAFETY: the caller's promise, passed on.
    unsafe { get(Target::path(path, true), name, value, size) }
}

/// `fgetxattr`: as getxattr, of an open file.
///
/// # Safety
/// `name` null or a string; `value` `size` bytes.
#[no_mangle]
pub unsafe extern "C" fn fgetxattr(fd: c_int, name: *const c_char, value: *mut c_void, size: usize) -> isize {
    // SAFETY: the caller's promise, passed on.
    unsafe { get(Target::fd(fd).map(Some), name, value, size) }
}

/// `setxattr(path, name, value, size, flags)`: gives the file the
/// attribute. ENOSPC if its attributes would no longer fit their 4 KiB,
/// E2BIG for a value past XATTR_SIZE_MAX, ENOTSUP where the store keeps
/// none, EPERM for a directory where the store keeps none for one (TaajFS
/// and /tmp keep a directory's since taajfs-attrs-2).
///
/// # Safety
/// `path` and `name` null or strings; `value` `size` bytes.
#[no_mangle]
pub unsafe extern "C" fn setxattr(path: *const c_char, name: *const c_char, value: *const c_void, size: usize, flags: c_int) -> c_int {
    // SAFETY: the caller's promise, passed on.
    unsafe { set(Target::path(path, false), name, value, size, flags) }
}

/// `lsetxattr`: as setxattr, on a symbolic link itself: EPERM.
///
/// # Safety
/// As setxattr.
#[no_mangle]
pub unsafe extern "C" fn lsetxattr(path: *const c_char, name: *const c_char, value: *const c_void, size: usize, flags: c_int) -> c_int {
    // SAFETY: the caller's promise, passed on.
    unsafe { set(Target::path(path, true), name, value, size, flags) }
}

/// `fsetxattr`: as setxattr, on an open file (opened to write).
///
/// # Safety
/// `name` null or a string; `value` `size` bytes.
#[no_mangle]
pub unsafe extern "C" fn fsetxattr(fd: c_int, name: *const c_char, value: *const c_void, size: usize, flags: c_int) -> c_int {
    // SAFETY: the caller's promise, passed on.
    unsafe { set(Target::fd(fd).map(Some), name, value, size, flags) }
}

/// `listxattr(path, list, size)`: the attributes' names, each ending in
/// a zero byte, into `list`; how many bytes. With `size` 0, only how
/// many; ERANGE if `size` is too small.
///
/// # Safety
/// `path` null or a string; `list` `size` bytes.
#[no_mangle]
pub unsafe extern "C" fn listxattr(path: *const c_char, list_out: *mut c_char, size: usize) -> isize {
    // SAFETY: the caller's promise, passed on.
    unsafe { list(Target::path(path, false), list_out, size) }
}

/// `llistxattr`: as listxattr, of a symbolic link itself: none.
///
/// # Safety
/// As listxattr.
#[no_mangle]
pub unsafe extern "C" fn llistxattr(path: *const c_char, list_out: *mut c_char, size: usize) -> isize {
    // SAFETY: the caller's promise, passed on.
    unsafe { list(Target::path(path, true), list_out, size) }
}

/// `flistxattr`: as listxattr, of an open file.
///
/// # Safety
/// `list` `size` bytes.
#[no_mangle]
pub unsafe extern "C" fn flistxattr(fd: c_int, list_out: *mut c_char, size: usize) -> isize {
    // SAFETY: the caller's promise, passed on.
    unsafe { list(Target::fd(fd).map(Some), list_out, size) }
}

/// `removexattr(path, name)`: takes the attribute away. ENODATA if
/// there was none.
///
/// # Safety
/// `path` and `name` null or strings.
#[no_mangle]
pub unsafe extern "C" fn removexattr(path: *const c_char, name: *const c_char) -> c_int {
    // SAFETY: the caller's promise, passed on.
    unsafe { remove(Target::path(path, false), name) }
}

/// `lremovexattr`: as removexattr, of a symbolic link itself: ENODATA.
///
/// # Safety
/// As removexattr.
#[no_mangle]
pub unsafe extern "C" fn lremovexattr(path: *const c_char, name: *const c_char) -> c_int {
    // SAFETY: the caller's promise, passed on.
    unsafe { remove(Target::path(path, true), name) }
}

/// `fremovexattr`: as removexattr, of an open file.
///
/// # Safety
/// `name` null or a string.
#[no_mangle]
pub unsafe extern "C" fn fremovexattr(fd: c_int, name: *const c_char) -> c_int {
    // SAFETY: the caller's promise, passed on.
    unsafe { remove(Target::fd(fd).map(Some), name) }
}
