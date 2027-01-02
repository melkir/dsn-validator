# dsn-validator

Check and correct French DSN payroll declarations offline, from a command line, an
editor, an AI assistant, Rust or JavaScript. [See how it works](https://melkir.github.io/dsn-validator/) (in French).

It reproduces the diagnostics of the official DSN-Val validator: release 2026.1.0.20 for
the norm P26V01, and 2027.1.0.7 for P27V01. Each declaration is checked against the norm
that it names. Results are always partial: DSN-Val remains the authority. See the
[known gaps](docs/ROADMAP.md#known-gaps).

## Install from source

Install [mise](https://mise.jdx.dev), Git and a native linker: the Xcode Command Line
Tools on macOS, or `git build-essential curl libdigest-sha-perl` on Ubuntu.

```sh
git clone https://github.com/melkir/dsn-validator.git
cd dsn-validator
mise trust && mise install
mise run setup    # downloads both DSN-Val archives, about 230 MB
mise exec -- cargo install --locked --path .
dsn check tests/cases/valid.dsn
```

If your shell cannot find `dsn`, add `~/.cargo/bin` to your `PATH`. The installed command
holds both norms. It needs neither Java nor Docker, and never connects to the network.

## Command line

```sh
dsn check june.dsn                  # or a folder
dsn check june.dsn --fix            # make the corrections with a single possible answer
dsn show june.dsn 57 85-90          # read lines, with the name of each field
dsn edit june.dsn --set 57=00001    # change a line, then check the file
dsn describe S21.G00.30.018         # a field and its rules, for each norm
```

`--fix` and `edit` write to the file itself, and print each line before and after.
`--fix` also recalculates the totals. A wrong total can mean that lines are missing, so run
`dsn check` alone first, or add `--dry-run` to see the changes without writing them.

See [the commands](docs/COMMANDS.md) for the exit codes, the corrections, the options of
`edit` and the JSON report.

## Use it in an editor

`dsn lsp` is a language server. It underlines errors while you type, explains fields and
offers corrections. For VS Code and Cursor:

```sh
mise run extension
code --install-extension target/dsn-validator.vsix     # or cursor
```

See [its README](editors/vscode/README.md) for the settings. Another editor must run
`dsn lsp` for `.dsn` files and open them in ISO-8859-1.

## Use it from an AI assistant

- **An assistant that runs commands**, such as Claude Code: copy [skills/dsn](skills/dsn/SKILL.md)
  to `.claude/skills/` in your project. The lines that it reads go to its provider.
- **An assistant that must not see declared values**: use the MCP server. It sends errors
  without values, and asks you before it shares a line or changes the file.

  ```sh
  claude mcp add dsn -- dsn mcp
  ```

  The server controls only its own tools: an assistant that can open files could still read
  the declaration. See [what is shared](docs/COMMANDS.md#the-mcp-server).

## Use it from a program

`mise run package` builds a [JavaScript package](js/README.md) in dist/ for Node, Bun, Deno
and browsers.

In Rust, point to your clone of this repository, after `mise run setup`:

```toml
dsn-validator = { path = "../dsn-validator" }
```

```rust
use dsn_validator::Norm;

let declaration = std::fs::read("june.dsn")?; // bytes, as the file is in ISO-8859-1
let norm = Norm::of(&declaration); // the one that the file names, or the latest

// The current year, for rules on birth dates.
let report = norm.check(&declaration, 2026);
for problem in &report.diagnostics {
    println!("{:?} {}", problem.line, problem.message);
}

// Correct what has a single possible answer. Nothing is written until you do it.
let fixed = norm.fix(&declaration, 2026)?;
std::fs::write("june.dsn", &fixed.output)?;
```

## Development

See [how to test and update the engine](docs/DEVELOPMENT.md), [the roadmap](docs/ROADMAP.md)
and [how DSN-Val behaves](docs/FINDINGS.md). Never use real declarations in tests.

## License

The [MIT License](LICENSE) applies to this project’s code. It does not cover DSN-Val or its norm.
