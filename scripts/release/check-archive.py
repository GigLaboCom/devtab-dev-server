#!/usr/bin/env -S python3 -I
"""Looks into one release archive and refuses it when it is not what a release may carry. It unpacks nothing and runs
nothing, so it reads the archive of any system on any system.

  scripts/release/check-archive.py <archive> --version <version> [--inputs <file>] [--team <Apple team>]
                                   [--this-machine] [--facts]

  the name      devtab-<version>-<os>-<arch>.<tar.gz|zip>, and the folder of that name is all it holds
  the files     every program a release has, for that system and that processor (Mach-O, ELF, PE); macOS: none asks
                for a newer system than rustc's own default (11.0 on arm64, 10.12 on x86_64), whatever Xcode built it
  the entries   every account can read them and start the programs, and on macOS they belong to no account
  the machine   nothing of where it was built, in any file: no source path or other folder of an account under /Users
                or /home (the folders of GitHub's runners, which are nobody's, only counted) and no per-account
                temporary folder. Every program is stripped: one that is not names the build's object files, folder
                and all. With --this-machine also the folder this script's own tree lies in, $CARGO_HOME and
                $RUSTUP_HOME, this machine's own home folder, account name and host names, taken from the system and
                never printed: "this account's name", not what it is. (An account name that is a word the programs
                use by themselves would be refused too.)
  --inputs      the release build's inputs (scripts/release/inputs.sh) are the ones compiled into devtabd and devtab:
                a build with another update address, or without it, would never update, and nobody would see it
  --team        macOS: every program carries a signature of that Apple team with the hardened runtime. Only what the
                signature says is read here; that it is whole and notarized is scripts/release/macos/signature.sh's
  --facts       prints `name value` lines: team, minos, sdk (macOS), also of an archive it refuses

Exit 1 with a line per reason, 2 on a wrong use.
"""

import argparse
import os
import pwd
import re
import socket
import struct
import subprocess
import sys
import tarfile
import zipfile

PROGRAMS = {
    "macos": ["devtabd", "devtab-host", "devtab", "devtab-open", "devtab-git",
              "helpers.noindex/DevTab.Dev Open.app/Contents/MacOS/devtab-open",
              "helpers.noindex/DevTab.Dev Link.app/Contents/MacOS/devtab-open",
              "helpers.noindex/DevTab.Dev Companion.app/Contents/MacOS/devtab-menubar"],
    "linux": ["devtabd", "devtab-host", "devtab", "devtab-open", "devtab-git", "devtab-menubar",
              "helpers/dev.devtab.open/devtab-open", "helpers/dev.devtab.link/devtab-open"],
    "windows": ["devtabd.exe", "devtab-host.exe", "devtab.exe", "devtab-open.exe", "devtab-git.exe",
                "devtab-menubar.exe", "helpers.noindex/DevTab.Dev Open/devtab-open.exe",
                "helpers.noindex/DevTab.Dev Link/devtab-open.exe"],
}
FILES = ["LICENSE.md", "README.md", "CHANGELOG.md"] + [
    "bin/licenses/openidea-server/" + n for n in ("LICENSE", "NOTICE", "THIRD_PARTY_LICENSES.md")]
# Which programs hold which input: devtabd asks the update's sources, devtab does too and shows the links.
COMPILED = {
    "DEVTAB_UPDATE_SERVICE_URL": ["devtabd", "devtab"],
    "DEVTAB_UPDATE_GITHUB_REPO": ["devtabd", "devtab"],
    "DEVTAB_LINK_SOURCE": ["devtab"],
    "DEVTAB_LINK_SITE": ["devtab"],
    "DEVTAB_LINK_ISSUES": ["devtab"],
}
NEWEST_MINIMUM = {"arm64": (11, 0), "x86_64": (10, 12)}
# Accounts that are no person's: GitHub's runners, and Homebrew's fixed folder on Linux, which the server names.
NOBODY = {b"runner", b"linuxbrew"}

