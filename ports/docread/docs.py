"""docs.py - the documents docread's tests read (ports/docread): one
sample written both as OpenDocument text (.odt) and as Word (.docx),
built here byte for byte with Python's zipfile, and what docread must
make of it (EXPECTED_MD, EXPECTED_TEXT). Used by test-docread.py (the
host tests), docread-test.sh (the boot test) and make docread-fuzz (its
first corpus). Run as a program: docs.py DIR writes sample.odt, sample.docx, sample.md
and sample.txt there; docs.py --seeds DIR the fuzzer's first corpus."""

import io
import sys
import zipfile

ODF_NS = (
    'xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" '
    'xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" '
    'xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" '
    'xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" '
    'xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" '
    'xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0" '
    'xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" '
    'xmlns:xlink="http://www.w3.org/1999/xlink" '
    'xmlns:ext="urn:example:unknown"'
)

ODT_STYLES = f"""<?xml version="1.0" encoding="UTF-8"?>
<office:document-styles {ODF_NS} office:version="1.3">
<office:styles>
<style:style style:name="Strong" style:family="text"><style:text-properties fo:font-weight="bold"/></style:style>
<text:list-style style:name="L1">
<text:list-level-style-bullet text:level="1" text:bullet-char="*"/>
<text:list-level-style-bullet text:level="2" text:bullet-char="-"/>
</text:list-style>
</office:styles>
</office:document-styles>
"""


def odt_body(paragraphs):
    return f"""<?xml version="1.0" encoding="UTF-8"?>
<office:document-content {ODF_NS} office:version="1.3">
<office:automatic-styles>
<style:style style:name="T1" style:family="text"><style:text-properties fo:font-weight="bold"/></style:style>
<style:style style:name="T2" style:family="text"><style:text-properties fo:font-style="italic"/></style:style>
<style:style style:name="T3" style:family="text" style:parent-style-name="Strong"><style:text-properties fo:font-style="italic"/></style:style>
<text:list-style style:name="L2"><text:list-level-style-number text:level="1" style:num-format="1"/></text:list-style>
</office:automatic-styles>
<office:body>
<office:text>
<text:sequence-decls><text:sequence-decl text:display-outline-level="0" text:name="Figure"/></text:sequence-decls>
{paragraphs}
</office:text>
</office:body>
</office:document-content>
"""


ODT_SAMPLE = odt_body(
    """<text:h text:outline-level="1">Report title</text:h>
<text:p>An   introduction with <text:span text:style-name="T1">bold</text:span>, <text:span text:style-name="T2">italic</text:span> and <text:span text:style-name="T3">both</text:span> words.</text:p>
<text:h text:outline-level="2">Lists</text:h>
<text:list text:style-name="L1">
<text:list-item><text:p>First bullet</text:p></text:list-item>
<text:list-item><text:p>Second bullet</text:p>
<text:list><text:list-item><text:p>Nested bullet</text:p></text:list-item></text:list>
</text:list-item>
<text:list-item><text:p>Third bullet</text:p></text:list-item>
</text:list>
<text:list text:style-name="L2">
<text:list-item><text:p>One</text:p></text:list-item>
<text:list-item><text:p>Two</text:p></text:list-item>
<text:list-item><text:p>Three</text:p></text:list-item>
</text:list>
<text:h text:outline-level="2">Table</text:h>
<table:table table:name="Values">
<table:table-column table:number-columns-repeated="2"/>
<table:table-row><table:table-cell><text:p>Name</text:p></table:table-cell><table:table-cell><text:p>Value</text:p></table:table-cell></table:table-row>
<table:table-row><table:table-cell><text:p>Alpha</text:p></table:table-cell><table:table-cell><text:p>1</text:p></table:table-cell></table:table-row>
<table:table-row><table:table-cell><text:p>Beta</text:p></table:table-cell><table:table-cell><text:p>2</text:p></table:table-cell></table:table-row>
</table:table>
<text:p>A line<text:line-break/>broken here.</text:p>
<text:p>A note here<text:note text:id="ftn1" text:note-class="footnote"><text:note-citation>1</text:note-citation><text:note-body><text:p>The footnote text.</text:p></text:note-body></text:note> and an image <draw:frame draw:name="Image1"><draw:image xlink:href="Pictures/image.png"><svg:desc>a description</svg:desc></draw:image></draw:frame> inline.</text:p>
<text:p>Special * characters _ here.<office:annotation><text:p>A comment, never shown</text:p></office:annotation></text:p>
<ext:unknown ext:attr="x"><text:p>Kept from an <ext:inner>unknown</ext:inner> element.</text:p></ext:unknown>"""
)

