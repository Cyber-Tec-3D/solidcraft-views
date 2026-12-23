# Working on Model from Views (for people and coding agents)

This is a SolidCraft importer plugin, written in Rust and built to WebAssembly. It opens a
drawing (DXF, vector PDF, or a scanned PNG/JPEG) and builds an editable, dimension-driven part
from its front, top and side views. README.md says what it does; the code's module comments say
how. Open issues are the work to pick up.

## Set up

- Rust stable with the `wasm32-unknown-unknown` target (`rust-toolchain.toml` asks rustup for it).
- `wasm-tools` (`cargo install wasm-tools`).
- `solidcraft-cli` 0.52.0 or later, from a SolidCraft release.
- Python 3 with `pip install ezdxf reportlab pikepdf pillow`, and poppler's `pdftoppm`, only if
  you regenerate the test drawings.

## Check your work: all of these must pass before you commit

```sh
cargo test                                            # unit tests
scripts/build.sh                                      # builds dist/solidcraft-views(.zip)
solidcraft-cli plugin check dist/solidcraft-views     # manifest and component
solidcraft-cli plugin test dist/solidcraft-views --require-cases
python3 tools/check_parameters.py                     # dimensions drive parts; no stray chamfers
python3 tools/sweep_parameters.py                     # every parameter ±2%: parts still build
```

`plugin test` opens every drawing in `tests/drawings/` inside SolidCraft's real plugin sandbox
(fuel and memory limits included) and checks the solid's volume against the true part. A change
that makes one drawing better and another worse is not done.

To see what the plugin made of every test drawing:

```sh
cargo test --release print_reports -- --ignored --nocapture
```

It prints each import report and writes each design to `target/designs/<name>.json`, which
`solidcraft-cli eval target/designs/<name>.json` measures. `DRAWING=/path/to/file` reports on
that one file alone (one of yours that may not go in the repository, say); a scan's traced lines
are written as JSON by `SCAN=<name or path> cargo test --release scan::debug::dump -- --ignored`.

## Rules

- **Work in small steps and measure after each one.** Run the checks above after every change,
  not only at the end. When a step makes things worse, undo it rather than piling fixes on top.
- **Add a test for what you fix.** A new drawing in `tests/drawings/` (made by a script in
  `tools/`, so it can be regenerated) with a `tests/<name>.json` case checking the volume, or a
  unit test next to the code.
- **Never commit drawings you do not have the right to share**: no textbook pages, customer
  drawings or images from the web. Make a drawing with the scripts in `tools/` that shows the
  same problem.
- **Test scans are rendered as a scanner sees a page**: `tools/make_test_scans.py` renders each
  PDF at four times the resolution and scales it down, so lines have soft edges and true widths.
  (Rendered straight at the resolution, poppler snaps lines to whole pixels, which no scan does.)
- **Results must not depend on a random seed.** Use `crate::map::HashMap` (a fixed hasher), not
  `std::collections::HashMap`, so a map's iteration order, and so the result, is the same on
  every run, natively and in the sandbox.
- **Fuel matters.** The plugin runs in a sandbox with a fuel (instruction) budget. Avoid work
  that grows with the square of the number of lines; use grids or sorting. `busy-sheet.png` is
  the stress test.
- **No AI or machine learning** in the plugin: classic geometry and image processing only, so
  results are repeatable and it works offline.
- Pure-Rust dependencies only, that build for `wasm32-unknown-unknown` with no imports.
- Keep the import report honest: anything not carried over is reported, with the reason.
- One issue per pull request; say in it which checks you ran.
