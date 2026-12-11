"""`stream_soak` 输出 → 归档格式的转换（含两条语义边界）。"""
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "scripts" / "archive_stream_soak.py"
sys.path.insert(0, str(ROOT / "scripts"))

import archive_stream_soak as arch  # noqa: E402


def _raw(**overrides):
    base = {
        "requested_duration_seconds": 600,
        "elapsed_seconds": 600.0,
        "ended_by": "deadline",
        "frames_ingested": 1000,
        "frames_received_after_finish": 1000,
        "ingest_errors": 0,
        "receive_errors": 0,
        "frames_per_second": 1.6666666,
        "end_to_end_latency": {"p50_ms": 0.011, "p95_ms": 0.02, "p99_ms": 0.05, "max_ms": 1.5},
        "latency_samples_kept": 1000,
        "latency_samples_seen": 1000,
        "rss_samples": [{"rss_kb": 5000}, {"rss_kb": 5100}, {"rss_kb": 5160}],
        "rss_slope_kib_per_minute": 11.4,
        "ingress_capacity": 16,
        "egress_capacity": 16,
        "frame_budget": 1000000,
        "rss_sampling_interval_seconds": 15,
    }
    base.update(overrides)
    return base


class ArchiveStreamSoakTests(unittest.TestCase):
    def test_carries_measured_values_and_derived_growth(self):
        record = arch.build(_raw(), "10m", "purpose")
        result = record["result"]
        self.assertEqual(result["frames_ingested"], 1000)
        self.assertEqual(result["rss_first_kb"], 5000)
        self.assertEqual(result["rss_last_kb"], 5160)
        self.assertEqual(result["rss_max_kb"], 5160)
        self.assertEqual(result["rss_growth_kb"], 160)
        self.assertEqual(result["rss_slope_kib_per_minute"], 11.4)
        self.assertEqual(result["end_to_end_latency_ms"]["p99_ms"], 0.05)
        # frames_per_second 保留一位小数
        self.assertEqual(result["frames_per_second"], 1.7)

    def test_single_rss_sample_is_not_reported_as_zero_growth(self):
        """只采到一次时，「增长」是未测到，不是 0 —— 否则会被读成「零增长」。"""
        record = arch.build(_raw(rss_samples=[{"rss_kb": 5000}]), "60s", "purpose")
        self.assertIsNone(record["result"]["rss_growth_kb"])
        self.assertIsNone(record["result"]["rss_slope_kib_per_minute"])
        self.assertEqual(record["result"]["rss_max_kb"], 5000)

    def test_limitations_always_state_the_scope(self):
        record = arch.build(_raw(), "2h", "purpose")
        text = " ".join(record["limitations"])
        self.assertIn("不是 24 小时", text)
        self.assertIn("空算子", text)

    def test_cli_writes_archive_file(self):
        with tempfile.TemporaryDirectory() as temp:
            raw_path = Path(temp) / "raw.json"
            out_path = Path(temp) / "archive.json"
            raw_path.write_text(json.dumps(_raw()), encoding="utf-8")
            completed = subprocess.run(
                [sys.executable, str(SCRIPT), "--raw", str(raw_path), "--out", str(out_path),
                 "--label", "6h", "--date", "2026-12-12"],
                capture_output=True, text=True)
            self.assertEqual(completed.returncode, 0, completed.stderr)
            record = json.loads(out_path.read_text(encoding="utf-8"))
            self.assertEqual(record["benchmark"], "stream_soak")
            self.assertEqual(record["metadata"]["label"], "6h")
            self.assertEqual(record["metadata"]["measurement_date"], "2026-12-12")


if __name__ == "__main__":
    unittest.main()
