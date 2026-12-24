#!/usr/bin/env python3
"""Lists what the Windows build has from others: the crates with their licenses, for Settings'
About page, and the copyright and license of each work, for the notices the releases carry.

Run from the repository root after `Cargo.lock`, `about.toml` or a file in `licenses/` changes:

    python3 .github/scripts/third-party.py

It asks `cargo tree` for the crates the Windows build links (normal dependencies, directly or
through others, with the features that build resolves; proc-macros run only while compiling) and
writes two files:

- `assets/third-party.tsv`: one line per package in `Cargo.lock` (Infodock itself left out),
  sorted by name and version, with its license when the Windows build links it and `-` when it is
  only a build, dev, proc-macro or other-platform dependency. The About page shows the first kind.
- `THIRD-PARTY-NOTICES.txt`: the works that are not crates (`OTHER_WORKS`), then the license texts
  of the crates the Windows build links, each once, with the crates under it. The texts come from
  cargo-about, set up in `about.toml`, which needs the network for crates published without their
  license. It resolves more crates than the build links, so its list is cut to `cargo tree`'s. A
  crate fails the script when it does not find the crate's own text of each license it is used
  under.

`settings::about::tests` checks that the first file lists exactly the packages in `Cargo.lock`
and the second exactly the crates of the Windows build, so they fail until this script is run
again. CI runs it with `--check`, which writes nothing and fails when either file is not what it
would write.
"""

import argparse
import difflib
import json
import re
import subprocess
import sys
import tempfile
from pathlib import Path

TARGET = "x86_64-pc-windows-msvc"
LIST = Path("assets/third-party.tsv")
LIST_HEADER = "# name\tversion\tlicense (- = not in the Windows build); written by .github/scripts/third-party.py\n"
NOTICES = Path("THIRD-PARTY-NOTICES.txt")
NOTICES_HEADER = """\
Third-party notices for Infodock
================================

Infodock for Windows, infodock.exe and its installer, includes the works of
others listed here, each with its copyright and license: first the artwork, the
runtime libraries and the installer's parts, then the Rust crates, by license.

Infodock itself is under the MIT License:
https://github.com/jurakovic/infodock/blob/master/LICENSE

(Written by .github/scripts/third-party.py.)
"""
# The version CI installs too (ci.yml): another one may word or order its output differently.
CARGO_ABOUT = "0.9.3"
# Slint's license, by which `about.toml` accepts it. cargo-about 0.9.3 leaves out the texts of
# licenses that are not on SPDX's list, so this one is read from the crate.
SLINT = "LicenseRef-Slint-Royalty-free-2.0"
SLINT_NAME = "Slint Royalty-free Desktop, Mobile, and Web Applications License 2.0"
SLINT_WIDGETS = (
    "Also the widgets of Slint's Fluent style, compiled into the Settings window, and"
    " ui/dropdown.slint, adapted from them"
)
# As Slint's sources have it: its license names no copyright holder, and the MIT text of its
# crates vtable and const-field-offset has SPDX's placeholder there.
SLINT_COPYRIGHT = "Copyright © SixtyFPS GmbH <info@slint.dev>"
PLACEHOLDER = "Copyright (c) <year> <copyright holders>"
ADDRESS = re.compile(r"<[^>]*>|\S+@\S+\.\S+")
# What the Windows build has besides crates: the work, its license, and the file with its texts.
# NSIS, its plug-ins and the installer's script are those of the cargo-packager version that CI
# and the Publish workflow pin.
OTHER_WORKS = [
    (
        "Fluent UI System Icons: the icons of the Settings window's navigation and of Slint's"
        " Fluent widgets",
        "MIT License",
        "ui/icons/LICENSE-fluentui-system-icons.txt",
    ),
    (
        "Roboto Mono: the letters of the app icon and the logo, as outlines",
        "Apache License 2.0",
        "licenses/roboto-mono.txt",
    ),
    (
        "The Rust standard library, with the libraries it is built from",
        "MIT License",
        "licenses/rust.txt",
    ),
    (
        "The Microsoft C runtime",
        "Microsoft Visual Studio license terms",
        "licenses/microsoft-c-runtime.txt",
    ),
    (
        "cargo-packager: the script the installer and the uninstaller are made from",
        "MIT License",
        "licenses/cargo-packager.txt",
    ),
    (
        "NSIS 3.09: the program that runs the installer and the uninstaller, with the plug-ins"
        " that come with it",
        "zlib/libpng license; its LZMA module: Common Public License 1.0",
        "licenses/nsis.txt",
    ),
    (
        "nsis-tauri-utils 0.2.1: an NSIS plug-in of the installer and the uninstaller",
        "MIT License",
        "licenses/nsis-tauri-utils.txt",
    ),
    (
        "NSIS-ApplicationID: an NSIS plug-in of the installer",
        "No license stated",
        "licenses/nsis-applicationid.txt",
    ),
]


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument(
        "--check", action="store_true", help="fail when a file is out of date, and write nothing"
    )
    check = parser.parse_args().check
    try:
        licenses = linked_crates()
        files = {LIST: crate_list(licenses), NOTICES: notices(set(licenses))}
    except Problem as problem:
        print(problem, file=sys.stderr)
        return 1
    stale = False
    for path, text in files.items():
        if not check:
            path.write_text(text, encoding="utf-8", newline="\n")
            print(f"{path}: {len(licenses)} crates in the Windows build")
            continue
        old = path.read_text(encoding="utf-8") if path.exists() else ""
        if old != text:
            stale = True
            print(f"{path} is out of date: run python3 .github/scripts/third-party.py")
            diff = difflib.unified_diff(
                old.splitlines(), text.splitlines(), "committed", "current", lineterm="", n=1
            )
            print("\n".join(list(diff)[:100]))
    return 1 if stale else 0


