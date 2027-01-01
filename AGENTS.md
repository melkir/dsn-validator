# DSN validator

- Start with [the roadmap](docs/ROADMAP.md) and `mise tasks`.
- Before implementing a rule, read it with `mise run dsn describe FIELD` and observe DSN-Val with `mise run compare FILE`. Only use synthetic values. Add the file to `tests/cases`, or to `tests/cases/2027` if it needs that norm.
- Run `mise run verify` before committing.
- Prefer enums over flags and strings, and `match` over nested `if`. Fix a lint instead of silencing it. An exception needs `#[expect(…, reason = "…")]`.
- Keep the Rust core offline and shared by the CLI and WASM. Keep release discovery in the separate scraper.
- The build compiles the norms into the engine with `tools/rules`. Never commit or publish
  `norms.rs`, `norms.txt`, or any binary, WASM module or package built from it.
- Never commit vendor files, reports or real declarations. Keep results explicitly incomplete.
