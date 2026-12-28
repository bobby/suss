"""Compare four shared Clojure workloads on five hosts. No timing thresholds."""
import argparse
from collections import Counter
from hashlib import sha256
import json
import os
from pathlib import Path
import platform
import shutil
from statistics import median
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
WORK = (HERE / "workloads.cljc").read_text()
WARMUP, SAMPLES, BATCH = 20, 15, 128
CALL = f"(suite {BATCH} {WARMUP + SAMPLES})"


def expected():
    events = [i * 17 % 64 for i in range(1024)]
    return {
        "histogram": sum((k * k + 1) * v for k, v in Counter(events).items()),
        "pipeline": sum(x + 1 for x in events if (x + 1) % 2 == 0),
        "build-vector": sum(x + 1 for x in events),
        "render": len("".join(f"{x}," for x in events)),
    }


def run(cwd, *args):
    return subprocess.run(args, cwd=cwd, stdout=subprocess.PIPE,
                          text=True, check=True).stdout.strip()


def build(root):
    def write(path, header, clock, entry):
        path.write_text(f"{header}\n(defn now [] {clock})\n{WORK}\n{entry}\n")

    src = root / "src" / "comparison"
    src.mkdir(parents=True)
    for name in ("deps.edn", "deps.sus", "api.wit"):
        shutil.copyfile(HERE / name, root / name)
    write(root / "app.sus",
          "(ns app (:require [monotonic-clock] [suss.async]) "
          "(:require-macros [suss.async :refer [future]]))",
          "(monotonic-clock/now)", f"(defn run [] (future {CALL}))")
    write(root / "native_bench.jank", "(ns native-bench)",
          "(cpp/jank.runtime.current_time)",
          f"(defn -main [& args] (println {CALL}))")
    write(root / "bench.clj", "(ns bench)", "(System/nanoTime)", f"(println {CALL})")
    write(src / "node.cljs", "(ns comparison.node)",
          "(js/Math.round (* 1000000 (js/performance.now)))",
          f"(js/console.log {CALL})")
    run(root, "suss", "compile", "--config", "deps.sus")
    run(root, "jank", "--module-path", ".", "-O", "3", "compile",
        "--name", "native-bench", "native-bench")
    run(root, "clojure", "-J-Xmx1536m", "-M", "-m", "cljs.main",
        "-t", "node", "-O", "advanced", "-o", "node.js", "-c", "comparison.node")
    return {
        "Suss": ["suss", "run", "bench.wasm", "--invoke", "run"],
        "ClojureNative": ["./target/native-bench"],
        "JVM Clojure": ["clojure", "-J-Xmx512m", "-M", "bench.clj"],
        "ClojureScript": ["node", "node.js"],
        "babashka": ["bb", "bench.clj"],
    }


def decode(output):
    rows = output.removesuffix(";").split(";")
    checks = expected()
    count = WARMUP + SAMPLES
    if len(rows) != len(checks) * count:
        raise ValueError(f"Expected {len(checks) * count} batches, got {len(rows)}")
    times = {}
    for index, (name, answer) in enumerate(checks.items()):
        samples = []
        for row in rows[index * count:(index + 1) * count]:
            elapsed, result = map(int, row.split(","))
            if elapsed <= 0 or result != BATCH * answer:
                raise ValueError(f"Invalid timing or checksum for {name}: {row}")
            samples.append(elapsed / BATCH / 1000)
        times[name] = median(samples[WARMUP:])
    return times


# These fixtures deliberately use one world and a known module layout. Check
# the layout before assigning names. A merged module has no byte attribution
# to individual source libraries.
def component_bytes(data, layout):
    if data[:8] != b"\0asm\x0d\0\x01\0":
        raise ValueError("Expected a WebAssembly component")
    pos, modules = 8, []
    while pos < len(data):
        section = data[pos]
        pos += 1
        size = 0
        for shift in range(0, 35, 7):
            byte = data[pos]
            pos += 1
            size |= (byte & 127) << shift
            if byte < 128:
                break
        else:
            raise ValueError("Invalid section length")
        if pos + size > len(data):
            raise ValueError("Truncated component section")
        if section == 1:
            if data[pos:pos + 8] != b"\0asm\x01\0\0\0":
                raise ValueError("Expected an embedded core module")
            modules.append(size)
        pos += size
    if len(modules) != len(layout):
        raise ValueError(f"Unexpected layout for {layout}: {modules}")
    sizes = dict(zip(layout, modules, strict=True))
    sizes["component_overhead"] = len(data) - sum(modules)
    if sum(sizes.values()) != len(data):
        raise ValueError("Incomplete component attribution")
    return sizes