class Problem(Exception):
    """What keeps the files from being written, as the message to show."""


def linked_crates() -> dict:
    """The crates the Windows build links: (name, version) to license."""
    tree = subprocess.run(
        [
            # CI asks cargo for color, which marks a crate listed before with it.
            "cargo", "tree", "--color", "never", "--locked", "--target", TARGET,
            "--edges", "normal,no-proc-macro", "--prefix", "none", "--format", "{p}\t{l}",
        ],
        check=True,
        capture_output=True,
        text=True,
    ).stdout
    licenses = {}
    for line in tree.splitlines():
        package, _, license = line.partition("\t")
        # `name v1.2.3`, then ` (*)` for one listed before, or the path of a local package.
        name, version = package.split(" ")[:2]
        if name == "infodock" or not version.startswith("v"):
            continue
        license = license.removesuffix(" (*)").strip()
        licenses[(name, version[1:])] = license or "see its license file"
    return licenses


def crate_list(licenses: dict) -> str:
    """The text of `assets/third-party.tsv`."""
    # Every package in the lock file, also those the Windows build does not link.
    lock = Path("Cargo.lock").read_text(encoding="utf-8")
    locked = set()
    for block in lock.split("[[package]]")[1:]:
        fields = dict(
            line.split(" = ", 1) for line in block.strip().splitlines() if " = " in line
        )
        name, version = fields["name"].strip('"'), fields["version"].strip('"')
        if name != "infodock":
            locked.add((name, version))

    missing = set(licenses) - locked
    if missing:
        raise Problem(f"not in Cargo.lock: {sorted(missing)}")
    return LIST_HEADER + "".join(
        f"{name}\t{version}\t{licenses.get((name, version), '-')}\n"
        for name, version in sorted(locked, key=crate_key)
    )


def notices(linked: set) -> str:
    """The text of `THIRD-PARTY-NOTICES.txt`."""
    parts = [NOTICES_HEADER]
    for work, license, file in OTHER_WORKS:
        parts.append(entry([work, license], Path(file).read_text(encoding="utf-8")))
    for license, text, crates, note in crate_texts(linked):
        lines = [license] + [f"- {line}" for line in crates] + ([note] if note else [])
        parts.append(entry(lines, text))
    return "\n".join(parts)


