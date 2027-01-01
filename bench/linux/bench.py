"""Times file managers on the same file jobs. Started by run.sh, away from the real home and trash."""
import hashlib, json, os, platform, shutil, statistics, subprocess, sys, threading, time
from pathlib import Path
try:
    import gi
    from gi.repository import Gio, GLib
except ImportError:
    Gio = None

NABU, INIR, WORK, OTHER, OUT, ROUNDS = sys.argv[1], sys.argv[2], *map(Path, sys.argv[3:6]), int(sys.argv[6])
SMALL, BIG = 5000, 1 << 30
ENV = dict(os.environ)


def usage(pid):
    f = Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()
    return (int(f[11]) + int(f[12])) / os.sysconf("SC_CLK_TCK")


def peak(pid):
    for l in Path(f"/proc/{pid}/status").read_text().splitlines():
        if l.startswith("VmHWM"):
            return int(l.split()[1]) / 1024


class Program:
    """A program that is started for every job, which is included in its time."""
    mem = 0
    watch = False

    def run(self, *args):
        t = time.perf_counter()
        p = subprocess.Popen(args, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, env=ENV)
        while self.watch and p.poll() is None:
            try: self.mem = max(self.mem, peak(p.pid) or 0)
            except OSError: break
        err = p.stderr.read()
        status = p.wait()
        t = time.perf_counter() - t
        assert status == 0, err[:500]
        return t


class Nabu(Program):
    name = "Nabu"
    binary = NABU
    def list(self, d): return self.run(self.binary, "list", "--json", str(d))
    def copy(self, paths, dest): return self.run(self.binary, "copy", *paths, f"{dest}/")
    def move(self, paths, dest): return self.run(self.binary, "move", *paths, f"{dest}/")
    def trash(self, paths): return self.run(self.binary, "trash", *paths)
    def undo(self): return self.run(self.binary, "undo")


class Coreutils(Program):
    name = "cp / mv"
    def list(self, d): return self.run("ls", "-l", str(d))
    def copy(self, paths, dest): return self.run("cp", "-a", "-t", str(dest), *paths)
    def move(self, paths, dest): return self.run("mv", "-n", "-t", str(dest), *paths)


class Inir:
    name = "iNiR Files"

    def __init__(self):
        self.p = subprocess.Popen([INIR], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, env=ENV)
        self.p.stdout.readline()
        self.id, self.last = 0, None

    def send(self, op, **args):
        self.id += 1
        line = json.dumps({"id": self.id, "op": op, **args}).encode() + b"\n"
        t = time.perf_counter()
        self.p.stdin.write(line); self.p.stdin.flush()
        return t

    def list(self, d):
        t = self.send("list", path=str(d), hidden=False, sort="name", desc=False, dirsFirst=True, counts=False)
        while True:
            line = self.p.stdout.readline()
            if b'"entries"' in line[:20]:
                return time.perf_counter() - t

    def job(self, op, **args):
        t = self.send(op, **args)
        while True:
            line = self.p.stdout.readline()
            if b'"event":"job"' not in line: continue
            e = json.loads(line) if b'"state":"scan"' not in line and b'"state":"running"' not in line else None
            if e and e["state"] in ("done", "failed", "cancelled"):
                t = time.perf_counter() - t
                assert e["state"] == "done" and not e["errors"], str(e)[:500]
                self.last = e
                return t

    def copy(self, paths, dest): return self.job("copy", paths=paths, dest=str(dest))
    def move(self, paths, dest): return self.job("move", paths=paths, dest=str(dest))
    def trash(self, paths): return self.job("trash", paths=paths)

    def undo(self):
        e = self.last
        if e["kind"] == "trash": return self.job("untrash", paths=e["trashed"])
        return self.job("movepairs", pairs=[[b, a] for a, b in e["moved"]])

    @property
    def mem(self): return peak(self.p.pid)


