# The menu bar

The companion puts its icon in the menu bar — on Linux in the desktop's tray, on Windows in the notification area
([below](#on-linux-and-windows)). On macOS it is the product's mark as a template image, which macOS paints for the
light and the dark menu bar. It is lit while the companion answers and dimmed when it does not (stopped, or starting). It
is a program of its own, `DevTab.Dev Companion.app` (`devtab-menubar`), without a Dock icon; the companion itself
(`devtabd`) draws nothing. Besides the menu it has a Settings window and two system-wide shortcuts, "Open File in
DevTab.Dev…" (⌃⌥⌘O) and "New Scratch…" (⌃⌥⌘N), unless you choose others.

## The menu

| Item | What it does |
|---|---|
| the state, greyed | whether the companion runs and its version, whether its server runs, how many DevTab.Dev pages are connected, the terminal's position and sessions ("Terminal: off", "Terminal: watch only · 1 session", "Terminal: allowed · 2 sessions (1 from the page)"; [terminal.md](terminal.md)), whether writing is paused (by you or by the page, and for how long), how many problems `devtab doctor` has to show |
| Open DevTab.Dev | opens the extension's page in your browser: the browser and profile `devtab open` would start, the same command line, the page itself (`devtab browser open`) |
| Open File in DevTab.Dev… | the system's window to choose a file, then the file in the page's editor, as `devtab open <file>` opens it ([below](#open-a-file-from-anywhere)); the shortcut is shown beside it while it works |
| New Scratch… | a window to choose the scratch's language, then an empty scratch on disk and the DevTab.Dev page on it, as `devtab scratch new --language` ([below](#a-new-scratch-from-anywhere)); the shortcut is shown beside it while it works |
| Add Project… | the system's window to choose a folder, then the folder as a read-only project, as `devtab add <folder>` adds it ([below](#add-a-project)) |
| Add Project To | shown instead when the companion knows several [browser profiles](profiles.md): a submenu of their names; the one marked is where `devtab add` would put the folder |
| Pause Writing | the same as `devtab pause`: the page keeps reading but writes nothing |
| Resume Writing | shown instead while writing is paused: the same as `devtab resume` |
| Allow the Terminal, Terminal: Watch Only, Turn the Terminal Off | the positions the terminal is not in (the one it is in is the line of state): the same as `devtab terminal allow`, `watch`, `off`. Allowing it needs a program the system says is not sandboxed; a refusal comes as a notification with the reason |
| End Page Sessions | while the terminal is on: the same as `devtab terminal end --page`; it can be chosen while the page has sessions |
| End Sessions Without a View | while the terminal is on: the same as `devtab terminal end --without-view`; it can be chosen while some of the page's sessions have no view ("· 2 without a view" in the line of state) |
| End Sessions Without a View After | a submenu of 15 Minutes, 1 Hour, 8 Hours, 24 Hours, 1 Week and Never, the setting now marked: the same as `devtab terminal lost-after` ([terminal.md](terminal.md#sessions-without-a-view)) |
| Check for Updates… | the same as `devtab update --check`; the answer comes as a notification ([updates.md](updates.md)) |
| Restart to Update to 0.2.1, Update to 0.2.1… | while a newer version is known: in the mode `auto` "Restart to Update to …", otherwise "Update to …", the same as `devtab update`. Greyed with the reason while it cannot be chosen: "(waits for 1 busy terminal session)", "Downloading 0.2.1…", "Updating to 0.2.1…", "0.2.1 Is Available: Install It by Hand" for an installation that never updates itself |
| Updates | a submenu: Install Updates Automatically, Only Tell Me About Updates, Do Not Check by Itself (the mode in effect marked: `devtab update mode auto`, `notify`, `off`), and Prefer GitHub (`devtab update source github`, again for `auto`) |
| Open Logs Folder | the companion's logs folder in Finder, the one `devtab log path` prints ([logs.md](logs.md)) |
| Settings… | the program's own settings: the shortcuts ([below](#settings)) |
| About DevTab.Dev Companion | the version and the licences |
| Quit DevTab.Dev Companion | stops the companion (`devtab stop`) and the menu bar program, until the next login, `devtab start` or `devtab menubar on` |

When the companion is not running, only Open Logs Folder, Settings, About and Quit can be chosen, and the state says
how to start it. While the terminal is allowed and the page has sessions, the icon's tooltip says so ("DevTab.Dev:
terminal allowed, 1 page session").

The menu shows counts and words only, never a project's name, a folder or a path: the menu bar is in every
screenshot and every shared screen. The one exception is yours: the names of your browser profiles, inside Add Project To,
when there are several. `devtab status` and `devtab doctor` say more, in your terminal.

## Open a file from anywhere

Press ⌃⌥⌘O in any application — Chrome with the DevTab.Dev page too — or choose Open File in DevTab.Dev… in the
menu:

1. the system's window to choose a file comes in front (also over a browser in full screen); any file can be chosen;
2. Cancel gives the keyboard back to the application you were in;
3. a file chosen opens in the editor of the DevTab.Dev page exactly as `devtab open <file>` opens it: the same rules
   of open files (a secret or a file that runs by itself opens read-only, [open-files.md](open-files.md)), the page
   whose window had the focus last shows it, and when no page is open the companion does what
   `devtab integrate --when-closed` says (start the browser, by default). The browser comes in front.

Pressing the shortcut again while the window is open brings that window back; it never opens a second one. When the
companion is not running, a notification says so instead of the window. If the file is not opened, a notification
says so without its path; `devtab open <file>` in a terminal gives the whole reason.

The shortcut belongs to the menu bar program only: the extension declares none, so a press is never handled twice.
While it is set, the application in front does not get those keys — which is why the default is in the ⌃⌥⌘ family,
which neither Chrome nor the page uses.

## Add a project

Choose Add Project… in the menu, or Add Project To and a browser profile: the system's window to choose a folder comes in
front. Choose the project's folder, the one with `.git` in it. The companion adds it exactly as `devtab add <folder>`
does — read-only, by the same rules ([Projects](projects.md)) — and an open page of that browser profile shows it at once.
A notification says that it was added, and to which profile when there are several, or why not; it never names the folder.
To undo it: `devtab remove` in the folder, or Remove on the page.

The DevTab.Dev page can ask for the same window (its Choose a folder…): the companion passes the request to this program,
the window says that a page asks, and what you choose goes to that page's profile. The page hears whether a project was
added, never the path. Afterwards the keyboard goes back to the browser. One window is open at a time, whoever asked: a
page that asks while Open File or Add Project… is open is told that the window is busy, and on macOS that window comes in
front.

While this program is not running, pages show the command for a terminal instead.

## A new scratch from anywhere

Press ⌃⌥⌘N in any application — Chrome with the DevTab.Dev page too, in full screen as well — or choose New Scratch…
in the menu: a small window comes up in the middle of the screen the pointer is on, over the application you are in,
with the keyboard in its search field.

- It lists the languages of the page's editor, the ones you chose last first (up to five, marked "recent"), each with
  its file extensions. The list is the page's own: the page names its languages when it connects to the companion,
  and the companion keeps the last list, so the window has it while no page is open (`devtab scratch languages`
  prints it). Until a page has connected, the companion's own list.
- Type to filter: by the name, the id, a word of the name or a file extension (`ts`, `.rs`), without case — and on the
  Russian layout left on, the same keys (`ыйд` finds SQL). ↑ and ↓ move the choice; a click chooses too.
- **Enter** makes an empty scratch of that language on disk, named as the page names a new one (`scratch`,
  `scratch_1`, …), and starts the DevTab.Dev page on it, in the browser and profile an opening would start (a new tab
  of the page, at `#/projects/scratches/<id>`); the browser comes in front and the window closes. It is what
  `devtab scratch new --language <id>` does; with several browser profiles the scratch goes to the one of `devtab profile
  use`, else to the one whose page was active last ([Browser profiles](profiles.md)).
- **Escape**, clicking elsewhere or pressing ⌃⌥⌘N again closes the window and leaves nothing behind; the application
  you were in keeps the keyboard.

What goes wrong is said in the window itself, in red, since notifications may be off: the companion is not running
(start it with `devtab start`, then choose again), or the scratch was made but the page did not open (`devtab browser
detect` in a terminal says why). A notification says the same, without a name or a path, and the menu bar program
writes each message with its time in its log (`logs/devtab-menubar.stderr.log`). The window stays, and you may choose
again or close it.

The scratch is a file in the companion's folder of scratches ([scratches.md](scratches.md)); rename it on the page.
While the Settings window records a shortcut, both shortcuts are off, so the window does not open from a press.

## Settings

Settings… opens a small window with the shortcuts of Open File and New Scratch…, one field each:

- click the field and press the keys; it needs ⌘ or ⌃ (⌥ or Shift alone are not enough — macOS 15 and later refuse
  them to a program like this one). Escape keeps the old one, Backspace leaves none; Escape and Tab themselves are
  buttons under the field while it listens;
- under the field: whether the system registered it ("Active"), or why not (another application holds it, for
  example) — never silence;
- a shortcut that Chrome, macOS or the DevTab.Dev page already uses is accepted but named: while it is set, they do
  not get it;
- the same keys for both: the first, Open File, gets them; the window says New Scratch does not;
- Use the default puts ⌃⌥⌘O (or ⌃⌥⌘N) back.

Under the shortcuts, **Scratches folder** — the one setting of the companion's in this window — shows the folder the
companion keeps the page's scratches in (`~/…`) and whether it is the default or chosen. **Choose…** opens the
system's window to choose or make a folder; the companion checks it, moves the scratches there and the window says
how many moved, what stayed where it was, and what to know about the folder (macOS guards Documents, Desktop,
Downloads and iCloud Drive from a program in the background). **Use the default** goes back. It is `devtab scratch
dir` with the same request and the same rules ([scratches.md](scratches.md#another-folder)); the setting is the
companion's `config.toml`, not `menubar.toml`.

The settings are the program's own file, `~/Library/Application Support/DevTab.Dev/menubar.toml` (0600); the
companion does not read it. `devtab menubar status` shows the shortcuts it sets:

```toml
[shortcuts]
open-file = "CmdOrCtrl+Ctrl+Alt+O"     # "" for none; without the line, the default
new-scratch = "CmdOrCtrl+Ctrl+Alt+N"   # the same

[new-scratch]
recent = ["python", "rust"]            # the languages chosen last in New Scratch…, the latest first (at most 5)
```

The words: `CmdOrCtrl` is ⌘ on macOS (Control on Linux and Windows), `Ctrl` is ⌃, `Alt` is ⌥, `Shift` is ⇧;
`Super` (also `Cmd`, `Meta`, `Win`) is ⌘ too. A value that names one key twice — `CmdOrCtrl+Super+O` here, or a
shortcut with both `CmdOrCtrl` and `Ctrl` copied to Linux or Windows, where those are one key — is not used: the
Settings window and `devtab menubar status` say why, and you record the shortcut again. The defaults are the same
three keys on every keyboard: Control, Alt and the system key (⌃⌥⌘ here; Ctrl+Alt+Super on Linux, Ctrl+Alt+Win on
Windows), with O and N.

## Notifications

The companion tells you a few things outside the terminal — for example, that a file you opened waits for a
DevTab.Dev page (`devtab integrate --when-closed notify`), or that the browser could not be started. On macOS a
notification comes from an application, with its name and icon, and the companion is a bare program: the menu bar
program posts them, as "DevTab.Dev". macOS asks once, when the menu bar program first starts, whether DevTab.Dev may
send notifications; you can change the answer in System Settings → Notifications → DevTab.Dev.

Without the menu bar program (`devtab menubar off`) the messages are not shown; each is still a line `browser.notify`
in `devtab journal`.

The companion's update tells you here too: in the mode `auto` after it installed a version, or took one back; in
the mode `notify` once per version that it is ready; for an installation that never updates itself, once per version,
what to do ([updates.md](updates.md)).

The extension's page may also ask for a notification about one of its terminal sessions — a program waits for you, a
command finished ([terminal.md](terminal.md), "Notifications"). A click on it lets the browser come to the front and
sends what `devtab terminal reveal` sends: the page that asked shows that session's tab. The program's log has a line
for each such notification, without its words.

## On and off

```sh
devtab menubar status   # whether it is on, where the program is, and its shortcuts
devtab menubar off      # take the icon away; it does not come back at login
devtab menubar on       # put it back, now and at every login
```

`devtab init` turns it on (`devtab init --no-menubar` does not). `on` writes the launchd agent
`~/Library/LaunchAgents/dev.devtab.menubar.plist` for the program in the state folder's `bin/helpers.noindex/` and
loads it; launchd starts it at every login and again if it fails, not after its Quit. After an update
(`packaging/install-dev.sh`), `devtab menubar on` starts the new one; an update the companion installs itself starts
the new one by itself. `off` unloads the agent and removes the file.
`devtab uninstall` (or `packaging/uninstall-dev.sh`) takes it away with the rest.

## What it can never do

The menu bar program talks to the companion only through the command line's socket (`admin.sock`), with the
requests `devtab` sends: the state (`menu-bar`, every three seconds, read-only and not journaled), `browser-open`,
`pause`, `resume`, `stop`, `terminal-set` and `terminal-end` (the terminal's items; `terminal-set` says it comes from
the menu bar, its own word, which the journal and `devtab terminal status` show — it grants nothing), for Open File `browser-detect` (which browser to bring in front, read-only) and `open`,
for New Scratch… `scratch-languages` (read-only), `browser-detect` and `scratch-new`, in the Settings window `scratch-dir` (the scratches'
folder, shown and changed as `devtab scratch dir` does), and for the update's items `update-check`, `update` and
`update-set`, as `devtab update` sends them, and for Add Project… `add`, without `--write`. One connection it keeps open
(`folder-window`): on it the companion asks for the window to choose a folder when a page wants one, and the folder you
choose is added as `devtab add` adds it. So it can do nothing `devtab` cannot: it adds only the folders you choose in the
window, read-only, makes nothing writable, trusts no folder, allows no push, and answers no confirmation — anything that
needs one is done in your terminal. A sandboxed program cannot reach the socket, as for `devtab`.

## On Linux and Windows

The same program, `devtab-menubar`, with the same menu, Settings window and shortcuts; what differs:

| | Linux | Windows |
|---|---|---|
| The icon | in the desktop's tray: a StatusNotifierItem, which KDE Plasma shows, and GNOME with the AppIndicator extension (Ubuntu's own `ubuntu-appindicators`). Plain GNOME shows none: the program runs without it (the shortcuts work), and `devtab menubar status` says so | in the notification area (Windows may keep it in the overflow until you drag it out) |
| Lit and dimmed | the colour mark (`companion-tray.svg`), and its grey one (`companion-tray-offline.svg`) while the companion does not answer | the same, at the size the notification area asks for |
| The shortcuts | Ctrl+Alt+Super+O and Ctrl+Alt+Super+N; registered on X11; **not on Wayland**, which gives a program no system-wide shortcut — the Settings window says "Not registered" and why | Ctrl+Alt+Win+O and Ctrl+Alt+Win+N (`RegisterHotKey`); Windows may hold some Win-key shortcuts itself, and then the Settings window says it refused |
| The window to choose a file or a folder | the desktop's, through xdg-desktop-portal (`xdg-desktop-portal-gnome`, `-kde`, `-gtk`) | the system's (`IFileOpenDialog`) |
| What the window for a project says | only its button: "Add Project", or "Add to …" and the browser profile's name when there are several (on macOS a sentence above the folders says also who asks) | the same |
| Open Logs Folder | in the file manager | in Explorer |
| The window of New Scratch… | a normal window on the main display, placed and focused by the window manager (on Wayland by its rules) | a tool window above the others, with the keyboard once the shortcut or the menu was used |
| About | the program's own small window | the same |
| Notifications | the desktop's notifications, as "DevTab.Dev" (GNOME lists them under "Unknown": it names a sender only from an installed desktop entry) | toasts, as "DevTab.Dev"; Windows keeps that name in `HKCU\Software\Classes\AppUserModelId\dev.devtab.menubar`, written the first time, removed by `devtab menubar off` (with `AppUserModelId` itself when no program had a name there before and none has now) |
| At login | the systemd user unit `~/.config/systemd/user/dev.devtab.menubar.service`, with the graphical session | the task `\DevTab.Dev\dev.devtab.menubar` of the Task Scheduler, at sign-in, and every minute while the program is not running (back within a minute after a crash; not after its Quit, until the next sign-in); its stderr goes to `logs\devtab-menubar.stderr.log` |
| `devtab menubar on` | enables the unit | first asks `devtab-menubar.exe` whether it knows the task's keys (`--from-task`, `--quit`): a program of an older build does not, would end at each of the task's starts, and gets no task — the command says so and fails |
| `devtab menubar off` | stops the unit | asks the program to quit first (`devtab-menubar --quit`), so that its icon goes at once, then deletes the task |
| Its settings file | `~/.local/share/devtab/menubar.toml` | `%LOCALAPPDATA%\DevTab.Dev\menubar.toml` |

The tray's menu shows no shortcut beside Open File and New Scratch… on Linux (the StatusNotifierItem's menu does not
carry them); on Windows the notification area's menu shows them as on macOS.

## Two implementations

The program is built with GPUI (the menu inside GPUI's loop, the Settings window, the window of New Scratch…, the
shortcuts): the default, and the only one on Linux and Windows. On macOS the first implementation — the same menu on
Cocoa's own loop, without a window, a shortcut, New Scratch… or Add Project…, so pages show the command for a terminal
instead of the window — is kept as an alternative that a build can choose
(`cargo build -p devtab-menubar --no-default-features --features appkit`;
[development.md](../development.md)).
