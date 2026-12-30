// The package in Node, Bun and Deno, where it can read files. Browsers get index.ts.
import { readFileSync } from "node:fs"
import { createValidator, type Validator } from "./index.ts"

export * from "./index.ts"

// Compiled during the import, which takes a few milliseconds.
const wasm = readFileSync(new URL("dsn_validator.wasm", import.meta.url))
const validator: Validator = createValidator(new WebAssembly.Module(wasm))

export const check: Validator["check"] = validator.check
export const describe: Validator["describe"] = validator.describe
export const fix: Validator["fix"] = validator.fix