EXPECTED_MD = """# Report title

An introduction with **bold**, *italic* and ***both*** words.

## Lists

- First bullet
- Second bullet
  - Nested bullet
- Third bullet

1. One
2. Two
3. Three

## Table

| Name | Value |
| --- | --- |
| Alpha | 1 |
| Beta | 2 |

A line\\
broken here.

A note here[^1] and an image [image] inline.

Special \\* characters \\_ here.

Kept from an unknown element.

[^1]: The footnote text.
"""

EXPECTED_TEXT = """Report title

An introduction with bold, italic and both words.

Lists

- First bullet
- Second bullet
  - Nested bullet
- Third bullet

1. One
2. Two
3. Three

Table

Name | Value
Alpha | 1
Beta | 2

A line
broken here.

A note here[1] and an image [image] inline.

Special * characters _ here.

Kept from an unknown element.

[1] The footnote text.
"""

W_NS = (
    'xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" '
    'xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" '
    'xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" '
    'xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" '
    'xmlns:ext="urn:example:unknown"'
)


def w_run(text, bold=False, italic=False, style=None):
    props = ""
    if style:
        props += f'<w:rStyle w:val="{style}"/>'
    if bold:
        props += "<w:b/>"
    if italic:
        props += "<w:i/>"
    if props:
        props = f"<w:rPr>{props}</w:rPr>"
    return f'<w:r>{props}<w:t xml:space="preserve">{text}</w:t></w:r>'


def w_para(content, style=None, num=None):
    props = ""
    if style:
        props += f'<w:pStyle w:val="{style}"/>'
    if num:
        props += f'<w:numPr><w:ilvl w:val="{num[1]}"/><w:numId w:val="{num[0]}"/></w:numPr>'
    if props:
        props = f"<w:pPr>{props}</w:pPr>"
    return f"<w:p>{props}{content}</w:p>"


def w_cell(text):
    return f'<w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr>{w_para(w_run(text))}</w:tc>'


def docx_body(paragraphs):
    return f"""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document {W_NS}><w:body>{paragraphs}<w:sectPr><w:pgSz w:w="11906" w:h="16838"/></w:sectPr></w:body></w:document>
"""


DOCX_SAMPLE = docx_body(
    w_para(w_run("Report title"), style="Heading1")
    + w_para(w_run("An introduction with ") + w_run("bold", bold=True) + w_run(", ") + w_run("italic", italic=True) + w_run(" and ")
             + w_run("both", italic=True, style="Strong") + w_run(" words."))
    + w_para(w_run("Lists"), style="berschrift2")
    + w_para(w_run("First bullet"), num=(1, 0))
    + w_para(w_run("Second bullet"), num=(1, 0))
    + w_para(w_run("Nested bullet"), num=(1, 1))
    + w_para(w_run("Third bullet"), num=(1, 0))
    + w_para("")
    + w_para(w_run("One"), num=(2, 0))
    + w_para(w_run("Two"), num=(2, 0))
    + w_para(w_run("Three"), num=(2, 0))
    + w_para(w_run("Table"), style="berschrift2")
    + "<w:tbl><w:tblPr><w:tblW w:w=\"0\" w:type=\"auto\"/></w:tblPr><w:tblGrid><w:gridCol w:w=\"2000\"/><w:gridCol w:w=\"2000\"/></w:tblGrid>"
    + "".join(f"<w:tr>{w_cell(a)}{w_cell(b)}</w:tr>" for a, b in (("Name", "Value"), ("Alpha", "1"), ("Beta", "2")))
    + "</w:tbl>"
    + w_para('<w:r><w:t>A line</w:t><w:br/><w:t>broken here.</w:t></w:r>')
    + w_para('<w:r><w:t>A note here</w:t></w:r><w:r><w:rPr><w:rStyle w:val="FootnoteReference"/></w:rPr><w:footnoteReference w:id="1"/></w:r>'
             '<w:r><w:t xml:space="preserve"> and an image </w:t></w:r>'
             '<w:r><w:drawing><wp:inline><wp:docPr id="1" name="Picture 1" descr="a description"/></wp:inline></w:drawing></w:r>'
             '<w:r><w:t xml:space="preserve"> inline.</w:t></w:r>')
    + w_para(w_run("Special * characters _ here.") + '<w:del w:id="9" w:author="x"><w:r><w:delText>deleted, never shown</w:delText></w:r></w:del>'
             '<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> PAGE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>')
    + '<ext:unknown ext:attr="x">' + w_para(w_run("Kept from an ") + '<ext:inner>' + w_run("unknown") + '</ext:inner>' + w_run(" element.")) + '</ext:unknown>'
    + '<mc:AlternateContent><mc:Choice Requires="wps"></mc:Choice><mc:Fallback>' + w_para(w_run("fallback, never shown")) + '</mc:Fallback></mc:AlternateContent>'
)

