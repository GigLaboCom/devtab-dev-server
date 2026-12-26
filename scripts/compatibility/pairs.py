#!/usr/bin/env python3
"""The page's API of the released versions against this one's (./contract.py), both ways. Run by script/compatibility.

  pairs.py <repository> <folder of the released contracts, one per version>

An older page with this companion: every release. This page with an older companion: the releases that have to read what
a later one writes. Whatever is new inside a method or a frame that exists has its line in compatibility/additions.txt.
"""
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from contract import Compare, differences, read  # noqa: E402  pylint: disable=wrong-import-position
from releases import read_releases  # noqa: E402  pylint: disable=wrong-import-position


def answered(root):
    """The lines of compatibility/additions.txt."""
    with open(os.path.join(root, "compatibility/additions.txt"), encoding="utf-8") as f:
        lines = [line.strip() for line in f]
    out = {}
    for line in lines:
        if line and not line.startswith("#"):
            finding, _, answer = line.partition(" — ")
            if not answer:
                sys.exit(f"compatibility/additions.txt: no answer after \" — \": {line}")
            out[finding] = answer
    return out


def sent(page, companion):
    """What a page of one version sends in the methods a companion of another has, and the companion does not take."""
    pairs = [(f"{name} params", page["methods"][name]["params"], method["params"])
             for name, method in companion["methods"].items() if name in page["methods"]]
    pairs.append(("page's frame", page["envelope"]["client"], companion["envelope"]["client"]))
    found = []
    for what, given, wanted in pairs:
        c = Compare(given.get("$defs", {}), wanted.get("$defs", {}), False)
        c.values(given, wanted, what)
        found += c.breaks + [f"{at} {word}" for at, word in c.words]
    return found


def main():
    root, contracts = sys.argv[1:]
    known, used, broken = answered(root), set(), 0
    new = read(os.path.join(root, "contract/companion-api-v1"))
    for release in read_releases(root):
        version = release["version"]
        old = read(os.path.join(contracts, version, "contract/companion-api-v1"))
        breaks, words = differences(old, new)
        findings = [f"an older page: {at} {word}" for at, word in words]
        if release["reads-newer"]:
            findings += [f"an older companion: {f}" for f in sent(new, old)]
        used.update(findings)
        breaks += [f"{f}: new, and compatibility/additions.txt does not say what happens" for f in findings
                   if f not in known]
        for line in breaks:
            print(f"BROKEN  {version}: {line}")
        broken += len(breaks)
        if not breaks:
            beside = [m for m in new["methods"] if m not in old["methods"]]
            print(f"holds   page {version} with this companion"
                  + (f", this page with companion {version}" if release["reads-newer"] else "")
                  + f": {len(old['methods'])} methods" + (f", {len(beside)} added since" if beside else ""))
    for line in sorted(set(known) - used):
        print(f"BROKEN  compatibility/additions.txt: no longer found: {line}")
        broken += 1
    sys.exit(1 if broken else 0)


if __name__ == "__main__":
    main()
