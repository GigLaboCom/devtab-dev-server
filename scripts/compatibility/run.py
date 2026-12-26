#!/usr/bin/env python3
"""The released companions and this one on one state, in folders of their own (./world.py). Run by script/compatibility.

  run.py --root <repository> --releases <folder of the unpacked archives, one per version> --new <folder of programs>
         --work <folder for the throwaway homes> [--only <version>]

  records  each release reads its record in compatibility/config: what the tests of config.toml hold the new version to
  chains   what a former version made, the new one has; where the former one is to read what a later one wrote, back and
           forth again, and from a state the new one made itself
  later    this version on files with a word of a later version in each: nothing of it is lost

Prints a table and ends with 1 when anything did not hold. Standard library only; Python 3.9.
"""
import argparse
import json
import os
import re
import sys
import traceback

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from releases import read_releases  # noqa: E402  pylint: disable=wrong-import-position
from world import Failed, World  # noqa: E402  pylint: disable=wrong-import-position

NEW = "new"
INSTALL = "compatibility-check-0001"
# Kept or made anew by each version for itself: a later version's word in them is not kept, or closes on purpose.
NOT_KEPT = {
    "terminal.json",  # anything unknown in it turns the terminal off
    "pause.json",  # the same: writing is paused
    "restarts.json",  # counted anew
    "scratch-languages.json",  # the page says it at each connection
    "tree.json",  # made again from the project's files
}


def words_of(text):
    """The `key = value` lines of a TOML file: its writer is the same in every version, so a line lost is a word lost."""
    return {line.strip() for line in (text or "").splitlines() if "=" in line and not line.lstrip().startswith("#")}


def keys_of(value, at=""):
    """Every key of a JSON value with its place."""
    if isinstance(value, dict):
        for key, inner in value.items():
            yield f"{at}/{key}"
            yield from keys_of(inner, f"{at}/{key}")
    elif isinstance(value, list):
        for inner in value:
            yield from keys_of(inner, at + "[]")


