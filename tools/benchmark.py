#!/usr/bin/env python3
"""Measure the release window on the current Linux display session."""

import argparse
import json
import math
import os
from pathlib import Path
import selectors
import statistics
import subprocess
import time


def read_marker(process, prefix):
    with selectors.DefaultSelector() as selector:
        selector.register(process.stdout, selectors.EVENT_READ)
        line = process.stdout.readline() if selector.select(timeout=10) else b""
        if not line.startswith(prefix):
            raise RuntimeError(f"Pulse HTTP did not report {prefix.decode().strip()}")
        return line[len(prefix):].strip()


def cpu_ticks(pid):
    stat = Path(f"/proc/{pid}/stat").read_text()
    fields = stat[stat.rindex(")") + 2:].split()
    return int(fields[11]) + int(fields[12])


def pss_kib(pid):
    for line in Path(f"/proc/{pid}/smaps_rollup").read_text().splitlines():
        if line.startswith("Pss:"):
            return int(line.split()[1])
    raise RuntimeError("Pss is missing from smaps_rollup")


def measure_idle(process, seconds):
    time.sleep(2)
    started = time.monotonic()
    initial_ticks = cpu_ticks(process.pid)
    time.sleep(seconds)
    cpu_seconds = (cpu_ticks(process.pid) - initial_ticks) / os.sysconf("SC_CLK_TCK")
    return {
        "idle_seconds": seconds,
        "idle_cpu_percent_one_core": round(100 * cpu_seconds / (time.monotonic() - started), 3),
        "idle_pss_mib": round(pss_kib(process.pid) / 1024, 2),
    }


def launch(binary, idle_seconds):
    command = [binary, "--startup-probe"]
    if idle_seconds:
        command.append(f"--probe-idle-seconds={idle_seconds}")
    start_ns = time.monotonic_ns()
    process = subprocess.Popen(command, stdout=subprocess.PIPE)
    try:
        read_marker(process, b"PULSE_HTTP_READY")
        startup_ms = (time.monotonic_ns() - start_ns) / 1_000_000
        idle = measure_idle(process, idle_seconds) if idle_seconds else {}
        if idle_seconds:
            idle["idle_ui_frames"] = int(read_marker(process, b"PULSE_HTTP_IDLE_FRAMES "))
        return startup_ms, idle
    finally:
        process.terminate()
        try:
            process.communicate(timeout=3)
        except subprocess.TimeoutExpired:
            process.kill()
            process.communicate()


def measure_scroll(binary):
    process = subprocess.Popen([binary, "--scroll-probe"], stdout=subprocess.PIPE)
    deadline = time.monotonic() + 15
    peak_pss = 0
    try:
        with selectors.DefaultSelector() as selector:
            selector.register(process.stdout, selectors.EVENT_READ)
            while time.monotonic() < deadline:
                if selector.select(timeout=0.1):
                    line = process.stdout.readline().split()
                    if len(line) != 4 or line[0] != b"PULSE_HTTP_SCROLL":
                        raise RuntimeError("Pulse HTTP did not report scroll measurements")
                    return {
                        "display_session": os.environ.get("XDG_SESSION_TYPE", "unknown"),
                        "samples": int(line[1]),
                        "fixture_bytes": int(line[2]),
                        "scroll_p95_ms": float(line[3]),
                        "sampled_peak_pss_mib": round(peak_pss / 1024, 2),
                    }
                if process.poll() is not None:
                    raise RuntimeError("Pulse HTTP exited before measuring scroll")
                peak_pss = max(peak_pss, pss_kib(process.pid))
        raise RuntimeError("Pulse HTTP scroll benchmark timed out")
    finally:
        if process.poll() is None:
            process.terminate()
        process.communicate(timeout=3)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path, nargs="?", default=Path("target/release/pulse-http"))
    parser.add_argument("--runs", type=int, default=30)
    parser.add_argument("--idle-seconds", type=float, default=30)
    parser.add_argument("--cold-binary", action="store_true",
                        help="ask Linux to evict only the executable before each launch")
    parser.add_argument("--scroll", action="store_true", help="exercise the response viewer")
    args = parser.parse_args()
    if args.runs < 1 or args.idle_seconds < 0:
        parser.error("--runs must be positive and --idle-seconds must be nonnegative")

    binary = args.binary.resolve()
    if args.scroll:
        print(json.dumps(measure_scroll(binary), indent=2))
        return
    samples = []
    idle = {}
    for run in range(args.runs):
        if args.cold_binary:
            with binary.open("rb") as executable:
                os.posix_fadvise(executable.fileno(), 0, 0, os.POSIX_FADV_DONTNEED)
        sample, idle = launch(binary, args.idle_seconds if run == args.runs - 1 else 0)
        samples.append(sample)
    p95 = sorted(samples)[math.ceil(0.95 * len(samples)) - 1]
    print(json.dumps({
        "display_session": os.environ.get("XDG_SESSION_TYPE", "unknown"),
        "wayland_socket_configured": bool(os.environ.get("WAYLAND_DISPLAY")),
        "binary_mib": round(binary.stat().st_size / (1024 * 1024), 2),
        "launches": len(samples),
        "startup_cache": (
            "Executable eviction requested per launch, other caches uncontrolled"
            if args.cold_binary else "Uncontrolled page cache, new process per launch"
        ),
        "startup_median_ms": round(statistics.median(samples), 2),
        "startup_p95_ms": round(p95, 2),
        **idle,
    }, indent=2))


if __name__ == "__main__":
    main()
