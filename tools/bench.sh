#!/usr/bin/env bash
set -euo pipefail

# Reproducible benchmark suite for Mission Center Randy Lite:
# 1. Headless micro-benchmarks (`run_all_benchmarks`: /proc, GPU, processes, Cairo)
# 2. Startup latency to first painted frame (`--bench`, N rounds)
# 3. Self-overhead in idle (`%CPU`, `VmRSS` / `PSS` over N seconds)
#
# Usage:
#   ./tools/bench.sh [--rounds 7] [--idle-secs 5] [--csv startup.csv]

ROUNDS=7
IDLE_SECS=5
CSV_OUT=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --rounds) ROUNDS="$2"; shift 2 ;;
    --idle-secs) IDLE_SECS="$2"; shift 2 ;;
    --csv) CSV_OUT="$2"; shift 2 ;;
    *) echo "Uso: $0 [--rounds N] [--idle-secs N] [--csv archivo.csv]" >&2; exit 2 ;;
  esac
done

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

echo "==> Compilando release..."
cargo build --release --locked

BIN="$ROOT/target/release/mission-center-randy-lite"

echo ""
echo "==> 1. Micro-benchmarks headless (muestreo /proc, GPU, procesos, Cairo)"
cargo test --release --locked run_all_benchmarks -- --ignored --nocapture

if [[ -z "${DISPLAY:-}" && -z "${WAYLAND_DISPLAY:-}" ]]; then
  echo ""
  echo "Sin sesión gráfica (DISPLAY/WAYLAND_DISPLAY no definidos): omitiendo arranque visual y self-overhead."
  exit 0
fi

echo ""
echo "==> 2. Arranque hasta primer frame pintado ($ROUNDS rondas)"
mapfile -t TIMES < <(
  for _ in $(seq 1 "$ROUNDS"); do
    "$BIN" --bench
  done
)

python3 - "$CSV_OUT" "${TIMES[@]}" <<'PY'
import statistics, sys

csv_out = sys.argv[1]
vals = [float(x) for x in sys.argv[2:]]
vals_sorted = sorted(vals)
p95_idx = min(len(vals_sorted) - 1, max(0, int(round(0.95 * (len(vals_sorted) - 1)))))
print(f"Rondas ({len(vals)}): {', '.join(f'{v:.2f} ms' for v in vals)}")
print(f"Min: {vals_sorted[0]:.2f} ms | Mediana: {statistics.median(vals):.2f} ms | Promedio: {statistics.mean(vals):.2f} ms | p95: {vals_sorted[p95_idx]:.2f} ms")
if csv_out:
    with open(csv_out, "w", encoding="utf-8") as f:
        f.write("ronda,lite_ms\n")
        for i, v in enumerate(vals, 1):
            f.write(f"{i},{v:.2f}\n")
    print(f"CSV guardado en {csv_out}")
PY

echo ""
echo "==> 3. Self-overhead en reposo ($IDLE_SECS s: %CPU y RSS/PSS)"
python3 - "$BIN" "$IDLE_SECS" <<'PY'
import os, subprocess, sys, time

bin_path, secs = sys.argv[1], float(sys.argv[2])
hz = os.sysconf(os.sysconf_names["SC_CLK_TCK"])

def cpu_ticks(pid):
    with open(f"/proc/{pid}/stat", "r", encoding="utf-8") as f:
        s = f.read()
    fields = s[s.rfind(")") + 2:].split()
    return int(fields[11]) + int(fields[12])

proc = subprocess.Popen([bin_path], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
try:
    time.sleep(1.0)
    t0 = time.monotonic()
    c0 = cpu_ticks(proc.pid)
    time.sleep(secs)
    t1 = time.monotonic()
    c1 = cpu_ticks(proc.pid)
    cpu_pct = ((c1 - c0) / hz) / (t1 - t0) * 100.0

    rss_mib = pss_mib = None
    rollup = f"/proc/{proc.pid}/smaps_rollup"
    if os.path.exists(rollup):
        with open(rollup, "r", encoding="utf-8") as f:
            for line in f:
                if line.startswith("Rss:"):
                    rss_mib = int(line.split()[1]) / 1024.0
                elif line.startswith("Pss:"):
                    pss_mib = int(line.split()[1]) / 1024.0
    print(f"CPU promedio ({secs:.0f}s en reposo): {cpu_pct:.2f}%")
    if rss_mib is not None and pss_mib is not None:
        print(f"Memoria: RSS {rss_mib:.2f} MiB | PSS {pss_mib:.2f} MiB")
finally:
    proc.terminate()
    try:
        proc.wait(timeout=3)
    except subprocess.TimeoutExpired:
        proc.kill()
PY
