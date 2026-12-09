# dune2-ng — working notes for Claude

An **original** real-time strategy game in the classic harvest-build-conquer genre.
`dune2-ng` is only the folder/working name. The game has its own world, factions, art, audio and
missions. **Never** use names, characters, art, music, maps or text from Dune, Dune II or any other existing game.
Placeholder names (Faction A/B/C, "ore") are fine until the real setting is chosen.

The owner builds this 100% by vibe-coding: Claude writes, builds, runs and tests everything.
Prefer solutions Claude can verify itself (tests, headless runs, screenshots) over editor-driven workflows.

## Docs
- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md): layers, crates, data flow, software stack
- [docs/PLAN.md](docs/PLAN.md): milestones / roadmap
- [docs/BACKLOG.md](docs/BACKLOG.md): concrete work items; update status as work lands

## Layout (target)
```
crates/game-core/    deterministic simulation (NO engine, NO floats, NO I/O)
crates/game-data/    data formats + loading (units, maps, missions; serde/RON)
crates/game-setup/   starting worlds: maps → bases and units, map checks (NO engine; deterministic like game-core)
crates/game-net/     lockstep networking (later)
crates/game-client/  Bevy 3D frontend: render, input, UI, audio → library + the game executable
crates/game-editor/  map editor and unit designer → the editor executable (on game-client's library)
assets/              models (glTF, later), textures, audio, maps, missions, data files
docs/
```

## Commands
- Run: `cargo run --release -p game-client` (fullscreen; `-- --windowed` for a window)
- Maps: `-- --map assets/maps/<file>.ron` plays a map file; `-- --seed <N> --save-map <file>` writes the map a
  seed generates (format: `crates/game-data/src/map_file.rs`)
- Map editor: `cargo run --release -p game-editor -- [assets/maps/<file>.ron]` (or `--seed <N>` for a
  generated map); add `--screenshot <path>` for a picture of it. Its "Play this map" starts the `game-client`
  program beside it, so build both (`cargo build --release`). `--designer` opens the unit designer (units,
  buildings, weapons; saves into `assets/data/*.ron` keeping comments); `--fight` starts a test fight (first unit
  against itself; screenshot it with `--frames <N>` to see it later)
- Test: `cargo test --workspace --release` (release, so tests reuse the one Bevy build the game uses; a dev
  build of Bevy would be a second ~10-minute build). The overflow-panic tests in `fx.rs` only exist in debug
  builds: also run `cargo test -p game-core` (dev, no Bevy, quick) when touching `game-core` arithmetic
- Rendering cost: `cargo run --release -p game-client -- --bench` (about a minute, prints a table). Needs the real
  GPU: Claude's shell has none, so the owner runs it and pastes the output
- Lint: `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --all` and
  `cargo doc --workspace --no-deps` (no warnings)
- Screenshot for verification: `cargo run --release -p game-client -- --screenshot <path> [--zoom <dist>] [--center <x,y>]`,
  then view the PNG. Renders offscreen (no window); in a shell without GPU access it falls back to llvmpipe
  (slow start, ~30 s, but correct)

## Hard rules: determinism (lockstep multiplayer depends on this)
Everything in `game-core` must produce bit-identical results on every machine, OS and build.
1. **No `f32`/`f64`** in simulation state or logic. Use `Fx`/`FxVec` fixed-point. Floats are allowed only in
   the client for rendering, and when converting *input* into a command (the command is then the shared truth).
2. **No `std` randomness, time, or threads** in the sim. Use only the sim's seeded `Rng`, stepped in a fixed order.
3. **No `HashMap`/`HashSet` iteration** in the sim. Use `Vec` sorted by id, or `BTreeMap`. Unit and entity
   lists stay sorted by id.
4. **All state changes come from `World::step(commands)`.** The client never mutates the world directly,
   not even in single-player.
5. **Fixed tick** (20 ticks/s). Game speed changes how many ticks run per second, never the tick's contents.
6. **Every gameplay change keeps the determinism test passing** (`crates/game-core/tests/determinism.rs`), and new state is added to `World::checksum()`. A deliberate rule change updates its frozen values in the same commit.
7. `game-core` must never depend on bevy, macroquad, egui, kira or any other engine/IO crate. Bevy ECS is only a
   client-side view: sim state lives in `World`, never in Bevy components.

