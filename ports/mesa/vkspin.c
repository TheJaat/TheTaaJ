/* vkspin.c - a turning, lit cube drawn with Vulkan (ports/mesa, K230,
 * k230-vulkan-1): glspin's cube, through Vulkan's API instead of GL's.
 *
 *   vkspin [--still] [--frames N] [--size WxH]          (TheTaaJ)
 *   vkspin --headless [--frames N] [FILE.ppm]
 *
 * Drawn offscreen - Vulkan's own images, a colour one (B8G8R8A8_UNORM)
 * and a depth one (D16_UNORM) - then copied into memory the program
 * reads (vkCmdCopyImageToBuffer). Headless, that memory is the picture:
 * its hash said, and written as a PPM with FILE. In a TheTaaJ window,
 * each frame is copied from there into the window's pixels (converted
 * if the screen is not 8 bits a channel), the window damaged, and the
 * frames paced to the display's tick, as glwindow.c does for OSMesa.
 *
 *   --still     the first frame only, until g is pressed (then it turns)
 *   --frames N  after N frames say how long a frame took and how many
 *               were shown a second; headless, N frames drawn and timed
 *   --size WxH  the window's size (640x480 unless said)
 *
 * No Vulkan loader: the driver is linked in, and every function comes
 * from its own vk_icdGetInstanceProcAddr - the entry point an ICD gives
 * the loader (docs/gl.md, "Vulkan": why). On Linux it is linked with
 * the host's lavapipe (libvulkan_lvp.so) the same way, so the same path
 * is what runs on both.
 *
 * The shaders are SPIR-V, written by this file (spirv_vertex,
 * spirv_fragment): two small shaders written out instruction by
 * instruction, each with its GLSL beside it, are clearer than a blob of
 * words made by a tool. (glslang is a pinned host tool since
 * k230-llvmpipe-1, `make host-glslang`, for Mesa's own shaders; these
 * stay as they are, so the file builds on any machine.)
 *
 * On TheTaaJ (k230-llvmpipe-1) it is linked with lavapipe built static
 * by tools/build-mesa.sh, and its manifest gives it the jit handle:
 * lavapipe compiles every shader to machine code with LLVM as it runs.
 *
 * The first frame is made to be the same on every machine to the bit,
 * as glspin's: its turn is a fixed matrix (no sinf, cosf), its products
 * are computed with no fused multiply-adds (FP_CONTRACT OFF), and its
 * light has no specular part. Later frames turn by sinf and cosf and
 * are not compared.
 *
 * Says "[vkspin] ..." lines - on TheTaaJ in the system log (as glspin,
 * so that every machine's boot test can read them), elsewhere on
 * standard output: the device, the first frame's hash (FNV-1a of its
 * BGRA rows, glspin's), the times, resizes, "closed". */

/* clock_gettime under -std=c11 on the host (glibc hides it otherwise). */
#define _POSIX_C_SOURCE 200809L

#include <errno.h>
#include <math.h>
#include <stdarg.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
/* No prototypes: with no loader there is no library of vkCreateInstance
 * and the rest to link against - each is a pointer the driver gives
 * (below), under the same name. */
#define VK_NO_PROTOTYPES
#include <vulkan/vulkan.h>
#ifdef __TAAJ__
#include <syslog.h>
#include <taaj/window.h>
#endif

/* The first frame's matrices are the same bits everywhere only if no
 * a * b + c is fused into one rounding where the machine can (AArch64
 * always can; x86_64 with FMA). */
#pragma STDC FP_CONTRACT OFF

#define WIDTH 640
#define HEIGHT 480
#define NAME "vkspin"

/* The display composes a window's damage at most once a tick (100 a
 * second): glwindow.c's FRAME_NS, for the same reason. */
#define FRAME_NS 10000000LL

static void say_at(int failure, const char *format, ...) __attribute__((__format__(__printf__, 2, 3)));
static void say_at(int failure, const char *format, ...)
{
    va_list arguments;
    va_start(arguments, format);
#ifdef __TAAJ__
    vsyslog(failure ? LOG_ERR : LOG_INFO, format, arguments);
#else
    (void)failure;
    printf("[%s] ", NAME);
    vprintf(format, arguments);
    putchar('\n');
#endif
    va_end(arguments);
}
#define say(...) say_at(0, __VA_ARGS__)

static int fail(const char *what)
{
    say_at(1, "FAIL: %s", what);
    return 1;
}

static int failed(const char *what, VkResult result)
{
    say_at(1, "FAIL: %s (VkResult %d)", what, (int)result);
    return 1;
}

/* ---- The shaders, in SPIR-V ---------------------------------------- */

/* A module being written: words, at most SPIRV_MAX. */
#define SPIRV_MAX 512
struct spirv {
    uint32_t words[SPIRV_MAX];
    size_t count;
    int full;
};

static void word(struct spirv *m, uint32_t w)
{
    if (m->count == SPIRV_MAX) {
        m->full = 1;
        return;
    }
    m->words[m->count++] = w;
}

/* One instruction: its opcode and `operands` words. */
static void op(struct spirv *m, uint32_t opcode, int operands, ...)
{
    va_list list;
    va_start(list, operands);
    word(m, (uint32_t)(operands + 1) << 16 | opcode);
    for (int i = 0; i < operands; i++)
        word(m, va_arg(list, uint32_t));
    va_end(list);
}

/* One instruction whose last operand is a string (`before` words come
 * first, then the string, nul-ended, padded to a word, little-endian). */
static void op_string(struct spirv *m, uint32_t opcode, const char *string, int before, ...)
{
    size_t length = strlen(string), string_words = length / 4 + 1;
    va_list list;
    va_start(list, before);
    word(m, (uint32_t)(1 + before + string_words) << 16 | opcode);
    for (int i = 0; i < before; i++)
        word(m, va_arg(list, uint32_t));
    va_end(list);
    for (size_t i = 0; i < string_words; i++) {
        uint32_t w = 0;
        for (size_t b = 0; b < 4; b++) {
            size_t at = i * 4 + b;
            if (at < length)
                w |= (uint32_t)(unsigned char)string[at] << (8 * b);
        }
        word(m, w);
    }
}

/* A float's bits, for OpConstant. */
static uint32_t bits(float f)
{
    uint32_t w;
    memcpy(&w, &f, 4);
    return w;
}

/* SPIR-V's numbers (the SPIR-V 1.0 specification, and GLSL.std.450's
 * for FMax), only those used. */
enum {
    OpExtInstImport = 11, OpExtInst = 12, OpMemoryModel = 14, OpEntryPoint = 15, OpExecutionMode = 16,
    OpCapability = 17, OpTypeVoid = 19, OpTypeInt = 21, OpTypeFloat = 22, OpTypeVector = 23,
    OpTypeMatrix = 24, OpTypeStruct = 30, OpTypePointer = 32, OpTypeFunction = 33, OpConstant = 43,
    OpConstantComposite = 44, OpFunction = 54, OpFunctionEnd = 56, OpVariable = 59, OpLoad = 61,
    OpStore = 62, OpAccessChain = 65, OpDecorate = 71, OpMemberDecorate = 72, OpVectorShuffle = 79,
    OpCompositeConstruct = 80, OpFAdd = 129, OpFMul = 133, OpVectorTimesScalar = 142,
    OpMatrixTimesVector = 145, OpDot = 148, OpLabel = 248, OpReturn = 253,
    CapabilityShader = 1, AddressingLogical = 0, MemoryGLSL450 = 1,
    ModelVertex = 0, ModelFragment = 4, ModeOriginUpperLeft = 7,
    DecorationBlock = 2, DecorationColMajor = 5, DecorationMatrixStride = 7, DecorationBuiltIn = 11,
    DecorationLocation = 30, DecorationOffset = 35, BuiltInPosition = 0,
    StorageInput = 1, StorageOutput = 3, StoragePushConstant = 9,
    GLSLstd450FMax = 40,
};

