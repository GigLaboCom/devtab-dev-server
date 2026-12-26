"""A companion of any version in a home folder of its own, driven as a page and a terminal drive it.

Nothing outside the folder is touched: HOME is the folder's own, so the state, the sockets and the browsers' folders are
in it; the shell is a stand-in. A released program names the service manager by its full path, so only the commands of
`devtab` that never ask it are run (`HARMLESS`), and the relay finds that it asked just now. On macOS the companion
itself also runs in a sandbox that denies writing outside the folder, the network, and the programs that would ask the
system; the command line and the relay cannot (the companion refuses a sandboxed process) and write nothing but its
state. Elsewhere it is meant for a machine of its own, as in CI.
Standard library only; Python 3.9.
"""
import json
import os
import platform
import select
import shutil
import struct
import subprocess
import time

EXTENSION_ID = "abcdefghijklmnopponmlkjihgfedcba"
ORIGIN = f"chrome-extension://{EXTENSION_ID}/"
MACOS = platform.system() == "Darwin"
STATE_IN_HOME = "Library/Application Support/DevTab.Dev" if MACOS else ".local/share/devtab"
SERVICE_MANAGER = "launchctl" if MACOS else "systemctl"
# The commands of `devtab` that neither start, install nor remove anything.
HARMLESS = {"add", "doctor", "remove", "status", "stop", "terminal", "trust", "untrust"}
START_S = 120
CALL_S = 60


class Failed(Exception):
    """What did not hold, in a sentence."""


def run_quietly(args, **options):
    return subprocess.run(args, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                          universal_newlines=True, timeout=CALL_S * 2, check=False, **options)


class World:
    def __init__(self, folder, programs):
        """`programs`: the folder of `devtabd`, `devtab` and `devtab-host` of each version."""
        self.root = os.path.realpath(folder)
        self.programs = programs
        shutil.rmtree(self.root, ignore_errors=True)
        self.home = os.path.join(self.root, "home")
        self.state = os.path.join(self.home, STATE_IN_HOME)
        for made in (os.path.join(self.state, "run"), self.within("stand-in"), self.within("work"), self.within("tmp")):
            os.makedirs(made, mode=0o700)
        self.script(SERVICE_MANAGER, f'echo "$@" >> "{self.within("service-manager.log")}"\nexit 1')
        self.script("shell", '[ "$1" = "-ilc" ] || exit 9\nexport LANG=en_US.UTF-8 PATH=/usr/bin:/bin\n'
                             'exec /bin/sh -c "$2"')
        with open(os.path.join(self.home, ".gitconfig"), "w", encoding="utf-8") as f:
            f.write("[user]\n\tname = Probe\n\temail = probe@example.invalid\n[init]\n\tdefaultBranch = main\n")
        # The relay asks the service manager by its full path when nothing listens, at most once in ten seconds: the
        # last time is far ahead, so it never does.
        self.write("run/kickstart.stamp", "99999999999")
        self.write("host.toml", f'allowed_origins = ["{ORIGIN}"]\nmanifests = []\n')
        self.env = {
            "HOME": self.home,
            "PATH": f"{self.within('stand-in')}:/usr/bin:/bin:/usr/sbin:/sbin",
            "SHELL": self.within("stand-in/shell"),
            "TMPDIR": self.within("tmp"),
            "DEVTAB_LAUNCHCTL": self.within("stand-in", SERVICE_MANAGER),
        }
        self.wrapper = self.sandbox() if MACOS else []
        self.version = None
        self.daemon = None

    def within(self, *parts):
        return os.path.join(self.root, *parts)

    def script(self, name, body):
        path = self.within("stand-in", name)
        with open(path, "w", encoding="utf-8") as f:
            f.write(f"#!/bin/sh\n{body}\n")
        os.chmod(path, 0o755)

    def sandbox(self):
        profile = self.within("sandbox.sb")
        with open(profile, "w", encoding="utf-8") as f:
            f.write(f"""(version 1)
(allow default)
(deny network-outbound (remote ip))
(deny file-write* (require-not (require-any (subpath "{self.root}") (subpath "/dev"))))
(deny process-exec (literal "/bin/launchctl") (literal "/usr/bin/open")
  (subpath "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support"))
""")
        return ["/usr/bin/sandbox-exec", "-f", profile]

    # The state's files.

    def path(self, name):
        return os.path.join(self.state, name)

    def read(self, name):
        try:
            with open(self.path(name), encoding="utf-8") as f:
                return f.read()
        except FileNotFoundError:
            return None

    def write(self, name, text):
        with open(self.path(name), "w", encoding="utf-8") as f:
            f.write(text)
        os.chmod(self.path(name), 0o600)

    # The companion.

    def program(self, name):
        return os.path.join(self.programs[self.version], name)

    def start(self, version, ready=True):
        """Starts a version; with `ready`, waits until its server answers."""
        self.version = version
        log = self.within(f"devtabd-{version}.log")
        with open(log, "ab") as out:
            self.daemon = subprocess.Popen(  # pylint: disable=consider-using-with
                [*self.wrapper, self.program("devtabd")], env=self.env, cwd=self.root, stdin=subprocess.DEVNULL,
                stdout=out, stderr=out)
        said = ""
        until = time.monotonic() + START_S
        while time.monotonic() < until:
            if self.daemon.poll() is not None:
                raise Failed(f"devtabd {version} ended with {self.daemon.returncode}; see {log}")
            if os.path.exists(self.path("run/browser.sock")):
                code, said = self.devtab("status")
                if code == 0 and (not ready or "running" in next(
                        (line for line in said.splitlines() if line.strip().startswith("server")), "")):
                    return said
            time.sleep(0.2)
        raise Failed(f"devtabd {version} was not ready in {START_S} s:\n{said}")

    def devtab(self, *args, cwd=None):
        if args[0] not in HARMLESS:
            raise Failed(f"`devtab {args[0]}` is not run here")
        p = run_quietly([self.program("devtab"), *args], env=self.env, cwd=cwd or self.home)
        return p.returncode, p.stdout

    def stop(self):
        """Stops the companion of this world, whatever state it is in."""
        if self.daemon is None:
            return
        if self.daemon.poll() is None:
            self.devtab("stop")
            try:
                self.daemon.wait(30)
            except subprocess.TimeoutExpired:
                self.daemon.terminate()
                self.daemon.wait(30)
        self.daemon = None

    def repository(self, name, files):
        folder = self.within("work", name)
        for path, text in files.items():
            file = os.path.join(folder, path)
            os.makedirs(os.path.dirname(file), exist_ok=True)
            with open(file, "w", encoding="utf-8") as f:
                f.write(text)
        for args in (["init", "-q"], ["add", "."], ["commit", "-qm", "first"]):
            subprocess.run(["git", *args], cwd=folder, env=self.env, check=True, stdin=subprocess.DEVNULL)
        return folder

    def page(self, **hello):
        return Page(self, hello)


