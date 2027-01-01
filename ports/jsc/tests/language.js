// language.js - the basic language on LLInt (ports/jsc, webkit-1).
// Prints "language: PASS" and exits 0, or throws.
function check(ok, what) { if (!ok) throw new Error("FAILED: " + what); }
let n = 0;
for (let i = 0; i < 100000; i++) n += i % 7;
check(n === 299995, "a loop");
class Shape { constructor(w) { this.w = w; } area() { return this.w * this.w; } }
class Wide extends Shape { area() { return super.area() * 2; } }
check(new Wide(3).area() === 18, "classes and super");
const { a, ...rest } = { a: 1, b: 2, c: 3 };
check(a === 1 && rest.b === 2 && Object.keys(rest).length === 2, "destructuring and rest");
function* count(k) { for (let i = 0; i < k; i++) yield i; }
check([...count(5)].join() === "0,1,2,3,4", "generators and spread");
const m = new Map([[1, "one"], [2, "two"]]);
const s = new Set("abracadabra");
check(m.get(2) === "two" && s.size === 5, "Map and Set");
const w = new WeakMap(); const key = {}; w.set(key, 9);
check(w.get(key) === 9, "WeakMap");
check(`${1 + 1}x` === "2x" && String.raw`a\n` === "a\\n", "template strings");
check(10n ** 30n === 1000000000000000000000000000000n && (2n ** 64n - 1n).toString(16) === "ffffffffffffffff", "BigInt");
check(JSON.stringify(JSON.parse('{"x":[1,2,{"y":null}]}')) === '{"x":[1,2,{"y":null}]}', "JSON");
const p = new Proxy({}, { get: (t, k) => k.toString().length });
check(p.hello === 5, "Proxy");
check(Reflect.ownKeys({ [Symbol.iterator]: 1, z: 2 }).length === 2, "Reflect and symbols");
let caught = false;
try { null.x; } catch (e) { caught = e instanceof TypeError; }
check(caught, "exceptions");
check([3, 1, 2].toSorted().join() === "1,2,3" && [1, 2, 3].at(-1) === 3, "newer Array methods");
check(Object.groupBy([1, 2, 3, 4], x => x % 2 ? "odd" : "even").odd.length === 2, "Object.groupBy");
label: for (let i = 0; i < 3; i++) { for (;;) { continue label; } }
function deep(k) { return k === 0 ? 0 : 1 + deep(k - 1); }
check(deep(10000) === 10000, "recursion 10000 deep");
let overflowed = false;
try { (function f() { f(); })(); } catch (e) { overflowed = e instanceof RangeError; }
check(overflowed, "stack overflow is a RangeError");
check(Math.max(...Array.from({ length: 1000 }, (_, i) => i)) === 999, "Array.from and Math");
check((0.1 + 0.2).toFixed(2) === "0.30" && Number.parseFloat("1e-7") === 1e-7 && (123.456).toPrecision(4) === "123.5", "numbers");
check("ß".toUpperCase() === "SS" && "İ".toLowerCase().length === 2 && "\u00e9".normalize("NFD").length === 2, "string case and normalization");
print("language: PASS");
