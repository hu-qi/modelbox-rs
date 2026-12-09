#!/usr/bin/env bash
# RK3588 edge smoke: collect board facts and run the host-side edge simulation.
# Real RKNN/GStreamer validation must be recorded by the maintainer on a board.
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

OUT_DIR="${OUT_DIR:-$ROOT_DIR}"
mkdir -p "$OUT_DIR"
REPORT="$OUT_DIR/rk3588-edge-smoke.json"
EDGE_SIM="$OUT_DIR/edge-sim.json"

have() { command -v "$1" >/dev/null 2>&1; }

model="unknown"
if [ -r /proc/device-tree/model ]; then
  model="$(tr -d '\0' < /proc/device-tree/model)"
fi

rknpu="missing"
[ -e /dev/rknpu ] && rknpu="present"
for candidate in /dev/rknpu /dev/dri/renderD128; do
  [ -e "$candidate" ] && rknpu="$candidate"
done

librknnrt="missing"
if have ldconfig && ldconfig -p 2>/dev/null | grep -q 'librknnrt'; then
  librknnrt="present"
fi

gstreamer="missing"
have gst-launch-1.0 && gstreamer="$(gst-launch-1.0 --version 2>/dev/null | head -1)"
ffmpeg="missing"
have ffmpeg && ffmpeg="$(ffmpeg -version 2>/dev/null | head -1)"

echo "== rk3588 edge smoke =="
echo "arch: $(uname -m)"
echo "model: $model"
echo "rknpu: $rknpu"
echo "librknnrt: $librknnrt"
echo "gstreamer: $gstreamer"
echo "ffmpeg: $ffmpeg"

# Host-side deterministic evidence. This is NOT a hardware measurement.
cargo run -q -p modelbox-cli -- edge-sim >"$EDGE_SIM"
echo "edge-sim written: $EDGE_SIM"

python3 - "$REPORT" "$model" "$rknpu" "$librknnrt" "$gstreamer" "$ffmpeg" "$(uname -m)" "$EDGE_SIM" <<'PY'
import json
import sys

report_path, model, rknpu, librknnrt, gstreamer, ffmpeg, arch, edge_sim_path = sys.argv[1:9]
with open(edge_sim_path, "r", encoding="utf-8") as handle:
    edge = json.load(handle)

hardware_ready = (
    "rk3588" in model.lower()
    and not rknpu.startswith("missing")
    and librknnrt == "present"
)

report = {
    "schema": "modelbox.rk3588-edge-smoke.v1",
    "architecture": arch,
    "board_model": model,
    "rknpu_device": rknpu,
    "librknnrt": librknnrt,
    "gstreamer": gstreamer,
    "ffmpeg": ffmpeg,
    "hardware_ready": hardware_ready,
    "hardware_verified": False,
    "edge_sim": edge,
    "note": (
        "edge_sim is deterministic host simulation. Real RKNN/GStreamer "
        "inference must be recorded by a maintainer on an RK3588 board."
    ),
}
with open(report_path, "w", encoding="utf-8") as handle:
    json.dump(report, handle, indent=2, sort_keys=True)
    handle.write("\n")
print(f"report written: {report_path}")
if not hardware_ready:
    print("hardware not ready: board facts incomplete; simulation only.")
PY