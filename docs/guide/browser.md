# The browser and its profile

When you open a file — `devtab open`, Finder's Open With, a link `devtab://` — and no DevTab.Dev page is connected,
the companion starts your browser in the profile that holds the extension, on the extension's page, and that page
shows the file. This page says how it finds the browser and the profile, how to choose them yourself, and what
happens when the browser is closed or cannot be started.

Supported: Google Chrome, Microsoft Edge, Brave, Vivaldi, Chromium and Firefox. Arc is not. What follows about profiles
is of the browsers built on Chromium; Firefox has [a section of its own](#firefox).

## Which extension

The extension from a browser's store, by the ids the companion's version knows there; and beside it the development
extension whose id you gave `devtab init --extension-id` (`devtab install-host --dev` allowed it), which only a
development build of the companion looks for — the development install is one. `devtab browser set --extension`
chooses one of the two. A companion that knows no extension id starts no browser and says "No extension id is known, so
no browser was started: …".

## Which profile

A browser keeps each profile in a folder of its own (`Default`, `Profile 1`, …) inside its data folder in
`~/Library/Application Support`. Since macOS 27, macOS does not let other programs list or read the data folder of a
browser it protects (Chrome, Edge and Brave among them, by a list Apple keeps up to date); a program may only look up
an exact path in it. The companion does not ask you for that access, and does the same for every browser: it looks
up the folders `Default` and `Profile 1` to `Profile 100` by name, and in each the two folders that say whether the
extension is there. It reads nothing in them.

The companion picks the profile in this order:

1. the one you set with `devtab browser set --profile`;
2. else the one the DevTab.Dev page opened in the last time the companion started the browser there, while it still
   holds the extension (noted in `browser.json` when the page took the file);
3. else the one profile that holds the extension, in any of the supported browsers (only in the browser you set,
   when you set one with `devtab browser set --browser`);
4. else — no profile found, or several — it starts the browser without a profile, and the browser opens the profile
   it used last (see "The extension in two profiles").

A profile holds the extension when its folder has the extension installed from a store (`Extensions/<id>`) or
unpacked (only `Local Extension Settings/<id>`).

A profile folder of another name, or numbered above 100, is not found by itself: set it with
`devtab browser set --profile`. Its name is the last part of **Profile Path** on the browser's page
`chrome://version`, opened in that profile.

On Linux and Windows nothing keeps the data folder closed: the companion lists it, and with several profiles holding
the extension it takes the one whose extension settings hold the install number the page told it (see below).

## The browser's window comes to the front

When a file or a scratch arrives, the page asks its browser to come to the front, unless **Bring this window to the
front** is off on the page's Projects (under "When a file arrives"). Then the file is there and your windows stay as
they are.

- On Windows the companion helps, because Windows lets no program in the background come forward and Firefox stays
  behind there: it raises the browser's window for the page, once for each opening and only within a few seconds of it.
  Where Windows refuses that too, the companion takes the key F24 as its own shortcut for a moment and presses it once;
  keyboards do not have that key. If another program has F24 as its shortcut, nothing is pressed and the browser may
  stay behind.
- On Linux with Wayland the desktop decides. On GNOME an open Firefox stays behind the window in front.

## See what it would start

```text
$ devtab browser detect
Extension ids looked for: abcdefghijklmnopabcdefghijklmnop

Google Chrome — ~/Library/Application Support/Google/Chrome
  executable: /Applications/Google Chrome.app/Contents/MacOS/Google Chrome
  macOS does not let the companion look into this folder: profiles are found by their folder names only (Default, Profile 1 to Profile 100)
  "Default"    no extension
  "Profile 1"  extension: unpacked

`devtab open` starts Google Chrome with the profile "Profile 1" (the only profile with the extension).
To choose another: devtab browser set --browser chrome --profile <folder>
```

For each browser it found: its data folder, its executable (in `/Applications` or `~/Applications`, or the one you
set), whether macOS keeps its data folder closed — the companion tries to list it here only to tell you, and uses
nothing of it — and each profile folder found by name with whether the extension is in it. When no profile would be
started, the last line says why and what to run, and the exit code is 1. When the browser would be started without a
profile, the last lines say so and why — macOS keeps the folder closed and no folder of those names holds the
extension, or no folder of those names holds it in a folder macOS lets it see, or several do — and the command that
chooses one.

On Linux and Windows each profile also shows its visible name in brackets, read from the browser's `Local State` file
only to tell the profiles apart here — only the name, not your sign-in address or anything else, and it is not kept.

`devtab browser detect` starts nothing and writes nothing (on Linux and Windows it notes in `browser.json` a profile
it found by the install number).

## Choose it yourself

```sh
devtab browser set --browser chrome --profile "Profile 1"     # Chrome's second profile
devtab browser set --browser chromium --path ~/tools/Chromium.app/Contents/MacOS/Chromium
devtab browser set --reset                                    # forget it all: find everything again
```

- `--browser` — `chrome`, `edge`, `brave`, `vivaldi`, `chromium` or `firefox`. Choosing another browser than the one set
  forgets the `--path` and `--profile` set for the old one.
- `--path` — the browser's executable, when it is not in `/Applications` or `~/Applications`; needs `--browser`.
- `--profile` — the profile folder as `devtab browser detect` lists it; needs `--browser`, and not `firefox`. The folder
  must exist: the companion never makes the browser create a profile. If the extension is not in it now, the setting is
  kept and you are told: "The DevTab.Dev extension is not in "Profile 1" now; no browser is started there until it is."
- `--extension` — `store`, or `dev` for the unpacked development extension (a development build only).

```text
$ devtab browser set --browser chrome --profile "Profile 1"
Browser settings changed:
browser      Google Chrome (chrome)
executable   found by the companion
profile      "Profile 1"
extension    store, or the development extension (not set)
no page open start the browser on the page (`devtab integrate`)
To undo: devtab browser set --reset
```

What you set is `[browser]` in `~/Library/Application Support/DevTab.Dev/config.toml`, for Firefox `firefox.json` beside
it; what you leave out the companion finds by itself. `devtab browser show` prints the same lines without changing
anything ("found by the companion" where nothing is set). `devtab browser open` — the menu bar's "Open DevTab.Dev" —
starts that browser and profile on the extension's page itself, with no file to show ([the menu bar](menu-bar.md)).

## The extension in two profiles

If the extension is in two profiles — of one browser, or of two — the companion cannot know by the folders alone
which one you use. On macOS it reads nothing of the profiles, so it starts the browser with the page's address only,
and the browser opens the profile it used last; if the page opens there, the file is shown. To have it always start
the right one, set it:

```sh
devtab browser set --browser chrome --profile "Profile 1"
```

The companion also remembers a profile the page opened in after it started the browser there with a profile set
(`browser.json`), and starts that one first even after `devtab browser set --reset`, as long as the extension is in
it. If the two profiles are of two browsers, it cannot choose the browser either and asks you to set it.

On Linux and Windows each DevTab.Dev page tells the companion a number of its own installation when it connects; the
companion then compares the files of the extension's own settings folder in each profile with that number (and reads
nothing else of the profile), and the profile that holds it is the one. It remembers the answer in `browser.json`.

