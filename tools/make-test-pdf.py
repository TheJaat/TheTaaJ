#!/usr/bin/env python3
"""make-test-pdf.py DIR - the PDFs pdf-1's boot test (pdf-test.sh) and
its fuzz target's first inputs (tools/fuzz.sh) start from, made here: no
PDF from elsewhere is committed.

  test.pdf    three Letter pages, their content Flate-compressed:
              1: red over the top half, blue at the bottom left, black
                 text ("Page one") at the bottom right;
              2: a green band across the middle, the text "the quasar is
                 here" in Helvetica above it (the word the test finds);
              3: a 2x2 picture over the whole page (Flate, RGB): red,
                 green on top, blue, black below.
  xref.pdf    one page (blue), its objects in an object stream and its
              cross-reference a stream.
  broken.pdf  a PDF header, then bytes that are no PDF.
  bomb.pdf    one page whose content inflates to 256 MiB of zeros (the
              renderer's bound stops it; the page is drawn white).
  deep.pdf    a page whose content nests arrays 100000 deep.
"""
import os
import struct
import sys
import zlib


def document(objects, root=1):
    """A PDF of `objects` (bodies, numbered from 1), with a classic table."""
    out = bytearray(b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n")
    offsets = []
    for n, body in enumerate(objects, 1):
        offsets.append(len(out))
        out += b"%d 0 obj\n" % n + body + b"\nendobj\n"
    xref = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objects) + 1)
    for o in offsets:
        out += b"%010d 00000 n \n" % o
    out += b"trailer\n<< /Size %d /Root %d 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(objects) + 1, root, xref)
    return bytes(out)


def stream(data, extra=b"", flate=True):
    if flate:
        data = zlib.compress(data, 9)
        extra = b"/Filter /FlateDecode " + extra
    return b"<< " + extra + b"/Length %d >>\nstream\n" % len(data) + data + b"\nendstream"


def zeros_compressed(size):
    """`size` zero bytes, compressed a mebibyte at a time (never all held)."""
    z = zlib.compressobj(9)
    chunk = bytes(1 << 20)
    out = b"".join(z.compress(chunk) for _ in range(size >> 20))
    return out + z.flush()


def test_pdf():
    fonts = b"/Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Courier >> /F2 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >>"
    page1 = b"1 0 0 rg 0 396 612 396 re f 0 0 1 rg 0 0 306 396 re f BT 0 g /F1 24 Tf 340 180 Td (Page one) Tj ET"
    page2 = b"0 0.63 0 rg 0 296 612 200 re f BT 0 g /F2 28 Tf 72 620 Td (the quasar is here) Tj ET"
    page3 = b"q 612 0 0 792 0 0 cm /Im1 Do Q"
    picture = bytes([255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0])
    objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 /MediaBox [0 0 612 792] /Resources << " + fonts + b" /XObject << /Im1 9 0 R >> >> >>",
        b"<< /Type /Page /Parent 2 0 R /Contents 6 0 R >>",
        b"<< /Type /Page /Parent 2 0 R /Contents 7 0 R >>",
        b"<< /Type /Page /Parent 2 0 R /Contents 8 0 R >>",
        stream(page1),
        stream(page2),
        stream(page3),
        stream(picture, b"/Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceRGB /BitsPerComponent 8 "),
    ]
    return document(objects)


def xref_pdf():
    out = bytearray(b"%PDF-1.5\n")
    o1 = len(out)
    out += b"1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n"
    a = b"<< /Type /Pages /Kids [3 0 R] /Count 1 >> "
    b = b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 5 0 R >>"
    head = b"2 0 3 %d " % len(a)
    o4 = len(out)
    out += b"4 0 obj " + stream(head + a + b, b"/Type /ObjStm /N 2 /First %d " % len(head)) + b" endobj\n"
    o5 = len(out)
    out += b"5 0 obj " + stream(b"0 0 1 rg 0 0 200 200 re f") + b" endobj\n"
    o6 = len(out)
    rows = b"".join(struct.pack(">BHB", *r) for r in [(0, 0, 0), (1, o1, 0), (2, 4, 0), (2, 4, 1), (1, o4, 0), (1, o5, 0), (1, o6, 0)])
    out += b"6 0 obj " + stream(rows, b"/Type /XRef /Size 7 /W [1 2 1] /Root 1 0 R ") + b" endobj\nstartxref\n%d\n%%%%EOF\n" % o6
    return bytes(out)


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    where = sys.argv[1]
    os.makedirs(where, exist_ok=True)
    files = {
        "test.pdf": test_pdf(),
        "xref.pdf": xref_pdf(),
        "broken.pdf": b"%PDF-1.4\n" + bytes((n * 37 + 11) % 256 for n in range(3000)) + b"\n%%EOF\n",
        "bomb.pdf": document([
            b"<< /Type /Catalog /Pages 2 0 R >>",
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R >>",
            stream(zeros_compressed(256 << 20), flate=False, extra=b"/Filter /FlateDecode "),
        ]),
        "deep.pdf": document([
            b"<< /Type /Catalog /Pages 2 0 R >>",
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R >>",
            stream(b"[" * 100000),
        ]),
    }
    for name, data in files.items():
        with open(os.path.join(where, name), "wb") as f:
            f.write(data)


if __name__ == "__main__":
    main()
