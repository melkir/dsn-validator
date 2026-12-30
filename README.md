# dsn-validator

Check and correct French DSN payroll declarations offline, from a command line, an
editor, an AI assistant, Rust or JavaScript. The engine reproduces the diagnostics of the
official DSN-Val validator: release 2026.1.0.20 for the norm P26V01, and 2027.1.0.7
for P27V01. Each declaration is checked against the norm that it names.

Results are always partial: DSN-Val remains the authority. See the
[roadmap](docs/ROADMAP.md) for the gaps and the [findings](docs/FINDINGS.md) for
how DSN-Val behaves.

## Install from source

Install [mise](https://mise.jdx.dev), Git and a native linker. On macOS the
Xcode Command Line Tools provide Git and the linker. On Ubuntu install
`git`, `build-essential`, `curl` and `libdigest-sha-perl` (for `shasum`).

```sh
git clone https://github.com/melkir/dsn-validator.git
cd dsn-validator
mise trust && mise install
mise run setup
mise exec -- cargo install --locked --path .
dsn check tests/cases/valid.dsn
```

On first setup, `mise` installs dependencies and downloads both complete DSN-Val
ZIPs (about 230 MB total). Later runs reuse the archives in `.cache/` and verify
their checksums. The Rust build extracts only the norm models and reference
tables from each archive. The installed command needs neither Java nor Docker. If your shell cannot find `dsn`, add `~/.cargo/bin`
to your `PATH`.

## Command line

```sh
dsn check june.dsn july.dsn
dsn check dsn/                # every .dsn file in a folder and below
dsn check june.dsn --fix      # correct the file
dsn show june.dsn 57 85-90    # read lines, with the name of each field
dsn show june.dsn S21.G00.51.010   # or every line that holds a field
dsn edit june.dsn --set 57=00001
dsn check --json - < june.dsn
dsn describe S21.G00.30.018   # a field and its rules, for each norm
```

Both norms are compiled into the command. It needs no other file and never connects to
the network.

Errors come first, then warnings. The same problem is shown once, at its first
`file:line:`, with the other lines and sometimes a way to correct it. `--json`
lists every occurrence. The exit code is the most serious one of all files:

| Exit | Meaning |
|---:|---|
| 0 | No error among the rules that ran |
| 1 | At least one error. Warnings alone do not count |
| 2 | Invalid option, or unreadable file |
| 3 | Not checked, because the norm of the file is not supported, or named several times |

### Corrections

`dsn check june.dsn --fix` writes to the file itself. It only makes the corrections
that have a single possible answer: spaces around a separator or a value, if the
rest is well formed, values that are only written differently (`34,40` for `34.40`,
`31/05/1990` for `31051990`, `1` for `01` in a list of codes), and the totals at the
end of the file. A wrong total can also mean that lines are missing, so check
that first: without `--fix`, nothing is written and these errors are marked.

It prints each line before and after, then the errors that are left, and the exit
code is about those. They need a choice: make it with `dsn edit`, in an editor or with
an assistant. With `--json`, only the remaining errors are printed.

The file is replaced at once, so a full disk or a crash leaves the old one intact.

`dsn edit` changes lines and keeps the encoding of the file (ISO-8859-1), which other
tools may damage. It updates the totals when lines are added or deleted, prints each
line before and after, then checks the file. It refuses a file whose norm is not
supported, and new accents in a file saved in UTF-8. Each option can be repeated, and
the numbers are those of the file before the command:

| Option | Effect |
|---|---|
| `--set 57=00001` | Give line 57 another value |
| `--set S10.G00.02.004=a@b.fr` | The same for a field that occurs once. Otherwise the command lists the lines |
| `--add 64:S21.G00.40.039=200` | Add a field to the block of line 64, at its place |
| `--delete 20-22` | Delete lines |
| `--move 93-95:87` | Move lines right after line 87 |

## Use it in an editor

`dsn lsp` is a language server. It underlines errors while you type,
explains fields and their values, suggests the allowed values, and offers
corrections that you choose. For VS Code and Cursor:

```sh
mise run extension
code --install-extension target/dsn-validator.vsix     # or cursor
```

See [its README](editors/vscode/README.md) for the settings. Another editor can run
`dsn lsp` for `.dsn` files if it supports the Language Server Protocol.
It must open them in ISO-8859-1: the server warns when a file is in UTF-8, or was
opened as such.

The declaration stays on your computer. The server opens no connection.

## Use it from an AI assistant

An assistant that can run commands, such as Claude Code, only needs the `dsn` command
and [the skill](skills/dsn/SKILL.md) that explains it. Copy `skills/dsn` to
`.claude/skills/` in your project. The assistant then reads the lines that it needs, and
its provider receives them.

An assistant that cannot run commands, or that must not see declared values, can use the
server below instead.

`dsn mcp` lets an assistant that supports the Model Context Protocol
explain errors and prepare corrections. With Claude Code:

```sh
claude mcp add dsn -- dsn mcp
```

Then ask, for instance, "Check june.dsn and help me correct it".

- The assistant receives error codes, messages, line numbers, field
  descriptions and the path of the file. These go to its provider, including
  texts from the official validator. Declared values are left out.
- If it needs some lines, it must say why, and they are sent only if you accept.
- The values that you give it in the conversation also go to its provider.
- Before saving, a dialog shows each change, before and after. The file is only
  corrected if you accept.

The server controls only its own tools. An assistant that can open files
could still read the declaration directly, and its provider would then receive
the values. Refuse that request, or deny it in the assistant's permissions.

The dialogs need a client that supports MCP elicitation, such as an interactive
Claude Code session. Without it, the assistant can check and explain,
but not read lines or edit. Edit the file yourself, then check it again.

The server runs locally over standard input and output and opens no connection.

## Landing page

`mise run web` builds the page that presents the project in target/web, and shows it on
http://127.0.0.1:4173. It is static and does not check files. Its results were
recorded with the engine. A test checks those of the example, and `mise run bench` writes
the times in web/bench.json, which the page reads.

The [Pages workflow](.github/workflows/pages.yml) publishes it on
https://melkir.github.io/dsn-validator/ when it changes on `main`.

## Use it from a program

`mise run package` builds a JavaScript package in dist/ for Node, Bun, Deno and
browsers. See [its README](js/README.md). In Rust:

```rust
let norm = Norm::of(&declaration); // the one that it names, or the latest
let report = norm.check(&declaration, 2026);
let fixed = norm.fix(&declaration, 2026)?; // what has a single possible answer
```

The last argument is the current year, which rules on birth dates need. The
command line, the package and the Rust library return the same report:

```json
{
  "outcome": "errors",
  "norm": "P26V01",
  "notice": "Contrôle partiel. Seul DSN-Val fait foi.",
  "diagnostics": [{
    "code": "CST-06",
    "severity": "error",
    "line": 12,
    "field": "S10.G00.02.002",
    "name": "Nom et prénom du contact",
    "message": "La rubrique est vide."
  }],
  "skipped": []
}
```

- `outcome` is `errors`, `no_errors` or `not_checked`. Treat the last one as a
  failure. `no_errors` is not an official acceptance.
- `skipped` lists the rules that a missing or unusable value kept from running.
- On the command line, `file` comes first and names the file.
- `severity` is `error` when DSN-Val rejects the declaration, else `warning`.
- `message` never quotes the declaration. `field` and `line` still locate personal
  data, so keep reports private.

## Development

After [setup](#install-from-source), use Docker to run DSN-Val for comparison.
The [verification workflow](.github/workflows/verify.yml) runs the same checks
on pushes to `main` and pull requests.

```sh
mise run setup:reference    # build the DSN-Val images
mise run verify             # lint, test and compare with DSN-Val
mise run compare FILE.dsn   # compare one synthetic file
mise run fuzz               # compare random changes to the test files
mise run dsn check FILE     # run the command line from the sources
```

`compare` checks that the command line, the WASM module and DSN-Val agree on the
code, severity, field and line of every error, and on the messages that DSN-Val
has in French, for each file in `tests/cases`. It also converts each file for
2026 to the norm of 2027 and compares it again. It keeps the reports of DSN-Val in
.cache/reports until the end of the year, so only new files take time, about two
seconds each. `fuzz` prints its seed: `mise run fuzz 40 SEED` makes the same files again,
in .cache/fuzz. Add a file that differs to `tests/cases`. The container has no network. Never use real declarations.

### How the rules are compiled

`build.rs` calls [tools/rules](tools/rules), which reads the two official norms, writes
each condition in [CEL](https://cel.dev), then compiles the CEL into Rust. What the two
years or several kinds of declaration share is compiled once. The generated file,
`norms.rs` in the build folder under target/, shows the CEL above each function. The engine
has no reader for the norm and no interpreter: the rules call the typed functions of
[src/eval.rs](src/eval.rs). A function that is missing there stops the build. The rules that
DSN-Val writes in Java are in [src/java.rs](src/java.rs).

To use another Docker engine, set `DOCKER_CONTEXT` under `[env]` in the untracked
mise.local.toml.

`mise run update` asks the separate
[scraper](https://github.com/melkir/net-entreprise-scraper) for the latest
release of the series 2026.1 and 2027.1, downloads them, updates the pinned versions
and checksums, and lists the files of DSN-Val that changed. A changed Java class needs
a review, because those rules are written by hand here. An archive replaced under the
same version is handled the same way. The checksum pins the
downloaded bytes but does not prove who published them.

The [daily update workflow](.github/workflows/update.yml) verifies new releases
and opens a pull request, as a draft if verification fails. Enable pull request
creation by GitHub Actions in the repository settings. The runner downloads
the pinned archives afresh. If the supplier replaces one under the same version,
setup fails its checksum check. Run `mise run update` in a clean checkout that
still has the original ZIP in `.cache/` to review the differences before updating
the pin. No workflow publishes archives or builds of the engine.

## License

The [MIT License](LICENSE) applies to this project’s code. It does not cover DSN-Val or its norm.