class Nautilus:
    name = "Nautilus"

    mem = 0

    def start(self):
        self.p = subprocess.Popen(["nautilus", "--gapplication-service"], env=ENV, stdout=subprocess.DEVNULL, stderr=open(WORK / "nautilus.log", "a"))
        bus = Gio.bus_get_sync(Gio.BusType.SESSION)
        for _ in range(100):
            time.sleep(0.05)
            self.proxy = Gio.DBusProxy.new_sync(bus, Gio.DBusProxyFlags.DO_NOT_AUTO_START, None, "org.gnome.Nautilus", "/org/gnome/Nautilus/FileOperations2", "org.gnome.Nautilus.FileOperations2")
            if self.proxy.get_name_owner(): break
        else: raise SystemExit("nautilus did not start")
        self.loop, self.want, self.end, self.timed_out = GLib.MainLoop(), None, 0, False
        self.proxy.connect("g-properties-changed", self.changed)

    def changed(self, _, props, __):
        v = props.unpack().get("UndoStatus")
        if v is not None and v == self.want:
            self.end = time.perf_counter()
            self.loop.quit()

    def call(self, want, method, sig, *args):
        """Nautilus reports the end of a job by changing UndoStatus."""
        self.want, self.timed_out = want, False
        def late(): self.timed_out = True; self.loop.quit(); return False
        timer = GLib.timeout_add_seconds(20, late)
        v = GLib.Variant(sig, args)
        t = time.perf_counter()
        self.proxy.call(method, v, Gio.DBusCallFlags.NONE, 40000, None, None)
        self.loop.run()
        if self.timed_out: raise RuntimeError(f"nautilus {method} gave no result")
        GLib.source_remove(timer)
        return self.end - t

    def reset(self):
        if self.proxy.get_cached_property("UndoStatus").unpack() == 2: return
        a, b = WORK / "reset-a", WORK / "reset-b"
        a.mkdir(exist_ok=True); b.mkdir(exist_ok=True); (a / "x").touch()
        st = self.proxy.get_cached_property("UndoStatus").unpack()
        self.proxy.call_sync("MoveURIs", GLib.Variant("(assa{sv})", ([(a / "x").as_uri()], b.as_uri(), {})), 0, 5000, None)
        ctx, end = GLib.MainContext.default(), time.time() + 5
        while not (b / "x").exists() and time.time() < end: ctx.iteration(False); time.sleep(0.005)
        time.sleep(0.2)
        while ctx.iteration(False): pass
        self.undo()

    def copy(self, paths, dest):
        return self.call(1, "CopyURIs", "(assa{sv})", [Path(p).as_uri() for p in paths], dest.as_uri(), {})
    def move(self, paths, dest):
        return self.call(1, "MoveURIs", "(assa{sv})", [Path(p).as_uri() for p in paths], dest.as_uri(), {})
    def trash(self, paths):
        return self.call(1, "TrashURIs", "(asa{sv})", [Path(p).as_uri() for p in paths], {})
    def undo(self): return self.call(2, "Undo", "(a{sv})", {})

    def stop(self):
        self.mem = max(self.mem, peak(self.p.pid))
        self.p.kill(); self.p.wait(); time.sleep(0.2)


def count(d): return sum(len(f) for _, _, f in os.walk(d))

def digest(d):
    h = hashlib.blake2b()
    for root, dirs, files in os.walk(d):
        dirs.sort()
        for f in sorted(files):
            p = Path(root, f); h.update(str(p.relative_to(d)).encode()); h.update(p.read_bytes())
    return h.hexdigest()

def same_big(p):
    with open(p, "rb") as f: return hashlib.file_digest(f, "blake2b").hexdigest()

def fresh(d):
    shutil.rmtree(d, ignore_errors=True); d.mkdir(parents=True); return d


results, notes = {}, []
def note(job, tool, seconds): results.setdefault(job, {}).setdefault(tool.name, []).append(seconds)