static void header(struct spirv *m, uint32_t bound)
{
    word(m, 0x07230203); /* the magic number */
    word(m, 0x00010000); /* SPIR-V 1.0: what Vulkan 1.0 takes */
    word(m, 0);          /* no registered generator */
    word(m, bound);      /* every id below this */
    word(m, 0);
}

/* Where the light comes from, in eye space: glspin's (0.4, 0.7, 1.0),
 * made a unit vector here once, as the constants' bits. */
#define LIGHT_X 0.31139958f
#define LIGHT_Y 0.54494929f
#define LIGHT_Z 0.77849894f
#define AMBIENT 0.25f
#define DIFFUSE 0.8f

/* The push constants: two column-major 4x4 matrices. */
struct push {
    float mvp[16];   /* the position into clip space */
    float model[16]; /* the turn alone: the normal into eye space */
};

/* The vertex shader. In GLSL:
 *
 *   layout(location = 0) in vec3 position;
 *   layout(location = 1) in vec3 normal;
 *   layout(location = 2) in vec3 colour;
 *   layout(push_constant) uniform Push { mat4 mvp; mat4 model; } p;
 *   layout(location = 0) out vec3 lit;
 *   void main() {
 *       gl_Position = p.mvp * vec4(position, 1.0);
 *       vec3 n = (p.model * vec4(normal, 0.0)).xyz;
 *       lit = colour * (AMBIENT + DIFFUSE * max(dot(n, LIGHT), 0.0));
 *   }
 *
 * gl_Position is a variable of its own decorated as the position, not
 * glslang's gl_PerVertex block: SPIR-V allows either. */
static void spirv_vertex(struct spirv *m)
{
    enum {
        glsl = 1, tvoid, tmain, tfloat, tv3, tv4, tmat4, tint, tpush, ppush, pmat4, pin3, pout4, pout3,
        int0, int1, f0, f1, fambient, fdiffuse, lx, ly, lz, light,
        vpush, vposition, vnormal, vcolour, vglpos, vlit,
        main_, entry, mvpp, mvp, pos3, pos4, clip, modelp, model, n3in, n4, n4eye, n3, d, dmax, dscaled, k,
        colour, litv, bound
    };
    header(m, bound);
    op(m, OpCapability, 1, CapabilityShader);
    op_string(m, OpExtInstImport, "GLSL.std.450", 1, glsl);
    op(m, OpMemoryModel, 2, AddressingLogical, MemoryGLSL450);
    /* The entry point and its interface: what it reads and writes
     * (SPIR-V 1.0 lists Input and Output variables only). */
    {
        size_t at = m->count;
        op_string(m, OpEntryPoint, "main", 2, ModelVertex, main_);
        /* The interface after the name: the word count grows by five
         * (unless the module was already full: then it is refused). */
        if (at < SPIRV_MAX)
            m->words[at] += 5u << 16;
        word(m, vposition);
        word(m, vnormal);
        word(m, vcolour);
        word(m, vglpos);
        word(m, vlit);
    }
    op(m, OpDecorate, 3, vposition, DecorationLocation, 0);
    op(m, OpDecorate, 3, vnormal, DecorationLocation, 1);
    op(m, OpDecorate, 3, vcolour, DecorationLocation, 2);
    op(m, OpDecorate, 3, vlit, DecorationLocation, 0);
    op(m, OpDecorate, 3, vglpos, DecorationBuiltIn, BuiltInPosition);
    op(m, OpDecorate, 2, tpush, DecorationBlock);
    for (uint32_t member = 0; member < 2; member++) {
        op(m, OpMemberDecorate, 4, tpush, member, DecorationOffset, member * 64);
        op(m, OpMemberDecorate, 3, tpush, member, DecorationColMajor);
        op(m, OpMemberDecorate, 4, tpush, member, DecorationMatrixStride, 16);
    }
    op(m, OpTypeVoid, 1, tvoid);
    op(m, OpTypeFunction, 2, tmain, tvoid);
    op(m, OpTypeFloat, 2, tfloat, 32);
    op(m, OpTypeVector, 3, tv3, tfloat, 3);
    op(m, OpTypeVector, 3, tv4, tfloat, 4);
    op(m, OpTypeMatrix, 3, tmat4, tv4, 4);
    op(m, OpTypeInt, 3, tint, 32, 1);
    op(m, OpTypeStruct, 3, tpush, tmat4, tmat4);
    op(m, OpTypePointer, 3, ppush, StoragePushConstant, tpush);
    op(m, OpTypePointer, 3, pmat4, StoragePushConstant, tmat4);
    op(m, OpTypePointer, 3, pin3, StorageInput, tv3);
    op(m, OpTypePointer, 3, pout4, StorageOutput, tv4);
    op(m, OpTypePointer, 3, pout3, StorageOutput, tv3);
    op(m, OpConstant, 3, tint, int0, 0);
    op(m, OpConstant, 3, tint, int1, 1);
    op(m, OpConstant, 3, tfloat, f0, bits(0.0f));
    op(m, OpConstant, 3, tfloat, f1, bits(1.0f));
    op(m, OpConstant, 3, tfloat, fambient, bits(AMBIENT));
    op(m, OpConstant, 3, tfloat, fdiffuse, bits(DIFFUSE));
    op(m, OpConstant, 3, tfloat, lx, bits(LIGHT_X));
    op(m, OpConstant, 3, tfloat, ly, bits(LIGHT_Y));
    op(m, OpConstant, 3, tfloat, lz, bits(LIGHT_Z));
    op(m, OpConstantComposite, 5, tv3, light, lx, ly, lz);
    op(m, OpVariable, 3, ppush, vpush, StoragePushConstant);
    op(m, OpVariable, 3, pin3, vposition, StorageInput);
    op(m, OpVariable, 3, pin3, vnormal, StorageInput);
    op(m, OpVariable, 3, pin3, vcolour, StorageInput);
    op(m, OpVariable, 3, pout4, vglpos, StorageOutput);
    op(m, OpVariable, 3, pout3, vlit, StorageOutput);

    op(m, OpFunction, 4, tvoid, main_, 0, tmain);
    op(m, OpLabel, 1, entry);
    /* gl_Position = p.mvp * vec4(position, 1.0) */
    op(m, OpAccessChain, 4, pmat4, mvpp, vpush, int0);
    op(m, OpLoad, 3, tmat4, mvp, mvpp);
    op(m, OpLoad, 3, tv3, pos3, vposition);
    op(m, OpCompositeConstruct, 4, tv4, pos4, pos3, f1);
    op(m, OpMatrixTimesVector, 4, tv4, clip, mvp, pos4);
    op(m, OpStore, 2, vglpos, clip);
    /* n = (p.model * vec4(normal, 0.0)).xyz */
    op(m, OpAccessChain, 4, pmat4, modelp, vpush, int1);
    op(m, OpLoad, 3, tmat4, model, modelp);
    op(m, OpLoad, 3, tv3, n3in, vnormal);
    op(m, OpCompositeConstruct, 4, tv4, n4, n3in, f0);
    op(m, OpMatrixTimesVector, 4, tv4, n4eye, model, n4);
    op(m, OpVectorShuffle, 7, tv3, n3, n4eye, n4eye, 0, 1, 2);
    /* lit = colour * (AMBIENT + DIFFUSE * max(dot(n, LIGHT), 0.0)) */
    op(m, OpDot, 4, tfloat, d, n3, light);
    op(m, OpExtInst, 6, tfloat, dmax, glsl, GLSLstd450FMax, d, f0);
    op(m, OpFMul, 4, tfloat, dscaled, dmax, fdiffuse);
    op(m, OpFAdd, 4, tfloat, k, fambient, dscaled);
    op(m, OpLoad, 3, tv3, colour, vcolour);
    op(m, OpVectorTimesScalar, 4, tv3, litv, colour, k);
    op(m, OpStore, 2, vlit, litv);
    op(m, OpReturn, 0);
    op(m, OpFunctionEnd, 0);
}

