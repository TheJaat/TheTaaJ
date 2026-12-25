//! taaj/gpu3d.h (K229, k229-virgl-1): a program's own 3D context on the
//! GPU for C - taaj::gpu3d under C names. The header says what each call
//! does; this file says how. Mesa's virgl winsys for TheTaaJ
//! (ports/mesa) is the first user.
//!
//! A `taaj_gpu3d` is a boxed `Gpu3d`, owned by the C program until
//! taaj_gpu3d_close.

use crate::errno::{errno, EINVAL, EIO, ENODEV, ENOSPC, EPERM, EPIPE};
use alloc::boxed::Box;
use core::ffi::{c_int, c_long, c_void};
use core::ptr;
use core::sync::atomic::Ordering;
use taaj::gpu3d::{Area, Gpu3d, Gpu3dError, Resource};

/// struct taaj_gpu3d_resource.
#[repr(C)]
pub struct CResource {
    pub target: u32,
    pub format: u32,
    pub bind: u32,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub array_size: u32,
    pub last_level: u32,
    pub nr_samples: u32,
    pub flags: u32,
}

fn fail<T>(code: c_int, value: T) -> T {
    errno.store(code, Ordering::Relaxed);
    value
}

/// The header's errno for each way a request fails.
fn errno_of(error: Gpu3dError) -> c_int {
    match error {
        Gpu3dError::No3d => ENODEV,
        Gpu3dError::Status(1) => EPERM,
        Gpu3dError::Status(2) => ENOSPC,
        Gpu3dError::Status(4) => EINVAL,
        Gpu3dError::Status(5) => ENODEV,
        Gpu3dError::Status(_) => EIO,
        Gpu3dError::Gone => EPIPE,
        Gpu3dError::System(_) => EIO,
    }
}

fn status(result: Result<(), Gpu3dError>) -> c_int {
    match result {
        Ok(()) => 0,
        Err(error) => fail(errno_of(error), -1),
    }
}

#[no_mangle]
pub extern "C" fn taaj_gpu3d_open(pages: u32) -> *mut Gpu3d {
    match Gpu3d::open(pages) {
        Ok(gpu) => Box::into_raw(Box::new(gpu)),
        Err(error) => fail(errno_of(error), ptr::null_mut()),
    }
}

/// # Safety
/// `gpu` is NULL or from taaj_gpu3d_open, not closed before.
#[no_mangle]
pub unsafe extern "C" fn taaj_gpu3d_close(gpu: *mut Gpu3d) {
    if !gpu.is_null() {
        // SAFETY: made by Box::into_raw in taaj_gpu3d_open; the caller
        // gives it back once.
        drop(unsafe { Box::from_raw(gpu) });
    }
}

/// # Safety
/// `gpu` is from taaj_gpu3d_open and open; `bytes` NULL or writable.
#[no_mangle]
pub unsafe extern "C" fn taaj_gpu3d_arena(gpu: *const Gpu3d, bytes: *mut u64) -> *mut c_void {
    // SAFETY: the caller's.
    let Some(gpu) = (unsafe { gpu.as_ref() }) else { return fail(EINVAL, ptr::null_mut()) };
    if !bytes.is_null() {
        // SAFETY: the caller's.
        unsafe { bytes.write(gpu.bytes()) };
    }
    gpu.arena_ptr().cast()
}

/// # Safety
/// `gpu` is from taaj_gpu3d_open and open; `id`, `version` NULL or
/// writable.
#[no_mangle]
pub unsafe extern "C" fn taaj_gpu3d_capset(gpu: *const Gpu3d, id: *mut u32, version: *mut u32) {
    // SAFETY: the caller's.
    let Some(gpu) = (unsafe { gpu.as_ref() }) else { return };
    let (set, at) = gpu.capset();
    // SAFETY: the caller's.
    unsafe {
        if !id.is_null() {
            id.write(set);
        }
        if !version.is_null() {
            version.write(at);
        }
    }
}

