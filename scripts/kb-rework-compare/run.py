"""Driver for scripts/kb-rework-compare.sh (naru task 3090).

argv: naru-binary  out-dir  kb-old-source  kb-new-source  repeat  jobs  questions.json
Runs every question REPEAT times through `naru kb hook` on the old and the new
kb copy under <out>/{old,new}, then writes <out>/report.md and
<out>/results.json and prints the summary.
"""
import concurrent.futures as cf
import datetime
import json
import os
import re
import subprocess
import sys

BIN, OUT, SRC_OLD, SRC_NEW, REPEAT, JOBS, QFILE = sys.argv[1:8]
REPEAT, JOBS = int(REPEAT), int(JOBS)
SIDES = ("old", "new")
SRC = {"old": SRC_OLD, "new": SRC_NEW}
questions = json.load(open(QFILE))


def side_env(side):
    env = {k: v for k, v in os.environ.items()
           if k not in ("MESA_KB_DIR", "MESA_DB", "NARU_KB_SKIP", "MESA_KB_SKIP")}
    env.update(NARU_HOME=os.path.join(OUT, side, "home"),
               NARU_KB_DIR=os.path.join(OUT, side, "kb"),
               NARU_DB=os.path.join(OUT, side, "eval.db"))
    return env


def run(job):
    side, q, r = job
    sid = f"cmp-{side}-{q['id']}-{r}"
    payload = {"session_id": sid, "prompt": q["prompt"], "cwd": OUT,
               "transcript_path": "", "hook_event_name": "UserPromptSubmit"}
    ctx, code = None, -1
    try:
        p = subprocess.run([BIN, "kb", "hook"], input=json.dumps(payload), capture_output=True,
                           text=True, timeout=60, env=side_env(side), cwd=OUT)
        code = p.returncode
        if p.stdout.strip():
            ctx = json.loads(p.stdout)["hookSpecificOutput"]["additionalContext"]
    except (subprocess.TimeoutExpired, ValueError, KeyError):
        code = code if code else -1
    return {"side": side, "id": q["id"], "repeat": r, "session_id": sid,
            "context": ctx, "exit": code}


jobs = [(s, q, r) for s in SIDES for q in questions for r in range(1, REPEAT + 1)]
with cf.ThreadPoolExecutor(JOBS) as ex:
    results = list(ex.map(run, jobs))

rows = {}
for side in SIDES:
    path = os.path.join(OUT, side, "kb", "lookups.jsonl")
    if os.path.exists(path):
        for line in open(path):
            if line.strip():
                row = json.loads(line)
                rows[row.get("session_id")] = row

qby = {q["id"]: q for q in questions}
for res in results:
    q = qby[res["id"]]
    row = rows.get(res["session_id"]) or {}
    # Logged paths are kb-relative (`topics/<topic>/<slug>.md`); questions.json
    # names them relative to topics/.
    sources = [re.sub(r"^topics/", "", s["path"]) for s in row.get("sources") or []]
    expect = q["expect_" + res["side"]]
    ranks = [i + 1 for i, p in enumerate(sources) if p in expect]
    ctx = res["context"] or ""
    res.update(sources=sources, outcome=row.get("outcome"), latency_ms=row.get("latency_ms"),
               rank=ranks[0] if ranks else None,
               fact_in_block=bool(ctx and re.search(q["fact"], ctx, re.I)),
               bytes=len(ctx.encode("utf-8")))
    res["hit"] = res["rank"] is not None or res["fact_in_block"]


def notes(src):
    return sum(f.endswith(".md") for _, _, fs in os.walk(os.path.join(src, "topics")) for f in fs)


def side_runs(side, qid=None):
    return [r for r in results if r["side"] == side and (qid is None or r["id"] == qid)]