So there: open the DevTab.Dev page once in the profile you use, then run `devtab browser detect` — the profile's line
shows "install number found", and the last line says the profile was "found by the page's install number". If it still cannot tell — the page was never opened in either, or both hold the number — it
says so:

```text
The DevTab.Dev extension is in 2 browser profiles and the companion cannot tell which one to start: run `devtab
browser detect`, then `devtab browser set --browser <browser> --profile <folder>`.
```

Setting the profile yourself always wins.

The same number tells the companion which projects and scratches a page shows ([Browser profiles](profiles.md)). A file
of a project or a scratch that only some of your browser profiles have starts one of those, where the companion can tell
them apart.

## Firefox

The companion starts Firefox with one argument, the extension page's address, and Firefox opens the profile it chooses
itself: the companion does not look into Firefox's folder, does not say which of its profiles have the extension, and
has no way to name one (`--profile` is refused for Firefox).

The page has another address in every Firefox profile, `moz-extension://` and a random number, so the companion cannot
work it out. The page tells it when it connects, and the companion keeps the last ones in `firefox.json`. So connect
DevTab.Dev in Firefox once; before that the companion has nothing to open there and says:

```text
No DevTab.Dev page has connected from Firefox yet, so the companion does not know its address there and Firefox was not
started: open DevTab.Dev in Firefox yourself once.
```

