// promises.js - promises, async functions and the job queue (ports/jsc,
// webkit-1). Prints "promises: PASS" from the last job, or throws.
function check(ok, what) { if (!ok) throw new Error("FAILED: " + what); }
const order = [];
Promise.resolve().then(() => order.push("micro"));
order.push("sync");
async function add(a, b) { await null; return a + b; }
async function main() {
    check(await add(2, 3) === 5, "await");
    check(order.join() === "sync,micro", "the job order");
    const all = await Promise.all([1, add(1, 1), Promise.resolve(3)]);
    check(all.join() === "1,2,3", "Promise.all");
    const settled = await Promise.allSettled([Promise.reject(new Error("x")), 4]);
    check(settled[0].status === "rejected" && settled[1].value === 4, "allSettled");
    check(await Promise.any([Promise.reject(1), Promise.resolve(2)]) === 2, "Promise.any");
    async function* ticks() { for (let i = 0; i < 3; i++) { await null; yield i; } }
    let total = 0;
    for await (const t of ticks()) total += t;
    check(total === 3, "async generators");
    const { promise, resolve } = Promise.withResolvers();
    setTimeout(() => resolve("late"), 10);
    check(await promise === "late", "setTimeout and withResolvers");
    let chain = Promise.resolve(0);
    for (let i = 0; i < 10000; i++) chain = chain.then(v => v + 1);
    check(await chain === 10000, "a long chain");
    print("promises: PASS");
}
main().catch(e => { print(e); throw e; });
