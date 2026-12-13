#!/usr/bin/env python3
"""Write the download section of the wiki's home page (wiki.yml runs this).

    scripts/wiki-downloads.py <published wiki dir>

Each app workflow releases only when its own code changed, so GitHub's "latest release" may
hold the Android APK but no desktop app, or the other way round. This finds, per app, the newest
published release that has its file, replaces the block between the markers in Home.md with a
table of direct links, and writes a QR code for the APK to images/. Needs `segno`
(pip install segno), GITHUB_REPOSITORY and, for API rate limits, GH_TOKEN.
"""

import json
import os
import re
import sys
import urllib.request
from datetime import datetime
from pathlib import Path

import segno

START = "<!-- downloads:start -->"
END = "<!-- downloads:end -->"
APPS = {
    "macos": re.compile(r"^rainshadow-(\d+\.\d+\.\d+)-macos-universal\.dmg$"),
    "windows-exe": re.compile(r"^rainshadow-(\d+\.\d+\.\d+)-windows-x86_64-setup\.exe$"),
    "windows-msi": re.compile(r"^rainshadow-(\d+\.\d+\.\d+)-windows-x86_64\.msi$"),
    "android": re.compile(r"^rainshadow-(\d+\.\d+\.\d+)-android\.apk$"),
    # The desktop app (desktop.yml); the tarballs below are the terminal client and server
    # (linux.yml). Anchored at both ends, so the two never match each other's files.
    "linux-appimage": re.compile(r"^rainshadow-(\d+\.\d+\.\d+)-linux-x86_64\.AppImage$"),
    "linux-deb": re.compile(r"^rainshadow-(\d+\.\d+\.\d+)-linux-amd64\.deb$"),
    "linux-x86_64": re.compile(r"^rainshadow-(\d+\.\d+\.\d+)-linux-x86_64\.tar\.gz$"),
    "linux-aarch64": re.compile(r"^rainshadow-(\d+\.\d+\.\d+)-linux-aarch64\.tar\.gz$"),
}
QR_FILE = "images/android-download.png"


def releases(repo: str, token: str) -> list:
    out = []
    for page in range(1, 4):
        req = urllib.request.Request(
            f"https://api.github.com/repos/{repo}/releases?per_page=100&page={page}",
            headers={"Accept": "application/vnd.github+json"}
            | ({"Authorization": f"Bearer {token}"} if token else {}),
        )
        with urllib.request.urlopen(req, timeout=30) as r:
            batch = json.load(r)
        out += batch
        if len(batch) < 100:
            break
    return [r for r in out if not r["draft"] and not r["prerelease"] and r.get("published_at")]


def newest(rels: list, pattern: re.Pattern):
    """The newest release with a file matching `pattern`: (version, url, file name, date)."""
    for rel in sorted(rels, key=lambda r: r["published_at"], reverse=True):
        for a in rel["assets"]:
            m = pattern.match(a["name"])
            if m:
                day = datetime.fromisoformat(rel["published_at"].replace("Z", "+00:00"))
                return m.group(1), a["browser_download_url"], a["name"], day
    return None


def when(day: datetime) -> str:
    return f"{day.strftime('%B')} {day.day}, {day.year}"


def section(found: dict) -> str:
    rows = []
    mac = found.get("macos")
    if mac:
        v, url, name, day = mac
        rows.append(f"| macOS 13 or later, Apple silicon and Intel | {v}, released {when(day)} | [{name}]({url}) |")
    # One row for Windows with both installers, each from the newest release that has it
    # (desktop.yml publishes them together, so normally the same release).
    win = [(label, found[key]) for key, label in (("windows-exe", "installer (.exe)"), ("windows-msi", ".msi")) if key in found]
    if win:
        v, _url, _name, day = win[0][1]
        links = ", ".join(f"[{label}]({url})" for label, (_v, url, _name, _day) in win)
        rows.append(f"| Windows 10 or later, 64-bit | {v}, released {when(day)} | {links} |")
    # One row for the Linux desktop app with both packages, as for Windows.
    lin = [(label, found[key]) for key, label in (("linux-appimage", "AppImage"), ("linux-deb", ".deb")) if key in found]
    if lin:
        v, _url, _name, day = lin[0][1]
        links = ", ".join(f"[{label}]({url})" for label, (_v, url, _name, _day) in lin)
        rows.append(f"| Linux desktop, x86_64 | {v}, released {when(day)} | {links} |")
    android = found.get("android")
    if android:
        v, url, name, day = android
        rows.append(f"| Android 7.0 or later, phones and tablets | {v}, released {when(day)} | [{name}]({url}) |")
    # One row for both Linux tarballs (terminal client and server), each from the newest
    # release that has it.
    linux = [(arch, found[f"linux-{arch}"]) for arch in ("x86_64", "aarch64") if f"linux-{arch}" in found]
    if linux:
        v, _url, _name, day = linux[0][1]
        links = ", ".join(f"[{arch}]({url})" for arch, (_v, url, _name, _day) in linux)
        rows.append(f"| Linux, terminal client and server | {v}, released {when(day)} | {links} |")
    rows.append(
        "| Terminal client (macOS and Linux) | Homebrew | "
        "`brew tap vfilby/rainshadow https://github.com/vfilby/rainshadow.git && brew install rainshadow` |"
    )
    rows.append("| iOS 17 or later | Not published | [Build from source](Build-from-source) |")
    lines = [
        "## Download the apps",
        "",
        "| Platform | Latest version | Download |",
        "|---|---|---|",
        *rows,
        "",
    ]
    if android:
        lines += [
            "To install the Android app on a phone or tablet, scan this code with its camera:",
            "",
            f'<img src="{QR_FILE}" width="180" alt="QR code that downloads the latest Android app">',
            "",
        ]
    lines += [
        "Before you install, see [Getting started](Getting-started#install-a-client): the macOS "
        "and Windows apps need one extra step on first launch, and you can check the Android app's signature. "
        "Every release is listed on the [releases page](https://github.com/vfilby/rainshadow/releases).",
    ]
    return "\n".join(lines)


def main() -> None:
    wiki = Path(sys.argv[1])
    rels = releases(os.environ["GITHUB_REPOSITORY"], os.environ.get("GH_TOKEN", ""))
    found = {app: hit for app, pat in APPS.items() if (hit := newest(rels, pat))}

    if "android" in found:
        (wiki / "images").mkdir(exist_ok=True)
        segno.make(found["android"][1], error="m").save(wiki / QR_FILE, scale=6, border=4)

    home = wiki / "Home.md"
    text = home.read_text()
    if START not in text or END not in text:
        sys.exit(f"{home} has no {START} … {END} block")
    head, rest = text.split(START, 1)
    _, tail = rest.split(END, 1)
    home.write_text(f"{head}{START}\n{section(found)}\n{END}{tail}")
    for app, (v, url, *_rest) in found.items():
        print(f"{app}: {v} {url}")


if __name__ == "__main__":
    main()
