# Development

## Layout

| Crate | What |
|---|---|
| `crates/devtab-companion-api` | the browser API's types, framing, chunking, the contract and `docs/api.md` generator (`--bin schema`); the product's links of the build (`src/links.rs`, checked by `build.rs`: "The product's links" below) |
| `crates/devtab-server-client` | the client of `openidea-server`: JSON-RPC over a channel, the command enum, handshake, pin (version, protocol, commit), what the server is given (`setup`: its environment, its settings), a server process for the tests (`stdio`) |
| `crates/devtab-server` | the server inside the companion: OpenIDEA's `ide-host` at the pinned commit, started by the companion's own code on a thread and a runtime of its own over an in-memory channel (`start`, `serve`); `devtab-server-stdio`, a development helper never packaged, runs the same start-up over stdio for the tests; the golden answers and the EditorConfig probe (`tests/`) |
| `crates/devtabd` | the supervisor: policy, sockets, the API's handlers, the server inside it (`src/server.rs`), its own git (`src/git/`), the environment of git and the one it was started with (`src/env/`), the terminal's sessions (`src/terminal/`: the PTY seam, the shell and its environment, the ring of output, coalescing, credits and limits, the shell's marks, the notifications), journal, its debug log (`src/logging.rs`) |
| `crates/devtab-host` | the Native Messaging relay |
| `crates/devtab-watch` | the companion's own watching of a project's folder: the system's file events or a poll, batches of paths with a rescan when events were lost or its queue was full (`src/watch.rs`), the rules of what git ignores (`src/rules.rs`) — both derived from OpenIDEA's `ide-vfs` at the pinned commit, with their changes named in each file's header (`README.md`, "Raising the pinned commit" below) — and the walk of a folder by the same rules (`src/scan.rs`); `devtabd` turns the batches into points (`src/snapshots/watch.rs`, `check.rs`, `tree.rs`) |
| `crates/devtab-cli` | `devtab` (help texts in `src/help/`); `devtab run` (`src/program.rs`, its mirror `src/mirror.rs`, the person's terminal `src/tty/`); started by its second name `devtab-git`, the server's git (`src/server_git.rs`) |
| `crates/devtab-fds` | the sweep of descriptors (S19) that `devtabd`'s children get before exec and `devtab-git` makes before it execs git: every descriptor above 2 close-on-exec (`src/macos.rs`, its one module with `unsafe`) |
| `crates/devtab-log` | the logs, the same on every system: `logging.toml` (read leniently, written with its comments kept), filter directives, the record (JSON Lines or text), the cleaning of values, the rotating files with a budget, the one `tracing` subscriber of `devtabd` (reloadable), reading the logs for `devtab log`; the caller opens the files (0600 through `devtabd`'s `dirs`) |
| `crates/devtab-update` | the update's check, download and installation, called by the supervisor's clock (`crates/devtabd/src/update/`) and the person's `devtab update` (`crates/devtab-cli/src/update/`): the release statement and its Ed25519 signature (`dtc1`, the keys in `keys/*.pem` and compiled in), the release service's manifest and GitHub's releases with their `.update` files, the order of the two and when to leave one for the other, the allow-list of hosts, the download held to its size and sha256, `update-state.json`; every request through one seam (`Transport`). The production addresses are the build's input: `DEVTAB_UPDATE_SERVICE_URL` (the release service's `https://<host>`) and `DEVTAB_UPDATE_GITHUB_REPO` (`<owner>/<name>`), read with `option_env!` and checked by `build.rs`, which fails the build on a value that is not one; a build with neither asks nothing, a build with one has that source alone. The installation (`src/install/`): the archive unpacked with its checks into `versions/<version>/`, the programs' `--version` and on macOS their code signature by the running program's team, the hand-over to the helper `devtab update apply` (`crates/devtab-cli/src/update/apply.rs`), the small state files kept before the swap, the swap of `bin` (an exchange of two folders, a link where the file system has none, program by program on Windows), the health wait (an answer with the server running, within 120 seconds) and the rollback, and what a start finds after a helper that died; only a release build (`DEVTAB_RELEASE=1`) installs; what it needs of the system is `src/install/sys/`. The settings `[update]` (`src/settings.rs`). `crates/devtabd/src/update/` holds the supervisor's side: the clock, the modes, the quiet moment, the journal's lines, `admin.sock`'s requests, behind the seam `UpdateSystem` |
| `crates/devtab-open` | the helper of "Open With" and of links: its command line (`--file -- <path>`, `--url -- <link>`), the request on `open.sock`, and on macOS the application's event loop (`src/cocoa.rs`, AppKit through `objc2`, the helper's one module with `unsafe`) |
| `crates/devtab-menubar` | the menu bar program (the tray icon on Linux and Windows): the menu's words from the state (`src/model.rs`), the requests on `admin.sock` (`src/client.rs`), the thread that asks and acts (`src/worker.rs`); the GPUI application, the default and on Linux and Windows the only one (`src/app/`: the status item inside GPUI's loop, the Settings window with gpui-component, the shortcut field `recorder.rs` and its keys `keys.rs`, the registration with `global-hotkey` `hotkey.rs`, the about window of Linux and Windows `about.rs`, and what each system gives beyond GPUI `system/`); on macOS the Cocoa module (`src/cocoa.rs`: notifications, the about panel, the window to choose a file, the yields of activation, and the alternative implementation on Cocoa's own loop; AppKit and UserNotifications through `objc2`, the program's one module with `unsafe` there), on Windows `src/win32.rs` (the foreground handed to the browser, the icons' size, stderr into its log, the sign-in its Quit names, the window `devtab menubar off` asks it to quit through; its one module with `unsafe` there) and `src/startup.rs` (whether a start by its task goes on after its Quit, and its lock); its status item's images are drawn at build time (`build.rs`: the macOS template, the colour icons of Linux and Windows); its settings file is `devtab-companion-api`'s `menubar.rs` |
| `crates/devtab-probe` | a development tool, not in a release: talks to the companion through the relay exactly as the page does, runs scenarios (built-in ones and `scenarios/*.toml`) and writes reports ([probe.md](probe.md)); `devtab-probe-fake-relay` is a stand-in relay for its own tests |
| `xtask` | `gen-docs`: commands reference, man pages, completions, API reference, contract schemas; `assemble-apps`: the three application bundles with their icon |

### What depends on the system

The companion is built for macOS today, and for Linux and Windows on their branches. Everything that depends on the system
sits behind one boundary, with one implementation per system:

- `crates/devtabd/src/sys/` — the supervisor's calls into the system: `mod.rs` names the interface (peer credentials,
  sandbox detection, a process's folder and terminal, the login shell, volumes and free space, reading without following
  a symlink, the system folders that never hold a project, the Trash, where the Chromium browsers keep their data
  folders and executables, starting a browser, telling the person); `macos.rs` implements it and is the supervisor's
  only module with `unsafe` (the sweep of descriptors is `crates/devtab-fds`'s, below). Debug builds look for browser
  executables only in the folders `DEVTAB_APPLICATIONS` names (separated by `:`) when it is set — the tests and
  development passes set it to a temporary folder, so they never find or start the machine's own browser. A browser that
  is not running is started through Launch Services (`open -a … --args`, D68) only by a release build; a debug build
  starts the executable directly unless `DEVTAB_OPENER` names a stand-in for `open` (`<program> -a <bundle> --args
  <arguments>`; the end-to-end test of "Open With" uses one that starts the fake browser's executable with the arguments
  after `--args`). What a click in a terminal's output is handed to (`sys::reveal`, `sys::open_address`,
  `sys::open_file`: the file manager, the default browser, the default program) is the seam `sys::Opener`, which the
  tests set to a recording one; a debug build starts the program `DEVTAB_REVEALER`, `DEVTAB_URL_OPENER` or
  `DEVTAB_FILE_OPENER` names (an absolute path, given the one argument) instead of `open`, `xdg-open`, `explorer.exe` or
  `ShellExecuteW`. On Linux `DEVTAB_CGROUP` names the file read instead of `/proc/self/cgroup`, `DEVTAB_SYSTEMD_RUN` and
  `DEVTAB_BUSCTL` the stand-ins for `systemd-run` and `busctl`; a test that sets the first to the companion's unit sets
  the two others too. The registration of "Open With" and of links goes through `sys::Registrar` (Launch Services in
  `macos.rs`); a debug build never uses it: it registers nothing unless `DEVTAB_REGISTRAR` names a stand-in program
  (`<program> register|unregister|known <bundle>`; for `known` exit 0 yes, 1 no; `<program> handlers devtab` prints the
  bundle identifiers claiming the scheme, one a line), and the tests use a scripted one on fake roots
  (`crate::integration::IntegrationSystem`). The confirmation window of links has no implementation yet; a debug build
  takes a stand-in program from `DEVTAB_CONFIRMER` (`<program> <title>`, the lines on its standard input; exit 0 "Open",
  1 "Cancel", 2 "not answered"), the tests a scripted confirmer.
- `packaging/app/open/` and `packaging/app/link/` — the helper's two application bundles (`Info.plist.in`: document
  types; the URL scheme `devtab`), and `packaging/app/menubar/` — the menu bar program's (`LSUIElement`);
  `cargo run -p xtask -- assemble-apps [--release]` builds `target/<profile>/helpers.noindex/DevTab.Dev Open.app`
  and `DevTab.Dev Link.app` from a built `devtab-open` and `DevTab.Dev Companion.app` from a built `devtab-menubar`,
  next to `devtabd`, where `devtab integrate on open-with|url` and `devtab menubar on` look for them. Each gets
  `Contents/Resources/AppIcon.icns`, drawn from the product's mark in `packaging/icons/` (resvg) and packed by the
  system's `iconutil`; each bundle is then signed whole for this machine (`codesign --sign -`), which seals its
  `Info.plist` and icon (for the system's notifications, and so that `codesign --verify --strict` passes). Nothing rendered is kept in git: the sources are the SVGs,
  `script/check` renders every picture in a test (on any system) and only the packing needs macOS. Assembling registers nothing; the folder's
  `.noindex` keeps Spotlight from finding the bundles there and the system from listing them in Open With or sending
  them links by itself; delete assembled bundles you no longer need. The tests' stand-in bundles declare no document
  types and no URL types for the same reason.
- `crates/devtab-companion-api/src/platform/` — paths and names shared by the programs: the state folder, the
  launchd agents' folder and `launchctl`, the browsers' profile folders and their Native Messaging hosts folder, where
  the menu bar program sits in its bundle, the browsers' bundle identifiers.
- `crates/devtab-menubar/src/app/system/` (one file per system, the same names), `src/cocoa.rs` (macOS) and
  `src/win32.rs` (Windows) — what the menu bar program needs of each system beyond GPUI: the status item (`tray-icon`,
  `muda`: macOS's status item with the template image; Linux's StatusNotifierItem over D-Bus, `tray-icon`'s feature
  `ksni`, no GTK, so no second main loop beside GPUI's; Windows' notification area, whose messages GPUI's loop
  dispatches), the notifications (`UNUserNotificationCenter` inside the bundle; freedesktop notifications and toasts
  through GPUI), the window to choose a file (`NSOpenPanel`; xdg-desktop-portal and `IFileOpenDialog` through GPUI),
  the about window (macOS's panel; the program's own), the system-wide shortcuts (`global-hotkey`: Carbon's
  `RegisterEventHotKey`, `RegisterHotKey`, an X11 grab; none on Wayland, said so). Its words and requests are shared.
  The supervisor's `sys::notify` hands its messages to it on every system (`menu-bar`).
- `crates/devtab-fds/` — the sweep of descriptors shared by the supervisor's children and `devtab-git`: `fcntl` and
  `proc_pidinfo` on macOS (`macos.rs`). On a system that makes every descriptor close-on-exec at once (`pipe2`,
  `accept4`, `SOCK_CLOEXEC`) it may have nothing to do; `[server] git` and `devtab-git` stay as they are.
A new system is a new file in each of these folders; nothing else should name a system. The server is built from
source for every system the companion is built for.

#### Windows

Windows 10 22H2 and Windows 11, x64, with the MSVC tools (Visual Studio Build Tools: the "Desktop development with
C++" workload) and Git for Windows. The same implementation files as above, each with its Windows twin:
`sys/windows.rs` (and `sys/windows/registry.rs`), `platform/windows.rs`, `devtab-fds/src/windows.rs`; what every unix
answers alike is in `sys/unix.rs` and `platform/unix.rs`.

- Build and test in a Developer PowerShell or any shell where `cargo` finds the MSVC linker: `cargo build --locked`,
  `cargo test --locked --workspace`. The tests need Git for Windows's `bash` on `PATH` for the fixture
  (`$env:PATH = "C:\Program Files\Git\bin;C:\Program Files\Git\usr\bin;$env:PATH"`), and symlinks need the
  right to make them (an administrator's shell, or developer mode). Tests whose stand-in programs are shell scripts
  (a browser, a login shell, the service manager) are marked `#[cfg(unix)]`.
- Development install: `powershell -ExecutionPolicy Bypass -File packaging\install-dev.ps1`, then
  `devtab init --extension-id <id>`; undo with `packaging\uninstall-dev.ps1` (it also takes the tray icon off and
  deletes the Task Scheduler's folder `\DevTab.Dev` once no task is left in it, through the scheduler's COM object:
  `schtasks` cannot delete a folder). A running program cannot be replaced on Windows: `install-dev.ps1` stops a
  companion that runs before it copies a new build and starts it again after, as an installer does with its service
  (`devtab stop` of the new build, so an install without `devtab.exe` is stopped too; the supervisor writes
  `run\stopped`, so that its task does not start the old one meanwhile; then `devtab start`, which takes the marker
  away). A companion stopped before stays stopped; a copy that fails because the task started the companion in
  between stops it and copies once more. The script asks the tray program to quit itself. The state is in
  `%LOCALAPPDATA%\DevTab.Dev` (`AppData\Local` under the home folder), private by its access list (this user and the
  system, inherited by everything inside) instead of 0700/0600; `devtab-git.exe` is a hard link to `devtab.exe`.
- The three sockets are unix sockets (`AF_UNIX`, Windows 10 1803 and later) in `run\`, as on the other systems; the
  peer is known by its process (`SIO_AF_UNIX_GETPEERPID`) and that process's token: another user is refused, and so
  is a process below the medium integrity level or in an app container (`peer-not-allowed`).
- Autostart is a task of the Task Scheduler (`\DevTab.Dev\dev.devtab.companion`, at sign-in, from
  `packaging/taskscheduler/`), registered by `devtab init` with `schtasks`; the relay, the helper and `devtab start`
  ask `schtasks /run` to start it (without a console window: `CREATE_NO_WINDOW`). The task runs in the person's
  session (`InteractiveToken`), never as a service in session 0: `devtabd` starts the browser on the person's desktop
  and hands it the foreground. The Native Messaging host is one manifest in the state folder, named in each browser's
  key under `HKCU\Software\…\NativeMessagingHosts`; Firefox's has a form of its own and is a second file, in the
  folder's `firefox\`, named in `HKCU\Software\Mozilla\NativeMessagingHosts`. `install-host --remove` deletes those
  keys, and a `NativeMessagingHosts` that writing them created once it is left empty.
- `devtabd.exe` is a program of the Windows subsystem: the task shows no console window (a program of the console
  subsystem would get one for as long as it runs, and closing it would end the companion). From a terminal it
  attaches to the terminal's console, so `devtabd --foreground` prints there, but the shell does not wait for it:
  `start /wait devtabd --foreground` in `cmd`, `Start-Process -Wait -NoNewWindow devtabd --foreground` in
  PowerShell (a pipe, as in the tests, always works). Started by the task, its stderr goes to
  `logs\devtabd.stderr.log`, as launchd's and systemd's do. Every child it starts gets `CREATE_NO_WINDOW` (git and
  the hooks git runs, a browser, the stand-ins of debug builds), else each program of the console subsystem among
  them would open a console window on the desktop; the server inside starts its own children so too (OpenIDEA's
  `ide_core::process::prepare`), `devtab-git` among them, whose git shares its hidden console.
- The Task Scheduler restarts nothing that ended: `RestartOnFailure` only retries a start that failed (a missing or
  locked program), not a program that ended with a code or was killed (Windows 10 22H2: neither a task of version 1.2
  nor 1.4 started again after exit code 3 or `taskkill /f`). So the task has a second trigger that starts it every
  minute (a time trigger repeating every minute), which `IgnoreNew` drops while `devtabd` runs: killed, crashed or
  ended by a failed server (`EXIT_SERVER_FAILED`), it is back within a minute — at once when a page or "Open With"
  needs it, through the relay and the helper. A stop the person asked for (`devtab stop`, the tray's Quit) holds, as
  launchd's `SuccessfulExit` and systemd's `on-failure` keep it: the supervisor writes `run\stopped` naming the
  sign-in (its logon session and the system's start), and a start by the task in that sign-in ends at once, until
  `devtab start`, `devtab init` or the relay removes the file, or the person signs in again. A start by the task
  while a supervisor started otherwise runs (`devtabd --foreground` in a terminal) ends at once too, saying nothing.
  So does a `schtasks /run` by hand after `devtab stop`: `devtab start` is the way back.
- The tray's task (`\DevTab.Dev\dev.devtab.menubar`) has the same second trigger, and its program the argument
  `--from-task`: after a crash the icon is back within a minute. Its Quit holds by a marker of its own,
  `run\menubar-stopped` (the same text as `run\stopped`), not the supervisor's: `devtab stop` leaves the tray running
  (its menu starts the companion again), the relay's start must not bring back a tray the person quit, and a Quit
  while the companion is not running writes no `stopped`. A start with `--from-task` in that sign-in ends before
  GPUI, a window or an icon; `devtab menubar on` (and so `devtab init`), `devtab start` and a start by hand remove the
  marker. `run\menubar.lock` (held while the program runs) keeps the repetition from starting a second program
  beside one started by hand.
- `devtab menubar off` and `devtab menubar on` ask the running tray program to quit before they end its task:
  `devtab-menubar --quit` closes the program's message-only window (class `dev.devtab.menubar.quit`, on a thread of
  its own) and waits for the process (`WaitForSingleObject`, 5 seconds at most). The program takes its icon away and
  quits as after its Quit, without stopping the companion or marking a Quit; `schtasks /end` stays the fallback, and
  `on` only ends the task when the program did not quit. A process ended from outside leaves its icon in the
  notification area until the pointer passes over it. Not through `admin.sock`: the tray is a client of the
  supervisor, which may not be running, and would hear of it only at its next look; a window of its own answers at
  once, whatever the supervisor does, and only the person's own programs on the person's desktop find it.
- `devtab init` and `devtab menubar on` register a task again (`schtasks /create /f`) when the Task Scheduler's copy
  is another build's, and leave it alone when it is this build's: an older install gets the new definition without
  removing anything. The copy (`schtasks /query /xml`) is never the same text — its elements in another order, those
  at their default left out, the principal's account a SID, the console's code page — so the two are compared by what
  they set (`crates/devtab-cli/src/task_definition.rs`). A running program keeps running through it: the Task
  Scheduler keeps it as the task's instance (`IgnoreNew` still drops a start, `/end` still ends it).
- "Open With" and links: `devtab integrate on open-with|url` writes the person's classes
  (`HKCU\Software\Classes`: the ProgID `DevTab.Dev.Open`, `Applications\devtab-open.exe`, `OpenWithProgids` of each
  type, the scheme `devtab`) and `off` removes exactly that, then each key the registration had to create (a type's
  key, `Applications` when no program had an entry there) once it is left empty; defaults (`UserChoice`) are never
  touched. The items are folders assembled by `xtask assemble-apps` (`devtab-open.exe` and `devtab-item.txt`).
  Windows names who claims the scheme by command lines (the person's and the machine's): `devtab integrate status`
  and `devtab doctor` count the companion's own registration by the helper its command starts (the path compared
  without regard to case, `/` as `\`), so only another program's is "another application".
- `devtab init` asks the supervisor (`integrate-refresh`) to copy again each helper that is on, recorded, still at its
  place and not the build in `bin\helpers.noindex` — compared file by file, since every build calls itself 0.1.0 and
  the helper has no version of its own; `devtab-open.exe` is linked with `/Brepro` (`crates/devtab-open/build.rs`),
  so a link made again without a change of code gives the same bytes — and to register it again; the note of created keys (`devtab-registry.txt`)
  goes into the new copy, and a registration adds to it rather than writing it anew. A helper that is off is never
  placed, links stopped by cancels stay stopped. On every system (`COPIED_AGAIN_BY_INIT`). On Linux the placed
  desktop entry is not the assembled one (its `Exec=` and `Icon=` name the item's place), so the build's entry is
  compared as placing writes it (`placed_entry`), and the copy is registered with `update-desktop-database`, as by
  `on`. On macOS the whole bundle is compared the same way (its `Info.plist` says 0.1.0 too), copied as `integrate
  on` copies it — the bundle is signed whole (ad hoc, `codesign --sign -` in `assemble-apps`; such a signature
  holds no time, so the same build signs to the same bytes), and the copy file for file keeps that signature — and
  registered again with `LSRegisterURL`, which reads the new bundle at the same path. The menu bar program's
  `DevTab.Dev Companion.app` is not copied anywhere: it runs from `bin/helpers.noindex`, which the install replaces,
  and `init`'s step 2 starts it again.
- macOS and Linux: `devtab init` starts again a companion that runs another build than the `devtabd` its agent
  starts — an install replaced the program under it. On macOS the build is the program's Mach-O UUID (`LC_UUID`,
  which ld64 derives from the program's content; `platform::program_build`), not the version, which is 0.1.0 in
  every build: the supervisor
  reads its own once as it starts and tells it in `status` (`build`, shown by `devtab status --verbose`), `init`
  reads the installed program's. Another build, or a supervisor that tells none (an older build), is stopped as
  `devtab stop` stops it and its agent started (`launchctl kickstart`; `kickstart -k` when it does not stop); the
  same build is left alone, and so is a companion started from a terminal. On Linux the build is not read: the
  supervisor's process is asked whether its program is still the file it started (`platform::program_replaced`: an
  install always writes a new file, and `/proc/<pid>/exe` then names the old one with ` (deleted)` after it), so a
  replaced program is started again whatever its build (`systemctl --user start`; `restart` when it does not stop),
  and one in place is left alone, as is a companion started from a terminal. On Linux "started by `systemd --user`"
  (`status.started_by`) means that the supervisor runs in the cgroup of the companion's unit (`/proc/self/cgroup`,
  `…/dev.devtab.companion.service`): a process keeps its cgroup when its parent ends, so a companion started from a
  terminal stays in the terminal's even once the person's `systemd --user` took the orphan in (its parent is then
  named `systemd`, which was the sign before). The environment is not asked: systemd's variables reach what its
  units start unless a program takes them out (`$MANAGERPID` a terminal the desktop started, `$SYSTEMD_EXEC_PID` the
  shells of GNOME Terminal). The tests' stand-in tells a debug `devtabd` its cgroup with `DEVTAB_CGROUP`. On Windows
  the build is not read yet. A
  connected page's relay starts the agent as soon as the companion is gone (`devtab-host`'s kickstart): a
  process that answers instead of the stopped one counts as stopped, it is the installed build already.
  `packaging/install-dev.sh` starts a companion that runs on macOS again after it replaced the programs (`devtab stop`,
  `devtab start` of the installed build) and says whether another process answers then; one stopped before stays
  stopped. After the copy, not before as on Windows: macOS replaces a running program (a new file under the same
  name), and the relay's start that may come between the stop and the start must find the new `devtabd` — a stop
  before the copy was undone at once by the relay, with the old program.
  `packaging/install-dev.sh --no-menubar` over an install with the menu bar program takes it away there too, as on
  Linux and Windows: `devtab menubar off` of the new `devtab` (the launchd agent `dev.devtab.menubar`: the program
  ends and does not start at login), its process ended when it was started by hand, then `DevTab.Dev Companion.app`
  — before the companion is started again, whose `devtab start` would start the agent. The agent's file without the
  bundle counts too: an earlier `--no-menubar` made `helpers.noindex` again without it and left the agent behind.
- `devtab-open.exe` is a program of the Windows subsystem, so Explorer starts it without a console window. From a
  terminal it attaches to the terminal's console for its messages. A batch file and `start /wait devtab-open …`
  wait for it and give its exit code; an interactive `cmd` and PowerShell's `&` do not wait, and `cmd`'s `>`, `2>`
  and `|` do not reach it (in PowerShell, `… | Out-String` or `Start-Process -Wait -NoNewWindow` do; a program's
  pipes, as in the tests, always do). Once the supervisor accepts an
  opening it lets the browser bring its window forward (`AllowSetForegroundWindow`: to the browser's process when
  exactly one has windows on the desktop, to any process otherwise — the browser may not be running yet). Chrome uses
  that; Firefox does not, and `devtab open` in a terminal has no such right to give.
- The browser's window (`sys/windows/foreground.rs`): the page that claimed an opening asks its browser to come forward
  and then calls `page.bringForward`, offered on Windows only; the page's setting decides whether it does. The supervisor
  raises the front window of the browser that started the page's relay, once for the opening and within five seconds
  of it. Windows refuses a program in the background that; then the supervisor registers F24 as a hot key, presses it
  and asks again, as Chromium's `ui::ForegroundHelper` does. This goes round Windows's protection from windows that
  come forward by themselves, which is why the method has those limits.
- The Recycle Bin (`sys/windows/recycle.rs`, only in a release build: a debug build has no Trash, as it has no
  registrar): the shell's `IFileOperation` with `FOF_ALLOWUNDO`, whose progress sink stops the move — nothing
  deleted, `trash-unavailable` — when an item would not go to the bin: without `TSF_DELETE_RECYCLE_IF_POSSIBLE` (a
  network share, a `subst` or removable drive, a bin turned off) or larger than its volume's bin, which the shell
  would delete for good without asking. Its tests use the person's real Recycle Bin with files of their own and take
  them out again; one makes a drive letter with `subst` while it runs.
- The menu bar program is the tray icon in the notification area (`cargo build -p devtab-menubar`, a run of its own as
  everywhere): a program of the Windows subsystem (no console window; started from a terminal it writes there, started
  by its task into `logs\devtab-menubar.stderr.log`), started at sign-in by its task `\DevTab.Dev\dev.devtab.menubar`
  (`devtab menubar on`, from `packaging/taskscheduler/`). Its toasts come under the name GPUI registers once in
  `HKCU\Software\Classes\AppUserModelId\dev.devtab.menubar`; `devtab menubar off` removes it. The window of New
  Scratch… is a tool window above the others (GPUI's `PopUp`).
  `packaging/install-dev.ps1` builds it (a run of its own) and copies it into `bin\` unless `-NoMenubar`; a tray
  program that runs is asked to quit first (`devtab-menubar --quit`, the new build's), else its task is ended, since
  its file is in use. `-NoMenubar` over an install with the tray program takes it away: `devtab menubar off` of the
  new build (task, icon, `AppUserModelId`), then the file. `devtab menubar on` registers no task for a program of an
  older build (`windows::menu_bar_knows_task_keys`: `--from-task --quit --help` answers 0 only from a program that
  knows both keys; an older one stops at the first with its usage and 2). `packaging\uninstall-dev.ps1` takes it off (`devtab menubar off`), asks one still running to
  quit (started by hand), and removes it with `bin\`. Without an install, `devtab menubar on` finds it next to
  `devtab.exe` in a build's `target\<profile>\`.
- Not on Windows yet: capturing the environment from a login shell (Windows has none; `SHELL`, when set, still names
  one), a gentle stop of a child (a job ends at once: no SIGTERM), Authenticode signing and an installer.

Generated, never edited by hand: `docs/commands.md`, `docs/api.md`, `man/`, `completions/`,
`contract/companion-api-v1/` (`cargo run -p xtask -- gen-docs`; the vectors come from `script/golden`).

## Checks

```sh
script/check
```

rustfmt, clippy (pedantic, `-D warnings`), every test, the generated files, `cargo deny`. CI runs the same on macOS,
but for `cargo deny`'s advisories, which change with the advisory database and not with the tree: they have their own
workflow (`.github/workflows/advisories.yml`), on every pull request, on `main` and once a day.
On Linux and Windows CI compiles everything, the tests included, and runs clippy; it does not run the tests there.
It builds the menu bar program on every system, so on Linux it needs the desktop's development packages
([linux.md](linux.md#building)); on Windows the MSVC tools build it as they build the rest.

## Compatibility

```sh
script/compatibility
```

Any two versions with the same major number understand each other (0.x counts as one): a newer one reads everything an
older one wrote, an older one leaves out what it does not know, says so and keeps it, and a page and a companion of
different versions work together, each without what the other lacks. The rule, and what it asks of a change, is in
`AGENTS.md`; this is how it is checked.

- `compatibility/releases.toml` is the one list of the released versions. The script fails while a published release is
  not in it.
- `compatibility/config/` holds, for each release, everything a person could have in `config.toml` with it, and in
  `next.toml` the same of this tree. The tests of `crates/devtabd/src/config/later.rs` read every record, put a word of
  a later version at every place of `next.toml`, and hold what this version writes by itself to the names in the records
  of the releases that refuse an unknown one.
- `script/compatibility` downloads the archives of every release (checked against the `SHA256SUMS` whose own sum is in
  the list) and runs them with this tree's programs on one state: a project, its history and labels, scratches, commit
  messages, the terminal, the browser profile. Each release starts on its record. A state made by each release is read
  by this version with nothing lost, and, from 0.2.0 on, by that release again, there and back; so is a state this
  version made. Then every state file gets a word of a later version, which has to be there after this version has
  written the file. Each version runs in a throwaway home (`scripts/compatibility/world.py`), beside a companion in use
  and without touching it.
- It also compares the page's API of each release (`contract/`, from its tag) with this tree's: what an older page sends
  is taken, what it reads is there, and what this page sends to an older companion that does not take it is in
  `compatibility/additions.txt` with what happens then. `script/compatibility --api` does this part alone.

CI runs it on Linux for every pull request, and the release workflow with the draft's own programs before anything is
published.

Right after a release is published, in a commit of its own: copy `compatibility/config/next.toml` to
`compatibility/config/<version>.toml` when it differs from the last record, and add the version to
`compatibility/releases.toml` with the sum of its `SHA256SUMS` (`shasum -a 256 SHA256SUMS`), `reads-newer = true` and
`refuses-unknown = false`. Until then CI is red.

## The server inside `devtabd`

`openidea-server` 0.1.44 (Apache-2.0, [OpenIDEA](https://github.com/l0ng-ai/openidea)) is built from its source as part
of the companion and runs inside `devtabd`: one process (D51). Where it comes from is the `rev` of its crates
(`ide-host`, `ide-language`, `ide-tools`, `ide-dap`, `ide-sdk`) in the workspace's `Cargo.toml` — one commit, recorded in
`Cargo.lock`; it brings its fork of `sqlx` as a second git source. `devtab_server_client::pin` names the same commit,
version and protocol, and a test of `devtab-server` fails when they part. The first build fetches both repositories
from GitHub and takes minutes; the build output takes about 10 GB. Cargo fetches them with the git program
(`.cargo/config.toml`: `net.git-fetch-with-cli`), so that first build needs `git` on `PATH` and GitHub reachable the
way that git reaches it: anonymous https, or the machine's own rewrite of `https://github.com/` to SSH with its key.

How it runs (`crates/devtab-server`, `crates/devtabd/src/server.rs`):

- the companion's own start-up instead of upstream's program: the same loop (`Host::new`, `Dispatcher::standard`,
  `rpc::serve`) on a thread `openidea-server` with a runtime of its own, over an in-memory channel the client speaks
  as it spoke to a process's stdio; no login shell, no change of `PATH`, no `OPENIDEA_TRUSTED_ROOT`, no
  `process::exit`, `project_environment: false`; its records go to the supervisor's own debug log,
  `logs/devtabd.log` (one `tracing` subscriber for the whole process, `crates/devtabd/src/logging.rs` and
  `crates/devtab-log`; targets `ide_*`, from `warn` by default); `OPENIDEA_LOG` in its environment is read only by
  the test helper `devtab-server-stdio`;
- its environment is the process's: `devtabd` makes its own environment the server's set (`setup::ServerEnv`: the
  fixed `PATH`, `HOME`, `TMPDIR`, `LANG`, `OPENIDEA_SERVER_HOME`, `OPENIDEA_SKIP_SHELL_ENV`, `OPENIDEA_LIFECYCLE_DONE`,
  `OPENIDEA_LOG`, `OPENIDEA_GIT` unless `[server] git = "direct"`, and the system's own `__CF_USER_TEXT_ENCODING`)
  once, first thing in `main`, while it has one thread (`sys::replace_environment`). It reads `config.toml` just
  before, for `[server] git`, and only then sets the environment;
- its git (D52, `crates/devtabd/src/server_git.rs`): by default `OPENIDEA_GIT` names `devtab-git` next to `devtabd`,
  a link to `devtab` (`packaging/install-dev.sh` makes it), which sweeps the descriptors and execs the first `git` on
  the server's `PATH`; with `[server] git = "direct"` the server finds `/usr/bin/git` itself. Without `devtab-git` the
  server is `refused`. Cargo builds no link: after `cargo build`, `ln -sfn devtab target/debug/devtab-git` (the tests
  and `devtab-probe` make it when missing); What the supervisor needs of the environment it was started with — `SHELL`, `USER`,
  `LOGNAME`, `TMPDIR`, `SSH_AUTH_SOCK` for its own git and the login shell, the stand-ins of a debug build — it reads
  from `env::inherited`, and the programs it starts without composing their environment (a browser, the confirmer
  and the registrar of a debug build, `lsregister`) get that environment back;
- its library keeps state for the whole process (counters, caches, its own runtimes): the server starts once per
  process and is never restarted in place. A panic on its thread, its loop ending by itself, or no answer within 15 s
  to a request for its commands after a command took longer than 30 s ends `devtabd` with exit code 70, the reason in
  the debug log and the journal (`companion` `stop`); launchd (autostart) or the relay (the next page) starts it again.
  Failures in a row are counted across processes in `server-failures.json` (`crates/devtabd/src/restarts.rs`): a
  `devtabd` started within 1, 2, 4 … 60 seconds of the first, second, third … failure waits out the rest before it
  starts its server, its sockets open and the server `restarting` meanwhile (pages connected then are told
  `server.restarted` once it is ready, `Supervisor::server_ready`); a server that ran longer than a minute
  before it failed, or a failure more than ten minutes after the previous one, starts the count again.
  A single command over 30 s is refused as before (`internal`). A debug build's server panics on purpose when
  `DEVTAB_TEST_PANIC_MS` is in `devtabd`'s environment (the tests of that path), that many milliseconds of its clock
  after the start (with `DEVTAB_TEST_CLOCK`, when the test moves the time). To see the same in a release build,
  turn on debug assertions for `devtabd`'s own crate only (the server's crates stay as released):
  `cargo build --release --config 'profile.release.package.devtabd.debug-assertions=true' -p devtabd -p devtab-host
  -p devtab-cli -p devtab-open`, then start that `devtabd` in a temporary `HOME` with `DEVTAB_TEST_PANIC_MS=4000`: it
  ends with exit code 70.

The debug build's linker warns `__eh_frame section too large (max 16MB) to encode dwarf unwind offsets in compact
unwind table`: the debug `devtabd` has about 30 MB of unwind tables, and for the functions whose entry lies past
16 MB the compact table cannot point at it, so the unwinder finds it by scanning the section — a panic there is
slower to unwind, not lost. The release build's tables are about 5 MB and it does not warn.

Tests that need the server always run. Each one runs it in a process of its own — `devtab-server-stdio`, the same
start-up over stdio, given the same environment — because the library's counters are shared by the whole process:
the golden answers (`crates/devtab-server/tests/golden.rs`, the answers in
`crates/devtab-server-client/tests/golden/0.1.44/` and the writes of files in `0.1.44-writes/`), the EditorConfig probe
(`crates/devtab-server/tests/editorconfig.rs`), F13 on a hostile repository (`crates/devtabd/tests/git_hostile.rs`),
the contract vectors (`crates/devtabd/tests/contract.rs`), writing files byte for byte
(`crates/devtabd/tests/files_write.rs`) and the history (`crates/devtabd/tests/history.rs`); a supervisor built inside
a test gets that server through `common::stdio_server`. `devtab-server-stdio` is built with the workspace (`cargo test
--workspace`, or `cargo build -p devtab-server`); a test of `devtabd` alone finds it next to `devtabd`. The true
in-process path is tested where one server per process is certain: `crates/devtabd/tests/server_in_process.rs` (its
own `main`: the environment, what a program the server starts sees, compared with a server process) and the
end-to-end tests with the built `devtabd` (`crates/devtabd/tests/e2e_browser.rs`, a panicking server among them).

### Raising the pinned commit

With a companion release, in this order:

1. The new commit in `Cargo.toml`: the same `rev` for each of the server's crates, and in
   `crates/devtab-server-client/src/pin.rs` (`UPSTREAM_COMMIT`, and `SERVER_VERSION` / `SERVER_PROTOCOL` when they
   changed). Compare upstream's `crates/ide-host/src/bin/server.rs` at the new commit with `devtab_server::serve`
   and carry over what changed in the loop, never what only a process of its own does. Update the three files in
   `licenses/openidea-server/` (`LICENSE`, `NOTICE`, `THIRD_PARTY_LICENSES.md`) byte for byte from upstream at the
   new commit (`git -C <a clone of OpenIDEA> show <commit>:<file>`).
2. The server's dependencies at the versions it was tested with, from upstream's `Cargo.lock` at that commit
   (cargo would otherwise take the newest, some younger than two weeks):

   ```sh
   git -C <a clone of OpenIDEA> show <commit>:Cargo.lock > /tmp/upstream.lock
   cargo run -p xtask -- seed-lock /tmp/upstream.lock     # adds its packages to Cargo.lock
   cargo metadata --format-version 1 > /dev/null          # resolves: keeps those versions, drops what is unused
   ```

   `seed-lock` leaves a package out where the workspace has a version of it that Cargo can keep only one of (the
   workspace's exact versions win). Then compare `Cargo.lock` with upstream's (every third-party package at
   upstream's version but those) and check that no version is younger than two weeks. GPUI holds three of the
   server's packages at other versions than upstream's, because the lock has one version of each for both: with gpui
   0.3.0 and gpui-component 1.1.0 these are `async-task` 4.8.0 (upstream: 4.7.1), `notify-types` 2.3.1 (2.1.0) and
   `unicode-properties` 0.1.3 (0.1.4).
3. The toolchain: `rust-toolchain.toml` no older than the highest `rust-version` any package of the tree declares,
   and the workspace's `rust-version` the same as `rust-toolchain.toml` (D61: the companion is a program, it declares
   what it is built with).
4. `cargo deny check`: new licences or advisories are the owner's decision. The advisories ignored in `deny.toml`
   are looked at again with every raise of the commit and when a fix turns two weeks old; `cargo deny` itself warns
   about an ignored advisory that no longer matches anything. At the commit pinned today the server's plugin
   runtime stands above upstream's `Cargo.lock`: `wasmtime`, `wasmtime-wasi`, `pulley-*` and `wasmtime-internal-*` at
   49.0.7 and `cranelift-*` at 0.136.7 (upstream: 49.0.5 and 0.136.5), the fix of RUSTSEC-2026-0566 to 0573 and 0587
   taken once it was two weeks old. The next raise of the commit looks at this difference again and drops it where
   upstream's lock has caught up. The 49 line has no fix of RUSTSEC-2026-0633 to 0643 and 0646 to 0648 (fixed in
   48.0.11, 50.0.4 and 51.0.1, published 2026-12-04): `ide-plugin` asks for `^49.0.4`, so they are ignored until
   OpenIDEA raises wasmtime itself. Upstream did at `32fa8b6` (51.0.1, 2026-12-05); a raise of the commit to it or
   later drops those entries. They are not reachable meanwhile: the server starts its plugin host, but no plugin is
   ever installed, linked or trusted, so no guest code is compiled or run (`deny.toml` says why).
5. `script/golden`, review the diff of the answers and the vectors; the contract tests; and a read of what the new
   server allows in restricted mode.
6. The companion's own watching (`crates/devtab-watch`): `src/watch.rs` and `src/rules.rs` are derived from
   upstream's `crates/ide-vfs/src/watch.rs` and `rules.rs`. Read what changed in those two files between the old and
   the new commit (`git -C <a clone of OpenIDEA> diff <old> <new> -- crates/ide-vfs/src/watch.rs
   crates/ide-vfs/src/rules.rs`) and carry the fixes over. The commit in each file's header stays the one it was
   taken from; a fix carried over later is named in `CHANGELOG.md`.
7. Where the server starts programs that the restricted mode reaches: today only git, from `ide_vcs::cli`, and
   both places take it from `detected_git()` — read that function again: `devtab-git` works only while the server
   takes `OPENIDEA_GIT` when it names a file (a link to one included), keeps it for the whole process and runs it
   with git's arguments, and the server's `PATH` lookup is what `devtab-git` repeats (`docs/security.md`, the
   server's children; `crates/devtabd/tests/server_git.rs` fails when git stops going through it). Anything new
   there — another program, or git that runs code of a repository — is closed before the raise lands.

## Tests

**Windows (D60):** the golden answers (`crates/devtab-server/tests/golden.rs`) and the contract vectors
(`crates/devtabd/tests/contract.rs`) are taken on macOS and Linux, with unix paths, and are not compared on Windows:
there the golden tests are ignored with that reason, and the contract test makes every call and parses every answer
but prints that it leaves the vectors uncompared. They are the check of macOS and Linux.

No test depends on the machine's speed. A test checks what happened — the result, the count, the order — never that
it happened within some time, and it moves a clock instead of waiting for time to pass:

- time in `devtabd` goes through its clock (`crates/devtabd/src/clock.rs`): rate limits, back-off, the waits for a
  claim, the time limits of git, hooks and the login shell. A supervisor built in a test runs on a `ManualClock`
  that moves only when the test says;
- the tests that run the real programs (the probe's isolated companion, `crates/devtabd/tests/e2e_*.rs`, the relay's
  tests, `devtab run`'s) give a debug build a clock in a file, `DEVTAB_TEST_CLOCK` (`devtab_companion_api::test_clock`:
  a still time, or the system clock ahead by some milliseconds); a release build never reads it. The server's panic on
  purpose (`DEVTAB_TEST_PANIC_MS`) is timed on that clock, and so are `devtab run`'s waits after the program's end
  for its output and for the copy to reach the companion: on a still clock they end only when the program's terminal
  closed and the end was sent;
- a wait for something that must come polls for it with a guard only against a hang, `PATIENCE` (120 s: the
  tests' `common` modules, the probe's `port::PATIENCE`), never a shorter one;
- the companion's own watching takes its batches and its clock as parameters: its tests feed batches by hand
  (`HistorySource::watched`) and move the `ManualClock`; only the tests named for the real watcher wait for an event,
  by polling with `PATIENCE`. A supervisor that runs the real server with the companion's own watching runs on the
  system clock (`tests/history_watch.rs`, the contract test): the server's points carry the system's time, and the
  feeds serve them only when older than the moment the watching began — a clock of the test's would put every real
  point of the server after it;
- what the server does in the background is waited for by its own word, not by the moment of asking: it indexes an
  opened project on a thread of its own and answers `find_files` from what it has indexed so far (an empty list at
  first), so the golden answers and the contract vectors ask only after its `indexState` event with
  `indexing: false`;
- a pause that keeps to one of the companion's rates (the probe's pacing between saves and openings) stays: a slower
  machine only waits longer.

- `crates/devtabd/tests/policy.rs` — one test per refusal, on a fake server that records every command it gets
  (a refused request must not reach it).
  Its module `classes`: class × method × channel (`terminal-cwd`, `terminal-other`, `browser`), outside and inside
  trusted folders; one `not-found` for every refusal of `project.requestAdd`; nested roots and worktrees.
  Its module `writes`: each rule of the write policy against each write method (both ends of a rename), the copies
  before each write, sessions, conflicts, the race before the write and the check after it, disk and budget, rates,
  the Trash seam on scripted Trashes, the project's settings layer (S8).
  Its module `history`: restore through the write policy and S6 (symlinks, gone files seen or not seen as regular
  files), the copy "Before restore" and undoing a restore, the baseline, the reconciliation after a stop and its gap,
  the top-up beyond 400 paths and the server's other limits, secrets and patterns left out, the budget, purging
  (asked, confirmed, declined, `--yes`, a removed project; only the project's folders removed), exclude and include,
  each point's `content` against what `history.content` and `history.restore` answer (every source of points) and a
  gone file with only `Deleted while away` and commits in `history.project.deleted`. The tests of the server's
  history's way (the top-up, its points served whatever their time, no `Saved` of the companion) build their
  supervisor with `[history] watch = "server"` (`Harness::mine_server`).
  Its module `pause`: one row per write method of `PAUSED_WRITES` (`paused`, nothing reaching the server, the disk or
  the copies), reads while paused, making a project read-only and removing it while paused, the page pausing but
  never resuming, `devtab status`/`doctor` and the journal, the pause kept across a restart of the supervisor.
  The history's background work runs when a test says so (`Supervisor::run_history_jobs`); `devtabd` runs it on a
  thread of its own.
- `crates/devtab-watch` (`cargo test -p devtab-watch`) — the watching derived from the server's, with its tests
  (those of the system the build is for: one only for Windows, one only for Linux) brought to the rule above: a wait
  for an event polls with `PATIENCE`, "this event did not come" is checked behind a later one that did; the pure
  `wait` that closes a batch, a rescan from a lost event, an error and a full queue (a fake watcher), `.ignore` not
  read, the reason of a limit without a folder, and the walk by the rules of the watching.
- `crates/devtabd/tests/history_own.rs` — the companion's own watching on a fake server and the manual clock,
  batches fed by hand: a change, the same bytes again, a new file, a deletion (of a folder too), a folder that came in
  one rename, a rename by the system (no link), what the rules leave out never opened, binary and large files without
  text, a symlink in place of a file, a file that cannot be read now, two seconds between points of one file, groups
  and their continuation, 12,000 paths in parts, no room and the reserve (the baseline's too), an early retention, the
  page's writes (`Saved`, renames and deletes that give no `Deleted`, a pass that meets a write of the page), the
  cut of the server's points at the moment the watching began, a log without paths, and one test with the real
  watcher.
- `crates/devtabd/tests/history_check.rs` — the check of a whole project against its index: the first walk, the
  start with and without an index, a file read only when its size or time changed (or too close to tell), lost
  events, too many waiting paths, a burst, the hourly check and a sleep, the last check's findings, the watching mark,
  and the invariant on 200 random steps (every changed file's latest point holds its bytes).
- `crates/devtabd/tests/history_watch.rs` — the real watcher and the pinned server, on the system clock: a change
  outside, 700 files moved in at once (one group), a deletion and a restore from the last version, a save from the
  page recorded once, changes made while stopped found by the index, a project the server did not open, the server's
  points from before the switch still served, and `watch = "server"` as before.
- `crates/devtabd/tests/history_report.rs` — the history's report on a fake server and the manual clock: a batch
  above 500 with the files left without a version, a batch the full queue dropped, a gap's cause after a stop, a run
  without one and a failed server, a project opened after its settings layer was refused, the answer of `devtab
  history report` for one project and for all, and a reset.
- `crates/devtabd/tests/history.rs` — with the pinned server and `[history] watch = "server"` (the way kept for one
  release): probe К3 again with the companion stopped in between
  (nothing is lost), a CRLF file restored from an "External change", 700 new files at once all with a point, a purge
  that empties the project's history folders while the server opens the project again, each point's `content`
  against `history.content` and `history.restore` (a commit that deleted a file included).
- `crates/devtabd/tests/files_write.rs` — saving with the pinned server: CRLF, a byte order mark and `windows-1252`
  kept byte for byte, `not-encodable`, `conflict`, `.editorconfig` ignored, create, folders, rename.
- `crates/devtabd/tests/line_separator.rs` — the line ends of new files with the pinned server (D60): each value of
  `[server] line_separator` on each system (`system` resolved by the companion, so the Windows branch runs on macOS
  and Linux too: `devtabd::new_line_ends_on`, `Supervisor::set_line_ends_windows`), files that exist keeping theirs,
  an empty file, and the order `.editorconfig` > `.gitattributes` (`* text eol=…`, by path, `text=auto`) > the
  project's layer > the setting. That the setting reaches the server's settings and changes from the next start
  (`devtab server line-separator`, `devtab doctor`): `crates/devtabd/tests/e2e_browser.rs`.
- `crates/devtabd/tests/locations.rs` — every rule of the trusted folders' guard, symlinks, names, removing a folder.
- `crates/devtabd/tests/confirm.rs` — confirmations on `ScriptedConfirmer`: answers, limits, cancel, what is shown.
- `crates/devtabd/tests/env.rs` — capturing the environment with a stand-in login shell; `devtab env keep` and
  `path-add` and their refusals.
- `crates/devtabd/tests/git_write.rs` — commit, rollback, undo with the companion's own git on the fixture: what a
  hook sees (environment, descriptors, the temporary index), whole files and hunks with the person's index kept,
  CRLF, no final newline, shifted hunks, hooks that pass, fail, miss a tool or hang, `runHooks: false`, identity,
  signing with a stand-in signing program, locks, stale selections, a repository whose configuration names programs.
  git there never reads the machine's configuration: `Harness::git_isolated` gives the companion's git the test's
  home folder and no system file; `common::plain_git` does the same for the test's own git.
- `crates/devtabd/tests/git_push.rs` — the push, only ever to a bare repository in the test's folder (`file://`):
  the upstream and `--set-upstream`, the rules that choose a remote, several remotes, a detached HEAD, a stale page,
  not a fast-forward, a server hook, a failing `pre-push`, a push that wants to ask (a stand-in `ssh` through
  `core.sshCommand`, no network: what it sees — no askpass, no input, no terminal), credentials redacted in the
  stream, the errors and the journal, the first push and its permission (scripted window, `devtab push-allow`, a new
  address, forgotten on read-only, untrust, remove, `devtab push-forget`), the bounded list of `git.outgoing`, the
  rate, cancel, the time limit. The refusals before any git runs are the module `push` of `tests/policy.rs`.
- `crates/devtabd/tests/git_hostile.rs` — the pinned server's reads of a view project with a hostile repository
  configuration run nothing (F13), nor the supervisor's own reading of the branch's upstream (`project.state`).
- `crates/devtabd/tests/children.rs` — a program the supervisor or the server inside it starts sees only descriptors
  0–2.
- `crates/devtabd/tests/server_in_process.rs` — the server inside the test's own process, started as `devtabd` starts
  it (no test harness): the environment made the server's while the supervisor's own reads stay, and what a program
  the server starts sees, compared with a server process.
- `crates/devtabd/tests/server_git.rs` — the server's git in both ways of `[server] git`, each in a process of its
  own holding a pipe without close-on-exec: through `devtab-git` git sees descriptors 0–2, directly it sees the pipe.
  `DEVTAB_TIME_SERVER_GIT=<runs>` also times `vcs_log` and `vcs_status` both ways. A `devtabd` without `devtab-git`
  (refused, `devtab doctor`, the switch and the restart): `crates/devtabd/tests/e2e_browser.rs`; the golden answers
  through `devtab-git`: `crates/devtab-server/tests/golden.rs`.
- `crates/devtab-cli/tests/help.rs` — every command and flag has help and examples; `--help` snapshots
  (`DEVTAB_UPDATE_SNAPSHOTS=1` writes them).
- `crates/devtab-cli/tests/cli.rs` — `devtab` against a temporary `HOME`, a stand-in `launchctl` and a stand-in
  login shell.
- `crates/devtab-cli/tests/run_program.rs` — `devtab run` with `sh -c` and `printf`/`head` only: without a companion,
  and against a stand-in supervisor that records the mirror's frames or reads none of them.
- `crates/devtabd/tests/terminal_mirror.rs` — the mirror of `devtab run` on a socket pair: who may open one, the frames
  that feed a person's session, a gap, the terminal turned off, a bad frame.
- `crates/devtabd/tests/terminal_lost.rs` — sessions without a view on the stand-in PTY and the manual clock, wall and
  awake (`ManualClock::advance_asleep` moves only the wall): the clock from the last view, the setting from `devtab`,
  the menu bar and the page, the lease of a connection's attachments, the limit, the fields and the journal.
- `crates/devtabd/tests/open_with.rs` — `open.sock` on a socket pair (the one request and each refusal, the mode by
  place, `via` and the journal, the page told, the browser started), and `devtab integrate on|off|status` of both
  entries on fake roots with a scripted registrar (what is copied, which call is made, `off` undoes exactly `on`, in
  either order).
- `crates/devtabd/tests/links.rs` — links on `open.sock`: one test per row of the table of attacks a link can try
  (a project's file without a window, a secret `not-found` like no file, a file that runs by itself refused, symlinks,
  outside the projects refused or asked in a scripted window and opened read-only, big and binary files, the flow
  limits, one window at a time, three cancels), hostile links, the journal.
- `crates/devtabd/tests/e2e_open.rs` — the built `devtab-open --file --` and `--url --` against a running `devtabd`
  in a temporary `HOME`: a page through the relay claims and saves; with no page, the scripted fake browser is
  started; a sandboxed helper and another program on the socket are refused; a supervisor that is not running is
  started through a stand-in `launchctl`; a link to a project's file opens, the rest is refused. Needs the
  workspace's binaries (`cargo test --workspace`), no server.
- `crates/devtab-open/tests/helper.rs` — the helper's arguments and links (hostile ones refused before anything is
  sent), its sentence when the companion cannot be started, and both bundles' `Info.plist` read with `plutil`
  (document types, rank `Alternate`; only the scheme `devtab`; `LSUIElement`). The Apple-event mode is never started
  by a test: it runs only inside a bundle, started by Launch Services.

- `crates/devtab-update` (its unit tests) — the statement against `tests/fixtures/update/statement.txt`, every refusal
  of a statement, a signature, a manifest's file and a `.update` file, each row of the table of when to leave a source
  for the other in both orders through a scripted transport (timeouts and failed names are what the transport reports,
  nothing waits), and over real connections to a loopback server: both sources, what a request carries, a closed
  port, TLS, a body that breaks off. Keys are made at run time; no request leaves the machine.
  The installation in a temporary state folder with a stand-in service manager, supervisor and clock: each way of
  swapping, each rollback, each refusal, a helper that dies at each point and what the next start does;
  `crates/devtab-cli/tests/update_apply.rs` runs the real helper against such a folder and moves its clock
  (`DEVTAB_TEST_CLOCK`) past the health wait.
  `crates/devtabd/tests/update.rs` — the supervisor's side on the manual clock and a scripted `UpdateSystem` (signed
  releases through a scripted transport, the hand-over and the exit only recorded): the schedule and a run of
  failures, each mode, each kind of "busy" holding the installation and its end letting it go, a version asked about
  again before it is installed, what never installs, the next start, the settings, the journal's lines.
  `crates/devtab-cli/tests/update.rs` — `devtab update …` against the real programs of the debug build and a loopback
  stand-in of both sources: each exit code, with the supervisor and without it, and the whole update end to end with
  a stand-in service manager on `PATH`. The debug build's stand-ins: `DEVTAB_UPDATE_BASE` (the loopback sources),
  `DEVTAB_UPDATE_TEST_KEY` (the key the run signs with), `DEVTAB_UPDATE_TEST_RELEASE=1` (a release build, its
  signature too), `DEVTAB_TEST_COMPANION_VERSION` (the version `devtabd` says on `admin.sock`); a release build reads
  none of them.
- `crates/devtab-update/tests/release_scripts.rs` — the release's scripts held to the crate: what `statement.sh`
  writes and `sign.sh` signs for an archive of each platform is what the crate builds, reads and verifies, a key not
  committed signs nothing, and the table `update-keys.sh` writes is its PEMs. In a stand-in tree with keys made for
  the run; it says SKIPPED without OpenSSL 3 (or python3), and on Windows. The rest of the scripts (publishing,
  reading back) run in `scripts/release/update/selftest.sh` ([Releasing](#releasing)).

- `crates/devtab-probe/tests/isolated.rs` — the tool against a real `devtabd` in a temporary home: `hello` and
  `call`, and with the pinned server the automatic scenarios (`state`, `refusals`, `read-write`, `commit`,
  `history`, `open-file`, `link`, `limits`, `push-local`, `read-docs`): each passes but for the checks listed there as known
  findings about the companion; the report holds no file content, no whole token, no home path.
  `crates/devtab-probe/tests/fake.rs` — against `devtab-probe-fake-relay`: a method missing from `welcome` skips a
  scenario, scenarios that ask run with answers from a file, the report's two files.

**The contract vectors and the server's golden answers are a check of macOS and Linux** (D60): they are taken on
the fixture with neutral paths (`script/golden`) and compared on those systems only. On Windows the tests that compare
them are skipped with the reason said; there is no second set for Windows.

Throwaway folders go to `.state/test-tmp/` (ignored by git) and are removed by the tests. git in the tests runs only
in repositories made there, never with the machine's configuration, identity, hooks, helpers or keys. No test uses
the real Trash: `file.delete` is tested on scripted Trashes (`Supervisor::set_trash`). No test runs the real login
shell: every `devtabd` a test starts gets `SHELL` pointing to a stand-in script, and a supervisor built inside a test
runs no shell unless given one.

## Running it by hand

```sh
cargo build
ln -sfn devtab target/debug/devtab-git                          # the server's git, once (the install makes it)
HOME=$PWD/.state/try/home target/debug/devtabd --foreground     # a temporary HOME
HOME=$PWD/.state/try/home target/debug/devtab status
```

With a temporary `HOME`, put the allowed origin into its `Library/Application Support/DevTab.Dev/host.toml`
(`devtab install-host --dev --extension-id <id> --browser-dir <folder>` writes it). Start `devtabd` with `SHELL` set to a stand-in script if you try `devtab env capture` or `devtab init`
there, so that your own shell's startup files are not run.

## The menu bar program's two implementations

`devtab-menubar` is built one of two ways, chosen by a Cargo feature (D57):

- **`gpui`, the default** — `src/app/`: a GPUI application (`gpui`, `gpui_platform` and `gpui-component` from
  crates.io, pinned together: gpui-component 1.1.0 pins `gpui =0.3.0`; raise the three together), the status
  item inside GPUI's loop, a Settings window, the shortcut "Open File in DevTab.Dev…" (`global-hotkey`, whose
  `keyboard-types` is `muda`'s). Its settings: `menubar.toml` in the state folder.
- **`appkit`, the alternative** — `cocoa::run`: the first implementation, the same menu on Cocoa's own loop, no window
  and no shortcut. Kept, not developed further, so that a build can fall back to it:

  ```sh
  cargo build -p devtab-menubar --no-default-features --features appkit
  cargo clippy -p devtab-menubar --no-default-features --features appkit --all-targets -- -D warnings
  ```

  With both features the GPUI one runs. `xtask assemble-apps` and `packaging/install-dev.sh` package whichever
  `target/<profile>/devtab-menubar` was built last.

Both share `model.rs`, `client.rs`, `worker.rs` and the notifications, the about panel and the logs folder of
`cocoa.rs`.

**Built in a run of its own.** GPUI turns on features of crates the companion shares with it — serde_json's
`preserve_order` above all — and Cargo unifies a package's features across everything one run builds. Built together,
`devtabd`'s JSON (and its tests) would depend on the menu bar's dependencies. So the workspace's `default-members`
leave `devtab-menubar` out (`cargo build` and `cargo test` without `-p` skip it), `script/check` tests it in a second
run (`cargo test -p devtab-menubar`), and `packaging/install-dev.sh` builds it with a `cargo build` of its own. Do
the same by hand: never `-p devtabd -p devtab-menubar` in one command when the result is used. The tests do not
depend on it: they compare JSON parsed, or printed with its keys sorted (the golden answers and the contract's
vectors), so `cargo test --workspace` in one run passes as well.

**Looking at it without installing.** `HOME=$(mktemp -d) target/debug/devtab-menubar --settings` runs the built
program against an empty home (no companion: the icon is dimmed) with its Settings window open; a bare binary prints
notifications on its standard error instead of posting them. A second copy shows what a refused shortcut looks like
(the first holds ⌃⌥⌘O).

## Releasing

A release is a tag. Raise the version in `Cargo.toml` (`[workspace.package]`) and `Cargo.lock`, give it its section
`## <version>` in `CHANGELOG.md`, commit, then:

```sh
git tag -a v0.2.0 -m "0.2.0" && git push origin v0.2.0
```

`v<major>.<minor>.<patch>` is a release, `v<major>.<minor>.<patch>-beta.<n>` a pre-release (marked so on GitHub).
`.github/workflows/release.yml` then runs six jobs:

1. **secrets** — the tag is the workspace's version and has its changelog section; no secret in the history
   (gitleaks). The run's summary says what the builds are given.
2. **build** — the five archives (`script/package`; Windows may fail without stopping the release, which then goes
   out without it), each a release build (`DEVTAB_RELEASE=1`) given the update's addresses: `DEVTAB_UPDATE_GITHUB_REPO`,
   this repository, and `DEVTAB_UPDATE_SERVICE_URL`, the repository variable below (`crates/devtab-update/build.rs`
   fails the build on a value that is not one), and the product's links (below). macOS is signed and notarized with
   the six `APPLE_*` secrets.
3. **release** — the archives (`scripts/release/draft.sh`), the install script (below), `SHA256SUMS`, the notes, a
   build provenance attestation of each archive built here and of the script, and the GitHub release as a **draft**.
   Without a macOS archive the release stops here and waits (below).
4. **install-smoke** — on `macos-15` and `ubuntu-24.04`: the draft's `install.sh` run with the draft's archives
   (`DEVTAB_INSTALL_FROM`) in a temporary home with `--no-init`, twice, `devtab --version` checked, then
   `devtab uninstall` (`scripts/release/install/smoke.sh`). When it fails nothing is published.
5. **compatibility** — on `ubuntu-24.04`: the draft's programs with those of every released version on one state
   (`script/compatibility`, "Compatibility" above). When one does not read what the other wrote nothing is published.
6. **publish-update** — in the Environment `releases`, after both: the update (below), then, last and always, the draft
   becomes the published release. Then the version goes into `compatibility/releases.toml` ("Compatibility").

Where a release stands, from which commit, who built what, whether it is signed and notarized, whether the update went
out, and what to do next:

```sh
scripts/release/status.sh 0.2.0
```

### When GitHub has no Mac

GitHub's Macs are not always to be had: a macOS job then fails after a while without having run. The release does not
fail with it. Its draft has the Linux and Windows archives and waits, titled *(waits for …)*. Only people who may
write to the repository see a draft; `releases/latest`, the install script and the companions' update stay with the
version before. It waits as long as it takes and is never published by itself. One of three things ends the wait:

- **GitHub has Macs again.** Actions › the tag's run › *Re-run failed jobs* (`gh run rerun <run> --failed`), within
  GitHub's 30 days. What is on the draft stays, the new archives join it, and the release goes to its end.
- **A macOS build made outside GitHub's runners is handed over** (below).
- **A person decides to go out without macOS**, for good: Run workflow from the tag with `without_macos` set to the
  version, typed. macOS then comes with the next version.

The repository variable `DEVTAB_RELEASE_MACOS` = `elsewhere` leaves GitHub's Macs out from the start; not set, or
`github`, they are tried first. A release that lacks Linux does not wait: it fails, with no draft.

**The build**, on any Mac with Apple silicon, Xcode, rustup and Rosetta. It makes both macOS archives with the
release commit's own scripts, in two steps, so that the build scripts of the dependencies never run beside a secret:

```sh
scripts/release/macos/resolve.sh 0123456789          # which release that commit is; prints the whole id
scripts/release/macos/build.sh compile --commit <id> --work <empty folder>
scripts/release/macos/build.sh pack --commit <id> --work <the same folder> --out <where sets are kept>
```

Both take the release build's six inputs from the environment (`scripts/release/inputs.sh --from-github
<owner>/<name>` prints them as the workflow has them); `pack` also takes the six `APPLE_*` values and
`DEVTAB_IMPORT_KEY`, the builder's private key. It signs, notarizes, asks Apple, looks through each archive, tries it
with the install script (the x86_64 one under Rosetta) and writes `<archive>.import`, its signed statement. Home,
cargo, toolchain and keychain are the build's own, inside the work folder; an installed companion is not touched.
`--unsigned` makes a trial that cannot be handed over. Nothing is sent anywhere.

**The hand-over** is a person's, with their own login of `gh`:

```sh
scripts/release/import/put.sh <the kept set> --go
```

It checks the set against the draft and uploads it as `incoming-…`; `--go` runs the workflow from the tag. The
workflow checks everything again, attests the archives as imported, puts them on the draft under their own names
itself, writes `install.sh` and `SHA256SUMS` anew, and goes on through install-smoke, compatibility and publish-update.

**Who may.** `scripts/release/import/builders` names each builder: a name, the Apple team, the public half of an
Ed25519 key (`ssh-keygen -t ed25519 -N '' -C '' -f <file outside the repository>`). The table counts as it stands at
the release's commit, so a new builder is there from the next release on. An empty table accepts nothing.

**What an attestation proves.** `scripts/release/origin.sh <file> --version <version> --commit <id>` takes two kinds:

| | GitHub vouches that | The rest is |
|---|---|---|
| `built` (build provenance) | this workflow built these bytes, on GitHub's runner, from this commit | — |
| `imported` (`https://devtab.dev/attestations/imported-archive/v1`) | this workflow, at this tag, checked and accepted these bytes, which it did not build | the builder's word, signed with the key of the table: that they were built from this commit, notarized by Apple and tried on a Mac |

What the workflow checks of an imported archive itself: the statement's signature, bytes, version, commit and inputs;
the programs, their processor, the Apple team in their signatures, the hardened runtime, the oldest macOS they run on,
the compiled-in addresses; that no path of a person's machine is in it; and that the install script it was tried with
is this release's. A Linux runner cannot ask Apple about the notarization; `status.sh` on a Mac does.

**One archive for each system.** What the draft has stays; then comes what the run built; then what was handed over.
Of two, one is taken, and the run says so in a warning. To replace an archive while the release is a draft:

```sh
scripts/release/draft.sh drop 0.2.0 macos-arm64      # then hand another over, or run the failed jobs again
```

A **published** release is closed: people have its files, and their companions hold them to a signed statement. No
archive is added or replaced; only its update can be published again (below). A missing system, or a mistake, goes
into the next version.

**Differences** between the two builds. The Mac's own Xcode builds, and its SDK may be newer than GitHub's: macOS gives
a program the looks and the behaviour of the SDK it was built with, so look at the menu bar's program once. The oldest
macOS stays the same (11.0, 10.12 for x86_64; checked). The x86_64 archive is tried under Rosetta, not on an Intel
processor.

### Nothing of a machine in an archive

A program keeps the path of every source file that can panic, `strip` or not. `script/package` therefore builds macOS
under neutral names (`remap_build_paths` in `script/lib.sh`), on GitHub's Macs and on any other:
`/cargo` for `$CARGO_HOME`, `/rustup` for `$RUSTUP_HOME`, `/companion` for the repository. A panic or a crash report
names `/cargo/registry/src/…/<crate>-<version>/src/<file>.rs:<line>`; crate, file, line and symbols are as before. The
archive's entries belong to `root` and are open to every account, whatever the umask of who packed them.
`scripts/release/check-archive.py` refuses an archive that holds a home folder or a program that is not stripped (it
names the build's object files, folder and all), and, where it is packed, this account's or this machine's name; it
says which file, never the name.

### The install script

`install.sh` on each release is `packaging/install.sh.in` with the release's version, where its archives are
downloaded from (`<DEVTAB_LINK_SOURCE>/releases/download/v<version>`), the site's install page and the SHA-256 of each
macOS and Linux archive written in by `scripts/release/install/render.sh`. The site's `https://devtab.dev/install.sh`
leads to `<source>/releases/latest/download/install.sh`, so a release that is published is the one installed. The
template is plain POSIX sh (dash is `sh` on Debian and Ubuntu) with the whole script in functions and `main "$@"` last,
so a download cut short runs nothing. `scripts/release/install/selftest.sh` renders it with stand-in archives and runs
it in temporary homes under `sh`, `bash --posix` and `dash`, with stand-ins for `uname`, `sysctl` and `ldd`; always
with `--no-init`. `script/check` runs it, shellcheck where it is installed; CI's `install-script` job runs it on
Linux with shellcheck required. To try it by hand:

```sh
scripts/release/install/selftest.sh
```

`devtab uninstall` undoes what the script and `devtab init` did, as `packaging/uninstall-dev.sh` does for a
development install; it removes only the startup file's line the script writes (`SH_PATH_LINE`, `FISH_PATH_LINE` in
`crates/devtab-cli/src/uninstall.rs`, held to the template by a test).

### The product's links

The site, the source and where a problem is reported are an input of the build, never an address in the source
(`crates/devtab-companion-api/src/links_input.rs`, read with `option_env!`; `build.rs` fails the build on a value that
is not `https://` on `devtab.dev` or `github.com`, or that carries a query, a fragment, credentials or a port). A link
the build lacks shows nothing; a build with none — `cargo run`, the tests, `packaging/install-dev.*` — shows none.

| Variable | Shown in | The release build's value |
|---|---|---|
| `DEVTAB_LINK_SITE` | the last line of `devtab --help` and `devtab status`; `devtab about`; the menu bar's "Website" | the repository variable `DEVTAB_LINK_SITE` |
| `DEVTAB_LINK_SOURCE` | `devtab about`, with the release of its version (`<source>/releases/tag/v<version>`, the notes from CHANGELOG.md); the menu bar's "Source on GitHub" | this repository's page (`github.server_url`/`github.repository`) |
| `DEVTAB_LINK_ISSUES` | `devtab about`; the menu bar's "Report a Problem" | the repository variable `DEVTAB_LINK_ISSUES` |

`docs/commands.md`, `man/` and `completions/` are made from the command tree without the links, so they do not change
with the build. To see them in a local build:

```sh
DEVTAB_LINK_SITE=https://devtab.dev cargo run -p devtab-cli -- --help
```

### The update

A companion takes a version only when its statement — eight lines naming an archive's channel, version, platform,
format, file name, size and sha256 — is signed by a key compiled into it (`crates/devtab-update`). publish-update
writes the statement of each archive of the draft and signs it once, for the two places a companion reads:

- GitHub: `<archive>.update` beside the archive, the statement and a line `sig dtc1:<key id>:<signature>`;
- the release service: the archive itself, with the signature as its `sig` (`scripts/release/update/publish.sh`:
  open, presign, upload, finalize).

Before it signs, each archive is held to `SHA256SUMS` and to its attestation (`origin.sh`, above); after it publishes,
both places are read back as a companion reads them, every signature verified with the committed public key through
OpenSSL, apart from the signer, and every archive downloaded and held to its statement
(`scripts/release/update/verify-served.sh`).

What it needs, set up once (`scripts/release/update-keys.sh` prints the commands):

| Where | Name | What |
|---|---|---|
| this repository | `crates/devtab-update/keys/<role>-<id>.pem`, the table in `crates/devtab-update/src/keys.rs` | the public keys, committed: a build trusts the keys of its own commit, and none without them |
| the Environment `releases` (only tags `v*` may use it) | `DEVTAB_UPDATE_SIGNING_KEY` | the working key's private half, an encrypted PEM |
| | `DEVTAB_UPDATE_SIGNING_KEY_PASSWORD` | its password |
| | `RELEASES_PUBLISH_TOKEN` | the release service's publish token |
| a repository variable | `DEVTAB_UPDATE_SERVICE_URL` | the release service's address, `https://<host>`: given to every release build and used to publish. Not set: the builds' update asks GitHub alone, and nothing goes to the service |
| a repository variable, optional | `DEVTAB_RELEASE_MACOS` | `elsewhere`: no macOS build on GitHub (above) |
| repository variables | `DEVTAB_LINK_SITE`, `DEVTAB_LINK_ISSUES` | the product's site and where a problem is reported (the product's links above). Not set: no such line or menu item |

The release service knows the companion as `devtab-companion` (published directly, not mirrored), takes signatures
of the form `^dtc1:[0-9a-f]{16}:[A-Za-z0-9+/]{86}==$`, the platforms `macos-aarch64`, `macos-x64`, `linux-aarch64`,
`linux-x64` and `windows-x64`, and the formats `tar.gz` and `zip`.

The keys, on the machine that keeps them, with OpenSSL 3 or newer and python3:

```sh
scripts/release/update-keys.sh <working key file> <backup key file>
```

Both files outside this repository. It asks a password for each, writes the private halves encrypted (mode 0600),
the public halves to `crates/devtab-update/keys/` and the table in `keys.rs`, runs the crate's key tests, and says
what goes into which secret and into the password manager. Commit the public halves and the table. The backup key
never goes to GitHub.

**Without the secrets** the release is published as before and nothing is signed: no `.update` file, nothing on the
service, and no installation is offered that version (a notice and the run's summary say so). With some of them
publish-update fails naming the missing ones, and the release stays a draft. **A pre-release** publishes no update
either: a companion reads only the stable channel.

**Again, by hand** (a run that failed, a service that was down): Actions › release › Run workflow, *Use workflow
from* the tag. Nothing is built. A release that is still a draft goes on from where it stands, install-smoke
included; of a published one only the update is signed again, and replaces the `.update` files and the service's files
in place (their names never change). A job that failed in the tag's own run can also be run again there (*Re-run
failed jobs*). Reading back needs no secret once the release is published:

```sh
DEVTAB_UPDATE_SERVICE_URL=https://<host> DEVTAB_UPDATE_GITHUB_REPO=<owner>/<name> \
  scripts/release/update/verify-served.sh 0.2.0
```

**Changing a key** takes a release ahead: from the first release, two keys are compiled in, the working one and the
backup.

- Planned: `scripts/release/update-keys.sh --add next <file>`; release N carries the next key beside the working one;
  then the two signing secrets take the next key, and N+1 is signed by it; N+2 drops the old one: delete its PEM,
  rename `next-<id>.pem` to `working-<id>.pem`, `scripts/release/update-keys.sh --table`.
- The working key leaked: at once, the two signing secrets take the backup key; the next release, signed by it, drops
  the leaked one: delete its PEM, rename `backup-<id>.pem` to `working-<id>.pem`, and `update-keys.sh --add backup
  <file>` for a new backup. An installation trusts the leaked key until it has taken that release.

**The scripts' own checks.** `scripts/release/selftest.sh`, part of `script/check` and of CI, takes a release from the
draft that waits to the published one against a stand-in of GitHub, with stand-in archives, and tries every refusal;
it says what it does not try (a real build, Apple, GitHub's attestations). `scripts/release/update/selftest.sh`, part of `script/check`, runs them end to end on
this machine: a stand-in tree with keys made by `update-keys.sh`, an archive of each platform, and a loopback stand-in
of the release service and of GitHub's release API; it checks what is published and every refusal, and says SKIPPED
without OpenSSL 3, python3 or curl. `crates/devtab-update/tests/release_scripts.rs` holds the scripts to the crate's
own reader and verifier. The build does not yet try the packed `devtab` against such a stand-in (its update command
does not exist yet): the place is marked in the build job.
