// Time the engine and DSN-Val on valid, made-up declarations, in the same container,
// and write the results for the landing page. DSN-Val is slow and does not change, so its
// saved times are used again unless something that they depend on did, or with --all.
import { declaration } from "./bench-input.ts"
import { mkdtemp, rm } from "node:fs/promises"
import { cpus, tmpdir } from "node:os"
import { join } from "node:path"
import { $ } from "bun"
import { validator } from "./reference.ts"

const RUNS = 5
/** DSN-Val takes a minute and a half for the last one, even with more memory, so it runs once. */
const SIZES = [100, 500, 1000, 10_000]
const ONCE = 10_000
const [release = ""] = (process.env["DSN_RELEASES"] ?? "").split(" ")
const IMAGE = `dsn-val:${release}`

/** Prints the milliseconds of each run, then the peak memory of the container. */
const SCRIPT = `
file=/tmp/input.dsn
cp /bench/$2.dsn $file
for run in $(seq $3); do
  start=$(date +%s%N)
  case $1 in
    engine) /bench/dsn check $file > /dev/null || exit ;;
    dsn-val) java -Dosgi.arch=x86_64 -Djava.awt.headless=true \
      -Dfr.cnav.autocontrole.defaultnorm.id=n4ds.dsn.p03v01.all \
      -Dlog4j.configurationFile=/opt/dsn/log4j2_dsnval.xml \
      -jar plugins/org.eclipse.equinox.launcher_*.jar -application fr.cnav.autocontrole.headless.validate \
      --noCheckUpdate -o /tmp $file > /dev/null 2>&1
      grep -q '<etat>OK<' $file.xml || exit 1 ;;
  esac
  echo $(( ($(date +%s%N) - start) / 1000000 ))
done
cat /sys/fs/cgroup/memory.peak
`

/** Milliseconds and MiB, for the engine then for DSN-Val. */
export interface Measure {
  employees: number
  time: [number, number]
  memory: [number, number]
  /** Identifies what DSN-Val was timed on. */
  reference: string
}

const RESULTS = "web/bench.json"
const saved: Measure[] = process.argv.includes("--all") ? [] : await Bun.file(RESULTS).json()
const sums = await Bun.file("reference/SHA256SUMS").text()
const archive = sums.split("\n").find(line => line.includes(release)) ?? release

/** A digest of the computer, the release, the way to run it and the declaration. */
function referenceOf(input: Uint8Array): string {
  const hash = new Bun.CryptoHasher("sha256")
  for (const part of [cpus()[0]?.model ?? "", archive, SCRIPT, input]) hash.update(part).update("\0")
  return hash.digest("hex").slice(0, 16)
}

/** The time and memory of DSN-Val, saved or measured. */
async function official(size: number, reference: string) {
  const known = saved.find(measure => measure.employees === size && measure.reference === reference)
  if (known) return { time: known.time[1], memory: known.memory[1] }
  console.log(`Timing DSN-Val on ${size} employees`)
  const once = await time("dsn-val", size, 1)
  const { middle } = size === ONCE ? once : await time("dsn-val", size, RUNS)
  return { time: middle, memory: once.memory }
}

async function time(tool: "engine" | "dsn-val", size: number, runs: number) {
  const options = ["--network", "none", "--hostname", "dsn", "--add-host", "dsn:127.0.0.1", "--entrypoint", "sh"]
  const command = ["-c", SCRIPT, "sh", tool, String(size), String(runs)]
  const id = (await $`docker create ${options} ${IMAGE} ${command}`.text()).trim()
  try {
    await $`docker cp ${folder} ${id}:/bench`.quiet()
    const lines = (await $`docker start -a ${id}`.text()).trim().split("\n").map(Number)
    const memory = lines.pop() ?? 0
    const middle = lines.toSorted((a, b) => a - b)[Math.floor(runs / 2)] ?? 0
    return { middle, memory: Math.round(memory / 2 ** 20) }
  } finally {
    await $`docker rm -f ${id}`.quiet()
  }
}

const measures: Measure[] = []
const folder = await mkdtemp(join(tmpdir(), "dsn-bench-"))
try {
  const machine = (await $`docker run --rm --entrypoint uname ${IMAGE} -m`.text()).trim()
  const target = `${machine}-unknown-linux-musl`
  await $`cargo build --offline --release --bin dsn --target ${target}`.quiet()
  await $`cp target/${target}/release/dsn ${folder}`
  const sample = await Bun.file("tests/cases/linked-contract.dsn").text()
  const valid = sample.replace("S21.G00.40.009,'00002'", "S21.G00.40.009,'00001'")
  const engine = await validator()
  for (const size of SIZES) {
    const input = new TextEncoder().encode(declaration(valid, size))
    if (engine.check(input).outcome !== "no_errors") throw new Error("The made-up file has errors")
    await Bun.write(join(folder, `${size}.dsn`), input)
    const start = performance.now()
    engine.check(input)
    const again = (performance.now() - start).toFixed(1)
    // One after the other, so that they do not share the processor.
    const [ours, low] = [await time("engine", size, RUNS), await time("engine", size, 1)]
    const reference = referenceOf(input)
    const theirs = await official(size, reference)
    measures.push({
      employees: size,
      time: [ours.middle, theirs.time],
      memory: [low.memory, theirs.memory],
      reference,
    })
    console.log(measures.at(-1), `${again} ms in WASM once loaded`)
  }
  await Bun.write(RESULTS, `${JSON.stringify(measures, null, 2)}\n`)
} finally {
  await rm(folder, { recursive: true })
}