## Conventions
- Rust 2024 edition, stable toolchain. Keep `cargo clippy -D warnings` clean.
- Game balance values live in data files (`assets/data/*.ron`), not hard-coded.
- Tile coordinates are `i32`; world positions are `FxVec` in tile units (tile centre = +0.5).
- Our identifiers use British spelling (`colour`, `centre`), as the docs and data files do; names that come from
  Bevy or `game-core` (`Color`, `base_color`, `FxVec::tile_center`) keep theirs. `SystemSet`s end in `Set`.
- Write tests in `game-core` for every rule (economy, combat, pathfinding, triggers).
- Verify visual changes by taking a screenshot and looking at it before reporting done.
- Update `docs/BACKLOG.md` (status) when finishing items; update `docs/ARCHITECTURE.md` when structure changes.

## Code quality rules
Code is written to be read and changed by the next session, which knows nothing of this one. Leave every
file you touch at least as clean as you found it. These rules are not optional extras for a cleanup pass:
apply them while writing.

**Errors and panics**
- Library code returns a typed error enum that implements `std::error::Error`, keeps its cause (`source()`) and
  has one variant per failure the caller could act on (see `RecipeError`, `StagingError`, `ArgError`). Tests
  match variants, not message text.
- `Result<_, String>` only where the message goes straight to the person running the program (a `main`),
  never in a library API. A helper that describes a problem returns `Option<String>` (the problem, if any).
- No `unwrap()` outside tests. `expect`/`panic!` only for a broken invariant, never for bad input or data:
  its message states the invariant, and a public function documents it under `# Panics`. Bad input, files and
  data are errors.

**Structure**
- One concern per module. When a file passes about 600 lines of code (tests not counted), or does two things,
  split it into a folder by concern (`args/`, `app/`); tests move with the code they test.
- Visibility as small as works: `pub(crate)` for wiring only this crate uses; `pub` only for what another
  crate calls. Group crate-private wiring under the module that uses it (as `app/` holds the game's own).
- No copy-paste: the second copy becomes a shared function. No dead code, no commented-out code, no `TODO`
  without a backlog ID.
- A function does one thing at one level of detail; past about 60 lines, or a long `match` of unrelated arms,
  split it (`Staging::take` / `Staging::check` rather than one long `parse`).
- Bevy systems keep their parameters to what they read; group related queries into a `SystemParam` rather than
  adding a `#[expect(clippy::too_many_arguments)]`.
- Named constants, with a doc comment that gives the unit, for every number that is not obviously 0, 1 or 2
  (balance numbers go to data files instead).

**Types and names**
- Make invalid states unrepresentable: enums over flag combinations and parallel `Option`s, newtypes over raw
  ids, structs over tuples of three or more.
- One name per concept across crates; a name says what the thing is (`Staging`, not `Config2`/`Data`/`Info`).

**Bevy**
- Write a component or resource only when the value changes: `set_if_neq`, or compare before assigning.
  Reaching `&mut T` through a `Mut<T>` marks it changed even when nothing changes (this once made every HUD
  text lay out again each frame).
- No blocking calls (`thread::sleep`, blocking I/O in a loop) on the main thread.

**Docs and comments**
- Every public item has a doc comment saying what it is or does, in the game's terms. `cargo doc --workspace
  --no-deps` prints no warnings: public docs never link to private items (write those as plain `code`).
- Comments say *why* (a constraint, a driver bug, a rejected alternative), not what the next line does.

**Tests**
- Every module with logic has its own `#[cfg(test)] mod tests`, not only coverage through other modules.
  Bevy systems are tested in a minimal `App` (`MinimalPlugins` + the resources the system reads, as in
  `camera/mod.rs`). A bug fix comes with the test that would have caught it.

**Before reporting done**, all of these pass:
1. `cargo fmt --all`
2. `cargo clippy --workspace --all-targets -- -D warnings`
3. `cargo doc --workspace --no-deps` without warnings
4. `cargo test --workspace --release` (and `cargo test -p game-core` when touching its arithmetic)
5. A screenshot, viewed, for visual changes
6. For larger changes: `desloppify --lang rust scan --path .` (`export PATH=$HOME/.local/bin:$PATH`) adds no
   new issues in the files touched. Open code-health work is in the backlog's Q section.
