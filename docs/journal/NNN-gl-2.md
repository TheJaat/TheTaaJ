# Programs and GL ES 2's API for the software rasteriser (gl-2, K230)

*Journal entry #NNN · MaK-WSL/desktop (Track F, wave 6 of 2026-12-10): K230's second step. Stacked on `docs-ch15-quotes` (on `text-1`).*

## What was missing

- **Only four fixed shaders** (gl-1): a program could not light per pixel, cut holes, or draw anything the four did not.
- **No GL ES 2 API:** `Context::draw` took a shader and a `Vertex` list; nothing had GL's buffers, attribute arrays, uniforms by name or `glGetError`, so code written to GL ES 2 could not move to it call for call.
- **Only four blends** (`Off`, `Alpha`, `Premultiplied`, `Add`), not glBlendFunc's factors.
- **One demo**, of the fixed shaders.

## What was done

### Programs: shaders written in Rust behind GL ES 2's API (`gl::program`)

A `Program` is a vertex shader (`vertex(attributes, varyings) -> clip position`) and a fragment shader (`fragment(varyings, samplers) -> Some(colour)`, or `None` to `discard`), with its attributes' and uniforms' names and sizes, and `set_uniform(location, values)`. Up to 8 attributes, 16 floats of varyings (blended perspective-correct), 8 texture units.

**Why precompiled shaders, not an interpreter of a GLSL subset** (the choice the item left open):