summary = {}
for side in SIDES:
    rs = side_runs(side)
    hits = [r for r in rs if r["hit"]]
    ranked = [r["rank"] for r in rs if r["rank"] is not None]
    summary[side] = {
        "runs": len(rs),
        "hits": len(hits),
        "hit_rate": round(len(hits) / max(len(rs), 1), 3),
        "mean_rank": round(sum(ranked) / len(ranked), 2) if ranked else None,
        "injected": sum(bool(r["context"]) for r in rs),
        "mean_bytes": round(sum(r["bytes"] for r in rs) / max(len(rs), 1)),
        "nonzero_exit": sum(r["exit"] != 0 for r in rs),
    }
o, n = summary["old"], summary["new"]
if n["hit_rate"] != o["hit_rate"]:
    verdict = "improved" if n["hit_rate"] > o["hit_rate"] else "worse"
elif o["mean_rank"] is not None and n["mean_rank"] is not None \
        and abs(n["mean_rank"] - o["mean_rank"]) >= 0.5:
    verdict = "improved" if n["mean_rank"] < o["mean_rank"] else "worse"
else:
    verdict = "same"
summary["verdict"] = verdict

md = ["# KB rework: old vs new automatic lookup (naru task 3090)", "",
      f"- Date: {datetime.datetime.now().strftime('%Y-%m-%d %H:%M')}",
      f"- Binary: `{BIN}`",
      f"- KB_OLD: `{SRC_OLD}` ({notes(SRC_OLD)} notes)",
      f"- KB_NEW: `{SRC_NEW}` ({notes(SRC_NEW)} notes)",
      f"- REPEAT: {REPEAT}, questions: {len(questions)}",
      "- Hit = an expected note is in the lookup's sources, or the fact regex matches "
      "the injected block. Rank = position of the first expected note in sources. "
      "Mean rank is over the hits that have a rank (a fact-only hit has none). "
      "Tokens are bytes/4 (est.).",
      "- Caveat: the same (new) binary runs on both sides, so OLD measures today's lookup "
      "code on the pre-rework notes, not the old system end to end. Since task 3045 the "
      "lookup falls back to the pre-claims prompt when no shown note holds claims, so it "
      "is close. 10 questions x REPEAT is a small sample; haiku is nondeterministic.", ""]
for q in questions:
    md += [f"## {q['id']}", "", f"Prompt: {q['prompt']}", "",
           f"Ground truth: fact `/{q['fact']}/i`; old notes "
           + ", ".join(f"`{p}`" for p in q["expect_old"]) + "; new notes "
           + ", ".join(f"`{p}`" for p in q["expect_new"]), ""]
    for side in SIDES:
        rs = side_runs(side, q["id"])
        first = next(r for r in rs if r["repeat"] == 1)
        ranked = [r["rank"] for r in rs if r["rank"] is not None]
        md += [f"### {side.upper()}", "",
               f"hit {sum(r['hit'] for r in rs)}/{REPEAT}, best rank "
               f"{min(ranked) if ranked else 'none'}, bytes {first['bytes']}, "
               f"est. tokens {first['bytes'] // 4} (repeat 1)", ""]
        md += ["```", first["context"].rstrip("\n"), "```"] if first["context"] \
            else ["(nothing injected)"]
        md.append("")
md += ["## Summary", "", "| side | hit rate | hits/runs | mean rank over hits | "
       "mean injected bytes | est. tokens | injected runs | failed runs |", "|---|---|---|---|---|---|---|---|"]
for side in SIDES:
    s = summary[side]
    md.append(f"| {side} | {s['hit_rate']:.3f} | {s['hits']}/{s['runs']} | "
              f"{s['mean_rank'] if s['mean_rank'] is not None else 'n/a'} | "
              f"{s['mean_bytes']} | {s['mean_bytes'] // 4} | {s['injected']} | {s['nonzero_exit']} |")
md += ["", f"Verdict: {verdict}", ""]
open(os.path.join(OUT, "report.md"), "w").write("\n".join(md))
json.dump({"summary": summary, "results": results},
          open(os.path.join(OUT, "results.json"), "w"), indent=1)
print(json.dumps(summary, indent=1))
print("report:", os.path.join(OUT, "report.md"))
