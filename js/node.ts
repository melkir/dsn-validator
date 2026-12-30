// The package in Node, Bun and Deno, where it can read files. Browsers get index.ts.
import { readFile } from "node:fs/promises"
import { createValidator, type Validator } from "./index.ts"

export * from "./index.ts"

/** Prepare a validator. Use the same one for every declaration. */
export async function load(): Promise<Validator> {
  const wasm = await readFile(new URL("dsn_validator.wasm", import.meta.url))
  return createValidator(await WebAssembly.compile(wasm))
}