/* The fragment shader. In GLSL:
 *
 *   layout(location = 0) in vec3 lit;
 *   layout(location = 0) out vec4 colour;
 *   void main() { colour = vec4(lit, 1.0); }
 *
 * (The colour attachment's UNORM format clamps to 0..1 as it stores.) */
static void spirv_fragment(struct spirv *m)
{
    enum { tvoid = 1, tmain, tfloat, tv3, tv4, pin3, pout4, f1, vlit, vout, main_, entry, lit3, out4, bound };
    header(m, bound);
    op(m, OpCapability, 1, CapabilityShader);
    op(m, OpMemoryModel, 2, AddressingLogical, MemoryGLSL450);
    {
        size_t at = m->count;
        op_string(m, OpEntryPoint, "main", 2, ModelFragment, main_);
        if (at < SPIRV_MAX)
            m->words[at] += 2u << 16;
        word(m, vlit);
        word(m, vout);
    }
    op(m, OpExecutionMode, 2, main_, ModeOriginUpperLeft);
    op(m, OpDecorate, 3, vlit, DecorationLocation, 0);
    op(m, OpDecorate, 3, vout, DecorationLocation, 0);
    op(m, OpTypeVoid, 1, tvoid);
    op(m, OpTypeFunction, 2, tmain, tvoid);
    op(m, OpTypeFloat, 2, tfloat, 32);
    op(m, OpTypeVector, 3, tv3, tfloat, 3);
    op(m, OpTypeVector, 3, tv4, tfloat, 4);
    op(m, OpTypePointer, 3, pin3, StorageInput, tv3);
    op(m, OpTypePointer, 3, pout4, StorageOutput, tv4);
    op(m, OpConstant, 3, tfloat, f1, bits(1.0f));
    op(m, OpVariable, 3, pin3, vlit, StorageInput);
    op(m, OpVariable, 3, pout4, vout, StorageOutput);
    op(m, OpFunction, 4, tvoid, main_, 0, tmain);
    op(m, OpLabel, 1, entry);
    op(m, OpLoad, 3, tv3, lit3, vlit);
    op(m, OpCompositeConstruct, 4, tv4, out4, lit3, f1);
    op(m, OpStore, 2, vout, out4);
    op(m, OpReturn, 0);
    op(m, OpFunctionEnd, 0);
}

/* ---- The cube and its matrices -------------------------------------- */

/* glspin's cube: 6 faces of 4 corners, each corner its position, normal
 * and colour; two triangles a face, counter-clockwise from outside. */
struct vertex {
    float position[3], normal[3], colour[3];
};
static struct vertex vertices[24];
static uint16_t indices[36];

static void make_cube(void)
{
    static const struct { int axis; float sign; float colour[3]; } faces[6] = {
        {0, 1.0f, {0.90f, 0.30f, 0.25f}}, {0, -1.0f, {0.25f, 0.75f, 0.35f}},
        {1, 1.0f, {0.30f, 0.45f, 0.95f}}, {1, -1.0f, {0.95f, 0.80f, 0.20f}},
        {2, 1.0f, {0.85f, 0.35f, 0.85f}}, {2, -1.0f, {0.25f, 0.80f, 0.85f}},
    };
    static const float corners[4][2] = {{-1, -1}, {1, -1}, {1, 1}, {-1, 1}};
    static const float shade[4] = {1.0f, 0.85f, 0.7f, 0.85f};
    for (int f = 0; f < 6; f++) {
        int a = faces[f].axis, u = (a + 1) % 3, v = (a + 2) % 3;
        for (int c = 0; c < 4; c++) {
            struct vertex *x = &vertices[f * 4 + c];
            float cu = corners[c][0], cv = faces[f].sign > 0 ? corners[c][1] : -corners[c][1];
            x->position[a] = faces[f].sign;
            x->position[u] = cu;
            x->position[v] = cv;
            x->normal[a] = faces[f].sign;
            x->normal[u] = 0.0f;
            x->normal[v] = 0.0f;
            for (int k = 0; k < 3; k++)
                x->colour[k] = faces[f].colour[k] * shade[c];
        }
        static const uint16_t quad[6] = {0, 1, 2, 0, 2, 3};
        for (int i = 0; i < 6; i++)
            indices[f * 6 + i] = (uint16_t)(f * 4 + quad[i]);
    }
}

/* glspin's first turn: 25 degrees about x and -35 about y, column by
 * column. */
static const float FIRST_TURN[16] = {
    0.81915204f, -0.24240388f, 0.51983679f, 0.0f, 0.0f, 0.90630779f, 0.42261826f, 0.0f,
    -0.57357644f, -0.34618861f, 0.74240388f, 0.0f, 0.0f, 0.0f, 0.0f, 1.0f,
};

/* out = a * b, column-major. */
static void multiply(float *out, const float *a, const float *b)
{
    float r[16];
    for (int column = 0; column < 4; column++)
        for (int row = 0; row < 4; row++) {
            float sum = 0.0f;
            for (int k = 0; k < 4; k++)
                sum += a[k * 4 + row] * b[column * 4 + k];
            r[column * 4 + row] = sum;
        }
    memcpy(out, r, sizeof r);
}

/* The push constants for frame `n` in a `width` x `height` picture:
 * glspin's view - the cube 5 units away, 2.5 units of height each way
 * at that distance - in Vulkan's clip space: y down and depth 0..1, so
 * that the picture is the right way up with rows from the top. That is
 * glFrustum(-a/2, a/2, -1/2, 1/2, 1, 20) with its second row negated
 * and its depth row (z + w) / 2. */
static void matrices(struct push *p, unsigned long n, uint32_t width, uint32_t height)
{
    const float near = 1.0f, far = 20.0f;
    float aspect = (float)width / (float)height;
    float projection[16] = {0};
    projection[0] = 2.0f * near / aspect;
    projection[5] = -2.0f * near;
    projection[10] = -far / (far - near);
    projection[11] = -1.0f;
    projection[14] = -far * near / (far - near);
    float model[16];
    memcpy(model, FIRST_TURN, sizeof model);
    if (n > 0) {
        /* glRotatef((n % 360) * 2, 0.3, 1, 0.2) after the first turn. */
        float angle = (float)(n % 360) * 2.0f * 3.14159265f / 180.0f;
        float x = 0.3f, y = 1.0f, z = 0.2f, length = sqrtf(x * x + y * y + z * z);
        x /= length, y /= length, z /= length;
        float c = cosf(angle), s = sinf(angle), t = 1.0f - c;
        float turn[16] = {
            t * x * x + c, t * x * y + s * z, t * x * z - s * y, 0,
            t * x * y - s * z, t * y * y + c, t * y * z + s * x, 0,
            t * x * z + s * y, t * y * z - s * x, t * z * z + c, 0,
            0, 0, 0, 1,
        };
        multiply(model, model, turn);
    }
    float view[16] = {1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, -5.0f, 1};
    multiply(p->mvp, view, model);
    multiply(p->mvp, projection, p->mvp);
    memcpy(p->model, model, sizeof model);
}

/* ---- Vulkan, with no loader ------------------------------------------ */

/* The driver's own entry points (Vulkan's loader-ICD interface, which
 * every ICD exports - lavapipe's in Mesa's vk_icd.c and lvp_device.c). */
