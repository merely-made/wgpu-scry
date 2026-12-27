import argparse
from collections import deque
import json
from pathlib import Path
import platform
import re
import statistics
import subprocess
import sys
import tempfile
import time

import psutil

CLI_DESCRIPTION = """Sample a changing-page Scry demo for ten minutes (requires psutil).

Example: python leak_stress.py --report win.json -- demo-win --stress-test
For a macOS LaunchServices wrapper, pass --app-log FILE and redirect the
bundle's stdout there. The app must print SCRY_STRESS_PID=<pid> at startup.
Use a new report path for each attempt, including failed runs.
"""


def sample(root, elapsed, frames):
    processes = [root, *root.children(recursive=True)]
    rss = handles = 0
    private = 0
    incomplete = []
    names = []
    for proc in processes:
        try:
            with proc.oneshot():
                info = proc.memory_info()
                rss += info.rss
                if hasattr(info, "private"):
                    private += info.private
                names.append(proc.name())
                handles += proc.num_handles() if sys.platform == "win32" else proc.num_fds()
        except psutil.NoSuchProcess:
            continue
        except psutil.AccessDenied:
            incomplete.append(proc.pid)
    return {
        "at_seconds": round(elapsed, 2), "frames": frames,
        "tree_rss_bytes": rss, "tree_handles_or_fds": handles,
        "tree_private_bytes": private if sys.platform == "win32" else None,
        "processes": sorted(names), "access_denied": incomplete,
    }


def trend(samples):
    if not samples:
        return {}
    start = samples[0]["at_seconds"]
    end = samples[-1]["at_seconds"]
    early = [s for s in samples if start + 60 <= s["at_seconds"] < start + 120]
    late = [s for s in samples if end - 60 < s["at_seconds"] <= end]
    if not early or not late or end - start < 180:
        return {}
    result = {}
    for key in ("tree_rss_bytes", "tree_private_bytes", "tree_handles_or_fds"):
        if any(s[key] is None for s in early + late):
            continue
        first = statistics.median(s[key] for s in early)
        last = statistics.median(s[key] for s in late)
        result[key] = {"after_warmup": first, "last_minute": last, "delta": last - first}
    return result


def write_report(report, result):
    report.seek(0)
    json.dump(result, report, indent=2)
    report.write("\n")
    report.truncate()
    report.flush()


def observe(args, result, log, output, report):
    started = time.monotonic()
    current = 0
    first_progress = None
    last_progress = None
    completed = None
    next_sample = 0
    recent = deque(maxlen=12)
    child = subprocess.Popen(args.command, stdout=output, stderr=subprocess.STDOUT)
    root = None
    try:
        if not args.app_log:
            root = psutil.Process(child.pid)
        while True:
            elapsed = time.monotonic() - started
            for line in log.readlines():
                recent.append(line.rstrip()[-400:])
                pid = re.fullmatch(r"SCRY_STRESS_PID=(\d+)\s*", line)
                if pid and args.app_log and root is None:
                    candidate = psutil.Process(int(pid[1]))
                    if candidate.create_time() < time.time() - elapsed - 2:
                        raise RuntimeError("bundle reported a PID older than this run")
                    root = candidate
                marker = re.fullmatch(r"SCRY_STRESS frames=(\d+)\s*", line)
                done = re.fullmatch(r"SCRY_STRESS_DONE frames=(\d+) elapsed_ms=(\d+)\s*", line)
                if marker or done:
                    frames = int((marker or done)[1])
                    if frames < current:
                        raise RuntimeError("frame counter went backwards")
                    if frames > current:
                        current = frames
                        if first_progress is None:
                            first_progress = elapsed
                        last_progress = elapsed
                    if done:
                        completed = int(done[2])
            if elapsed >= next_sample and root is not None:
                try:
                    result["samples"].append(sample(root, elapsed, current))
                    if len(result["samples"]) % 6 == 1:
                        write_report(report, result)
                    next_sample = elapsed + 5
                except psutil.NoSuchProcess:
                    pass
            running = root is not None and root.is_running()
            if completed is not None and child.poll() is not None and not running:
                break
            if child.poll() is not None and (not args.app_log or child.returncode != 0 or
                                             (root is not None and not running)):
                if log.tell() < Path(log.name).stat().st_size:
                    continue
                break
            if elapsed > args.seconds + 120:
                raise RuntimeError("demo did not finish within its time budget")
            if first_progress is None and elapsed > 90:
                raise RuntimeError("demo did not produce its first changed frame")
            if current and elapsed - last_progress > 30:
                raise RuntimeError("changed-frame counter stalled for 30 seconds")
            time.sleep(0.25)
        result.update(frames=current, demo_elapsed_ms=completed, exit_code=child.returncode)
        if child.returncode != 0 or completed is None or completed < args.seconds * 1000:
            raise RuntimeError("demo did not confirm full-duration changed-frame delivery")
        samples = result["samples"]
        if (len(samples) < max(1, args.seconds // 6) or
                samples[-1]["at_seconds"] - samples[0]["at_seconds"] < args.seconds - 10):
            raise RuntimeError("not enough process-tree samples for the requested duration")
        if (not current or first_progress is None or last_progress is None or
                last_progress - first_progress < args.seconds - 10 or elapsed - last_progress > 15):
            raise RuntimeError("demo ended without recent frame progress")
    finally:
        result["last_output"] = list(recent)
        if root is not None and root.is_running():
            root.terminate()
        if child.poll() is None:
            child.terminate()
            try:
                child.wait(timeout=5)
            except subprocess.TimeoutExpired:
                child.kill()
                child.wait()


def main():
    parser = argparse.ArgumentParser(description=CLI_DESCRIPTION)
    parser.add_argument("--report", type=Path, required=True)
    parser.add_argument("--app-log", type=Path)
    parser.add_argument("--seconds", type=int, default=600, help="shorter runs are diagnostic only")
    parser.add_argument("command", nargs=argparse.REMAINDER)
    args = parser.parse_args()
    if args.command[:1] == ["--"]:
        args.command.pop(0)
    if not args.command or args.seconds < 1:
        parser.error("pass a positive duration and a demo command after --")
    args.report.parent.mkdir(parents=True, exist_ok=True)
    if args.app_log and args.app_log.exists():
        parser.error("use a new app log so stale frames cannot satisfy this run")
    result = {"host": platform.node(), "platform": platform.platform(), "samples": [],
              "status": "running", "requested_seconds": args.seconds}
    with args.report.open("x", encoding="utf-8") as report:
        write_report(report, result)
        try:
            with tempfile.TemporaryDirectory(dir=args.report.parent) as directory:
                log_path = args.app_log or (Path(directory) / "demo.log")
                with log_path.open("x", encoding="utf-8") as output, log_path.open(
                    encoding="utf-8", errors="replace"
                ) as log:
                    observe(args, result, log, None if args.app_log else output, report)
            result["status"] = "completed" if args.seconds >= 600 else "short diagnostic"
        except (OSError, RuntimeError, psutil.Error) as error:
            result["status"] = "failed"
            result["error"] = str(error)
        except KeyboardInterrupt:
            result["status"] = "interrupted"
        result["trend"] = trend(result["samples"])
        result["scope"] = ("Demo and observable descendants; OS-brokered processes outside "
                           "the tree are excluded. Summed RSS can count shared pages more than once.")
        write_report(report, result)
    print(f"{result['status']}: {args.report}")
    if result["status"] == "interrupted":
        return 130
    return int(result["status"] == "failed")


if __name__ == "__main__":
    sys.exit(main())
