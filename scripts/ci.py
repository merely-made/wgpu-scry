import json
import os
from pathlib import Path
import re
import subprocess
import sys


CRATES_IO = "registry+https://github.com/rust-lang/crates.io-index"


def cargo(*args, capture=False):
    command = ["cargo", *args]
    print("+", *command, flush=True)
    return subprocess.run(
        command, check=True, stdout=subprocess.PIPE if capture else None,
        text=True, encoding="utf-8",
    ).stdout


def graph(*selection, major="30"):
    tree = cargo("tree", *selection, "--prefix", "none", "--edges", "normal,build",
                 "--format", "{p}", capture=True)
    majors = set(re.findall(r"^wgpu v(\d+)\.", tree, re.MULTILINE))
    if majors != {major}:
        sys.exit(f"{selection}: expected just wgpu {major}, found {sorted(majors)}")


def main():
    os.chdir(os.environ.get("WGPU_FLEET_CHECKOUT", Path(__file__).resolve().parents[1]))
    metadata = json.loads(cargo("metadata", "--no-deps", "--format-version", "1", capture=True))
    members = {Path(p["manifest_path"]).parent.resolve() for p in metadata["packages"]}
    for package in metadata["packages"]:
        for dependency in package["dependencies"]:
            name = f"{package['name']} -> {dependency['name']}"
            if dependency.get("path") and Path(dependency["path"]).resolve() not in members:
                sys.exit(f"{name}: path dependency outside this workspace")
            if dependency["source"] not in (None, CRATES_IO) or dependency.get("registry") is not None:
                sys.exit(f"{name}: not a crates.io dependency")
            if ">=" in dependency["req"] and "<" not in dependency["req"]:
                sys.exit(f"{name}: missing upper bound in {dependency['req']}")
    resolved = json.loads(cargo("metadata", "--format-version", "1", capture=True))
    for package in resolved["packages"]:
        if package["id"] not in resolved["workspace_members"] and package["source"] != CRATES_IO:
            sys.exit(f"{package['id']}: resolved outside crates.io")
    library = next(p for p in metadata["packages"] if p["name"] == "scrying")
    for feature in sorted(library["features"]):
        match = re.fullmatch(r"wgpu-(\d+)", feature)
        if match:
            row = ["-p", library["name"], "--no-default-features", "--features", feature]
            graph(*row, major=match[1])
            cargo("check", *row)
    demos = {
        "win32": ["demo-win"],
        "darwin": ["demo-mac"],
        "linux": ["demo-linux", "demo-linux6", "demo-wpe"],
    }[sys.platform]
    cargo("test", "-p", "scrying", "--lib")
    for demo in ["demo-scrying-winit", *demos]:
        graph("-p", demo)
        cargo("build", "-p", demo)


if __name__ == "__main__":
    main()
