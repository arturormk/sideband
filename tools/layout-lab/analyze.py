"""Summarize layout-lab load CSVs: write cost vs file size, bytes rewritten, burst day."""
import csv
import statistics
import sys


def pct(v, q):
    v = sorted(v)
    return v[round((len(v) - 1) * q)] if v else 0


for path in sys.argv[1:]:
    rows = list(csv.DictReader(open(path)))
    ms = [float(r["ms"]) for r in rows]
    size = [int(r["file_bytes"]) for r in rows]
    print(f"== {path}: {len(rows)} posts")
    print(f"  write ms: p50 {pct(ms, .5):.1f}  p95 {pct(ms, .95):.1f}  max {max(ms):.1f}")
    print(f"  bytes rewritten per post: p50 {pct(size, .5)}  p95 {pct(size, .95)}  max {max(size)}"
          f"  total {sum(size) / 1e6:.1f} MB")
    for ch in ("general", "incidents"):
        sub = [r for r in rows if r["channel"] == ch]
        sm = [float(r["ms"]) for r in sub]
        sz = [int(r["file_bytes"]) for r in sub]
        print(f"  {ch}: {len(sub)} posts, write p50 {pct(sm, .5):.1f} ms, p95 {pct(sm, .95):.1f} ms,"
              f" bytes p50 {pct(sz, .5)}, max {max(sz)}")
    burst = [r for r in rows if r["channel"] == "incidents"]
    if burst:
        k = len(burst)
        for a, b in ((0, k // 10), (k // 2 - k // 20, k // 2 + k // 20), (k - k // 10, k)):
            part = burst[a:b]
            print(f"  burst posts {a}-{b}: write p50 {statistics.median(float(r['ms']) for r in part):.1f} ms,"
                  f" file {statistics.median(int(r['file_bytes']) for r in part) / 1e3:.0f} KB")
