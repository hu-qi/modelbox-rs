#!/usr/bin/env python3
"""把 `stream_soak` 的原始输出转成仓库归档格式（本机工具，不联网）。

用法：
    python3 archive_soak.py --raw soak.json --out benchmarks/baselines/<date>-<host>-stream-soak-<dur>.json \
        --label 6h --purpose "..." 

设计原则与仓库里其它归档一致：
- 只记录实际测到的值，缺失字段留 null；
- `limitations` 必须写明「N 分钟 ≠ 24 小时」「空算子」等边界；
- `finding` 里给出可声明的东西（斜率上界），不用「无泄漏」这种未证结论。
"""
from __future__ import annotations

import argparse
import json
import platform
import pathlib
import subprocess


def host():
    try:
        model = subprocess.check_output(
            ["system_profiler", "SPHardwareDataType"], text=True, stderr=subprocess.DEVNULL)
        line = next((l.strip() for l in model.splitlines() if "Model Name" in l or "Model Identifier" in l), "")
    except Exception:
        line = ""
    return {
        "os": platform.system(),
        "version": platform.mac_ver()[0] if platform.system() == "Darwin" else platform.release(),
        "arch": platform.machine(),
        "model": line or None,
    }


def build(raw: dict, label: str, purpose: str) -> dict:
    samples = raw.get("rss_samples") or []
    lat = raw.get("end_to_end_latency") or {}
    first = samples[0].get("rss_kb") if samples else None
    last = samples[-1].get("rss_kb") if samples else None
    peak = max((s.get("rss_kb") or 0) for s in samples) if samples else None
    return {
        "benchmark": "stream_soak",
        "metadata": {
            "measurement_date": None,  # 由调用方补齐
            "purpose": purpose,
            "host": host(),
            "harness": ("./target/release/examples/stream_soak "
                        f"{raw.get('requested_duration_seconds')} "
                        f"{raw.get('ingress_capacity')} {raw.get('egress_capacity')} "
                        f"{raw.get('frame_budget')} {raw.get('rss_sampling_interval_seconds')}"),
            "graph": "tensor.input -> identity -> tensor.output (3 nodes, empty operator), 1x3x64x64 f32",
            "label": label,
        },
        "result": {
            "requested_duration_seconds": raw.get("requested_duration_seconds"),
            "elapsed_seconds": raw.get("elapsed_seconds"),
            "ended_by": raw.get("ended_by"),
            "frames_ingested": raw.get("frames_ingested"),
            "frames_received_after_finish": raw.get("frames_received_after_finish"),
            "ingest_errors": raw.get("ingest_errors"),
            "receive_errors": raw.get("receive_errors"),
            "frames_per_second": round(raw["frames_per_second"], 1) if raw.get("frames_per_second") else None,
            "end_to_end_latency_ms": {k: lat.get(k) for k in ("p50_ms", "p95_ms", "p99_ms", "max_ms")},
            "latency_samples_kept": raw.get("latency_samples_kept"),
            "latency_samples_seen": raw.get("latency_samples_seen"),
            "rss_first_kb": first,
            "rss_last_kb": last,
            "rss_max_kb": peak,
            # 少于 2 个样本时「增长」没有意义：给 None 而不是 0，避免把
            # 「只采到一次」误读成「零增长」。
            "rss_growth_kb": ((last - first)
                              if (first is not None and last is not None and len(samples) >= 2)
                              else None),
            "rss_samples": len(samples),
            # 与 rss_growth_kb 同理：少于 2 个样本时斜率没有意义，给 None 而不是沿用输入值。
            "rss_slope_kib_per_minute": (round(raw["rss_slope_kib_per_minute"], 2)
                                         if (raw.get("rss_slope_kib_per_minute") is not None
                                             and len(samples) >= 2) else None),
        },
        "limitations": [
            f"{label} 不是 24 小时：长时间泄漏没有被证明，斜率只给出可声明的上界。",
            "空算子：测的是传输/队列/分配器行为，不是模型延迟。",
            "单进程、单会话；未覆盖第三方 FlowUnit。",
            "macOS 的 RSS 来自 `ps -o rss`（见 ProcessMemory.source），peak RSS 该平台不可用。",
        ],
    }


def main(argv):
    parser = argparse.ArgumentParser()
    parser.add_argument("--raw", type=pathlib.Path, required=True)
    parser.add_argument("--out", type=pathlib.Path, required=True)
    parser.add_argument("--label", default="soak")
    parser.add_argument("--purpose", default="streaming soak with RSS sampling")
    parser.add_argument("--date", default=None)
    args = parser.parse_args(argv)
    raw = json.loads(args.raw.read_text(encoding="utf-8"))
    record = build(raw, args.label, args.purpose)
    record["metadata"]["measurement_date"] = args.date
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(record, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(f"wrote {args.out} ({record['result']['frames_ingested']} frames, "
          f"slope {record['result']['rss_slope_kib_per_minute']} KiB/min)")


if __name__ == "__main__":
    raise SystemExit(main(__import__("sys").argv[1:]))
