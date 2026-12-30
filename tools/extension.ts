// Build the VS Code extension into target/vscode, and pack it as target/dsn-validator.vsix.
import { cp, mkdir, readdir, rm } from "node:fs/promises"
import { $ } from "bun"

const source = "editors/vscode"
const folder = "target/vscode"

/** The license texts of the packages that the bundle holds. */
async function notices(inputs: string[]): Promise<string> {
  const folders = new Set(inputs.flatMap(input => /^.*node_modules\/(?:@[^/]+\/)?[^/]+/.exec(input) ?? []))
  const texts = [...folders].toSorted().map(async from => {
    const license = (await readdir(from)).find(file => /^license/i.test(file))
    if (license === undefined) throw new Error(`${from} has no license file`)
    return `${from.replace(/^.*node_modules\//, "")}\n\n${(await Bun.file(`${from}/${license}`).text()).trim()}\n`
  })
  return (await Promise.all(texts)).join(`\n${"-".repeat(80)}\n\n`)
}

await rm(folder, { recursive: true, force: true })
await mkdir(folder, { recursive: true })
const built = await Bun.build({
  entrypoints: [`${source}/extension.ts`],
  outdir: folder,
  target: "node",
  format: "cjs",
  external: ["vscode"],
  minify: true,
  metafile: true,
})
for (const file of ["package.json", "README.md", "dsn.tmLanguage.json"]) await cp(`${source}/${file}`, `${folder}/${file}`)
await cp("LICENSE", `${folder}/LICENSE`)
await Bun.write(`${folder}/NOTICES.txt`, await notices(Object.keys(built.metafile?.inputs ?? {})))
await $`bunx @vscode/vsce@4.1.1 package --no-dependencies --allow-missing-repository --out ../dsn-validator.vsix`.cwd(folder)
