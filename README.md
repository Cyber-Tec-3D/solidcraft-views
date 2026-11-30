# SolidCraft plugin template

A starting point for a [SolidCraft](https://github.com/tangency-labs/solidcraft) plugin: a small
Rust plugin that builds as is, its tests, build scripts for Linux, macOS and Windows, and a GitHub
workflow that checks and tests every push and publishes your releases, so SolidCraft can offer
them as updates.

The plugin adds one command, `block`, to the Model tab: a form asks for a length,
width and height, and the plugin adds a block of that size by running SolidCraft's `solid.box`
command. Replace it with your own.

New to SolidCraft plugins? The [plugin guide](https://github.com/tangency-labs/solidcraft/blob/main/docs/book/src/dev/plugins.md)
walks through a plugin step by step, and [docs/plugins.md](https://github.com/tangency-labs/solidcraft/blob/main/docs/plugins.md)
is the full reference.

## Start your plugin

1. Choose **Use this template › Create a new repository** on GitHub, or copy this folder.
2. In `plugin.json`, change:
   - `id`: your plugin's id, up to 64 lowercase letters, digits and `-`, not starting or ending
     with `-`, such as `gear-maker`;
   - `name` and `description`: what people see in SolidCraft;
   - `updates.github`: your repository, as `owner/name`. SolidCraft looks for new releases there.
3. Build, check and test it (below), then install it in SolidCraft.

Nothing else carries the id: the build reads it from `plugin.json`.

## What you need

- Rust through [rustup](https://rustup.rs). `rust-toolchain.toml` asks rustup for the stable
  toolchain and the WebAssembly target, so the first build installs them.
- `wasm-tools`, which turns the built WebAssembly module into a component: `cargo install wasm-tools`.
- SolidCraft 0.50.0 or later. It comes with `solidcraft-cli`, which checks and tests plugins.

## Build

Linux and macOS (needs `zip`):

```sh
scripts/build.sh
```

Windows:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\build.ps1
```

Either one makes:

- `dist/<id>/`: the package folder, with `plugin.json`, `plugin.wasm` and `tests/`;
- `dist/<id>.zip`: the same without `tests/`, the file you install and release.

## Check and test

```sh
solidcraft-cli plugin check dist/<id>
solidcraft-cli plugin test dist/<id> --require-cases
```

`plugin check` reports problems in the package, each with how to fix it. `plugin test` runs every
case in `tests/` against a real SolidCraft design. An entry with no case runs once with its form's
defaults, when they are enough; `--require-cases` fails an entry that has neither, so a new entry
cannot go untested. A run with the defaults only shows the entry does not fail, so add cases for
what it should do. The workflow runs both on every push.

## Install it

In SolidCraft, open **Preferences › Plugins**, choose **Install plugin…** and pick `dist/<id>.zip`.
The confirmation shows what the plugin asks for, and **Install** approves it. Its command appears
in the Model tab at once.

## Make it yours

| File | What it is |
|---|---|
| `plugin.json` | The manifest: id, name, version, the commands the plugin may run, and its entries with their forms. |
| `src/lib.rs` | The code. SolidCraft calls `execute` with an entry's name and its form's values; each entry is one arm of the `match`. |
| `tests/*.json` | One file per test case: an entry, its parameters, and the reply, error or model it should give. |
| `wit/plugin.wit` | The interface between SolidCraft and plugins, copied from SolidCraft 0.51.2. Don't edit it. |
| `scripts/` | The build scripts. |
| `.github/workflows/ci.yml` | Build, check and test on every push; publish a release for a version tag. |

To add an entry:
1. Add it to `runtime.entries` in `plugin.json`.
2. List every SolidCraft command it runs in `runtime.commands`.
3. Add its arm in `src/lib.rs`.
4. Give it a test case in `tests/`.

Every entry gets a button in the Model tab's **Plugins** group. To give it a button in another
tab too, such as Surface, add `"slots": [{"kind": "ribbon", "name": "Surface"}]` to the entry.

The guide covers panels, importers, settings and the other kinds of entries. If your plugin needs
files such as icons, put them in `assets/`: the build ships that folder in the zip.

## Release a new version

1. Raise `version` in `plugin.json`, such as `0.2.0`, and commit.
2. Tag that commit with the same version and push the tag:

   ```sh
   git tag v0.2.0
   git push origin v0.2.0
   ```

The workflow builds, checks and tests the plugin, makes sure the tag matches `version` and that
`updates.github` names this repository, and publishes a release with `<id>.zip`. Anyone who
installed the plugin then sees **Update to 0.2.0** on its card in **Preferences › Plugins**.
SolidCraft offers stable releases only, and checks the download against the sha256 digest GitHub
lists for it.

## Newer SolidCraft versions

`wit/plugin.wit` and the `solidcraft-cli` the workflow uses come from SolidCraft 0.51.2. To use
what a later release adds to plugins:
1. Copy `crates/craft-plugin/wit/plugin.wit` from that release's source into `wit/`.
2. Raise `min_host_version` in `plugin.json`, so older SolidCraft versions refuse the plugin
   instead of failing on it.
3. Raise `SOLIDCRAFT_VERSION` in `.github/workflows/ci.yml`.

## License

This template is licensed under either of [Apache License 2.0](LICENSE-APACHE) or
[MIT](LICENSE-MIT), at your option, like SolidCraft. `wit/plugin.wit` comes from SolidCraft under
the same terms. A plugin you make from it is yours: replace these files with your own license.
