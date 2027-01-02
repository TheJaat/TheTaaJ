#!/usr/bin/env python3
"""i18n.py - the translations' tooling (K307, i18n-1; docs/design/translation.md).

    i18n.py extract [POT]          the strings of locale/SOURCES' files into
                                   locale/taaj.pot (or POT)
    i18n.py check                  the .pot in step with the sources, every
                                   locale/*.po valid and its placeholders
                                   matching; de.po complete
    i18n.py compile PO MO          a .po written as a GNU .mo
    i18n.py pseudo POT PO          the pseudo-locale en@pseudo from the .pot
    i18n.py selftest               this script's own tests

Host Python only, no module from outside: the host has no msgfmt or
xgettext, and the build must not need them (as it does not need tic).

What extraction finds, in Rust: the string literal of tr!, trc!, trn!,
trf!, trnf!, tr_noop! (with or without a path before them: intl::tr!),
and dtr(intl::SYSTEM, "...") / dtr(SYSTEM, "..."); in an entry file
(gui/apps/*.entry), its `name` line. A trf! or trnf! whose named
arguments are not its string's placeholders is refused - a translation
of it could never be filled right.
"""
import glob
import os
import re
import struct
import sys

ROOT = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
LOCALE = os.path.join(ROOT, "locale")
POT = os.path.join(LOCALE, "taaj.pot")

HEADER = (
    "Project-Id-Version: TheTaaJ\n"
    "Report-Msgid-Bugs-To: \n"
    "Language: \n"
    "MIME-Version: 1.0\n"
    "Content-Type: text/plain; charset=UTF-8\n"
    "Content-Transfer-Encoding: 8bit\n"
    "Plural-Forms: nplurals=2; plural=(n != 1);\n"
)

# ---- Rust literals ----------------------------------------------------------

LITERAL = r'"((?:[^"\\]|\\[\s\S])*)"'
MACRO = re.compile(r'\b(tr|trc|trn|trf|trnf|tr_noop)!\s*\(')
DTR = re.compile(r'\bdtr\s*\(\s*(?:intl::)?SYSTEM\s*,\s*' + LITERAL)


def unescape(text):
    out, i = [], 0
    while i < len(text):
        c = text[i]
        if c != "\\":
            out.append(c)
            i += 1
            continue
        n = text[i + 1]
        if n == "u":
            end = text.index("}", i)
            out.append(chr(int(text[i + 3:end], 16)))
            i = end + 1
            continue
        if n == "x":
            out.append(chr(int(text[i + 2:i + 4], 16)))
            i += 4
            continue
        if n == "\n":
            # A line continuation: the newline and the next line's
            # leading white space are not in the string.
            i += 2
            while i < len(text) and text[i] in " \t\r\n":
                i += 1
            continue
        if n not in "ntr0\\\"'":
            raise ValueError(f"\\{n}: an escape this does not read")
        out.append({"n": "\n", "t": "\t", "r": "\r", "0": "\0", "\\": "\\", '"': '"', "'": "'"}[n])
        i += 2
    return "".join(out)


def arguments(source, start):
    """The text of a macro's arguments from `start` (after its '('), to
    its ')', and where that is."""
    depth, i, quote = 1, start, False
    while i < len(source):
        c = source[i]
        if quote:
            if c == "\\":
                i += 1
            elif c == '"':
                quote = False
        elif c == '"':
            quote = True
        elif c in "([{":
            depth += 1
        elif c in ")]}":
            depth -= 1
            if depth == 0:
                return source[start:i]
        i += 1
    raise ValueError("a macro not closed")


def top_level_names(text):
    """The `name =` arguments at the top level of a macro's arguments."""
    names, depth, quote, i, start = [], 0, False, 0, 0
    parts = []
    while i < len(text):
        c = text[i]
        if quote:
            if c == "\\":
                i += 1
            elif c == '"':
                quote = False
        elif c == '"':
            quote = True
        elif c in "([{":
            depth += 1
        elif c in ")]}":
            depth -= 1
        elif c == "," and depth == 0:
            parts.append(text[start:i])
            start = i + 1
        i += 1
    parts.append(text[start:])
    for part in parts:
        m = re.match(r"\s*([A-Za-z_][A-Za-z0-9_]*)\s*=(?!=)", part)
        if m:
            names.append(m.group(1))
    return names


