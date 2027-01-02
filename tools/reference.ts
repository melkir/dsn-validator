// Run DSN-Val in Docker on synthetic files, and keep its reports in .cache.
import { mkdir, rename, stat } from "node:fs/promises"
import { $ } from "bun"
import { createValidator, type Validator } from "../js/index.ts"

/** The pinned releases, from mise.toml. */
export const RELEASES: string[] = (process.env["DSN_RELEASES"] ?? "").split(" ")
const CACHE = ".cache/reports"
/** Without network. A lighter compiler shortens the start of Java. */
const OPTIONS = ["--env", "JAVA_TOOL_OPTIONS=-XX:TieredStopAtLevel=1 -XX:+UseSerialGC", "--network", "none", "--hostname", "dsn", "--add-host", "dsn:127.0.0.1"]

/** One line per anomaly, in the form of `rows` in compare.ts, and its text. */
export interface Reference {
  valid: boolean
  rows: string[]
  messages: Map<string, string>
}

/** The engine from the last build. */
export async function validator(): Promise<Validator> {
  const wasm = await Bun.file("target/wasm32-unknown-unknown/release/dsn_validator.wasm").bytes()
  return createValidator(new WebAssembly.Module(wasm))
}

/** How many containers Docker can run at once. One if it is stopped, which is enough for saved reports. */
export async function processors(): Promise<number> {
  return Number(await $`docker info -f {{.NCPU}}`.nothrow().quiet().text()) || 1
}

/** What makes the reports of a release. The id of its image is another one after each build. */
async function origin(release: string): Promise<string> {
  const sums = await Bun.file("reference/SHA256SUMS").text()
  const sum = sums.split("\n").find(line => line.includes(`-${release}.zip`))
  if (sum === undefined) throw new Error(`No checksum for ${release}`)
  return sum + (await Bun.file("reference/Dockerfile").text())
}

export async function reference(release: string, file: string): Promise<Reference> {
  const key = new Bun.CryptoHasher("sha256").update(await origin(release)).update(await Bun.file(file).bytes())
  const path = `${CACHE}/${key.digest("hex")}.xml`
  // Rules on birth dates depend on the current year.
  const saved = await stat(path).catch(() => undefined)
  if (saved?.mtime.getUTCFullYear() !== new Date().getUTCFullYear()) await run(`dsn-val:${release}`, file, path)
  return parse(await Bun.file(path).text(), file)
}

async function run(image: string, file: string, path: string) {
  await mkdir(CACHE, { recursive: true, mode: 0o700 })
  const id = (await $`docker create ${OPTIONS} ${image} -o /tmp /tmp/input.dsn`.text()).trim()
  try {
    await $`docker cp -L ${file} ${id}:/tmp/input.dsn`.quiet()
    await $`docker start -a ${id}`.quiet()
    await $`docker cp ${id}:/tmp/input.dsn.xml ${path}.tmp`.quiet()
    await rename(`${path}.tmp`, path)
  } finally {
    await $`docker rm -f ${id}`.quiet()
  }
}

const ENTITIES: Record<string, string> = { amp: "&", lt: "<", gt: ">", quot: '"', apos: "'" }

function text(xml: string, tag: string): string | undefined {
  const found = new RegExp(`<${tag}>([^<]*)</${tag}>`).exec(xml)?.[1]
  return found?.replace(/&(\w+);/g, (entity, name: string) => ENTITIES[name] ?? entity)
}

function parse(xml: string, file: string): Reference {
  const states = [...xml.matchAll(/<(?:envoi_)?etat>(\w+)</g)].map(state => state[1])
  if (!/<gipmds:rapport [^>]*type="BAN" version="v01r08"/.test(xml) || states.length === 0)
    throw new Error(`Unexpected report for ${file}`)
  const messages = new Map<string, string>()
  const rows = xml.split("<description>").slice(1).map(anomaly => {
    const code = text(anomaly, "code") ?? ""
    messages.set(code, text(anomaly, "message") ?? "")
    const severity = text(anomaly, "categorie") === "bloquant" ? "error" : "warning"
    const field = text(anomaly, "identifiant") || "-"
    return `${code} ${severity} ${field} ${Number(text(anomaly, "numero_ligne") ?? 0)}`
  })
  return { valid: !states.includes("KO"), rows, messages }
}
