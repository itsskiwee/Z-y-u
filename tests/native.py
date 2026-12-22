"""Boot the native x86-64 kernel with UEFI and verify its early self-tests."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--firmware-dir", type=Path, default=os.environ.get("QEMU_FIRMWARE_DIR"))
    parser.add_argument("--memory", default="128M")
    parser.add_argument("--cpu", help="Override the QEMU CPU model for normal boots")
    parser.add_argument("--require-avx", action="store_true", help="Require the AVX context-switch path")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--no-nx", action="store_true", help="verify that a CPU without NX is rejected")
    mode.add_argument("--app", action="store_true", help="verify the image built with -Example")
    mode.add_argument("--crash", action="store_true", help="verify the image built with -CrashTest")
    mode.add_argument("--user-fault", action="store_true", help="verify isolation with -ExampleFault")
    mode.add_argument("--region-fault", action="store_true", help="verify read-only region protection")
    mode.add_argument("--memory-exhaustion", action="store_true", help="verify process budget exhaustion")
    mode.add_argument("--syscall-fuzz", action="store_true", help="verify malformed syscall regression")
    mode.add_argument("--syscall-policy", action="store_true", help="verify syscall allowlist enforcement")
    mode.add_argument("--canary", action="store_true", help="verify stack canary failure detection")
    args = parser.parse_args()
    qemu = os.environ.get("QEMU_X64") or shutil.which("qemu-system-x86_64")
    if not qemu:
        raise SystemExit("qemu-system-x86_64 is required")
    firmware = args.firmware_dir or Path(qemu).resolve().parent.parent / "share/qemu"
    image = ROOT / "build/ziy-native.iso"
    if not image.is_file():
        raise SystemExit("Run scripts/build-native.ps1 first")
    with tempfile.TemporaryDirectory(prefix="zi-native-") as temporary:
        temp = Path(temporary)
        shutil.copyfile(image, temp / "boot.iso")
        shutil.copyfile(firmware / "edk2-x86_64-code.fd", temp / "code.fd")
        shutil.copyfile(firmware / "edk2-i386-vars.fd", temp / "vars.fd")
        command = [qemu, "-machine", "pc", "-cpu", "qemu64,-nx" if args.no_nx else (args.cpu or "qemu64,+nx"),
                   "-m", args.memory, "-display", "none", "-serial", "file:serial.log", "-no-reboot",
                   "-drive", "if=pflash,format=raw,readonly=on,file=code.fd",
                   "-drive", "if=pflash,format=raw,file=vars.fd",
                   "-boot", "d", "-drive", "if=ide,media=cdrom,format=raw,file=boot.iso"]
        process = subprocess.Popen(command, cwd=temp, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
                                   creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
        try:
            deadline = time.monotonic() + 60
            expected = ("ZIYOU native: stack canary failure" if args.canary else
                        "ZIYOU native: NX is required" if args.no_nx else
                        "ZIYOU native: crash dump end" if args.crash else "ZIYOU native: READY")
            while time.monotonic() < deadline and process.poll() is None:
                log = (temp / "serial.log").read_text(errors="replace") if (temp / "serial.log").exists() else ""
                if expected in log:
                    if args.canary:
                        if "randomized stack canary initialized" not in log or "testing stack canary" not in log:
                            raise RuntimeError(f"Stack canary test did not run:\n{log}")
                    elif args.crash:
                        for marker in ("crash dump begin v1", "fault vector=6", "r15=0x", "rax=0x", "cr3=0x"):
                            if marker not in log:
                                raise RuntimeError(f"Missing crash dump field {marker}:\n{log}")
                        if "ZIYOU native: READY" in log:
                            raise RuntimeError(f"Crash test unexpectedly reached READY:\n{log}")
                    elif not args.no_nx:
                        if args.require_avx and "SIMD context switching enabled (AVX)" not in log:
                            raise RuntimeError(f"AVX context switching was not enabled:\n{log}")
                        for marker in ("x86-64 kernel entered", "W^X and stack guard enabled",
                                       "SIMD context switching enabled",
                                       "frame allocation self-test passed", "write, execute and guard fault tests passed",
                                       "isolated ELF processes, IPC, demand paging, COW and reclamation passed",
                                       "anonymous mapping and ELF copy-on-write tests passed",
                                       "preemptive kernel threads self-test passed"):
                            if marker not in log:
                                raise RuntimeError(f"Missing {marker}:\n{log}")
                        if log.count("native user syscall passed") != 2:
                            raise RuntimeError(f"Both native applications must pass:\n{log}")
                        if args.app and ("Hello from a native Ziyou application." not in log
                                         or "application exited status=0" not in log):
                            raise RuntimeError(f"Native example did not pass:\n{log}")
                        if args.syscall_fuzz and ("malformed syscall regression passed" not in log
                                                  or "application exited status=0" not in log):
                            raise RuntimeError(f"Syscall regression did not pass:\n{log}")
                        if args.syscall_policy and ("syscall allowlist verified" not in log
                                                    or "application exited status=0" not in log):
                            raise RuntimeError(f"Syscall policy test did not pass:\n{log}")
                        if args.user_fault and ("application exited status=262" not in log
                                                or "crash dump begin" in log):
                            raise RuntimeError(f"User exception was not isolated:\n{log}")
                        if (args.region_fault or args.memory_exhaustion) and (
                            "application exited status=270" not in log or "crash dump begin" in log
                        ):
                            raise RuntimeError(f"Page fault was not isolated:\n{log}")
                    print(log)
                    return
                if (not args.crash and ("ZIYOU native: fault" in log or "fatal fault vector=" in log)) or "kernel panic" in log:
                    raise RuntimeError(log)
                time.sleep(.1)
            log = (temp / "serial.log").read_text(errors="replace") if (temp / "serial.log").exists() else ""
            error = process.stderr.read().decode(errors="replace") if process.poll() is not None else ""
            raise RuntimeError(f"Native boot timed out or exited.\n{log}\n{error}")
        finally:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()


if __name__ == "__main__":
    main()
