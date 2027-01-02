// Change the synthetic declarations at random, then compare the engine with DSN-Val on
// them. The same count and seed give the same files, which stay in .cache/fuzz.
import { deepStrictEqual } from "node:assert/strict"
import { validator } from "./reference.ts"
import { mkdir, rm } from "node:fs/promises"

const FOLDER = ".cache/fuzz"
/** Changes of one file. More would mostly hide each other. */
const CHANGES = 4

const [count = 40, seed = Math.floor(Math.random() * 1e6)] = process.argv.slice(2).map(Number)

let state = seed
/** A whole number below a limit (mulberry32). */
function below(limit: number): number {
  state = (state + 0x6d2b79f5) | 0
  let mixed = Math.imul(state ^ (state >>> 15), state | 1)
  mixed ^= mixed + Math.imul(mixed ^ (mixed >>> 7), mixed | 61)
  return ((mixed ^ (mixed >>> 14)) >>> 0) % limit
}
const pick = <T>(items: readonly T[]): T | undefined => items[below(items.length)]

const fieldOf = (line = "") => line.slice(0, 14)
const blockOf = (line = "") => line.slice(0, 10)

const paths = [...new Bun.Glob("tests/cases/**/*.dsn").scanSync()].toSorted()
const texts = await Promise.all(paths.map(async path => Buffer.from(await Bun.file(path).bytes()).toString("latin1")))
const files = texts.map(text => text.trimEnd().split("\n"))
/** Every line of the test files, by field. */
const known = new Map<string, string[]>()
for (const line of new Set(files.flat())) {
  if (!/^S\d\d\.G\d\d\.\d\d\.\d{3},/.test(line)) continue
  known.set(fieldOf(line), [...(known.get(fieldOf(line)) ?? []), line])
}

/** The lines of the block around a line. */
function around(lines: string[], at: number): [number, number] {
  const continues = (index: number) =>
    blockOf(lines[index - 1]) === blockOf(lines[index]) && fieldOf(lines[index - 1]) < fieldOf(lines[index])
  let [start, end] = [at, at + 1]
  while (start > 0 && continues(start)) start -= 1
  while (end < lines.length && continues(end)) end += 1
  return [start, end]
}

/** Another field for a block, at its place. */
function add(lines: string[], start: number, block: string[]) {
  const fields = [...known.keys()].filter(field => blockOf(field) === blockOf(block[0]))
  const field = pick(fields.filter(id => !block.some(own => fieldOf(own) === id))) ?? ""
  const line = pick(known.get(field) ?? [])
  if (line !== undefined) lines.splice(start + block.filter(own => fieldOf(own) < field).length, 0, line)
}

function change(lines: string[]) {
  // A shortened code can enable checks on other lines when corrected.
  if (below(4) === 0) {
    const index = pick(lines.flatMap((line, i) => /,'0[1-9]'$/.test(line) ? [i] : []))
    if (index !== undefined) lines[index] = (lines[index] ?? "").replace(",'0", ",'")
    return
  }
  const at = below(lines.length)
  const line = lines[at] ?? ""
  // The engine does not check a file with several headers.
  if (blockOf(line) === "S10.G00.00") return
  const [start, end] = around(lines, at)
  const block = lines.slice(start, end)
  const replace = () => (lines[at] = pick(known.get(fieldOf(line)) ?? []) ?? line)
  const remove = () => lines.splice(at, 1)
  // The most frequent ones come several times.
  const changes = [
    replace, replace, replace, replace,
    remove, remove,
    () => lines.splice(end, 0, ...block),
    () => lines.splice(start, block.length),
    () => add(lines, start, block),
    () => add(lines, start, block),
  ]
  pick(changes)?.()
}

await rm(FOLDER, { recursive: true, force: true })
await mkdir(FOLDER, { recursive: true })
const long = files.filter(lines => lines.length > 25)
const written = Array.from({ length: count }, async (_, index) => {
  const lines = [...(pick(long) ?? [])]
  for (let left = 1 + below(CHANGES); left > 0; left -= 1) change(lines)
  const path = `${FOLDER}/fuzz-${seed}-${index}.dsn`
  await Bun.write(path, Buffer.from(`${lines.join("\n")}\n`, "latin1"))
  return path
})
console.log(`Seed ${seed}`)
const originals = await Promise.all(written)
const engine = await validator()
const copies = await Promise.all(originals.map(async file => {
  const copy = `${file}.copy`
  await Bun.write(copy, Bun.file(file))
  return copy
}))
const cli = Bun.spawnSync(["target/release/dsn", "check", "--fix", "--json", ...copies])
const reports = cli.stdout.toString().trimEnd().split("\n")
for (const [index, file] of originals.entries()) {
  const { output, changes: _, ...report } = engine.fix(await Bun.file(file).bytes())
  const copy = `${file}.copy`
  deepStrictEqual(await Bun.file(copy).bytes(), output, `Different corrections on ${file}`)
  deepStrictEqual(JSON.parse(reports[index] ?? ""), { file: copy, ...report }, `Different reports on ${file}`)
}
const compared = Bun.spawnSync(["bun", "tools/compare.ts", ...originals], {
  stdio: ["ignore", "inherit", "inherit"],
})
process.exitCode = compared.exitCode
