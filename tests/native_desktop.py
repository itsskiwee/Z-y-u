"""Exercise the native graphical desktop and FAT32 writes in a disposable VM."""
import argparse
import json
import os
from pathlib import Path
import re
import runpy
import shutil
import socket
import struct
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]


class Monitor:
    def __init__(self, port, process, deadline, folder):
        self.folder = folder
        while True:
            try:
                self.socket = socket.create_connection(("127.0.0.1", port), timeout=2)
                break
            except OSError:
                if process.poll() is not None or time.monotonic() >= deadline:
                    raise RuntimeError("QMP did not start")
                time.sleep(.1)
        self.stream = self.socket.makefile("rwb", buffering=0)
        json.loads(self.stream.readline())
        self.command("qmp_capabilities")

    def command(self, name, arguments=None):
        self.stream.write((json.dumps({"execute": name, "arguments": arguments or {}}) + "\n").encode())
        while True:
            reply = json.loads(self.stream.readline())
            if "error" in reply:
                raise RuntimeError(reply["error"])
            if "return" in reply:
                return reply["return"]

    def key(self, key):
        self.command("human-monitor-command", {"command-line": f"sendkey {key} 50"})
        time.sleep(.12)

    def screenshot(self, path):
        # QEMU's Windows file handling can fail on Unicode workspace paths.
        self.command("screendump", {"filename": "shot.ppm"})
        data = (self.folder / "shot.ppm").read_bytes()
        path.write_bytes(data)
        header = re.match(rb"P6\s+(\d+)\s+(\d+)\s+255\s", data)
        if not header or tuple(map(int, header.groups())) != (640, 480):
            raise AssertionError("Expected a 640×480 VGA screenshot")
        return data[header.end():]

    def close(self):
        self.stream.close()
        self.socket.close()


def wait_for(log, marker, process, timeout=30):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline and process.poll() is None:
        text = log.read_text(errors="replace") if log.exists() else ""
        if marker in text:
            return text
        if "kernel panic" in text or "fault vector=" in text:
            raise AssertionError(text)
        time.sleep(.1)
    raise AssertionError(f"Missing {marker}:\n{log.read_text(errors='replace') if log.exists() else ''}")


