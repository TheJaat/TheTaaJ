// gc-stress.js - the collector stopping many threads (ports/jsc,
// webkit-1; docs/design/jsc.md section 7). Run with
// --collectContinuously=true: six agents (each its own thread and VM,
// and its own continuous collector) and the main thread allocate trees
// and check them while their collectors stop and scan them. Prints
// "gc-stress: PASS", or throws.
function check(ok, what) { if (!ok) throw new Error("FAILED: " + what); }
const AGENTS = 6, ROUNDS = 40;
const work = `
function tree(d) { return d === 0 ? { v: 1 } : { l: tree(d - 1), r: tree(d - 1), s: "n" + d }; }
function count(t) { return t.v === 1 ? 1 : count(t.l) + count(t.r); }
$262.agent.receiveBroadcast(function (sab) {
    let ok = 0;
    for (let i = 0; i < ${ROUNDS}; i++) {
        const keep = [];
        for (let j = 0; j < 8; j++) keep.push(tree(10));
        let leaves = 0;
        for (const t of keep) leaves += count(t);
        if (leaves === 8 * 1024) ok++;
        keep.push(new Uint8Array(1 << 16));
    }
    $262.agent.report(String(ok));
    $262.agent.leaving();
});`;
for (let i = 0; i < AGENTS; i++) $262.agent.start(work);
$262.agent.broadcast(new SharedArrayBuffer(8));
function tree(d) { return d === 0 ? { v: 1 } : { l: tree(d - 1), r: tree(d - 1), s: "m" + d }; }
function count(t) { return t.v === 1 ? 1 : count(t.l) + count(t.r); }
let mine = 0;
for (let i = 0; i < ROUNDS; i++) {
    const t = tree(12);
    gc();
    if (count(t) === 4096) mine++;
}
check(mine === ROUNDS, "the main thread's trees");
let reports = 0;
while (reports < AGENTS) {
    const r = $262.agent.getReport();
    if (r === null) { $262.agent.sleep(5); continue; }
    check(r === String(ROUNDS), "an agent's trees: " + r);
    reports++;
}
print("gc-stress: PASS");
