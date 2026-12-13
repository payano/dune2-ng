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
- [docs/BACKLOG.md](docs/BACKLOG.md): items finished before 2026-12-09, with what was built and learnt (history)

## Way of working: GitHub issues and the project board
All open work is GitHub issues in `payano/dune2-ng`, queued on the project board with id `PVT_kwHOAHqH1s4BvNkv`
(columns `Backlog` → `Ready` → `In progress` → `Done`; the scripts below use that id). `docs/BACKLOG.md` is
history only: never add items there. Needs `gh` (logged in) and `jq`.

1. **Pick.** `scripts/next-task.sh` lists your work in progress, others' work in progress, the next task and
   what waits on the owner. Resume your own `In progress` work first; never take an issue assigned to someone
   else. Otherwise the next task is the first `Ready` issue by the board's `Order` with no open "blocked by"
   issue, no `decision` label and nobody else assigned. The owner curates `Ready` (about 10 items); take work from
   `Backlog` only when the owner asks, and do what the owner asks in the conversation over the queue.
2. **Read.** `gh issue view <N> --comments`. Older issues carry a backlog ID (`Q-07`), and their history and
   related finished items are in `docs/BACKLOG.md`.
3. **Start.** `scripts/task-status.sh <N> "In progress"`, which also assigns the issue to whoever runs it:
   work in progress always has an assignee, and everyone working on the project (the owner, collaborators and
   their Claude sessions) assigns themselves before starting. Moving an issue back to `Ready` or `Backlog`
   unassigns it. Work on a branch from `main` named
   `<N>-<short-name>` (one branch may cover a few small related issues).
4. **Commit.** Messages name the issue: `Fixes #N` in the commit that finishes it, `#N` in the others. GitHub
   closes the issue when that commit reaches `main`.
5. **Report.** When the work is done (the checklist at the end passes), comment on the issue
   (`gh issue comment <N>`) with what was built, where, and what was learnt: the notes the old backlog's status
   column held, for the next session. Anything left over or found on the way becomes a new issue, never a
   silent gap.
6. **Ship.** Once the owner has seen the result and says to ship, Claude pushes the branch
   (`git push -u origin <branch>`), opens a pull request (`gh pr create`, body ending `Fixes #N`), merges it
   (`gh pr merge --merge --delete-branch`), moves the issue to `Done` (`scripts/task-status.sh <N> Done`) and
   updates local `main` (`git switch main && git pull`).
7. **Stuck or waiting.** If the owner must decide or act (a choice, a `--bench` run on the real GPU), comment
   what is needed, add the `decision` label and move on to the next task.

**New issues:** `gh issue create` with a title in the game's terms, a body with *What* and *Done when*, a
milestone and labels; then `scripts/task-status.sh <N> Backlog` and a `Size` (XS–XL) on the board. They stay out
of `Ready` unless the owner says otherwise. A real dependency is a "blocked by" link
(`gh api -X POST repos/payano/dune2-ng/issues/<N>/dependencies/blocked_by -F issue_id=<the blocker's id>`).

**Labels:** `decision` waits on the owner; `investigate` ends in a written decision and new issues, not code;
`idea` (explored designs), `code-health`, and the areas `core`, `client`, `editor`, `data`, `setup`, `ai`,
`performance`. **Milestones:** M1–M4, `X: Units, tech levels, upgrades`, `Q: Code health`, `Later` (M5–M8, one
issue each, to break down when they come up).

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
- Computer player's strength: `-- --difficulty easy|medium|hard` (medium if left out; values in `assets/data/ai.ron`)
- Map editor: `cargo run --release -p game-editor -- [assets/maps/<file>.ron]` (or `--seed <N>` for a
  generated map); add `--screenshot <path>` for a picture of it. Its "Play this map" starts the `game-client`
  program beside it, so build both (`cargo build --release`). `--designer` opens the unit designer (units,
  buildings, weapons; saves into `assets/data/*.ron` keeping comments); `--fight` starts a test fight (first unit
  against itself; screenshot it with `--frames <N>` to see it later)
- Test: `cargo test --workspace --release` (release, so tests reuse the one Bevy build the game uses; a dev
  build of Bevy would be a second ~10-minute build). The overflow-panic tests in `fx.rs` only exist in debug
  builds: also run `cargo test -p game-core` (dev, no Bevy, quick) when touching `game-core` arithmetic
- Rendering cost: `cargo run --release -p game-client -- --bench` (about a minute, prints a table; a window opens
  on the desktop). Claude's shell reaches the laptop's Iris Xe, so Claude runs it. `--size 3440x1440` draws
  offscreen at a screen size the machine does not have
- Simulation cost: `cargo run --release -p game-setup --example tick_time` (seconds; big armies and a whole AI
  game). Equal checksums before and after a change show it only changed the speed
- AI strength: `cargo run --release -p game-setup --example ai_match -- [--seeds <N>] [--against <AI>] [<AI>...]`
  plays the hard level (or the AIs named: `easy`, `medium`, `hard`, or a file with one level's settings) against
  `examples/plain_ai.ron` (or `--against`), sides swapped; 40 seeds take about a minute and give ±5 points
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
6. **Every gameplay change keeps the determinism test passing** (`crates/game-core/tests/determinism/`), and new state is added to `World::checksum()`. A deliberate rule change updates its frozen values in the same commit.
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
- Report on the issue when finishing work (see Way of working); update `docs/ARCHITECTURE.md` when structure changes.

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
  without an issue number (`TODO(#N)`).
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
- No `#[non_exhaustive]`, error enums included. Every crate is internal to this workspace and builds together, so
  a new variant or field should break the build at each `match` and struct literal that has to handle it; the
  attribute would only force `_` arms that hide new variants. desloppify's `rust_future_proofing` suggestions are
  wontfix for this reason.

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
6. For larger changes: `desloppify --lang rust --exclude .claude scan --path .` adds no new issues in the files
   touched (install with `pipx install desloppify`, then `export PATH=$HOME/.local/bin:$PATH`). The exclude keeps
   copies of our code in `.claude/worktrees/` out of the scan. Open code-health work is the "Q: Code health"
   milestone.
7. The issue has its report comment (step 5 of the way of working), and the finishing commit says `Fixes #N`
