"""Score final phrases from eval_capture, e.g. python -I score_capture.py capture.json."""

import argparse
from collections import Counter
import json
from pathlib import Path
import statistics
import sys

# Isolated Python omits the script directory. Use exactly the existing engine scorer.
sys.path.insert(0, str(Path(__file__).resolve().parent))
from run_eval import edits, error_rate, normalize


def overlaps(a, b):
    """Stream intervals are half-open. Touching boundaries share no samples."""
    return a["start"] < b["end"] and b["start"] < a["end"]


def score(run, stream):
    lang = run["lang"]
    refs = sorted(stream["utterances"], key=lambda u: u["start"])
    phrases = sorted(run["phrases"], key=lambda p: p["start"])
    text_phrases = [p for p in phrases if p["text"].strip()]
    hyp = " ".join(p["text"] for p in phrases)
    ref = " ".join(u["text"] for u in refs)
    rate = error_rate([(hyp, ref)], words=lang == "en")

    dropped = sum(not any(overlaps(u, p) for p in text_phrases) for u in refs)
    contexts = Counter()
    false_chars = 0
    for p in text_phrases:
        if any(overlaps(u, p) for u in refs):
            continue
        kinds = sorted({e["kind"] for e in stream["events"] if overlaps(e, p)})
        contexts["+".join(kinds) if kinds else "bed"] += 1
        false_chars += len(p["text"].strip())

    latencies = []
    for u in refs:
        # From the end of the speech (the clip has silence around it) to the result of the
        # last phrase that overlaps the speech: when the whole utterance has been transcribed.
        speech = {"start": u["speech_start"], "end": u["speech_end"]}
        arrivals = [p["decided_at"] + p["asr_ms"] / 1000 for p in text_phrases if overlaps(speech, p)]
        if arrivals:
            latencies.append(max(arrivals) - u["speech_end"])
    median = statistics.median(latencies) if latencies else None
    p90 = (statistics.quantiles(latencies, n=10, method="inclusive")[8]
           if len(latencies) > 1 else median)
    return [
        run["variant"], lang, f"{'WER' if lang == 'en' else 'CER'} {rate:.2%}",
        f"{dropped}/{len(refs)}", str(sum(contexts.values())), str(false_chars),
        ", ".join(f"{kind} x {count}" for kind, count in sorted(contexts.items())) or "-",
        str(len(latencies)), "-" if median is None else f"{median:.3f}",
        "-" if p90 is None else f"{p90:.3f}", str(len(phrases)), str(len(phrases)),
    ]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("input", type=Path, help="JSON written by eval_capture")
    parser.add_argument("--out-dir", type=Path, help="default: directory containing input JSON")
    args = parser.parse_args()
    data = json.loads(args.input.read_text(encoding="utf-8"))
    header = ["Variant", "Lang", "Error rate", "Dropped", "False phrases", "False chars",
              "False text overlaps", "Timed ends", "Median (s)", "P90 (s)", "Phrases", "Whisper calls"]
    rows = [header, ["---"] * len(header)]
    rows.extend(score(run, data["stream"][run["lang"]]) for run in data["runs"])
    table = "\n".join("| " + " | ".join(row) + " |" for row in rows)
    notes = ("Latency: from the end of the speech to the result of the last phrase overlapping it, "
             "Whisper call included. Timed ends counts utterances with such a phrase. Whisper calls exclude the single shared warm-up. False chars "
             "counts the original text after trimming surrounding whitespace.")
    summary = f"{table}\n\n{notes}\n"
    directory = args.out_dir or args.input.parent
    directory.mkdir(parents=True, exist_ok=True)
    (directory / "capture_summary.md").write_text(summary, encoding="utf-8")
    print(summary, end="")


if __name__ == "__main__":
    main()
