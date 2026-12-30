"""End-to-end checks for an installed Candle SDK. Work in a disposable project."""
import argparse
import os
from pathlib import Path
import statistics
import struct
import subprocess
import tempfile
from concurrent.futures import ThreadPoolExecutor


ROOT = Path(__file__).resolve().parents[1]
TOOLS = ROOT / "tools/devtools"
EXAMPLES = ROOT / "examples"
EXT = ".exe" if os.name == "nt" else ""


class Recording:
    """Parse independently from the GUI, checking cross-record invariants."""

    def __init__(self, path):
        self.raw = path.read_text(encoding="utf-8")
        rows = [line.split("\t") for line in self.raw.splitlines()]
        h = self.header = rows[0]
        assert len(h) == 16 and h[:2] == ["CANDLE", "1"]
        self.rows = rows[1:-1]
        events = self.get("T")
        assert rows[-1] == ["END", str(len(events))]
        assert [int(x[3]) for x in events] == sorted(int(x[3]) for x in events)
        assert all(0 <= int(x[3]) <= int(x[3])+int(x[4]) <= int(h[3]) for x in events)
        assert int(h[6]) == int(h[10]) + int(h[8])
        assert sum(int(x[3]) for x in self.get("O")) == int(h[8])
        if os.name == "nt":
            assert sum(int(x[2]) for x in self.get("B")) == int(h[13])
        if h[12] == "0":
            assert len(self.events("GC")) == int(h[9])
            assert sum(int(x[4]) for x in self.events("GC")) == int(h[11])
            assert sum(int(x[6])-int(x[7]) for x in self.events("GC")) == int(h[10])
        if h[14] == "timeline":
            assert not self.get("F") and not self.get("N")
        else:
            assert self.get("F") and self.get("N")
            costs = {int(f[1]): f for f in self.get("F")}
            assert all(0 <= int(f[4]) <= int(f[5]) and int(f[6]) <= int(f[5])
                       for f in costs.values())
            if h[15] == "0":
                calls, total, exclusive = {}, {}, {}
                tree = {int(n[1]): n for n in self.get("N")}
                for i, node in tree.items():
                    parent, fn, n, ns = map(int, node[2:6])
                    assert parent < i
                    calls[fn] = calls.get(fn, 0) + n
                    total[fn] = total.get(fn, 0) + ns
                    exclusive[fn] = exclusive.get(fn, 0) + ns
                    if parent:
                        assert node[6] == tree[parent][6]
                        up = int(tree[parent][3])
                        exclusive[up] -= ns
                assert set(costs) == set(calls)
                for fn, f in costs.items():
                    assert [calls[fn], exclusive[fn], total[fn]] == list(map(int, f[3:6])), f

    def get(self, tag):
        return [x for x in self.rows if x[0] == tag]

    def events(self, kind):
        return [x for x in self.get("T") if x[1] == kind]

    def signal_graph(self):
        labels = {(s[1], s[2]): s[3] for s in self.get("L")}
        sent = {(s[5], s[6]): int(s[3]) for s in self.events("Signal")}
        started = {(s[5], s[6]): int(s[3]) for s in self.events("Section")}
        assert labels.keys() == sent.keys() and sent
        for d in self.events("Dependency"):
            assert sent[d[5], d[7]] <= int(d[3])+int(d[4]) <= started[d[5], d[6]]
        return sorted(labels.values())