VKAPI_ATTR PFN_vkVoidFunction VKAPI_CALL vk_icdGetInstanceProcAddr(VkInstance instance, const char *name);
VKAPI_ATTR VkResult VKAPI_CALL vk_icdNegotiateLoaderICDInterfaceVersion(uint32_t *version);

/* The functions used, each a pointer got from the driver. */
#define INSTANCE_FUNCTIONS(X)                                                                         \
    X(vkDestroyInstance) X(vkEnumeratePhysicalDevices) X(vkGetPhysicalDeviceProperties)               \
    X(vkGetPhysicalDeviceMemoryProperties) X(vkGetPhysicalDeviceQueueFamilyProperties)                \
    X(vkCreateDevice) X(vkGetDeviceProcAddr)
#define DEVICE_FUNCTIONS(X)                                                                           \
    X(vkDestroyDevice) X(vkGetDeviceQueue) X(vkQueueSubmit) X(vkDeviceWaitIdle) X(vkCreateFence)      \
    X(vkDestroyFence) X(vkWaitForFences) X(vkResetFences) X(vkCreateImage) X(vkDestroyImage)          \
    X(vkCreateImageView) X(vkDestroyImageView) X(vkCreateBuffer) X(vkDestroyBuffer)                   \
    X(vkGetImageMemoryRequirements) X(vkGetBufferMemoryRequirements) X(vkAllocateMemory)              \
    X(vkFreeMemory) X(vkBindImageMemory) X(vkBindBufferMemory) X(vkMapMemory) X(vkUnmapMemory)        \
    X(vkCreateRenderPass) X(vkDestroyRenderPass) X(vkCreateFramebuffer) X(vkDestroyFramebuffer)       \
    X(vkCreateShaderModule) X(vkDestroyShaderModule) X(vkCreatePipelineLayout)                        \
    X(vkDestroyPipelineLayout) X(vkCreateGraphicsPipelines) X(vkDestroyPipeline)                      \
    X(vkCreateCommandPool) X(vkDestroyCommandPool) X(vkAllocateCommandBuffers)                        \
    X(vkBeginCommandBuffer) X(vkEndCommandBuffer) X(vkResetCommandBuffer) X(vkCmdBeginRenderPass)     \
    X(vkCmdEndRenderPass) X(vkCmdBindPipeline) X(vkCmdBindVertexBuffers) X(vkCmdBindIndexBuffer)      \
    X(vkCmdPushConstants) X(vkCmdSetViewport) X(vkCmdSetScissor) X(vkCmdDrawIndexed)                  \
    X(vkCmdCopyImageToBuffer) X(vkCmdPipelineBarrier)

#define DECLARE(name) static PFN_##name name;
static PFN_vkCreateInstance vkCreateInstance;
INSTANCE_FUNCTIONS(DECLARE)
DEVICE_FUNCTIONS(DECLARE)

/* Memory of one of `types` with all of `wanted`, from the device's
 * list, or -1. */
static int memory_type(const VkPhysicalDeviceMemoryProperties *memory, uint32_t types, VkMemoryPropertyFlags wanted)
{
    for (uint32_t i = 0; i < memory->memoryTypeCount; i++)
        if ((types >> i & 1) && (memory->memoryTypes[i].propertyFlags & wanted) == wanted)
            return (int)i;
    return -1;
}

/* What lives as long as the program: the device and the pipeline. */
static struct {
    VkInstance instance;
    VkPhysicalDevice physical;
    VkPhysicalDeviceMemoryProperties memory;
    VkDevice device;
    VkQueue queue;
    VkRenderPass pass;
    VkPipelineLayout layout;
    VkPipeline pipeline;
    VkCommandPool pool;
    VkCommandBuffer commands;
    VkFence done;
    VkBuffer geometry; /* the vertices, then the indices */
    VkDeviceMemory geometry_memory;
} vk;

/* What depends on the picture's size, made again at a resize. */
struct target {
    uint32_t width, height;
    VkImage colour, depth;
    VkDeviceMemory colour_memory, depth_memory;
    VkImageView colour_view, depth_view;
    VkFramebuffer framebuffer;
    VkBuffer readback; /* the finished picture, rows of `width` BGRA pixels */
    VkDeviceMemory readback_memory;
    const uint32_t *pixels; /* readback, mapped */
};

#define COLOUR_FORMAT VK_FORMAT_B8G8R8A8_UNORM
#define DEPTH_FORMAT VK_FORMAT_D16_UNORM

static int bind_image(VkImage image, VkDeviceMemory *memory)
{
    VkMemoryRequirements needs;
    vkGetImageMemoryRequirements(vk.device, image, &needs);
    int type = memory_type(&vk.memory, needs.memoryTypeBits, VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT);
    if (type < 0)
        type = memory_type(&vk.memory, needs.memoryTypeBits, 0);
    VkMemoryAllocateInfo allocate = {VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, NULL, needs.size, (uint32_t)type};
    if (type < 0 || vkAllocateMemory(vk.device, &allocate, NULL, memory) != VK_SUCCESS)
        return -1;
    return vkBindImageMemory(vk.device, image, *memory, 0) == VK_SUCCESS ? 0 : -1;
}

/* A buffer in memory the program can read and write, coherent (no
 * flushes), mapped at *mapped. */
static int host_buffer(VkDeviceSize size, VkBufferUsageFlags usage, VkBuffer *buffer, VkDeviceMemory *memory,
                       void **mapped)
{
    VkBufferCreateInfo create = {.sType = VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO};
    create.size = size;
    create.usage = usage;
    create.sharingMode = VK_SHARING_MODE_EXCLUSIVE;
    if (vkCreateBuffer(vk.device, &create, NULL, buffer) != VK_SUCCESS)
        return -1;
    VkMemoryRequirements needs;
    vkGetBufferMemoryRequirements(vk.device, *buffer, &needs);
    int type = memory_type(&vk.memory, needs.memoryTypeBits,
                           VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT);
    VkMemoryAllocateInfo allocate = {VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, NULL, needs.size, (uint32_t)type};
    if (type < 0 || vkAllocateMemory(vk.device, &allocate, NULL, memory) != VK_SUCCESS ||
        vkBindBufferMemory(vk.device, *buffer, *memory, 0) != VK_SUCCESS ||
        vkMapMemory(vk.device, *memory, 0, VK_WHOLE_SIZE, 0, mapped) != VK_SUCCESS)
        return -1;
    return 0;
}

static void target_destroy(struct target *t)
{
    if (t->readback_memory != VK_NULL_HANDLE)
        vkFreeMemory(vk.device, t->readback_memory, NULL); /* unmaps too */
    vkDestroyBuffer(vk.device, t->readback, NULL);
    vkDestroyFramebuffer(vk.device, t->framebuffer, NULL);
    vkDestroyImageView(vk.device, t->colour_view, NULL);
    vkDestroyImageView(vk.device, t->depth_view, NULL);
    vkDestroyImage(vk.device, t->colour, NULL);
    vkDestroyImage(vk.device, t->depth, NULL);
    if (t->colour_memory != VK_NULL_HANDLE)
        vkFreeMemory(vk.device, t->colour_memory, NULL);
    if (t->depth_memory != VK_NULL_HANDLE)
        vkFreeMemory(vk.device, t->depth_memory, NULL);
    memset(t, 0, sizeof *t);
}

/* The images, views, framebuffer and readback buffer for a picture
 * `width` x `height`. 0, or -1 with nothing left made. */
