# A software rasteriser with OpenGL ES 2's model, and the paths to a GPU (gl-1, K230)

*Journal entry #NNN · MaK-WSL/desktop (Track F, wave 2 of the night of 2026-12-09): K230's first step. Stacked on `ime-1` (its Makefile lines and gui-test's boot follow ime-1's).*

## What was missing

- **No 3-D drawing at all** (K230: "OpenGL, then Vulkan; a GPU for programs"). A program could fill rectangles and draw text and pictures; nothing drew a triangle with depth, a texture in perspective, or blended.
- **No plan** for OpenGL, Mesa, Vulkan or a GPU.

## What was done

### `gl`, a software rasteriser (new crate, `no_std`, host-tested)

- **GL ES 2's model:** `Context::draw(shader, uniforms, primitive, vertices, indices)` is glDrawArrays/glDrawElements for triangles, strips and fans; `Vertex` has position, colour, texture coordinates and a normal; state is the depth test and function, depth writes, blending (`Off`, `Alpha`, `Premultiplied`, `Add`), culling, the viewport, the scissor; `clear`. `Texture` with nearest or bilinear filtering, repeated or clamped.
- **A fixed set of shaders** (`Shader::{Colour, Texture, TextureColour, Lit}`): GL ES 2's commonest programs written once in Rust, Lit per vertex (Gouraud) from the normals turned by the model matrix. GLSL needs a compiler - Mesa's, the next step (docs/gl.md).
- **The pipeline a GPU has:** the vertex stage; clipping to the near and far planes (the sides by a guard band - the rasteriser keeps to the viewport); the divide by w and the viewport; edge functions with the **top-left rule**, so an edge two triangles share is drawn once; **perspective-correct** colours and texture coordinates (each over w, and 1/w, blended across the screen, then divided); the depth test; the blend.
- **Its own arithmetic** (`gl::math`): `core` has no square root, sine or cosine; Newton's method and short polynomials, within 2e-6 of the host's (a test).
- **`gldemo`**: a lit, textured cube turning in a 320x240 window, `gldemo FRAMES` printing how long a frame takes. An application (`APP_PROGRAMS += gldemo`), 56 KB.
- **`docs/gl.md`**: what is there, then Mesa's llvmpipe (real OpenGL for ports; it needs K216 and a decision on JIT memory under W^X - softpipe until then), virgl and venus over virtio-gpu, real GPUs, Vulkan through lavapipe and Zink; and how a GPU fits the microkernel (programs draw in their own memory; the GPU's driver checks command buffers for the resources they name).

### Measured

`gldemo 120` in `gui64-test` (KVM, MaK-WSL, one CPU for the machine): **15.3-15.5 ms a frame drawn** at 320x240 (the clear, 12 triangles, about 16,000 pixels written a frame, the copy into the window), **49-50 frames a second shown** (a frame, then the window's events waited for up to a tick). One core, a pixel at a time, no spans or SIMD yet (What is left).

## Bugs

1. **The top-left rule was the wrong way round for top edges.** Evidence: written first as "a top edge is flat with B < 0", which for the edge functions' winding here (y down, positive inside) is a bottom edge: two triangles sharing a horizontal edge would both have drawn it, or neither. Cause: the rule copied from a y-up derivation. Fix: a top edge is flat with B > 0 (worked through on the triangle (0,0), (10,0), (0,10)). Proof: `two_triangles_sharing_an_edge_draw_each_pixel_once` - two half-bright triangles added, four placements, no pixel drawn twice, none missed in the middle.
2. **The perspective reference looked curved.** Evidence: in the first reference picture the far edge of the receding floor looked like an arc. Cause: not the rasteriser - the dark squares (0x202040) and the clear colour (0x1A1A33) were nearly the same, so aliased far squares blended into the sky. Fix: a green sky in the test, unlike either square; the floor's outline printed row by row is a trapezoid with straight sides. Proof: the reference re-made and looked at; the test's own check (more colour changes in the far half than the near) passes.

3. **The boot check counted the cube's culled faces wrongly.** Evidence: `FAIL: gldemo did not draw its 120 frames`; the log said `720 triangles, 464 culled` for the first 60 frames. Cause: the check expected six faces culled a frame, as in the host test's one view - but in perspective a turning cube shows one to three faces, so four to five of its six are turned away. Fix: the check takes any count. Proof: `gui64-test` (Testing note).
4. **`libc/Cargo.lock` was not committed with the new `gl` crate.**
   - **Evidence:** Track D's ready-check, 2026-12-10: "libc/Cargo.lock is not in step with its Cargo.toml". A build had to write the lock, leaving the tree changed, and merge-item.py merges nothing in that state.
   - **Cause:** libc's lock covers the workspace's crates, and this branch added `gl`. Each build here wrote its entry, and I restored the file every time (`git checkout -- libc/Cargo.lock`), taking a lock this branch's own crate had changed for drift.
   - **Fix:** `cargo metadata --offline` in `libc/`, and the lock committed, then merged forward through the branches stacked on this one.
   - **Proof:** ready-check's lock check passes here and on every branch after it.

## What is left

- **The C API** (`glDrawArrays`, `glUniform*`, ...) as a library over `gl`, for ports that use GL ES 2's fixed-function subset.
- **Speed:** one core, a pixel at a time; spans and SIMD, then tiles across cores (llvmpipe's design).
- **Mesa** (docs/gl.md's order), then virgl, then Vulkan.

## Testing note

- Host: `cd gl && cargo test --release` (12): four reference images (`gl/tests/reference/{triangle,depth,perspective,cube}.ppm`, looked at before committing), shared edges drawn once, the nearer wins whichever is drawn first, alpha blending, near-plane clipping and a triangle behind the eye, culling and strips' winding, indices and one past the end, NaN and far-off coordinates, the scissor, the arithmetic. Added to `kernel64-test`.
- Boot, under the lock, KVM, MaK-WSL, 2026-12-09: `gui64-test` runs `gldemo 120`: `[gldemo] 120 frames, 320x240: 15538 us a frame drawn, 49 frames a second shown; 720 triangles, 440 culled, 974234 pixels written`. `aarch64-gui-test` and `kernel64-test` passed on the whole stack.
