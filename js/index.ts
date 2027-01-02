export type Severity = "error" | "warning"

/** The norm of a year, as declarations name it in S10.G00.00.006. */
export type Norm = "P26V01" | "P27V01"

/** "no_errors" only covers the rules that ran. It is not an official acceptance. */
export type Outcome = "errors" | "no_errors" | "not_checked"

export interface Diagnostic {
  code: string
  severity: Severity
  line: number | null
  field: string | null
  /** French name of the field. */
  name: string | null
  /** French explanation. It never quotes the declaration. */
  message: string
}

export interface Report {
  outcome: Outcome
  norm: Norm
  /** The check is partial, or did not run. */
  notice: string
  diagnostics: Diagnostic[]
  /** Rules that a missing or unusable value kept from running at least once. */
  skipped: string[]
}

export interface Change {
  line: number
  field: string
  before: string | null
  after: string | null
  /** Why a change was made without being asked, in French. */
  reason: string | null
}

/** The report on the corrected file, so `diagnostics` are the errors that are left. */
export interface Fixed extends Report {
  /** The corrected file. The input is never modified. */
  output: Uint8Array
  changes: Change[]
}

/** What the norm says about a field, in French. */
export interface Description {
  norm: Norm
  field: string
  name: string
  block_name: string
  /** Before the changes that some kinds of declaration make. */
  default_usage: "Mandatory" | "Conditional" | "Optional" | "Forbidden"
  nature: string
  min_length: number
  max_length: number
  pattern: string | null
  allowed_values: string[]
  /** What they mean, in the same order. */
  meanings: string[]
  /** Reference tables that hold the allowed values. */
  tables: string[]
  /** `fields` are the ones that the rule names, or none when they are unknown. */
  rules: { code: string; severity: Severity; message: string; fields: string[] }[]
}

export interface Validator {
  /** Follows the norm that the declaration names. An unsupported or repeated one gives "not_checked". */
  check: (declaration: Uint8Array) => Report
  /** One description for each norm that has this field, from the latest. */
  describe: (field: string) => Description[]
  /**
   * Fix what has a single possible answer: stray spaces, values that are only
   * written differently (34,40 for 34.40) and the final totals. Unlike reports,
   * the changes quote the declaration.
   */
  fix: (declaration: Uint8Array) => Fixed
}

/** The entry points of src/wasm.rs. A negative length announces an error. */
interface Engine {
  memory: WebAssembly.Memory
  input(length: number): number
  output(): number
  check(year: number): number
  describe(): number
  fix(year: number): number
}

/** The engine is built with these types, so there is nothing to check here. */
// oxlint-disable-next-line typescript/no-unsafe-type-assertion
const trust = <T>(value: unknown): T => value as T

type Call = (input: Uint8Array, run: (engine: Engine) => number) => Uint8Array

function start(module: WebAssembly.Module): Call {
  const engine = trust<Engine>(new WebAssembly.Instance(module).exports)
  return (input, run) => {
    const pointer = engine.input(input.length) >>> 0
    new Uint8Array(engine.memory.buffer, pointer, input.length).set(input)
    const length = run(engine)
    const output = new Uint8Array(engine.memory.buffer, engine.output() >>> 0, Math.abs(length)).slice()
    if (length < 0) throw new Error(new TextDecoder().decode(output))
    return output
  }
}

const parse = <T>(json: Uint8Array): T => trust<T>(JSON.parse(new TextDecoder().decode(json)))
/** The output has one character per byte. */
function corrected(json: Uint8Array): Fixed {
  const { output, ...report } = parse<Omit<Fixed, "output"> & { output: string }>(json)
  return { ...report, output: Uint8Array.from(output, c => c.charCodeAt(0)) }
}

const year = () => new Date().getUTCFullYear()

/** Prepare a validator for any number of declarations. */
export function createValidator(module: WebAssembly.Module): Validator {
  const call = start(module)
  return {
    check: declaration => parse<Report>(call(declaration, engine => engine.check(year()))),
    describe: field => parse<Description[]>(call(new TextEncoder().encode(field), engine => engine.describe())),
    fix: declaration => corrected(call(declaration, engine => engine.fix(year()))),
  }
}
