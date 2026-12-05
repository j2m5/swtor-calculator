#!/usr/bin/env python3
"""Exercise the extracted release, not a build-tree binary (Python >= 3.10).

Usage: python3 native/tools/smoke-unix-package.py ARCHIVE VERSION
Linux: tar, xdotool and a running X11 display (CI: xvfb-run -a -s '-screen 0
1920x1080x24'); readelf/ldd are used when installed. macOS: native arm64 GUI
session, ditto, plutil, codesign; window enumeration needs no Accessibility or
Automation grant. No AI request is sent. Temporary profiles are always removed.
"""

from __future__ import annotations

import argparse
import ctypes
import json
import os
from pathlib import Path, PurePosixPath
import platform
import plistlib
import re
import shutil
import signal
import sqlite3
import stat
import struct
import subprocess
import sys
import tarfile
import tempfile
import time
import zipfile


class SmokeFailure(RuntimeError):
    pass


def require(condition: bool, message: str) -> None:
    if not condition:
        raise SmokeFailure(message)


def run(arguments: list[str], *, timeout: float = 30) -> str:
    result = subprocess.run(arguments, text=True, stdout=subprocess.PIPE,
                            stderr=subprocess.STDOUT, timeout=timeout, check=False)
    require(result.returncode == 0,
            f"Command failed ({result.returncode}): {arguments!r}\n{result.stdout}")
    return result.stdout.strip()


def tool(name: str) -> str:
    found = shutil.which(name)
    require(found is not None, f"Required native tool missing: {name}")
    return found


def safe_member(name: str) -> None:
    path = PurePosixPath(name)
    require(not path.is_absolute() and ".." not in path.parts and "\\" not in name,
            f"Unsafe archive member: {name!r}")
    require(not any(part.lower() == "env.example" or part.lower().endswith(".env")
                    or part.lower().startswith(".env.") for part in path.parts),
            f"Environment file in player package: {name!r}")


def extract(archive: Path, destination: Path, system: str, version: str) -> Path:
    suffix = "linux-x64.tar.gz" if system == "Linux" else "macos-arm64.zip"
    require(archive.name == f"swtor-calculator-{version}-{suffix}",
            f"Archive name must be swtor-calculator-{version}-{suffix}")
    if system == "Linux":
        with tarfile.open(archive, "r:gz") as contents:
            for entry in contents:
                safe_member(entry.name)
                require(entry.isfile() or entry.isdir(),
                        f"Unexpected archive link/special entry: {entry.name}")
        run([tool("tar"), "-xzf", str(archive), "-C", str(destination)])
        package = destination / "swtor-calculator"
        executable = package / "swtor-calculator"
        require({p.name for p in package.iterdir()} ==
                {"swtor-calculator", "README.txt"},
                "Linux package must contain only the executable and README.txt")
        with executable.open("rb") as stream:
            header = stream.read(20)
        require(header[:6] == b"\x7fELF\x02\x01" and len(header) == 20 and
                struct.unpack_from("<H", header, 18)[0] == 62,
                "Packaged executable must be a little-endian Linux x86_64 ELF")
        if shutil.which("readelf"):
            print(run(["readelf", "-h", str(executable)]), flush=True)
        if shutil.which("ldd"):
            dependencies = run(["ldd", str(executable)])
            require("not found" not in dependencies, f"Missing runtime libraries:\n{dependencies}")
            print(dependencies, flush=True)
    else:
        with zipfile.ZipFile(archive) as contents:
            for entry in contents.infolist():
                safe_member(entry.filename)
                require(not stat.S_ISLNK(entry.external_attr >> 16),
                        f"Unexpected archive symlink: {entry.filename}")
        run([tool("ditto"), "-x", "-k", str(archive), str(destination)])
        bundle = destination / "SWTOR Gear Calculator.app"
        info_file = bundle / "Contents/Info.plist"
        run([tool("plutil"), "-lint", str(info_file)])
        with info_file.open("rb") as stream:
            info = plistlib.load(stream)
        require(info.get("CFBundleExecutable") == "swtor-calculator",
                "CFBundleExecutable must point at swtor-calculator")
        require(info.get("CFBundlePackageType") == "APPL", "Bundle must declare APPL package type")
        numeric_version = re.split(r"[-+]", version, maxsplit=1)[0]
        require(info.get("CFBundleShortVersionString") == numeric_version and
                info.get("CFBundleVersion") == numeric_version and
                info.get("SWTORReleaseVersion") == version,
                f"Bundle numeric/release versions must match {version}: {info!r}")
        require(bool(info.get("CFBundleIdentifier")), "CFBundleIdentifier is missing")
        require(info.get("LSMinimumSystemVersion") == "13.0" and
                info.get("LSArchitecturePriority") == ["arm64"],
                "Bundle must declare macOS 13.0 minimum and arm64 architecture")
        icon = info.get("CFBundleIconFile")
        require(isinstance(icon, str) and PurePosixPath(icon).name == icon and
                (bundle / "Contents/Resources" / icon).is_file(),
                "Bundle icon is missing or points outside Resources")
        run([tool("codesign"), "--verify", "--deep", "--strict", "--verbose=2", str(bundle)])
        executable = bundle / "Contents/MacOS/swtor-calculator"
        with executable.open("rb") as stream:
            header = stream.read(16)
        require(len(header) == 16 and struct.unpack_from("<II", header) == (0xFEEDFACF, 0x100000C)
                and struct.unpack_from("<I", header, 12)[0] == 2,
                "Packaged executable must be an arm64 Mach-O executable")
    require(executable.is_file() and os.access(executable, os.X_OK),
            f"Package lost executable permissions: {executable}")
    return executable