- **Fast:** a CPU rasteriser spends its time in the fragment shader, run once a pixel. Compiled with the program it is inlined into the rasteriser's loop and optimised as Rust; an interpreter would decode the same instructions for every pixel, ten to fifty times slower (the usual cost of an interpreter against compiled code), when the budget is tens of nanoseconds a fragment.
- **Safe and small:** no parser of shader text in the process, no new language to get wrong or to fuzz; a shader is type-checked like the code around it.
- **Not throwaway:** real GLSL, for ported programs, comes from Mesa (docs/gl.md's first path). A GLSL subset of TheTaaJ's own would be neither GLSL (ports would not run) nor fast.

Each `Program` in the demo carries its GLSL as a comment, so it can be read as the GL ES 2 program it stands for.

### GL ES 2's API (`gl::es2::Gl`)

One method a call: `create_buffer`/`bind_buffer`/`buffer_data`/`delete_buffer`; `vertex_attrib_pointer` (stride and offset in bytes, as GL's), `enable_vertex_attrib_array`, `vertex_attrib` (an attribute's constant when its array is off); `create_texture`, `active_texture`, `bind_texture`, `tex_image_2d` (RGBA bytes), `tex_parameter`; `create_program` (in place of the shader calls), `use_program`, `get_attrib_location`, `get_uniform_location`, `uniform` (location -1 ignored, as GL's); `enable` (depth test, blend, cull, scissor), `depth_func`, `depth_mask`, `blend_func`, `cull_face`, `viewport` and `scissor` counted **from the bottom left as GL's**, `clear_color`, `clear_depth`, `clear(colour, depth)` (depth only if the mask allows); `draw_arrays`, `draw_elements`; `get_error` (the first error kept until read). With the depth test off nothing writes depth, as GL's.

Out-of-range reads end the draw (robust access): the vertices a draw may use are the fewest any enabled array's buffer holds.

### The pipeline on programs, and blending

- `Context::draw_program` is the one pipeline; gl-1's `Context::draw` is now a program too (`Fixed`), so the two paths cannot drift apart. Generic over the program: the fixed shaders are compiled into the loop, not called through a pointer.
- **Early depth:** the depth test runs before the fragment shader, so a hidden fragment is never shaded; a discarded one writes neither colour nor depth (`Stats::discarded`).
- **`Blend::Factors(source, destination)`**: glBlendFunc's eleven factors but the constant colour; the target has no alpha, so the destination's is 1.
- Two divisions a pixel became multiplications (1/area once a triangle, 1/w once a pixel): the scene 10% faster, the cube unchanged (Measured).
- `math::inverse_sqrt` (no division; within 1e-6, a host test), for normalising once a pixel.

### The second demo: `gldemo scene` (`gl::scene`)

Drawn only through `es2`, with `Phong`, a program of its own: a point light lit **per pixel** (Blinn-Phong, with highlights), a textured floor, three cubes turning, a grate whose holes the fragment shader discards (texture alpha under a `cutout` uniform), and a glass cube blended over them (GL_SRC_ALPHA, GL_ONE_MINUS_SRC_ALPHA, depth writes off) - the green cube shows through it. `gl::scene` is the code `gldemo` runs and the host test draws, so what the program shows is what is tested. **One program, not two:** `gldemo scene [FRAMES]`, so that the test disks do not carry `gl` twice (APP_PROGRAMS); `gldemo` alone is gl-1's cube as before.

### Measured

Host (MaK-WSL, one core, `cargo run --release --example frame_cost scene`, 600 frames at 320x240, three runs each):

| | gl-1 | gl-2 |
|---|---|---|
| gldemo's cube (fixed shaders) | 836-849 us a frame, 52 ns a pixel written | 803-854 us, 50-53 ns |
| the scene (52 triangles, 67,302 pixels written and 7,872 discarded a frame) | - | 6.36-6.39 ms before the two changes below; 5.69-6.02 ms with `inverse_sqrt`; **5.33-5.35 ms** with the divisions gone: 70 ns a fragment shaded |

So moving the pipeline onto programs cost the cube nothing. In TheTaaJ (`gui64-test`, KVM): see the Testing note.

## Bugs

1. **A far-off vertex overflowed `math::ceil` - gl-1's, hidden by `--release`.** Evidence: `cargo test` (debug) on gl-1's own code panicked in `far_off_and_broken_coordinates_do_not_panic`: `attempt to add with overflow` at math.rs:78 (`ceil`), the vertex at 1e30. Cause: `x as i32` saturates at i32::MAX and `ceil` added one; `kernel64-test` ran gl's tests with `--release`, which has no overflow checks, so the test that was written for exactly this passed. In a release program it wrapped to i32::MIN (the triangle's box empty: nothing drawn, by luck). Fix: `floor` and `ceil` saturate; the Makefile runs gl's tests in debug (0.03 s), commented why. Proof: the test passes in debug; it fails on gl-1's code (checked in a scratch copy).
2. **The glass cube was not drawn: all of it discarded.** Evidence: the first scene picture had no glass; counted around its draw, 1,060 fragments shaded, 0 written, 1,060 discarded. Cause: the `cutout` uniform (0.5) was set once for the frame, for the grate, and the glass's alpha is 0.4 - under it. Fix: the cut-out is set per draw, the grate's alone. Proof: the references (`scene-0`, `scene-70`) show the glass, and `the_glass_lets_what_is_behind_it_through` checks green and blue both at the cube behind it, plain green above it.
3. **The glass test checked the floor.** Evidence: its first version (blue over red at (80, 100)) passed while the glass was missing (bug 2): the floor's grey-blue squares are bluish too. Cause: a check that held without the thing it checked. Fix: the pixel sampled down the column first; the check is at (80, 72), where the green cube is behind the glass (glass absent: green only), and at (80, 60), plain green above it. Proof: with bug 2's code put back it fails - `green through the glass at (80, 72): 39 109 54`, the cube's plain green.
4. **gl-1's perspective reference changed by two pixels.** Evidence: after the divisions became multiplications, 6 channels differed: pixels (6, 57) and (3, 60), checker squares' colours swapped. Cause: rounding - the texture coordinate at a nearest-filtered square's edge, a last bit apart. Fix: the reference written again, these two pixels listed here; the other 4,094 unchanged. Proof: the other references (triangle, depth, cube, and the programs' `triangle` drawn through `es2`) unchanged.

## Limits

- **No mipmaps:** the far floor shimmers (aliases) as it does in gl-1's perspective picture; trilinear filtering needs them (GL ES 2's `glGenerateMipmap`).
- No stencil, no framebuffer objects (render to texture), no cube maps, no point or line primitives; attributes are floats only.
- One core, a pixel at a time; spans, SIMD and tiles across cores are next (docs/gl.md, Measures).
- The `Program` trait is Rust's, not C's: a GL ES 2 C API over `es2` is still to come, for ports that use only fixed shaders; GLSL is Mesa's.

## Testing note

- Host: `cd gl && cargo test` (20, debug): gl-1's 12 (the perspective reference rewritten, bug 4) and 8 new - the API's triangle equal to gl-1's reference drawn by the fixed shader, the depth test in either order and off, six blend pairs, robust reads and `glGetError`, the viewport and scissor from the bottom, the depth mask on draws and clears, the scene's two references (`gl/tests/reference/scene-{0,70}.ppm`, looked at before committing) with discards and culls counted, and the glass. `inverse_sqrt` against the host's 1/sqrt in the arithmetic test.
- Boot: see the who-does-what row and the results below.
