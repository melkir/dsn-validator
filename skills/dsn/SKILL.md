---
name: dsn
description: Check and correct French DSN payroll declarations (.dsn files, lines such as S21.G00.40.009,'00001') with the dsn command. Use when the user asks to check, explain or correct a DSN, or mentions DSN-Val.
---

# Check and correct a DSN

1. Run `dsn check FILE`. It lists each error with its line, its field and the official
   message. An arrow marks what `--fix` can correct alone.
2. Run `dsn check --fix FILE` for these. It corrects the file and prints every change. A
   wrong total can also mean that lines are missing: if so, tell the user. To see the
   changes first, add `--dry-run`, which writes nothing. `dsn edit` has it too.
3. For the other errors, run `dsn describe FIELD` to see the rules and the allowed values,
   and read the lines that the rules compare. One wrong line often causes several errors.
4. The check finds that two lines disagree, not which one is right. **Ask the user** for
   the fact. Never guess a value, even if it would pass the check. If several corrections
   would pass, such as changing a value or moving a block, ask which one is true.
5. Change the lines with `dsn edit`, which also updates the totals and checks the file
   again. Repeat until no error is left, or only those that the user must settle.
6. Say what you changed, line by line. The check is partial: only DSN-Val is
   authoritative, so never call a file compliant.

## Read and change lines

The file is in ISO-8859-1, so other tools can damage its accents. Use only these:

```sh
dsn show FILE 57 85-90                          # read lines, with the name of each field
dsn show FILE S21.G00.51.010                    # read every line that holds a field
dsn edit FILE --set 57=00001                    # give a line another value
dsn edit FILE --set S10.G00.02.004=a@b.fr       # the same, for a field that occurs once
dsn edit FILE --add 64:S21.G00.40.039=200       # add a field to the block of line 64
dsn edit FILE --delete 20-22
dsn edit FILE --move 93-95:87                   # move lines right after line 87
```

Options can be repeated in one command, and all line numbers are those before it.
Declarations hold personal data: read only the lines that you need.