def placeholders(text):
    """A message's {name} placeholders ("" for {}), sorted, with repeats;
    and how many other { and } it has - as intl::placeholder::names."""
    names, other_open, other_close, i = [], 0, 0, 0
    while i < len(text):
        if text.startswith("{{", i) or text.startswith("}}", i):
            i += 2
            continue
        if text[i] == "{":
            m = re.match(r"\{([A-Za-z0-9_]*)\}", text[i:])
            if m:
                names.append(m.group(1))
                i += len(m.group(0))
                continue
            other_open += 1
        elif text[i] == "}":
            other_close += 1
        i += 1
    return sorted(names), other_open, other_close


def braces_match(original, translation, part):
    """intl::placeholder::braces_match, for the .po check."""
    theirs, o1, c1 = placeholders(original)
    ours, o2, c2 = placeholders(translation)
    if (o1, c1) != (o2, c2):
        return False
    within = all(1 <= ours.count(n) <= theirs.count(n) for n in set(ours))
    return within if part else within and set(theirs) == set(ours)


def extract_rust(path, rel, found):
    source = open(path, encoding="utf-8").read()
    line_of = lambda at: source.count("\n", 0, at) + 1
    for m in MACRO.finditer(source):
        kind = m.group(1)
        text = arguments(source, m.end())
        literals = [unescape(x) for x in re.findall(LITERAL, text)]
        where = f"{rel}:{line_of(m.start())}"
        if not literals or not text.lstrip().startswith('"'):
            raise SystemExit(f"{where}: {kind}! without a string literal first")
        context, plural = None, None
        if kind == "trc":
            context, msgid = literals[0], literals[1]
        elif kind in ("trn", "trnf"):
            msgid, plural = literals[0], literals[1]
        else:
            msgid = literals[0]
        if kind in ("trf", "trnf"):
            given = set(top_level_names(text))
            wanted = set(placeholders(msgid)[0]) | (set(placeholders(plural)[0]) if plural else set())
            if given != wanted:
                raise SystemExit(f"{where}: {kind}! gives {sorted(given)} for {sorted(wanted)} in {msgid!r}")
        add(found, context, msgid, plural, where)
    for m in DTR.finditer(source):
        add(found, None, unescape(m.group(1)), None, f"{rel}:{line_of(m.start())}")


def extract_entry(path, rel, found):
    for n, line in enumerate(open(path, encoding="utf-8"), 1):
        words = line.split(None, 1)
        if len(words) == 2 and words[0] == "name":
            add(found, None, words[1].strip(), None, f"{rel}:{n}")


def add(found, context, msgid, plural, where):
    if not msgid:
        raise SystemExit(f"{where}: an empty message (it would look up the header)")
    key = (context, msgid)
    entry = found.setdefault(key, {"plural": plural, "places": []})
    if entry["plural"] != plural:
        raise SystemExit(f"{where}: {msgid!r} both with and without the plural {plural!r}")
    entry["places"].append(where)


def sources():
    paths = []
    for line in open(os.path.join(LOCALE, "SOURCES"), encoding="utf-8"):
        line = line.split("#", 1)[0].strip()
        if line:
            matched = sorted(glob.glob(os.path.join(ROOT, line)))
            if not matched:
                raise SystemExit(f"locale/SOURCES: {line} matches nothing")
            paths.extend(matched)
    return paths


def extract():
    found = {}
    for path in sources():
        rel = os.path.relpath(path, ROOT)
        (extract_entry if path.endswith(".entry") else extract_rust)(path, rel, found)
    return found


# ---- .po ----------------------------------------------------------------------

def quote(text):
    if any(ord(c) < 0x20 and c not in "\t\n" for c in text):
        raise SystemExit(f"{text!r}: a control character in a message")
    body = text.replace("\\", "\\\\").replace('"', '\\"').replace("\t", "\\t").replace("\n", "\\n")
    return f'"{body}"'


def write_po(found, header, translations=None):
    out = ['msgid ""', "msgstr " + quote(header) if "\n" not in header.rstrip("\n") else 'msgstr ""']
    if out[-1] == 'msgstr ""':
        out.extend(quote(line + "\n") for line in header.rstrip("\n").split("\n"))
    for (context, msgid) in sorted(found, key=lambda k: ((k[0] or ""), k[1])):
        entry = found[(context, msgid)]
        out.append("")
        for where in entry["places"]:
            out.append(f"#: {where}")
        if context is not None:
            out.append("msgctxt " + quote(context))
        out.append("msgid " + quote(msgid))
        forms = (translations or {}).get((context, msgid))
        if entry["plural"] is not None:
            out.append("msgid_plural " + quote(entry["plural"]))
            for n in range(2 if forms is None else len(forms)):
                out.append(f"msgstr[{n}] " + quote(forms[n] if forms else ""))
        else:
            out.append("msgstr " + quote(forms[0] if forms else ""))
    return "\n".join(out) + "\n"


