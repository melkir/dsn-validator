// Build the JavaScript package under dist/.
import { cp, readdir, rm } from "node:fs/promises"
import { homedir } from "node:os"
import { $ } from "bun"

/** The license texts of the crates compiled into the WASM module. */
async function notices(): Promise<string> {
  const tree = $`cargo tree --offline --locked --edges normal,no-proc-macro --target wasm32-unknown-unknown --prefix none --no-dedupe --format ${"{p}"}`
  // Those of this project show their folder, and have its license.
  const crates = new Set((await tree.text()).trim().split("\n").filter(crate => !crate.includes(" (")))
  const { CARGO_HOME = `${homedir()}/.cargo` } = process.env
  const registry = `${CARGO_HOME}/registry/src`
  const [index] = await readdir(registry)
  const texts = [...crates].toSorted().map(async crate => {
    const folder = `${registry}/${index}/${crate.replace(" v", "-")}`
    const files = await readdir(folder)
    const license =
      files.find(file => /^license-mit/i.test(file)) ?? files.find(file => /^license(\.|$)/i.test(file))
    if (license === undefined) throw new Error(`${crate} has no license file`)
    return `${crate}\n\n${(await Bun.file(`${folder}/${license}`).text()).trim()}\n`
  })
  return (await Promise.all(texts)).join(`\n${"-".repeat(80)}\n\n`)
}

await rm("dist", { recursive: true, force: true })
await Bun.build({ entrypoints: ["js/index.ts"], outdir: "dist", target: "browser", format: "esm" })
await Bun.build({ entrypoints: ["js/node.ts"], outdir: "dist", target: "node", format: "esm" })
await $`bunx tsc js/node.ts --ignoreConfig --declaration --emitDeclarationOnly --allowImportingTsExtensions --module esnext --moduleResolution bundler --target esnext --types bun --outDir dist`
const types = await Bun.file("dist/node.d.ts").text()
await Bun.write("dist/node.d.ts", types.replaceAll("./index.ts", "./index.js"))
await cp("js/package.json", "dist/package.json")
await cp("js/README.md", "dist/README.md")
await cp("LICENSE", "dist/LICENSE")
await Bun.write("dist/NOTICES.txt", await notices())
const sysroot = (await $`rustc --print sysroot`.text()).trim()
await cp(`${sysroot}/share/doc/rust/COPYRIGHT-library.html`, "dist/NOTICES-rust.html")
await cp("target/wasm32-unknown-unknown/dist/dsn_validator.wasm", "dist/dsn_validator.wasm")

// The package works as it will be installed.
const validator = await import(`${process.cwd()}/dist/node.js`)
for (const [file, norm] of [["valid", "P26V01"], ["2027/rights-ok", "P27V01"]]) {
  const report = validator.check(await Bun.file(`tests/cases/${file}.dsn`).bytes())
  if (report.norm !== norm || report.outcome === "not_checked") throw new Error(`The package does not work with ${norm}`)
}
if (validator.describe("S21.G00.40.007").length !== 2) throw new Error("The package does not describe both norms")