class Page:
    """A page of the extension: the relay's process, its frames and the calls."""

    def __init__(self, world, hello):
        self.calls = 0
        self.events = []
        self.relay = subprocess.Popen(  # pylint: disable=consider-using-with
            [world.program("devtab-host"), ORIGIN], env=world.env, cwd=world.home,
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        self.send({"type": "hello", "extension": "0.0.0", "api": [1], **hello})
        self.welcome = self.receive()

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.relay.stdin.close()
        try:
            self.relay.wait(20)
        except subprocess.TimeoutExpired:
            self.relay.kill()
            self.relay.wait()
        self.relay.stdout.close()

    def send(self, frame):
        data = json.dumps(frame).encode()
        self.relay.stdin.write(struct.pack("<I", len(data)) + data)
        self.relay.stdin.flush()

    def read(self, count):
        """So many bytes of the relay's, fewer when it closed; past the buffer, which a wait does not see."""
        got, out, until = b"", self.relay.stdout.fileno(), time.monotonic() + CALL_S
        while len(got) < count:
            if not select.select([out], [], [], max(0, until - time.monotonic()))[0]:
                raise Failed(f"the companion said nothing for {CALL_S} s")
            piece = os.read(out, count - len(got))
            if not piece:
                break
            got += piece
        return got

    def one(self):
        head = self.read(4)
        if len(head) < 4:
            return {"type": "closed"}
        return json.loads(self.read(struct.unpack("<I", head)[0]))

    def receive(self):
        frame = self.one()
        if frame.get("type") != "chunk":
            return frame
        text = frame["data"]
        while not frame["last"]:
            frame = self.one()
            text += frame["data"]
        return json.loads(text)

    def ask(self, method, **params):
        """The answer's frame: `result` or `error`."""
        self.calls += 1
        self.send({"type": "call", "id": self.calls, "method": method, "params": params})
        while True:
            frame = self.receive()
            if frame["type"] == "closed":
                raise Failed(f"{method}: the connection closed")
            if frame.get("id") == self.calls and frame["type"] in ("result", "error"):
                return frame
            self.events.append(frame)

    def call(self, method, **params):
        frame = self.ask(method, **params)
        if frame["type"] == "error":
            raise Failed(f"{method}: {frame['error']}")
        return frame["result"]

    def offers(self, method):
        return method in self.welcome.get("methods", [])
