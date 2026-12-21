"""Read-only hardware and disk telemetry during long paired runs on Linux."""
import argparse
import csv
from datetime import datetime, timezone
from pathlib import Path
import shutil
import time


def read(path):
    try:
        return path.read_text().strip()
    except OSError:
        return ""


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--seconds", type=int, required=True)
    args = parser.parse_args()
    sensors = {read(p / "name"): p for p in Path("/sys/class/hwmon").glob("hwmon*")}
    cpu = Path("/sys/devices/system/cpu/cpu0/cpufreq")
    inputs = {"governor": cpu / "scaling_governor", "cpu0_khz": cpu / "scaling_cur_freq"}
    for name in ("amdgpu", "k10temp"):
        if name in sensors:
            for field in ("temp1_input", "freq1_input", "power1_input"):
                path = sensors[name] / field
                if path.exists():
                    inputs[f"{name}_{field}"] = path
    for path in sorted(Path("/sys/class/power_supply").glob("AC*/online")):
        inputs[path.parent.name] = path
    stop = time.monotonic() + args.seconds
    with args.output.open("x") as file:
        writer = csv.writer(file)
        writer.writerow(["utc", "free_bytes", *inputs])
        while time.monotonic() < stop:
            writer.writerow([datetime.now(timezone.utc).isoformat(), shutil.disk_usage(".").free,
                             *(read(p) for p in inputs.values())])
            file.flush()
            time.sleep(min(10, max(0, stop - time.monotonic())))


if __name__ == "__main__":
    main()
