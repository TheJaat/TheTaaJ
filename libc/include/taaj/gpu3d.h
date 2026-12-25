/* taaj/gpu3d.h - a program's own 3D context on the GPU, for C (K229,
 * k229-virgl-1): taaj::gpu3d's C names, in libc - what Mesa's virgl
 * winsys for TheTaaJ (ports/mesa) is written over.
 *
 * A context is the host's OpenGL through QEMU's virglrenderer, reached
 * through the virtio GPU's driver: resources made by number, their
 * memory pieces of an arena this program maps, virgl command streams
 * submitted from that arena, boxes copied to and from the host. The
 * driver refuses any stream or request naming a resource that is not
 * this context's (idl/gpu3d.idl says what else).
 *
 * Errors: NULL or -1 with errno - ENODEV (no 3D here: this program was
 * not given "gpu3d", there is no GPU driver, or the device has no
 * VIRGL; draw on the CPU), EPERM (the driver refused: not this
 * context's, or malformed - its log says which), ENOSPC (the arena or
 * the context's resources are full), EIO (the host refused, or another
 * system call failed), EINVAL (a bad request), EPIPE (the driver has
 * gone, and the context with it).
 *
 * One thread at a time per context: each call sends one request and
 * waits for its answer. */
#ifndef _TAAJ_GPU3D_H
#define _TAAJ_GPU3D_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define TAAJ_GPU3D_TO_HOST 1
#define TAAJ_GPU3D_FROM_HOST 2

typedef struct taaj_gpu3d taaj_gpu3d;

/* A resource, as virgl's RESOURCE_CREATE_3D (Mesa's resource_create). */
struct taaj_gpu3d_resource {
    uint32_t target, format, bind, width, height, depth, array_size, last_level, nr_samples, flags;
};

/* A context of this program's own, with an arena of `pages` pages (0:
 * the driver's default, 8 MiB). */
taaj_gpu3d *taaj_gpu3d_open(uint32_t pages);
/* Closes it: the driver frees every resource it made. NULL does nothing. */
void taaj_gpu3d_close(taaj_gpu3d *gpu);

/* The arena, mapped, and its size in bytes. */
void *taaj_gpu3d_arena(const taaj_gpu3d *gpu, uint64_t *bytes);
/* The capability set's id (2 VIRGL2, 1 VIRGL) and version. */
void taaj_gpu3d_capset(const taaj_gpu3d *gpu, uint32_t *id, uint32_t *version);
/* Its bytes (virgl's union virgl_caps) into `out`: how many, or -1. */
long taaj_gpu3d_caps(taaj_gpu3d *gpu, void *out, size_t room);

/* A resource with `size` bytes of the arena (0: none): 0 and its number
 * and the offset of its piece, or -1. */
int taaj_gpu3d_create(taaj_gpu3d *gpu, const struct taaj_gpu3d_resource *r, uint32_t size, uint32_t *id, uint64_t *offset);
int taaj_gpu3d_destroy(taaj_gpu3d *gpu, uint32_t id);
/* Resource `id` - a 2D render target this context made - shared with the
 * display (k229-compose-1): 0, its share's number in *share and its
 * proof, a handle, in *proof - give both to the window
 * (taaj_window_buffer, taaj/window.h), and the display composes the
 * window from the resource on the host's GPU. Destroying the resource,
 * or closing the context, ends the share. -1: EPERM (not this context's,
 * or not a render target), ENOSPC (the driver's shares are full). */
int taaj_gpu3d_share(taaj_gpu3d *gpu, uint32_t id, uint32_t *share, uint64_t *proof);
/* `length` bytes of virgl commands at `offset` of the arena, run. */
int taaj_gpu3d_submit(taaj_gpu3d *gpu, uint64_t offset, uint32_t length);
/* A box of `level` of resource `id` copied TO_HOST or FROM_HOST, its
 * bytes at `offset` of the resource's piece, rows `stride` apart, layers
 * `layer_stride` apart. */
int taaj_gpu3d_transfer(taaj_gpu3d *gpu, uint32_t id, int direction, uint32_t level,
                        uint32_t x, uint32_t y, uint32_t z, uint32_t width, uint32_t height, uint32_t depth,
                        uint64_t offset, uint32_t stride, uint32_t layer_stride);

#ifdef __cplusplus
}
#endif

#endif
