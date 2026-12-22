"""Verify native TCP and UDP through a QEMU NE2000 and local echo servers."""
import argparse
import os
from pathlib import Path
import runpy
import shutil
import socket
import struct
import subprocess
import tempfile
import threading
import time

ROOT = Path(__file__).resolve().parents[1]


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--image", type=Path, default=ROOT / "build/ziy-native.iso")
    parser.add_argument("--expect-denied", action="store_true", help="Verify the deny-all policy blocks both echoes")
    args = parser.parse_args()
    qemu = os.environ.get("QEMU_X64") or shutil.which("qemu-system-x86_64")
    if not qemu:
        raise SystemExit("qemu-system-x86_64 is required")
    firmware = Path(os.environ.get("QEMU_FIRMWARE_DIR") or Path(qemu).resolve().parent.parent / "share/qemu")
    stop = threading.Event()
    seen = set()
    with socket.socket() as tcp, socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as udp:
        tcp.bind(("127.0.0.1", 18080))
        port = tcp.getsockname()[1]
        udp.bind(("127.0.0.1", port))
        tcp.listen(1)
        tcp.settimeout(.2)
        udp.settimeout(.2)

        def echo_udp():
            while not stop.is_set():
                try:
                    data, address = udp.recvfrom(2048)
                    if data == b"ziyou-udp":
                        seen.add("udp")
                        udp.sendto(data, address)
                except socket.timeout:
                    pass
                except OSError:
                    return

        def echo_tcp():
            while not stop.is_set():
                try:
                    connection, _ = tcp.accept()
                    with connection:
                        connection.settimeout(3)
                        data = bytearray()
                        while len(data) < 9:
                            part = connection.recv(9 - len(data))
                            if not part:
                                return
                            data.extend(part)
                        if data == b"ziyou-tcp":
                            seen.add("tcp")
                            connection.sendall(data)
                    return
                except socket.timeout:
                    pass
                except OSError:
                    return

        workers = [threading.Thread(target=fn, daemon=True) for fn in (echo_tcp, echo_udp)]
        for worker in workers:
            worker.start()
        try:
            with tempfile.TemporaryDirectory(prefix="zi-native-network-") as temp:
                folder = Path(temp)
                for name, source in (("code.fd", firmware / "edk2-x86_64-code.fd"),
                                     ("vars.fd", firmware / "edk2-i386-vars.fd"),
                                     ("boot.iso", args.image)):
                    shutil.copyfile(source, folder / name)
                make_esp = runpy.run_path(str(ROOT / "scripts/pack-uefi.py"))["esp_image"]
                (folder / "data.img").write_bytes(make_esp(struct.pack("<H", port)))
                command = [qemu, "-machine", "pc", "-cpu", "max", "-m", "128M",
                           "-display", "none", "-serial", "file:serial.log", "-no-reboot",
                           "-drive", "if=pflash,format=raw,readonly=on,file=code.fd",
                           "-drive", "if=pflash,format=raw,file=vars.fd", "-boot", "d",
                           "-drive", "if=ide,media=cdrom,format=raw,file=boot.iso",
                           "-drive", "if=ide,index=3,format=raw,file=data.img,cache=writeback",
                           "-netdev", "user,id=net0", "-device", "ne2k_isa,netdev=net0,iobase=0x300,irq=9"]
                process = subprocess.Popen(command, cwd=folder, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
                                           creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
                try:
                    deadline = time.monotonic() + 90
                    output = ""
                    while time.monotonic() < deadline and process.poll() is None:
                        log = folder / "serial.log"
                        output = log.read_text(errors="replace") if log.exists() else ""
                        if "application exited status=" in output:
                            if args.expect_denied:
                                if ("network test failed" not in output or "application exited status=62" not in output or seen):
                                    raise AssertionError(f"Firewall did not deny network traffic, host received {seen}:\n{output}")
                                print("Native firewall denied TCP and UDP traffic")
                                return
                            if ("NE2000 UDP and TCP echo verified" not in output
                                    or "application exited status=0" not in output or seen != {"tcp", "udp"}):
                                raise AssertionError(f"Network test failed, host received {seen}:\n{output}")
                            print("Native NE2000 TCP and UDP echo passed")
                            return
                        time.sleep(.1)
                    raise AssertionError(f"Network test timed out, host received {seen}:\n{output}")
                finally:
                    if process.poll() is None:
                        process.terminate()
                    _, stderr = process.communicate(timeout=5)
                    if process.returncode and stderr:
                        print(stderr.decode(errors="replace"))
        finally:
            stop.set()
            for worker in workers:
                worker.join(timeout=1)


if __name__ == "__main__":
    main()
