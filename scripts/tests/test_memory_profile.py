import importlib.util
import pathlib
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "scripts" / "profile_memory.py"
SPEC = importlib.util.spec_from_file_location("memory_profile", SCRIPT)
profile = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(profile)


def sample(allocations=66, allocated_bytes=7427, peak_live_bytes=11608, peak_rss_kb=1400):
    return {
        "allocations": allocations,
        "deallocations": allocations - 3,
        "reallocations": 3,
        "allocated_bytes": allocated_bytes,
        "deallocated_bytes": allocated_bytes - 629,
        "live_bytes_after": 6099,
        "peak_live_bytes": peak_live_bytes,
        "peak_rss_kb": peak_rss_kb,
    }


class AggregateTest(unittest.TestCase):
    def test_summarizes_counters_across_runs(self):
        runs = [sample(), sample(allocations=68, allocated_bytes=7571), sample()]
        aggregate = profile.aggregate(runs)
        self.assertEqual(aggregate["allocations"]["min"], 66)
        self.assertEqual(aggregate["allocations"]["max"], 68)
        self.assertEqual(aggregate["allocations"]["median"], 66)

    def test_ignores_missing_platform_values(self):
        runs = [sample(peak_rss_kb=None), sample(peak_rss_kb=None)]
        aggregate = profile.aggregate(runs)
        self.assertNotIn("peak_rss_kb", aggregate)
        self.assertIn("allocations", aggregate)

    def test_rejects_empty_runs(self):
        with self.assertRaises(ValueError):
            profile.aggregate([])


class ReproducibilityTest(unittest.TestCase):
    def test_small_counter_drift_stays_within_tolerance(self):
        runs = [sample(), sample(allocations=68, allocated_bytes=7571)]
        report = profile.reproducibility(runs, 0.05, 4, 0.10, 0.30)
        self.assertTrue(report["reproducible_within_tolerance"])
        self.assertFalse(report["exactly_identical"])

    def test_identical_runs_report_exact_reproduction(self):
        report = profile.reproducibility([sample(), sample()], 0.05, 4, 0.10, 0.30)
        self.assertTrue(report["exactly_identical"])

    def test_large_counter_drift_is_not_reproducible(self):
        runs = [sample(), sample(allocations=120, allocated_bytes=20000)]
        report = profile.reproducibility(runs, 0.05, 4, 0.10, 0.30)
        self.assertFalse(report["reproducible_within_tolerance"])
        self.assertFalse(report["fields"]["allocations"]["within_tolerance"])

    def test_peak_rss_uses_its_own_tolerance(self):
        runs = [sample(peak_rss_kb=1000), sample(peak_rss_kb=1250)]
        strict = profile.reproducibility(runs, 0.05, 4, 0.10, 0.30)
        self.assertTrue(strict["fields"]["peak_rss_kb"]["within_tolerance"])
        loose = profile.reproducibility(runs, 0.05, 4, 0.10, 0.10)
        self.assertFalse(loose["fields"]["peak_rss_kb"]["within_tolerance"])

    def test_unavailable_platform_field_is_skipped(self):
        runs = [sample(peak_rss_kb=None), sample(peak_rss_kb=None)]
        report = profile.reproducibility(runs, 0.05, 4, 0.10, 0.30)
        self.assertNotIn("peak_rss_kb", report["fields"])
        self.assertTrue(report["reproducible_within_tolerance"])


class CompareTest(unittest.TestCase):
    def baseline(self, allocations=66, peak_rss_kb=1400):
        return {
            "baseline_path": "baseline.json",
            "generated_at": "2026-12-09T00:00:00Z",
            "environment": {"git_commit": "deadbeef"},
            "aggregate": {
                "allocations": {"min": allocations, "median": allocations, "max": allocations},
                "allocated_bytes": {"min": 7427, "median": 7427, "max": 7427},
                "peak_live_bytes": {"min": 11000, "median": 11000, "max": 11000},
                "peak_rss_kb": {"min": peak_rss_kb, "median": peak_rss_kb, "max": peak_rss_kb},
            },
        }

    def test_matching_aggregates_are_stable(self):
        current = profile.aggregate([sample()])
        comparison = profile.compare(self.baseline(), current, 0.05, 4, 0.10, 0.30)
        self.assertEqual(comparison["regressions"], [])
        self.assertEqual(comparison["fields"]["allocations"]["verdict"], "stable")
        self.assertEqual(comparison["baseline_commit"], "deadbeef")

    def test_small_count_growth_inside_slack_is_not_a_regression(self):
        current = profile.aggregate([sample(allocations=69, allocated_bytes=7599)])
        comparison = profile.compare(self.baseline(), current, 0.05, 4, 0.10, 0.30)
        self.assertEqual(comparison["regressions"], [])

    def test_large_count_growth_is_a_regression(self):
        current = profile.aggregate([sample(allocations=80, allocated_bytes=9000)])
        comparison = profile.compare(self.baseline(), current, 0.05, 4, 0.10, 0.30)
        self.assertEqual(comparison["regressions"], ["allocations", "allocated_bytes"])

    def test_lower_counts_are_reported_as_improvement(self):
        current = profile.aggregate([sample(allocations=50, allocated_bytes=6000)])
        comparison = profile.compare(self.baseline(), current, 0.05, 4, 0.10, 0.30)
        self.assertIn("allocations", comparison["improvements"])

    def test_missing_baseline_field_is_not_comparable(self):
        current = profile.aggregate([sample()])
        baseline = self.baseline()
        del baseline["aggregate"]["peak_live_bytes"]
        comparison = profile.compare(baseline, current, 0.05, 4, 0.10, 0.30)
        self.assertIn("peak_live_bytes", comparison["not_comparable"])


class EnvironmentTest(unittest.TestCase):
    def test_infers_build_profile_from_binary_path(self):
        self.assertEqual(profile.infer_profile("/repo/target/release/modelbox"), "release")
        self.assertEqual(profile.infer_profile("/repo/target/debug/modelbox"), "debug")
        self.assertEqual(profile.infer_profile("/usr/local/bin/modelbox"), "unknown")

    def test_workload_records_graph_digest(self):
        info = profile.workload(str(ROOT / "examples" / "hello.json"), "studio-memory")
        self.assertEqual(len(info["graph_sha256"]), 64)
        self.assertEqual(info["text"], "studio-memory")


if __name__ == "__main__":
    unittest.main()