#!/usr/bin/env python3
"""Run a complete, disjoint partition of Cargo integration-test targets.

Libraries, binaries, examples and doctests are executed by the foundation job.
Discover targets from locked Cargo metadata so new integration suites cannot be
silently omitted. Invoke Cargo (rather than executables) to preserve its test env.

Shards are balanced by the measured times in ci_test_weights.json. A target
slower than half a shard is split by test name: every part but the last runs
named tests, and the last skips those names, so it also runs any test added
since the weights were recorded. Refresh the weights from the logs of recent
CI runs, one directory per run; times are averaged over the runs:

    gh api repos/OWNER/REPO/actions/jobs/JOB/logs > RUN/JOB.log   # each shard
    python3 scripts/ci_test_shards.py --record RUN... > scripts/ci_test_weights.json
"""
import argparse
import json
import re
import subprocess
import sys
from datetime import datetime, timedelta
from pathlib import Path

WEIGHTS = Path(__file__).with_name("ci_test_weights.json")


def targets_of(metadata):
    members = set(metadata["workspace_members"])
    targets = sorted(
        (package["name"], target["name"])
        for package in metadata["packages"]
        if package["id"] in members
        for target in package["targets"]
        if target["kind"] == ["test"] and target["test"]
    )
    if not targets or len(targets) != len(set(targets)):
        raise ValueError("missing or duplicate integration-test targets")
    return targets


