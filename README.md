# dune2-ng

[![CI](https://github.com/payano/dune2-ng/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/payano/dune2-ng/actions/workflows/ci.yml?query=branch%3Amain)

A 3D real-time strategy game for the desktop, written in Rust on [Bevy](https://bevy.org). Harvest ore, build a
base, raise an army and destroy the computer player's base, on terrain where height matters: high ground helps
you fight, cliffs are crossed only at ramps, and ridges block sight.

The game is an original work with its own world, art and rules. `dune2-ng` is only a working name.

![A base seen from above, with units and buildings on rocky ground](docs/images/game.png)

**Status:** in development. You can play a full skirmish against the computer on generated or hand-made maps, and
there is a map editor and a unit designer. Models and names are placeholders; there is no sound, campaign or
multiplayer yet. [docs/PLAN.md](docs/PLAN.md) has the roadmap.

## Build and run

You need:
- Rust through [rustup](https://rustup.rs); `rust-toolchain.toml` picks the right toolchain.
- A graphics card with Vulkan, Metal or DirectX 12 support.
- On Linux, some system libraries. On Debian and Ubuntu:
  ```sh
  sudo apt install build-essential pkg-config libudev-dev libwayland-dev libxkbcommon-dev
  ```

Development and CI run on Linux; Windows and macOS are untested.

```sh
git clone https://github.com/payano/dune2-ng.git
cd dune2-ng
cargo run --release -p game-client
```

The first build compiles all of Bevy and can take 10 minutes or more; later builds are much quicker. The game
starts fullscreen; Esc quits.

Options go after `--`, for example `cargo run --release -p game-client -- --windowed --seed 7`:

| Option | What it does |
|---|---|
| `--windowed` | Start in a window |
| `--difficulty easy\|medium\|hard` | Strength of the computer player (default `medium`) |
| `--seed <N>` | Generate the map from this seed (default 0) |
| `--map <file>` | Play a map file, such as `assets/maps/seed_0.ron` |
| `--no-ai` | No computer opponent: the other base stands idle |
| `--no-storms` | No storms crossing the map |
| `--help` | All options and keys |

## Controls

**Units**

| Input | Action |
|---|---|
| Left click, left drag | Select a unit, or the units in a box (Shift: add) |
| Right click | Order by what is under the cursor: move, attack, harvest or unload |
| F, then left click | Attack-move |
| H | Guard the spot |
| Shift with an order | Queue it after the current ones |
| Ctrl+1…0 / 1…0 | Save / select a control group (twice quickly: look at it) |

**Base** (production panel, bottom right)

| Input | Action |
|---|---|
| Left click an item | Queue it, or place a building that is ready |
| Right click an item | Cancel the last one queued, with a refund |
| Wall, then left drag on the ground | Build a line of wall |
| Rally, then left click on the ground | Set where new units go |

**Camera and game**

| Input | Action |
|---|---|
| WASD, arrow keys, screen edge, middle drag | Scroll |
| Mouse wheel | Zoom |
| Q / E, Alt+drag | Turn the view (Home: face north) |
| Left click / right click the minimap | Look there / send the selected units there |
| G / Space | Ping the ground under the cursor / go to the latest ping |
| P, - / + | Pause, game speed |
| R | Start over on a new random map |
| F11, Alt+Enter | Toggle fullscreen |
| Esc | Cancel what the cursor is doing; otherwise quit |

## Map editor and unit designer

```sh
cargo build --release                                              # the game too, for "Play this map"
cargo run --release -p game-editor -- assets/maps/seed_0.ron       # edit a map
cargo run --release -p game-editor -- --designer                   # edit units, buildings and weapons
```

Without a file, the editor opens a generated map. `--help` lists its options and keys. Balance values are plain
text in [assets/data/](assets/data/), and a running game picks up changes to them.

## Development

| Path | What it holds |
|---|---|
| [crates/game-core/](crates/game-core/) | The simulation: deterministic, with no engine, floats or I/O |
| [crates/game-data/](crates/game-data/) | Data and map file formats, and loading them |
| [crates/game-setup/](crates/game-setup/) | Starting worlds: bases and units on a map |
| [crates/game-client/](crates/game-client/) | The game: rendering, input and interface |
| [crates/game-editor/](crates/game-editor/) | The map editor and unit designer |

Before a change goes in, these must pass:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo doc --workspace --no-deps
cargo test --workspace --release
cargo test -p game-core
```

[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) explains how the code fits together, and [CLAUDE.md](CLAUDE.md) has
the coding and determinism rules. Open work is in the [issues](https://github.com/payano/dune2-ng/issues). The
code is written with [Claude Code](https://claude.com/claude-code).