static int target_make(struct target *t, uint32_t width, uint32_t height)
{
    memset(t, 0, sizeof *t);
    t->width = width;
    t->height = height;
    VkImageCreateInfo image = {.sType = VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO};
    image.imageType = VK_IMAGE_TYPE_2D;
    image.extent = (VkExtent3D){width, height, 1};
    image.mipLevels = 1;
    image.arrayLayers = 1;
    image.samples = VK_SAMPLE_COUNT_1_BIT;
    image.tiling = VK_IMAGE_TILING_OPTIMAL;
    image.sharingMode = VK_SHARING_MODE_EXCLUSIVE;
    image.initialLayout = VK_IMAGE_LAYOUT_UNDEFINED;
    image.format = COLOUR_FORMAT;
    image.usage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT;
    if (vkCreateImage(vk.device, &image, NULL, &t->colour) != VK_SUCCESS || bind_image(t->colour, &t->colour_memory))
        goto bad;
    image.format = DEPTH_FORMAT;
    image.usage = VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT;
    if (vkCreateImage(vk.device, &image, NULL, &t->depth) != VK_SUCCESS || bind_image(t->depth, &t->depth_memory))
        goto bad;
    VkImageViewCreateInfo view = {.sType = VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO};
    view.viewType = VK_IMAGE_VIEW_TYPE_2D;
    view.subresourceRange = (VkImageSubresourceRange){VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1};
    view.image = t->colour;
    view.format = COLOUR_FORMAT;
    if (vkCreateImageView(vk.device, &view, NULL, &t->colour_view) != VK_SUCCESS)
        goto bad;
    view.image = t->depth;
    view.format = DEPTH_FORMAT;
    view.subresourceRange.aspectMask = VK_IMAGE_ASPECT_DEPTH_BIT;
    if (vkCreateImageView(vk.device, &view, NULL, &t->depth_view) != VK_SUCCESS)
        goto bad;
    VkImageView attachments[2] = {t->colour_view, t->depth_view};
    VkFramebufferCreateInfo framebuffer = {.sType = VK_STRUCTURE_TYPE_FRAMEBUFFER_CREATE_INFO};
    framebuffer.renderPass = vk.pass;
    framebuffer.attachmentCount = 2;
    framebuffer.pAttachments = attachments;
    framebuffer.width = width;
    framebuffer.height = height;
    framebuffer.layers = 1;
    if (vkCreateFramebuffer(vk.device, &framebuffer, NULL, &t->framebuffer) != VK_SUCCESS)
        goto bad;
    void *mapped;
    if (host_buffer((VkDeviceSize)width * height * 4, VK_BUFFER_USAGE_TRANSFER_DST_BIT, &t->readback,
                    &t->readback_memory, &mapped))
        goto bad;
    t->pixels = mapped;
    return 0;
bad:
    target_destroy(t);
    return -1;
}

/* The device and everything that does not depend on the picture's
 * size. 0, or 1 after saying what failed. */
