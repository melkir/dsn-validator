# Commands

`dsn --help` lists every command, and `dsn check --help` its options.

```sh
dsn check june.dsn july.dsn        # several files
dsn check dsn/                     # every .dsn file in a folder and below
dsn check --json - < june.dsn      # the standard input
dsn show june.dsn S21.G00.51.010   # every line that holds a field
```

## Results

Several files are checked at once, one per core, and reported in order. `--fix` takes them
one by one. Errors come first, then warnings. The same problem is shown once, at its first
`file:line:`, with the other lines and sometimes a way to correct it. `--json`
lists every occurrence. The exit code is the most serious one of all files:

| Exit | Meaning |
|---:|---|
| 0 | No error among the rules that ran |
| 1 | At least one error. Warnings alone do not count |
| 2 | Invalid option, or unreadable file |
| 3 | Not checked, because the norm of the file is not supported, or named several times |

## Corrections

`dsn check june.dsn --fix` writes to the file itself. It only makes the corrections
that have a single possible answer: spaces around a separator or a value, if the
rest is well formed, values that are only written differently (`34,40` for `34.40`,
`31/05/1990` for `31051990`, `1` for `01` in a list of codes), and the totals at the
end of the file. A wrong total can also mean that lines are missing, so check
that first: without `--fix`, nothing is written and these errors are marked.

The engine checks the whole file after the automatic corrections. It keeps them only if
they remove diagnostics without introducing any, even on other lines. Otherwise it tries
them in smaller groups, to leave only the ones at fault for review. With many corrections,
a few others of the same group may be left too. Totals are corrected separately.
It repeats until another pass would leave the file unchanged.

It prints each line before and after, then the errors that are left, and the exit
code is about those. They need a choice: make it with `dsn edit`, in an editor or with
an assistant. With `--json`, only the remaining errors are printed.

`dsn check june.dsn --fix --dry-run` prints the same without writing anything. The errors,
their line numbers and the exit code are those of the corrected file, so use `dsn check`
alone to know whether the file is valid now. Unlike `dsn check`, it prints declared values.
`dsn edit` has the same option. It cannot be used with `--json`.

Both `check --fix` and `edit` compare the file with the original bytes just before
replacing it atomically. If the contents have changed, the command stops. Avoid
simultaneous writes because another writer can still act between comparison and replacement.
Existing lines keep their LF or CRLF endings. Added lines use the more frequent
ending, with LF on a tie.

## Edits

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

## Report

`dsn check --json`, the JavaScript package and the Rust library return the same report:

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

## The MCP server

Add `dsn mcp` to an assistant as in the [README](../README.md#use-it-from-an-ai-assistant).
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