def mac_windows(pid: int) -> list[tuple[int, int]]:
    """Public CoreGraphics metadata; no screen capture or input automation."""
    cf = ctypes.CDLL("/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation")
    cg = ctypes.CDLL("/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics")
    pointer = ctypes.c_void_p
    cf.CFArrayGetCount.argtypes, cf.CFArrayGetCount.restype = [pointer], ctypes.c_long
    cf.CFArrayGetValueAtIndex.argtypes = [pointer, ctypes.c_long]
    cf.CFArrayGetValueAtIndex.restype = pointer
    cf.CFDictionaryGetValue.argtypes, cf.CFDictionaryGetValue.restype = [pointer, pointer], pointer
    cf.CFStringCreateWithCString.argtypes = [pointer, ctypes.c_char_p, ctypes.c_uint32]
    cf.CFStringCreateWithCString.restype = pointer
    cf.CFNumberGetValue.argtypes = [pointer, ctypes.c_int, pointer]
    cf.CFNumberGetValue.restype = ctypes.c_bool
    cf.CFRelease.argtypes = [pointer]
    cg.CGWindowListCopyWindowInfo.argtypes = [ctypes.c_uint32, ctypes.c_uint32]
    cg.CGWindowListCopyWindowInfo.restype = pointer
    keys: dict[str, int] = {}

    def get(dictionary: int, name: str) -> int:
        if name not in keys:
            keys[name] = cf.CFStringCreateWithCString(None, name.encode(), 0x08000100)
        return cf.CFDictionaryGetValue(dictionary, keys[name])

    def number(value: int) -> float:
        result = ctypes.c_double()
        require(bool(value) and cf.CFNumberGetValue(value, 13, ctypes.byref(result)),
                "CoreGraphics returned invalid window number metadata")
        return result.value

    windows = cg.CGWindowListCopyWindowInfo(1 | 16, 0)
    require(bool(windows), "CoreGraphics could not enumerate on-screen windows; use a GUI runner")
    found = []
    try:
        for index in range(cf.CFArrayGetCount(windows)):
            window = cf.CFArrayGetValueAtIndex(windows, index)
            if number(get(window, "kCGWindowOwnerPID")) != pid:
                continue
            if number(get(window, "kCGWindowLayer")) != 0:
                continue
            bounds = get(window, "kCGWindowBounds")
            found.append((int(number(get(bounds, "Width"))), int(number(get(bounds, "Height")))))
    finally:
        cf.CFRelease(windows)
        for key in keys.values():
            cf.CFRelease(key)
    return found