def suite(cc, work, gui, bench):
    env = dict(os.environ, CANDLE_ROOT=str(cc.parent.parent), CANDLE_LIB=str(ROOT / "pkgs"))
    for name in ("CANDLE_NO_CACHE", "CANDLE_PROFILE_PATH", "CANDLE_GC_THRESHOLD",
                 "CANDLE_PARALLEL_WORKERS"):
        env.pop(name, None)

    def run(*cmd, code=0, **settings):
        si = None
        if os.name == "nt":
            si = subprocess.STARTUPINFO()
            si.dwFlags |= subprocess.STARTF_USESHOWWINDOW
            si.wShowWindow = subprocess.SW_HIDE
        p = subprocess.run(cmd, cwd=work, capture_output=True, env={**env, **settings},
                           timeout=90, startupinfo=si, text=True, encoding="utf-8", errors="replace")
        assert p.returncode == code, (cmd, p.returncode, p.stdout[-500:], p.stderr[-1400:])
        return p

    def profile(src, name, *opts, **settings):
        path = work / (name + ".ctrace")
        p = run(cc, "profile", src, "-o", path, *opts, **settings)
        return p, Recording(path)

    def fixture(name, body):
        path = work / (name + ".candle")
        path.write_text(body, encoding="utf-8")
        return path

    src = TOOLS / "pipeline.candle"
    ordinary = work / ("release" + EXT)
    run(cc, "build", src, "--release", "-o", ordinary)
    expected = run(ordinary).stdout.strip()
    assert expected == "21327467961"
    cache = work / "build/release/pipeline"
    normal = (cache / "pipeline.ll").read_bytes()
    assert b"candle_dev_" not in normal
    p, trace = profile(src, "pipeline", CANDLE_GC_THRESHOLD="1400")
    assert p.stdout.strip() == expected and trace.header[14] == "calls"
    assert trace.events("GC") and trace.events("Await") and trace.events("Timer")
    assert trace.signal_graph() == ["ready"]*3 + ["tiles"]*3
    assert len(trace.events("Team")) == 3 and len(trace.events("Section")) == 12
    assert any(f[2:4] == ["integrate", "15"] for f in trace.get("F"))
    names = {x[1]: x[2] for x in trace.get("O")}
    assert any(names[e[1]] == "Batch" for e in trace.get("E"))
    assert any(names[e[2]] == "String" and int(e[3]) == 900 for e in trace.get("E"))
    assert b"candle_dev_enter" in (cache / "profile-calls/pipeline.ll").read_bytes()
    p, fast = profile(src, "fast", "--timeline")
    assert p.stdout.strip() == expected and fast.header[14] == "timeline"
    assert fast.signal_graph() == trace.signal_graph()
    assert b"call void @candle_dev_enter" not in (cache / "profile-timeline/pipeline.ll").read_bytes()
    p, chosen = profile(src, "chosen", "--focus", "integrate,processBatch")
    assert p.stdout.strip() == expected and chosen.header[14] == "focus"
    assert {row[2] for row in chosen.get("F")} == {"processBatch", "integrate"}
    p, single = profile(src, "single", "--focus", "processBatch")
    assert [row[2] for row in single.get("F")] == ["processBatch"]
    run(cc, "profile", src, "--focus", "absentFunction", code=1)
    run(cc, "profile", src, "--focus", "processBatch", "--timeline", code=1)
    assert (cache / "pipeline.ll").read_bytes() == normal
    assert run(ordinary).stdout.strip() == expected
    print("PASS  release isolation, pipeline, async timers, heap graph, cross-thread costs", flush=True)

    signal = EXAMPLES / "parallel_signal_graph.candle"
    p, nested = profile(signal, "nested", "--timeline")
    assert "signal-graph-ok" in p.stdout and len(nested.signal_graph()) == 48
    p, cut = profile(signal, "cut", "--events", "64")
    assert len(cut.get("T")) == 64 and int(cut.header[12]) > 0 and "dropped" in p.stderr
    p, gc = profile(EXAMPLES / "parallel_gc_stress.candle", "gc")
    assert "parallel-gc-ok" in p.stdout and gc.events("Stride")
    p, reductions = profile(EXAMPLES / "parallel_double.candle", "reduce", "--timeline")
    assert "double-reductions-ok" in p.stdout and reductions.events("Range")
    p, interleaved = profile(EXAMPLES / "async_interleaving.candle", "async")
    assert p.stdout.strip() == "RAB!ABAB" and interleaved.events("Fail")
    p, wasm = profile(ROOT / "lib/wasm/examples/add.candle", "wasm")
    assert p.stdout.split() == ["30", "42"]
    print("PASS  nested signals, capped trace, parallel GC, reductions, failed Future, Wasm", flush=True)

    recursion = fixture("recursion", """int depth(int n) {
        if (n==0) {return 9;} return n+depth(n-1);
    }
    int main() {List<String> args=argv();print(args[1]);print(depth(7));return 37;}""")
    p, r = profile(recursion, "two words", "--", "SECRET VALUE", code=37)
    assert p.stdout.splitlines() == ["SECRET VALUE", "37"] and "SECRET VALUE" not in r.raw
    assert any(f[2:4] == ["depth", "8"] for f in r.get("F"))
    failed = fixture("failed", 'int main() {throw "unhandled-message";}')
    p, err = profile(failed, "error", code=1)
    assert "unhandled-message" in p.stdout+p.stderr and "unhandled-message" not in err.raw
    run(cc, "profile", src, "--events", "63", code=1)
    run(cc, "profile", src, "--events", "100001", code=1)
    run(cc, "profile", src, "-o", src, code=1)
    run(cc, "devtools", "missing.ctrace", code=1)
    old = (work / "pipeline.ctrace").read_bytes()
    run(cc, "profile", fixture("invalid", "int main( {"), "-o", "pipeline.ctrace", code=1)
    assert (work / "pipeline.ctrace").read_bytes() == old
    with ThreadPoolExecutor(max_workers=2) as pool:
        results = list(pool.map(lambda name: profile(src, name), ("parallel1", "parallel2")))
    assert all(p.stdout.strip() == expected for p, _ in results)
    assert not list(work.rglob("*.partial")) and not list((work / "build/devtools").glob("*.exe"))
    print("PASS  recursion, args, privacy, exit status, errors, previous trace, concurrent sessions", flush=True)

    if gui:
        viewer = cc.with_name("candle-devtools"+EXT)
        bad = work / "truncated.ctrace"
        bad.write_text(trace.raw.rsplit("END\t", 1)[0], encoding="utf-8")
        run(viewer, "--png", bad, "bad.png", code=1)
        broken = trace.raw.replace("N\t1\t0\t", "N\t1\t1\t", 1)
        assert trace.raw != broken
        (work / "bad.ctrace").write_text(broken, encoding="utf-8")
        run(viewer, "--png", "bad.ctrace", "bad.png", code=1)
        run(viewer, "--png", "pipeline.ctrace", "bad.png", "7", code=2)
        run(viewer, "--png", "pipeline.ctrace", "pipeline.ctrace", code=2)
        assert not (work / "bad.png").exists()
        assert (work / "pipeline.ctrace").read_bytes() == old
        (work / "broken.exe").write_bytes(b"MZ" + bytes(158))
        run(viewer, "--png", "broken.exe", "bad.png", code=1)
        p, ui = profile(TOOLS / "reader_check.candle", "self", "--grandeur", "cpu",
                        "--", "pipeline.ctrace", bad)
        assert "viewer-ok" in p.stdout and len(ui.events("Frame")) == 21
        assert all(int(f[6]) >= int(f[7]) > 0 for f in ui.events("Frame"))
        inputs = [("self.ctrace" if i == 5 else "pipeline.ctrace", i) for i in range(7)]
        inputs += [(ordinary, 6), ("fast.ctrace", 1), ("cut.ctrace", 2), ("async.ctrace", 4), ("chosen.ctrace", 1)]
        seen = set()
        for j, (source, page) in enumerate(inputs):
            png = work / f"page{j}.png"
            run(viewer, "--png", source, png, str(page))
            data = png.read_bytes()
            assert data.startswith(b"\x89PNG\r\n\x1a\n")
            assert struct.unpack(">II", data[16:24]) == (1240, 820)
            assert len(data) > 12000
            seen.add(data)
        assert len(seen) == len(inputs)
        print("PASS  GUI, 21 callbacks, 12 exports, static PE, corrupt and incomplete traces", flush=True)

    if bench:
        # Timestamp inside the process. Do not mix compilation or trace I/O into the results.
        bench_src = fixture("workload", """import grandeur.abstraction.ffi;
int mix(int state,int count) {
    int x=state;
    for (int i=0;i<count;i++) {x=(1664525*x+1013904223)&4294967295;}
    return x;
}
int test(int n,int span) {
    int x=25;
    for (int i=0;i<n;i++) {x=mix(x+i,span);}
    return x;
}
int main() {
    double a=grandeur_clock_ms();
    int coarse=test(60,1500000);
    double b=grandeur_clock_ms();
    int fine=test(500000,64);
    double c=grandeur_clock_ms();
    print(coarse);print(fine);print(b-a);print(c-b);
    return 0;
}""")
        exe = work / ("workload"+EXT)
        run(cc, "build", bench_src, "--release", "--grandeur", "cpu", "-o", exe)
        baseline = run(exe).stdout.splitlines()[:2]
        samples = {"normal": [], "timeline": [], "focus": [], "calls": []}
        order = list(samples)
        for i in range(6):
            for mode in order:
                if mode == "normal":
                    p = run(exe)
                else:
                    opts = ["--timeline"] if mode == "timeline" else []
                    if mode == "focus":
                        opts = ["--focus", "test"]
                    p, data = profile(bench_src, mode, "--grandeur", "cpu", *opts)
                    if mode == "focus":
                        assert [f[2:4] for f in data.get("F")] == [["test", "2"]]
                    if mode == "calls":
                        assert any(f[2:4] == ["mix", "500060"] for f in data.get("F"))
                lines = p.stdout.splitlines()
                assert lines[:2] == baseline
                if i:
                    samples[mode].append([float(x) for x in lines[2:]])
            order = order[1:]+order[:1]
        for mode, values in samples.items():
            medians = [round(statistics.median(ns), 3) for ns in zip(*values)]
            print(f"{mode}: medians in ms (coarse / fine) {medians}, trials {values}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", type=Path, default=ROOT / "bin" / ("candlec"+EXT))
    parser.add_argument("--gui", action="store_true", help="exercise the Windows Grandeur viewer")
    parser.add_argument("--bench", action="store_true", help="measure opt-in overhead on Windows")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="Candle DevTools ") as tmp:
        suite(args.compiler.resolve(), Path(tmp), args.gui, args.bench)
