// Move the project to the latest DSN-Val release of each series, or to the archive
// that replaced a release under the same version.
import { rename, rm } from "node:fs/promises"
import { $ } from "bun"

const FEED = "https://net-entreprise-scraper.melkir.workers.dev/"
const PINNED = ["tools/rules/src/norm.rs", "reference/SHA256SUMS", "mise.toml", "README.md", "js/README.md"]
/** The parts of DSN-Val that the engine reproduces: the norm and its Java functions. */
const PARTS = ["plugins/n4ds.dsn.p03v01.all_*", "plugins/fr.cnav.saturne.validator_*"]

const archiveOf = (release: string) => `.cache/dsn-${release}.zip`
const seriesOf = (version: string) => version.split(".").slice(0, 2).join(".")

const byNumber = (a: string, b: string) => a.localeCompare(b, "en", { numeric: true })

/** Every published version, from the oldest. */
async function published(): Promise<string[]> {
  const rows: unknown = await (await fetch(FEED)).json()
  const versions = JSON.stringify(rows).match(/(?<="version":")\d{4}(\.\d+){3}(?=")/g) ?? []
  return versions.toSorted(byNumber)
}

/** The checksum of every file inside the parts, by name. */
async function contents(archive: string): Promise<Map<string, string>> {
  const files = new Map<string, string>()
  for (const part of PARTS) {
    await $`unzip -p ${archive} ${part} > .cache/part.jar`
    const list = await $`unzip -v .cache/part.jar`.text()
    for (const [, sum = "", name = ""] of list.matchAll(/ ([0-9a-f]{8}) {2}(\S+)$/gm))
      files.set(name, sum)
  }
  if (files.size === 0) throw new Error(`${archive} is not a DSN-Val archive`)
  return files
}

const digest = async (path: string) => new Bun.CryptoHasher("sha256").update(await Bun.file(path).bytes()).digest("hex")

/** Download a release beside its archive. If it is the current one, only when it was replaced. */
async function download(release: string, current: boolean): Promise<boolean> {
  const archive = archiveOf(release)
  const fresh = `${archive}.tmp`
  // Build the address here so that no feed can point to another host.
  const url = `https://dsn-val.net-entreprises.fr/${seriesOf(release)}/autocontrole-dsn-val_linux_${release}_64.zip`
  await rm(fresh, { force: true })
  await $`curl -f --proto =https ${current ? ["-z", archive] : []} ${url} -o ${fresh}`
  if (!current) return true
  // Nothing is written when the site has nothing newer.
  if (!(await Bun.file(fresh).exists())) return false
  if ((await digest(fresh)) !== (await digest(archive))) return true
  await rm(fresh)
  return false
}

async function update(current: string, next: string) {
  const [old, archive] = [archiveOf(current), archiveOf(next)]
  const fresh = `${archive}.tmp`
  const [before, after] = [await contents(old), await contents(fresh)]
  const [oldSum, newSum] = [await digest(old), await digest(fresh)]
  for (const path of PINNED) {
    const text = (await Bun.file(path).text()).replaceAll(current, next).replaceAll(oldSum, newSum)
    await Bun.write(path, text)
  }
  await rename(fresh, archive)
  if (old !== archive) await rm(old)
  // The Java rules are ported by hand, so a changed class needs a review.
  const names = new Set([...before.keys(), ...after.keys()])
  for (const name of names) if (before.get(name) !== after.get(name)) console.log("Changed", name)
  console.log(`Updated to ${next}. Now run: mise run setup, setup:reference and verify`)
}

const versions = await published()
const pinned = (process.env["DSN_RELEASES"] ?? "").split(" ")
const newest = versions.at(-1)
if (newest && !pinned.some(release => seriesOf(release) === seriesOf(newest)))
  console.log(`${newest} needs its own port`)
if (await $`git status --porcelain`.text()) throw new Error("Commit or stash your changes first")
let updated = false
for (const current of pinned) {
  const latest = versions.findLast(version => seriesOf(version) === seriesOf(current)) ?? current
  const next = byNumber(latest, current) > 0 ? latest : current
  if (await download(next, next === current)) {
    if (next === current) console.log(`The archive of ${current} was replaced under the same version`)
    await update(current, next)
    updated = true
  }
}
if (!updated) console.log(`${pinned.join(" and ")} are the latest releases of their series`)
