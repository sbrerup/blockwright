# Blockwright

An editor for Minecraft builds with export to Litematica, Axiom, Sponge and structure files, in two forms that do the same: one for the browser (TypeScript, React, three.js, Vite; no server side) and a native application for Linux in `native/` (Rust, GTK 4, libadwaita, OpenGL). `README.md` describes what it does; this file is for working on the code. The sections up to "The Linux application" are about the browser editor; "Things to know" holds for both.

## Commands

```sh
npm run dev         # dev server on port 5173
npm run typecheck
npm test            # vitest
npm run build       # type check, then dist/
npm run gen:data    # rewrite src/data from mcmeta (needs network)
```

On a machine without Node, run them in `node:24` with the repository mounted, for example `docker run --rm -v "$PWD:/src" -w /src node:24 npm test`.

A merge to `main` publishes the site: the `ci` workflow builds it, runs the tests and puts `dist/` on GitHub Pages (<https://sbrerup.github.io/blockwright/>). The site lives in a sub-folder there, so addresses in the page must stay relative (`base: './'` in `vite.config.ts`, `import.meta.env.BASE_URL` for files from `public/`).

Before handing over a change: `npm run build`, `npm test`, and the browser walk-through below. Look at the page as well; a type check says nothing about a 3D view.

### Looking at the page and the browser walk-through

The view needs WebGL, which a headless Chrome started with `--disable-gpu` does not have. Use the Playwright image and the software renderer (`--use-angle=swiftshader --enable-unsafe-swiftshader --ignore-gpu-blocklist --enable-webgl`), which is what `test/e2e/smoke.mjs` does:

```sh
npm run build && npx vite preview &            # serves dist/ on port 4173
docker run --rm --network host -v "$PWD:/src" -w /src mcr.microsoft.com/playwright:v1.59.1-noble \
  sh -c "cd /tmp && npm init -y >/dev/null && npm i playwright@1.59.1 >/dev/null && NODE_PATH=/tmp/node_modules node /src/test/e2e/smoke.mjs http://localhost:4173/ /src/smoke.png"
```

It builds with the mouse and keyboard, exports every format for several game versions, reads the files back, and fails on any error the page reports. `window.__bw` gives a test (or the console) the editor and a few helpers.

### Reference files for the format tests

Eight format tests read real files that are not in the repository, and skip without them: blueprints saved by Axiom (in `samples/`, from the public `Rytale/Axiom-blueprints` collection) and structure files from the game for several versions (in `vanilla/`, from mcmeta's `data` branches). `BLOCKWRIGHT_REFERENCE_DIR` names the folder that holds both (default `/tmp/ref`); `test/formats/axiom.test.ts` and `structure.test.ts` name the files they read. Do not commit such files: they are other people's work.

## The Linux application

Everything is in `native/`, a Cargo workspace of two crates:

- `core` (`blockwright-core`) is the editor without a window, module for module a port of `src/core`, `src/formats`, `src/render` and `src/editor`. Its tests are ports as well, plus `tests/walkthrough.rs`, which drives the editor with pointer and key events like the browser walk-through does.
- `app` (`blockwright`) is the window. `ui.rs` holds it together: a handler changes the editor through `ui::act` or `ui::edit`, and `Ui::sync` then hands the parts of the state that changed to the header, the bars, the panel and the status bar. Nothing is drawn while nothing changes (`Ui::wake`).

**The two editors are kept alike by hand.** A change to a tool, a format or a placement rule in one belongs in the other too. `src/data` is shared: `native/core` builds it into the program.

Build, test and run it in the container from `native/Dockerfile`, with the repository mounted:

```sh
docker build -t blockwright-native native/
alias bw='docker run --rm -v "$PWD:/src" -v blockwright-cargo:/usr/local/cargo/registry -w /src/native blockwright-native'
bw cargo test
bw cargo fmt --check
bw cargo clippy --all-targets -- -D warnings
bw cargo build --release
```

The render tests and parts of the walk-through use the game's textures when `BLOCKWRIGHT_ASSETS_DIR` names a folder that has them (the application keeps them in `~/.cache/blockwright/<version>`), and the format tests use the reference files above; they skip what is missing.

Look at the window as well. `scripts/run-headless.sh` runs the program on a virtual display with software OpenGL; its first lines explain how to take a picture of the window (`--screenshot`) and how to use it with mouse and keyboard from a script (`-c`). `cargo run -p blockwright-core --example cottage -- target/cottage.litematic` makes a build to open, and with a number after the file a whole village.

- Minimum versions are those of Ubuntu 24.04: GTK 4.14 and libadwaita 1.5. The `v4_14` and `v1_5` features in `app/Cargo.toml` hold the code to them.
- The view draws with OpenGL 3.3 or OpenGL ES 3.0, whichever GTK offers. `GDK_DEBUG=gl-disable-gles` makes it take the first; try both after a change to a shader.
- `rust-toolchain.toml` and `Dockerfile` name the Rust version; change them together.

## Things to know

- **Directions** are numbered 0 down, 1 up, 2 north (−z), 3 south (+z), 4 west (−x), 5 east (+x), as in the game. A quarter turn is clockwise seen from above and takes (x, z) to (−z, x).
- **Block states** are interned: `stateId(name, props)` gives a small number, `stateOf(id)` the state. 0 is air. The world and volumes store these numbers in `Uint16Array`s, so a session holds at most 65,535 different states.
- **`World`** is sparse (16³ chunks) and is what the editor edits; **`Volume`** is a dense box, used for the clipboard, for files and for anything moved or turned. A cell of a volume is at index `(y * sz + z) * sx + x`.
- **Every change to the world goes through a `Transaction`**, which is what undo replays. Tools use `editor.begin()` / `editor.commit()`, which add the mirror and join fences and walls afterwards.
- **State keys changed in 26.3**: from data version 5023 the game writes block states as `id` + `properties`, before that `Name` + `Properties`. Litematica still writes the old keys and reads both. The writers choose by `options.target.dataVersion`; the readers accept either.
- **Axiom blueprints** are centred on the origin in x and z and stand on y = 0; empty cells are `minecraft:structure_void`. The layout is written up at the top of `src/formats/axiom.ts`.
- **Renamed blocks** (`grass` → `short_grass`, `chain` → `iron_chain`, …) are in `src/core/renames.ts` and applied by the editor on import and export, not by the format code.
- **Colours are not managed by three.js** (`ColorManagement.enabled = false`): shading multiplies texture colours as they are, like the game. Keep new materials and textures out of colour conversion too.
- **The game's textures and models must not be committed.** They are fetched at run time from the mcmeta mirror (`src/render/assets.ts`); `src/data` holds only block names, properties, average colours and version numbers.
- **Wording in the interface** is plain and says what happens ("Turn clockwise", "Only the selected area"). Compass words (east–west, north–south) rather than axis letters.

## Not verified

The Linux application has run only on virtual displays (X11 and Wayland) with software OpenGL: not yet on a graphics card or under a real desktop.

Nothing written by the editor has been opened in the game with Litematica, Axiom or WorldEdit. The files are checked against other libraries and against real files (see `README.md`). If something does not load in the game, start with the format tests and a file the mod itself saved.
