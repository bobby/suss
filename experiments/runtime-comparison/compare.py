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


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    if args.output.exists():
        parser.error("choose a fresh output directory")
    args.output.mkdir(parents=True)
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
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
