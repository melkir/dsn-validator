# Roadmap

The engine reproduces DSN-Val 2026.1.0.20 for the norm P26V01 and 2027.1.0.7 for
P27V01: the structural checks and the 748 and 766 rules that they run. Every
diagnostic matches on 545 synthetic files checked under both norms, 88 specific
to P27V01 and three without a norm. Nine rules never report an
error there, because they cannot fail. Results stay partial, because these files
do not prove parity on every declaration.

## Known gaps

- DSN-Val ignores fields differently when a block without a parent interrupts
  the header of a declaration. Both engines reject such a file, but some diagnostics
  differ.
- A file with two S10.G00.00 blocks, such as two files put together, is not checked.
  DSN-Val checks it and rejects it.
- Controls for registered delegates and occupation codes omit the field, so a
  real key is untested.
- Complex contract histories are only covered by monthly and termination cases.

## Next

1. **Source releases.** Verify changes on pushes and pull requests. Keep downloads
   and registry publication disabled. A future binary release would need a
   workflow to test tags and package each supported platform.
2. **The next norm.** `mise run update` stays within the series 2026.1 and 2027.1.
   A new year needs its own port. Remove 2026 when nobody files with it.

## Decisions

- **One engine for both years.** Each file names its norm. Both are in the program, and
  what they share is there once. `Edition` marks the few places where
  the validators themselves behave differently.
- **Compile the rules.** The build turns the official norms into Rust.
  The interpreter needed the 8 MB of each norm at run time and took most of a normal
  check to read them. Now a small file takes 3 ms instead of 36, in 5 MB of memory
  instead of 32, and nothing has to be installed. Whole files are otherwise about 10%
  faster. The WASM module grew from 0.50 to 0.75 MB compressed. A new release needs a
  new build.
- **No language between the norm and Rust.** The build wrote each condition in CEL, a public
  language, then read it back. Nobody wrote rules in it: the official files stay the source, so
  that a new release brings its changes by itself, and so that the repository holds none of them.
  Without this step, the same functions need less than half of the code and 17 fewer crates.
- **Fast enough.** `mise run bench` finds it 130 to 380 times faster than DSN-Val, from 100 to
  10,000 employees. The last size takes 0.3 s instead of 87, and more memory for Java
  does not help.
- **Numbers instead of texts for the fields.** The build numbers every field and block, so
  that rules compare and look up numbers. A search starts where the last one of the same
  field ended, as checks go through the file in order. Large files take a third of the time
  that they took with texts.
- **Lines that point into the file.** The engine keeps 20 bytes per line and one record per
  block. Only the values with accents or control characters are copied, or every value if the
  file is not UTF-8: then reading a value never checks its text again. 10,000 employees
  take less than half of the memory that they took with a larger record per line. Checking one
  employee at a time would save more, but rules look at the whole declaration, so it is not
  worth the risk at this size.
- **Several files at once, each on one core.** Eight files of 10,000 employees take 0.6 s on
  eight cores instead of 2.7, with the memory of eight files. One file stays on one core, as
  rules look at the whole declaration.
- **Read the norm of DSN-Val itself.** The public workbooks have the fields and
  the messages, but not the conditions. The build reads the original file,
  so there is no format of our own to keep in step.
- **No proofs.** A Verus model of the quantifiers found nothing that the
  comparison with DSN-Val did not already cover.
- **A language server for editors.** One server fits every editor, and the
  extension for VS Code only starts it. It offers corrections but applies none by
  itself. Only the extension for VS Code and Cursor exists.
- **Correct in place, like a linter.** `check --fix` and the assistant write to the file itself.
  It only makes the corrections that need no choice, and the assistant asks before
  it writes. For a choice, `edit` changes the lines that a person names. Agents that
  edited the file with `perl` instead emptied it once.
- **A landing page, not an application.** It shows how the engine works on one recorded
  example, what each use looks like, and the times of `mise run bench`. An editor in the browser was built, then removed:
  it had to be maintained. The JavaScript package
  still lets others build one. The page has no framework, and a test checks the example.
- **A window to browse and correct, as a prototype.** `mise run explorer FILE` opens `explorer/`,
  a separate program, which `mise run explorer:app` packs as a Mac app. Each file has a tab. A
  value can be edited in the table, picked among those that the norm allows, or corrected when
  only one answer is possible. A change is not in the file until it is saved. Meanwhile it is in a
  copy, one for each file, which only the user can read, and which comes back after the window
  closes or the program stops. The copy is removed when the change is saved or dropped. Only the
  first window open has copies. A line or a block can be added, at its place in the norm, or
  deleted. A new block comes with its mandatory fields, to fill in. What a block lacks is shown on
  it, not on its first field as in the report. A line that cannot be read hides nothing: it stays
  among the others, to be typed again. Anomalies that have no automatic correction can be copied
  for an AI, without the declared values. A file that another program writes, such as `dsn mcp`,
  is read again; undoing gives back the changes of the tab. It lists every employee, even without
  errors, which DSN-Val cannot do. A closed establishment counts the anomalies that it hides. It
  draws with cpui, on the CPU: office computers and remote desktops may have no usable GPU, and
  the window rarely moves. cpui is young, so `document.rs` and `editor.rs` do not know it, and its
  version is fixed. Each edit makes a new declaration, checked in another thread, as that takes
  one to three seconds on a file of 840,000 lines. Values can be changed meanwhile, but not lines
  that are about to move. `explorer/clippy.toml` limits the size and the complexity of its
  functions. Remove the crate if nobody uses it.
