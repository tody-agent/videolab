# Upstream Provenance

- **Repository:** https://github.com/dkaraush/tinyasr
- **Commit:** `c2e03f26442ab2e4b9e14c3919a85eede2f86d84`
- **License:** Apache-2.0 (see [LICENSE](LICENSE))

## Why Vendored

The upstream repository is ~2.0 GB because quantized model binaries are committed directly to git, and the `tinyasr` crate is not published on crates.io. Only `LICENSE` and `src/**` (20 Rust source files) are vendored here via the GitHub Git Trees/Blobs API, with zero `.tzf.gz`, `.wasm`, or `models/` files.

## Local Packaging Differences

- `Cargo.toml` sets `crate-type = ["rlib"]` (omitting `staticlib`), omits `readme`/`include` entries for unvendored upstream files, and omits `[profile.release]` so Cargo emits no workspace profile warning.
- All files under `src/` and `LICENSE` are unmodified copies from upstream commit `c2e03f26442ab2e4b9e14c3919a85eede2f86d84`.