static int vulkan_open(void)
{
    /* The loader-ICD interface's first step, which the loader always
     * takes: told the version we speak (5, the newest the headers
     * know), the driver answers the one it will. */
    uint32_t interface = 5;
    VkResult result = vk_icdNegotiateLoaderICDInterfaceVersion(&interface);
    if (result != VK_SUCCESS)
        return failed("the driver refused the loader interface", result);
    vkCreateInstance = (PFN_vkCreateInstance)vk_icdGetInstanceProcAddr(VK_NULL_HANDLE, "vkCreateInstance");
    if (vkCreateInstance == NULL)
        return fail("the driver has no vkCreateInstance");
    VkApplicationInfo application = {.sType = VK_STRUCTURE_TYPE_APPLICATION_INFO};
    application.pApplicationName = NAME;
    application.apiVersion = VK_API_VERSION_1_0;
    VkInstanceCreateInfo instance = {.sType = VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO};
    instance.pApplicationInfo = &application;
    if ((result = vkCreateInstance(&instance, NULL, &vk.instance)) != VK_SUCCESS)
        return failed("vkCreateInstance", result);
#define GET_INSTANCE(name)                                                                           \
    if ((name = (PFN_##name)vk_icdGetInstanceProcAddr(vk.instance, #name)) == NULL)                  \
        return fail("the driver has no " #name);
    INSTANCE_FUNCTIONS(GET_INSTANCE)

    uint32_t count = 1;
    result = vkEnumeratePhysicalDevices(vk.instance, &count, &vk.physical);
    if ((result != VK_SUCCESS && result != VK_INCOMPLETE) || count == 0)
        return failed("no Vulkan device", result);
    VkPhysicalDeviceProperties properties;
    vkGetPhysicalDeviceProperties(vk.physical, &properties);
    vkGetPhysicalDeviceMemoryProperties(vk.physical, &vk.memory);
    say("%s, Vulkan %u.%u.%u", properties.deviceName, VK_API_VERSION_MAJOR(properties.apiVersion),
        VK_API_VERSION_MINOR(properties.apiVersion), VK_API_VERSION_PATCH(properties.apiVersion));

    /* A queue that draws. */
    VkQueueFamilyProperties families[8];
    count = 8;
    vkGetPhysicalDeviceQueueFamilyProperties(vk.physical, &count, families);
    uint32_t family = 0;
    while (family < count && !(families[family].queueFlags & VK_QUEUE_GRAPHICS_BIT))
        family++;
    if (family == count)
        return fail("the device has no queue that draws");
    float priority = 1.0f;
    VkDeviceQueueCreateInfo queue = {.sType = VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO};
    queue.queueFamilyIndex = family;
    queue.queueCount = 1;
    queue.pQueuePriorities = &priority;
    VkDeviceCreateInfo device = {.sType = VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO};
    device.queueCreateInfoCount = 1;
    device.pQueueCreateInfos = &queue;
    if ((result = vkCreateDevice(vk.physical, &device, NULL, &vk.device)) != VK_SUCCESS)
        return failed("vkCreateDevice", result);
#define GET_DEVICE(name)                                                                             \
    if ((name = (PFN_##name)vkGetDeviceProcAddr(vk.device, #name)) == NULL)                          \
        return fail("the driver has no " #name);
    DEVICE_FUNCTIONS(GET_DEVICE)
    vkGetDeviceQueue(vk.device, family, 0, &vk.queue);

    /* One pass: colour and depth cleared, colour kept and left ready
     * to be copied out; the copy waits for the pass's writes. */
    VkAttachmentDescription attachments[2] = {
        {0, COLOUR_FORMAT, VK_SAMPLE_COUNT_1_BIT, VK_ATTACHMENT_LOAD_OP_CLEAR, VK_ATTACHMENT_STORE_OP_STORE,
         VK_ATTACHMENT_LOAD_OP_DONT_CARE, VK_ATTACHMENT_STORE_OP_DONT_CARE, VK_IMAGE_LAYOUT_UNDEFINED,
         VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL},
        {0, DEPTH_FORMAT, VK_SAMPLE_COUNT_1_BIT, VK_ATTACHMENT_LOAD_OP_CLEAR, VK_ATTACHMENT_STORE_OP_DONT_CARE,
         VK_ATTACHMENT_LOAD_OP_DONT_CARE, VK_ATTACHMENT_STORE_OP_DONT_CARE, VK_IMAGE_LAYOUT_UNDEFINED,
         VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL},
    };
    VkAttachmentReference colour_ref = {0, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL};
    VkAttachmentReference depth_ref = {1, VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL};
    VkSubpassDescription subpass = {0};
    subpass.pipelineBindPoint = VK_PIPELINE_BIND_POINT_GRAPHICS;
    subpass.colorAttachmentCount = 1;
    subpass.pColorAttachments = &colour_ref;
    subpass.pDepthStencilAttachment = &depth_ref;
    VkSubpassDependency after = {0, VK_SUBPASS_EXTERNAL, VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT,
                                 VK_PIPELINE_STAGE_TRANSFER_BIT, VK_ACCESS_COLOR_ATTACHMENT_WRITE_BIT,
                                 VK_ACCESS_TRANSFER_READ_BIT, 0};
    VkRenderPassCreateInfo pass = {.sType = VK_STRUCTURE_TYPE_RENDER_PASS_CREATE_INFO};
    pass.attachmentCount = 2;
    pass.pAttachments = attachments;
    pass.subpassCount = 1;
    pass.pSubpasses = &subpass;
    pass.dependencyCount = 1;
    pass.pDependencies = &after;
    if ((result = vkCreateRenderPass(vk.device, &pass, NULL, &vk.pass)) != VK_SUCCESS)
        return failed("vkCreateRenderPass", result);

    /* The shaders. */
    static struct spirv vertex_code, fragment_code;
    spirv_vertex(&vertex_code);
    spirv_fragment(&fragment_code);
    if (vertex_code.full || fragment_code.full)
        return fail("a shader is longer than SPIRV_MAX words");
    VkShaderModule modules[2];
    VkShaderModuleCreateInfo module = {.sType = VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO};
    module.codeSize = vertex_code.count * 4;
    module.pCode = vertex_code.words;
    if ((result = vkCreateShaderModule(vk.device, &module, NULL, &modules[0])) != VK_SUCCESS)
        return failed("vkCreateShaderModule (vertex)", result);
    module.codeSize = fragment_code.count * 4;
    module.pCode = fragment_code.words;
    if ((result = vkCreateShaderModule(vk.device, &module, NULL, &modules[1])) != VK_SUCCESS)
        return failed("vkCreateShaderModule (fragment)", result);

    VkPushConstantRange push = {VK_SHADER_STAGE_VERTEX_BIT, 0, sizeof(struct push)};
    VkPipelineLayoutCreateInfo layout = {.sType = VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO};
    layout.pushConstantRangeCount = 1;
    layout.pPushConstantRanges = &push;
    if ((result = vkCreatePipelineLayout(vk.device, &layout, NULL, &vk.layout)) != VK_SUCCESS)
        return failed("vkCreatePipelineLayout", result);

    VkPipelineShaderStageCreateInfo stages[2] = {
        {VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO, NULL, 0, VK_SHADER_STAGE_VERTEX_BIT, modules[0], "main",
         NULL},
        {VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO, NULL, 0, VK_SHADER_STAGE_FRAGMENT_BIT, modules[1], "main",
         NULL},
    };
    VkVertexInputBindingDescription binding = {0, sizeof(struct vertex), VK_VERTEX_INPUT_RATE_VERTEX};
    VkVertexInputAttributeDescription attributes[3] = {
        {0, 0, VK_FORMAT_R32G32B32_SFLOAT, offsetof(struct vertex, position)},
        {1, 0, VK_FORMAT_R32G32B32_SFLOAT, offsetof(struct vertex, normal)},
        {2, 0, VK_FORMAT_R32G32B32_SFLOAT, offsetof(struct vertex, colour)},
    };
    VkPipelineVertexInputStateCreateInfo input = {.sType = VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO};
    input.vertexBindingDescriptionCount = 1;
    input.pVertexBindingDescriptions = &binding;
    input.vertexAttributeDescriptionCount = 3;
    input.pVertexAttributeDescriptions = attributes;
    VkPipelineInputAssemblyStateCreateInfo assembly = {.sType = VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO};
    assembly.topology = VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST;
    VkPipelineViewportStateCreateInfo viewport = {.sType = VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO};
    viewport.viewportCount = 1;
    viewport.scissorCount = 1;
    VkPipelineRasterizationStateCreateInfo raster = {.sType = VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO};
    raster.polygonMode = VK_POLYGON_MODE_FILL;
    raster.cullMode = VK_CULL_MODE_BACK_BIT;
    /* The faces wind counter-clockwise seen from outside, and the
     * projection's y turned down (matrices) keeps the picture upright,
     * so on the screen they still do - and that is what Vulkan's
     * COUNTER_CLOCKWISE means: its facing area has a minus sign for
     * the framebuffer's y down. CLOCKWISE (this file's first version)
     * culled the faces in front and drew the cube's inside (k230-
     * vulkan-1's Bugs, 1). */
    raster.frontFace = VK_FRONT_FACE_COUNTER_CLOCKWISE;
    raster.lineWidth = 1.0f;
    VkPipelineMultisampleStateCreateInfo multisample = {.sType = VK_STRUCTURE_TYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO};
    multisample.rasterizationSamples = VK_SAMPLE_COUNT_1_BIT;
    VkPipelineDepthStencilStateCreateInfo depth = {.sType = VK_STRUCTURE_TYPE_PIPELINE_DEPTH_STENCIL_STATE_CREATE_INFO};
    depth.depthTestEnable = VK_TRUE;
    depth.depthWriteEnable = VK_TRUE;
    depth.depthCompareOp = VK_COMPARE_OP_LESS;
    VkPipelineColorBlendAttachmentState blend_attachment = {0};
    blend_attachment.colorWriteMask =
        VK_COLOR_COMPONENT_R_BIT | VK_COLOR_COMPONENT_G_BIT | VK_COLOR_COMPONENT_B_BIT | VK_COLOR_COMPONENT_A_BIT;
    VkPipelineColorBlendStateCreateInfo blend = {.sType = VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO};
    blend.attachmentCount = 1;
    blend.pAttachments = &blend_attachment;
    /* The viewport and scissor are the picture's, set as each frame is
     * recorded: a resize needs no new pipeline. */
    VkDynamicState dynamic_states[2] = {VK_DYNAMIC_STATE_VIEWPORT, VK_DYNAMIC_STATE_SCISSOR};
    VkPipelineDynamicStateCreateInfo dynamic = {.sType = VK_STRUCTURE_TYPE_PIPELINE_DYNAMIC_STATE_CREATE_INFO};
    dynamic.dynamicStateCount = 2;
    dynamic.pDynamicStates = dynamic_states;
    VkGraphicsPipelineCreateInfo pipeline = {.sType = VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO};
    pipeline.stageCount = 2;
    pipeline.pStages = stages;
    pipeline.pVertexInputState = &input;
    pipeline.pInputAssemblyState = &assembly;
    pipeline.pViewportState = &viewport;
    pipeline.pRasterizationState = &raster;
    pipeline.pMultisampleState = &multisample;
    pipeline.pDepthStencilState = &depth;
    pipeline.pColorBlendState = &blend;
    pipeline.pDynamicState = &dynamic;
    pipeline.layout = vk.layout;
    pipeline.renderPass = vk.pass;
    result = vkCreateGraphicsPipelines(vk.device, VK_NULL_HANDLE, 1, &pipeline, NULL, &vk.pipeline);
    vkDestroyShaderModule(vk.device, modules[0], NULL);
    vkDestroyShaderModule(vk.device, modules[1], NULL);
    if (result != VK_SUCCESS)
        return failed("vkCreateGraphicsPipelines", result);

    /* The cube's vertices and indices, in one buffer the program
     * writes once. */
    make_cube();
    void *mapped;
    if (host_buffer(sizeof vertices + sizeof indices, VK_BUFFER_USAGE_VERTEX_BUFFER_BIT | VK_BUFFER_USAGE_INDEX_BUFFER_BIT,
                    &vk.geometry, &vk.geometry_memory, &mapped))
        return fail("no memory for the cube");
    memcpy(mapped, vertices, sizeof vertices);
    memcpy((char *)mapped + sizeof vertices, indices, sizeof indices);

    VkCommandPoolCreateInfo pool = {.sType = VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO};
    pool.flags = VK_COMMAND_POOL_CREATE_RESET_COMMAND_BUFFER_BIT;
    pool.queueFamilyIndex = family;
    if ((result = vkCreateCommandPool(vk.device, &pool, NULL, &vk.pool)) != VK_SUCCESS)
        return failed("vkCreateCommandPool", result);
    VkCommandBufferAllocateInfo allocate = {.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO};
    allocate.commandPool = vk.pool;
    allocate.level = VK_COMMAND_BUFFER_LEVEL_PRIMARY;
    allocate.commandBufferCount = 1;
    if ((result = vkAllocateCommandBuffers(vk.device, &allocate, &vk.commands)) != VK_SUCCESS)
        return failed("vkAllocateCommandBuffers", result);
    VkFenceCreateInfo fence = {.sType = VK_STRUCTURE_TYPE_FENCE_CREATE_INFO};
    if ((result = vkCreateFence(vk.device, &fence, NULL, &vk.done)) != VK_SUCCESS)
        return failed("vkCreateFence", result);
    return 0;
}

static void vulkan_close(void)
{
    if (vk.device != VK_NULL_HANDLE) {
        vkDeviceWaitIdle(vk.device);
        vkDestroyFence(vk.device, vk.done, NULL);
        vkDestroyCommandPool(vk.device, vk.pool, NULL);
        vkDestroyBuffer(vk.device, vk.geometry, NULL);
        if (vk.geometry_memory != VK_NULL_HANDLE)
            vkFreeMemory(vk.device, vk.geometry_memory, NULL);
        vkDestroyPipeline(vk.device, vk.pipeline, NULL);
        vkDestroyPipelineLayout(vk.device, vk.layout, NULL);
        vkDestroyRenderPass(vk.device, vk.pass, NULL);
        vkDestroyDevice(vk.device, NULL);
    }
    if (vk.instance != VK_NULL_HANDLE)
        vkDestroyInstance(vk.instance, NULL);
    memset(&vk, 0, sizeof vk);
}

/* The clear colour: glspin's, so that the boot test's search for the
 * window by its colour works the same way. */
#define CLEAR_R 24
#define CLEAR_G 44
#define CLEAR_B 72

/* Frame `n` drawn into `t` and copied into its readback buffer, waited
 * for. 0, or 1 after saying what failed. */
static int draw(struct target *t, unsigned long n)
{
    VkResult result;
    struct push push;
    matrices(&push, n, t->width, t->height);
    vkResetCommandBuffer(vk.commands, 0);
    VkCommandBufferBeginInfo begin = {.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO};
    begin.flags = VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT;
    vkBeginCommandBuffer(vk.commands, &begin);
    VkClearValue clear[2];
    clear[0].color = (VkClearColorValue){{CLEAR_R / 255.0f, CLEAR_G / 255.0f, CLEAR_B / 255.0f, 1.0f}};
    clear[1].depthStencil = (VkClearDepthStencilValue){1.0f, 0};
    VkRenderPassBeginInfo pass = {.sType = VK_STRUCTURE_TYPE_RENDER_PASS_BEGIN_INFO};
    pass.renderPass = vk.pass;
    pass.framebuffer = t->framebuffer;
    pass.renderArea.extent = (VkExtent2D){t->width, t->height};
    pass.clearValueCount = 2;
    pass.pClearValues = clear;
    vkCmdBeginRenderPass(vk.commands, &pass, VK_SUBPASS_CONTENTS_INLINE);
    vkCmdBindPipeline(vk.commands, VK_PIPELINE_BIND_POINT_GRAPHICS, vk.pipeline);
    VkViewport viewport = {0.0f, 0.0f, (float)t->width, (float)t->height, 0.0f, 1.0f};
    VkRect2D scissor = {{0, 0}, {t->width, t->height}};
    vkCmdSetViewport(vk.commands, 0, 1, &viewport);
    vkCmdSetScissor(vk.commands, 0, 1, &scissor);
    VkDeviceSize offset = 0;
    vkCmdBindVertexBuffers(vk.commands, 0, 1, &vk.geometry, &offset);
    vkCmdBindIndexBuffer(vk.commands, vk.geometry, sizeof vertices, VK_INDEX_TYPE_UINT16);
    vkCmdPushConstants(vk.commands, vk.layout, VK_SHADER_STAGE_VERTEX_BIT, 0, sizeof push, &push);
    vkCmdDrawIndexed(vk.commands, 36, 1, 0, 0, 0);
    vkCmdEndRenderPass(vk.commands);
    /* The pass left the colour image ready to be read (its final
     * layout, and the dependency): copied out, then made visible to
     * the program's reads. */
    VkBufferImageCopy copy = {0};
    copy.imageSubresource = (VkImageSubresourceLayers){VK_IMAGE_ASPECT_COLOR_BIT, 0, 0, 1};
    copy.imageExtent = (VkExtent3D){t->width, t->height, 1};
    vkCmdCopyImageToBuffer(vk.commands, t->colour, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, t->readback, 1, &copy);
    VkBufferMemoryBarrier visible = {.sType = VK_STRUCTURE_TYPE_BUFFER_MEMORY_BARRIER};
    visible.srcAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT;
    visible.dstAccessMask = VK_ACCESS_HOST_READ_BIT;
    visible.srcQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED;
    visible.dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED;
    visible.buffer = t->readback;
    visible.size = VK_WHOLE_SIZE;
    vkCmdPipelineBarrier(vk.commands, VK_PIPELINE_STAGE_TRANSFER_BIT, VK_PIPELINE_STAGE_HOST_BIT, 0, 0, NULL, 1,
                         &visible, 0, NULL);
    if ((result = vkEndCommandBuffer(vk.commands)) != VK_SUCCESS)
        return failed("vkEndCommandBuffer", result);
    VkSubmitInfo submit = {.sType = VK_STRUCTURE_TYPE_SUBMIT_INFO};
    submit.commandBufferCount = 1;
    submit.pCommandBuffers = &vk.commands;
    if ((result = vkQueueSubmit(vk.queue, 1, &submit, vk.done)) != VK_SUCCESS)
        return failed("vkQueueSubmit", result);
    if ((result = vkWaitForFences(vk.device, 1, &vk.done, VK_TRUE, UINT64_MAX)) != VK_SUCCESS)
        return failed("vkWaitForFences", result);
    vkResetFences(vk.device, 1, &vk.done);
    return 0;
}

/* ---- The picture ------------------------------------------------------ */

static uint64_t fnv1a(uint64_t hash, const unsigned char *bytes, size_t count)
{
    for (size_t i = 0; i < count; i++) {
        hash ^= bytes[i];
        hash *= 0x100000001b3ull;
    }
    return hash;
}

/* glspin's hash: the rows' bytes, `width` pixels each. */
static uint64_t picture_hash(const uint32_t *pixels, uint32_t width, uint32_t height, size_t stride)
{
    uint64_t hash = 0xcbf29ce484222325ull;
    for (uint32_t y = 0; y < height; y++)
        hash = fnv1a(hash, (const unsigned char *)(pixels + (size_t)y * stride), (size_t)width * 4);
    return hash;
}

static long long now_ns(void)
{
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (long long)t.tv_sec * 1000000000LL + t.tv_nsec;
}

static int headless(const char *file, long frames)
{
    long long started = now_ns();
    if (vulkan_open() != 0)
        return 1;
    struct target t;
    if (target_make(&t, WIDTH, HEIGHT) != 0)
        return fail("no memory for the picture");
    long long made = now_ns();
    if (draw(&t, 0) != 0)
        return 1;
    long long first = now_ns();
    say("headless %dx%d: first frame hash %016llx", WIDTH, HEIGHT,
        (unsigned long long)picture_hash(t.pixels, WIDTH, HEIGHT, WIDTH));
    if (file != NULL) {
        FILE *out = fopen(file, "wb");
        if (out == NULL)
            return fail("cannot write the picture's file");
        fprintf(out, "P6\n%d %d\n255\n", WIDTH, HEIGHT);
        for (size_t i = 0; i < (size_t)WIDTH * HEIGHT; i++) {
            uint32_t p = t.pixels[i];
            unsigned char rgb[3] = {(unsigned char)(p >> 16), (unsigned char)(p >> 8), (unsigned char)p};
            fwrite(rgb, 1, 3, out);
        }
        fclose(out);
    }
    if (frames > 0) {
        long long start = now_ns();
        for (long n = 1; n <= frames; n++)
            if (draw(&t, (unsigned long)n) != 0)
                return 1;
        long long took = (now_ns() - start) / 1000;
        say("headless: device and pipeline %lld us, first frame %lld us; %ld frames, %dx%d: %lld us a frame (%lld a "
            "second)",
            (made - started) / 1000, (first - made) / 1000, frames, WIDTH, HEIGHT, took / frames,
            took > 0 ? frames * 1000000LL / took : 0);
    }
    target_destroy(&t);
    vulkan_close();
    say("ok");
    return 0;
}

#ifdef __TAAJ__
/* The finished picture (BGRA rows of t->width) into the window's
 * pixels, in the window's format: a plain copy of rows where the
 * screen is 8 bits a channel with blue lowest (QEMU's), converted
 * pixel by pixel otherwise - glwindow.c's convert. */
static void show(taaj_window *window, const struct target *t)
{
    struct taaj_window_format f;
    taaj_window_format(window, &f);
    uint32_t width, height;
    size_t stride;
    uint32_t *pixels = taaj_window_pixels(window, &width, &height, &stride);
    if (pixels == NULL)
        return;
    if (width > t->width)
        width = t->width;
    if (height > t->height)
        height = t->height;
    int same = f.red_size == 8 && f.green_size == 8 && f.blue_size == 8 && f.red_shift == 16 && f.green_shift == 8 &&
               f.blue_shift == 0;
    for (uint32_t y = 0; y < height; y++) {
        const uint32_t *from = t->pixels + (size_t)y * t->width;
        uint32_t *to = pixels + (size_t)y * stride;
        if (same) {
            memcpy(to, from, (size_t)width * 4);
            continue;
        }
        for (uint32_t x = 0; x < width; x++) {
            uint32_t p = from[x];
            uint32_t r = (p >> 16) & 0xff, g = (p >> 8) & 0xff, b = p & 0xff;
            to[x] = (r >> (8 - f.red_size)) << f.red_shift | (g >> (8 - f.green_size)) << f.green_shift |
                    (b >> (8 - f.blue_size)) << f.blue_shift;
        }
    }
    taaj_window_damage(window, 0, 0, width, height);
}

/* In a window, until it is closed. */
static int windowed(uint32_t width, uint32_t height, int still, long frames)
{
    long long started = now_ns();
    taaj_window *window = taaj_window_open(NAME, width, height);
    if (window == NULL) {
        char why[65];
        taaj_window_refused(why, sizeof why);
        say_at(1, "FAIL: no window (errno %d, \"%s\")", errno, why);
        return 1;
    }
    if (vulkan_open() != 0)
        return 1;
    struct target t;
    if (target_make(&t, width, height) != 0)
        return fail("no memory for the picture");
    long long made = now_ns();
    if (draw(&t, 0) != 0)
        return 1;
    show(window, &t);
    long long first = now_ns();
    say("window %ux%u: first frame hash %016llx (window, device and pipeline %lld us, first frame %lld us)", width,
        height, (unsigned long long)picture_hash(t.pixels, width, height, width), (made - started) / 1000,
        (first - made) / 1000);

    int going = !still;
    if (still)
        say("still: g goes on");
    unsigned long n = 0;
    long counted = 0;
    long long spent = 0, since = now_ns(), due = first + FRAME_NS;
    int code = 0;
    for (;;) {
        /* Events until the next frame is due (glwindow.c's pacing) -
         * or, still, until one comes. */
        int wait = -1;
        if (going) {
            long long left = due - now_ns();
            wait = left <= 0 ? 0 : (int)((left + 999999) / 1000000);
        }
        int got = taaj_window_wait(window, wait);
        if (got < 0) {
            say("the display has gone");
            code = 2;
            break;
        }
        if (got > 0) {
            struct taaj_window_event e;
            if (taaj_window_event(window, &e) != 0) {
                say("the display has gone");
                code = 2;
                break;
            }
            if (e.kind == TAAJ_WINDOW_CLOSE)
                break;
            if (e.kind == TAAJ_WINDOW_KEY && e.u.key.length > 0) {
                unsigned char key = e.u.key.bytes[0];
                if (key == 'q' || (key == 0x1b && e.u.key.length == 1))
                    break;
                if (key == 'g' && !going) {
                    going = 1;
                    say("turning");
                    since = now_ns();
                    due = since;
                }
            }
            if (e.kind == TAAJ_WINDOW_RESIZE &&
                taaj_window_resize(window, e.u.resize.width, e.u.resize.height) == 0) {
                /* New pixels: a picture of their size to draw into. */
                taaj_window_pixels(window, &width, &height, NULL);
                vkDeviceWaitIdle(vk.device);
                target_destroy(&t);
                if (target_make(&t, width, height) != 0) {
                    code = fail("no memory for the resized picture");
                    break;
                }
                say("resized %ux%u", width, height);
                if (!going) { /* the still frame, at the new size */
                    if (draw(&t, n) != 0) {
                        code = 1;
                        break;
                    }
                    show(window, &t);
                }
            }
            if (e.kind == TAAJ_WINDOW_REDRAW)
                taaj_window_damage(window, 0, 0, width, height);
            continue;
        }
        if (!going)
            continue;
        long long start = now_ns();
        if (draw(&t, ++n) != 0) {
            code = 1;
            break;
        }
        show(window, &t);
        long long end = now_ns();
        spent += end - start;
        /* The next frame a tick after this one was due; one that took
         * longer than a tick makes the next due at once (glwindow.c). */
        due += FRAME_NS;
        if (due < end)
            due = end;
        if (++counted == frames) {
            long long wall = end - since;
            say("%ld frames, %ux%u: %lld us a frame drawn (%lld a second), %lld frames a second shown", frames, width,
                height, spent / frames / 1000, spent > 0 ? frames * 1000000000LL / spent : 0,
                wall > 0 ? frames * 1000000000LL / wall : 0);
        }
    }
    target_destroy(&t);
    vulkan_close();
    taaj_window_close(window);
    if (code == 0)
        say("closed");
    return code;
}
#endif

int main(int argc, char **argv)
{
#ifdef __TAAJ__
    openlog(NAME, 0, LOG_USER);
#endif
    int still = 0, bad = 0, window = 1;
    long frames = 0;
    unsigned width = WIDTH, height = HEIGHT;
    const char *file = NULL;
    for (int i = 1; i < argc; i++) {
        if (strcmp(argv[i], "--still") == 0)
            still = 1;
        else if (strcmp(argv[i], "--headless") == 0)
            window = 0;
        else if (strcmp(argv[i], "--frames") == 0 && i + 1 < argc)
            frames = strtol(argv[++i], NULL, 10);
        else if (strcmp(argv[i], "--size") == 0 && i + 1 < argc && sscanf(argv[i + 1], "%ux%u", &width, &height) == 2)
            i++;
        else if (argv[i][0] != '-' && file == NULL)
            file = argv[i];
        else {
            bad = 1;
            break;
        }
    }
    if (bad || frames < 0 || width == 0 || height == 0) {
        fprintf(stderr, "usage: vkspin [--still] [--frames N] [--size WxH]\n"
                        "       vkspin --headless [--frames N] [FILE.ppm]\n");
        return 2;
    }
    if (!window)
        return headless(file, frames);
#ifdef __TAAJ__
    return windowed(width, height, still, frames);
#else
    (void)still;
    fprintf(stderr, "vkspin: no windows on this system: vkspin --headless\n");
    return 2;
#endif
}