DOCX_STYLES = f"""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles {W_NS}>
<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>
<w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:pPr><w:outlineLvl w:val="0"/></w:pPr><w:rPr><w:b/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="berschrift2"><w:name w:val="heading 2"/><w:basedOn w:val="Normal"/></w:style>
<w:style w:type="character" w:styleId="Strong"><w:name w:val="Strong"/><w:rPr><w:b/></w:rPr></w:style>
<w:style w:type="character" w:styleId="FootnoteReference"><w:name w:val="footnote reference"/><w:rPr><w:vertAlign w:val="superscript"/></w:rPr></w:style>
</w:styles>
"""

DOCX_NUMBERING = f"""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:numbering {W_NS}>
<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/><w:lvlText w:val="*"/></w:lvl><w:lvl w:ilvl="1"><w:numFmt w:val="bullet"/><w:lvlText w:val="-"/></w:lvl></w:abstractNum>
<w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum>
<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>
<w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num>
</w:numbering>
"""

DOCX_FOOTNOTES = f"""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:footnotes {W_NS}>
<w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:footnote>
<w:footnote w:type="continuationSeparator" w:id="0"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:footnote>
<w:footnote w:id="1"><w:p><w:r><w:footnoteRef/></w:r><w:r><w:t xml:space="preserve"> The footnote text.</w:t></w:r></w:p></w:footnote>
</w:footnotes>
"""

CONTENT_TYPES = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
<Default Extension="xml" ContentType="application/xml"/>
<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
</Types>
"""

RELS = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>
"""

MANIFEST = """<?xml version="1.0" encoding="UTF-8"?>
<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0" manifest:version="1.3">
<manifest:file-entry manifest:full-path="/" manifest:media-type="application/vnd.oasis.opendocument.text"/>
<manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml"/>
<manifest:file-entry manifest:full-path="styles.xml" manifest:media-type="text/xml"/>
</manifest:manifest>
"""


def zip_of(entries, method=zipfile.ZIP_DEFLATED):
    """ENTRIES: (name, bytes or str[, method]) in order: a zip's bytes."""
    data = io.BytesIO()
    with zipfile.ZipFile(data, "w") as z:
        for entry in entries:
            name, body = entry[0], entry[1]
            info = zipfile.ZipInfo(name, date_time=(2026, 12, 26, 0, 0, 0))
            info.compress_type = entry[2] if len(entry) > 2 else method
            z.writestr(info, body.encode() if isinstance(body, str) else body)
    return data.getvalue()


def odt(content=ODT_SAMPLE, styles=ODT_STYLES, extra=()):
    return zip_of([("mimetype", "application/vnd.oasis.opendocument.text", zipfile.ZIP_STORED),
                   ("META-INF/manifest.xml", MANIFEST), ("styles.xml", styles), ("content.xml", content), *extra])


def docx(document=DOCX_SAMPLE, styles=DOCX_STYLES, numbering=DOCX_NUMBERING, footnotes=DOCX_FOOTNOTES, extra=()):
    entries = [("[Content_Types].xml", CONTENT_TYPES), ("_rels/.rels", RELS), ("word/document.xml", document)]
    for name, body in (("word/styles.xml", styles), ("word/numbering.xml", numbering), ("word/footnotes.xml", footnotes)):
        if body is not None:
            entries.append((name, body))
    return zip_of(entries + list(extra))


def fuzz_seeds(out):
    """docread-fuzz's first corpus: the sample archives, and each XML
    part after the byte that tells the target which part it is."""
    seeds = {"seed-odt": odt(), "seed-docx": docx(), "seed-O": b"O" + ODT_SAMPLE.encode(), "seed-S": b"S" + ODT_STYLES.encode(),
             "seed-D": b"D" + DOCX_SAMPLE.encode(), "seed-N": b"N" + DOCX_NUMBERING.encode(), "seed-F": b"F" + DOCX_FOOTNOTES.encode()}
    for name, data in seeds.items():
        with open(f"{out}/{name}", "wb") as f:
            f.write(data)


if __name__ == "__main__":
    if sys.argv[1] == "--seeds":
        fuzz_seeds(sys.argv[2])
        sys.exit(0)
    out = sys.argv[1]
    with open(f"{out}/sample.odt", "wb") as f:
        f.write(odt())
    with open(f"{out}/sample.docx", "wb") as f:
        f.write(docx())
    with open(f"{out}/sample.md", "w") as f:
        f.write(EXPECTED_MD)
    with open(f"{out}/sample.txt", "w") as f:
        f.write(EXPECTED_TEXT)
