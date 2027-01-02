// Compare the CLI and WASM engines with DSN-Val on synthetic declarations.
// Without arguments, use every file in tests/cases. Each file that follows the
// norm of 2026 is also converted to that of 2027.
import { deepStrictEqual, strictEqual } from "node:assert/strict"
import type { Diagnostic, Report } from "../js/index.ts"
import { basename } from "node:path"
import { convert } from "./convert.ts"
import { processors, reference, type Reference, RELEASES, validator } from "./reference.ts"

const named = process.argv.slice(2)
const originals = named.length > 0 ? named : [...new Bun.Glob("tests/cases/**/*.dsn").scanSync()].toSorted()
const converted = originals.map(async file => {
  const path = `.cache/cases/${basename(file)}`
  const next = convert(await Bun.file(file).bytes())
  if (next) await Bun.write(path, next)
  return next ? [file, path] : [file]
})
const files = (await Promise.all(converted)).flat()

const cli = Bun.spawnSync(["target/release/dsn", "check", "--json", ...files])
const printed = cli.stdout.toString().split("\n")
if (printed.length !== files.length + 1) throw new Error(cli.stderr.toString())

const key = (d: Diagnostic) => JSON.stringify(d)
const row = ({ code, severity, field, line }: Diagnostic) =>
  `${code} ${severity} ${field ?? "-"} ${line ?? 0}`

/** What `left` holds more often than `right`. */
function excess(left: string[], right: string[]): string[] {
  const rest = [...right]
  return left.filter(item => {
    const at = rest.indexOf(item)
    if (at >= 0) rest.splice(at, 1)
    return at < 0
  })
}

const words = (text: string) => text.trim().split(/\s+/).join(" ")

/** DSN-Val stores no French text for its own checks and for a few rules written in Java. */
function reworded({ code, message }: Diagnostic, { messages }: Reference): boolean {
  const official = messages.get(code)
  if (official === undefined || !code.includes("/") || /\/CSL-11$|^S90/.test(code)) return false
  return !/valeurs autorisées$/i.test(words(official)) && words(official) !== words(message)
}

function differences({ diagnostics, outcome }: Report, official: Reference): string[] {
  const ours = diagnostics.map(row)
  return [
    ...excess(official.rows, ours).map(anomaly => `missing ${anomaly}`),
    ...excess(ours, official.rows).map(anomaly => `extra ${anomaly}`),
    ...diagnostics.filter(d => reworded(d, official)).map(({ code }) => `message ${code}`),
    ...((outcome === "no_errors") === official.valid ? [] : [`outcome ${outcome}`]),
  ]
}

const engine = await validator()
const queue = [...files.entries()]
const matched = new Set<string>()
let failures = 0

async function worker() {
  for (let next = queue.shift(); next; next = queue.shift()) {
    const [index, file] = next
    const input = await Bun.file(file).bytes()
    // The command line chooses the norm that the file names.
    const line = printed[index] ?? ""
    const { file: checked, ...printedReport }: Report & { file: string } = JSON.parse(line)
    strictEqual(checked, file)
    const { norm } = printedReport
    const release = RELEASES.find(name => name.startsWith(`20${norm.slice(1, 3)}.`))
    if (release === undefined) throw new Error(`No release for ${norm}`)
    const report = engine.check(input)
    deepStrictEqual(report, printedReport, `WASM and CLI differ on ${file}`)
    const { changes, output, ...fixed } = engine.fix(input)
    // It keeps every line at its place, so what is left was there before.
    const introduced = excess(fixed.diagnostics.map(key), report.diagnostics.map(key))
    deepStrictEqual(engine.check(output), fixed, `Incorrect output report on ${file}`)
    const lines = Buffer.from(input).toString("latin1").split("\n")
    for (const change of changes) {
      const at = change.line - 1
      const ending = lines[at]?.endsWith("\r") ? "\r" : ""
      lines[at] = change.after + ending
    }
    strictEqual(Buffer.from(output).toString("latin1"), lines.join("\n"), `Unreported changes on ${file}`)
    deepStrictEqual(introduced, [], `A correction breaks ${file}`)
    deepStrictEqual(engine.fix(output).changes, [], `A correction is unstable on ${file}`)

    const official = await reference(release, file)
    const found = differences(report, official)
    for (const { code } of report.diagnostics) if (official.messages.has(code)) matched.add(code)
    if (found.length > 0) {
      failures += 1
      console.error([file, ...found].join("\n  "))
    }
  }
}
await Promise.all(Array.from({ length: await processors() }, worker))

const ran = Bun.spawnSync(["target/release/examples/rules", ...files])
if (!ran.success) throw new Error(ran.stderr.toString())
const rules = ran.stdout.toString().trim().split("\n").filter(code => code.includes("/"))
const silent = rules.filter(code => !matched.has(code))
console.log(`${files.length - failures} of ${files.length} files match DSN-Val`)
console.log(`${rules.length - silent.length} of ${rules.length} rules that ran also reported an error`)
if (named.length === 0) console.log(`Never reported: ${silent.join(", ")}`)
process.exitCode = failures > 0 ? 1 : 0