def visible_window(pid: int, system: str, version: str) -> str | None:
    if system == "Darwin":
        # Hosted macOS desktops may constrain the application's nominal size.
        # Ownership, on-screen status and layer zero establish a real GUI window.
        return "macos-owned-window" if any(width >= 100 and height >= 100
                                           for width, height in mac_windows(pid)) else None
    result = subprocess.run(["xdotool", "search", "--onlyvisible", "--pid", str(pid)],
                            capture_output=True, text=True, timeout=5, check=False)
    require(result.returncode in (0, 1), f"xdotool could not query X11: {result.stderr}")
    for window in result.stdout.splitlines():
        name = run(["xdotool", "getwindowname", window], timeout=5)
        geometry = run(["xdotool", "getwindowgeometry", "--shell", window], timeout=5)
        values = dict(line.split("=", 1) for line in geometry.splitlines() if "=" in line)
        if (name == f"SWTOR Gear Calculator {version}" and
                int(values.get("WIDTH", 0)) >= 1400 and int(values.get("HEIGHT", 0)) >= 700):
            return window
    return None


def terminate(process: subprocess.Popen) -> None:
    # start_new_session makes the process group ours, including any descendants.
    try:
        os.killpg(process.pid, signal.SIGTERM)
    except ProcessLookupError:
        pass
    try:
        process.wait(timeout=5)
    except subprocess.TimeoutExpired:
        pass
    try:
        os.killpg(process.pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
    process.wait(timeout=5)


def exercise(executable: Path, root: Path, system: str, version: str) -> None:
    cwd, data, measurement = (root / name for name in ("unrelated working directory", "profile данные", "probe данные"))
    for directory in (cwd, data, measurement):
        directory.mkdir()
    environment = os.environ.copy()
    for name in list(environment):
        if name.startswith(("AI_", "ALFE_", "SWTOR_", "SLINT_", "WINIT_")):
            environment.pop(name)
    environment.update(SWTOR_DATA_DIR=str(data), SWTOR_MEASURE_DIR=str(measurement),
                       ALFE_BASE_URL="http://127.0.0.1:1/v1", ALFE_MODEL="smoke-no-live-ai",
                       ALFE_TIMEOUT_MS="1000")
    if system == "Linux":
        environment["WINIT_UNIX_BACKEND"] = "x11"
        environment["WINIT_X11_SCALE_FACTOR"] = "1"
        environment["SLINT_SCALE_FACTOR"] = "1"
    log_path = root / "application.log"
    with log_path.open("wb") as log:
        process = subprocess.Popen([str(executable)], cwd=cwd, env=environment,
                                   stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
        try:
            def wait_for(predicate, description: str):
                deadline = time.monotonic() + 60
                while time.monotonic() < deadline:
                    require(process.poll() is None,
                            f"Application exited ({process.returncode}) while waiting for {description}")
                    require(not (measurement / "error.json").exists(),
                            f"Application probe rejected a command while waiting for {description}")
                    result = predicate()
                    if result:
                        return result
                    time.sleep(0.1)
                raise SmokeFailure(f"Timed out after 60s waiting for {description}")

            def command(name: str) -> dict:
                response = measurement / ("inspect.json" if name == "inspect" else f"{name}.json")
                response.unlink(missing_ok=True)
                pending = measurement / "command.pending"
                pending.write_text(name, encoding="utf-8")
                pending.replace(measurement / "command.txt")
                wait_for(response.exists, f"{name} event-loop response")
                return json.loads(response.read_text(encoding="utf-8"))

            catalog_path = Path(__file__).resolve().parents[1] / "data" / "catalog.json"
            items = json.loads(catalog_path.read_text(encoding="utf-8"))
            shop_ids = [index for index, item in enumerate(items)
                        if not item["name"].startswith("Rakata ")]
            ready = command("ready")
            require(ready.get("phase") == "ready" and ready.get("occupied") == 0 and
                    ready.get("bag_slots") == 108 and ready.get("catalog_count") == len(shop_ids),
                    f"Invalid initial displayed models: {ready!r}")
            window = wait_for(lambda: visible_window(process.pid, system, version),
                              "visible native application window")
            purchase = command("purchase")
            require(purchase.get("phase") == "purchase" and purchase.get("occupied") == 1 and
                    purchase.get("bag_slots") == 108 and
                    purchase.get("catalog_count") == ready["catalog_count"],
                    f"Purchase did not update displayed inventory: {purchase!r}")
            inspected = command("inspect")
            require(inspected.get("bag_catalog_ids") == [shop_ids[0]] + [-1] * 107,
                    "Inspection did not show the purchased item in inventory slot zero")
            require(inspected.get("visible_catalog_ids") == shop_ids,
                    "Inspection did not show the active shop items in catalog order")
            require(inspected.get("gear_catalog_ids") == [-1] * 14,
                    "Fresh profile unexpectedly contains equipped items")
            pages = inspected.get("pages", {})
            require(pages.get("update", {}).get("current_version") == version,
                    f"Runtime application version differs from {version}: {pages.get('update')!r}")
            require(pages.get("alfe", {}).get("pending") is False,
                    "AI unexpectedly has a pending turn on a fresh package launch")
            if system == "Linux":
                # Storage is lazy: exercise ordinary navigation before asserting
                # SQLite initialization. Coordinates are logical pixels at scale 1.
                run(["xdotool", "mousemove", "--sync", "--window", window,
                     "850", "54", "click", "1"], timeout=10)
                wait_for(lambda: command("inspect").get("pages", {}).get("active_page") == "Builds",
                         "Builds page after the native navigation click")
                database = data / "builds.sqlite3"
                require(database.is_file(), f"Isolated SQLite database was not initialized: {database}")
                with sqlite3.connect(database.as_uri() + "?mode=ro", uri=True, timeout=5) as connection:
                    require(connection.execute("PRAGMA quick_check").fetchall() == [("ok",)],
                            "Initialized SQLite database failed quick_check")
                    tables = {row[0] for row in connection.execute("SELECT name FROM sqlite_master WHERE type='table'")}
                    require({"builds", "alfe_chats", "alfe_turns"} <= tables,
                            f"Missing initialized storage tables: {tables!r}")
                    require(connection.execute("SELECT count(*) FROM builds").fetchone() == (0,),
                            "Fresh isolated profile unexpectedly has saved builds")
                persistence = "native Builds navigation and SQLite"
            else:
                persistence = "SQLite not exercised (lazy initialization; covered by Rust persistence tests)"
            require(process.poll() is None, "Application exited after inspection")
            print(f"PASS: {system} package {version}; visible owned window, event loop, "
                  f"{ready['catalog_count']} catalog items, purchase, version; {persistence}", flush=True)
        except BaseException:
            print("Application output:\n" + log_path.read_text(encoding="utf-8", errors="replace"),
                  file=sys.stderr, flush=True)
            raise
        finally:
            terminate(process)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path)
    parser.add_argument("version")
    arguments = parser.parse_args()
    def interrupted(signum, _frame):
        raise SystemExit(128 + signum)
    for signum in (signal.SIGTERM, getattr(signal, "SIGHUP", signal.SIGTERM)):
        signal.signal(signum, interrupted)
    require(bool(re.fullmatch(r"[0-9][0-9A-Za-z.+-]*", arguments.version)), "Invalid release version")
    system = platform.system()
    require(system in ("Linux", "Darwin"), "Run this smoke test natively on Linux x64 or macOS arm64")
    require(platform.machine().lower() in ({"x86_64", "amd64"} if system == "Linux" else {"arm64", "aarch64"}),
            f"Unsupported {system} runner architecture: {platform.machine()}")
    archive = arguments.archive.resolve()
    require(archive.is_file(), f"Distribution archive is missing: {archive}")
    if system == "Linux":
        tool("xdotool")
        require(bool(os.environ.get("DISPLAY")), "X11 DISPLAY is absent; run with xvfb-run -a -s '-screen 0 1920x1080x24'")
    with tempfile.TemporaryDirectory(prefix="swtor package тест ") as temporary:
        root = Path(temporary)
        destination = root / "extracted release"
        destination.mkdir()
        executable = extract(archive, destination, system, arguments.version)
        exercise(executable, root, system, arguments.version)


if __name__ == "__main__":
    try:
        main()
    except (SmokeFailure, OSError, ValueError, sqlite3.Error, subprocess.SubprocessError,
            tarfile.TarError, zipfile.BadZipFile, plistlib.InvalidFileException) as error:
        print(f"PACKAGE SMOKE FAILED: {error}", file=sys.stderr)
        sys.exit(1)