problems = []


def refuse(text):
    problems.append(text)


def u32be(data, at):
    return struct.unpack_from(">I", data, at)[0]


def macho(data):
    """What a 64-bit Mach-O says: its processor, the oldest system it runs on, its SDK, its signature's team, whether
    a certificate signed it and whether it has the hardened runtime. None when it is not one."""
    if data[:4] != b"\xcf\xfa\xed\xfe":
        return None
    cpu, count = struct.unpack_from("<I", data, 4)[0], struct.unpack_from("<I", data, 16)[0]
    said = {"arch": {0x0100000C: "arm64", 0x01000007: "x86_64"}.get(cpu, hex(cpu)), "minos": None, "sdk": None,
            "team": "", "signed": False, "runtime": False}
    pair = lambda v: (v >> 16, (v >> 8) & 0xFF)
    at = 32
    for _ in range(count):
        command, size = struct.unpack_from("<II", data, at)
        if command == 0x32:  # LC_BUILD_VERSION
            said["minos"], said["sdk"] = (pair(v) for v in struct.unpack_from("<II", data, at + 12))
        elif command == 0x24:  # LC_VERSION_MIN_MACOSX
            said["minos"], said["sdk"] = (pair(v) for v in struct.unpack_from("<II", data, at + 8))
        elif command == 0x1D:  # LC_CODE_SIGNATURE
            blob = struct.unpack_from("<I", data, at + 8)[0]
            for i in range(u32be(data, blob + 8)):
                slot, where = u32be(data, blob + 12 + 8 * i), blob + u32be(data, blob + 16 + 8 * i)
                if slot == 0:  # the code directory
                    version, flags = u32be(data, where + 8), u32be(data, where + 12)
                    said["runtime"] = bool(flags & 0x10000)
                    team = u32be(data, where + 48) if version >= 0x20200 else 0
                    if team:
                        said["team"] = data[where + team:data.index(b"\0", where + team)].decode("ascii", "replace")
                elif slot == 0x10000:  # the certificate's signature; an ad-hoc one has none
                    said["signed"] = u32be(data, where + 4) > 8
        at += size
    return said


def processor(data):
    """The system and processor of a program's bytes, or None when it is no program."""
    said = macho(data)
    if said:
        return "macos", said["arch"]
    if data[:4] == b"\x7fELF":
        machine = struct.unpack_from("<H", data, 18)[0]
        return "linux", {62: "x86_64", 183: "arm64"}.get(machine, str(machine))
    if data[:2] == b"MZ":
        head = struct.unpack_from("<I", data, 60)[0]
        if data[head:head + 4] == b"PE\0\0":
            machine = struct.unpack_from("<H", data, head + 4)[0]
            return "windows", {0x8664: "x86_64", 0xAA64: "arm64"}.get(machine, hex(machine))
    return None


def members(path):
    """Yields (name, the entry's bytes or None, its link's target or None, its owner's names, its mode or None)."""
    if path.endswith(".zip"):
        with zipfile.ZipFile(path) as archive:
            for info in archive.infolist():
                yield info.filename, None if info.is_dir() else archive.read(info), None, (), None
        return
    with tarfile.open(path, "r:gz") as archive:
        for info in archive:
            owner = (info.uname, info.gname, info.uid, info.gid)
            if info.isreg():
                yield info.name, archive.extractfile(info).read(), None, owner, info.mode
            elif info.issym():
                yield info.name, None, info.linkname, owner, None
            elif info.isdir():
                yield info.name, None, None, owner, info.mode
            else:
                refuse(f"{info.name}: neither a file, a folder nor a symbolic link")


def holds(data, value, whole_word):
    """Whether the bytes hold the value; `whole_word`: with no letter, digit, _ or - on either side."""
    part = re.compile(rb"[A-Za-z0-9_-]")
    at = data.find(value)
    while at >= 0:
        end = at + len(value)
        if not whole_word or not (part.match(data[at - 1:at]) or part.match(data[end:end + 1])):
            return True
        at = data.find(value, at + 1)
    return False


