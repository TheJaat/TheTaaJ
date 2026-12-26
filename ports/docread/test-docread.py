"""test-docread.py - docread's host tests (make docread-host-test).

    usage: test-docread.py DOCREAD WORKDIR [WORDGRINDER]

DOCREAD is the host build (make docread-host: AddressSanitizer and
UndefinedBehaviorSanitizer, so a memory error or a leak fails the run).
The sample (docs.py) as .odt and as .docx must come out as docs.py's
Markdown and text, byte for byte. Then every limit of docread.h is
crossed by a document of its own, and each must be refused naming that
limit; the hostile archives (a zip bomb, nested entities, an external
entity, deep nesting, huge attributes, a truncated zip, a bad CRC, a
lying directory, unsafe names, ...) must be refused, and none may crash
it. With WORDGRINDER (make wordgrinder-host), a document WordGrinder
itself wrote as .odt is read too: a file from a program that is not
these tests."""

import io
import os
import struct
import subprocess
import sys
import zipfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import docs  # noqa: E402

DOCREAD = sys.argv[1]
WORK = sys.argv[2]
WORDGRINDER = sys.argv[3] if len(sys.argv) > 3 else None
os.makedirs(WORK, exist_ok=True)
failures = []
count = 0


def run(name, data, *args):
    path = os.path.join(WORK, "".join(c if c.isalnum() or c in "-." else "_" for c in name))
    with open(path, "wb") as f:
        f.write(data)
    env = dict(os.environ, ASAN_OPTIONS="detect_leaks=1:abort_on_error=0", UBSAN_OPTIONS="halt_on_error=1")
    p = subprocess.run([DOCREAD, *args, path], capture_output=True, timeout=120, env=env)
    return p.returncode, p.stdout.decode("utf-8", "replace"), p.stderr.decode("utf-8", "replace")


def check(what, ok, detail=""):
    global count
    count += 1
    if not ok:
        failures.append(f"{what}: {detail}")
        print(f"FAIL {what}: {detail}")


def same(what, data, expected, *args):
    rc, out, err = run(what.replace(" ", "-"), data, *args)
    check(what, rc == 0 and out == expected, f"rc {rc}, stderr {err.strip()!r}\n--- got\n{out}--- wanted\n{expected}")


def refused(what, data, needle, *args):
    """Refused with status 1 and NEEDLE in its reason; never a crash or a
    sanitizer's report."""
    rc, out, err = run(what.replace(" ", "-"), data, *args)
    sane = "Sanitizer" not in err and "runtime error" not in err
    check(what, rc == 1 and needle in err and out == "" and sane, f"rc {rc}, stderr {err.strip()[:600]!r}, {len(out)} bytes out")


# The sample, both formats, both outputs.
same("odt markdown", docs.odt(), docs.EXPECTED_MD)
same("odt text", docs.odt(), docs.EXPECTED_TEXT, "-t")
same("docx markdown", docs.docx(), docs.EXPECTED_MD)
same("docx text", docs.docx(), docs.EXPECTED_TEXT, "-t")
# Without its optional parts: no styles (no bold from a named style, the
# lists bulleted), no numbering, no footnotes.
same("docx bare", docs.docx(styles=None, numbering=None, footnotes=None,
                            document=docs.docx_body(docs.w_para(docs.w_run("Title"), style="Heading1")
                                                    + docs.w_para(docs.w_run("item"), num=(2, 0)))),
     "# Title\n\n- item\n")
same("odt no styles.xml", docs.zip_of([("content.xml", docs.odt_body("<text:p>Just text.</text:p>"))]), "Just text.\n")
# Markdown's escapes: a line that would start a list or a heading.
same("escapes", docs.odt(docs.odt_body("<text:p>- not a list</text:p><text:p>1. not numbered</text:p><text:p># not a heading</text:p>"
                                       "<text:p>a <text:span text:style-name=\"T1\">bold </text:span>word</text:p>")),
     "\\- not a list\n\n1\\. not numbered\n\n\\# not a heading\n\na **bold** word\n")