def entry(title: list, text: str) -> str:
    """One work or license: its title between two rules, then its text."""
    return "\n".join(["=" * 80, *title, "-" * 80, "", tidy(text), ""])


def tidy(text: str) -> str:
    """`text` with Unix line ends, without spaces at the ends of lines or blank lines around it."""
    return "\n".join(line.rstrip() for line in text.splitlines()).strip("\n")


def crate_texts(linked: set) -> list:
    """The license texts of the `linked` crates: each license's name, its text, its crates as
    `name version, by its authors`, and a note under them, sorted by license and crate."""
    about = cargo_about()
    # By license name and the text's words: some copies differ only in how their lines wrap.
    texts = {}
    # The licenses each crate is used under, and those of them a text was found for.
    used = {crate: set() for crate in linked}
    found = {crate: set() for crate in linked}

    def add(license, text, package):
        key = (license, " ".join(text.split()))
        crate = (package["name"], package["version"])
        texts.setdefault(key, (text, {}))[1][crate] = package["authors"]
        found[crate].add(license)

    for license in about["licenses"]:
        # No path: SPDX's own text, for a crate without one that cargo-about knows. It also takes
        # short source files whose license header is most of the file.
        path = license["source_path"]
        own = path is not None and not path.endswith(".rs")
        for use in license["used_by"]:
            package, text = use["crate"], license["text"]
            crate = (package["name"], package["version"])
            if crate not in linked:
                continue
            used[crate].add(license["name"])
            if package["repository"] == "https://github.com/slint-ui/slint":
                text = text.replace(PLACEHOLDER, SLINT_COPYRIGHT)
            if own and PLACEHOLDER not in text:
                add(license["name"], text, package)
    for crate in about["crates"]:
        package = crate["package"]
        if (package["name"], package["version"]) in linked and SLINT in crate["license"]:
            file = Path(package["manifest_path"]).parent / "LICENSES" / f"{SLINT}.md"
            text = f"{SLINT_COPYRIGHT}\n\n{file.read_text(encoding='utf-8')}"
            add(SLINT_NAME, text, package)
    without = [crate for crate in linked if not found[crate] or used[crate] - found[crate]]
    if without:
        names = ", ".join(f"{name} {version}" for name, version in sorted(without))
        raise Problem(f"no license text found for {names}: say in about.toml where it is")

    result = []
    for (license, _), (text, crates) in texts.items():
        lines = []
        for name, version in sorted(crates, key=crate_key):
            # `Name <address>`, without the address; some give only that.
            names = (ADDRESS.sub("", author).strip() for author in crates[(name, version)])
            authors = ", ".join(filter(None, names))
            lines.append(f"{name} {version}" + (f", by {authors}" if authors else ""))
        result.append((license, text, lines, SLINT_WIDGETS if license == SLINT_NAME else None))
    return sorted(result, key=lambda text: (text[0].lower(), text[2]))


def cargo_about() -> dict:
    """What cargo-about finds, as its JSON: `licenses`, the texts with the crates that use them,
    and `crates`."""
    install = f"cargo install cargo-about@{CARGO_ABOUT} --locked --features cli"
    version = subprocess.run(["cargo", "about", "--version"], capture_output=True, text=True)
    if version.returncode != 0 or version.stdout.split()[-1:] != [CARGO_ABOUT]:
        raise Problem(f"needs cargo-about {CARGO_ABOUT}: {install}")
    with tempfile.TemporaryDirectory() as folder:
        out = Path(folder) / "about.json"
        about = subprocess.run(
            [
                "cargo", "about", "generate", "--locked", "--fail",
                "--format", "json", "--output-file", str(out),
            ],
            capture_output=True,
            text=True,
        )
        if about.returncode != 0:
            raise Problem(f"cargo about failed:\n{about.stderr}")
        return json.loads(out.read_text(encoding="utf-8"))


def crate_key(crate: tuple):
    """Sorts crates by name, then by version, 0.9.0 before 0.10.0."""
    name, version = crate
    core = version.split("+")[0].split("-")[0]
    return name, [int(part) if part.isdigit() else 0 for part in core.split(".")], version


if __name__ == "__main__":
    sys.exit(main())