def this_machine():
    """What must not be in an archive built here: (what it is called, its bytes, how it is looked for). A host's name
    is looked for in any case, so it is given in small letters."""
    account = pwd.getpwuid(os.getuid())
    found = []
    for home in {account.pw_dir, os.environ.get("HOME", "")}:
        if len(home) > 1:
            found.append(("this account's home folder", home.encode(), "anywhere"))
    tree = os.path.dirname(os.path.dirname(os.path.dirname(os.path.realpath(__file__))))
    for folder in (tree, os.environ.get("CARGO_HOME", ""), os.environ.get("RUSTUP_HOME", "")):
        if len(folder) > 1:
            found.append(("the folder it was built in", folder.encode(), "anywhere"))
    # GitHub's own runner is nobody: its account and its host are called by words programs use ("runner", "Mac").
    if os.environ.get("RUNNER_ENVIRONMENT") == "github-hosted":
        return found
    found.append(("this account's name", account.pw_name.encode(), "word"))
    hosts = {socket.gethostname()}
    for key in ("ComputerName", "LocalHostName", "HostName"):
        try:
            said = subprocess.run(["/usr/sbin/scutil", "--get", key], capture_output=True, text=True, check=False)
        except OSError:
            break
        hosts.add(said.stdout.strip())
    for host in sorted(hosts | {h.split(".")[0] for h in hosts}):
        if len(host) > 2 and host.lower() not in ("localhost", "mac", "imac", "macbook"):
            found.append(("this machine's name", host.lower().encode(), "word in any case"))
    return found


