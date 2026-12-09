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
- Lint: `cargo clippy --workspace --all-targets -- -D warnings` and `cargo fmt --all`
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
