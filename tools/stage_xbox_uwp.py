#!/usr/bin/env python3
"""Stage a private Xbox AppX from a UWP executable and locally prepared game data."""

import argparse
import json
import os
from pathlib import Path
import shutil
import struct
import subprocess
from tempfile import TemporaryDirectory

from check_pe_arch import MACHINES, pe_machine


ROOT = Path(__file__).resolve().parents[1]
TEMPLATE = ROOT / "packaging" / "windows" / "uwp"
LOCAL = ROOT / ".local"
APPCONTAINER = 0x1000


def check_executable(path):
    data = path.read_bytes()
    if pe_machine(data) != MACHINES["x64"]:
        raise ValueError(f"{path}: expected an x64 executable")
    optional = struct.unpack_from("<I", data, 0x3C)[0] + 24
    size = struct.unpack_from("<H", data, optional - 4)[0]
    if size < 72 or len(data) < optional + size:
        raise ValueError(f"{path}: missing PE optional header")
    magic = struct.unpack_from("<H", data, optional)[0]
    flags = struct.unpack_from("<H", data, optional + 70)[0]
    if magic != 0x20B or not flags & APPCONTAINER:
        raise ValueError(f"{path}: expected PE32+ linked with /APPCONTAINER")


def stage(exe, resources, output):
    version = json.loads((ROOT / "research-lock.json").read_text(encoding="utf-8"))[
        "minecraft"
    ]["version"]
    manifest = json.loads((resources / "horizon-resources.json").read_text(encoding="utf-8"))
    if not isinstance(manifest, dict) or manifest.get("minecraft") != version:
        raise ValueError(f"{resources}: expected prepared resources for Minecraft {version}")
    check_executable(exe)

    # Keep private staging output under the repository's ignored .local directory.
    LOCAL.mkdir(exist_ok=True)
    if LOCAL.is_symlink():
        raise ValueError(f"{LOCAL}: expected a real directory")
    output = output.resolve()
    if not output.is_relative_to(LOCAL) or output == LOCAL:
        raise ValueError(f"{output}: output must be a new directory below {LOCAL}")
    if output.exists() or output.is_relative_to(resources.resolve()):
        raise ValueError(f"{output}: choose a fresh directory outside the resource tree")

    output.parent.mkdir(parents=True, exist_ok=True)
    with TemporaryDirectory(prefix="xbox-stage-", dir=output.parent) as temporary:
        package = Path(temporary) / "package"
        shutil.copytree(TEMPLATE, package)
        shutil.copy2(exe, package / "horizon-client.exe")
        shutil.copytree(resources, package / "resources" / version)
        package.rename(output)
    return output


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--exe", type=Path)
    mode.add_argument("--validate-package", type=Path, metavar="APPX")
    parser.add_argument("--resources", type=Path)
    parser.add_argument("--output", type=Path)
    parser.add_argument("--appcert", type=Path, help="Path to the Windows SDK's appcert.exe")
    parser.add_argument("--report", type=Path, help="Report path for package validation")
    args = parser.parse_args()
    if args.validate_package:
        if args.resources or args.output or not args.report:
            parser.error("--validate-package requires --report and takes no staging options")
        try:
            validate_package(args.validate_package, args.report, args.appcert)
        except (OSError, ValueError, subprocess.CalledProcessError) as error:
            parser.exit(1, f"{error}\n")
        return
    if not args.resources or args.report or args.appcert:
        parser.error("--exe requires --resources and takes no package validation options")
    try:
        output = stage(args.exe, args.resources, args.output or LOCAL / "xbox-stage")
    except (OSError, ValueError, struct.error) as error:
        parser.exit(1, f"{error}\n")
    print(output)


def validate_package(package, report, appcert):
    if not package.is_file() or package.suffix.lower() not in {".appx", ".msix"}:
        raise ValueError(f"{package}: expected an existing .appx or .msix package")
    if report.exists():
        raise ValueError(f"{report}: choose a fresh report path")
    if appcert is None:
        appcert = shutil.which("appcert.exe")
    if appcert is None and os.environ.get("ProgramFiles(x86)"):
        candidate = Path(os.environ["ProgramFiles(x86)"]) / "Windows Kits/10/App Certification Kit/appcert.exe"
        if candidate.is_file():
            appcert = candidate
    if appcert is None:
        raise ValueError("Windows App Certification Kit unavailable. Supply --appcert.")
    subprocess.run(
        [str(appcert), "test", "-appxpackagepath", str(package.resolve()),
         "-reportoutputpath", str(report.resolve())],
        check=True,
    )
    if not report.is_file():
        raise ValueError(f"Windows App Certification Kit did not write {report}")
    print(f"Windows App Certification Kit report: {report}")


if __name__ == "__main__":
    main()