for i in range(50):
    d = WORK / "tree" / f"{i:02}"; d.mkdir(parents=True)
    for j in range(SMALL // 50): (d / f"{j}.bin").write_bytes(os.urandom(4096))
flat = WORK / "flat"; flat.mkdir()
for i in range(SMALL): (flat / f"photo {i}.jpg").write_bytes(b"x" * 100)
many = WORK / "many"; many.mkdir()
for i in range(10000): (many / f"file {i}.txt").touch()
big = WORK / "big.bin"
with open(big, "wb") as f:
    for _ in range(BIG >> 24): f.write(os.urandom(1 << 24))
tree_sum, flat_sum, big_sum = digest(WORK / "tree"), digest(flat), same_big(big)

kinds = {"nabu": Nabu, "inir": Inir, "nautilus": Nautilus, "coreutils": Coreutils}
found = {"nabu": True, "inir": bool(INIR), "nautilus": bool(Gio and shutil.which("nautilus")), "coreutils": True}
tools = [kinds[k]() for k in sys.argv[7:] or kinds if found[k]]
for r in range(ROUNDS):
    for tool in tools[r % len(tools):] + tools[:r % len(tools)]:
        if isinstance(tool, Nautilus): tool.start()
        def ready():
            if isinstance(tool, Nautilus): tool.reset()
            os.sync()
        if hasattr(tool, "list"): note("List a folder of 10,000 files", tool, tool.list(many))
        out = fresh(WORK / "out"); ready()
        note("Copy a folder of 5,000 small files", tool, tool.copy([str(WORK / "tree")], out))
        assert count(out / "tree") == SMALL
        if r == 0: assert digest(out / "tree") == tree_sum, (tool.name, "tree copy")
        out = fresh(WORK / "out"); ready()
        note("Copy a 1 GiB file, same drive", tool, tool.copy([str(big)], out))
        if r == 0: assert same_big(out / "big.bin") == big_sum, (tool.name, "big copy")
        fresh(WORK / "out"); out = fresh(OTHER / "out"); ready()
        note("Copy a 1 GiB file to another drive", tool, tool.copy([str(big)], out))
        assert (out / "big.bin").stat().st_size == BIG
        if r == 0: assert same_big(out / "big.bin") == big_sum, (tool.name, "other drive")
        fresh(OTHER / "out")
        paths = [str(p) for p in flat.iterdir()]
        out = fresh(WORK / "out"); ready()
        note("Move 5,000 files", tool, tool.move(paths, out))
        assert count(out) == SMALL and count(flat) == 0, (tool.name, "move", count(out), count(flat))
        if hasattr(tool, "undo"):
            note("Undo that move", tool, tool.undo())
            assert count(flat) == SMALL, (tool.name, "undo move", count(flat))
            ready()
            note("Trash 5,000 files", tool, tool.trash(paths))
            assert count(flat) == 0, (tool.name, "trash", count(flat))
            os.sync()
            try: note("Undo that trash", tool, tool.undo())
            except RuntimeError as e:
                print("NOT MEASURED:", tool.name, e, "files back:", count(flat), flush=True)
                for p in (Path(ENV["XDG_DATA_HOME"]) / "Trash/files").iterdir(): p.rename(flat / p.name)
            assert count(flat) == SMALL, (tool.name, "undo trash", count(flat))
        else:
            for p in out.iterdir(): p.rename(flat / p.name)
        if r in (0, ROUNDS - 1): assert digest(flat) == flat_sum, (tool.name, "files changed")
        if isinstance(tool, Nautilus): tool.stop()
for tool in [t for t in tools if isinstance(t, Program)]:
    tool.watch = True
    tool.list(many); tool.copy([str(WORK / "tree")], fresh(WORK / "out"))
    out = fresh(WORK / "out")
    tool.move([str(p) for p in flat.iterdir()], out)
    if isinstance(tool, Nabu):
        tool.undo(); tool.trash([str(p) for p in flat.iterdir()]); tool.undo()
    else:
        for p in out.iterdir(): p.rename(flat / p.name)


def line(*args): return subprocess.run(args, capture_output=True, text=True).stdout.split("\n")[0].strip()

cpu = next((l.split(":")[1].strip() for l in open("/proc/cpuinfo") if l.startswith("model name")), "")
data = json.loads(OUT.read_text()) if OUT.exists() else {"results": {}, "memory_mb": {}}
data["machine"] = {"cpu": cpu, "kernel": platform.release(), "drive": line("findmnt", "-no", "FSTYPE", "-T", str(WORK)), "other_drive": line("findmnt", "-no", "FSTYPE", "-T", str(OTHER))}
data["versions"] = data.get("versions", {}) | {t.name: v for t, v in ((t, {Nabu: lambda: line(NABU, "--version"), Nautilus: lambda: line("nautilus", "--version"), Coreutils: lambda: line("cp", "--version")}.get(type(t), lambda: "")()) for t in tools) if v}
data["date"] = time.strftime("%Y-%m-%d")
for job, by in results.items():
    for name, times in by.items(): data["results"].setdefault(job, {})[name] = [round(t * 1000, 2) for t in times]
for tool in tools: data["memory_mb"][tool.name] = round(tool.mem, 1)
OUT.write_text(json.dumps(data, indent=1) + "\n")
for job, by in results.items():
    print(job)
    for t, s in by.items(): print(f"   {t:<11} median {statistics.median(s)*1000:8.1f} ms   min {min(s)*1000:8.1f}   max {max(s)*1000:8.1f}   n={len(s)}")
print({t.name: f"{t.mem:.1f} MB" for t in tools})
for t in tools:
    if isinstance(t, Inir): t.p.kill()