def units(targets, weights, count):
    """Schedulable units: (weight, targets, package, exact, skip) tuples.

    Unsplit units run whole targets in one shared Cargo command. Cargo selects
    --test names across all workspace packages, so targets sharing a name stay
    in one unit and still execute exactly once.
    """
    known = [w["seconds"] if isinstance(w, dict) else w for w in weights.values()]
    default = sorted(known)[len(known) // 2] if known else 1
    seconds = {t: weights.get(f"{t[0]}:{t[1]}", default) for t in targets}
    seconds = {t: w["seconds"] if isinstance(w, dict) else w for t, w in seconds.items()}
    total = sum(seconds.values())
    limit = total / count / 2
    shared = {}
    for target in targets:
        shared.setdefault(target[1], []).append(target)
    result = []
    for name, group in sorted(shared.items()):
        entry = weights.get(f"{group[0][0]}:{name}")
        tests = entry.get("tests") if isinstance(entry, dict) and len(group) == 1 else None
        weight = sum(seconds[t] for t in group)
        if not tests or len(tests) < 2 or weight <= limit:
            result.append((weight, tuple(group), None, (), ()))
            continue
        # Schedule individual slow tests directly. One piece includes the
        # remainder, so new names run even before the weights are refreshed.
        names = sorted(tests, key=lambda name: (tests[name], name))
        named = tuple(names[1:])
        for test in named:
            result.append((tests[test], tuple(group), group[0][0], (test,), ()))
        remainder = max(1, weight - sum(tests[name] for name in named))
        result.append((remainder, tuple(group), group[0][0], (), named))
    return result


def partitions(metadata, count, weights=None):
    if count < 1:
        raise ValueError("shard count must be positive")
    pieces = units(targets_of(metadata), weights or {}, count)
    shards = [[0, []] for _ in range(count)]
    # Longest processing time first: each unit goes to the lightest shard.
    for piece in sorted(pieces, key=lambda p: (-p[0], p[1], p[3], p[4])):
        lightest = min(shards, key=lambda s: s[0])
        lightest[0] += piece[0]
        lightest[1].append(piece)
    return [combine(parts) for _, parts in shards]


def combine(parts):
    """Run all pieces of a target on this shard in one two-worker harness."""
    by_target = {}
    for part in parts:
        by_target.setdefault(part[1], []).append(part)
    result = []
    for group, selected in sorted(by_target.items()):
        weight = sum(part[0] for part in selected)
        names = {name for part in selected for name in part[3]}
        skip = {name for part in selected for name in part[4]}
        if skip:
            skip.difference_update(names)
            names.clear()
        package = group[0][0] if names or skip else None
        result.append((weight, group, package, tuple(sorted(names)), tuple(sorted(skip))))
    return result


def commands(units):
    # Finish every selected harness while Cargo retains a failing exit status.
    # Always --workspace: selecting a package can unify features differently
    # and rebuild dependencies. Split targets have names unique to the workspace.
    base = ["cargo", "test", "--workspace", "--locked", "--no-fail-fast"]
    whole = sorted({name for unit in units if unit[2] is None for _, name in unit[1]})
    if whole:
        command = list(base)
        for name in whole:
            command.extend(["--test", name])
        yield command + ["--", "--test-threads=2"]
    for _, group, package, exact, skip in units:
        if package is None:
            continue
        command = base + ["--test", group[0][1], "--", "--test-threads=2", "--exact"]
        command.extend(exact)
        for name in skip:
            command.extend(["--skip", name])
        yield command


def record(paths):
    """Mean seconds per target over CI runs; per test for slow targets.

    Each directory holds the shard logs of one run, and log files named
    directly form one run together. A target's time varies by a fifth or more
    between runs, so weights averaged over a few runs balance the next better.
    """
    runs = [sorted(Path(p).glob("*.log")) for p in paths if Path(p).is_dir()]
    if not all(runs):
        raise ValueError("a run directory has no *.log files")
    files = [p for p in paths if not Path(p).is_dir()]
    if files:
        runs.append(files)
    measured = [measure(run) for run in runs]
    weights = {}
    for target in sorted(set().union(*(seconds for seconds, _ in measured))):
        found = [(seconds[target], tests[target]) for seconds, tests in measured if target in seconds]
        total = max(round(sum(seconds for seconds, _ in found) / len(found)), 1)
        if total < 1800:
            weights[target] = total
            continue
        tests = {}
        for name in sorted({name for _, times in found for name in times}):
            times = [times[name] for _, times in found if name in times]
            # Keep short tests in the remainder. Listing all of them would
            # mostly lengthen the checked-in weights and --skip arguments.
            seconds = round(sum(times) / len(times), 1)
            if seconds >= 10:
                tests[name] = seconds
        weights[target] = {"seconds": total, "tests": tests}
    return weights


def measure(paths):
    """Seconds per target, and per test, from the shard logs of one CI run."""
    ansi = re.compile(r"\x1b\[[0-9;]*m")
    running = re.compile(r"Running tests/(\S+)\.rs \(target/\S*?/(suss-[a-z-]+)/")
    finished = re.compile(r"test result: \w+\..*finished in ([\d.]+)s")
    test = re.compile(r" test (\S+) \.\.\. \w+$")
    slow = re.compile(r" test (\S+) has been running for over (\d+) seconds")
    seconds, per_test = {}, {}
    for path in paths:
        # Cargo prints "Running" on stderr, which can overtake the previous
        # target's stdout, so output belongs to the oldest unfinished target.
        pending = []
        for line in Path(path).read_text(errors="replace").splitlines():
            line = ansi.sub("", line)
            try:
                stamp = datetime.fromisoformat(line[:26])
            except ValueError:
                stamp = None
            if match := running.search(line):
                pending.append({"name": f"{match.group(2)}:{match.group(1)}",
                                "previous": stamp, "tests": {}, "starts": {}})
            elif pending and stamp and (match := slow.search(line)):
                pending[0]["starts"][match[1]] = stamp - timedelta(seconds=int(match[2]))
            elif pending and (match := test.search(line)) and stamp and pending[0]["previous"]:
                # Two slow tests can finish seconds apart. Recover their
                # starts from libtest and use completion gaps for short tests.
                current = pending[0]
                start = current["starts"].get(match[1], current["previous"])
                current["tests"][match[1]] = (stamp - start).total_seconds()
                current["previous"] = stamp
            elif pending and (match := finished.search(line)):
                # A split target runs in several parts; add them up.
                current = pending.pop(0)
                name = current["name"]
                elapsed = float(match[1])
                seconds[name] = seconds.get(name, 0) + elapsed
                # Overlapping tests share the measured wall time of this part.
                times = current["tests"]
                scale = elapsed / max(elapsed, sum(times.values())) if elapsed else 0
                per_test.setdefault(name, {}).update(
                    {test_name: round(duration * scale, 1) for test_name, duration in times.items()})
                if pending and stamp:
                    pending[0]["previous"] = stamp
    return seconds, per_test


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--count", type=int)
    parser.add_argument("--index", type=int)
    parser.add_argument("--plan", action="store_true")
    parser.add_argument("--record", nargs="+", metavar="RUN_OR_LOG")
    args = parser.parse_args()
    if args.record:
        json.dump(record(args.record), sys.stdout, indent=1)
        print()
        return
    if args.count is None or args.index is None or not 0 <= args.index < args.count:
        parser.error("--count and --index in [0, count) are required")
    result = subprocess.run(
        ["cargo", "metadata", "--locked", "--no-deps", "--format-version=1"],
        check=True, capture_output=True, text=True,
    )
    weights = json.loads(WEIGHTS.read_text())
    shards = partitions(json.loads(result.stdout), args.count, weights)
    units = shards[args.index]
    if not units:
        parser.error("empty shard; reduce count")
    print(json.dumps({"index": args.index, "count": args.count,
                      "estimated_minutes": round(sum(u[0] for u in units) / 60),
                      "units": [[list(map(list, u[1])), list(u[3]), list(u[4])] for u in units]}),
          flush=True)
    failed = False
    for command in commands(units):
        print(" ".join(command), flush=True)
        if not args.plan:
            failed |= subprocess.run(command).returncode != 0
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
