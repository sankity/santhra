#!/usr/bin/env bash
# Santhra Android performance harness (v2).
#
# Metrics come from /proc (exact CPU ticks per thread, VmRSS, thermal HAL)
# instead of `dumpsys cpuinfo` (a stale ~5 minute window). The whole sampling
# loop runs on the device in one adb round-trip. UI coordinates are resolved
# once per run; there is no uiautomator polling inside the measurement loop.
#
# Usage:
#   scripts/android-perf.sh --scenario idle|silence|speech --seconds 90 \
#       [--label NAME] [--serial SERIAL] [--trace]
#
# Output: /tmp/opencode/perf/<label>/  (samples.csv, summary.txt, batterystats.txt,
#         meminfo.txt, trace.perfetto-trace when --trace is passed)
set -euo pipefail

PKG=com.sankity.santhra
MAIN=$PKG/.MainActivity
SAMPLE_SCRIPT=/data/local/tmp/santhra-perf-sample.sh

SCENARIO=""
RUN_SECONDS=""
LABEL=""
SERIAL=""
TRACE=0

while [ "$#" -gt 0 ]; do
  case "$1" in
    --scenario) shift; SCENARIO="$1" ;;
    --seconds) shift; RUN_SECONDS="$1" ;;
    --label) shift; LABEL="$1" ;;
    --serial) shift; SERIAL="$1" ;;
    --trace) TRACE=1 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
  shift
done

case "$SCENARIO" in
  idle|silence|speech) : ;;
  *) echo "--scenario idle|silence|speech is required" >&2; exit 2 ;;
esac
[ -n "$RUN_SECONDS" ] || RUN_SECONDS=90
[ -n "$LABEL" ] || LABEL="$SCENARIO"

if [ -z "$SERIAL" ]; then
  SERIAL="$(adb devices | awk 'NR>1 && $2=="device" && $1 !~ /^emulator/ {print $1; exit}')"
  [ -n "$SERIAL" ] || { echo "no physical device found (pass --serial)" >&2; exit 1; }
fi
A() { adb -s "$SERIAL" "$@"; }
now_ms() { date +%s%3N; }

OUT="/tmp/opencode/perf/$LABEL"
rm -rf "$OUT"; mkdir -p "$OUT"

dump_ui() {
  A shell rm -f /sdcard/win.xml
  A shell uiautomator dump /sdcard/win.xml >/dev/null 2>&1 || true
  A exec-out cat /sdcard/win.xml > "$OUT/ui.xml" 2>/dev/null || true
  [ -s "$OUT/ui.xml" ]
}

