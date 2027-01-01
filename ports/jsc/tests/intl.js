// intl.js - Date and Intl on ICU's data (ports/jsc, webkit-1), run
// with TZ=UTC. Prints "intl: PASS", or throws.
function check(ok, what) { if (!ok) throw new Error("FAILED: " + what + ""); }
const d = new Date(Date.UTC(2026, 11, 31, 23, 59, 58));
check(d.toISOString() === "2026-12-31T23:59:58.000Z", "toISOString");
check(Date.parse("2027-01-01T00:00:00Z") === 1798761600000, "Date.parse");
check(d.getTimezoneOffset() === 0, "TZ=UTC");
check(new Intl.DateTimeFormat("en-US", { timeZone: "UTC", dateStyle: "long" }).format(d) === "December 31, 2026", "DateTimeFormat en-US");
check(new Intl.DateTimeFormat("de-DE", { timeZone: "UTC", dateStyle: "long" }).format(d) === "31. Dezember 2026", "DateTimeFormat de-DE");
check(new Intl.DateTimeFormat("ja-JP", { timeZone: "Asia/Tokyo", hour: "numeric", hourCycle: "h23" }).format(d).startsWith("8"), "a time zone from ICU's data");
check(new Intl.NumberFormat("en-IN").format(12345678.9) === "1,23,45,678.9", "NumberFormat en-IN");
check(new Intl.NumberFormat("de-DE", { style: "currency", currency: "EUR" }).format(1234.5) === "1.234,50\u00a0€", "currency");
check(["ä", "a", "z"].sort(new Intl.Collator("de").compare).join("") === "aäz", "Collator de");
check(["ä", "a", "z"].sort(new Intl.Collator("sv").compare).join("") === "azä", "Collator sv");
check(new Intl.PluralRules("ar").select(3) === "few", "PluralRules ar");
check(new Intl.RelativeTimeFormat("en").format(-1, "day") === "1 day ago", "RelativeTimeFormat");
check(new Intl.ListFormat("en", { type: "conjunction" }).format(["a", "b", "c"]) === "a, b, and c", "ListFormat");
const seg = [...new Intl.Segmenter("en", { granularity: "word" }).segment("Hello, world!")].filter(s => s.isWordLike);
check(seg.length === 2, "Segmenter");
check((1234.5).toLocaleString("fr-FR") === "1\u202f234,5", "toLocaleString fr-FR");
check(new Intl.DisplayNames(["en"], { type: "region" }).of("JP") === "Japan", "DisplayNames");
check(Intl.supportedValuesOf("timeZone").includes("Europe/Berlin"), "the time zones");
check("I".localeCompare("ı", "tr") !== 0 && "a".localeCompare("B", "en", { sensitivity: "base" }) < 0, "localeCompare");
print("intl: PASS");
