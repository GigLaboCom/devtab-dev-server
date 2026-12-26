"""compatibility/releases.toml, the one list of the released versions. Python 3.9 has no TOML reader; the file keeps to
`[[release]]` and `key = "text" | true | false`, and anything else in it is an error."""
import os
import re
import sys

KEYS = {"version", "sums", "config", "reads-newer", "refuses-unknown"}


def read_releases(root):
    releases = []
    with open(os.path.join(root, "compatibility/releases.toml"), encoding="utf-8") as f:
        for number, line in enumerate(f, 1):
            line = line.strip()
            if not line or line.startswith("#"):
                continue
            if line == "[[release]]":
                releases.append({})
                continue
            match = re.fullmatch(r'([a-z-]+) = (?:"([^"\\]*)"|(true|false))', line)
            if not match or not releases:
                sys.exit(f"compatibility/releases.toml:{number}: not understood: {line}")
            releases[-1][match[1]] = match[2] if match[3] is None else match[3] == "true"
    for release in releases:
        if set(release) != KEYS:
            sys.exit(f"compatibility/releases.toml: {release.get('version')}: the keys are {sorted(KEYS)}")
    return releases


if __name__ == "__main__":
    # For the shell: version and sums, one release a line.
    for one in read_releases(sys.argv[1]):
        print(one["version"], one["sums"])