# Prints "x y" for the first node whose text/content-desc contains $1.
# Prefers android.widget.Button nodes (labels also appear in status text).
center_of() {
  python3 - "$OUT/ui.xml" "$1" <<'PY'
import re, sys
path, want = sys.argv[1], sys.argv[2].lower()
try:
    xml = open(path).read()
except FileNotFoundError:
    sys.exit(0)
fallback = None
for node in xml.split("<node "):
    m = re.search(r'bounds="\[(\d+),(\d+)\]\[(\d+),(\d+)\]"', node)
    if not m:
        continue
    desc = re.search(r'content-desc="([^"]*)"', node)
    txt = re.search(r'(?<![-!\w])text="([^"]*)"', node)
    cls = re.search(r'class="([^"]*)"', node)
    hay = ((desc.group(1) if desc else "") + " " + (txt.group(1) if txt else "")).lower()
    if want not in hay:
        continue
    x1, y1, x2, y2 = map(int, m.groups())
    point = ((x1 + x2) // 2, (y1 + y2) // 2)
    if "Button" in (cls.group(1) if cls else ""):
        print(*point)
        sys.exit(0)
    fallback = point
if fallback:
    print(*fallback)
PY
}

# MediaStore id for the 30 minute JFK loop used by the speech scenario.
audio_id() {
  A shell 'content query --uri content://media/external/audio/media --projection _id:_display_name 2>/dev/null' \
    | awk '/jfk-loop.wav/{if (match($0, /_id=[0-9]+/)) {print substr($0, RSTART + 4, RLENGTH - 4); exit}}'
}

write_sampler() {
  cat > "$OUT/sample.sh" <<'SH'
#!/system/bin/sh
# Args: PID SECONDS. CSV:
#   S,elapsed_s,total_ticks,rss_kb,battery_dc,hal_cpu_c,hal_skin_c,charge_uah,current_ua
#   T,elapsed_s,tid,ticks,comm
pid="$1"; dur="$2"
[ -r "/proc/$pid/stat" ] || { echo "no proc for $pid" >&2; exit 1; }
t0=$(date +%s)
cpu=""; skin=""
echo "S,0,$(awk '{sub(/^.*\) /,""); print $12+$13}' "/proc/$pid/stat"),$(awk '/^VmRSS:/{print $2}' "/proc/$pid/status"),$(cat /sys/class/power_supply/battery/temp 2>/dev/null),,,$(cat /sys/class/power_supply/battery/charge_counter 2>/dev/null),$(cat /sys/class/power_supply/battery/current_now 2>/dev/null)"
while :; do
  now=$(( $(date +%s) - t0 ))
  [ "$now" -ge "$dur" ] && break
  total=$(awk '{sub(/^.*\) /,""); print $12+$13}' "/proc/$pid/stat" 2>/dev/null)
  rss=$(awk '/^VmRSS:/{print $2}' "/proc/$pid/status" 2>/dev/null)
  batt=$(cat /sys/class/power_supply/battery/temp 2>/dev/null)
  charge=$(cat /sys/class/power_supply/battery/charge_counter 2>/dev/null)
  current=$(cat /sys/class/power_supply/battery/current_now 2>/dev/null)
  threads=""
  if [ $((now % 5)) -eq 0 ]; then
    therm=$(dumpsys thermalservice 2>/dev/null | sed -n '/Current temperatures from HAL/,$p')
    cpu=$(printf '%s\n' "$therm" | awk -F'mValue=|, mType' '/mName=CPU/{print $2; exit}')
    skin=$(printf '%s\n' "$therm" | awk -F'mValue=|, mType' '/mName=SKIN/{print $2; exit}')
    threads=$(awk -v now="$now" '{d=FILENAME; sub(/\/stat$/,"",d); sub(/^.*\) /,""); t=$12+$13; getline c < (d"/comm"); close(d"/comm"); tid=d; sub(/.*\//,"",tid); print "T," now "," tid "," t "," c}' /proc/"$pid"/task/*/stat 2>/dev/null)
  fi
  echo "S,$now,${total:-0},${rss:-0},${batt:-0},${cpu:-0},${skin:-0},${charge:-0},${current:-0}"
  [ -n "$threads" ] && printf '%s\n' "$threads"
  sleep 1
done
SH
  A push "$OUT/sample.sh" "$SAMPLE_SCRIPT" >/dev/null
  A shell chmod 755 "$SAMPLE_SCRIPT"
}

A shell am force-stop "$PKG" >/dev/null 2>&1 || true
A shell am start -n "$MAIN" >/dev/null 2>&1
for _ in $(seq 1 30); do [ -n "$(A shell pidof "$PKG" | tr -d '\r')" ] && break; sleep 0.5; done
PID="$(A shell pidof "$PKG" | tr -d '\r' | awk '{print $1}')"
[ -n "$PID" ] || { echo "app did not start" >&2; exit 1; }
sleep 6

LOAD_MS=""
STOP=""
if [ "$SCENARIO" != "idle" ]; then
  START=""
  for _ in $(seq 1 8); do
    dump_ui
    START=$(center_of "Start")
    [ -n "$START" ] && break
    sleep 1
  done
  [ -n "$START" ] || {
    A exec-out screencap -p > "$OUT/fail-start.png" 2>/dev/null || true
    echo "Start button not found (see $OUT/fail-start.png)" >&2
    exit 1
  }
  # shellcheck disable=SC2086
  A shell input tap $START
  sleep 3
  dump_ui
  CONSENT=$(center_of "Share screen")
  CONSENT_AT=$(now_ms)
  # shellcheck disable=SC2086
  [ -n "$CONSENT" ] && A shell input tap $CONSENT
  for _ in $(seq 1 15); do
    dump_ui
    STOP=$(center_of "Stop")
    [ -n "$STOP" ] && break
    if [ -z "$CONSENT" ]; then
      CONSENT=$(center_of "Share screen")
      # shellcheck disable=SC2086
      [ -n "$CONSENT" ] && A shell input tap $CONSENT
    fi
    sleep 1
  done
  [ -n "$STOP" ] || { echo "session did not start (no Stop button)" >&2; exit 1; }
  LOAD_MS=$(( $(now_ms) - CONSENT_AT ))
  A shell 'dumpsys activity services '"$PKG"' | grep -q CaptureService' \
    || { echo "CaptureService not running" >&2; exit 1; }
fi

if [ "$SCENARIO" = "speech" ]; then
  AID="$(audio_id)"
  [ -n "$AID" ] || {
    echo "jfk-loop.wav not in MediaStore; push /tmp/opencode/jfk-loop.wav to /sdcard/Music/ and rescan" >&2
    exit 1
  }
  A shell am start -a android.intent.action.VIEW -d content://media/external/audio/media/"$AID" \
    -t audio/wav --grant-read-uri-permission >/dev/null 2>&1
  sleep 2
  A shell 'dumpsys audio | grep -q "state:started"' || { echo "playback did not start" >&2; exit 1; }
fi

write_sampler
A shell dumpsys batterystats --reset >/dev/null 2>&1 || true

# One blocking adb call runs the whole loop on the device.
A exec-out sh "$SAMPLE_SCRIPT" "$PID" "$RUN_SECONDS" > "$OUT/samples.csv"

if [ "$TRACE" -eq 1 ]; then
  A shell rm -f /data/misc/perfetto-traces/santhra.perfetto-trace
  if A shell perfetto -o /data/misc/perfetto-traces/santhra.perfetto-trace -t 20s -b 64mb \
      sched freq idle >/dev/null 2>&1; then
    A pull /data/misc/perfetto-traces/santhra.perfetto-trace "$OUT/trace.perfetto-trace" >/dev/null 2>&1 || true
  else
    echo "perfetto trace failed" >&2
  fi
fi

# shellcheck disable=SC2086
if [ -n "$STOP" ]; then A shell input tap $STOP; sleep 2; fi
if [ "$SCENARIO" = "speech" ]; then
  for player in org.videolan.vlc com.transsion.magicshow com.google.android.apps.nbu.files; do
    A shell am force-stop "$player" >/dev/null 2>&1 || true
  done
fi

A shell dumpsys batterystats "$PKG" > "$OUT/batterystats.txt" 2>/dev/null || true
A shell dumpsys meminfo "$PKG" > "$OUT/meminfo.txt" 2>/dev/null || true
UID_APP="$(A shell cat "/proc/$PID/status" 2>/dev/null | awk '/^Uid:/{print $2; exit}' | tr -d '\r')"

python3 - "$OUT" "$SCENARIO" "$RUN_SECONDS" "$SERIAL" "${LOAD_MS:-}" "${UID_APP:-}" <<'PY'
import re, statistics, sys

out, scenario, dur, serial, load_ms, uid = sys.argv[1:7]
dur = float(dur)

series = []   # (elapsed, total_ticks, rss_kb, batt_dc, cpu_c, skin_c)
threads = {}  # tid -> [(elapsed, ticks, comm)]
for line in open(f"{out}/samples.csv", encoding="utf-8", errors="replace"):
    line = line.strip()
    if not line:
        continue
    head = line.split(",", 1)[0]
    if head == "S":
        parts = line.split(",")
        if len(parts) >= 9:
            try:
                series.append((int(parts[1]), int(parts[2]), int(parts[3]), int(parts[4]),
                               float(parts[5] or 0), float(parts[6] or 0),
                               int(parts[7] or 0), int(parts[8] or 0)))
            except ValueError:
                pass
    elif head == "T":
        parts = line.split(",", 4)
        if len(parts) == 5:
            try:
                threads.setdefault(parts[2], []).append((int(parts[1]), int(parts[3]), parts[4]))
            except ValueError:
                pass

def pct(dticks, dsec):
    return dticks / 100.0 / dsec * 100.0 if dsec > 0 else 0.0

cpu_total = []
for (t0, c0, *_), (t1, c1, *_) in zip(series, series[1:]):
    if t1 > t0:
        cpu_total.append(pct(c1 - c0, t1 - t0))

thread_cpu = []
for tid, samples in threads.items():
    samples.sort()
    if len(samples) < 2:
        continue
    (t0, c0, comm), (t1, c1, _) = samples[0], samples[-1]
    if t1 > t0:
        thread_cpu.append((pct(c1 - c0, t1 - t0), comm or tid))
thread_cpu.sort(reverse=True)

charge = [(s[0], s[6]) for s in series if s[6] > 0]
current = [s[7] / 1000.0 for s in series if s[7] != 0]
rss = [s[2] for s in series if s[2] > 0]
batt = [s[3] / 10.0 for s in series if s[3] > 0]
cpu_t = [s[4] for s in series if s[4] > 0]
skin_t = [s[5] for s in series if s[5] > 0]

def med(v):
    return statistics.median(v) if v else 0

pss = 0
for line in open(f"{out}/meminfo.txt", encoding="utf-8", errors="replace"):
    m = re.match(r"\s+TOTAL\s+(\d+)", line)
    if m:
        pss = int(m.group(1))
        break

mah = None
capacity = 5200
try:
    text = open(f"{out}/batterystats.txt", encoding="utf-8", errors="replace").read()
    m = re.search(r"Capacity:\s*(\d+)", text)
    if m:
        capacity = int(m.group(1))
    if uid:
        m = re.search(rf"UID u0a{int(uid) - 10000}:\s*([\d.]+)", text)
        if m:
            mah = float(m.group(1))
except Exception:
    pass

lines = [
    f"scenario={scenario} seconds={dur:.0f} serial={serial}",
    f"load_ms={load_ms or 'n/a'}",
    f"cpu_median={med(cpu_total):.1f}% cpu_max={max(cpu_total, default=0):.1f}%",
    f"rss_median={med(rss):.0f} KB rss_max={max(rss, default=0):.0f} KB",
    f"pss_end={pss} KB",
    f"batt_first={batt[0] if batt else 0:.1f}C batt_last={batt[-1] if batt else 0:.1f}C batt_max={max(batt, default=0):.1f}C",
    f"soc_cpu_max={max(cpu_t, default=0):.1f}C skin_max={max(skin_t, default=0):.1f}C",
]
if len(charge) >= 2:
    used_uah = charge[0][1] - charge[-1][1]
    if used_uah > 0:
        per_h = used_uah / 1000.0 * 3600.0 / dur
        lines.append(f"charge_used={used_uah / 1000.0:.1f} mAh over {dur:.0f}s = {per_h:.0f} mAh/h = {per_h / capacity * 100:.2f}%/h")
    else:
        lines.append("charge_used=n/a (charging or coulomb counter did not move)")
else:
    lines.append("charge_used=n/a")
if current:
    lines.append(f"current_avg={sum(current) / len(current):.0f} mA current_max={max(current):.0f} mA")
if mah is not None:
    per_h = mah * 60.0 / dur
    lines.append(f"batterystats_uid_mah={mah:.3f} over {dur:.0f}s = {per_h:.1f} mAh/h (unreliable on USB power)")
for value, comm in thread_cpu[:8]:
    if value >= 0.5:
        lines.append(f"thread {value:5.1f}%  {comm}")

summary = "\n".join(lines)
open(f"{out}/summary.txt", "w").write(summary + "\n")
print(summary)
PY