def parse_po(path):
    """A .po's entries: {(context, msgid): {plural, forms, fuzzy, obsolete}},
    and its header text."""
    entries, header = {}, None
    cur, field, fuzzy = {}, None, False

    def finish():
        nonlocal cur, fuzzy, header
        if "msgid" in cur:
            key = (cur.get("msgctxt"), cur["msgid"])
            forms = [cur[k] for k in sorted(k for k in cur if k.startswith("msgstr"))]
            if cur["msgid"] == "" and cur.get("msgctxt") is None:
                header = forms[0] if forms else ""
            else:
                if key in entries:
                    raise SystemExit(f"{path}: {cur['msgid']!r} twice")
                entries[key] = {"plural": cur.get("msgid_plural"), "forms": forms, "fuzzy": fuzzy, "obsolete": cur.get("obsolete", False)}
        cur, fuzzy = {}, False

    for number, raw in enumerate(open(path, encoding="utf-8", newline="\n"), 1):
        line = raw.rstrip("\n")
        obsolete = line.startswith("#~")
        if obsolete:
            line = line[2:].lstrip()
        if not line.strip():
            finish()
            continue
        if line.startswith("#"):
            # A comment after an entry's msgstr starts the next entry,
            # blank line or not: its flags are the next one's.
            if any(k.startswith("msgstr") for k in cur):
                finish()
            if line.startswith("#,") and "fuzzy" in line:
                fuzzy = True
            continue
        m = re.match(r'(msgctxt|msgid_plural|msgid|msgstr(?:\[\d\])?)\s+(".*")$', line)
        if m:
            name = m.group(1)
            if name in ("msgctxt", "msgid") and ("msgstr" in cur or any(k.startswith("msgstr") for k in cur)):
                finish()
            if name == "msgstr":
                name = "msgstr[0]"
            field = name
            cur[field] = unescape_po(m.group(2), path, number)
            if obsolete:
                cur["obsolete"] = True
        elif line.startswith('"') and field:
            cur[field] += unescape_po(line, path, number)
        else:
            raise SystemExit(f"{path}:{number}: not a .po line: {line!r}")
    finish()
    if header is None:
        raise SystemExit(f"{path}: no header")
    return entries, header


def unescape_po(text, path, number):
    if not (len(text) >= 2 and text[0] == '"' and text[-1] == '"'):
        raise SystemExit(f"{path}:{number}: not a quoted string")
    body, out, i = text[1:-1], [], 0
    while i < len(body):
        c = body[i]
        if c == "\\":
            n = body[i + 1] if i + 1 < len(body) else ""
            if n not in ("n", "t", '"', "\\"):
                raise SystemExit(f"{path}:{number}: \\{n}: an escape this does not read")
            out.append({"n": "\n", "t": "\t", '"': '"', "\\": "\\"}[n])
            i += 2
        else:
            out.append(c)
            i += 1
    return "".join(out)


def nplurals(header):
    m = re.search(r"nplurals\s*=\s*(\d+)", header)
    return int(m.group(1)) if m else 2


# ---- .mo ----------------------------------------------------------------------

def mo_bytes(entries, header):
    """A GNU .mo: originals sorted by their bytes up to the first NUL, no
    hash table - as intl::mo reads."""
    items = [(b"", header.encode())]
    for (context, msgid), e in entries.items():
        if e["obsolete"] or e["fuzzy"] or not e["forms"] or not all(e["forms"]):
            continue
        key = ((context + "\x04") if context is not None else "") + msgid
        original = key + ("\0" + e["plural"] if e["plural"] is not None else "")
        items.append((original.encode(), "\0".join(e["forms"]).encode()))
    items.sort(key=lambda kv: kv[0].split(b"\0", 1)[0])
    n = len(items)
    base = 28 + 16 * n
    head = struct.pack("<7I", 0x950412DE, 0, n, 28, 28 + 8 * n, 0, base)
    originals, translations, strings = b"", b"", b""
    for original, translation in items:
        originals += struct.pack("<2I", len(original), base + len(strings))
        strings += original + b"\0"
    for original, translation in items:
        translations += struct.pack("<2I", len(translation), base + len(strings))
        strings += translation + b"\0"
    return head + originals + translations + strings


