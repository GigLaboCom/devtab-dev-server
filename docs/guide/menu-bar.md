# The menu bar

The companion puts its icon in the menu bar: the product's mark as a template image, which macOS paints for the light
and the dark menu bar. It is lit while the companion answers and dimmed when it does not (stopped, or starting). It
is a program of its own, `DevTab.Dev Companion.app` (`devtab-menubar`), without a window or a Dock icon; the
companion itself (`devtabd`) draws nothing.

## The menu

| Item | What it does |
|---|---|
| the state, greyed | whether the companion runs and its version, whether its server runs, how many DevTab.Dev pages are connected, whether writing is paused (by you or by the page, and for how long), how many problems `devtab doctor` has to show |
| Open DevTab.Dev | opens the extension's page in your browser: the browser and profile `devtab open` would start, the same command line, the page itself (`devtab browser open`) |
| Pause Writing | the same as `devtab pause`: the page keeps reading but writes nothing |
| Resume Writing | shown instead while writing is paused: the same as `devtab resume` |
| Open Logs Folder | the companion's logs folder in Finder, the one `devtab log path` prints ([logs.md](logs.md)) |
| About DevTab.Dev Companion | the version and the licences |
| Quit DevTab.Dev Companion | stops the companion (`devtab stop`) and the menu bar program, until the next login or `devtab start` |

When the companion is not running, only Open Logs Folder, About and Quit can be chosen, and the state says how to
start it.

The menu shows counts and words only, never a project's name, a folder or a path: the menu bar is in every
screenshot and every shared screen. `devtab status` and `devtab doctor` say more, in your terminal.

## Notifications

The companion tells you a few things outside the terminal — for example, that a file you opened waits for a
DevTab.Dev page (`devtab integrate --when-closed notify`), or that the browser could not be started. On macOS a
notification comes from an application, with its name and icon, and the companion is a bare program: the menu bar
program posts them, as "DevTab.Dev". macOS asks once, when the menu bar program first starts, whether DevTab.Dev may
send notifications; you can change the answer in System Settings → Notifications → DevTab.Dev.

Without the menu bar program (`devtab menubar off`) the messages are not shown; each is still a line `browser.notify`
in `devtab journal`.

## On and off

```sh
devtab menubar status   # whether it is on, and where the program is
devtab menubar off      # take the icon away; it does not come back at login
devtab menubar on       # put it back, now and at every login
```

`devtab init` turns it on (`devtab init --no-menubar` does not). `on` writes the launchd agent
`~/Library/LaunchAgents/dev.devtab.menubar.plist` for the program in the state folder's `bin/helpers.noindex/` and
loads it; launchd starts it at every login and again if it fails, not after its Quit. After an update
(`packaging/install-dev.sh`), `devtab menubar on` starts the new one. `off` unloads the agent and removes the file.
`packaging/uninstall-dev.sh` takes it away with the rest.

## What it can never do

The menu bar program talks to the companion only through the command line's socket (`admin.sock`), with the
requests `devtab` sends: the state (`menu-bar`, every three seconds, read-only and not journaled), `browser-open`,
`pause`, `resume` and `stop`. So it can do nothing `devtab` cannot: it adds no project, makes nothing writable,
trusts no folder, allows no push, and answers no confirmation — anything that needs one is done in your terminal. A
sandboxed program cannot reach the socket, as for `devtab`.