/// # Safety
/// `gpu` is from taaj_gpu3d_open and open; `out` has room for `room`
/// bytes.
#[no_mangle]
pub unsafe extern "C" fn taaj_gpu3d_caps(gpu: *mut Gpu3d, out: *mut c_void, room: usize) -> c_long {
    // SAFETY: the caller's.
    let Some(gpu) = (unsafe { gpu.as_mut() }) else { return fail(EINVAL, -1) };
    if out.is_null() && room > 0 {
        return fail(EINVAL, -1);
    }
    let out: &mut [u8] = if room == 0 {
        &mut []
    } else {
        // SAFETY: the caller's.
        unsafe { core::slice::from_raw_parts_mut(out.cast(), room) }
    };
    match gpu.caps(out) {
        Ok(n) => n as c_long,
        Err(error) => fail(errno_of(error), -1),
    }
}

/// # Safety
/// `gpu` is from taaj_gpu3d_open and open; `r` readable; `id` and
/// `offset` NULL or writable.
#[no_mangle]
pub unsafe extern "C" fn taaj_gpu3d_create(gpu: *mut Gpu3d, r: *const CResource, size: u32, id: *mut u32, offset: *mut u64) -> c_int {
    // SAFETY: the caller's.
    let (Some(gpu), Some(r)) = (unsafe { gpu.as_mut() }, unsafe { r.as_ref() }) else { return fail(EINVAL, -1) };
    let resource = Resource { target: r.target, format: r.format, bind: r.bind, width: r.width, height: r.height, depth: r.depth, array_size: r.array_size, last_level: r.last_level, nr_samples: r.nr_samples, flags: r.flags };
    match gpu.create(&resource, size) {
        Ok((made, at)) => {
            // SAFETY: the caller's.
            unsafe {
                if !id.is_null() {
                    id.write(made);
                }
                if !offset.is_null() {
                    offset.write(at);
                }
            }
            0
        }
        Err(error) => fail(errno_of(error), -1),
    }
}

/// # Safety
/// `gpu` is from taaj_gpu3d_open and open.
#[no_mangle]
pub unsafe extern "C" fn taaj_gpu3d_destroy(gpu: *mut Gpu3d, id: u32) -> c_int {
    // SAFETY: the caller's.
    let Some(gpu) = (unsafe { gpu.as_mut() }) else { return fail(EINVAL, -1) };
    status(gpu.destroy(id))
}

/// # Safety
/// `gpu` is from taaj_gpu3d_open and open; `share` and `proof` NULL or
/// writable.
#[no_mangle]
pub unsafe extern "C" fn taaj_gpu3d_share(gpu: *mut Gpu3d, id: u32, share: *mut u32, proof: *mut u64) -> c_int {
    // SAFETY: the caller's.
    let Some(gpu) = (unsafe { gpu.as_mut() }) else { return fail(EINVAL, -1) };
    match gpu.share(id) {
        Ok((number, handle)) => {
            // SAFETY: the caller's.
            unsafe {
                if !share.is_null() {
                    share.write(number);
                }
                if proof.is_null() {
                    let _ = taaj::close(handle);
                } else {
                    proof.write(handle);
                }
            }
            0
        }
        Err(error) => fail(errno_of(error), -1),
    }
}

/// # Safety
/// `gpu` is from taaj_gpu3d_open and open.
#[no_mangle]
pub unsafe extern "C" fn taaj_gpu3d_submit(gpu: *mut Gpu3d, offset: u64, length: u32) -> c_int {
    // SAFETY: the caller's.
    let Some(gpu) = (unsafe { gpu.as_mut() }) else { return fail(EINVAL, -1) };
    status(gpu.submit(offset, length))
}

/// # Safety
/// `gpu` is from taaj_gpu3d_open and open.
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn taaj_gpu3d_transfer(
    gpu: *mut Gpu3d,
    id: u32,
    direction: c_int,
    level: u32,
    x: u32,
    y: u32,
    z: u32,
    width: u32,
    height: u32,
    depth: u32,
    offset: u64,
    stride: u32,
    layer_stride: u32,
) -> c_int {
    // SAFETY: the caller's.
    let Some(gpu) = (unsafe { gpu.as_mut() }) else { return fail(EINVAL, -1) };
    let Ok(direction) = u8::try_from(direction) else { return fail(EINVAL, -1) };
    status(gpu.transfer(id, direction, level, &Area { x, y, z, width, height, depth }, offset, stride, layer_stride))
}