def artifacts(root, output, modes, fixtures):
    """Measure native CLI cold compilation and process start through first result."""
    import gzip
    import sys
    import time
    import zlib

    executable = shutil.which("suss")
    if not executable:
        raise FileNotFoundError("Put the Suss CLI under test on PATH")
    cli = Path(executable).resolve()
    if "--tree-shake" not in run(root, cli, "--help"):
        raise ValueError("Use a Suss CLI that supports explicit tree shaking for all measurements")
    receipt = {"suss": run(root, cli, "--version"), "executable_sha256": sha256(cli.read_bytes()).hexdigest(),
               "platform": platform.platform(), "python": sys.version, "zlib": zlib.ZLIB_RUNTIME_VERSION,
               "driver_sha256": sha256(Path(__file__).read_bytes()).hexdigest(), "results": []}
    if "size" in modes:
        receipt["binaryen"] = run(root, os.environ.get("SUSS_WASM_OPT", "wasm-opt"), "--version")
    # Name, implementation, WIT signature, expected output, optional library.
    cases = [
        ("noop", "nil", "func()", "", None),
        ("arithmetic", "(+ 40 2)", "func() -> s64", "42", None),
        ("string", '(str "answer" 42)', "func() -> string", "answer42", None),
        ("map", "(get {:a 42} :a)", "func() -> s64", "42", None),
        ("empty", "nil", "func()", "", "(ns stuff)"),
        ("unused", "nil", "func()", "", "(ns stuff) (defn unused [xs] (map inc (reverse xs)))"),
        ("called", "(s/twice 21)", "func() -> s64", "42", "(ns stuff) (defn twice [x] (+ x x))"),
        ("stdlib", "nil", "func()", "", "clojure.string"),
        ("async", "(+ 40 2)", "async func() -> s64", "42", None),
        ("command", "(println 42)", None, "42", None),
    ]
    unknown = set(fixtures).difference(row[0] for row in cases)
    if unknown:
        raise ValueError(f"Unknown fixture(s) {sorted(unknown)}")
    for name, body, signature, expected_output, dep in cases:
        if fixtures and name not in fixtures:
            continue
        req = ""
        if dep:
            ns = "clojure.string" if name == "stdlib" else "stuff"
            req = " (:require [" + ns + " :as s])"
            if name != "stdlib":
                (root / "stuff.sus").write_text(dep)
        entry = "^:export ping []" if signature else "-main [& args]"
        source = f"(ns tiny{req})\n(defn {entry} {body})\n"
        (root / "tiny.sus").write_text(source)
        if signature:
            (root / "tiny.wit").write_text(f"package demo:tiny; world api {{ export ping: {signature}; }}")
        for mode in modes:
            row = {"case": name, "mode": mode, "target": "component" if signature else "command"}
            receipt["results"].append(row)
            if not signature and mode in ("core", "size"):
                row["unsupported"] = "Command mode has no separate core-only or Binaryen policy"
                continue
            flags = {"full": ["--no-tree-shake"], "core": [], "linked": ["--tree-shake"],
                     "size": ["--tree-shake", "--opt-level", "Os"]}[mode]
            args = ["-w", "tiny.wit", "--wit-world", "api"] if signature else ["--main", "tiny"]
            cmd = [cli, "--no-cache", "compile", "tiny.sus", *args, "--src", ".", *flags, "-o", "out.wasm"]
            env = dict(os.environ, SUSS_AOT_CORE="pruned" if mode == "core" else "full")
            start = time.perf_counter()
            subprocess.run(cmd, cwd=root, check=True, env=env, stdout=subprocess.PIPE)
            row["compile_seconds"] = time.perf_counter() - start
            start = time.perf_counter()
            answer = run(root, cli, "--no-cache", "run", "out.wasm", *(["--invoke", "ping"] if signature else []))
            row["start_to_result_seconds"] = time.perf_counter() - start
            if answer != expected_output:
                raise ValueError(f"{name} {mode}: expected {expected_output!r}, got {answer!r}")
            data = (root / "out.wasm").read_bytes()
            layout = ["runtime"] + ([] if signature else ["memory"]) + ["bindings", "bootstrap"]
            if dep:
                layout.append(ns)
            layout.extend(["namespace", "definition"])
            if not signature:
                layout.append("command_entry")
            layout.extend(["load", "adapter"])
            if mode == "size":
                layout = ["merged"]
            if not signature:
                layout.extend(["exit", "stdout"])
            if name == "string":
                layout.append("allocator")
            if name == "async":
                if mode == "size":
                    layout.append("async_bridge")
                else:
                    layout.insert(1, "memory")
                    layout[-1:] = ["context", "driver", "codec", "schema", "group", "wake"]
            row.update(sha256=sha256(data).hexdigest(), raw=len(data), gzip=len(gzip.compress(data, compresslevel=9, mtime=0)),
                       modules=component_bytes(data, layout), flags=flags, result=answer)
            print(json.dumps(row), flush=True)
            (output / "artifacts.json").write_text(json.dumps(receipt, indent=2) + "\n")
    (output / "artifacts.json").write_text(json.dumps(receipt, indent=2) + "\n")