While Firefox runs with the companion connected, nothing needs starting: the extension gets the file and shows it, in an
open DevTab.Dev page or in a new tab. When Firefox starts in another profile than the page's address belongs to, a tab
with an address that does not open is left there, and the file goes to the extension of the profile that did start, if
it has the companion connected.

With Firefox beside another browser, and no browser set, the companion starts the one whose page was the last to
connect; a file of a project or a scratch that only some of your browser profiles have, a browser of those. To have it
always start Firefox:

```sh
devtab browser set --browser firefox
devtab browser set --browser firefox --path ~/tools/Firefox.app/Contents/MacOS/firefox   # another Firefox
```

`devtab browser detect` then prints:

```text
Firefox — ~/Library/Application Support/Firefox
  executable: /Applications/Firefox.app/Contents/MacOS/firefox
  a DevTab.Dev page has connected from it: the companion knows the page's address
  its profiles are not looked into: Firefox chooses the one it opens

`devtab open` starts Firefox (you set it); Firefox chooses the profile.
```

Developer Edition, Nightly and other builds have executables of other names: set yours with `--path`. On Linux the
command is `firefox` from a deb or rpm package or Ubuntu's Snap; Firefox from a Flatpak is
[not registered](install.md#2-set-up-once-devtab-init). On Windows a Firefox from the Microsoft Store is not registered
either: it keeps its profiles in a folder of its own, where the companion does not look. Use Mozilla's installer.

### Firefox from the Snap

Ubuntu's own Firefox is a Snap: it runs in a sandbox and does not start the companion itself. Your system does, and
asks you first, once: "Allow Firefox to start WebExtension backend?" with the name "DevTab.Dev companion". Choose
Allow. `devtab init` says so when it sees that Firefox.

- Ubuntu 24.04 waits 25 seconds for the answer and then keeps a no; its window stays on the screen, but may no longer
  count. Ubuntu 26.04 waits as long as you need.
- After a no the page says that the companion did not start, and the system does not ask again. `devtab doctor` then
  names the reason and prints the command that forgets the answer. Run it, press "Check again" on the page, and choose
  Allow. The companion itself never changes the answer.
- The question comes from Ubuntu's version of the desktop's portal (`xdg-desktop-portal`). On a system whose portal has
  no part for browser extensions, use Firefox from a deb or rpm package.

## When the browser is closed

With the default, `--when-closed start`:

1. The companion starts the browser — its own executable, with exactly two arguments: `--profile-directory=<the
   profile folder>` and the extension page's address with a one-time number of this opening (only the address when
   it found no profile to choose, and in Firefox). Nothing from the file's path goes into that command line, and
   nothing from a page but Firefox's address, taken only in its exact form. Just
   before, it checks that the profile folder exists and holds the extension: a browser given a profile folder that
   does not exist creates an empty one. A browser that is not running is started the way the Dock or Finder starts
   it, through Launch Services (`open -a "Google Chrome.app" --args …`): then macOS takes the browser for an
   application of its own, and what it asks in that session — the camera, the microphone, the Downloads folder —
   is asked for the browser, not for the companion (which, as a program without a window, would be refused without a
   question). A running browser gets the command line directly; it passes it to the open window and the started
   process ends.
2. If the page has not taken the file within five seconds, a DevTab.Dev page that connected meanwhile is given it;
   otherwise the same command line runs once more.