# Two footnotes, numbered in order; ODF white space (text:s, a tab).
same("footnotes", docs.odt(docs.odt_body(
    "<text:p>One<text:note><text:note-citation>a</text:note-citation><text:note-body><text:p>First.</text:p></text:note-body></text:note>"
    " two<text:note><text:note-body><text:p>Second</text:p><text:p>in two paragraphs.</text:p></text:note-body></text:note>.</text:p>"
    "<text:p>a<text:s text:c=\"3\"/>b<text:tab/>c</text:p>")),
     "One[^1] two[^2].\n\na   b\tc\n\n[^1]: First.\n\n[^2]: Second in two paragraphs.\n")
# Word: a line end inside w:t is a space; a break in a footnote too.
same("docx line ends", docs.docx(docs.docx_body(docs.w_para('<w:r><w:t>a\nb</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r>')),
                                 footnotes=docs.DOCX_FOOTNOTES.replace("The footnote text.</w:t>", "Two</w:t><w:br/><w:t>lines.</w:t>")),
     "a b[^1]\n\n[^1]: Two lines.\n")
# A table in a table is the outer cell's text; a list in a cell its text.
same("nested table", docs.odt(docs.odt_body(
    "<table:table><table:table-row><table:table-cell><text:p>outer</text:p>"
    "<table:table><table:table-row><table:table-cell><text:p>in1</text:p></table:table-cell>"
    "<table:table-cell><text:p>in2</text:p></table:table-cell></table:table-row></table:table>"
    "</table:table-cell><table:table-cell><text:list><text:list-item><text:p>li</text:p></text:list-item></text:list>"
    "</table:table-cell></table:table-row></table:table><text:p>after</text:p>")),
     "| outer in1 in2 | li |\n| --- | --- |\n\nafter\n")
# A list of one item per text:list, of one style, numbered on by
# text:start-value (as WordGrinder writes them): one list; another
# style, or a paragraph between, starts a new one; continue-numbering.
same("lists of one item", docs.odt(docs.odt_body(
    '<text:list text:style-name="L1"><text:list-item><text:p>first</text:p></text:list-item></text:list>'
    '<text:list text:style-name="L1"><text:list-item><text:p>second</text:p></text:list-item></text:list>'
    '<text:list text:style-name="L2"><text:list-item text:start-value="1"><text:p>one</text:p></text:list-item></text:list>'
    '<text:list text:style-name="L2"><text:list-item text:start-value="2"><text:p>two</text:p></text:list-item></text:list>'
    '<text:p>between</text:p>'
    '<text:list text:style-name="L2"><text:list-item><text:p>again</text:p></text:list-item></text:list>'
    '<text:list text:style-name="L2" text:continue-numbering="true"><text:list-item><text:p>on</text:p></text:list-item></text:list>')),
     "- first\n- second\n\n1. one\n2. two\n\nbetween\n\n1. again\n2. on\n")
# Nesting deeper than docread draws (32 lists): still read, never past.
deep = "".join("<text:list><text:list-item>" for _ in range(40)) + "<text:p>deep</text:p>" + "".join(
    "</text:list-item></text:list>" for _ in range(40))