def root_file(image, name):
    """Read an 8.3 root entry from the bare FAT32 test fixture."""
    boot = image[:512]
    u16 = lambda p: struct.unpack_from("<H", boot, p)[0]
    u32 = lambda p: struct.unpack_from("<I", boot, p)[0]
    sector, sectors_per_cluster = u16(11), boot[13]
    reserved, fats, fat_sectors = u16(14), boot[16], u32(36)
    assert sector == 512 and sectors_per_cluster != 0
    data_start = reserved + fats * fat_sectors
    cluster_bytes = sector * sectors_per_cluster
    def offset(cluster):
        return data_start * sector + (cluster - 2) * cluster_bytes
    def following(cluster):
        return struct.unpack_from("<I", image, reserved * sector + cluster * 4)[0] & 0x0fffffff
    cluster = u32(44)
    seen = set()
    while 2 <= cluster < 0x0ffffff8 and cluster not in seen:
        seen.add(cluster)
        for pos in range(offset(cluster), offset(cluster) + cluster_bytes, 32):
            entry = image[pos:pos + 32]
            if entry[0] == 0:
                return None
            if entry[0] == 0xe5 or entry[11] & 0x18 or entry[11] == 0x0f:
                continue
            if entry[:11] == name:
                start = (struct.unpack_from("<H", entry, 20)[0] << 16) | struct.unpack_from("<H", entry, 26)[0]
                size = struct.unpack_from("<I", entry, 28)[0]
                content = bytearray()
                while len(content) < size and 2 <= start < 0x0ffffff8:
                    content.extend(image[offset(start):offset(start) + cluster_bytes])
                    start = following(start)
                return bytes(content[:size])
        cluster = following(cluster)
    return None


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--memory", default="128M")
    parser.add_argument("--image", type=Path, default=ROOT / "build/ziy-native.iso")
    parser.add_argument("--screenshots", type=Path)
    parser.add_argument("--usb-storage", action="store_true", help="attach the disposable data disk over UHCI")
    args = parser.parse_args()
    qemu = os.environ.get("QEMU_X64") or shutil.which("qemu-system-x86_64")
    if not qemu:
        raise SystemExit("qemu-system-x86_64 is required")
    firmware = Path(os.environ.get("QEMU_FIRMWARE_DIR") or Path(qemu).resolve().parent.parent / "share/qemu")
    with tempfile.TemporaryDirectory(prefix="zi-native-desktop-") as temp:
        folder = Path(temp)
        for name, source in (("code.fd", firmware / "edk2-x86_64-code.fd"),
                             ("vars.fd", firmware / "edk2-i386-vars.fd"),
                             ("boot.iso", args.image)):
            shutil.copyfile(source, folder / name)
        make_esp = runpy.run_path(str(ROOT / "scripts/pack-uefi.py"))["esp_image"]
        fixture = bytes(i % 251 for i in range(12000))
        (folder / "data.img").write_bytes(make_esp(fixture))
        with socket.socket() as reservation:
            reservation.bind(("127.0.0.1", 0))
            port = reservation.getsockname()[1]
        command = [qemu, "-machine", "pc", "-cpu", "qemu64,+nx", "-m", args.memory,
                   "-display", "none", "-serial", "file:serial.log", "-no-reboot",
                   "-qmp", f"tcp:127.0.0.1:{port},server=on,wait=off",
                   "-drive", "if=pflash,format=raw,readonly=on,file=code.fd",
                   "-drive", "if=pflash,format=raw,file=vars.fd", "-boot", "d",
                   "-drive", "if=ide,media=cdrom,format=raw,file=boot.iso"]
        if args.usb_storage:
            command += ["-device", "piix3-usb-uhci,id=uhci", "-drive", "if=none,id=usbdata,format=raw,file=data.img,cache=writeback",
                        "-device", "usb-storage,bus=uhci.0,port=1,drive=usbdata"]
        else:
            command += ["-drive", "if=ide,index=3,format=raw,file=data.img,cache=writeback"]
        process = subprocess.Popen(command, cwd=folder, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
                                   creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
        monitor = None
        try:
            monitor = Monitor(port, process, time.monotonic() + 10, folder)
            log = folder / "serial.log"
            wait_for(log, "ZIYOU native: DESKTOP_READY", process, 60)
            shots = args.screenshots.resolve() if args.screenshots else folder
            shots.mkdir(parents=True, exist_ok=True)
            home = monitor.screenshot(shots / "native-home.ppm")
            if len(set(home)) < 8:
                raise AssertionError("Desktop screenshot appears blank")
            monitor.key("f1")
            wait_for(log, "ZIYOU native: PS/2 input interrupt", process)
            wait_for(log, "ZIYOU native: VIEW Files", process)
            if args.usb_storage:
                wait_for(log, "ZIYOU native: FAT32 data volume mounted on USB", process, 60)
            files = monitor.screenshot(shots / "native-files.ppm")
            if files == home:
                raise AssertionError("F1 did not open Files")
            monitor.key("n")
            for key in ("t", "e", "s", "t", "dot", "t", "x", "t", "ret", "h", "e", "l", "l", "o", "ctrl-s"):
                monitor.key(key)
            wait_for(log, "ZIYOU native: desktop file saved", process)
            monitor.key("ctrl-d")
            monitor.key("f2")
            wait_for(log, "ZIYOU native: VIEW Calculator", process)
            calc = monitor.screenshot(shots / "native-calculator.ppm")
            if calc == files:
                raise AssertionError("F2 did not open Calculator")
            monitor.key("f7")
            wait_for(log, "ZIYOU native: VIEW Shell", process)
            for ch in "cp /efi/boot/bootx64.efi /copy.bin":
                monitor.key({" ": "spc", "/": "slash", ".": "dot"}.get(ch, ch))
            monitor.key("ret")
            wait_for(log, "ZIYOU native: desktop file copied", process)
            monitor.command("quit")
            process.wait(timeout=5)
            data = (folder / "data.img").read_bytes()
            if root_file(data, b"TEST    TXT") != b"hello":
                raise AssertionError("Saved FAT32 file did not persist")
            if root_file(data, b"COPY    BIN") != fixture:
                raise AssertionError("12 KiB streamed copy did not persist")
            print(f"Native desktop, input and FAT32 persistence/streaming passed ({args.memory})")
        finally:
            if monitor:
                monitor.close()
            if process.poll() is None:
                process.terminate()
                process.wait(timeout=5)


if __name__ == "__main__":
    main()
