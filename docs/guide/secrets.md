# Secret files

Some files hold passwords, tokens and keys: `.env`, `server.pem`, `id_ed25519`, `.npmrc`. The companion calls them
secrets. The Projects page may show you a secret, but it never changes one, and the companion keeps no copy of it.
This page says which files are secrets, what that changes, and how to add names of your own or take one off the list.

## What a secret is

The companion knows a secret **by its file name only**, in any folder of a project. It does not look inside files: a
token pasted into `config.yaml` is not found (see "Secrets in other files" below).

The built-in list:

| Pattern | What it covers |
|---|---|
| `.env`, `.env.*` | environment files: `.env`, `.env.local`, `.env.production`, … |
| `*.pem`, `*.key`, `*.p12`, `*.pfx`, `*.keystore`, `*.jks` | certificates, private keys, key stores |
| `id_rsa*`, `id_ed25519*`, `id_ecdsa*` | SSH keys (and their `.pub` halves) |
| `.npmrc`, `.pypirc`, `.netrc`, `.git-credentials` | package registry and network credentials |
| `credentials.json` | cloud and API credentials |
| `*.tfvars` | Terraform variables |

Templates are **not** secrets: they list the names a project needs, without values, and are committed on purpose.

| Built-in exception | |
|---|---|
| `.env.example`, `.env.sample`, `.env.template`, `.env.dist` | templates of `.env` |
| `.env.*.example` | templates of one environment: `.env.production.example`, … |

Names are compared without case — `.ENV` and `ID_RSA` are secrets too — and after Unicode normalisation. In a
pattern, `*` stands for any run of characters (at most one `*` per pattern).

`devtab secrets list` prints the list in effect, with where each pattern comes from:

```
$ devtab secrets list
Secret files, by name (compared without case; * stands for any run of characters):
  .env              built-in
  .env.*            built-in
  …
  *.vault           yours
Not secrets, even where a pattern above matches (yours win over every pattern):
  .env.example      built-in exception
  …
```

## What the page can and cannot do with a secret

| | A secret | Any other file |
|---|---|---|
| See it in the tree, read it | yes, marked as a secret (`secret: true`) | yes |
| Save, create, rename to or from, delete, restore from history | never: `secret-file` — "secret files are shown read-only and never written from the browser" | in a writable project |
| Rename or delete a folder holding one | never: `secret-file` | in a writable project |
| The companion's automatic copies (local history) | left out | kept |
| Opened with `devtab open` or Open With | read-only, reason `secret` | writable unless another rule says otherwise |
| A link `devtab://file/…` to it | refused, the same answer as a missing file | opens as the rules of links say |

The page reads secrets because it shows you your project — that is accepted on purpose: a page that went wrong can
read them, it cannot change them. Edit secrets in your own editor.

Besides names, some **places** are secret for files you open outside your projects, whatever the file is called:
`~/.ssh`, `~/.gnupg`, `~/.aws`, `~/.kube`, `~/.azure`, `~/.config/gh`, `~/.config/gcloud`, `~/.docker/config.json`,
the keychains, the browsers' data folders and the companion's own state folder ([Opening one file](open-files.md)).

## Adding a name of your own

When your projects keep secrets in files the built-in list does not know:

```
$ devtab secrets add '*.vault'
Files named *.vault are secrets now. To undo: devtab secrets add --remove '*.vault'
```

Quote a pattern with `*` so that your shell does not expand it. A pattern of yours:

- is a file name or a name with one `*`: `prod.secrets`, `*.vault`, `secrets-*`;
- is refused when it is empty, `*` alone, has a `/` or `\` (a secret is a secret in every folder, so a pattern names
  a file, never a path), control or invisible characters, more than one `*`, or more than 128 characters; you can
  have up to 100;
- wins over a built-in exception: `devtab secrets add .env.example` makes templates secrets again.

## Making a name not a secret

When a built-in pattern catches a file that holds nothing secret, or a pattern of yours catches too much:

```
$ devtab secrets except public.vault
Files named public.vault are not secrets now, unless they are in a secret place. To undo: devtab secrets except --remove public.vault
```

Your exceptions win over every pattern, built-in or yours. An exception takes protection away: in a writable project
the page may then write such files, and the companion's copies keep them. Excepting a name a built-in pattern covers —
`.env`, `*.key`, … — is allowed, and `devtab doctor` warns about each such exception:

```
warn  secret names: your exception .env takes names from the built-in .env: the page may write such files and the companion's copies keep them; `devtab secrets except --remove .env` takes it back
```

Exceptions apply to names only: a file in a secret place (`~/.ssh/config`, `~/.aws/config`) stays secret.

## What a change does, and how to undo it

Both lists are kept in `config.toml`, in the companion's state folder:

```toml
[secrets]
names = ["*.vault"]
except = ["public.vault"]
```

A change applies at once, without restarting the companion, to every rule that asks whether a file is a secret: the
tree's and `file.read`'s marks, every write, the companion's copies, the files you open, links.

- **A new secret pattern.** Matching files are read-only for the page from now on, also files you have open already.
  Copies the companion kept of them before stay until they age out (five working days by default, `devtab history keep`) or `devtab history purge`.
- **A new exception.** Matching files can be written in writable projects from now on, and are copied. A file you
  opened read-only as a secret stays read-only until you open it again.

To undo, run the same command with `--remove`: `devtab secrets add --remove '*.vault'`,
`devtab secrets except --remove public.vault`. A built-in pattern or exception cannot be removed; except the name
instead, or add it as a pattern of yours. Editing `config.toml` by hand works too, but only from the companion's next
start, and a pattern the command would refuse keeps the companion from starting, with the reason; the command checks
the pattern first and applies it at once.

`devtab doctor` shows the built-in list's size, your patterns and exceptions in one line.

## The page cannot change the list

There is no method of the API that reads or changes your patterns or exceptions: only `devtab secrets` in your
terminal does. A page that went wrong cannot make a secret writable by declaring it an exception. The journal records
each change — whether it added or removed, whether anything changed, how many patterns each list holds — and never the
pattern itself.

## Secrets in other files

Detection by name cannot see a secret inside an ordinary file: an API key in `settings.py`, a token copied from `.env`
into `README.md`. That is the job of your repository's git hooks — a `pre-commit` or `pre-push` hook running
[gitleaks](https://github.com/gitleaks/gitleaks) or a similar scanner. A commit from the page runs the repository's
hooks as a commit in your terminal does, and a push from the page never skips `pre-push`
([Committing](committing.md), [Pushing](push.md)). In a repository without such a hook, a page that went wrong could
copy a secret it read into a tracked file and commit it; the permission you give before the first push of a project
to a remote (`devtab push-allow`, [Pushing](push.md)) is then the last check.

All the commands: `devtab help secrets`, [../commands.md](../commands.md).
