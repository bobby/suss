import tempfile
import unittest
from pathlib import Path

from ci_test_shards import WEIGHTS, commands, partitions, record


class ShardTests(unittest.TestCase):
    def metadata(self):
        return {"workspace_members": ["a", "b"], "packages": [
            {"id": "a", "name": "first", "targets": [
                {"kind": ["test"], "name": str(i), "test": True} for i in range(17)
            ] + [{"kind": ["lib"], "name": "first", "test": True},
                 {"kind": ["test"], "name": "disabled", "test": False}]},
            {"id": "b", "name": "second", "targets": [
                {"kind": ["test"], "name": "added_later", "test": True}]},
            {"id": "dependency", "name": "dependency", "targets": [
                {"kind": ["test"], "name": "external", "test": True}]}]}

    def targets(self, shard):
        return [target for unit in shard for target in unit[1]]

    def test_all_workspace_suites_once_and_new_suites_discovered(self):
        shards = partitions(self.metadata(), 8)
        flattened = [target for shard in shards for target in self.targets(shard)]
        self.assertEqual(len(flattened), 18)
        self.assertEqual(len(set(flattened)), 18)
        self.assertIn(("second", "added_later"), flattened)
        self.assertLessEqual(max(map(len, shards)) - min(map(len, shards)), 1)
        changed = self.metadata()
        changed["packages"].reverse()
        self.assertEqual(shards, partitions(changed, 8))

    def test_measured_weights_balance_shards(self):
        weights = {f"first:{i}": 10 for i in range(1, 17)}
        weights["first:0"] = 1000
        shards = partitions(self.metadata(), 2, weights)
        heavy = [shard for shard in shards if ("first", "0") in self.targets(shard)][0]
        self.assertEqual(self.targets(heavy), [("first", "0")])
        # The unmeasured target weighs the median measurement.
        self.assertEqual(sum(unit[0] for shard in shards for unit in shard), 1000 + 17 * 10)

    def test_slow_targets_split_by_test_name_and_new_tests_run_last(self):
        tests = {f"m::t{i}": 10 * (i + 1) for i in range(8)}
        weights = {f"first:{i}": 10 for i in range(1, 17)}
        weights["first:0"] = {"seconds": sum(tests.values()), "tests": tests}
        shards = partitions(self.metadata(), 4, weights)
        parts = [unit for shard in shards for unit in shard if unit[2] is not None]
        self.assertGreater(len(parts), 1)
        self.assertTrue(all(unit[1] == (("first", "0"),) for unit in parts))
        exact = [name for unit in parts for name in unit[3]]
        self.assertEqual(len(exact), len(set(exact)))
        last = [unit for unit in parts if not unit[3]]
        self.assertEqual(len(last), 1)
        # The last part skips exactly what the others name, so a test missing
        # from the weights still runs once.
        self.assertEqual(sorted(last[0][4]), sorted(exact))
        self.assertLess(len(exact), len(tests))
        whole = [unit for shard in shards for unit in shard if unit[2] is None]
        self.assertNotIn(("first", "0"), [t for unit in whole for t in unit[1]])

    def test_pieces_share_one_harness_per_target_and_shard(self):
        weights = {f"first:{i}": 1 for i in range(1, 17)}
        weights["first:0"] = {"seconds": 500, "tests": {str(i): 10 for i in range(50)}}
        shards = partitions(self.metadata(), 3, weights)
        seen = []
        for shard in shards:
            selected = [part for part in shard if part[1] == (("first", "0"),)]
            self.assertEqual(len(selected), 1)
            _, _, _, names, skipped = selected[0]
            seen.extend(names or (name for name in [*weights["first:0"]["tests"], "new"]
                                  if name not in skipped))
        self.assertCountEqual(seen, [*weights["first:0"]["tests"], "new"])

    def test_no_split_part_runs_without_names(self):
        weights = {f"first:{i}": 10 for i in range(1, 17)}
        for tests in ({"m::a": 100}, {"m::a": 0.0, "m::b": 0.0, "m::c": 0.0}):
            weights["first:0"] = {"seconds": 5000, "tests": tests}
            shards = partitions(self.metadata(), 8, weights)
            parts = [unit for shard in shards for unit in shard if unit[2] is not None]
            # One recorded test can't be split: the target runs whole.
            self.assertEqual(len([unit for unit in parts if not unit[3]]), len(tests) > 1)
            self.assertLessEqual(len(parts), len(tests))
            for command in commands([unit for shard in shards for unit in shard]):
                if "--exact" in command:
                    self.assertGreater(len(command), command.index("--exact") + 1)

    def test_cargo_commands_keep_complete_suites_and_bounded_workers(self):
        result = list(commands([(1, (("first", "a"),), None, (), ()),
                                (1, (("first", "b"), ("second", "b")), None, (), ()),
                                (1, (("second", "c"),), None, (), ())]))
        self.assertEqual(result, [["cargo", "test", "--workspace", "--locked", "--no-fail-fast",
                                   "--test", "a", "--test", "b", "--test", "c",
                                   "--", "--test-threads=2"]])

    def test_split_parts_run_alone_with_exact_filters(self):
        result = list(commands([(1, (("first", "a"),), None, (), ()),
                                (1, (("first", "big"),), "first", ("x", "y"), ()),
                                (1, (("first", "big"),), "first", (), ("z",))]))
        prefix = ["cargo", "test", "--workspace", "--locked", "--no-fail-fast", "--test"]
        self.assertEqual(result, [
            prefix + ["a", "--", "--test-threads=2"],
            prefix + ["big", "--", "--test-threads=2", "--exact", "x", "y"],
            prefix + ["big", "--", "--test-threads=2", "--exact", "--skip", "z"]])

    def test_same_named_suites_stay_together_across_packages(self):
        metadata = self.metadata()
        metadata["packages"][1]["targets"].append(
            {"kind": ["test"], "name": "0", "test": True})
        tests = {f"t{i}": 100 for i in range(8)}
        # Shared names are never split: a filtered command would select both.
        weights = {"first:0": {"seconds": 800, "tests": tests}}
        shards = partitions(metadata, 8, weights)
        containing = [shard for shard in shards if ("first", "0") in self.targets(shard)]
        self.assertEqual(len(containing), 1)
        self.assertIn(("second", "0"), self.targets(containing[0]))
        command = list(commands(containing[0]))[0]
        self.assertEqual(command.count("0"), 1)
        self.assertNotIn("--exact", command)

    def test_empty_duplicate_and_invalid_counts_fail(self):
        with self.assertRaises(ValueError):
            partitions(self.metadata(), 0)
        with self.assertRaises(ValueError):
            partitions({"workspace_members": [], "packages": []}, 8)
        duplicate = self.metadata()
        duplicate["packages"][0]["targets"].append(duplicate["packages"][0]["targets"][0])
        with self.assertRaises(ValueError):
            partitions(duplicate, 8)

    def test_record_reads_shard_logs_and_sums_split_parts(self):
        log = """\
2026-12-05T00:29:41.0000000Z \x1b[1m\x1b[92m     Running\x1b[0m tests/small.rs (target/debug/build/suss-cli/0a/out/small-0a)
2026-12-05T00:29:47.0000000Z test one ... ok
2026-12-05T00:29:47.5000000Z test result: ok. 1 passed; 0 failed; finished in 6.45s
2026-12-05T01:00:00.0000000Z      Running tests/big.rs (target/debug/deps/suss-compile/big-0b)
2026-12-05T01:20:00.0000000Z test m::slow ... ok
2026-12-05T01:20:00.5000000Z test result: ok. 1 passed; 0 failed; finished in 1200.00s
2026-12-05T02:00:00.0000000Z      Running tests/big.rs (target/debug/deps/suss-compile/big-0b)
2026-12-05T02:15:00.0000000Z test m::other ... ok
2026-12-05T02:15:00.5000000Z test result: ok. 1 passed; 0 failed; finished in 900.00s
"""
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "shard.log"
            path.write_text(log)
            self.assertEqual(record([path]), {
                "suss-cli:small": 6,
                "suss-compile:big": {"seconds": 2100, "tests": {"m::slow": 1200.0, "m::other": 900.0}}})

    def test_concurrent_slow_tests_share_elapsed_time_by_duration(self):
        log = """\
2026-12-05T00:00:00.0000000Z      Running tests/big.rs (target/debug/deps/suss-compile/big-0b)
2026-12-05T00:01:00.0000000Z test one has been running for over 60 seconds
2026-12-05T00:01:00.0000000Z test two has been running for over 60 seconds
2026-12-05T00:20:00.0000000Z test one ... ok
2026-12-05T00:30:00.0000000Z test two ... ok
2026-12-05T00:30:01.0000000Z test tiny ... ok
2026-12-05T00:30:01.0000000Z test result: ok. 3 passed; 0 failed; finished in 1801.00s
"""
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "shard.log"
            path.write_text(log)
            self.assertEqual(record([path])["suss-compile:big"],
                             {"seconds": 1801, "tests": {"one": 720.2, "two": 1080.2}})

    def test_record_keeps_output_with_its_target_when_running_overtakes_it(self):
        log = """\
2026-12-05T00:00:00.0000000Z      Running tests/first.rs (target/debug/build/suss-compile/0a/out/first-0a)
2026-12-05T00:00:01.0000000Z test a ... ok
2026-12-05T00:00:01.1000000Z      Running tests/second.rs (target/debug/build/suss-compile/0b/out/second-0b)
2026-12-05T00:00:02.0000000Z test b ... ok
2026-12-05T00:00:02.1000000Z test result: ok. 2 passed; 0 failed; finished in 2.00s
2026-12-05T00:00:05.0000000Z test c ... ok
2026-12-05T00:00:05.1000000Z test result: ok. 1 passed; 0 failed; finished in 3.00s
"""
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "shard.log"
            path.write_text(log)
            self.assertEqual(record([path]), {"suss-compile:first": 2, "suss-compile:second": 3})

    def test_record_averages_runs_given_as_directories(self):
        def small(seconds):
            return f"""\
2026-12-05T00:00:00.0000000Z      Running tests/small.rs (target/debug/deps/suss-cli/small-0a)
2026-12-05T00:00:01.0000000Z test result: ok. 1 passed; 0 failed; finished in {seconds}s
"""

        def big(slow, other):
            return f"""\
2026-12-05T01:00:00.0000000Z      Running tests/big.rs (target/debug/deps/suss-compile/big-0b)
2026-12-05T01:00:{slow:02d}.0000000Z test m::slow ... ok
2026-12-05T01:00:{slow + other:02d}.0000000Z test m::other ... ok
2026-12-05T01:00:59.0000000Z test result: ok. 2 passed; 0 failed; finished in {2000 + slow + other}.00s
"""
        with tempfile.TemporaryDirectory() as directory:
            runs = {"a": {"0.log": small(4), "1.log": big(10, 20)},
                    "b": {"0.log": small(8) + big(30, 10)},
                    "c": {"0.log": small(9)}}
            for run, logs in runs.items():
                (Path(directory) / run).mkdir()
                for name, text in logs.items():
                    (Path(directory) / run / name).write_text(text)
            self.assertEqual(record([Path(directory) / "a", Path(directory) / "b"]), {
                "suss-cli:small": 6,
                "suss-compile:big": {"seconds": 2035, "tests": {"m::other": 15.0, "m::slow": 20.0}}})
            # A target missing from a run is averaged over the runs that ran it.
            # (small: 4 and 9 seconds average to 6.5, which rounds to even.)
            self.assertEqual(record([Path(directory) / "a", Path(directory) / "c"]), {
                "suss-cli:small": 6,
                "suss-compile:big": {"seconds": 2030, "tests": {"m::other": 20.0, "m::slow": 10.0}}})
            # A test missing from a run is averaged over the runs that ran it,
            # and a directory combines with loose log files given as one run.
            added = big(10, 20).replace("test m::other", "test m::added")
            (Path(directory) / "loose.log").write_text(added.replace("2030.00s", "1000.00s"))
            self.assertEqual(record([Path(directory) / "b", Path(directory) / "loose.log"]), {
                "suss-cli:small": 8,
                "suss-compile:big": 1520})
            self.assertEqual(record([Path(directory) / "a", Path(directory) / "loose.log"])["suss-compile:big"],
                             1515)
            (Path(directory) / "loose.log").write_text(added)
            self.assertEqual(record([Path(directory) / "a", Path(directory) / "loose.log"])["suss-compile:big"],
                             {"seconds": 2030, "tests": {"m::added": 20.0, "m::other": 20.0, "m::slow": 10.0}})
            (Path(directory) / "empty").mkdir()
            with self.assertRaises(ValueError):
                record([Path(directory) / "a", Path(directory) / "empty"])

    def test_checked_in_weights_are_well_formed(self):
        import json
        weights = json.loads(WEIGHTS.read_text())
        import re
        import tomllib

        # Cargo auto-discovery is off for these suites. Every integration
        # source must be a target or included by exactly one suite.
        targets = set()
        for manifest in WEIGHTS.parents[1].glob("crates/*/Cargo.toml"):
            package = tomllib.loads(manifest.read_text())
            if package["package"].get("autotests", True):
                continue
            tests = manifest.parent / "tests"
            included = []
            for target in package["test"]:
                targets.add(f'{package["package"]["name"]}:{target["name"]}')
                source = manifest.parent / target["path"]
                included.append(source)
                for name in re.findall(r"^mod (\w+);$", source.read_text(), re.M):
                    module = tests / (name + ".rs")
                    if module.is_file():
                        included.append(module)
            self.assertCountEqual(included, tests.glob("*.rs"))
        self.assertEqual(set(weights), targets)
        for name, weight in weights.items():
            self.assertRegex(name, r"^suss-[a-z-]+:\w+$")
            seconds = weight["seconds"] if isinstance(weight, dict) else weight
            self.assertIsInstance(seconds, int)
            self.assertGreater(seconds, 0)


if __name__ == "__main__":
    unittest.main()
