"""Run a continuous native desktop workload for 24 or 72 hours in QEMU."""
import argparse
import json
import math
import os
from pathlib import Path
import runpy
import shutil
import socket
import subprocess
import tempfile
import time

from native_desktop import Monitor

ROOT = Path(__file__).resolve().parents[1]
FAILURES = (b"kernel panic", b"ZIYOU native: fault vector", b"application exited status=")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    duration = parser.add_mutually_exclusive_group()
    duration.add_argument("--hours", type=int, choices=(24, 72), default=24)
    duration.add_argument("--seconds", type=float, help="short smoke run")
    parser.add_argument("--interval", type=float, default=60, help="seconds between view changes")
    parser.add_argument("--image", type=Path, default=ROOT / "build/ziy-native.iso")
    parser.add_argument("--cpu", default="qemu64,+nx", help="QEMU CPU model")
    parser.add_argument("--require-reseed", action="store_true", help="require a runtime entropy reseed in the guest")
    parser.add_argument("--output", type=Path, help="new directory for logs")
    args = parser.parse_args()
    seconds = args.seconds if args.seconds is not None else args.hours * 3600
    if not math.isfinite(seconds) or not math.isfinite(args.interval) or seconds <= 0 or args.interval <= 0:
        parser.error("duration and interval must be positive")
    qemu = os.environ.get("QEMU_X64") or shutil.which("qemu-system-x86_64")
    if not qemu:
        raise SystemExit("qemu-system-x86_64 is required")
    firmware = Path(os.environ.get("QEMU_FIRMWARE_DIR") or Path(qemu).resolve().parent.parent / "share/qemu")
    output = args.output or ROOT / "build" / f"native-endurance-{time.time_ns()}"
    output.mkdir(parents=True, exist_ok=False)

    with tempfile.TemporaryDirectory(prefix="zi-endurance-") as temporary:
        folder = Path(temporary)
        for name, source in (("code.fd", firmware / "edk2-x86_64-code.fd"),
                             ("vars.fd", firmware / "edk2-i386-vars.fd"), ("boot.iso", args.image)):
            shutil.copyfile(source, folder / name)
        make_esp = runpy.run_path(str(ROOT / "scripts/pack-uefi.py"))["esp_image"]
        (folder / "data.img").write_bytes(make_esp(b"endurance fixture"))
        with socket.socket() as reservation:
            reservation.bind(("127.0.0.1", 0))
            port = reservation.getsockname()[1]
        command = [qemu, "-machine", "pc", "-cpu", args.cpu, "-m", "128M",
                   "-display", "none", "-serial", "file:serial.log", "-no-reboot",
                   "-qmp", f"tcp:127.0.0.1:{port},server=on,wait=off",
                   "-drive", "if=pflash,format=raw,readonly=on,file=code.fd",
                   "-drive", "if=pflash,format=raw,file=vars.fd", "-boot", "d",
                   "-drive", "if=ide,media=cdrom,format=raw,file=boot.iso",
                   "-drive", "if=ide,index=3,format=raw,file=data.img"]
        log = folder / "serial.log"
        monitor = None
        with (output / "qemu-stderr.log").open("wb") as stderr, (output / "samples.jsonl").open("w") as samples:
            process = subprocess.Popen(command, cwd=folder, stdout=subprocess.DEVNULL, stderr=stderr,
                                       creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
            def wait_for(marker, offset, timeout=60):
                deadline = time.monotonic() + timeout
                while time.monotonic() < deadline:
                    if process.poll() is not None:
                        raise RuntimeError(f"QEMU exited with {process.returncode}")
                    data = b""
                    if log.exists():
                        with log.open("rb") as serial:
                            serial.seek(offset)
                            data = serial.read()
                    if any(failure in data for failure in FAILURES):
                        raise RuntimeError("Guest failure recorded in serial log")
                    index = data.find(marker)
                    if index >= 0:
                        return offset + index + len(marker)
                    time.sleep(.1)
                raise TimeoutError(f"Missing guest marker {marker!r}")

            try:
                monitor = Monitor(port, process, time.monotonic() + 15, folder)
                offset = wait_for(b"ZIYOU native: DESKTOP_READY", 0)
                start = time.monotonic()
                count = 0
                views = (("f1", b"ZIYOU native: VIEW Files"),
                         ("f2", b"ZIYOU native: VIEW Calculator"),
                         ("f3", b"ZIYOU native: VIEW Clock"))
                while time.monotonic() - start < seconds:
                    key, marker = views[count % len(views)]
                    monitor.key(key)
                    offset = wait_for(marker, offset)
                    count += 1
                    elapsed = time.monotonic() - start
                    samples.write(json.dumps({"elapsed_seconds": round(elapsed, 3), "view": key,
                                              "sample": count}) + "\n")
                    samples.flush()
                    until = min(start + seconds, time.monotonic() + args.interval)
                    while time.monotonic() < until:
                        if process.poll() is not None:
                            raise RuntimeError(f"QEMU exited with {process.returncode}")
                        if log.exists():
                            with log.open("rb") as serial:
                                serial.seek(offset)
                                data = serial.read()
                            if any(failure in data for failure in FAILURES):
                                raise RuntimeError("Guest failure recorded in serial log")
                        time.sleep(min(.5, max(0, until - time.monotonic())))
                # Verify the guest still responds at the end of the interval.
                key, marker = views[count % len(views)]
                monitor.key(key)
                wait_for(marker, offset)
                count += 1
                if args.require_reseed and b"ZIYOU native: runtime entropy reseeded" not in log.read_bytes():
                    raise AssertionError("Guest did not report a runtime entropy reseed")
                samples.write(json.dumps({"elapsed_seconds": round(time.monotonic() - start, 3),
                                          "view": key, "sample": count}) + "\n")
                samples.flush()
                (output / "result.json").write_text(json.dumps({"passed": True, "samples": count,
                    "elapsed_seconds": round(time.monotonic() - start, 3)}, indent=2) + "\n")
            finally:
                if monitor:
                    monitor.close()
                if process.poll() is None:
                    process.terminate()
                    process.wait(timeout=10)
                if log.exists():
                    shutil.copyfile(log, output / "serial.log")
    print(f"Native endurance run passed. Logs: {output}")


if __name__ == "__main__":
    main()