class State:
    """What was made so far, and what each version has to find."""

    def __init__(self, world):
        self.world = world
        self.visits = 0
        self.project = None
        self.text = "one\n"
        self.points = {}
        self.marks = {}
        self.scratches = {}
        self.messages = []
        self.profile = None
        self.config = set()
        self.repository = world.repository("app", {"a.txt": self.text, "docs/b.txt": "b\n"})
        os.makedirs(world.within("work/trusted"), mode=0o700)

    def prepare(self, version, knows_updates):
        """Before the first start with a version: no checks for updates, and what is set by hand or in a terminal."""
        config = self.world.read("config.toml")
        if config is None:
            config = ("version = 1\n\n[[locations]]\nid = \"l_aaaaaaaaaa\"\n"
                      f"path = \"{self.world.within('work/trusted')}\"\nname = \"Trusted\"\nmode = \"read-only\"\n"
                      "created_ms = 1780000000004\ncreated_via = \"terminal\"\n\n"
                      "[history_exclude]\np_zzzzzzzzzz = [\"fixtures/**\"]\n")
        if knows_updates and "[update]" not in config:
            config += "\n[update]\nmode = \"off\"\n"
        self.world.write("config.toml", config)
        self.config |= words_of(config)

    def visit(self, version):
        """Starts a version, finds everything made before, adds something of each kind, stops it."""
        world, first = self.world, self.visits == 0
        self.visits += 1
        world.start(version)
        try:
            self.no_file_refused(version)
            if first:
                self.expect(world.devtab("add", "--write", cwd=self.repository), "devtab add")
                self.expect(world.devtab("terminal", "allow"), "devtab terminal allow")
                self.expect(world.devtab("terminal", "lost-after", "8h"), "devtab terminal lost-after")
            with self.page(version) as page:
                self.find(page)
                self.add(page, version)
        finally:
            world.stop()
        now = words_of(world.read("config.toml"))
        # Times and the shell's environment are each version's own.
        lost = {w for w in self.config - now if not re.match(r"(captured_ms|added_ms) =", w)}
        if lost:
            raise Failed(f"config.toml lost {sorted(lost)}")
        self.config = now

    def page(self, version):
        """A page as the extension of that time greets: the profile since 0.3.0, refused before."""
        page = self.world.page(install=INSTALL, profile={"name": "Work", "namedMs": 1780000000000})
        if page.welcome.get("type") == "error":
            with page:
                pass
            page = self.world.page(install=INSTALL)
        if page.welcome.get("type") != "welcome":
            with page:
                raise Failed(f"{version} did not greet the page: {page.welcome}")
        return page

    @staticmethod
    def expect(ran, what):
        if ran[0] != 0:
            raise Failed(f"{what}: {ran[1].strip()}")

    def no_file_refused(self, version):
        """No state file is said to be unreadable."""
        _, said = self.world.devtab("doctor")
        for line in said.splitlines():
            if re.search(r"cannot be (read|used)|could not be (read|used)|does not know|not known to this", line):
                raise Failed(f"{version} says: {line.strip()}")
        aside = [f for folder, _, files in os.walk(self.world.state) for f in files
                 if f.endswith((".bad", ".not-read"))]
        if aside:
            raise Failed(f"{version} put aside {aside}")

    def find(self, page):
        projects = page.call("projects.list")
        if self.project is None:
            self.project = projects[0]["id"]
        mine = [p for p in projects if p["id"] == self.project]
        if not mine or (mine[0]["class"], mine[0]["state"]) != ("mine", "open"):
            raise Failed(f"the project is not open and writable: {projects}")
        read = page.call("file.read", project=self.project, path="a.txt")
        self.same("the file", read["text"], self.text)
        history = {p["point"] for p in page.call("history.file", project=self.project, path="a.txt")["points"]}
        self.has("the file's history", history, self.points)
        for point, text in self.points.items():
            content = page.call("history.content", project=self.project, point=point)
            self.same(f"the text of {point}", content["text"], text)
        if page.offers("history.putMark"):
            marks = {m["id"]: m["name"] for m in
                     page.call("history.project", project=self.project, marks=True).get("marks") or []}
            self.has("the labels", marks, self.marks)
        scratches = {s["id"]: s for s in page.call("scratch.list")}
        self.has("the scratches", scratches, self.scratches)
        for scratch, (name, language, text) in self.scratches.items():
            read = page.call("scratch.read", id=scratch)
            self.same(f"the scratch {scratch}", (read["name"], read["language"], read["text"]), (name, language, text))
        terminal = page.call("terminal.state")
        self.same("the terminal", (terminal["position"], terminal["lostAfterMs"]), ("allow", 8 * 3_600_000))
        messages = page.call("git.messages", project=self.project)["messages"]
        self.has("the commit messages", messages, self.messages)
        profile = page.welcome.get("profile")
        if profile:
            if self.profile:
                self.same("the browser profile", (profile["id"], profile.get("name")), self.profile)
            self.profile = (profile["id"], profile.get("name"))

    def add(self, page, version):
        n = self.visits
        read = page.call("file.read", project=self.project, path="a.txt")
        self.text += f"{n}: {version}\n"
        page.call("file.save", project=self.project, path="a.txt", baseHash=read["hash"], text=self.text)
        for point in page.call("history.file", project=self.project, path="a.txt")["points"]:
            if point["content"] and point["source"] == "companion" and point["point"] not in self.points:
                content = page.call("history.content", project=self.project, point=point["point"])
                self.points[point["point"]] = content["text"]
        if page.offers("history.putMark"):
            mark = page.call("history.putMark", project=self.project, name=f"label {n}")
            self.marks[mark["id"]] = mark["name"]
        made = page.call("scratch.write", name=f"note {n}", language="rust", text=f"// {n}\n")
        page.call("scratch.rename", id=made["id"], name=f"note {n} again", language="python")
        self.scratches[made["id"]] = (f"note {n} again", "python", f"// {n}\n")
        status = page.call("git.status", project=self.project)
        message = f"Change {n}"
        page.call("git.commit", project=self.project, message=message, runHooks=False,
                  expect={"headSha": status["headSha"],
                          "files": [{"path": f["path"], "diskHash": f["diskHash"]} for f in status["files"]]},
                  selection=[{"path": f["path"]} for f in status["files"]])
        self.messages.append(message)

    @staticmethod
    def same(what, found, wanted):
        if found != wanted:
            raise Failed(f"{what}: {found!r}, not {wanted!r}")

    @staticmethod
    def has(what, found, wanted):
        lost = [w for w in wanted if w not in found]
        if lost:
            raise Failed(f"{what}: lost {lost}")


