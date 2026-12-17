"""Fixtures for the web client's end-to-end test: python3 fixtures.py <dir>."""
import json, struct, sys, zlib

d = sys.argv[1]

json.dump({
    "rationale": "Wherzdat sorts query results with untyped string comparison, which breaks any view ordered by a number.",
    "summary": "VaultDB's ORDER BY now compares numbers numerically. Wherzdat views sorted by priority or estimate will change order after the upgrade.",
    "body": "I changed `query` so that a column holding only numbers sorts as numbers.\n\n## What changes\n\n"
            "- `ORDER BY priority` gives 1, 2, 10 instead of 1, 10, 2.\n- Mixed columns still sort as text.\n\n"
            "The full run is in [[TEST_RESULTS]]. Nothing in the API changes shape.\n\n"
            "```sql\nSELECT path, priority FROM documents ORDER BY priority\n```",
    "tags": ["query", "breaking-change"],
    "documents": [{"name": "TEST_RESULTS.md", "content": "# Test results\n\n| Suite | Passed | Failed |\n|---|---|---|\n"
                   "| query | 412 | 0 |\n| ordering | 38 | 0 |\n\nAll 450 tests pass on Linux and macOS.\n"}],
}, open(f"{d}/p1.json", "w"))

w, h = 800, 500
rows = b"".join(b"\0" + bytes(v for x in range(w) for v in ((x * 255) // w, (y * 180) // h + 40, 160)) for y in range(h))
def chunk(t, data):
    return struct.pack(">I", len(data)) + t + data + struct.pack(">I", zlib.crc32(t + data) & 0xFFFFFFFF)
open(f"{d}/board-view.png", "wb").write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
                                         + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))

open(f"{d}/notes.md", "w").write("# Board view notes\n\nColumns now sort by `priority` numerically.\n")

stream = b"BT /F1 28 Tf 72 700 Td (Ordering benchmark) Tj ET"
objs = [b"<< /Type /Catalog /Pages 2 0 R >>", b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>",
        b"<< /Length %d >>\nstream\n" % len(stream) + stream + b"\nendstream",
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>"]
out, offs = b"%PDF-1.4\n", []
for i, o in enumerate(objs):
    offs.append(len(out))
    out += b"%d 0 obj\n" % (i + 1) + o + b"\nendobj\n"
x = len(out)
out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objs) + 1) + b"".join(b"%010d 00000 n \n" % o for o in offs)
out += b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(objs) + 1, x)
open(f"{d}/benchmark.pdf", "wb").write(out)
