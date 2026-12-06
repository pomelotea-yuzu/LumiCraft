#!/usr/bin/env python3
"""C12 · 按 1 s 间隔记录目标进程及其子进程的 RSS。

不把无法归属的 WebContent 计成零：每条只写真实存在的 PID 与 RSS；
若发现其它来历的 WebContent，单独记 `scope=unattributed`，不并入应用峰值。
用法：python3 sample-rss.py --pid <app_pid> --output <file.jsonl> [--seconds 120]
"""

import argparse
import json
import signal
import subprocess
import time
from datetime import datetime, timezone
from pathlib import Path

STOP = False


def _stop(_signum, _frame):
    global STOP
    STOP = True


def snapshot(app_pid: int) -> tuple[list[dict], int]:
    raw = subprocess.check_output(
        ["ps", "-axo", "pid=,ppid=,rss=,comm="], text=True
    )
    rows = {}
    for line in raw.splitlines():
        parts = line.split(None, 3)
        if len(parts) != 4:
            continue
        pid, ppid, rss, comm = parts
        try:
            rows[int(pid)] = (int(ppid), int(rss), comm)
        except ValueError:
            continue
    if app_pid not in rows:
        return []

    family = {app_pid}
    for _ in range(8):
        grown = family | {pid for pid, (ppid, _, _) in rows.items() if ppid in family}
        if grown == family:
            break
        family = grown

    out = []
    for pid in sorted(family):
        ppid, rss, comm = rows[pid]
        if pid == app_pid:
            scope = "app"
        elif "WebKit.WebContent" in comm:
            scope = "webContent"
        else:
            scope = "auxiliary"
        out.append({"scope": scope, "pid": pid, "rssKb": rss, "comm": comm[:64]})
    # 同名但不属于目标进程树的 WebContent 不混进统计，只单列一条数量。
    outside = sum(
        1
        for pid, (_, _, comm) in rows.items()
        if pid not in family and "WebKit.WebContent" in comm
    )
    return out, outside


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--pid", type=int, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--interval", type=float, default=1.0)
    parser.add_argument("--seconds", type=float)
    args = parser.parse_args()
    signal.signal(signal.SIGTERM, _stop)
    signal.signal(signal.SIGINT, _stop)
    args.output.parent.mkdir(parents=True, exist_ok=True)
    started = time.monotonic()
    with args.output.open("a", encoding="utf-8") as handle:
        while not STOP:
            result = snapshot(args.pid)
            processes, outside = result if result else ([], 0)
            handle.write(
                json.dumps(
                    {
                        "ts": datetime.now(timezone.utc).isoformat(),
                        "clock": "unix_utc",
                        "appPid": args.pid,
                        "processes": processes,
                        "unattributedWebContentCount": outside,
                    },
                    sort_keys=True,
                )
                + "\n"
            )
            handle.flush()
            if args.seconds is not None and time.monotonic() - started >= args.seconds:
                break
            time.sleep(args.interval)


if __name__ == "__main__":
    main()