rc, out, err = run("deep-lists", docs.odt(docs.odt_body(deep)))
check("deep lists", rc == 0 and out.strip().endswith("- deep"), f"rc {rc} {err[:200]!r} {out[-200:]!r}")
# Not a document, damaged ones.
refused("not a zip", b"just some text, no zip at all" * 10, "not a zip")
refused("empty file", b"", "not a zip")
refused("zip of nothing useful", docs.zip_of([("readme.txt", "hello")]), "neither an OpenDocument text")
refused("bad xml", docs.odt("<office:document-content><text:p>unclosed"), "content.xml: line")
sample = docs.odt()
refused("truncated zip", sample[: len(sample) - 40], "not a zip")
refused("truncated half", sample[: len(sample) // 2], "not a zip")


def corrupt_stored(data, needle, replacement):
    assert data.count(needle) == 1
    return data.replace(needle, replacement)


stored = docs.zip_of([("content.xml", docs.odt_body("<text:p>Checked by its CRC.</text:p>"), zipfile.ZIP_STORED)])
refused("bad crc", corrupt_stored(stored, b"Checked by its CRC.", b"Checked by its CRX."), "CRC does not match")


def patch_central(data, name, offset, fmt, value):
    """Changes a field of NAME's entry in the central directory (OFFSET
    from the entry's signature) and in its local header (the same field,
    at OFFSET - 2 there, for the CRC and sizes)."""
    out = bytearray(data)
    z = zipfile.ZipFile(io.BytesIO(data))
    info = z.getinfo(name)
    pos = data.find(b"PK\x01\x02")
    while pos >= 0:
        n = struct.unpack_from("<H", data, pos + 28)[0]
        if data[pos + 46:pos + 46 + n] == name.encode():
            struct.pack_into(fmt, out, pos + offset, value)
            struct.pack_into(fmt, out, info.header_offset + offset - 2, value)
            return bytes(out)
        pos = data.find(b"PK\x01\x02", pos + 4)
    raise ValueError(name)


# A directory that lies about the size: what comes out is never more
# than it says, and then it does not check.
big = docs.odt(docs.odt_body("<text:p>" + "words " * 2000 + "</text:p>"))
refused("lying size", patch_central(big, "content.xml", 24, "<I", 100), "content.xml")
# A directory claiming the bomb's full size as its compressed size: the
# ratio is taken from the bytes really read, so it is still a bomb. With
# the claim past the archive's end, refused for that; within it (other
# entries after it), by the ratio; the same with a data descriptor (bit
# 3: the local header has no sizes, only the directory does).
bomb_doc = docs.odt_body("<text:p>a" + " " * (10 << 20) + "b</text:p>")
claimed = patch_central(docs.odt(bomb_doc), "content.xml", 20, "<I", 10 << 20)
refused("claimed size past the end", claimed, "past the archive's end")
pad = os.urandom(11 << 20)
inside = patch_central(docs.odt(bomb_doc, extra=[("Pictures/pad.bin", pad, zipfile.ZIP_STORED)]), "content.xml", 20, "<I", 10 << 20)
refused("claimed size inside (ratio)", inside, "limit ratio")


class Unseekable:
    """A file zipfile cannot seek in: it writes data descriptors."""
    def __init__(self):
        self.data = bytearray()

    def write(self, b):
        self.data += b
        return len(b)

    def flush(self):
        pass


def zip_streamed(entries):
    out = Unseekable()
    with zipfile.ZipFile(out, "w", compression=zipfile.ZIP_DEFLATED) as z:
        for name, body, method in entries:
            info = zipfile.ZipInfo(name, date_time=(2026, 12, 26, 0, 0, 0))
            info.compress_type = method
            with z.open(info, "w") as f:
                f.write(body.encode() if isinstance(body, str) else body)
    return bytes(out.data)


def patch_central_only(data, name, offset, fmt, value):
    out = bytearray(data)
    pos = data.find(b"PK\x01\x02")
    while pos >= 0:
        n = struct.unpack_from("<H", data, pos + 28)[0]
        if data[pos + 46:pos + 46 + n] == name.encode():
            struct.pack_into(fmt, out, pos + offset, value)
            return bytes(out)
        pos = data.find(b"PK\x01\x02", pos + 4)
    raise ValueError(name)


streamed = zip_streamed([("content.xml", docs.odt_body("<text:p>Streamed.</text:p>"), zipfile.ZIP_DEFLATED)])
check("streamed zip has descriptors", struct.unpack_from("<H", streamed, 6)[0] & 8 == 8, "bit 3 not set")
same("data descriptor", streamed, "Streamed.\n")
dd = zip_streamed([("content.xml", bomb_doc, zipfile.ZIP_DEFLATED), ("Pictures/pad.bin", pad, zipfile.ZIP_STORED)])
refused("data descriptor, claimed size inside (ratio)", patch_central_only(dd, "content.xml", 20, "<I", 10 << 20), "limit ratio")
refused("data descriptor, claimed size past the end", patch_central_only(dd, "content.xml", 20, "<I", 30 << 20), "past the archive's end")
# The local header naming another file than the directory does.
twonames = docs.odt(extra=[("aaaa.xml", "x")])
assert twonames.count(b"aaaa.xml") == 2
refused("local name differs", twonames.replace(b"aaaa.xml", b"bbbb.xml", 1), "names another entry")
# Encrypted: refused (no decryption is built).
refused("encrypted", patch_central(sample, "content.xml", 8, "<H", 1), "encrypted")
# Another method (bzip2's number): refused.
refused("method", patch_central(sample, "content.xml", 10, "<H", 12), "method 12")
# Unsafe names, each beside a good content.xml.
for bad in ("../evil.xml", "/etc/passwd", "a/../../b", "C:evil", "..\\evil", "a\\..\\b", "./x", "a//b"):
    refused(f"name {bad}", docs.odt(extra=[(bad, "x")]), "unsafe name")
# (zipfile cuts a name at a NUL: the byte is put in afterwards.)
refused("name nul", docs.odt(extra=[("okXhidden", "x")]).replace(b"okXhidden", b"ok\0hidden"), "unsafe name")
refused("twice", docs.odt(extra=[("content.xml", docs.ODT_SAMPLE)]), "content.xml twice")
# Only the entries a format needs are inflated: a bomb or a damaged
# entry beside them is never opened.
bomb = docs.zip_of([("Pictures/bomb.png", b"\0" * (64 << 20))])  # 64 MiB of zeros
with zipfile.ZipFile(io.BytesIO(bomb)) as z:
    bomb_body = z.read("Pictures/bomb.png")
same("bomb beside", docs.odt(extra=[("Pictures/bomb.png", bomb_body)]), docs.EXPECTED_MD)
damaged = docs.odt(extra=[("Pictures/x.png", "picture bytes", zipfile.ZIP_STORED)])
same("damaged beside", corrupt_stored(damaged, b"picture bytes", b"picture bytez"), docs.EXPECTED_MD)

# Many short lines, each needing an escape: linear, not quadratic.
import time  # noqa: E402
many = docs.odt(docs.odt_body("<text:p>" + "-<text:line-break/>" * 250000 + "x</text:p>"))
began = time.monotonic()
rc, out, err = run("many-line-starts", many, "-l", "ratio=1000000")
took = time.monotonic() - began
check("many line starts", rc == 0 and out.count("\\-") == 250000 and took < 3.0, f"rc {rc}, {took:.2f} s, {err[:200]!r}")
print(f"many line starts: {took:.2f} s")

# Every limit, crossed.
spaces = " " * (8 << 20)  # 8 MiB inflating 1000 times
refused("limit ratio (zip bomb)", docs.odt(docs.odt_body(f"<text:p>a{spaces}b</text:p>")), "limit ratio")
refused("limit entry", docs.odt(docs.odt_body("<text:p>" + "x" * 300000 + "</text:p>")), "limit entry", "-l", "entry=200000")
refused("limit total", docs.odt(docs.odt_body("<text:p>" + "z" * 150000 + "</text:p>"),
                                styles=docs.ODT_STYLES + "<!--" + "s" * 150000 + "-->"), "limit total", "-l", "total=250000")
refused("limit entries", docs.odt(extra=[(f"f/{i}", "") for i in range(4100)]), "limit entries")
refused("limit archive", docs.odt(), "limit archive", "-l", "archive=1000")
refused("limit depth", docs.odt(docs.odt_body("<text:p>" + "<text:span>" * 300 + "x" + "</text:span>" * 300 + "</text:p>")), "limit depth")
same("depth within", docs.odt(docs.odt_body("<text:p>" + "<text:span>" * 200 + "x" + "</text:span>" * 200 + "</text:p>")), "x\n")
attrs = " ".join(f'ext:a{i}="v"' for i in range(200))
refused("limit attributes", docs.odt(docs.odt_body(f"<text:p {attrs}>x</text:p>")), "limit attributes")
refused("limit attribute (huge)", docs.odt(docs.odt_body(f'<text:p ext:big="{"A" * 100000}">x</text:p>')), "limit attribute")
refused("limit output", docs.odt(docs.odt_body("<text:p>" + "word " * 1000 + "</text:p>")), "limit output", "-l", "output=1000")
refused("limit output (docx)", docs.docx(docs.docx_body(docs.w_para(docs.w_run("word " * 1000)))), "limit output", "-l", "output=1000")
refused("limit output (footnotes)", docs.docx(footnotes=docs.DOCX_FOOTNOTES.replace("The footnote text.", "note " * 1000)),
        "limit output", "-l", "output=2000")
refused("limit output (cells)", docs.odt(docs.odt_body("<table:table><table:table-row>" + "<table:table-cell><text:p>cell</text:p></table:table-cell>" * 400
                                                     + "</table:table-row></table:table>")), "limit output", "-l", "output=1000")

# Entities: nested ones (a billion laughs) stopped by expat's protection;
# an external one never read.
lol = '<!DOCTYPE d [<!ENTITY l0 "lol">' + "".join(f'<!ENTITY l{i} "{("&l" + str(i - 1) + ";") * 10}">' for i in range(1, 10)) + "]>"
# Every DOCTYPE is refused (no .odt or .docx has one), so no entity but
# XML's own is ever declared.
refused("billion laughs", docs.odt(lol + docs.odt_body("<text:p>&l9;</text:p>").split("?>", 1)[1]), "DOCTYPE")
refused("billion laughs (docx)", docs.docx(lol + docs.docx_body(docs.w_para("<w:r><w:t>&l9;</w:t></w:r>")).split("?>", 1)[1]), "DOCTYPE")
small = '<!DOCTYPE d [<!ENTITY who "entity text">]>'
refused("internal entity", docs.odt(small + docs.odt_body("<text:p>An &who;.</text:p>").split("?>", 1)[1]), "DOCTYPE")
refused("doctype in styles.xml", docs.odt(styles='<!DOCTYPE x>' + docs.ODT_STYLES.split("?>", 1)[1]), "DOCTYPE")
same("xml's own entities", docs.odt(docs.odt_body("<text:p>a &amp; b &lt;c&gt; &#233;</text:p>")), "a & b \\<c\\> \u00e9\n")
secret = os.path.join(WORK, "secret.txt")
with open(secret, "w") as f:
    f.write("SECRET-CONTENTS\n")
external = f'<!DOCTYPE d [<!ENTITY e SYSTEM "file://{secret}">]>'
refused("external entity", docs.odt(external + docs.odt_body("<text:p>&e;</text:p>").split("?>", 1)[1]), "DOCTYPE")
param = f'<!DOCTYPE d [<!ENTITY % p SYSTEM "file://{secret}"> %p;]>'
rc, out, err = run("parameter-entity", docs.odt(param + docs.odt_body("<text:p>x</text:p>").split("?>", 1)[1]))
check("parameter entity", "SECRET" not in out and "Sanitizer" not in err, f"rc {rc} {out!r} {err[:300]!r}")

# A document WordGrinder wrote (a program not these tests), if built.
if WORDGRINDER:
    letter = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "wordgrinder", "letter.txt")
    produced = os.path.join(WORK, "letter.odt")
    p = subprocess.run(["env", "-u", "HOME", WORDGRINDER, "-c", letter, produced], capture_output=True, timeout=60)
    check("wordgrinder wrote an .odt", p.returncode == 0 and os.path.exists(produced), p.stderr.decode()[-300:])
    if os.path.exists(produced):
        with open(produced, "rb") as f:
            rc, out, err = run("wordgrinder-letter.odt", f.read(), "-t")
        with open(letter) as f:
            want = [line.strip() for line in f if line.strip()]
        got = [line.strip() for line in out.splitlines() if line.strip()]
        check("wordgrinder's .odt read", rc == 0 and got == want, f"rc {rc} {err[:300]!r}\n--- got\n{out}--- wanted\n{want}")

    # HTML imported by WordGrinder and written as .odt: its headings,
    # bold and italic, lists (each item a list of its own).
    html = os.path.join(WORK, "wg.html")
    with open(html, "w") as f:
        f.write("<html><body><h1>Title here</h1><p>Some <b>bold</b> and <i>italic</i> text.</p>"
                "<ul><li>first</li><li>second</li></ul><ol><li>one</li><li>two</li></ol><p>End.</p></body></html>")
    produced = os.path.join(WORK, "wg.odt")
    p = subprocess.run(["env", "-u", "HOME", WORDGRINDER, "-c", html, produced], capture_output=True, timeout=60)
    check("wordgrinder wrote a styled .odt", p.returncode == 0 and os.path.exists(produced), p.stderr.decode()[-300:])
    if os.path.exists(produced):
        with open(produced, "rb") as f:
            same("wordgrinder's styled .odt", f.read(),
                 "# Title here\n\nSome **bold** and *italic* text.\n\n- first\n- second\n\n1. one\n2. two\n\nEnd.\n")

print(f"docread host tests: {count - len(failures)} of {count} passed")
sys.exit(1 if failures else 0)
