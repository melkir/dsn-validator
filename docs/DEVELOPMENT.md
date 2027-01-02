# Development

After [setup](../README.md#install-from-source), use Docker to run DSN-Val for comparison.
The [verification workflow](../.github/workflows/verify.yml) runs the same checks
on pushes to `main` and pull requests, unless only Markdown files changed. Setup keeps
the DSN-Val archives in `.cache/` and verifies their checksums each time.

```sh
mise run setup:reference    # build the DSN-Val images
mise run verify             # lint, test and compare with DSN-Val
mise run compare FILE.dsn   # compare one synthetic file
mise run fuzz               # compare random changes to the test files
mise run dsn check FILE     # run the command line from the sources
```

`compare` checks that the command line, the WASM module and DSN-Val agree on the
code, severity, field and line of every error, and on the messages that DSN-Val
has in French, for each file in `tests/cases`. It also converts each file for
2026 to the norm of 2027 and compares it again. For each automatic correction it
checks the output against the list of changes, checks the report again on the
corrected bytes and verifies that no new diagnostics or further corrections appear.

DSN-Val takes a few seconds for each file, in one container for each CPU of Docker. Its
reports stay in .cache/reports until the end of the year, so only new files take time, and
Docker is not needed if every report is there. GitHub also keeps them between runs.

`fuzz` prints its seed: `mise run fuzz 40 SEED` makes the same files again,
in .cache/fuzz. It also compares the bytes and reports from CLI and WASM fixes.
Add a file that differs to `tests/cases`. The container has no network.
Never use real declarations.

To use another Docker engine, set `DOCKER_CONTEXT` under `[env]` in the untracked
mise.local.toml.

## How the rules are compiled

`build.rs` calls [tools/rules](../tools/rules), which reads the two official norms and writes
each condition in Rust, in `norms.rs` in the build folder under target/. What the two years or
several kinds of declaration share is compiled once. Everything else in the norm, such as the
fields, the messages and the accepted values, goes to `norms.bin` beside it, in the
[Postcard](https://docs.rs/postcard) format. The program embeds this file and
[src/norm.rs](../src/norm.rs) reads it once: as Rust constants, it took most of the time of
`cargo check`. Both sides use the types of [src/model.rs](../src/model.rs). The engine
has no reader for the files of DSN-Val and no interpreter: the rules call the typed functions of
[src/eval.rs](../src/eval.rs). A function that is missing there stops the build. The rules that
DSN-Val writes in Java are in [src/java.rs](../src/java.rs).

## New releases of DSN-Val

`mise run update` asks the separate
[scraper](https://github.com/melkir/net-entreprise-scraper) for the latest
release of the series 2026.1 and 2027.1, downloads them, updates the pinned versions
and checksums, and lists the files of DSN-Val that changed. A changed Java class needs
a review, because those rules are written by hand here. An archive replaced under the
same version is handled the same way. The checksum pins the
downloaded bytes but does not prove who published them.

The [daily update workflow](../.github/workflows/update.yml) verifies new releases
and opens a pull request, as a draft if verification fails. Enable pull request
creation by GitHub Actions in the repository settings. The runner downloads
the pinned archives afresh. If the supplier replaces one under the same version,
setup fails its checksum check. Run `mise run update` in a clean checkout that
still has the original ZIP in `.cache/` to review the differences before updating
the pin. No workflow publishes archives or builds of the engine.

## Landing page

`mise run web` builds the page that presents the project in target/web, and shows it on
http://127.0.0.1:4173. It is static and does not check files. Its results were
recorded with the engine. A test checks those of the example, and `mise run bench` writes
the times in web/bench.json, which the page reads. It uses the saved times of DSN-Val again unless
the computer, the release or the declarations changed. `mise run bench --all` measures
everything.

The [Pages workflow](../.github/workflows/pages.yml) publishes it on
https://melkir.github.io/dsn-validator/ when it changes on `main`.
