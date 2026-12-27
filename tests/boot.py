"""Exercise the real BIOS image in a disposable 16 MiB QEMU guest."""
import argparse
import json
import os
from pathlib import Path
import re
import shutil
import socket
import ssl
import subprocess
import sys
import tempfile
import threading
import time

ROOT = Path(__file__).resolve().parents[1]
FONT = (ROOT / "crates/desktop/src/font8x16.bin").read_bytes()


def has_text(screen, x, y, text):
    """Compare the guest's exact bitmap glyphs with a QEMU PPM screenshot."""
    magic, dimensions, maximum, pixels = screen.split(b"\n", 3)
    if (magic, dimensions, maximum) != (b"P6", b"640 480", b"255"):
        raise ValueError("Unexpected QEMU screenshot format")
    def pixel(col, row):
        i = (row*640+col)*3
        return pixels[i:i+3]
    for row in range(16):
        background = pixel(x-1, y+row)
        for col, char in enumerate(text.encode("ascii")):
            bits = FONT[char*16+row]
            for bit in range(8):
                if (pixel(x+col*8+bit, y+row) != background) != bool(bits & (0x80 >> bit)):
                    return False
    return True


def read_text(screen, x, y, count):
    """Read a single row of the guest's bitmap font for failure diagnostics."""
    _, _, _, pixels = screen.split(b"\n", 3)
    def pixel(col, row):
        i = (row*640+col)*3
        return pixels[i:i+3]
    result = []
    for col in range(count):
        rows = []
        for row in range(16):
            bg = pixel(x-1, y+row)
            rows.append(sum((0x80 >> bit) for bit in range(8)
                            if pixel(x+col*8+bit, y+row) != bg))
        candidates = range(32, 127)
        best = min(candidates, key=lambda c: sum((rows[r] ^ FONT[c*16+r]).bit_count() for r in range(16)))
        result.append(chr(best))
    return "".join(result).rstrip()


def untrusted_server(temp):
    openssl = shutil.which("openssl")
    if not openssl:
        raise RuntimeError("OpenSSL is required for --tls-reject")
    key, cert = temp/"key.pem", temp/"cert.pem"
    subprocess.run([openssl, "req", "-x509", "-newkey", "rsa:2048", "-nodes",
                    "-keyout", str(key), "-out", str(cert), "-days", "1",
                    "-subj", "/CN=10.0.2.2", "-addext", "subjectAltName=IP:10.0.2.2",
                    "-addext", "basicConstraints=critical,CA:FALSE",
                    "-addext", "keyUsage=critical,digitalSignature,keyEncipherment",
                    "-addext", "extendedKeyUsage=serverAuth"],
                   stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, check=True)
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(cert, key)
    listener = socket.socket()
    listener.bind(("127.0.0.1", 0))
    listener.listen(1)
    listener.settimeout(90)
    def serve():
        try:
            with listener:
                conn, _ = listener.accept()
                with conn:
                    try:
                        with context.wrap_socket(conn, server_side=True):
                            pass
                    except ssl.SSLError:
                        pass
        except OSError:
            pass
    threading.Thread(target=serve, daemon=True).start()
    return listener.getsockname()[1]


def process_cpu_seconds(process):
    """Return user plus kernel CPU time for QEMU."""
    if os.name == "nt":
        import ctypes
        from ctypes import wintypes
        kernel = ctypes.WinDLL("kernel32", use_last_error=True)
        get_times = kernel.GetProcessTimes
        get_times.argtypes = [wintypes.HANDLE] + [ctypes.POINTER(wintypes.FILETIME)] * 4
        get_times.restype = wintypes.BOOL
        created, exited, system, user = (wintypes.FILETIME() for _ in range(4))
        if not get_times(wintypes.HANDLE(int(process._handle)), ctypes.byref(created),
                         ctypes.byref(exited), ctypes.byref(system), ctypes.byref(user)):
            raise ctypes.WinError(ctypes.get_last_error())
        def seconds(value):
            return ((value.dwHighDateTime << 32) | value.dwLowDateTime) / 10_000_000
        return seconds(system) + seconds(user)
    fields = Path(f"/proc/{process.pid}/stat").read_text().rsplit(")", 1)[1].split()
    return (int(fields[11]) + int(fields[12])) / os.sysconf("SC_CLK_TCK")