class Checks:
    def __init__(self, options):
        self.options = options
        self.releases = read_releases(options.root)
        self.programs = {r["version"]: os.path.join(options.releases, r["version"], "bin") for r in self.releases}
        self.programs[NEW] = options.new
        self.rows = []

    def world(self, name):
        return World(os.path.join(self.options.work, name), self.programs)

    def check(self, what, name, run):
        world = self.world(name)
        try:
            said = run(world)
            self.rows.append((what, "holds", said))
        except (Failed, KeyError, OSError, ValueError) as e:
            if not isinstance(e, Failed):
                traceback.print_exc()
            self.rows.append((what, "BROKEN", f"{type(e).__name__}: {e}" if not isinstance(e, Failed) else str(e)))
        finally:
            world.stop()
        print(f"{self.rows[-1][1]:7} {self.rows[-1][0]}: {self.rows[-1][2]}", flush=True)

    def record(self, version, record):
        """A version starts on a record and has each of its three projects."""
        with open(os.path.join(self.options.root, "compatibility/config", record), encoding="utf-8") as f:
            text = f.read()

        def run(world):
            world.write("config.toml", text)
            world.start(version, ready=False)
            with world.page() as page:
                found = {p["id"] for p in page.call("projects.list")}
            wanted = set(re.findall(r'^\[\[projects\]\]\nid = "(p_[a-z2-7]+)"', text, re.M))
            if not wanted or found != wanted:
                raise Failed(f"projects {sorted(found)}, not {sorted(wanted)}")
            return f"{len(wanted)} projects and every setting read"
        self.check(f"{version} on the record {record}", f"record-{version}-{record}", run)

    def chain(self, versions):
        def run(world):
            state = State(world)
            for version in versions:
                state.prepare(version, version == NEW or self.release(version)["config"] != "0.1.0.toml")
                try:
                    state.visit(version)
                except Failed as e:
                    raise Failed(f"at {version} (start {state.visits}): {e}") from e
            return (f"project, {len(state.points)} history points, {len(state.marks)} labels, "
                    f"{len(state.scratches)} scratches, {len(state.messages)} commit messages, terminal"
                    + (", profile" if state.profile else ""))
        self.check(" → ".join(versions), "chain-" + "-".join(versions), run)

    def later(self):
        """This version with a word of a later one in every state file: it works, and the words stay."""
        def files(world):
            for folder, _, names in os.walk(world.state):
                inside = os.path.relpath(folder, world.state)
                if inside.split(os.sep)[0] in ("server-home", "run", "logs", "journal"):
                    continue
                for name in names:
                    if name.endswith((".json", ".toml")) and name not in NOT_KEPT:
                        yield os.path.normpath(os.path.join(inside, name))

        def has(name, text):
            if name.endswith(".toml"):
                return "from_later = 7" in words_of(text)
            return any(k == "/fromLater" for k in keys_of(json.loads(text)))

        def run(world):
            state = State(world)
            state.prepare(NEW, True)
            state.visit(NEW)
            changed = []
            for name in files(world):
                text = world.read(name)
                if name.endswith(".toml"):
                    text = "from_later = 7\n" + text
                else:
                    value = json.loads(text)
                    if not isinstance(value, dict):
                        continue
                    text = json.dumps({**value, "fromLater": {"a": [1]}})
                world.write(name, text)
                changed.append(name)
            world.start(NEW)
            try:
                _, said = world.devtab("doctor")
                if "from_later" not in said:
                    raise Failed("`devtab doctor` does not name the word of config.toml")
                self.expect_all(world, state)
            finally:
                world.stop()
            lost = [n for n in changed if not has(n, world.read(n) or "{}")]
            if lost:
                raise Failed(f"the later version's word is gone from {lost}")
            return f"kept in {len(changed)} files: {', '.join(sorted({os.path.basename(n) for n in changed}))}"
        self.check(f"{NEW} on files of a later version", "later", run)

    @staticmethod
    def expect_all(world, state):
        with state.page(NEW) as page:
            state.find(page)
            state.visits += 1
            state.add(page, NEW)
        code, said = world.devtab("trust", world.within("work"))
        if code != 0 and "terminal" not in said:
            raise Failed(f"devtab trust: {said.strip()}")
        code, said = world.devtab("terminal", "lost-after", "1h")
        if code != 0:
            raise Failed(f"devtab terminal lost-after: {said.strip()}")

    def release(self, version):
        return next(r for r in self.releases if r["version"] == version)

    def run(self):
        only = self.options.only
        chosen = [r for r in self.releases if only in (None, r["version"])]
        for release in chosen:
            self.record(release["version"], release["config"])
        for record in sorted({r["config"] for r in chosen}) + ["next.toml"]:
            self.record(NEW, record)
        for release in chosen:
            version = release["version"]
            if release["reads-newer"]:
                self.chain([version, NEW, version, NEW])
                self.chain([NEW, version, NEW])
            else:
                self.chain([version, NEW])
        self.later()
        broken = [row for row in self.rows if row[1] != "holds"]
        print(f"\n{len(self.rows)} checks, {len(broken)} broken")
        return 1 if broken else 0


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n", maxsplit=1)[0])
    for name in ("--root", "--releases", "--new", "--work"):
        parser.add_argument(name, required=True, type=os.path.abspath)
    parser.add_argument("--only")
    sys.exit(Checks(parser.parse_args()).run())


if __name__ == "__main__":
    main()
