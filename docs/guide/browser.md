# The browser and its profile

When you open a file — `devtab open`, Finder's Open With, a link `devtab://` — and no DevTab.Dev page is connected,
the companion starts your browser in the profile that holds the extension, on the extension's page, and that page
shows the file. This page says how it finds the browser and the profile, how to choose them yourself, and what
happens when the browser is closed or cannot be started.

Supported: Google Chrome, Microsoft Edge, Brave, Vivaldi and Chromium. Arc is not.

## Which extension

The extension has no store id yet. Until it has, the companion looks for the development extension whose id you gave
`devtab init --extension-id` (`devtab install-host --dev` allowed it), and only a development build of the companion
does so — the development install is one. A companion that knows no extension id starts no browser and says "No
extension id is known, so no browser was started: …".

## Which profile

A browser keeps each profile in a folder of its own (`Default`, `Profile 1`, …) inside its data folder in
`~/Library/Application Support`. The companion picks the profile in this order:

1. the one you set with `devtab browser set --profile`;
2. else the one profile that holds the extension, in any of the supported browsers (only in the browser you set,
   when you set one with `devtab browser set --browser`);
3. else, when several do, the one whose extension settings hold the install number the DevTab.Dev page told the
   companion when it connected (see "The extension in two profiles");
4. else none: it asks you to choose with `devtab browser set --profile`.

A profile holds the extension when its folder has the extension installed from a store (`Extensions/<id>`) or
unpacked (only `Local Extension Settings/<id>`).

## See what it would start

```text
$ devtab browser detect
Extension ids looked for: abcdefghijklmnopabcdefghijklmnop

Google Chrome — ~/Library/Application Support/Google/Chrome
  executable: /Applications/Google Chrome.app/Contents/MacOS/Google Chrome
  "Default"    no extension  (Personal)
  "Profile 1"  extension: unpacked  (Work)

`devtab open` starts Google Chrome with the profile "Profile 1" (the only profile with the extension).
To choose another: devtab browser set --browser chrome --profile <folder>
```

For each browser it found: its data folder, its executable (in `/Applications` or `~/Applications`, or the one you
set), and each profile folder with whether the extension is in it. The name in brackets is the profile's visible
name, read from the browser's `Local State` file only to tell the profiles apart here — only the name, not your
sign-in address or anything else, and it is not kept. When no profile would be started, the last line says why and
what to run, and the exit code is 1.

`devtab browser detect` starts nothing. When step 3 found the profile, it notes the install number and the profile
folder's name in `~/Library/Application Support/DevTab.Dev/browser.json`; delete that file and the companion looks
again next time.

## Choose it yourself

```sh
devtab browser set --browser chrome --profile "Profile 1"     # Chrome's second profile
devtab browser set --browser chromium --path ~/tools/Chromium.app/Contents/MacOS/Chromium
devtab browser set --reset                                    # forget it all: find everything again
```

- `--browser` — `chrome`, `edge`, `brave`, `vivaldi` or `chromium`. Choosing another browser than the one set forgets
  the `--path` and `--profile` set for the old one.
- `--path` — the browser's executable, when it is not in `/Applications` or `~/Applications`; needs `--browser`.
- `--profile` — the profile folder as `devtab browser detect` lists it; needs `--browser`. The folder must exist:
  the companion never makes the browser create a profile. If the extension is not in it now, the setting is kept
  and you are told: "The DevTab.Dev extension is not in "Profile 1" now; no browser is started there until it is."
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

What you set is `[browser]` in `~/Library/Application Support/DevTab.Dev/config.toml`; what you leave out the
companion finds by itself. `devtab browser show` prints the same lines without changing anything ("found by the
companion" where nothing is set). `devtab browser open` — the menu bar's "Open DevTab.Dev" — starts that browser and
profile on the extension's page itself, with no file to show ([the menu bar](menu-bar.md)).

## The extension in two profiles

If the extension is in two profiles — of one browser, or of two — the companion cannot know by the folders alone
which one you use. Each DevTab.Dev page tells it a number of its own installation when it connects; the companion
then compares the files of the extension's own settings folder in each profile with that number (and reads nothing
else of the profile), and the profile that holds it is the one. It remembers the answer in `browser.json`.

So: open the DevTab.Dev page once in the profile you use, then run `devtab browser detect` — the profile's line
shows "install number found", and the last line says the profile was "found by the page's install number". If it still cannot tell — the page was never opened in either, or both hold the number — it
says so:

```text
The DevTab.Dev extension is in 2 browser profiles and the companion cannot tell which one to start: run `devtab
browser detect`, then `devtab browser set --browser <browser> --profile <folder>`.
```

Setting the profile yourself always wins.

## When the browser is closed

With the default, `--when-closed start`:

1. The companion starts the browser — its own executable, with exactly two arguments: `--profile-directory=<the
   profile folder>` and the extension page's address with a one-time number of this opening. Nothing from a page or
   from the file's path goes into that command line. Just before, it checks that the profile folder exists and holds
   the extension: a browser given a profile folder that does not exist creates an empty one.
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
| "No supported browser (Chrome, Edge, Brave, Vivaldi, Chromium) was found, so none was started: …" | install one, or set yours with `devtab browser set --browser … --path …` |
| "Google Chrome was not found, so it was not started: run `devtab browser detect`, or name it with `devtab browser set --browser chrome --path <executable>`." | the browser set has no data folder, or its executable is not where it should be |
| "The DevTab.Dev extension was not found in any browser profile, so no browser was started: …" | install the extension; `devtab browser detect` lists the profiles it looked in |
| "The DevTab.Dev extension is in 2 browser profiles and the companion cannot tell which one to start: …" | see "The extension in two profiles" |
| "The profile folder "Profile 1" of Google Chrome does not exist, so the browser was not started (it would create an empty profile): …" | the profile you set is gone: `devtab browser detect`, then set another, or `devtab browser set --reset` |
| "The DevTab.Dev extension is not in the profile "Profile 1" of Google Chrome, so the browser was not started: …" | install the extension there, or choose the profile that has it |
| "Google Chrome could not be started: run `devtab browser detect`." | check the executable; `devtab doctor` |
| "The DevTab.Dev page did not open in Google Chrome: …" | the browser started but no page took the file: open the page yourself; `devtab doctor` |
| "devtab: Google Chrome has no profile folder "Profile 2": `devtab browser detect` lists them" (exit code 1) | `devtab browser set --profile` with a folder that does not exist: take one from `devtab browser detect` |
| "devtab: … is not an executable file; …" (1) | `--path` names something that is not an executable file |
| a usage error (exit code 2) | `--path` or `--profile` without `--browser`, or `--reset` together with another option |

The journal names the browser, the attempt and how the profile was found — never a path, a profile folder or a
profile's name.

More: [docs/security.md](../security.md#starting-the-browser); every option: `devtab help browser`,
`devtab help integrate`.
