# Backlog

Status: `todo` · `doing` · `done`. Items are ordered by priority within each milestone.
IDs are stable; add new items at the end of the right section.

## M1: Skeleton

| ID | Item | Done when | Status |
|---|---|---|---|
| M1-01 | Cargo workspace: `game-core`, `game-client`; release/dev profiles (dependencies optimised in dev); `.gitignore` | `cargo build --workspace` succeeds | todo |
| M1-02 | Fixed-point math: `Fx` (i32 16.16), `FxVec`, `+ - * /`, integer sqrt length, `step_towards` | Unit tests for arithmetic, rounding, length | todo |
| M1-03 | Seeded RNG (PCG32) inside the sim; `range`, state readable for checksum | Same seed → same sequence test | todo |
| M1-04 | Map model: terrain enum (sand, dunes, rock, mountain), ore layer, passable/buildable queries | Unit tests | todo |
| M1-05 | Procedural map generator: integer value-noise fBm; parameters for size, seed, rock %, mountain %, dunes %, ore % | Same params → identical map; percentages within tolerance | todo |
| M1-06 | `World` + `Command` + `step()` at 20 ticks/s; units with position, previous position, target, speed | Units move toward targets; never enter mountains | todo |
| M1-07 | `World::checksum()` (FNV-1a over all state) | Changes when state changes | todo |
| M1-08 | **Determinism test:** two worlds with the same seed and scripted commands → identical checksums for 1000+ ticks | Test passes; also a different seed → different checksum | todo |
| M1-09 | Client window: fullscreen by default, `--windowed`, F11 / Alt+Enter toggle, Esc quits | Runs fullscreen on Linux | todo |
| M1-10 | Map rendering: bake the map to a texture with placeholder pixel art (per-pixel noise, dune ripples, cliff shading, ore speckles), nearest filtering | Screenshot looks like readable terrain | todo |
| M1-11 | Camera: WASD/arrows, edge scroll, middle-drag, wheel zoom toward cursor in steps, clamped to the map | Smooth control at all zoom levels | todo |
| M1-12 | Fixed-timestep loop with accumulator and interpolated rendering | Motion smooth at 60/144 Hz | todo |
| M1-13 | Selection: click, drag box, Shift adds; right-click → `Move` command with formation offsets | Units obey; selection visible | todo |
| M1-14 | Game speed: pause (P), slower/faster (−/+) from 0.5× to 8× | Overlay shows speed; sim stays deterministic | todo |
| M1-15 | Debug overlay (F1): FPS, tick, speed, seed, checksum, selection count; R = new random map | Visible and correct | todo |
| M1-16 | Screenshot mode `--screenshot <path>` (renders N frames, saves PNG, exits) | Claude can verify visuals | todo |
| M1-17 | README: how to build, run and control the game | Present | todo |

## M2: Movement & economy

| ID | Item | Done when | Status |
|---|---|---|---|
| M2-01 | A* pathfinding on the tile grid with terrain costs; binary heap; reusable buffers | Tests: finds optimal paths, handles no-path | todo |
| M2-02 | Time-sliced path requests (fixed node budget per tick) | 50 simultaneous orders don't spike frame time | todo |
| M2-03 | Unit separation and simple local avoidance (deterministic) | Units don't stack; no jitter deadlocks in tests | todo |
| M2-04 | Data files: `assets/data/units.ron`, `buildings.ron` loaded via `game-data` | Stats come from files | todo |
| M2-05 | Buildings: footprint, placement rules (rock only, adjacent to own base), construction yard | Can place valid buildings; invalid ones rejected | todo |
| M2-06 | Economy: credits, harvester AI (find ore → harvest → return to refinery → unload), ore depletion | Harvest loop runs on its own | todo |
| M2-07 | Production queue (multiple items, cancel, rally point) | Works from the sidebar | todo |
| M2-08 | Power: plants produce, buildings consume; low power slows production | Shown in interface | todo |
| M2-09 | Sidebar interface: credits, power bar, build buttons, queue progress, minimap | Usable with the mouse | todo |
| M2-10 | Placeholder sprites generated in code for units and buildings (per-faction colours) | Readable at all zooms | todo |

## M3: Combat & opponent

| ID | Item | Done when | Status |
|---|---|---|---|
| M3-01 | Health, armour types, weapons (range, damage, reload), projectiles | Combat tests | todo |
| M3-02 | Attack, attack-move, guard, auto-target nearest enemy in range | Works in play | todo |
| M3-03 | Death, destruction, wreck/explosion events | Events reach the client | todo |
| M3-04 | Fog of war (explored and visible per player) + rendering | Enemies hidden outside vision | todo |
| M3-05 | AI player v1: build order, harvesting, defence, attack waves; issues `Command`s only | Beats a passive player; loses to an active one | todo |
| M3-06 | Win/lose conditions + end screen | Game ends correctly | todo |
| M3-07 | AI-vs-AI headless soak test (10k ticks, two runs, identical checksums) | Runs in CI and locally | todo |
| M3-08 | Map hazard (placeholder creature or storm that threatens everyone) | Present and toggleable | todo |

## M4: Tools

| ID | Item | Done when | Status |
|---|---|---|---|
| M4-01 | egui integration (verify bridge version) + debug/tweak panel | Panel toggles in game | todo |
| M4-02 | Hot reload of data files (notify) | Editing `units.ron` updates the running game | todo |
| M4-03 | Generator window with live sliders + seed; "open in editor" | Map regenerates while dragging | todo |
| M4-04 | Map editor: paint terrain/ore, place start positions, buildings, units; undo/redo | Can make a map from scratch | todo |
| M4-05 | Map file format (RON) save/load; "play this map" | Round-trip test | todo |

## Later milestones (to be broken down)
- **M5 Audio & feel:** kira music manager (calm/battle crossfade), sound effects with positional panning and
  voice limits, generated placeholder sounds, visual effects, settings menu.
- **M6 Campaign:** mission format + triggers, campaign map, briefings, in-engine cutscenes, save games,
  faction differences, first missions.
- **M7 Multiplayer:** `game-net` lockstep, lobby/relay, desync detection, replays.
- **M8 Identity & content:** setting, name, final art and audio, polish, packaging.