def main():
    parser = argparse.ArgumentParser(add_help=False)
    parser.add_argument("archive", nargs="?")
    parser.add_argument("--version")
    parser.add_argument("--inputs")
    parser.add_argument("--team")
    parser.add_argument("--this-machine", action="store_true")
    parser.add_argument("--facts", action="store_true")
    parser.add_argument("-h", "--help", action="store_true")
    asked = parser.parse_args()
    if asked.help:
        print(__doc__.rstrip())
        return 0
    if not asked.archive or not asked.version:
        print("usage: check-archive.py <archive> --version <version> [options] (--help)", file=sys.stderr)
        return 2
    file = os.path.basename(asked.archive)
    named = re.fullmatch(r"(devtab-(.+)-(macos|linux|windows)-(arm64|x86_64))\.(tar\.gz|zip)", file)
    if not named or named[2] != asked.version or (named[3] == "windows") != (named[5] == "zip"):
        print(f"check-archive: {file} is not a release archive of {asked.version}", file=sys.stderr)
        return 1
    top, system, arch = named[1], named[3], named[4]
    inputs = {}
    if asked.inputs:
        with open(asked.inputs, encoding="ascii") as lines:
            inputs = dict(line.rstrip("\n").split("=", 1) for line in lines)

    own = this_machine() if asked.this_machine else []
    account = re.compile(rb"/(?:Users|home)/([A-Za-z0-9._-]+)/")
    # In a program only a path a compiler wrote: its words lie one behind another without a mark between them, and
    # "/home", "/media", "Desktop" and "/root" of a list make a folder of nobody's. It leads to cargo's or rustup's
    # folder or to a source file.
    source = re.compile(rb"/(?:Users|home)/([A-Za-z0-9._-]+)/(?=[A-Za-z0-9._+@/-]{0,300}?"
                        rb"(?:\.(?:cargo|rustup)/|\.rs|\.(?:c|cc|cpp|h|m|mm|swift)\b))")
    temporary = re.compile(rb"/var/folders/[A-Za-z0-9_+]{2}/[A-Za-z0-9_+]{20,}")
    seen, facts, runners = {}, {}, 0
    try:
        for name, data, link, owner, mode in members(asked.archive):
            name = name.rstrip("/")
            if name != top and not name.startswith(top + "/") or ".." in name.split("/"):
                refuse(f"{name} is outside the folder {top}")
                continue
            rel = name[len(top) + 1:]
            if system == "macos" and owner != ("root", "wheel", 0, 0):
                refuse(f"{rel or top}: the entry names the account it was packed by")
            if mode is not None:
                folder_or_program = data is None or processor(data) is not None
                needed = 0o555 if folder_or_program else 0o444
                if mode & needed != needed:
                    refuse(f"{rel or top}: closed to other accounts")
            if os.path.basename(name).startswith("._"):
                refuse(f"{rel}: a file of extended attributes")
            if link is not None:
                if link.startswith("/") or ".." in link.split("/"):
                    refuse(f"{rel}: a link out of its folder")
                seen[rel] = link
            if data is None:
                continue
            seen[rel] = None
            small = data.lower() if own else b""
            for what, value, how in own:
                if holds(small if how == "word in any case" else data, value, how != "anywhere"):
                    refuse(f"{rel} holds {what}")
            built = processor(data)
            names = [m[1] for m in (source if built else account).finditer(data)]
            runners += names.count(b"runner")
            if any(n not in NOBODY for n in names):
                refuse(f"{rel} holds the folder of an account under /Users or /home")
            if built and b".rcgu.o" in data:
                refuse(f"{rel} is not stripped: it names the build's object files")
            if temporary.search(data):
                refuse(f"{rel} holds an account's temporary folder")
            if built and built != (system, arch):
                refuse(f"{rel} is a program for {built[0]}-{built[1]}")
            if rel.startswith("bin/") and rel[4:] in PROGRAMS[system] and not built:
                refuse(f"{rel} is not a program of {system}")
            said = macho(data) if system == "macos" else None
            if said:
                if said["minos"] is None or said["minos"] > NEWEST_MINIMUM[arch]:
                    refuse(f"{rel} needs a newer macOS ({said['minos']}) than {NEWEST_MINIMUM[arch]}")
                team = said["team"] if said["signed"] else ""
                if asked.team and team != asked.team:
                    refuse(f"{rel} is signed by {'the team ' + team if team else 'no team'}, not by {asked.team}")
                if asked.team and not said["runtime"]:
                    refuse(f"{rel} has no hardened runtime")
                for fact, value in (("team", team or "none"),
                                    ("minos", ".".join(map(str, said["minos"] or ()))),
                                    ("sdk", ".".join(map(str, said["sdk"] or ())))):
                    facts.setdefault(fact, set()).add(value)
            program = rel[4:].removesuffix(".exe")
            for variable, programs in COMPILED.items():
                if inputs.get(variable) and program in programs and inputs[variable].encode() not in data:
                    refuse(f"{rel} was not given {variable}: the value is not in it")
    except (tarfile.TarError, zipfile.BadZipFile, EOFError, OSError, struct.error, IndexError, ValueError) as why:
        refuse(f"it cannot be read: {why}")
    for rel in FILES + ["bin/" + p for p in PROGRAMS[system]]:
        if rel not in seen:
            refuse(f"no {rel}")
    if system != "windows" and seen.get("bin/devtab-git", "devtab") != "devtab":
        refuse("bin/devtab-git is not the link to devtab")

    if asked.facts:
        for fact in ("team", "minos", "sdk"):
            print(fact, ",".join(sorted(facts.get(fact, {"-"}))))
    if problems:
        for problem in dict.fromkeys(problems):
            print(f"check-archive: {file}: {problem}", file=sys.stderr)
        return 1
    kept = f"; {runners} paths of GitHub's runner in it" if runners else ""
    print(f"check-archive: {file}: {system}-{arch}, nothing of a person's machine{kept}", file=sys.stderr)
    return 0


sys.exit(main())
