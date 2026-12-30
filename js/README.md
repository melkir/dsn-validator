# dsn-validator

Check French DSN payroll declarations (P26V01 and P27V01) offline, in Node, Bun, Deno or
a browser. Nothing is sent anywhere. Results are partial: DSN-Val remains the
authority.

The runtime must support WebAssembly SIMD (simd128).

```js
import { glob, readFile } from "node:fs/promises"
import { load } from "dsn-validator"

const validator = await load()

for await (const path of glob("dsn/*.dsn")) {
  const { diagnostics } = validator.check(await readFile(path))
  for (const { line, severity, message } of diagnostics) console.log(`${path}:${line}`, severity, message)
}
```

Each declaration is checked against the norm that it names. If that norm is not
supported, the `outcome` is `not_checked`. `diagnostics` is an array: the rules compare
distant lines, so a whole file is read before the first result. With many files, read
them one by one as above, and only one is in memory at a time.

A browser has no `load`, because it cannot read files. Give it the WASM module:

```js
import { createValidator } from "dsn-validator"

const module = await WebAssembly.compileStreaming(fetch("dsn_validator.wasm"))
const validator = createValidator(module)
```

The module includes both norms from DSN-Val 2026.1.0.20 and 2027.1.0.7.

`validator.fix(declaration)` fixes what has a single possible answer: stray spaces,
values that are only written differently (`34,40` for `34.40`) and the final totals.
It returns the same report as `check`, with the errors that are left, plus the corrected
file as `output` and its `changes`. Unlike reports, the changes quote the declaration.

Other errors need a choice. Make it in the text of the file, which is in ISO-8859-1,
then call `fix` again: it also updates the totals.

`validator.describe("S21.G00.30.006")` returns what each norm that has the field says
about it, from the latest: its name, format, allowed values with their meanings, and rules.

Licensed under MIT. `NOTICES.txt` and
`NOTICES-rust.html` cover the libraries inside the WASM module.
