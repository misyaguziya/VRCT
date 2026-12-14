"""Summarize the OCR timing CSVs (PF-VRCT-66) that VRCT writes with VRCT_OCR_TIMING=1.

    python tools/ocr_timing_summary.py logs/ocr_timing_*.csv
    python tools/ocr_timing_summary.py --expected expected.tsv logs/ocr_timing_*.csv
    python tools/ocr_timing_summary.py --selftest

One section per CSV: ticks, time per stage (p50 / p95), skipped bubbles, waits, process CPU, the
texts sent on. With --expected (one message per line, optionally "HH:MM:SS<TAB>message" with the
time it was sent), each message is marked read / not read and, with a time, how late it was read.
Standard library only.
"""
import argparse
import csv
import difflib
import json
import sys
import unicodedata
from datetime import datetime


def pct(values, q):
    """Nearest-rank percentile (the report's p50 / p95); '-' when empty."""
    if not values:
        return "-"
    values = sorted(values)
    rank = max(1, -(-len(values) * q // 100))
    return f"{values[int(rank) - 1]:.0f}"


def norm(text):
    return "".join(unicodedata.normalize("NFKC", text).lower().split())


def matches(expected, text):
    """The OCR text holds the message, or nearly (a character or two misread)."""
    e, t = norm(expected), norm(text)
    if not e or not t:
        return False
    return e in t or difflib.SequenceMatcher(None, e, t).ratio() >= 0.8


def load(path):
    with open(path, encoding="utf-8", newline="") as f:
        rows = list(csv.DictReader(f))
    for r in rows:
        r["at"] = datetime.strptime(r["time"], "%Y-%m-%d %H:%M:%S.%f")
        r["ms_list"] = json.loads(r["ocr_ms"])
        r["text_list"] = json.loads(r["texts"])
        r["emitted_list"] = json.loads(r["emitted"])
    return rows


def summarize(path, rows, expected):
    out = [f"== {path}"]
    if not rows:
        return out + ["(no ticks)"]
    num = lambda key: [float(r[key]) for r in rows]
    span = (rows[-1]["at"] - rows[0]["at"]).total_seconds()
    frames = [r for r in rows if r["frame"] == "1"]
    detected = [r for r in rows if int(r["detected"]) > 0]
    bubble_ms = [m for r in rows for m in r["ms_list"]]
    # each row's CPU covers the time since the row before: weight by that time
    weighted = [(float(b["cpu_percent"]), (b["at"] - a["at"]).total_seconds()) for a, b in zip(rows, rows[1:])]
    seconds = sum(dt for _, dt in weighted)
    cpu = sum(c * dt for c, dt in weighted) / seconds if seconds > 0 else float(rows[0]["cpu_percent"])
    total = lambda key: sum(int(r[key]) for r in rows)
    out += [
        f"OCR threads: {sorted({r['ocr_threads'] for r in rows})}   time: {span / 60:.1f} min   ticks: {len(rows)}"
        f"   with a frame: {len(frames)}   with bubbles: {len(detected)}",
        f"bubbles detected: {total('detected')}   read: {total('read')}   not read, out of time: {total('skipped_deadline')}"
        f"   not read, over 6: {total('skipped_cap')}   ticks that skipped any: "
        f"{sum(1 for r in rows if int(r['skipped_deadline']) + int(r['skipped_cap']) > 0)}",
        "ms p50 / p95   capture {} / {}   YOLOX {} / {}   OCR per bubble {} / {}   tick {} / {}   wait {} / {}".format(
            pct(num("capture_ms"), 50), pct(num("capture_ms"), 95), pct([float(r["yolox_ms"]) for r in frames], 50),
            pct([float(r["yolox_ms"]) for r in frames], 95), pct(bubble_ms, 50), pct(bubble_ms, 95),
            pct(num("total_ms"), 50), pct(num("total_ms"), 95), pct(num("wait_ms"), 50), pct(num("wait_ms"), 95)),
        f"ticks with no wait (ran over the interval): {sum(1 for r in rows if float(r['wait_ms']) == 0)}"
        f"   process CPU (all of VRCT-sidecar, share of all CPUs): {cpu:.1f}%",
        f"texts sent on: {total('emitted_count')}",
    ]
    for r in rows:
        for text, sent in zip(r["text_list"], r["emitted_list"]):
            if sent:
                out.append(f"  {r['time'][11:]}  {text!r}")
    if expected:
        out += expected_report(rows, expected)
    return out


def load_expected(path):
    """[(sent time or None, message)]"""
    items = []
    with open(path, encoding="utf-8") as f:
        for line in f:
            line = line.rstrip("\r\n")
            if not line.strip():
                continue
            when, sep, message = line.partition("\t")
            items.append((when.strip(), message) if sep else (None, line))
    return items


def expected_report(rows, expected):
    out, missed, late = ["expected messages (late: read more than 1.5 s after it was sent):"], 0, 0
    for when, message in expected:
        first = next(((r, t, s) for r in rows for t, s in zip(r["text_list"], r["emitted_list"]) if matches(message, t)), None)
        if first is None:
            missed += 1
            out.append(f"  NOT READ  {message!r}")
            continue
        r, text, sent = first
        delay = ""
        if when:
            sent_at = datetime.combine(r["at"].date(), datetime.strptime(when, "%H:%M:%S").time())
            seconds = (r["at"] - sent_at).total_seconds()
            late += seconds > 1.5
            delay = f"  {seconds:+.1f} s"
        out.append(f"  read {r['time'][11:]}{delay}{'' if sent else '  (not sent on: dedup)'}  {message!r} -> {text!r}")
    out.append(f"  missed {missed} / {len(expected)}" + (f"   late {late}" if any(w for w, _ in expected) else ""))
    return out


HEADER = ("time,ocr_threads,frame,capture_ms,yolox_ms,detected,read,skipped_deadline,skipped_cap,"
          "ocr_ms,ocr_total_ms,total_ms,wait_ms,cpu_percent,emitted_count,texts,emitted\n")


def selftest():
    import os
    import tempfile
    lines = [
        '2026-12-14 20:00:00.000,2,1,10.0,300.0,1,1,0,0,"[500.0]",500.0,810.0,0.0,20.0,1,"[""こんにちは、元気？""]","[true]"\n',
        '2026-12-14 20:00:01.000,2,1,10.0,300.0,2,1,1,0,"[400.0]",400.0,710.0,40.0,30.0,0,"[""say \\""hi\\"", ok""]","[false]"\n',
        '2026-12-14 20:00:02.000,2,0,5.0,0.0,0,0,0,0,"[]",0.0,5.0,745.0,10.0,0,"[]","[]"\n',
    ]
    with tempfile.TemporaryDirectory() as d:
        csv_path, exp_path = os.path.join(d, "t.csv"), os.path.join(d, "e.tsv")
        with open(csv_path, "w", encoding="utf-8", newline="") as f:
            f.write(HEADER + "".join(lines))
        with open(exp_path, "w", encoding="utf-8") as f:
            f.write("19:59:59\tこんにちは、元気?\nsay \"hi\", ok\n20:00:00\tthis never showed\n")
        text = "\n".join(summarize(csv_path, load(csv_path), load_expected(exp_path)))
    for want in ["ticks: 3", "out of time: 1", "OCR per bubble 400 / 500", "process CPU (all of VRCT-sidecar, share of all CPUs): 20.0%",
                 "+1.0 s", "(not sent on: dedup)", "NOT READ  'this never showed'", "missed 1 / 3   late 0"]:
        assert want in text, (want, text)
    print("selftest ok")


def main():
    p = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    p.add_argument("csv", nargs="*")
    p.add_argument("--expected", help="messages sent, one per line, optionally 'HH:MM:SS<TAB>message'")
    p.add_argument("--selftest", action="store_true")
    a = p.parse_args()
    if a.selftest:
        return selftest()
    if not a.csv:
        p.error("give one or more CSV files")
    expected = load_expected(a.expected) if a.expected else None
    sys.stdout.reconfigure(encoding="utf-8")
    for path in a.csv:
        print("\n".join(summarize(path, load(path), expected)), end="\n\n")


if __name__ == "__main__":
    main()
