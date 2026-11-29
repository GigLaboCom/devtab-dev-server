# Print an optspec for argparse to handle cmd's options that are independent of any subcommand.
function __fish_devtab_global_optspecs
    string join \n h/help V/version
end

function __fish_devtab_needs_command
    # Figure out if the current invocation already has a command.
    set -l cmd (commandline -opc)
    set -e cmd[1]
    argparse -s (__fish_devtab_global_optspecs) -- $cmd 2>/dev/null
    or return
    if set -q argv[1]
        # Also print the command, so this can be used to figure out what it is.
        echo $argv[1]
        return 1
    end
    return 0
end

function __fish_devtab_using_subcommand
    set -l cmd (__fish_devtab_needs_command)
    test -z "$cmd"
    and return 1
    contains -- $cmd[1] $argv
end

complete -c devtab -n "__fish_devtab_needs_command" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_needs_command" -s V -l version -d 'Print version'
complete -c devtab -n "__fish_devtab_needs_command" -f -a "init" -d 'Set up the companion once: start its background agent and connect it to the browser'
complete -c devtab -n "__fish_devtab_needs_command" -f -a "add" -d 'Add a project: read-only, or writable with --write; the current folder by default'
complete -c devtab -n "__fish_devtab_needs_command" -f -a "read-only" -d 'Make a project read-only ("view") at once'
complete -c devtab -n "__fish_devtab_needs_command" -f -a "remove" -d 'Remove a project from the companion (nothing in the project is touched)'
complete -c devtab -n "__fish_devtab_needs_command" -f -a "list" -d 'List the projects with their class, state and folder'
complete -c devtab -n "__fish_devtab_needs_command" -f -a "trust" -d 'Trust a folder: projects added inside it are writable without asking; or list trusted folders'
complete -c devtab -n "__fish_devtab_needs_command" -f -a "untrust" -d 'Stop trusting a folder; projects writable only through it become read-only'
complete -c devtab -n "__fish_devtab_needs_command" -f -a "push-allow" -d 'Let the page push the project of the current folder to a remote (the first push needs it)'
complete -c devtab -n "__fish_devtab_needs_command" -f -a "push-forget" -d 'Forget the page\'s permissions to push the project of the current folder'
complete -c devtab -n "__fish_devtab_needs_command" -f -a "env" -d 'The environment git and its hooks run with: capture it, show it, add folders and variables'
complete -c devtab -n "__fish_devtab_needs_command" -f -a "history" -d 'The local history of your projects: delete a project\'s, choose what the companion\'s copies leave out'
complete -c devtab -n "__fish_devtab_needs_command" -f -a "open" -d 'Open one file on the extension\'s Projects page, writable unless a rule makes it read-only'
complete -c devtab -n "__fish_devtab_needs_command" -f -a "files" -d 'The files you opened with `devtab open`: list them, forget them, choose whether files that run by themselves are writable'
complete -c devtab -n "__fish_devtab_needs_command" -f -a "browser" -d 'The browser `devtab open` starts when no DevTab.Dev page is open: find it, set it, show it'
complete -c devtab -n "__fish_devtab_needs_command" -f -a "integrate" -d 'How the companion meets your system: Finder\'s Open With, links devtab://, and what happens when no DevTab.Dev page is open'
complete -c devtab -n "__fish_devtab_needs_command" -f -a "status" -d 'Show whether the companion and its server run, and how many projects it has'
complete -c devtab -n "__fish_devtab_needs_command" -f -a "doctor" -d 'Check the installation and the running companion, and say what to fix'
complete -c devtab -n "__fish_devtab_needs_command" -f -a "journal" -d 'Print the companion\'s action journal (no paths, no contents)'
complete -c devtab -n "__fish_devtab_needs_command" -f -a "resume-requests" -d 'Accept the page\'s requests for confirmation again after three declines'
complete -c devtab -n "__fish_devtab_needs_command" -f -a "pause" -d 'Switch writing off everywhere: the page keeps reading, but writes nothing until `devtab resume`'
complete -c devtab -n "__fish_devtab_needs_command" -f -a "resume" -d 'Switch writing on again after `devtab pause` or the page paused it'
complete -c devtab -n "__fish_devtab_needs_command" -f -a "install-host" -d 'Register the companion with the browsers (Native Messaging host manifests)'
complete -c devtab -n "__fish_devtab_needs_command" -f -a "start" -d 'Start the companion through launchd'
complete -c devtab -n "__fish_devtab_needs_command" -f -a "stop" -d 'Stop the companion and its server'
complete -c devtab -n "__fish_devtab_needs_command" -f -a "about" -d 'Print versions, licences, and the pinned server\'s notices'
complete -c devtab -n "__fish_devtab_needs_command" -f -a "completions" -d 'Print shell completions for devtab'
complete -c devtab -n "__fish_devtab_needs_command" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c devtab -n "__fish_devtab_using_subcommand init" -l extension-id -d 'Also register the browser host for this development extension id (32 letters a–p, from chrome://extensions)' -r
complete -c devtab -n "__fish_devtab_using_subcommand init" -l yes -d 'Ask nothing: set up the agent, the browser host and the environment, and print the state (for scripts and sessions without a terminal)'
complete -c devtab -n "__fish_devtab_using_subcommand init" -l dry-run -d 'Print what would be written and run, and change nothing'
complete -c devtab -n "__fish_devtab_using_subcommand init" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand add" -l write -d 'Make the project writable ("mine"). Without a window for the current folder or a folder inside it, and inside a writable trusted folder; for another folder you type its name to confirm'
complete -c devtab -n "__fish_devtab_using_subcommand add" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand read-only" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand remove" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand list" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand trust" -l name -d 'The folder\'s name, shown on the Projects page (1–40 characters; default: the folder\'s own name)' -r
complete -c devtab -n "__fish_devtab_using_subcommand trust" -l read-only -d 'Projects inside are added without a window but stay read-only ("view")'
complete -c devtab -n "__fish_devtab_using_subcommand trust" -l writable -d 'Projects inside are writable ("mine"), the default for a new folder; for a folder other than the current one you type its name to confirm'
complete -c devtab -n "__fish_devtab_using_subcommand trust" -l list -d 'List the trusted folders instead'
complete -c devtab -n "__fish_devtab_using_subcommand trust" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand untrust" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand push-allow" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand push-forget" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand env; and not __fish_seen_subcommand_from capture show path-add keep help" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand env; and not __fish_seen_subcommand_from capture show path-add keep help" -f -a "capture" -d 'Capture PATH and named variables from your login shell now'
complete -c devtab -n "__fish_devtab_using_subcommand env; and not __fish_seen_subcommand_from capture show path-add keep help" -f -a "show" -d 'Print the captured environment and what was added to it'
complete -c devtab -n "__fish_devtab_using_subcommand env; and not __fish_seen_subcommand_from capture show path-add keep help" -f -a "path-add" -d 'Put a folder in front of PATH for git and its hooks, in every project or one'
complete -c devtab -n "__fish_devtab_using_subcommand env; and not __fish_seen_subcommand_from capture show path-add keep help" -f -a "keep" -d 'Keep a variable for git and its hooks: a name from your login shell, or NAME=VALUE for one project'
complete -c devtab -n "__fish_devtab_using_subcommand env; and not __fish_seen_subcommand_from capture show path-add keep help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c devtab -n "__fish_devtab_using_subcommand env; and __fish_seen_subcommand_from capture" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand env; and __fish_seen_subcommand_from show" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand env; and __fish_seen_subcommand_from path-add" -l project -d 'Only for this project: its folder or its id from `devtab list` (default: every project)' -r
complete -c devtab -n "__fish_devtab_using_subcommand env; and __fish_seen_subcommand_from path-add" -l inside-project -d 'Allow a folder inside an added project (hooks would run programs from the project\'s files)'
complete -c devtab -n "__fish_devtab_using_subcommand env; and __fish_seen_subcommand_from path-add" -l remove -d 'Take the folder away instead'
complete -c devtab -n "__fish_devtab_using_subcommand env; and __fish_seen_subcommand_from path-add" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand env; and __fish_seen_subcommand_from keep" -l project -d 'Only for this project: its folder or its id from `devtab list`' -r
complete -c devtab -n "__fish_devtab_using_subcommand env; and __fish_seen_subcommand_from keep" -l remove -d 'Forget the name instead (give the name only)'
complete -c devtab -n "__fish_devtab_using_subcommand env; and __fish_seen_subcommand_from keep" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand env; and __fish_seen_subcommand_from help" -f -a "capture" -d 'Capture PATH and named variables from your login shell now'
complete -c devtab -n "__fish_devtab_using_subcommand env; and __fish_seen_subcommand_from help" -f -a "show" -d 'Print the captured environment and what was added to it'
complete -c devtab -n "__fish_devtab_using_subcommand env; and __fish_seen_subcommand_from help" -f -a "path-add" -d 'Put a folder in front of PATH for git and its hooks, in every project or one'
complete -c devtab -n "__fish_devtab_using_subcommand env; and __fish_seen_subcommand_from help" -f -a "keep" -d 'Keep a variable for git and its hooks: a name from your login shell, or NAME=VALUE for one project'
complete -c devtab -n "__fish_devtab_using_subcommand env; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c devtab -n "__fish_devtab_using_subcommand history; and not __fish_seen_subcommand_from purge exclude include help" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand history; and not __fish_seen_subcommand_from purge exclude include help" -f -a "purge" -d 'Delete a project\'s local history: the server\'s and the companion\'s copies of its files'
complete -c devtab -n "__fish_devtab_using_subcommand history; and not __fish_seen_subcommand_from purge exclude include help" -f -a "exclude" -d 'Leave paths matching a pattern out of a project\'s automatic copies'
complete -c devtab -n "__fish_devtab_using_subcommand history; and not __fish_seen_subcommand_from purge exclude include help" -f -a "include" -d 'Take back a pattern excluded from a project\'s automatic copies'
complete -c devtab -n "__fish_devtab_using_subcommand history; and not __fish_seen_subcommand_from purge exclude include help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c devtab -n "__fish_devtab_using_subcommand history; and __fish_seen_subcommand_from purge" -l yes -d 'Delete without asking (for scripts and sessions without a terminal)'
complete -c devtab -n "__fish_devtab_using_subcommand history; and __fish_seen_subcommand_from purge" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand history; and __fish_seen_subcommand_from exclude" -l project -d 'The project: its folder or its id from `devtab list` (default: the current folder)' -r
complete -c devtab -n "__fish_devtab_using_subcommand history; and __fish_seen_subcommand_from exclude" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand history; and __fish_seen_subcommand_from include" -l project -d 'The project: its folder or its id from `devtab list` (default: the current folder)' -r
complete -c devtab -n "__fish_devtab_using_subcommand history; and __fish_seen_subcommand_from include" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand history; and __fish_seen_subcommand_from help" -f -a "purge" -d 'Delete a project\'s local history: the server\'s and the companion\'s copies of its files'
complete -c devtab -n "__fish_devtab_using_subcommand history; and __fish_seen_subcommand_from help" -f -a "exclude" -d 'Leave paths matching a pattern out of a project\'s automatic copies'
complete -c devtab -n "__fish_devtab_using_subcommand history; and __fish_seen_subcommand_from help" -f -a "include" -d 'Take back a pattern excluded from a project\'s automatic copies'
complete -c devtab -n "__fish_devtab_using_subcommand history; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c devtab -n "__fish_devtab_using_subcommand open" -l line -d 'The line to show, or the line and the column: N or N:M, counted from 1' -r
complete -c devtab -n "__fish_devtab_using_subcommand open" -l read-only -d 'Open it read-only, even where it could be written'
complete -c devtab -n "__fish_devtab_using_subcommand open" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand files; and not __fish_seen_subcommand_from list forget policy help" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand files; and not __fish_seen_subcommand_from list forget policy help" -f -a "list" -d 'List the open files with their mode'
complete -c devtab -n "__fish_devtab_using_subcommand files; and not __fish_seen_subcommand_from list forget policy help" -f -a "forget" -d 'Take the page\'s right to an open file back, at once (or to every one)'
complete -c devtab -n "__fish_devtab_using_subcommand files; and not __fish_seen_subcommand_from list forget policy help" -f -a "policy" -d 'Choose whether open files that run by themselves are writable or read-only'
complete -c devtab -n "__fish_devtab_using_subcommand files; and not __fish_seen_subcommand_from list forget policy help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c devtab -n "__fish_devtab_using_subcommand files; and __fish_seen_subcommand_from list" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand files; and __fish_seen_subcommand_from forget" -l all -d 'Forget every open file'
complete -c devtab -n "__fish_devtab_using_subcommand files; and __fish_seen_subcommand_from forget" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand files; and __fish_seen_subcommand_from policy" -l executes -d 'Whether open files that run by themselves (~/.zshrc, ~/.gitconfig, launch agents, …) are writable (`edit`) or read-only (`read`); without it, print the setting' -r -f -a "edit\t'Writable, marked; every write has its own journal line and a copy before it (the default)'
read\t'Read-only'"
complete -c devtab -n "__fish_devtab_using_subcommand files; and __fish_seen_subcommand_from policy" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand files; and __fish_seen_subcommand_from help" -f -a "list" -d 'List the open files with their mode'
complete -c devtab -n "__fish_devtab_using_subcommand files; and __fish_seen_subcommand_from help" -f -a "forget" -d 'Take the page\'s right to an open file back, at once (or to every one)'
complete -c devtab -n "__fish_devtab_using_subcommand files; and __fish_seen_subcommand_from help" -f -a "policy" -d 'Choose whether open files that run by themselves are writable or read-only'
complete -c devtab -n "__fish_devtab_using_subcommand files; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c devtab -n "__fish_devtab_using_subcommand browser; and not __fish_seen_subcommand_from detect set show help" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand browser; and not __fish_seen_subcommand_from detect set show help" -f -a "detect" -d 'Find the browsers and their profiles that hold the extension, and which one `devtab open` would start'
complete -c devtab -n "__fish_devtab_using_subcommand browser; and not __fish_seen_subcommand_from detect set show help" -f -a "set" -d 'Choose the browser, its executable, the profile and the extension `devtab open` starts'
complete -c devtab -n "__fish_devtab_using_subcommand browser; and not __fish_seen_subcommand_from detect set show help" -f -a "show" -d 'Print the browser settings and what happens when no page is open'
complete -c devtab -n "__fish_devtab_using_subcommand browser; and not __fish_seen_subcommand_from detect set show help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c devtab -n "__fish_devtab_using_subcommand browser; and __fish_seen_subcommand_from detect" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand browser; and __fish_seen_subcommand_from set" -l browser -d 'The browser an opening starts: chrome, edge, brave, vivaldi or chromium (Arc is not supported). Another browser than the one set forgets the --path and --profile set for it' -r -f -a "chrome\t''
edge\t''
brave\t''
vivaldi\t''
chromium\t''"
complete -c devtab -n "__fish_devtab_using_subcommand browser; and __fish_seen_subcommand_from set" -l path -d 'Its executable, when it is not in /Applications or ~/Applications (absolute, or relative to the current folder); needs --browser' -r -F
complete -c devtab -n "__fish_devtab_using_subcommand browser; and __fish_seen_subcommand_from set" -l profile -d 'The profile folder to start, as `devtab browser detect` lists it ("Default", "Profile 1"); needs --browser' -r
complete -c devtab -n "__fish_devtab_using_subcommand browser; and __fish_seen_subcommand_from set" -l extension -d 'Which extension\'s page opens: `store`, or `dev` for the unpacked development extension (only in a development build of the companion)' -r
complete -c devtab -n "__fish_devtab_using_subcommand browser; and __fish_seen_subcommand_from set" -l reset -d 'Forget everything set with this command: the companion finds the browser and the profile again'
complete -c devtab -n "__fish_devtab_using_subcommand browser; and __fish_seen_subcommand_from set" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand browser; and __fish_seen_subcommand_from show" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand browser; and __fish_seen_subcommand_from help" -f -a "detect" -d 'Find the browsers and their profiles that hold the extension, and which one `devtab open` would start'
complete -c devtab -n "__fish_devtab_using_subcommand browser; and __fish_seen_subcommand_from help" -f -a "set" -d 'Choose the browser, its executable, the profile and the extension `devtab open` starts'
complete -c devtab -n "__fish_devtab_using_subcommand browser; and __fish_seen_subcommand_from help" -f -a "show" -d 'Print the browser settings and what happens when no page is open'
complete -c devtab -n "__fish_devtab_using_subcommand browser; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c devtab -n "__fish_devtab_using_subcommand integrate; and not __fish_seen_subcommand_from status on off help" -l when-closed -d 'What `devtab open` and Open With do when no DevTab.Dev page is open: `start` the browser on the page (the default) or only `notify`' -r -f -a "start\t'Start the browser in the profile with the extension, on the extension\'s page (the default)'
notify\t'Only tell you; the file waits two minutes for the page'"
complete -c devtab -n "__fish_devtab_using_subcommand integrate; and not __fish_seen_subcommand_from status on off help" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand integrate; and not __fish_seen_subcommand_from status on off help" -f -a "status" -d 'Print what is on: Finder\'s Open With and links, their helpers, the file types, what happens without a page'
complete -c devtab -n "__fish_devtab_using_subcommand integrate; and not __fish_seen_subcommand_from status on off help" -f -a "on" -d 'Turn on an entry of the system: open-with puts DevTab.Dev into Finder\'s Open With menu, url lets links devtab:// in'
complete -c devtab -n "__fish_devtab_using_subcommand integrate; and not __fish_seen_subcommand_from status on off help" -f -a "off" -d 'Turn off an entry of the system: open-with takes DevTab.Dev out of Finder\'s Open With menu, url stops links devtab://'
complete -c devtab -n "__fish_devtab_using_subcommand integrate; and not __fish_seen_subcommand_from status on off help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c devtab -n "__fish_devtab_using_subcommand integrate; and __fish_seen_subcommand_from status" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand integrate; and __fish_seen_subcommand_from on" -l types -d 'The file types Open With opens: file name extensions separated by commas (md,txt,py), * for any file, or default' -r
complete -c devtab -n "__fish_devtab_using_subcommand integrate; and __fish_seen_subcommand_from on" -l no-extension -d 'Files whose name has no extension (.zshrc, .gitconfig, LICENSE, Makefile): accept them (the default; how they open is up to the rules of places) or refuse them' -r -f -a "accept\t'Accept them: secrets open read-only, files that run by themselves editable with a mark (the default)'
refuse\t'Refuse them with a sentence'"
complete -c devtab -n "__fish_devtab_using_subcommand integrate; and __fish_seen_subcommand_from on" -l outside -d 'A link to a file outside the added projects: refuse it (the default) or confirm it in the companion\'s window, then open it read-only (this version has no window, so it is refused either way)' -r -f -a "refuse\t'Refuse it in a sentence: links open only files of the added projects (the default)'
confirm\t'Ask in the companion\'s window ("Cancel" by default); confirmed, the file opens read-only'"
complete -c devtab -n "__fish_devtab_using_subcommand integrate; and __fish_seen_subcommand_from on" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand integrate; and __fish_seen_subcommand_from off" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand integrate; and __fish_seen_subcommand_from help" -f -a "status" -d 'Print what is on: Finder\'s Open With and links, their helpers, the file types, what happens without a page'
complete -c devtab -n "__fish_devtab_using_subcommand integrate; and __fish_seen_subcommand_from help" -f -a "on" -d 'Turn on an entry of the system: open-with puts DevTab.Dev into Finder\'s Open With menu, url lets links devtab:// in'
complete -c devtab -n "__fish_devtab_using_subcommand integrate; and __fish_seen_subcommand_from help" -f -a "off" -d 'Turn off an entry of the system: open-with takes DevTab.Dev out of Finder\'s Open With menu, url stops links devtab://'
complete -c devtab -n "__fish_devtab_using_subcommand integrate; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c devtab -n "__fish_devtab_using_subcommand status" -l verbose -d 'Also print where the server comes from: the repository and the commit of its source'
complete -c devtab -n "__fish_devtab_using_subcommand status" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand doctor" -l commit -d 'Also check a writable project\'s commit: its environment, its hooks, and a real run of its pre-commit hook (the project\'s folder or its id)' -r
complete -c devtab -n "__fish_devtab_using_subcommand doctor" -l verbose -d 'Also print project folders and file paths'
complete -c devtab -n "__fish_devtab_using_subcommand doctor" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand journal" -l lines -d 'How many of the last lines to print' -r
complete -c devtab -n "__fish_devtab_using_subcommand journal" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand resume-requests" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand pause" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand resume" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand install-host" -l extension-id -d 'The development extension\'s id: 32 letters a–p, as chrome://extensions shows it' -r
complete -c devtab -n "__fish_devtab_using_subcommand install-host" -l browser-dir -d 'A browser profile folder to register in, instead of the browsers found (repeat for several)' -r -F
complete -c devtab -n "__fish_devtab_using_subcommand install-host" -l dev -d 'Allow a development (unpacked) extension; needs --extension-id. Only in development builds of the companion'
complete -c devtab -n "__fish_devtab_using_subcommand install-host" -l remove -d 'Remove every manifest this command wrote, and host.toml'
complete -c devtab -n "__fish_devtab_using_subcommand install-host" -l dry-run -d 'Print what would be written, and change nothing'
complete -c devtab -n "__fish_devtab_using_subcommand install-host" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand start" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand stop" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand about" -l licence -d 'Print the companion\'s licence, and the server\'s licence and notices, in full'
complete -c devtab -n "__fish_devtab_using_subcommand about" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand completions" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c devtab -n "__fish_devtab_using_subcommand help; and not __fish_seen_subcommand_from init add read-only remove list trust untrust push-allow push-forget env history open files browser integrate status doctor journal resume-requests pause resume install-host start stop about completions help" -f -a "init" -d 'Set up the companion once: start its background agent and connect it to the browser'
complete -c devtab -n "__fish_devtab_using_subcommand help; and not __fish_seen_subcommand_from init add read-only remove list trust untrust push-allow push-forget env history open files browser integrate status doctor journal resume-requests pause resume install-host start stop about completions help" -f -a "add" -d 'Add a project: read-only, or writable with --write; the current folder by default'
complete -c devtab -n "__fish_devtab_using_subcommand help; and not __fish_seen_subcommand_from init add read-only remove list trust untrust push-allow push-forget env history open files browser integrate status doctor journal resume-requests pause resume install-host start stop about completions help" -f -a "read-only" -d 'Make a project read-only ("view") at once'
complete -c devtab -n "__fish_devtab_using_subcommand help; and not __fish_seen_subcommand_from init add read-only remove list trust untrust push-allow push-forget env history open files browser integrate status doctor journal resume-requests pause resume install-host start stop about completions help" -f -a "remove" -d 'Remove a project from the companion (nothing in the project is touched)'
complete -c devtab -n "__fish_devtab_using_subcommand help; and not __fish_seen_subcommand_from init add read-only remove list trust untrust push-allow push-forget env history open files browser integrate status doctor journal resume-requests pause resume install-host start stop about completions help" -f -a "list" -d 'List the projects with their class, state and folder'
complete -c devtab -n "__fish_devtab_using_subcommand help; and not __fish_seen_subcommand_from init add read-only remove list trust untrust push-allow push-forget env history open files browser integrate status doctor journal resume-requests pause resume install-host start stop about completions help" -f -a "trust" -d 'Trust a folder: projects added inside it are writable without asking; or list trusted folders'
complete -c devtab -n "__fish_devtab_using_subcommand help; and not __fish_seen_subcommand_from init add read-only remove list trust untrust push-allow push-forget env history open files browser integrate status doctor journal resume-requests pause resume install-host start stop about completions help" -f -a "untrust" -d 'Stop trusting a folder; projects writable only through it become read-only'
complete -c devtab -n "__fish_devtab_using_subcommand help; and not __fish_seen_subcommand_from init add read-only remove list trust untrust push-allow push-forget env history open files browser integrate status doctor journal resume-requests pause resume install-host start stop about completions help" -f -a "push-allow" -d 'Let the page push the project of the current folder to a remote (the first push needs it)'
complete -c devtab -n "__fish_devtab_using_subcommand help; and not __fish_seen_subcommand_from init add read-only remove list trust untrust push-allow push-forget env history open files browser integrate status doctor journal resume-requests pause resume install-host start stop about completions help" -f -a "push-forget" -d 'Forget the page\'s permissions to push the project of the current folder'
complete -c devtab -n "__fish_devtab_using_subcommand help; and not __fish_seen_subcommand_from init add read-only remove list trust untrust push-allow push-forget env history open files browser integrate status doctor journal resume-requests pause resume install-host start stop about completions help" -f -a "env" -d 'The environment git and its hooks run with: capture it, show it, add folders and variables'
complete -c devtab -n "__fish_devtab_using_subcommand help; and not __fish_seen_subcommand_from init add read-only remove list trust untrust push-allow push-forget env history open files browser integrate status doctor journal resume-requests pause resume install-host start stop about completions help" -f -a "history" -d 'The local history of your projects: delete a project\'s, choose what the companion\'s copies leave out'
complete -c devtab -n "__fish_devtab_using_subcommand help; and not __fish_seen_subcommand_from init add read-only remove list trust untrust push-allow push-forget env history open files browser integrate status doctor journal resume-requests pause resume install-host start stop about completions help" -f -a "open" -d 'Open one file on the extension\'s Projects page, writable unless a rule makes it read-only'
complete -c devtab -n "__fish_devtab_using_subcommand help; and not __fish_seen_subcommand_from init add read-only remove list trust untrust push-allow push-forget env history open files browser integrate status doctor journal resume-requests pause resume install-host start stop about completions help" -f -a "files" -d 'The files you opened with `devtab open`: list them, forget them, choose whether files that run by themselves are writable'
complete -c devtab -n "__fish_devtab_using_subcommand help; and not __fish_seen_subcommand_from init add read-only remove list trust untrust push-allow push-forget env history open files browser integrate status doctor journal resume-requests pause resume install-host start stop about completions help" -f -a "browser" -d 'The browser `devtab open` starts when no DevTab.Dev page is open: find it, set it, show it'
complete -c devtab -n "__fish_devtab_using_subcommand help; and not __fish_seen_subcommand_from init add read-only remove list trust untrust push-allow push-forget env history open files browser integrate status doctor journal resume-requests pause resume install-host start stop about completions help" -f -a "integrate" -d 'How the companion meets your system: Finder\'s Open With, links devtab://, and what happens when no DevTab.Dev page is open'
complete -c devtab -n "__fish_devtab_using_subcommand help; and not __fish_seen_subcommand_from init add read-only remove list trust untrust push-allow push-forget env history open files browser integrate status doctor journal resume-requests pause resume install-host start stop about completions help" -f -a "status" -d 'Show whether the companion and its server run, and how many projects it has'
complete -c devtab -n "__fish_devtab_using_subcommand help; and not __fish_seen_subcommand_from init add read-only remove list trust untrust push-allow push-forget env history open files browser integrate status doctor journal resume-requests pause resume install-host start stop about completions help" -f -a "doctor" -d 'Check the installation and the running companion, and say what to fix'
complete -c devtab -n "__fish_devtab_using_subcommand help; and not __fish_seen_subcommand_from init add read-only remove list trust untrust push-allow push-forget env history open files browser integrate status doctor journal resume-requests pause resume install-host start stop about completions help" -f -a "journal" -d 'Print the companion\'s action journal (no paths, no contents)'
complete -c devtab -n "__fish_devtab_using_subcommand help; and not __fish_seen_subcommand_from init add read-only remove list trust untrust push-allow push-forget env history open files browser integrate status doctor journal resume-requests pause resume install-host start stop about completions help" -f -a "resume-requests" -d 'Accept the page\'s requests for confirmation again after three declines'
complete -c devtab -n "__fish_devtab_using_subcommand help; and not __fish_seen_subcommand_from init add read-only remove list trust untrust push-allow push-forget env history open files browser integrate status doctor journal resume-requests pause resume install-host start stop about completions help" -f -a "pause" -d 'Switch writing off everywhere: the page keeps reading, but writes nothing until `devtab resume`'
complete -c devtab -n "__fish_devtab_using_subcommand help; and not __fish_seen_subcommand_from init add read-only remove list trust untrust push-allow push-forget env history open files browser integrate status doctor journal resume-requests pause resume install-host start stop about completions help" -f -a "resume" -d 'Switch writing on again after `devtab pause` or the page paused it'
complete -c devtab -n "__fish_devtab_using_subcommand help; and not __fish_seen_subcommand_from init add read-only remove list trust untrust push-allow push-forget env history open files browser integrate status doctor journal resume-requests pause resume install-host start stop about completions help" -f -a "install-host" -d 'Register the companion with the browsers (Native Messaging host manifests)'
complete -c devtab -n "__fish_devtab_using_subcommand help; and not __fish_seen_subcommand_from init add read-only remove list trust untrust push-allow push-forget env history open files browser integrate status doctor journal resume-requests pause resume install-host start stop about completions help" -f -a "start" -d 'Start the companion through launchd'
complete -c devtab -n "__fish_devtab_using_subcommand help; and not __fish_seen_subcommand_from init add read-only remove list trust untrust push-allow push-forget env history open files browser integrate status doctor journal resume-requests pause resume install-host start stop about completions help" -f -a "stop" -d 'Stop the companion and its server'
complete -c devtab -n "__fish_devtab_using_subcommand help; and not __fish_seen_subcommand_from init add read-only remove list trust untrust push-allow push-forget env history open files browser integrate status doctor journal resume-requests pause resume install-host start stop about completions help" -f -a "about" -d 'Print versions, licences, and the pinned server\'s notices'
complete -c devtab -n "__fish_devtab_using_subcommand help; and not __fish_seen_subcommand_from init add read-only remove list trust untrust push-allow push-forget env history open files browser integrate status doctor journal resume-requests pause resume install-host start stop about completions help" -f -a "completions" -d 'Print shell completions for devtab'
complete -c devtab -n "__fish_devtab_using_subcommand help; and not __fish_seen_subcommand_from init add read-only remove list trust untrust push-allow push-forget env history open files browser integrate status doctor journal resume-requests pause resume install-host start stop about completions help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c devtab -n "__fish_devtab_using_subcommand help; and __fish_seen_subcommand_from env" -f -a "capture" -d 'Capture PATH and named variables from your login shell now'
complete -c devtab -n "__fish_devtab_using_subcommand help; and __fish_seen_subcommand_from env" -f -a "show" -d 'Print the captured environment and what was added to it'
complete -c devtab -n "__fish_devtab_using_subcommand help; and __fish_seen_subcommand_from env" -f -a "path-add" -d 'Put a folder in front of PATH for git and its hooks, in every project or one'
complete -c devtab -n "__fish_devtab_using_subcommand help; and __fish_seen_subcommand_from env" -f -a "keep" -d 'Keep a variable for git and its hooks: a name from your login shell, or NAME=VALUE for one project'
complete -c devtab -n "__fish_devtab_using_subcommand help; and __fish_seen_subcommand_from history" -f -a "purge" -d 'Delete a project\'s local history: the server\'s and the companion\'s copies of its files'
complete -c devtab -n "__fish_devtab_using_subcommand help; and __fish_seen_subcommand_from history" -f -a "exclude" -d 'Leave paths matching a pattern out of a project\'s automatic copies'
complete -c devtab -n "__fish_devtab_using_subcommand help; and __fish_seen_subcommand_from history" -f -a "include" -d 'Take back a pattern excluded from a project\'s automatic copies'
complete -c devtab -n "__fish_devtab_using_subcommand help; and __fish_seen_subcommand_from files" -f -a "list" -d 'List the open files with their mode'
complete -c devtab -n "__fish_devtab_using_subcommand help; and __fish_seen_subcommand_from files" -f -a "forget" -d 'Take the page\'s right to an open file back, at once (or to every one)'
complete -c devtab -n "__fish_devtab_using_subcommand help; and __fish_seen_subcommand_from files" -f -a "policy" -d 'Choose whether open files that run by themselves are writable or read-only'
complete -c devtab -n "__fish_devtab_using_subcommand help; and __fish_seen_subcommand_from browser" -f -a "detect" -d 'Find the browsers and their profiles that hold the extension, and which one `devtab open` would start'
complete -c devtab -n "__fish_devtab_using_subcommand help; and __fish_seen_subcommand_from browser" -f -a "set" -d 'Choose the browser, its executable, the profile and the extension `devtab open` starts'
complete -c devtab -n "__fish_devtab_using_subcommand help; and __fish_seen_subcommand_from browser" -f -a "show" -d 'Print the browser settings and what happens when no page is open'
complete -c devtab -n "__fish_devtab_using_subcommand help; and __fish_seen_subcommand_from integrate" -f -a "status" -d 'Print what is on: Finder\'s Open With and links, their helpers, the file types, what happens without a page'
complete -c devtab -n "__fish_devtab_using_subcommand help; and __fish_seen_subcommand_from integrate" -f -a "on" -d 'Turn on an entry of the system: open-with puts DevTab.Dev into Finder\'s Open With menu, url lets links devtab:// in'
complete -c devtab -n "__fish_devtab_using_subcommand help; and __fish_seen_subcommand_from integrate" -f -a "off" -d 'Turn off an entry of the system: open-with takes DevTab.Dev out of Finder\'s Open With menu, url stops links devtab://'