class Qmp:
    def __init__(self, port, process):
        deadline = time.monotonic()+20
        while True:
            try:
                self.sock = socket.create_connection(("127.0.0.1",port),timeout=2)
                break
            except OSError:
                if process.poll() is not None or time.monotonic() > deadline:
                    detail = process.stderr.read().decode(errors="replace") if process.poll() is not None else ""
                    raise RuntimeError(f"QEMU monitor did not start: {detail}")
                time.sleep(.1)
        self.stream = self.sock.makefile("rwb")
        json.loads(self.stream.readline())
        self.call("qmp_capabilities")

    def call(self, command, **arguments):
        self.stream.write((json.dumps({"execute":command,"arguments":arguments})+"\n").encode())
        self.stream.flush()
        while True:
            message = json.loads(self.stream.readline())
            if "error" in message:
                raise RuntimeError(message["error"])
            if "return" in message:
                return message["return"]

    def key(self, *keys):
        # Give the guest time to consume key presses before releasing modifiers.
        for down, order in ((True, keys), (False, reversed(keys))):
            events = [{"type":"key", "data":{"down":down,
                       "key":{"type":"qcode", "data":key}}} for key in order]
            try:
                self.call("input-send-event", events=events)
            except RuntimeError:
                # A shutdown can stop the VM before the key release arrives.
                if not down and self.call("query-status")["status"] == "shutdown":
                    return
                raise
            if down: time.sleep(.08)
        time.sleep(.3)

    def type_text(self, text):
        punctuation = {" ": "spc", ">": ("shift", "dot"), "?": ("shift", "slash"), "|": ("shift", "backslash"),
                       ".": "dot", "/": "slash", ":": ("shift", "semicolon"),
                       "-": "minus", "_": ("shift", "minus"), "=": "equal",
                       "$": ("shift", "4"), "{": ("shift", "bracket_left"),
                       "}": ("shift", "bracket_right")}
        for char in text:
            key = punctuation.get(char, char)
            keys = key if isinstance(key, tuple) else (key,)
            self.key(*keys)
            # The guest renders each keystroke on a slow VGA adapter.
            time.sleep(.1)

    def mouse_command(self, command):
        result = self.call("human-monitor-command", **{"command-line": command})
        if "unknown command" in result.lower():
            raise RuntimeError(result)

    def move(self, dx, dy):
        while dx or dy:
            x = max(-60, min(60, dx))
            y = max(-60, min(60, dy))
            self.mouse_command(f"mouse_move {x} {y}")
            dx -= x
            dy -= y
            time.sleep(.12)

    def click(self):
        self.button(True)
        self.button(False)

    def button(self, down):
        self.mouse_command(f"mouse_button {1 if down else 0}")
        time.sleep(.3)

    def screen(self, path):
        self.call("screendump",filename=str(path))
        return path.read_bytes()


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--screenshots",type=Path)
    p.add_argument("--https",action="store_true")
    p.add_argument("--quick-https",metavar="URL",help="Test one HTTPS URL immediately after boot")
    p.add_argument("--quick-shell",action="store_true",help="Test shell commands immediately after boot")
    p.add_argument("--quick-env",action="store_true",help="Test shell environment expansion")
    p.add_argument("--quick-dirs",action="store_true",help="Test persistent directories and files")
    p.add_argument("--quick-fat",action="store_true",help="Read the FAT32 EFI partition on the hybrid image")
    p.add_argument("--quick-pci",action="store_true",help="Test PCI enumeration in the shell")
    p.add_argument("--quick-tasks",action="store_true",help="Test closing and reopening an application")
    p.add_argument("--quick-resource",action="store_true",help="Test the taskbar resource indicator")
    p.add_argument("--quick-desktop",action="store_true",help="Test desktop keyboard controls and locking")
    p.add_argument("--quick-clipboard",action="store_true",help="Test text clipboard across applications")
    p.add_argument("--quick-address",action="store_true",help="Test browser address editing")
    p.add_argument("--quick-history",action="store_true",help="Test browser navigation history with live HTTPS")
    p.add_argument("--quick-dhcp-timeout",action="store_true",help="Test DHCP failure on an isolated network")
    p.add_argument("--quick-reject",action="store_true",help="Test rejection of an untrusted TLS certificate")
    p.add_argument("--quick-power", choices=("shutdown", "reboot"), help="Test a guest power command")
    p.add_argument("--url",help="Verify a second HTTPS site using the address bar")
    p.add_argument("--tls-reject",action="store_true")
    p.add_argument("--measure-idle",action="store_true",help="Measure QEMU host CPU time for 10 seconds")
    args = p.parse_args()
    qemu = os.environ.get("QEMU") or shutil.which("qemu-system-i386")
    if not qemu:
        raise SystemExit("qemu-system-i386 is required")
    boot = ROOT/("build/ziy-hybrid.img" if args.quick_fat else "build/ziy-boot.img")
    if not boot.is_file():
        raise SystemExit("Run scripts/build.ps1 first")
    with tempfile.TemporaryDirectory(prefix="ziy-test-") as temporary:
        temp = Path(temporary)
        data = temp/"data.img"
        subprocess.run([sys.executable,str(ROOT/"scripts/init-data.py"),str(data)],check=True)
        with socket.socket() as port_sock:
            port_sock.bind(("127.0.0.1",0))
            port = port_sock.getsockname()[1]
        serial = temp/"serial.log"
        shutil.copyfile(boot,temp/"boot.img")
        network = "hubport,id=net0,hubid=0" if args.quick_dhcp_timeout else "user,id=net0"
        command = [qemu,"-machine","pc","-cpu","qemu64,+rdrand","-m","16M","-vga","std",
                   "-netdev",network,"-device","ne2k_isa,netdev=net0,iobase=0x300,irq=9",
                   "-display","none","-no-shutdown","-boot","c",
                   "-serial","file:serial.log","-qmp",f"tcp:127.0.0.1:{port},server=on,wait=off",
                   "-drive","file=boot.img,format=raw,if=ide,index=0,snapshot=on",
                   "-drive","file=data.img,format=raw,if=ide,index=1,snapshot=off"]
        process = subprocess.Popen(command,cwd=temp,stdout=subprocess.DEVNULL,stderr=subprocess.PIPE,
                                   creationflags=getattr(subprocess,"CREATE_NO_WINDOW",0))
        try:
            qmp = Qmp(port,process)
            if qmp.call("query-memory-size-summary")["base-memory"] != 16*1024*1024:
                raise RuntimeError("Guest does not have exactly 16 MiB")
            deadline = time.monotonic()+45
            while time.monotonic() < deadline:
                log = serial.read_text(errors="replace") if serial.exists() else ""
                if "ZIYOU: DESKTOP_READY" in log:
                    break
                if process.poll() is not None:
                    raise RuntimeError(process.stderr.read().decode(errors="replace"))
                time.sleep(.2)
            else:
                raise RuntimeError(f"Desktop did not boot. Serial output\n{log}")
            if args.measure_idle:
                start_cpu = process_cpu_seconds(process)
                start = time.monotonic()
                time.sleep(10)
                elapsed = time.monotonic() - start
                cpu = process_cpu_seconds(process) - start_cpu
                print(f"Idle QEMU host CPU: {100*cpu/elapsed:.2f}% of one logical core over {elapsed:.1f}s")
            shots = args.screenshots or temp
            shots.mkdir(parents=True,exist_ok=True)
            def screen(name):
                result = qmp.screen(temp/"screen.ppm")
                if args.screenshots:
                    (shots/name).write_bytes(result)
                return result
            def expect_text(x, y, text, name, timeout=12):
                # The browser is loaded sector by sector over ATA PIO. Allow
                # for slower emulators and concurrent host compilation.
                if text == "Browser":
                    timeout = max(timeout, 90)
                deadline = time.monotonic()+timeout
                while time.monotonic() < deadline:
                    shot = qmp.screen(temp/"screen.ppm")
                    if has_text(shot,x,y,text):
                        if args.screenshots:
                            (shots/name).write_bytes(shot)
                        return
                    time.sleep(.5)
                screen(name)
                raise RuntimeError(f"Did not find {text!r} at ({x}, {y}); saw {read_text(shot, x, y, min(42, (640-x)//8))!r}; browser address {read_text(shot, 180, 145, 42)!r}")
            if args.quick_address:
                qmp.key("f6")
                expect_text(170, 114, "Browser", "browser-ready.ppm")
                qmp.key("ctrl", "l")
                qmp.type_text("https://www.instagram.com/")
                deadline = time.monotonic() + 15
                while time.monotonic() < deadline:
                    shot = qmp.screen(temp / "screen.ppm")
                    if any(has_text(shot, x, 145, "https://www.instagram.com/") for x in (180, 188)):
                        print("Browser address editing passed")
                        return
                    time.sleep(.3)
                raise RuntimeError(f"Browser address editing failed: {read_text(shot, 180, 145, 42)!r}")
            if args.quick_clipboard:
                qmp.key("f6")
                expect_text(170, 114, "Browser", "browser.ppm")
                qmp.key("ctrl", "l")
                qmp.key("ctrl", "c")
                qmp.key("ctrl", "l")
                qmp.type_text("other")
                qmp.key("ctrl", "a")
                qmp.key("ctrl", "v")
                expect_text(180, 145, "https://example.com/", "browser-paste.ppm", 30)
                qmp.key("f1")
                qmp.key("n")
                qmp.type_text("clip.txt")
                qmp.key("ret")
                qmp.key("ctrl", "v")
                expect_text(110, 88, "https://example.com/", "file-paste.ppm", 30)
                qmp.key("ctrl", "a")
                qmp.key("ctrl", "x")
                qmp.key("ctrl", "v")
                expect_text(110, 88, "https://example.com/", "file-cut-paste.ppm", 30)
                qmp.key("ctrl", "s")
                expect_text(113, 100, "clip.txt", "clipboard-saved.ppm")
                print("Browser and file editor clipboard passed")
                return
            if args.quick_desktop:
                qmp.key("meta_l", "s")
                expect_text(122, 90, "System search", "search.ppm")
                qmp.type_text("clock")
                qmp.key("ret")
                expect_text(138, 69, "Clock", "search-clock.ppm")
                qmp.key("meta_l", "left")
                expect_text(8, 4, "Clock", "tiled-clock.ppm")
                qmp.key("ctrl", "meta_l", "right")
                expect_text(556, 8, "Desktop 2", "desktop-two.ppm")
                qmp.key("ctrl", "meta_l", "left")
                expect_text(556, 8, "Desktop 1", "desktop-one.ppm")
                qmp.key("meta_l", "l")
                expect_text(145, 150, "Set a desktop passphrase", "lock-setup.ppm")
                qmp.type_text("testpass")
                qmp.key("ret")
                expect_text(145, 150, "Confirm your passphrase", "lock-confirm.ppm")
                qmp.type_text("testpass")
                qmp.key("ret")
                expect_text(145, 150, "Desktop locked", "locked.ppm", 180)
                qmp.type_text("wrong")
                qmp.key("ret")
                expect_text(145, 278, "Incorrect passphrase", "wrong-passphrase.ppm", 180)
                qmp.type_text("testpass")
                qmp.key("ret")
                expect_text(8, 4, "Clock", "unlocked.ppm", 180)
                print("Desktop search, tiling, workspaces and lock passed")
                return
            if args.quick_pci:
                qmp.key("f7")
                expect_text(204, 159, "Ziyou shell. Type help for commands.", "shell.ppm")
                qmp.type_text("lspci")
                qmp.key("ret")
                deadline = time.monotonic() + 60
                while time.monotonic() < deadline:
                    shot = qmp.screen(temp / "screen.ppm")
                    if any(has_text(shot, 204, y, "00:00.0 8086:1237 class 0600") for y in range(159, 384, 16)):
                        print("PCI enumeration passed")
                        return
                    time.sleep(.5)
                raise RuntimeError(f"PCI enumeration failed: {read_text(shot, 204, 207, 40)!r}")
            if args.quick_tasks:
                qmp.key("f7")
                expect_text(204, 159, "Ziyou shell. Type help for commands.", "shell.ppm")
                qmp.key("f5")
                expect_text(176, 99, "Tasks", "tasks-ready.ppm")
                expect_text(186, 180, "shell", "tasks-shell.ppm")
                qmp.key("down")
                qmp.key("ret")
                expect_text(184, 131, "Force close this task?", "tasks-confirm.ppm")
                qmp.key("ret")
                expect_text(298, 368, "Close requested", "tasks-closed.ppm")
                qmp.key("f7")
                expect_text(204, 159, "Ziyou shell. Type help for commands.", "shell-reopened.ppm")
                print("Task force close and application reopen passed")
                return
            if args.quick_resource:
                qmp.key("f4")
                expect_text(157, 84, "Settings", "settings-ready.ppm")
                qmp.key("4")
                qmp.key("3")
                deadline = time.monotonic() + 12
                while time.monotonic() < deadline:
                    shot = qmp.screen(temp / "screen.ppm")
                    label = read_text(shot, 440, 456, 13)
                    if re.fullmatch(r"C\d{1,3}% R\d{1,3}%", label):
                        screen("resource-indicator.ppm")
                        print(f"Resource indicator passed: {label}")
                        return
                    time.sleep(.5)
                screen("resource-indicator.ppm")
                raise RuntimeError(f"Resource indicator unreadable: {label!r}")
            if args.quick_shell:
                qmp.key("f7")
                expect_text(204, 159, "Ziyou shell. Type help for commands.", "shell.ppm")
                qmp.type_text("echo hello > note")
                qmp.key("ret")
                qmp.type_text("cat note")
                qmp.key("ret")
                expect_text(204, 207, "hello", "shell-output.ppm")
                qmp.type_text("echo one | grep one")
                qmp.key("ret")
                expect_text(204, 239, "one", "shell-pipe.ppm")
                print("Shell commands, output redirection and pipes passed")
                return
            if args.quick_env:
                qmp.key("f7")
                expect_text(204, 159, "Ziyou shell. Type help for commands.", "shell.ppm")
                qmp.type_text("set name=hello")
                qmp.key("ret")
                qmp.type_text("echo $name")
                qmp.key("ret")
                expect_text(204, 207, "hello", "shell-env.ppm")
                print("Shell environment expansion passed")
                return
            if args.quick_dirs:
                qmp.key("f7")
                expect_text(204, 159, "Ziyou shell. Type help for commands.", "shell.ppm")
                for command in ("mkdir work", "cd work", "echo hello > note", "cat note"):
                    qmp.type_text(command)
                    qmp.key("ret")
                expect_text(204, 239, "hello", "directory-file.ppm")
                qmp.call("system_reset")
                deadline = time.monotonic() + 45
                while time.monotonic() < deadline:
                    if serial.read_text(errors="replace").count("ZIYOU: DESKTOP_READY") >= 2:
                        break
                    time.sleep(.2)
                else:
                    raise RuntimeError("Guest did not reboot")
                qmp.key("f7")
                expect_text(204, 159, "Ziyou shell. Type help for commands.", "shell-reopened.ppm")
                for command in ("cd work", "cat note"):
                    qmp.type_text(command)
                    qmp.key("ret")
                expect_text(204, 207, "hello", "directory-reopened.ppm")
                for command in ("cd ..", "rm work/note", "rmdir work", "mkdir work", "cd work", "pwd"):
                    qmp.type_text(command)
                    qmp.key("ret")
                expect_text(204, 319, "/data/work", "directory-removed-recreated.ppm")
                qmp.type_text("fsck")
                qmp.key("ret")
                expect_text(204, 351, "/data: 0 files, 1 directories checked", "directory-fsck.ppm")
                print("Directory creation, navigation, persistence, removal and fsck passed")
                return
            if args.quick_fat:
                qmp.key("f7")
                expect_text(204, 159, "Ziyou shell. Type help for commands.", "shell.ppm")
                qmp.type_text("ls /esp/efi/boot")
                qmp.key("ret")
                try:
                    expect_text(204, 191, "BOOTX64.EFI", "fat32-efi.ppm", 15)
                except RuntimeError:
                    shot = qmp.screen(temp / "screen.ppm")
                    print("Shell rows:", [read_text(shot, 204, y, 40) for y in range(159, 384, 16)], flush=True)
                    raise
                print("FAT32 partition discovery and directory listing passed")
                return
            if args.quick_reject:
                port = untrusted_server(temp)
                qmp.key("f6")
                expect_text(170, 114, "Browser", "browser-ready.ppm")
                qmp.key("ctrl", "l")
                qmp.type_text(f"https://10.0.2.2:{port}/")
                qmp.key("ret")
                expect_text(176, 172, "Unknown certificate issuer", "tls-rejected.ppm", 45)
                print("Untrusted TLS certificate rejected")
                return
            if args.quick_power:
                qmp.key("f7")
                expect_text(204, 159, "Ziyou shell. Type help for commands.", "shell.ppm")
                qmp.type_text(f"{args.quick_power} confirm")
                qmp.key("ret")
                deadline = time.monotonic() + 45
                while time.monotonic() < deadline:
                    log = serial.read_text(errors="replace")
                    if args.quick_power == "reboot" and log.count("ZIYOU: DESKTOP_READY") >= 2:
                        print("Guest reboot passed")
                        return
                    if args.quick_power == "shutdown" and qmp.call("query-status")["status"] == "shutdown":
                        print("Guest shutdown passed")
                        return
                    time.sleep(.3)
                raise RuntimeError(f"Guest power command failed. Serial: {log}")
            if args.quick_dhcp_timeout:
                qmp.key("f6")
                expect_text(170, 114, "Browser", "browser-ready.ppm")
                qmp.key("ret")
                expect_text(176, 172, "DHCP timed out", "dhcp-timeout.ppm", 45)
                print("Browser reports DHCP timeout without a lease")
                return
            if args.quick_history:
                qmp.key("f6")
                expect_text(170, 114, "Browser", "browser-ready.ppm")

                def address_is(address):
                    shot = qmp.screen(temp / "screen.ppm")
                    return has_text(shot, 180, 145, address) and read_text(shot, 180, 145, 40) == address

                def wait_address(address):
                    deadline = time.monotonic() + 90
                    while time.monotonic() < deadline:
                        if address_is(address):
                            return
                        time.sleep(.5)
                    raise RuntimeError(f"Browser did not navigate to {address}")

                for address in ("https://example.com/", "https://example.com/?z=2"):
                    qmp.key("ctrl", "l")
                    qmp.type_text(address)
                    qmp.key("ret")
                    wait_address(address)
                # Ctrl+L leaves focus in the address bar. Tab selects Go, then Back.
                qmp.key("tab")
                qmp.key("tab")
                qmp.key("ret")
                wait_address("https://example.com/")
                qmp.key("tab")
                qmp.key("ret")
                wait_address("https://example.com/?z=2")
                print("Browser back and forward navigation passed")
                return
            if args.quick_https:
                qmp.key("f6")
                expect_text(170, 114, "Browser", "browser-ready.ppm")
                qmp.key("ctrl", "l")
                qmp.type_text(args.quick_https)
                qmp.key("ret")
                deadline = time.monotonic() + 90
                errors = ("Certificate verification failed", "Invalid certificate format",
                          "System clock unavailable", "Certificate expired", "Certificate not valid yet",
                          "Unknown certificate issuer", "Certificate chain rejected",
                          "Certificate name mismatch", "TLS signature verification failed",
                          "Unsupported TLS signature", "TLS handshake failed", "DNS timed out", "DHCP timed out",
                          "Server returned an HTTP error", "Page exceeds 128 KiB",
                          "Invalid port", "Invalid address", "Invalid host name",
                          "TLS response interrupted", "Only HTML and plain text are displayed")
                while time.monotonic() < deadline:
                    shot = qmp.screen(temp/"screen.ppm")
                    if has_text(shot, 176, 172, "HTTPS verified"):
                        print(f"Verified HTTPS: {args.quick_https}")
                        return
                    for error in errors:
                        if has_text(shot, 176, 172, error):
                            raise RuntimeError(f"{args.quick_https}: {error}; address {read_text(shot, 180, 145, 42)!r}")
                    time.sleep(.5)
                raise RuntimeError(f"HTTPS test timed out: {read_text(shot, 176, 172, 40)!r}; address {read_text(shot, 180, 145, 42)!r}")
            screen("desktop.ppm")
            qmp.move(-280, 225)
            qmp.click()
            qmp.move(0, -150)
            qmp.click()
            expect_text(138,69,"Clock","mouse-clock.ppm")
            qmp.move(180,-240)
            qmp.button(True)
            qmp.move(30,25)
            qmp.button(False)
            expect_text(168,94,"Clock","dragged-clock.ppm")
            qmp.button(True)
            qmp.move(-30,-25)
            qmp.button(False)
            expect_text(138,69,"Clock","restored-clock.ppm")
            qmp.move(91,0)
            qmp.click()
            qmp.move(-36,390)
            qmp.click()
            expect_text(138,69,"Clock","unminimized-clock.ppm")
            windows = (("f1",100,39,"Files"), ("f2",119,54,"Calculator"),
                       ("f3",138,69,"Clock"), ("f4",157,84,"Settings"),
                       ("f5",176,99,"Tasks"), ("f6",170,114,"Browser"))
            for key,x,y,title in windows:
                qmp.key(key)
                expect_text(x,y,title,f"{key}.ppm")
            qmp.key("f2")
            before = screen("calc-before.ppm")
            for keys in (("1",),("shift","equal"),("2",),("equal",)):
                qmp.key(*keys)
            after = screen("calc-after.ppm")
            if before == after:
                raise RuntimeError("Calculator did not respond to input")
            expect_text(314,90,"3","calc-result.ppm")
            qmp.key("f1")
            qmp.key("n")
            qmp.type_text("test.txt")
            qmp.key("ret")
            qmp.type_text("hello")
            qmp.key("ctrl","s")
            expect_text(113,100,"test.txt","file-saved.ppm")
            qmp.key("ret")
            expect_text(110,88,"hello","file-opened.ppm")
            if args.https:
                qmp.key("f6")
                qmp.key("ret")
                expect_text(176,172,"HTTPS verified","https-result.ppm",90)
            if args.url:
                if not args.url.startswith("https://") or not all(c in "abcdefghijklmnopqrstuvwxyz0123456789./:-_" for c in args.url):
                    raise ValueError("Use a lowercase HTTPS URL with letters, digits, dots, slashes, colons, hyphens or underscores")
                qmp.key("f6")
                qmp.key("ctrl","l")
                qmp.type_text(args.url)
                qmp.key("ret")
                expect_text(176,172,"HTTPS verified","https-custom.ppm",90)
                expect_text(180,145,args.url[-42:],"https-custom-address.ppm",12)
            if args.tls_reject:
                port = untrusted_server(temp)
                qmp.key("f6")
                qmp.key("ctrl","l")
                qmp.type_text(f"https://10.0.2.2:{port}/")
                qmp.key("ret")
                expect_text(176,172,"Unknown certificate issuer","tls-rejected.ppm",90)
            qmp.key("f4")
            qmp.key("2")
            expect_text(357,196,"Slate","settings-saved.ppm")
            qmp.call("system_reset")
            deadline = time.monotonic()+45
            while time.monotonic() < deadline:
                log = serial.read_text(errors="replace")
                if log.count("ZIYOU: DESKTOP_READY") >= 2:
                    break
                time.sleep(.2)
            else:
                raise RuntimeError(f"Guest did not reboot. Serial output\n{log}")
            qmp.key("f1")
            expect_text(113,100,"test.txt","file-after-reboot.ppm")
            qmp.key("ret")
            expect_text(110,88,"hello","file-reopened.ppm")
            qmp.key("f4")
            expect_text(357,196,"Slate","settings-after-reboot.ppm")
            log = serial.read_text(errors="replace")
            if "ZIYOU: FREE_KIB " not in log:
                raise RuntimeError("Browser did not report free physical pages")
            print(log)
            print("16 MiB BIOS boot, six windows, calculator, file and settings persistence passed")
            if args.https:
                print("Verified public HTTPS passed")
            if args.url:
                print(f"Verified custom HTTPS passed for {args.url}")
            if args.tls_reject:
                print("Untrusted TLS certificate rejection passed")
        finally:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()
            if args.screenshots and serial.exists():
                shutil.copyfile(serial, shots / "serial.log")
            if os.environ.get("ZIYOU_TRACE_INPUT") and serial.exists():
                shutil.copyfile(serial, ROOT / "build/input-trace.log")


if __name__ == "__main__":
    main()
