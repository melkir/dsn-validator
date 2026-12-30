// Pack the explorer as a Mac app, in target/. It holds the norms, so it stays on this computer.
import { mkdir, rm } from "node:fs/promises"
import { $ } from "bun"

const name = "Explorateur DSN"
const app = `target/${name}.app`
const icons = "target/explorer.iconset"

// It is in French only. This also gives the dialogs of the system in French, on any Mac.
const about = {
  CFBundleName: name,
  CFBundleDisplayName: name,
  CFBundleIdentifier: "dsn-validator.explorer",
  CFBundleExecutable: "dsn-explorer",
  CFBundleIconFile: "explorer",
  CFBundlePackageType: "APPL",
  CFBundleShortVersionString: "0.1.0",
  CFBundleVersion: "0.1.0",
  CFBundleDevelopmentRegion: "fr",
  CFBundleLocalizations: ["fr"],
  LSApplicationCategoryType: "public.app-category.business",
  LSMinimumSystemVersion: "11.0",
  NSHighResolutionCapable: true,
}

for (const folder of [app, icons]) await rm(folder, { recursive: true, force: true })
for (const folder of [`${app}/Contents/MacOS`, `${app}/Contents/Resources`, icons]) await mkdir(folder, { recursive: true })
await $`cp target/release/dsn-explorer ${app}/Contents/MacOS/`
await $`plutil -convert xml1 -o ${app}/Contents/Info.plist - < ${new Response(JSON.stringify(about))}`
for (const size of [16, 32, 128, 256, 512]) {
  for (const [scale, suffix] of [[1, ""], [2, "@2x"]] as const) {
    const pixels = size * scale
    await $`sips -s format png -z ${pixels} ${pixels} explorer/icon.svg --out ${icons}/icon_${size}x${size}${suffix}.png`.quiet()
  }
}
await $`iconutil -c icns -o ${app}/Contents/Resources/explorer.icns ${icons}`
await rm(icons, { recursive: true })
// A signature of this computer only, without which macOS would refuse the changed app.
await $`codesign --force --sign - ${app}`.quiet()
console.log(app)
