// typedarrays.js - typed arrays and ArrayBuffers, in the Gigacage
// (ports/jsc, webkit-1). Prints "typedarrays: PASS", or throws.
function check(ok, what) { if (!ok) throw new Error("FAILED: " + what); }
const buffer = new ArrayBuffer(1 << 20);
const bytes = new Uint8Array(buffer);
for (let i = 0; i < bytes.length; i++) bytes[i] = i & 255;
let sum = 0;
for (let i = 0; i < bytes.length; i++) sum += bytes[i];
check(sum === 127.5 * (1 << 20), "a megabyte written and read");
const view = new DataView(buffer);
view.setFloat64(8, Math.PI, true);
check(new Float64Array(buffer, 8, 1)[0] === Math.PI, "DataView and Float64Array share memory");
view.setUint32(0, 0x01020304, false);
check(bytes[0] === 1 && bytes[3] === 4, "big-endian");
const f32 = Float32Array.of(1.5, 2.5, 3.5);
check(f32.map(x => x * 2).join() === "3,5,7" && f32.toReversed()[0] === 3.5, "methods");
const rab = new ArrayBuffer(8, { maxByteLength: 64 });
const grows = new Uint8Array(rab);
rab.resize(32);
check(grows.length === 32 && rab.byteLength === 32, "a resizable buffer");
const moved = rab.transfer(16);
check(rab.detached && moved.byteLength === 16, "transfer detaches");
const big = new BigInt64Array(2); big[0] = -1n;
check(new BigUint64Array(big.buffer)[0] === 2n ** 64n - 1n, "BigInt64Array");
const shared = new SharedArrayBuffer(16); const ia = new Int32Array(shared);
check(Atomics.add(ia, 0, 5) === 0 && Atomics.load(ia, 0) === 5, "Atomics");
const many = [];
for (let i = 0; i < 2000; i++) many.push(new Uint8Array(4096 + i));
check(many[1999].length === 6095, "many buffers");
check(new Float16Array([1.5, 65504])[1] === 65504, "Float16Array");
print("typedarrays: PASS");
