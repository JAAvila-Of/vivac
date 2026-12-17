#!/usr/bin/env python3
"""Install vivac the way the README tells a person to, and check it runs.

    python3 tools/readme-install.py --system linux --target x86_64-unknown-linux-musl \
        --from file:///path/to/archives

The steps a person follows are the block under the README's summary for their
system, so that block is what runs here: read out of README.md, not copied
into this file, because a copy can keep working while the page is broken.
Two things in it change. `target=` names the archive this runner can start,
and `url=` names where the archives are: a folder of the ones just built,
before the upload, or the release that now holds them. On Windows
the README says to download the archive by hand, so this puts it in the
folder first, which is what that step leaves behind.

A folder of archives just built has no `SHA256SUMS` yet, since the job that
publishes them writes it, so this writes one in the same form `sha256sum`
prints. The README's own check then reads it.

It then starts the installed binary from where the README put it and
compares what `--version` prints with the version in `Cargo.toml`, which on a
release is the one being released. On Windows it also reads the user's `Path`
back, since a new terminal is how the README says to see it.
"""

import argparse
import hashlib
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile
import urllib.request

ROOT = pathlib.Path(__file__).resolve().parent.parent
SUMMARY = {"linux": "Linux", "macos": "macOS", "windows": "Windows"}


def block(readme: str, system: str) -> str:
    """The first fenced block after the summary of one system."""
    marker = f"<summary><b>{SUMMARY[system]}</b>"
    start = readme.find(marker)
    if start < 0:
        sys.exit(f"README.md has no `{marker}`: the install steps moved")
    end = readme.find("</details>", start)
    found = re.search(r"^```[a-z]*\n(.*?)^```", readme[start:end], re.S | re.M)
    if not found:
        sys.exit(f"README.md has no block under `{marker}`")
    return found.group(1)


def replace_line(text: str, name: str, value: str) -> str:
    """Set `name=` to `value`, and fail if the README stopped having it."""
    pattern = re.compile(rf"^{name}=.*$", re.M)
    if len(pattern.findall(text)) != 1:
        sys.exit(f"the README block no longer has one `{name}=` line:\n{text}")
    return pattern.sub(lambda _: f"{name}={value}", text)


def version() -> str:
    found = re.search(
        r'^\[package\]\n(?:.*\n)*?version = "([^"]+)"',
        (ROOT / "Cargo.toml").read_text(encoding="utf-8"),
        re.M,
    )
    if not found:
        sys.exit("Cargo.toml has no package version")
    return found.group(1)


def write_sums(folder: pathlib.Path) -> None:
    """`SHA256SUMS` for a folder of archives, as the upload job writes it."""
    lines = []
    for archive in sorted(folder.glob("vivac-*")):
        digest = hashlib.sha256(archive.read_bytes()).hexdigest()
        lines.append(f"{digest}  {archive.name}\n")
    if not lines:
        sys.exit(f"no archive in {folder}")
    (folder / "SHA256SUMS").write_text("".join(lines), encoding="utf-8", newline="\n")


def fetch(source: str, name: str, into: pathlib.Path) -> None:
    """Put one release file in a folder, from a folder or a URL."""
    if source.startswith("file://"):
        shutil.copy(pathlib.Path(source[len("file://"):]) / name, into / name)
    else:
        with urllib.request.urlopen(f"{source}/{name}") as r:
            (into / name).write_bytes(r.read())


def run_shell(text: str, home: pathlib.Path, work: pathlib.Path) -> pathlib.Path:
    env = dict(os.environ, HOME=str(home))
    subprocess.run(["bash", "-euo", "pipefail", "-c", text], cwd=work, env=env, check=True)
    return home / ".local" / "bin" / "vivac"


def run_powershell(text: str, work: pathlib.Path) -> pathlib.Path:
    script = work / "install.ps1"
    script.write_text("$ErrorActionPreference = 'Stop'\n" + text, encoding="utf-8")
    subprocess.run(
        ["pwsh", "-NoProfile", "-NonInteractive", "-File", str(script)], cwd=work, check=True
    )
    folder = pathlib.Path(os.environ["LOCALAPPDATA"]) / "Programs" / "vivac"
    user_path = subprocess.run(
        [
            "pwsh",
            "-NoProfile",
            "-Command",
            '[Environment]::GetEnvironmentVariable("Path", "User")',
        ],
        capture_output=True,
        text=True,
        check=True,
    ).stdout
    if str(folder).lower() not in [p.strip().lower() for p in user_path.split(";")]:
        sys.exit(f"the user's Path does not name {folder}:\n{user_path}")
    return folder / "vivac.exe"


def main() -> None:
    a = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    a.add_argument("--system", required=True, choices=sorted(SUMMARY))
    a.add_argument("--target", required=True)
    a.add_argument("--from", dest="source", required=True)
    args = a.parse_args()
    # The Windows steps install for the user and add to the user's `Path`,
    # with no folder of their own to point elsewhere, so on a person's machine
    # they would replace the vivac in use.
    if args.system == "windows" and os.environ.get("GITHUB_ACTIONS") != "true":
        sys.exit("the Windows steps install for this user; run them on a CI runner only")
    if args.source.startswith("file://"):
        folder = pathlib.Path(args.source[len("file://"):])
        if not (folder / "SHA256SUMS").exists():
            write_sums(folder)

    text = block((ROOT / "README.md").read_text(encoding="utf-8"), args.system)
    work = pathlib.Path(tempfile.mkdtemp(prefix="readme-install-"))
    try:
        check(args, text, work)
    finally:
        shutil.rmtree(work, ignore_errors=True)


def check(args: argparse.Namespace, text: str, work: pathlib.Path) -> None:
    if args.system == "windows":
        for name in (f"vivac-{args.target}.zip", "SHA256SUMS"):
            fetch(args.source, name, work)
        exe = run_powershell(text, work)
    else:
        text = replace_line(text, "target", args.target)
        text = replace_line(text, "url", args.source)
        home = work / "home"
        home.mkdir()
        exe = run_shell(text, home, work)

    printed = subprocess.run([str(exe), "--version"], capture_output=True, text=True, check=True)
    want = f"vivac {version()}"
    if printed.stdout.strip() != want:
        sys.exit(f"{exe} --version printed {printed.stdout.strip()!r}, not {want!r}")
    print(f"{args.system} {args.target}: the README installs {want}")


if __name__ == "__main__":
    main()
