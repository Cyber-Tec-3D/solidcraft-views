# Model from Views

A [SolidCraft](https://github.com/tangency-labs/solidcraft) plugin that builds an editable,
to-scale part from the views on a drawing: front, top and side.

The plan is for it to read:

- **DXF and PDF drawings** from other CAD programs;
- **scans and photos** of paper drawings;
- **crude field sketches**, drawn by hand and not to scale, with the dimensions written on;
- **photos of the object itself**, with a printed marker in the shot for scale.

It reads a drawing for its layout (which lines connect, which are hidden, which dimension
belongs to which edge) and takes the sizes from the dimensions, so a sketch drawn out of
proportion still comes out right. It builds the part with SolidCraft's own sketch, extrude and
combine commands, so the result is a normal timeline you can edit. No AI: classic image processing
and geometry only. See [the feature request](https://github.com/tangency-labs/solidcraft/issues/24322)
for the whole idea.

## What it does now

Version 0.1.0 adds **Read drawing** to the Plugins menu. Choose the folder a DXF drawing is in
and type its file name; the plugin reads it and reports what it found: lines, circles, arcs and
polylines, how many are hidden (dashed) or centre lines, the dimensions and their values, the
drawing's units, and anything it does not read yet. It changes nothing in your design.

It reads ASCII DXF files up to 16 MB. Binary DXF, blocks (inserted symbols), splines and
ellipses are not read yet.

## Roadmap

1. Read DXF drawings and report what is in them. **Done.**
2. Find the views: group the entities into views, leave out the border and title block, and work
   out which view is front, top and side (first- or third-angle).
3. First solid: sketch each view's outline on its plane, extrude it through the part and
   intersect the extrusions.
4. Holes and pockets: a circle in one view that lines up with hidden lines in another becomes a
   hole; a hidden rectangle becomes a pocket.
5. Dimensions: put the drawing's dimensions on the sketches with `sketch.dimension`, so the part
   is driven by them.

Then PDF drawings, scans of CAD drawings, photos and field sketches, and photos of the object.

## Build

You need Rust through [rustup](https://rustup.rs) (`rust-toolchain.toml` installs the stable
toolchain and the WebAssembly target), `wasm-tools` (`cargo install wasm-tools`), and SolidCraft
0.51.0 or later, which comes with `solidcraft-cli`.

Windows:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\build.ps1
```

Linux and macOS (needs `zip`):

```sh
scripts/build.sh
```

Either one makes `dist/solidcraft-views/`, the package folder, and `dist/solidcraft-views.zip`,
the file you install.

## Test

```sh
cargo test
solidcraft-cli plugin check dist/solidcraft-views
solidcraft-cli plugin test dist/solidcraft-views --require-cases
```

`cargo test` runs the DXF reader on the drawings in `tests/drawings/`. `plugin test` runs the
cases in `tests/*.json` in a real SolidCraft session. The workflow runs all three on every push.

The test drawings are made by `tools/make_test_drawings.py` (needs `pip install ezdxf`), which
says what each one shows:

| Drawing | What it is |
|---|---|
| `plate-with-holes.dxf` | 100 x 60 x 6 plate, four 8 mm through holes. Third-angle. Stores its dimension values, as AutoCAD does. |
| `l-bracket.dxf` | L bracket, 60 x 50 x 30, legs 5 thick. First-angle. |
| `block-with-pocket.dxf` | 80 x 50 x 30 block with a 40 x 20 x 10 pocket. Third-angle. Some hidden lines have their linetype set on the line, not the layer. |

## Install

In SolidCraft, open **Preferences › Plugins**, choose **Install plugin…** and pick
`dist/solidcraft-views.zip`. **Read drawing** appears in the Plugins menu.

## Licence

MIT or Apache-2.0, at your choice, as the template it started from.