3. Still not taken five seconds later, you are told: "The DevTab.Dev page did not open in Google Chrome: the file
   waits two minutes for it; open the page yourself, or run `devtab doctor`."

The file waits two minutes for a page in every case.

If you would rather open the page yourself:

```text
$ devtab integrate --when-closed notify
When no DevTab.Dev page is open, `devtab open` now only tells you (when_closed = notify).
To undo: devtab integrate --when-closed start
```

Then `devtab open` starts nothing and prints "No DevTab.Dev page is open: the file waits two minutes for it
(`devtab integrate --when-closed start` makes the companion start the browser instead)." The same holds for Open With
and links. The setting is `[integration] when_closed` in `config.toml`; `devtab integrate status` and
`devtab browser show` print it.

Where you are told: `devtab open` prints the sentence in your terminal. After Open With or a link there is no
terminal: the menu bar program shows it as a notification ([the menu bar](menu-bar.md); without it, nothing is
shown); the journal (`devtab journal`) has a line, and `devtab doctor` says what is wrong with the browser, the profile or the extension.

## Messages, and what to do

| What you see | What to do |
|---|---|
| "No supported browser (Chrome, Edge, Brave, Vivaldi, Chromium, Firefox) was found, so none was started: …" | install one, or set yours with `devtab browser set --browser … --path …` |
| "Google Chrome was not found, so it was not started: run `devtab browser detect`, or name it with `devtab browser set --browser chrome --path <executable>`." | the browser set has no data folder, or its executable is not where it should be |
| "No DevTab.Dev page has connected from Firefox yet, …" | open DevTab.Dev in Firefox and connect the companion there once: see "Firefox" |
| "The DevTab.Dev extension was not found in any browser profile, so no browser was started: …" (Linux, Windows) | install the extension; `devtab browser detect` lists the profiles it looked in. "If it is in Firefox, …" follows when Firefox is on the machine and has not connected yet: see "Firefox" |
| "The DevTab.Dev extension is in no profile folder named Default or Profile 1 to Profile 100 of the browsers found, and the companion cannot tell which browser to start, so none was started: …" | two browsers are installed and neither has the extension in a folder of those names: set the browser and the profile with `devtab browser set --browser … --profile …` |
| "macOS does not let the companion look into Google Chrome's data folder, and no profile folder named Default or Profile 1 to Profile 100 holds the DevTab.Dev extension, so Google Chrome is started without a profile and opens the one it used last: …" (`devtab doctor`, `devtab browser detect`) | if the page does not open, set the profile: its name is the end of Profile Path on `chrome://version` |
| "The DevTab.Dev extension is in 2 browser profiles and the companion cannot tell which one to start: …" | see "The extension in two profiles" |
| "The profile folder "Profile 1" of Google Chrome does not exist, so the browser was not started (it would create an empty profile): …" | the profile you set is gone: `devtab browser detect`, then set another, or `devtab browser set --reset` |
| "The DevTab.Dev extension is not in the profile "Profile 1" of Google Chrome, so the browser was not started: …" | install the extension there, or choose the profile that has it |
| "Google Chrome could not be started: run `devtab browser detect`." | check the executable; `devtab doctor` |
| "The DevTab.Dev page did not open in Google Chrome: …" | the browser started but no page took the file: open the page yourself; `devtab doctor` |
| "devtab: Google Chrome has no profile folder "Profile 2": `devtab browser detect` lists them" (exit code 1) | `devtab browser set --profile` with a folder that does not exist: take one from `devtab browser detect` |
| "devtab: … is not an executable file; …" (1) | `--path` names something that is not an executable file |
| a usage error (exit code 2) | `--path` or `--profile` without `--browser`, or `--reset` together with another option |

The journal names the browser, the attempt and how the profile was found (`setting`, `started`, `only`, `install`,
`remembered`, `last-used`, `last-connected`) — never a path, a profile folder or a profile's name.

More: [docs/security.md](../security.md#starting-the-browser); every option: `devtab help browser`,
`devtab help integrate`.
