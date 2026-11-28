"""Write two synthetic test PDFs: one with a text layer, one an image-only 300 dpi scan of the same page.

Every word is invented for the test. Needs Pillow and a TrueType font (argv[2]).
Usage: make_pdfs.py OUT_DIR FONT.ttf
"""

import sys
import zlib
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

LINES = [
    ("SUPREME COURT OF THE STATE OF NEW YORK", True),
    ("COUNTY OF EXAMPLE", True),
    ("", False),
    ("JANE SAMPLE, Plaintiff, against WIDGET HOLDINGS LLC, Defendant.", False),
    ("", False),
    ("AFFIRMATION IN SUPPORT OF MOTION", True),
    ("", False),
    ("1. I am counsel for the plaintiff in this action and I am fully familiar", False),
    ("with the facts set forth below, which are drawn from the file maintained", False),
    ("by my office in the ordinary course of its business.", False),
    ("", False),
    ("2. The defendant was served with the summons and complaint on the first", False),
    ("day of March and has not answered, appeared or moved within the time", False),
    ("allowed by the rules of this court.", False),
    ("", False),
    ("3. For the reasons stated in the accompanying memorandum of law, the", False),
    ("motion should be granted in its entirety.", False),
]


def text_pdf(path: Path) -> None:
    ops = ["BT", "/F1 12 Tf", "72 720 Td", "16 TL"]
    for line, _centered in LINES:
        ops.append("(" + line.replace("\\", "\\\\").replace("(", "\\(").replace(")", "\\)") + ") Tj T*")
    ops.append("ET")
    stream = zlib.compress("\n".join(ops).encode("latin-1"))
    objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>",
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Times-Roman /Encoding /WinAnsiEncoding >>",
        b"<< /Length %d /Filter /FlateDecode >>\nstream\n" % len(stream) + stream + b"\nendstream",
    ]
    out = bytearray(b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n")
    offsets = []
    for number, body in enumerate(objects, start=1):
        offsets.append(len(out))
        out += b"%d 0 obj\n" % number + body + b"\nendobj\n"
    xref = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objects) + 1)
    out += b"".join(b"%010d 00000 n \n" % offset for offset in offsets)
    out += b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(objects) + 1, xref)
    path.write_bytes(bytes(out))


def scanned_pdf(path: Path, font_path: str) -> None:
    dpi = 300
    page = Image.new("L", (int(8.5 * dpi), 11 * dpi), 255)
    draw = ImageDraw.Draw(page)
    font = ImageFont.truetype(font_path, int(12 * dpi / 72))
    y = dpi  # one-inch top margin
    for line, centered in LINES:
        if line:
            width = draw.textlength(line, font=font)
            x = (page.width - width) / 2 if centered else dpi
            draw.text((x, y), line, fill=0, font=font)
        y += int(16 * dpi / 72)
    page.save(path, "PDF", resolution=dpi)


if __name__ == "__main__":
    out_dir = Path(sys.argv[1])
    out_dir.mkdir(parents=True, exist_ok=True)
    text_pdf(out_dir / "synthetic-text.pdf")
    scanned_pdf(out_dir / "synthetic-scan.pdf", sys.argv[2])
    print(f"wrote {out_dir / 'synthetic-text.pdf'} and {out_dir / 'synthetic-scan.pdf'}")
