# How DSN-Val behaves

We checked the behavior described here against DSN-Val 2026.1.0.20 and 2027.1.0.7
using synthetic files.
The Java rules are in `src/java.rs` and `src/values.rs`.

## The archive

One JAR holds the norm: four linked models in Eclipse's EMF binary format, 43
CSV tables and Java classes. The models describe 64 blocks, 621 fields, 307
types and 756 rules. 686 rules are expressions and 70 name a Java class. The
nature and type of a declaration select one of eight profiles, which change
bounds and usages and inhibit rules.

DSN-Val runs without its launcher script, whose `eval` is unsafe. It must write
its report inside the container, because a shared mount failed with exit 49. XML
declarations are rejected.

The archive of 2027 has the same layout: 66 blocks, 642 fields, 774 rules and the
same 70 Java rules.

## What changed in 2027

- Below a forbidden block, missing content and excess blocks are not reported.
  In 2026 they are.
- S21.G00.11.024/CCH-11 runs. In 2026 nothing schedules it.
- S21.G00.78.003/SIG-17 calls the Java function `isInPeriodAttachement`, ported from
  its description and from about 100 synthetic contracts, without reading the
  class. Beyond the description, it rejects an unknown affiliation, ignores the
  case of identifiers, rejects invalid dates, and stops without an error at the
  first contract that lacks a start, an end date or a reason. It only compares the
  start of the period with that of the contract, and the end with the end.

## Structural checks

| Code | Check |
|---|---|
| CV01 / CV02 | Stray spaces or control characters, value outside 1–256 characters |
| CV10 / CV11 / CV12 | Unknown field, detached block, unknown kind of declaration |
| CST-01 / CST-02 | First misplaced child, missing, forbidden or excess block |
| CST-03 / CST-04 / CST-06 | Missing, forbidden or empty field |
| CSL-00 / CSL-05 | Pattern of the field, characters allowed by the norm |
| CSL-01 / CSL-11 | Length, listed values |
| CSL-02 / CSL-03 / CSL-04 | Number, shape of a date, impossible date |

- Only the first excess block per parent and kind is reported, but every
  missing one is. A forbidden block is reported once, and its rules do not run.
- CSL-01 also applies to every field with a table.
- After CV12, the body of the declaration is ignored. Its header is checked as that of the
  next declaration of a known kind, or with the usages of the norm itself if none follows.
- A declaration after the totals is detached, so it has no CV12.
- Of several detached blocks in a row, the last one is reported. CV01 and CV02
  apply to attached fields only.
- The final total counts every line up to the end of its own block, even if others
  follow. Declarations only count under S10.G00.00, and nothing is checked without it.
  A total that is not a number is zero, and `1.0` equals 1. With only one of the two totals,
  DSN-Val reports both errors, or only the missing first one.

## Unusable values

After reporting an empty value, an invalid date or an invalid number, DSN-Val
forgets it. A rule that names such a field stays silent, even if its result did
not depend on it. The engine lists it as skipped. Only the field next to the
subject, in a parent or in a block limited to one occurrence counts. An absent
field is not a forgotten one, and the Java rules are not concerned.

## Expressions

- When a block that should not repeat does, a rule reads the first one. A field of a
  block that may repeat has no single value, and the rule is skipped.
- A missing operand makes every comparison false, including `!=`. A missing and
  an empty value both fail a presence check, but only the empty one equals `''`.
- Joining two texts, such as a SIREN and a NIC, takes an absent one as empty. The result is
  only absent if both are. The check of a SIRET needs both parts.
- An empty collection satisfies `every` and fails `some`.
- Quoted codes compare as text, decimals exactly. Payment totals are summed in
  binary floating point in file order, with an inclusive tolerance of 0.001.
- A rule runs once per occurrence of its context block, which can differ from
  the block of the reported field. A quantifier searches the nearest ancestor
  that the context and its target share.
- An absent subject is reported on the first line of its block if every step to
  it allows one occurrence, else on the first line of the context.

Some rules do not do what their text says:

- S21.G00.40.082/CCH-12 requires the field at exactly 184 days.
- `isDateMMAAAALaterOrEqual` is strict.
- Ages of 0 to 119 calendar years pass, in the UTC year of the computer.
- S21.G00.78.001/CCH-13 runs per contract and reports the employee's first base.
- S20.G00.05.002/CCH-11 needs one matching pair of employees, not all of them.
- No kind of declaration schedules S21.G00.11.024/CCH-11.

## Values

- **SIREN, SIRET.** Luhn. A La Poste SIRET, starting with 356000000, may instead
  have a digit sum divisible by five, whatever its length.
- **IBAN, BBAN.** Country length and modulo 97. The French key is checked, and
  other accounts only need more than four characters. Java throws on a single
  character or a key that is not alphanumeric, so the rule is skipped.
- **Dates.** Some checks skip leading spaces and ignore what follows the year, so
  `0101199` and ` 1011990` pass. Years can have an exponent: `1E3` is 1000.
- **Names.** Surnames allow one double hyphen and given names none. Contacts allow
  several. Addresses accept a period before a space, but no doubled separator.
- **Job titles** start with a letter or digit. No character other than a digit
  appears three times in a row, except I and i.
- **Email.** An underscore is allowed before the @ but not after.

## Java rules

- **Contract activity** (S21.G00.40.011/CCH-15). A contract in hours or days with
  pay needs an activity in any payment of the employee, unless it ended before
  the month for a reason other than 099. The first contract is reported.
- **Contract changes** (S21.G00.41). A block changes one attribute (CCH-13), and
  exactly one of the earliest changes of an attribute has the recalculation depth
  (CCH-11). Only the last offending change in file order is reported. Reversing
  the two changes in `late-depth.dsn` moves the error from the misplaced depth
  to the change missing a depth (`late-depth-reversed.dsn`).
- **Payments** (S21.G00.50.001/CCH-14). A payment needs S21.G00.58.003 of type 03,
  except in postal codes starting with 98 and before the month. If a later payment
  exists, only later ones are checked. A payment without a date is left out, but an
  invalid date skips the rule. A missing postal code is no exception, but one of
  less than two characters skips the rule.
- **Pay** (S21.G00.51.011/CCH-11). One of the types 001, 002, 003, 010, 012, 013
  or 016 to 023 requires 001, 002, 003 and 010 for the same contract, unless its
  nature is 93.
- **Contribution bases** (S21.G00.78.001). Code 20 requires a paid leave fund, and
  codes 21, 34, 35, 36, 39 and 40 one from 01 to 37. A termination ignores the
  former fund of S21.G00.41.023.
- **Identifiers.** Employee numbers are unique per establishment, the three other
  identifiers per declaration. The first duplicate is reported. Two empty values
  collide, and a forbidden block still counts.
