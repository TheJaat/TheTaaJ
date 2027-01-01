// bench.js - LLInt's speed (ports/jsc, webkit-1; docs/design/jsc.md
// section 7): each file given after "--" run three times, each in a
// fresh global object (jsc's run()), timed by preciseTime. Prints
// "bench FILE MS1 MS2 MS3" per file, then "bench total MS" of runs 2
// and 3 (the first pays the process's first touches). The same script
// runs on TheTaaJ and on the host's jsc, built the same way.
let total = 0;
for (const file of arguments) {
    const times = [];
    for (let i = 0; i < 3; i++) {
        const start = preciseTime();
        run(file);
        times.push((preciseTime() - start) * 1000);
    }
    total += times[1] + times[2];
    print("bench " + file + " " + times.map(t => t.toFixed(1)).join(" "));
}
print("bench total " + total.toFixed(1));
