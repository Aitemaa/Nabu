"""report.py <linux.json | windows.json>: writes the chart and the table of that system in docs."""
import json, re, statistics, sys
from pathlib import Path
from xml.sax.saxutils import escape

DOCS = Path(__file__).parent.parent / "docs"
SYSTEM = Path(sys.argv[1]).stem
LIST, COPY = "List a folder of 10,000 files", "Copy a folder of 5,000 small files"
SAME, OTHER = "Copy a 1 GiB file, same drive", "Copy a 1 GiB file to another drive"
if SYSTEM == "linux":
    CHART, TITLE = "benchmark.svg", "Benchmark of Nabu, iNiR Files, Nautilus and cp, mv and ls"
    JOBS = [LIST, COPY, SAME, OTHER, "Move 5,000 files", "Undo that move", "Trash 5,000 files", "Undo that trash"]
    TOOLS = ["Nabu", "iNiR Files", "Nautilus", "cp / mv"]
else:
    CHART, TITLE = "benchmark-windows.svg", "Benchmark of Nabu, File Explorer and the command line on Windows"
    JOBS = [
        "Show a window, folder of 10,000 files", LIST, COPY, "Move a folder of 5,000 small files to another drive",
        SAME, OTHER, "Move 5,000 files", "Undo that move", "Trash 5,000 files", "Undo trash of 5,000 files",
    ]
    TOOLS = ["Nabu", "Nabu, running", "File Explorer", "Command line"]
data = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8-sig"))
middle = {job: {t: statistics.median(ms) for t, ms in data["results"][job].items()} for job in JOBS}


def label(tool, job):
    if tool != "cp / mv": return tool
    return "ls" if job.startswith("List") else "mv" if job.startswith("Move") else "cp"


def time(ms):
    return f"{ms:.1f} ms" if ms < 20 else f"{ms:.0f} ms" if ms < 1000 else f"{ms / 1000:.1f} s"


def missing(tool, job):
    if SYSTEM == "windows" and not (tool == "Command line" and ("Undo" in job or "Trash" in job)):
        return "no window" if tool == "Command line" else "not measured"
    return "not measured" if tool == "Nautilus" else "no undo" if "Undo" in job else "no trash"


WIDTH, COLUMN, BAR, ROW = 760, 390, 190, 22
NAME = 84 if SYSTEM == "linux" else 98
tools = {job: [t for t in TOOLS if SYSTEM == "linux" or t in middle[job]] for job in JOBS}
charted = [job for job in JOBS if len(tools[job]) > 1]
out, y = [], 44
for i, job in enumerate(charted):
    x = i % 2 * COLUMN
    out.append(f'<text class="job" x="{x}" y="{y}">{escape(job)}</text>')
    top = max(middle[job].values())
    for j, tool in enumerate(tools[job]):
        line = y + 21 + j * ROW
        own = " own" if tool.startswith("Nabu") else ""
        ms = middle[job].get(tool)
        out.append(f'<text class="name{own}" x="{x}" y="{line}">{escape(label(tool, job))}</text>')
        if ms is None:
            out.append(f'<text class="name" x="{x + NAME}" y="{line}">{missing(tool, job)}</text>')
            continue
        w = max(2, ms / top * BAR)
        r = min(4, w / 2)
        bar = f"M{x + NAME} {line - 10}h{w - r:.1f}q{r:.1f} 0 {r:.1f} {r:.1f}v{12 - 2 * r:.1f}q0 {r:.1f} -{r:.1f} {r:.1f}h-{w - r:.1f}z"
        out.append(f'<path class="bar{own}" d="{bar}"/>')
        out.append(f'<text class="value{own}" x="{x + NAME + 6 + w:.1f}" y="{line}">{time(ms)}</text>')
    if i % 2 or job == charted[-1]:
        y += 40 + ROW * max(len(tools[j]) for j in charted[i // 2 * 2:i + 1])
height = y - 14
fastest = "Median time, shorter is better. Each job has its own scale."
(DOCS / CHART).write_text(f"""<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {WIDTH} {height}" width="{WIDTH}" height="{height}" role="img" aria-label="{TITLE}. The numbers are in BENCHMARK.md.">
<style>
text{{font:13px system-ui,sans-serif;fill:#59636e}}
.job{{font-weight:600;fill:#1f2328}}.own{{font-weight:600}}text.own,.value{{fill:#1f2328}}
.bar{{fill:#afb8c1}}.bar.own{{fill:#2a78d6}}
@media(prefers-color-scheme:dark){{text{{fill:#9198a1}}.job,text.own,.value{{fill:#f0f6fc}}.bar{{fill:#57606a}}.bar.own{{fill:#3987e5}}}}
</style>
<text x="0" y="14">{fastest}</text>
{chr(10).join(out)}
</svg>
""")

rows = ["| Job | " + " | ".join(TOOLS) + " |", "| :--- |" + " ---: |" * len(TOOLS)]
for job in JOBS:
    best = min(middle[job].values())
    cells = [time(ms) if (ms := middle[job].get(t)) is not None else missing(t, job) for t in TOOLS]
    cells = [f"**{c}**" if middle[job].get(t) == best else c for t, c in zip(TOOLS, cells)]
    rows.append(f"| {job} | " + " | ".join(cells) + " |")
m, v = data["machine"], data["versions"]
memory = lambda t: f"{data['memory_mb'][t]:.0f} MB" if t in data["memory_mb"] else "not measured"
rows.append("| Most memory used | " + " | ".join(memory(t) for t in TOOLS) + " |")
rounds = {t: len(data["results"]["Move 5,000 files"].get(t, [])) for t in TOOLS}
if SYSTEM == "linux":
    rows += ["", f"Medians of {rounds['Nabu']} rounds ({rounds['Nautilus']} for Nautilus) on {data['date']}. {m['cpu']}, Linux {m['kernel']}, {m['drive']}, and {m['other_drive']} as the other drive. " + ", ".join(v.values()) + "."]
else:
    big, far = len(data["results"][SAME]["Nabu"]), len(data["results"][JOBS[3]]["Nabu"])
    rows += ["", f"Medians of {rounds['Nabu']} rounds on {data['date']}, but {big} for the 1 GiB copies, {far} for the folder that goes to another drive, and 1 for trashing 5,000 files. {m['cpu'].strip()}, {m['system']}, {m['drive']}, with Defender on and a hard disk as the other drive. {v['Nabu']}."]
page = DOCS / "BENCHMARK.md"
start, end = f"<!-- {SYSTEM} -->\n", f"<!-- /{SYSTEM} -->"
text = page.read_text()
head, tail = text.split(start)[0], text.split(end)[1]
page.write_text(head + start + "\n".join(rows) + "\n" + end + tail)
