// regexp.js - Yarr, JSC's regular expressions, interpreted (no JIT)
// (ports/jsc, webkit-1). Prints "regexp: PASS", or throws.
function check(ok, what) { if (!ok) throw new Error("FAILED: " + what); }
check(/(\d{4})-(\d{2})-(\d{2})/.exec("on 2027-01-01.")[2] === "01", "groups");
check("2027-01-01".replace(/(?<y>\d+)-(?<m>\d+)-(?<d>\d+)/, "$<d>.$<m>.$<y>") === "01.01.2027", "named groups");
check(/(?<=\$)\d+/.exec("cost $42")[0] === "42" && !/(?<!\$)\b42/.test("$42"), "lookbehind");
check(/\p{Script=Greek}+/u.exec("abc αβγ")[0] === "αβγ", "Unicode properties");
check(/[\p{L}--[a-z]]/v.test("A") && !/[\p{L}--[a-z]]/v.test("a"), "the v flag's set difference");
check([..."a1b22c333".matchAll(/\d+/g)].map(m => m[0]).join() === "1,22,333", "matchAll");
check(/a.c/s.test("a\nc") && !/a.c/.test("a\nc"), "dotAll");
check(/^.$/u.test("😀") && !/^.$/.test("😀"), "the u flag and surrogates");
const r = /o/dg; r.exec("foo");
check(r.lastIndex === 2, "lastIndex");
check(/(a)|b/d.exec("b").indices[1] === undefined, "match indices");
check("x".repeat(20000).replace(/x/g, "y").length === 20000, "a long global replace");
check(/^(a+)+$/.test("a".repeat(24)), "nested quantifiers");
check(/(?i:a)b/.test("Ab") && !/(?i:a)b/.test("AB"), "modifiers");
check("A-B_C".split(/[-_]/).length === 3, "split");
print("regexp: PASS");