# ---- the pseudo-locale --------------------------------------------------------

ACCENTS = str.maketrans("aceinouyACEINOUY", "áçéíñóúýÁÇÉÍÑÓÚÝ")
KEEP = re.compile(r"\{\{|\}\}|\{[A-Za-z0-9_]*\}|%[-0+ #]*(?:\*|\d+)?(?:\.(?:\*|\d+))?(?:hh|ll|[hlzjtL])?[diuxXocspfFeEgGaA%]")


def pseudo_text(text):
    """[Ṕséúdó ~~~]: accents on the letters, placeholders and directives
    as they are, 40% longer, bracketed - a string cut short, or one
    never translated, shows."""
    out, at = [], 0
    for m in KEEP.finditer(text):
        out.append(text[at:m.start()].translate(ACCENTS))
        out.append(m.group(0))
        at = m.end()
    out.append(text[at:].translate(ACCENTS))
    body = "".join(out)
    pad = max(1, (len(text) * 4 + 9) // 10 - 2)
    # A newline stays where it is: the padding goes before the last one.
    return "[" + body + " " + "~" * pad + "]" if "\n" not in text else "[" + body + "]"


def pseudo(pot_path, po_path):
    entries, _ = parse_po(pot_path)
    found = {k: {"plural": e["plural"], "places": []} for k, e in entries.items()}
    translations = {}
    for (context, msgid), e in entries.items():
        forms = [pseudo_text(msgid)] if e["plural"] is None else [pseudo_text(msgid), pseudo_text(e["plural"])]
        translations[(context, msgid)] = forms
    header = HEADER.replace("Language: \n", "Language: en@pseudo\n")
    open(po_path, "w", encoding="utf-8").write("# The pseudo-locale (K307): made by tools/i18n.py pseudo - not by hand.\n" + write_po(found, header, translations))


# ---- the check ---------------------------------------------------------------

def check(complete=("de",)):
    wanted = write_po(extract(), HEADER)
    have = open(POT, encoding="utf-8").read() if os.path.exists(POT) else ""
    if have != wanted:
        raise SystemExit("locale/taaj.pot is not what the sources say: run `python3 tools/i18n.py extract` and commit it")
    pot, _ = parse_po(POT)
    for path in sorted(glob.glob(os.path.join(LOCALE, "*.po"))):
        name = os.path.basename(path)[:-3]
        entries, header = parse_po(path)
        if "charset=UTF-8" not in header:
            raise SystemExit(f"{name}.po: its header must say charset=UTF-8")
        forms = nplurals(header)
        missing = untranslated = fuzzy = 0
        for key, e in entries.items():
            if e["obsolete"]:
                continue
            if key not in pot:
                raise SystemExit(f"{name}.po: {key[1]!r} is not in taaj.pot (mark it obsolete, #~, or remove it)")
            if e["plural"] != pot[key]["plural"]:
                raise SystemExit(f"{name}.po: {key[1]!r}: its plural is not the .pot's")
            if e["fuzzy"]:
                fuzzy += 1
            if not all(e["forms"]):
                untranslated += 1
                continue
            if e["plural"] is not None and len(e["forms"]) != forms:
                raise SystemExit(f"{name}.po: {key[1]!r}: {len(e['forms'])} forms, the header says {forms}")
            for n, form in enumerate(e["forms"]):
                original = key[1] if e["plural"] is None else e["plural"]
                if not braces_match(original, form, e["plural"] is not None):
                    raise SystemExit(f"{name}.po: {key[1]!r}: the placeholders of {form!r} are not the original's")
        for key in pot:
            if key not in entries:
                missing += 1
        print(f"{name}.po: {len(entries)} entries, {missing} missing, {untranslated} untranslated, {fuzzy} fuzzy")
        if name in complete and (missing or untranslated or fuzzy):
            raise SystemExit(f"{name}.po must be complete")


# ---- its own tests ------------------------------------------------------------

def selftest():
    import tempfile
    d = tempfile.mkdtemp(prefix="i18n-selftest-")
    src = os.path.join(d, "a.rs")
    open(src, "w").write(
        'let a = tr!("Back");\n'
        'let b = intl::trf!("Remove {name}?", name = x.y(1, 2));\n'
        'let c = trnf!("{n} file", "{n} files", n, n = n);\n'
        'let d = trc!("menu", "Open");\n'
        'const E: &str = intl::tr_noop!("Pointer \\"speed\\"\\n");\n'
        'let f = intl::dtr(intl::SYSTEM, ", button");\n'
        'let g = tr!("Back");\n'
        'let h = tr!("Long \\\n        line");\n'
    )
    found = {}
    extract_rust(src, "a.rs", found)
    assert set(found) == {(None, "Back"), (None, "Remove {name}?"), (None, "{n} file"), ("menu", "Open"), (None, 'Pointer "speed"\n'), (None, ", button"), (None, "Long line")}, found
    assert found[(None, "Back")]["places"] == ["a.rs:1", "a.rs:7"]
    assert found[(None, "{n} file")]["plural"] == "{n} files"
    bad = os.path.join(d, "b.rs")
    open(bad, "w").write('let b = trf!("Remove {name}?", path = p);\n')
    try:
        extract_rust(bad, "b.rs", {})
        raise AssertionError("a trf! with the wrong names was taken")
    except SystemExit as e:
        assert "gives ['path']" in str(e), e
    # A .po written, read back, compiled, and the .mo read back.
    translations = {(None, "Back"): ["Zurück"], (None, "{n} file"): ["{n} Datei", "{n} Dateien"], ("menu", "Open"): ["Öffnen"]}
    po = os.path.join(d, "de.po")
    open(po, "w", encoding="utf-8").write(write_po(found, HEADER, translations))
    entries, header = parse_po(po)
    assert entries[(None, "Back")]["forms"] == ["Zurück"] and entries[(None, 'Pointer "speed"\n')]["forms"] == [""]
    assert header == HEADER
    mo = mo_bytes(entries, header)
    magic, rev, n, o, t = struct.unpack("<5I", mo[:20])
    assert (magic, rev, n) == (0x950412DE, 0, 4), (magic, rev, n)
    keys = []
    for i in range(n):
        length, offset = struct.unpack("<2I", mo[o + 8 * i:o + 8 * i + 8])
        keys.append(mo[offset:offset + length])
    assert keys == sorted(keys, key=lambda k: k.split(b"\0")[0]) and keys[0] == b"" and b"menu\x04Open" in keys and b"{n} file\0{n} files" in keys
    # Placeholders, as the reader checks them.
    assert braces_match("Remove {name}?", "{name} entfernen?", False)
    assert not braces_match("Remove {name}?", "Entfernen?", False)
    assert braces_match("{n} files", "eine Datei", True)
    assert not braces_match("{x}", "{x}{x}", False)
    # Escapes (the code review's finding 10).
    assert unescape("a\\x41\\\n    b\\u{e9}") == "aAb\u00e9"
    bad_po = os.path.join(d, "bad.po")
    open(bad_po, "w").write('msgid ""\nmsgstr "x\\"\n')
    try:
        parse_po(bad_po)
        raise AssertionError("a lone backslash was taken")
    except SystemExit as e:
        assert "escape" in str(e), e
    # A fuzzy flag after an entry with no blank line: the next entry's.
    flags = os.path.join(d, "flags.po")
    open(flags, "w", encoding="utf-8").write('msgid ""\nmsgstr "Language: de\\n"\n\nmsgid "a"\nmsgstr "A"\n#, fuzzy\nmsgid "b"\nmsgstr "B"\n')
    got, _ = parse_po(flags)
    assert not got[(None, "a")]["fuzzy"] and got[(None, "b")]["fuzzy"], got
    # The pseudo-locale keeps placeholders and directives.
    p = pseudo_text("Remove {name}? 50%d {{x}}")
    assert "{name}" in p and "%d" in p and "{{x}}" in p and p.startswith("[Rémóvé") and p.endswith("]"), p
    assert len(pseudo_text("Settings")) >= len("Settings") * 1.4, pseudo_text("Settings")
    assert braces_match("Remove {name}?", pseudo_text("Remove {name}?"), False)
    print("i18n selftest: ok")


def main(argv):
    if len(argv) >= 2 and argv[1] == "extract":
        out = argv[2] if len(argv) > 2 else POT
        open(out, "w", encoding="utf-8").write(write_po(extract(), HEADER))
    elif argv[1:] == ["check"]:
        check()
    elif len(argv) == 4 and argv[1] == "compile":
        entries, header = parse_po(argv[2])
        data = mo_bytes(entries, header)
        with open(argv[3] + ".new", "wb") as f:
            f.write(data)
        os.replace(argv[3] + ".new", argv[3])
    elif len(argv) == 4 and argv[1] == "pseudo":
        pseudo(argv[2], argv[3])
    elif argv[1:] == ["selftest"]:
        selftest()
    else:
        print(__doc__, file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