BUDGET_CASES = {"noop", "empty", "unused"}


def check_budgets(rows):
    linked = {row["case"]: row for row in rows if row["mode"] == "linked"}
    if missing := BUDGET_CASES.difference(linked):
        raise ValueError(f"Missing linked fixtures {sorted(missing)}")
    for metric, limit in (("raw", 2_320_000), ("gzip", 545_000)):
        actual = linked["noop"][metric]
        if actual > limit:
            raise ValueError(f"Linked noop {metric} is {actual} bytes, budget {limit}")
    empty, unused = linked["empty"], linked["unused"]
    if unused["raw"] > empty["raw"]:
        raise ValueError(f"Unused function added {unused['raw'] - empty['raw']} bytes")
    for name in ("runtime", "bindings", "bootstrap", "stuff"):
        if unused["modules"][name] != empty["modules"][name]:
            raise ValueError(f"Unused function changed {name} size")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--artifacts", choices=["full", "core", "linked", "size"], nargs="+",
                        help="measure Suss artifact size, build and startup instead of host throughput")
    parser.add_argument("--fixtures", nargs="+", default=[],
                        help="limit artifact measurements to named fixtures")
    parser.add_argument("--check-budgets", action="store_true",
                        help="enforce linked no-op and unused-function size limits")
    args = parser.parse_args()
    if args.check_budgets and ("linked" not in (args.artifacts or []) or
                               (args.fixtures and not BUDGET_CASES.issubset(args.fixtures))):
        parser.error("--check-budgets requires --artifacts linked with noop, empty and unused")
    if args.fixtures and not args.artifacts:
        parser.error("--fixtures requires --artifacts")
    if args.output.exists():
        parser.error("choose a fresh output directory")
    args.output.mkdir(parents=True)
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        if args.artifacts:
            artifacts(root, args.output, args.artifacts, args.fixtures)
            if args.check_budgets:
                check_budgets(json.loads((args.output / "artifacts.json").read_text())["results"])
            return
        commands = build(root)
        receipt = {
            "workloads_sha256": sha256(WORK.encode()).hexdigest(),
            "driver_sha256": sha256(Path(__file__).read_bytes()).hexdigest(),
            "suss_sha256": sha256(Path(shutil.which("suss")).read_bytes()).hexdigest(),
            "dependencies": (HERE / "deps.edn").read_text(),
            "warmup": WARMUP,
            "samples": SAMPLES,
            "batch": BATCH,
            "machine": platform.platform(),
            "affinity": sorted(os.sched_getaffinity(0)) if hasattr(os, "sched_getaffinity") else None,
            "suss": run(root, "suss", "--version"),
            "jank": run(root, "jank", "print-binary-version"),
            "clojure": run(root, "clojure", "-M", "-e",
                            "(println (clojure-version) (System/getProperty \"java.version\"))"),
            "node": run(root, "node", "--version"),
            "bb": run(root, "bb", "--version"),
        }
        (args.output / "versions.json").write_text(json.dumps(receipt, indent=2))
        names = list(commands)
        results = {name: [] for name in names}
        for i, order in enumerate((names, names[::-1], names[2:] + names[:2])):
            for host in order:
                print(f"Running {host}, pass {i + 1}", flush=True)
                output = run(root, *commands[host])
                (args.output / f"{host}-{i + 1}.txt").write_text(output)
                results[host].append(decode(output))

    print("Microseconds per 1,024 inputs, median [min–max] across process medians")
    print("Workload", *names, sep=" | ")
    for case in expected():
        cells = []
        for name in names:
            values = [row[case] for row in results[name]]
            cells.append(f"{median(values):.1f} [{min(values):.1f}–{max(values):.1f}]")
        print(case, *cells, sep=" | ")


if __name__ == "__main__":
    main()
