# Architecture

## Goals that shape the design
| Goal | Consequence |
|---|---|
| Native desktop, fullscreen | Rust executable; Bevy window with fullscreen toggle |
| Modern 3D look | Bevy renderer: physically based lighting, shadows, ambient occlusion, particles, post-processing |
| Height matters in play | Integer height layer in the core map; fixed-point 3D only where needed (projectiles, aircraft) |
| Multiplayer later | **Deterministic lockstep simulation** from day one |
| Campaign mode | Missions, triggers and campaign state live in the simulation and data files |
| Tweakable maps and stats | Data-driven (RON files with hot reload), in-game editor, procedural generator with sliders |
| Engine can be swapped | All game logic is in `game-core`, which has **no engine dependency** |
| Built 100% by Claude | Everything is code or text; headless tests; screenshot-based visual checks |

## Layers

```
┌──────────────────────────────────────────────────────────────────────┐
│ game-client  (the executable; engine-specific, replaceable)          │
│                                                                      │
│  Input ──► Command builder     Renderer (interpolated)   Audio (kira)│
│  UI: HUD, menus, briefings      Editor + debug panels (egui)         │
│  Campaign flow (menus, save/load), hot reload of assets              │
└───────────┬──────────────────────────────▲───────────────────────────┘
            │ Commands                     │ read-only state + events
            ▼                              │
┌──────────────────────────────────────────┴───────────────────────────┐
│ game-net  (later)  lockstep: exchange commands, schedule at tick+N,  │
│                    compare checksums, detect desync                  │
└───────────┬──────────────────────────────▲───────────────────────────┘
            ▼                              │
┌──────────────────────────────────────────┴───────────────────────────┐
│ game-core  (pure, deterministic, no I/O, no floats, no engine)       │
│                                                                      │
│  World::step(commands) ── fixed 20 ticks/s                           │
│  map · units · buildings · economy · combat · pathfinding · fog      │
│  AI players · mission triggers · campaign state · checksum           │
│  math: Fx / FxVec fixed point, seeded Rng                            │
└───────────▲──────────────────────────────────────────────────────────┘
            │ definitions (stats, maps, missions)
┌───────────┴──────────────────────────────────────────────────────────┐
│ game-data  serde types + loading/validation of RON/JSON files        │
└──────────────────────────────────────────────────────────────────────┘
  game-setup (no engine, deterministic): maps → starting world (bases,
  units), map checks, blank maps; used by the client and the editor
```

**Dependency direction:** `game-editor → game-client → game-setup → game-data → game-core`, and
`game-client → game-net → game-core`.
`game-core` depends on nothing project-external except tiny pure crates (if any).

## The core contract
```rust
// input
enum Command { Order { order: Order::{Move, Harvest, Unload, Attack, AttackMove, Guard}, queue, .. }, PlaceBuilding { .. }, Queue { .. }, Cancel { .. }, SetRally { .. }, SetRules(Box<Rules>), ... }
// advance
world.step(&commands_for_this_tick);
// output
world.units(), world.buildings(), world.projectiles(), world.wrecks(), world.map(), world.players()  // read-only views
world.events()         // what the last step did ("unit destroyed", later "building finished", "mission won") → sounds, effects, UI
world.checksum()       // u64 over all state, for desync detection and tests
```
- The client turns mouse and keyboard input into `Command`s and never touches the world directly.
- AI players produce `Command`s through the same path as humans.
- Mission triggers run inside `step`, so they stay deterministic.
- Inside `step`, a lookup that finds nothing does nothing rather than panic, since a panic ends every peer's
  game: a rules entry that is missing, a unit gone from a command, a path search that cannot start
  (`SearchError`; the unit stops). The `expect`s and `panic!`s left in `game-core` guard invariants that only
  a caller bug breaks (a tile off the map in `Map`/`Relief` setters through `grid::off_grid`, invalid rules in
  `World::new`, a unit kind not in validated rules, a generator invariant in `mapgen`): each is documented
  under `# Panics` and carries an `#[expect(clippy::expect_used | clippy::panic, reason = ..)]` that states
  the invariant. Tests may unwrap (`clippy.toml`: `allow-*-in-tests`).
- `src/` is grouped by domain (Q-08). Top level: `world/` (the state and `step`), `command/`, `rules/`,
  `ai/`, `destruction.rs`, `outcome.rs`, `storm/`, and the numeric base `fx/` (`Fx` in `mod.rs`, `FxVec` in `vec.rs`)
  and `rng.rs`. Three domain folders hold the rest:
  - `map/`: the tile map itself (`mod.rs`), `grid.rs` (row-major tile indexing: `index`, `tile_at`, `len`,
    cast-free for in-bounds tiles, shared by every per-tile layer), `relief/`, `mapgen/` and `vision/`.
  - `units/`: `path/` (costs in `mod.rs`, `search.rs`, `regions.rs`, `smooth.rs`), `crowd/` and `combat/`
    (shared rules in `mod.rs`; `search.rs`: finding targets; `units.rs`, `buildings.rs`, `high_ground.rs`, `projectiles/`
    with the pure flight geometry in `flight.rs`); `unit_grid.rs` finds the units near a point for both.
  - `base/`: `building/` (`footprint.rs`: `Footprint`, the one home of rectangle maths; `placement.rs`:
    `World::check_placement`, and for callers outside `can_place`, `has_to_place` and `check_wall_line`), `production/` (`world.rs`: the commands and the
    step; `exit.rs`: where a made unit rolls out), `level/` (base levels: `World::lock` says why an item
    cannot be queued; the drop to level 1 when the last yard is lost; the tables are in
    `rules/levels.rs`), `power.rs` and `economy/`
    (`search.rs`: ore and dock searches; `harvesters/`: the loop, with `threats.rs`).

  The public paths name the domain (`game_core::map::mapgen`, `game_core::units::path`); the common types are
  re-exported at the crate root. A module that grew into a folder keeps its public items reachable from its
  `mod.rs`, and its rule docs there too (submodules are private, so their docs would not show).
- `world/`: `World` holds the state and `step`, the one entry point; each phase of `step` is an
  `impl World` in the module that owns its rules: commands and orders (`command/orders.rs`), production
  (`base/production/world.rs`), placement (`base/building/placement.rs`), the harvester loop
  (`base/economy/harvesters/`), combat (`units/combat/`), storms (`storm/`), removal of the dead (`destruction.rs`), defeats
  (`outcome.rs`) and sight (`map/vision/`). The world's own parts are its children: scenario setup before the
  first step (`world/setup.rs`), `Sketch` for trying building layouts during setup without refreshing the
  pathfinder and vision after each building, with `mark`/`rewind` (`world/sketch.rs`), the path queue (`world/paths.rs`), walking along waypoints (`world/movement/`,
  with the blocked-move line check `blocked_stop` in `blocked.rs`), and the checksum (`world/checksum/`, with
  its `Fnv1a` hasher in `fnv1a.rs`).
- Tests sit with the code they test: a `#[cfg(test)] mod tests` in the file, or a sibling `tests.rs` where a
  file's tests would double its length; shared fixtures are in `tests.rs` or `test_support.rs`
  (`world/tests.rs` also holds the tests of the step as a whole: lockstep, retuning). The determinism test is
  the folder `tests/determinism/` (`main.rs` the frozen runs, `scenario.rs` the scripted game,
  `coverage.rs` the proof that the script touches every rule).

## Client (`crates/game-client`) on Bevy
Bevy's ECS is a **client-side view** of the simulation. It never holds game state:
- The sim `World` lives in a Bevy resource. A fixed-tick system feeds it the queued `Command`s and calls `step`.
- Sync systems mirror sim units and buildings into render entities (spawned, moved, despawned by sim id), with
  positions interpolated between the previous and current tick.
- Input systems turn mouse and keyboard into `Command`s only.
- Sim events (shots, deaths) trigger effects and interface messages; sounds are still to come.

## Client modules today (`crates/game-client/src`)
- `lib.rs`: the modules below; those the game program and `game-editor` use are public; the game's own
  wiring is `pub(crate)` inside `app/`. Folders group by concern: `app/` (the app per mode, with computer
  players, debug tools, display, data reload, restart and screenshot staging), `args/`, `input/` (selection,
  orders, formation, groups, placement, game speed), `view/` (units, buildings, wrecks, combat effects, storms), `hud/`,
  `camera/`, `picking/`, `terrain/`, `models/`, `fog/`.
- `main.rs`: parses arguments and loads the data files before Bevy starts, builds the app, maps `AppExit` to the
  process exit code. `program.rs` holds what both programs' `main` share: the exit codes (64 bad usage, 65 bad
  data), loading the game data and a map file.
- `args/`: the game's CLI, parsed into a `Command::Run { mode, game }`. `Mode` (play, `--bench`,
  `--screenshot <path> [--frames <n>]`) carries a `View` (`--zoom`, `--center`, `--yaw`, `--terrain-lod`,
  `--debug-panel`), the one part both programs share; `Game` holds the game's own options (`--map`, `--seed`,
  `--no-fog`, `--no-ai`, `--no-storms`); `Staging` holds the twelve screenshot-only flags (`--pick`, `--select`, `--ghost`,
  `--ticks`, `--ai`, `--produce`, `--rally`, `--ping`, `--place`, `--spawn`, `--construct`, `--order`) and only
  `Mode::Screenshot` has one (`args/staging.rs`: the flags, their values and which needs which). Also
  `--save-map`, `--help`; exit 64 on bad usage. The value parsers (`args/values.rs`) are public for the editor's
  own parser (`game-editor/src/args.rs`).
- `app/staging.rs`: applies a screenshot's `Staging` to the starting world and the app (`stage`), checking every
  name and tile against the rules and the map; a `StagingError` names the flag and keeps its cause.
- `app/mod.rs`: builds the Bevy app per mode (play: winit window; screenshot: no window, `WinitPlugin` disabled,
  schedule runner); takes the starting world `main` built (`game_setup::start` or `start_on_map`) and logs its notes, inserts the `Sim`, spawns terrain, camera and
  a basic sun; R (new map) in play mode only.
- `sim.rs`: `Sim` resource holding the `game-core` `World` (read-only to everyone else) with its seed and a
  generation counter (`Sim::replace` starts over with a fresh world; views rebuild when the generation changes),
  `PendingCommands`, and the `FixedUpdate` system that calls `step` at 20 Hz of virtual time. In the map editor
  only, `Sim::show_edit` swaps in a fresh world on the edited map and bumps a `revision` counter, which the
  terrain watches as it watches ticks. `ground_steps` asks
  the sim for the ground height under a float point; `to_fx_vec`/`to_vec2` convert map points (input-side float →
  fixed, fixed → float for rendering).
- `app/scenario.rs`: the client's side of the starting setup (`game-setup`): `log_notes` logs what a setup noted
  (warnings for what a player went without); R (`restart_on_key`, `restart_on_new_map`) replaces the world with
  the next seed. `LOCAL_PLAYER` (player 0) lives in `sim.rs`; the `Roster` resource (`models/roster.rs`) maps unit
  kinds to models (by name) and players to team colours.
- `view/units.rs`: `UnitsPlugin` (M1-12): one model per sim unit (`UnitView { id, yaw }` on the model root), spawned,
  placed and despawned by unit id each frame. Drawn at `lerp(prev_pos, pos, Time<Fixed>::overstep_fraction)`, so
  motion is linear in time at any refresh rate (one tick behind the sim); height from the sim's ground, tilted with
  its slope; heading derived from the last tick's movement and eased in game time. Pure helpers (`interpolate`,
  `facing_yaw`, `turn_towards`, `ground_normal`) are tested, including a fixed-timestep run at several refresh rates.
- `input/mod.rs`: `InputPlugin` adds the plugins below and the `CursorMode` they share with the build panel: what a
  left click does (select, place, rally, attack-move), one at a time.
- `input/selection.rs`: `SelectionPlugin` (M1-13): `Selection` (unit ids, client-side) from left click
  (`Picker::pick`) and drag box (`Picker::box_select`), Shift toggles/adds, Alt is left to the camera;
  `move_orders` turns the selection into one move order per unit to its `formation` slot (a grid centred on
  the target with rows across the direction of travel, blocked slots moved to the nearest open grid points;
  queued orders lay it out from the end of each unit's route).
- `input/orders.rs`: `OrdersPlugin` (M2-12, M3-02): right click → `smart_orders` by what is under the cursor (enemy unit
  or building: armed units `Order::Attack`, the rest move there; own refinery: harvesters `Order::Unload`; ore:
  harvesters `Order::Harvest`, each on its own ore tile near the click; else move), units the order does not fit
  move instead; Shift queues. F arms an attack-move (`CursorMode::AttackMove`, in `CursorInputSet` so its left click
  does not select; `attack_move_orders`: formation slots, unarmed units move along); H gives `guard_orders`.
  Waypoint markers (`route`: unit, current order's point, queued orders' points) drawn with an `OrderGizmos` gizmo
  group over everything, for selected units with a queue or all selected while Shift is held; a fading marker on
  each click in the order's colour. `ShotOrders` (`--order`) right-clicks tiles in screenshot mode.
- `view/wrecks.rs`: `WrecksPlugin` (M3-03): explosions from the sim's destruction events (`SimEvents`, filled
  after each tick in `FixedUpdate`, emptied in `First`): fireballs, rising smoke and a short point light,
  a chain of them over a building's footprint; every look is a function of game-time age. One charred model
  per sim wreck (`models::spawn_wreck` keeps the unit's last heading and turret angle, taken from its
  `UnitView` when the event arrives; `models::spawn_ruin` is a building's slab and stump), smouldering for
  its first seconds and sinking into the ground in its last. `StartEvents` carries the events of
  `--ticks` into screenshot mode.
- `app/ai.rs`: `AiPlugin` (M3-05): `AiPlayers` (one `game_core::Ai` per player but the local one, from `ai.ron` at
  the level `--difficulty` names; play mode only, not with `--no-ai`) think in `FixedUpdate` before `step_world`
  and append to `PendingCommands`; R gives fresh AIs of the same level. Tests play whole games headless: the AI
  destroys a passive player's base on several seeds.
- `fog/`: `FogPlugin` (M3-04): the local player's fog of war. A two-channel texture (`FOG_TEXTURE`, one texel
  per tile: visible, explored), eased toward the sim's `Vision` each frame and uploaded when it changes; the
  terrain shader and `FoggedMaterial` (`StandardMaterial` extended with the same fog code, `fogged.wesl`; used by
  model and ore materials) darken explored ground out of sight and nearly black out unexplored ground, with
  soft edges (bilinear plus a 4-tap blur). Enemy units out of sight are hidden (so not pickable; `view/units.rs` does it, since the fog
  knows nothing of the views); buildings
  shown are the player's own and the remembered enemy ones (`known_buildings`); shells, flashes, explosions,
  wrecks, smoke, health bars and the minimap only show what is in sight. F2 or `--no-fog` turns it off.
- `view/storm.rs`: `StormPlugin` (M3-08): the sim's storm as a cloud of translucent dust puffs filling its
  radius, piled up toward the middle and circling it in game time; it follows the storm between ticks, grows
  as the storm forms and thins before it ends, and shows through the fog.
- `view/combat/`: `CombatViewPlugin` (M3-01; `shells.rs`, `bars.rs`): a glowing ball with a streak per sim
  projectile (interpolated between ticks in 3D at its sim height, M3-10), a fading fire puff at each
  `Event::ShellLanded`, and health bars (gizmos over everything, along the screen's horizontal) over damaged
  units and buildings and selected units. Turrets turn toward each unit's `aim` in `units.rs` (`UnitView::turret`).
- `input/groups.rs`: `GroupsPlugin` (M2-12): ten control groups (`ControlGroups`, client-side unit ids): Ctrl+number
  saves, Shift+number adds, number selects, a second press within 0.35 s moves the camera to the group.
  Rings on the ground under selected units (separate entities, so they do not count toward picking bounds) and a
  UI drag rectangle. `ShotSelect` (`--select`, screenshot mode) applies a fixed box. Pure logic tested.
- `view/buildings.rs`: `BuildingsPlugin` (M2-05): one model per sim building (`BuildingView { id }`), standing on the
  ground at the footprint's centre in its owner's colour; spawned and despawned by building id. Construction
  (M2-11, view only: the sim building is complete when placed): a building first seen in a running world gets
  `Construction { start }` and goes up over `CONSTRUCT_TICKS` sim ticks (scaffold, then the body rises), so it
  pauses and speeds with the game; buildings present when a world is first shown stand finished. Armed buildings
  (M3-16) get a `TurretYaw` on their root; `aim_building_turrets` turns it toward the sim building's `aim` (seen
  from `combat::muzzle`) at `TURRET_RATE`, while the local player sees the building. Walls (M3-17) are posts
  shown standing at once; `join_walls` gives each the `PartName::Join` stretches to known walls of its owner
  east and south (`WallJoins`), updated as walls come and go. `ShotConstruct`
  (`--place` + `--construct`) holds placed buildings at a fixed progress for screenshots.
- `input/placement.rs`: `PlacementPlugin` (M2-05): placing a building production made ready. The panel sets
  `CursorMode::Place`; a ghost box over the footprint under the cursor is green or red by `World::can_place`, left click
  issues `Command::PlaceBuilding`, right click or Esc stops placing (the building stays ready). Walls (M3-17):
  press and drag lays a straight line (`WallDrag`, `wall_line`), a ghost per tile judged as the sim will
  (`wall_ghosts`, from `World::check_wall_line`: earlier segments count as base, credits run out), and the release sends one `PlaceBuilding`
  per green segment; the mode stays on. Runs in `CursorInputSet` before selection and Esc-quits and consumes the
  buttons it uses. `ShotGhost` (`--ghost`, `--ghost wall,X,Y,X2,Y2` for a line) for screenshots.
- `hud/`: `HudPlugin` (M2-09), the heads-up interface. `top_bar.rs`: credits, a power meter (use against
  supply: green, amber past 80%, red and "LOW POWER: production N%" when short), game speed and game time.
  `minimap/`: bottom left, drawn on the CPU into an image (`canvas.rs`: the pixel buffer and its shapes;
  terrain shaded by height, rebuilt with the ore every second; buildings, units in team colours, selected units
  white, the storm's reach, pings and the camera's ground footprint at 15 Hz); left click/drag moves the camera (snaps), right click orders the selection there,
  Ctrl+click pings. `selection_panel.rs`: bottom centre, one unit's details (harvester load bar and job) or
  per-type buttons (click keeps that type, Shift+click drops it). `pings.rs`: Ctrl+click on the ground or G
  pings, Space jumps the camera to the latest; a pool of fading ground rings; `--ping` pins one for
  screenshots. `end_screen.rs` (M3-06): Victory, Defeat or Draw over the dimmed map once the game is
  decided for the local player (defeat shows at once, even while others fight on), with the game time and
  buttons for a new map (as R), keep watching (hides it until the next map) and quit; the game runs on
  behind it. Every panel is a `HudBlock`; `HudHover` says the cursor is over one. Panel input runs in
  `HudInputSet`/`HudPanelsSet` (after picking, before placement and selection); then `consume_clicks` clears the
  mouse presses while over the interface, and the camera ignores the wheel there. Shared colours in `style.rs`.
- `hud/build_panel/`: `BuildPanelPlugin` (M2-07), the HUD's build and production panel, bottom right: one
  section per producer (rebuilt when the producers or the base level change) with a button per item
  (`items.rs`: what is listed, names, notes, clicks; `status.rs`: queue state; `rally.rs`: rally points and
  flags): name, cost, queued count, progress (text and bar), "no credits", "low power", READY; an idle
  building shows its power. The yard lists only the upgrade to the next base level (#30). A locked item
  (`World::lock`) is greyed out with its reason ("needs base level 2", "needs a Refinery") and a left click
  on it does nothing. The top bar shows the base level. Left
  click queues (`Command::Queue`) or, on a ready building, starts placing; right click cancels
  (`Command::Cancel`); Rally, then a ground click, sets the rally point (`Command::SetRally`, right click on
  Rally clears it); flags mark rally points. Hover comes from Bevy's UI picking (`Hovered`). `--produce`
  and `--rally` set up production for screenshots (`game_setup::produce_orders`).
- `input/speed.rs`: `SpeedPlugin` (M1-14): P pauses, −/+ (and keypad) step through 0.5×–8× by scaling Bevy's virtual
  time, which feeds the fixed-timestep accumulator: more or fewer ticks per real second, same tick contents. The
  camera and the frame-time overlay use real time, so they keep working while paused.
- `app/display.rs`: window plugin per mode (borderless fullscreen or 1600×900 logical), F11 / Alt+Enter toggle, Esc.
- `camera/`: RTS camera. `rig.rs` is pure maths (glam only, unit tested): a `Rig` holds a target `Pose` (focus,
  distance, yaw) set by input or, later, a script (`set_target`, `snap`), and a current pose easing toward it
  (frame-rate independent); pitch follows distance; zoom keeps the point under the cursor; clamped to the map;
  the focus follows an area-averaged, eased terrain height. `ray.rs` is pure maths too: `Eye` (screen point ↔
  ray) and `Ground` (ray vs the sim height field: clip to the map box, march, bisect; `ground(world)`), so the
  camera's wheel zoom anchors on the terrain under the cursor without depending on picking. `mod.rs` holds the
  Bevy side: `MapView` component, `spawn`, `control` (input → target) and `apply` (ease, sample terrain via
  `terrain::ground_height`, write `Transform`). The wheel over the HUD never reaches `control`:
  `hud::consume_wheel` zeroes it first. `scale.rs` (M1-27): the render scale. The map camera draws the 3D
  scene into an image (`SceneImage`); the screen camera (`ScreenCamera`, a `Camera2d` with order 1, the
  default UI camera and egui's) shows it stretched over the screen (window or `OffscreenTarget`) under a
  full-screen UI node, with the HUD and egui on top at full resolution. `RenderScale::Auto` (the default)
  keeps the scene at full resolution up to `PIXEL_BUDGET` (1920×1200) pixels and at about that many on larger
  screens (68 % a side at 3440×1440); F12, the debug panel and `--render-scale` choose 100/85/70 %. `Screen`
  holds the screen's logical size: picking uses it, not the camera's viewport, so the cursor maps the same at
  any scale. Terrain detail follows the scene's pixels (the camera's viewport), as it should.
- `models/`: `ModelsPlugin`, low-poly models. `kit.rs` builds meshes from primitives (flat or soft normals, linear
  vertex colours, a faction-colour slot as a separate mesh; any affine placement via `Frame`, so mirrors are exact).
  `recipe.rs` (X-01) loads the unit models from `assets/data/models.ron` (client-only data, plain floats; the file
  documents its fields): a palette (`Rgb` or `Team(shade)`), shared pieces, and per unit type (matched by name) a
  selection ring radius, parts (`Body` first) made of kit shapes with `mirror` and `copies`, named mount points,
  and extras (shapes on a mount, shown only when asked for: later upgrades). The types also serialise, leaving
  defaults out, so the designer saves the file with `ron_edit::patch` (X-19). Replacing the `ModelRecipes`
  resource builds the library again (in `LibrarySet`, before units are drawn: the test fight's models). `ModelRecipes` checks the file at
  load (unknown colours, pieces or mounts, bad sizes, unknown fields) and builds a `Blueprint` per recipe;
  `ModelKind` is a recipe's index; `roster.rs` the `Roster` (unit type → model, player → `TeamColour`).
  `structures/` the building models (a module per design), still in code, one `Design` per type picked by its rules flags (wall,
  refinery, weapon) or name (parts `Foundation`, `Body`,
  `Scaffold`, and `Turret` for the gun turret, which goes on last while it is built; `spawn_building`,
  `construction_pose`, `set_construction`). `parts.rs` uploads a blueprint's meshes (`assemble`) and spawns its parts
  in a `Skin` (materials and render layers; generic, so the designer's preview uses it too). `mod.rs` turns blueprints into a `ModelLibrary` of shared meshes and
  per-faction materials; `spawn_model` (`spawn_model_with` for extras) builds the entity hierarchy, extras as extra
  meshes under their part; `aim_turrets` applies `TurretYaw`. A glTF loader can later fill the same blueprints.
- `picking/`: `PickingPlugin`. `bounds.rs` is pure maths (glam only, tested): unit boxes (`Bounds`),
  `nearest_unit`, `box_select`; rays and the ground come from `camera`. `mod.rs`:
  `Picker` system param (`pick`, `box_select`), the `Pointer` resource updated each frame after `camera::apply` (in
  `PickingSet`, which input systems run after), an
  F4 debug marker, and `ShotPick` (`--pick`, screenshot mode) that marks and logs a pick.
- `terrain/`: `TerrainPlugin`. `surface.rs` computes heights and blend weights on a grid of 4 vertices per tile
  side (0.9 units per plateau level): vertices touching a walkable tile lie exactly on the sim's ground; the rest
  (cliff tiles) take the Gaussian-blurred ground pushed through a terrace curve, and mountain interiors get noise
  peaks. Every step is local (`INFLUENCE` tiles), so `Surface::update` recomputes a region with the same result
  as a full build. The grid extends 32 tiles beyond the map, repeating the edge tiles. `mesh.rs` builds 32×32-tile
  chunk meshes with crease-angle normals (weights in vertex colour, ramp weight in UV) at three levels of detail
  (4, 2 and 1 cells per tile side, each sampling the same surface), with skirts on inner chunk edges that hide
  cracks between levels, and measures each level's error against the full surface (height, and blend weight
  times a tile). `lod.rs` picks a chunk's level each frame from its distance to the camera: the coarsest whose
  error stays under 1 px on screen, but at least level 1 once full-detail cells shrink below 3 px; hysteresis
  stops flicker. Chunk entities swap mesh handles, so shadow passes use the same level. `material.rs` +
  `terrain.wesl`: `ExtendedMaterial<StandardMaterial, _>` whose fragment shader blends code-made texture layers
  (2D array with mipmaps) and maps cliffs triplanar; outside the map it dims. `ore.rs`: crystal clusters per chunk,
  1–3 per tile by ore amount, with a near mesh and a far one (one plain crystal per cluster, no shadow) used
  where a tile is under 16 px on screen. Each tick the plugin diffs the map layers against what it meshed and rebuilds only
  the chunks a change reaches (all levels); a new world (`Sim::generation`) despawns everything and meshes it from
  scratch. `TerrainStats` (triangles drawn) feeds the F3 overlay.
- `app/debug/perf.rs`: the debug overlay (F3; M1-15): FPS and frame times, tick, game speed, seed, checksum, selection count,
  terrain and ore triangles, window size and the `diag.rs` toggles.
- `app/debug/diag.rs`: debug keys F5–F10 that switch shadows, ore crystals, SMAA, the terrain level, soft shadow filtering
  and the terrain shader's fine detail while the game runs,
  shown in the F3 overlay with the window's pixel size, to measure what costs frame time.
- `app/debug/panel.rs`: `DebugPanelPlugin` (M4-01) adds egui (`bevy_egui`, attached to the screen camera of
  `camera/scale.rs` rather than the first camera, so it is never drawn at the render scale; screenshots show it) and the F1 debug panel (`--debug-panel` starts it open): the `diag.rs`
  settings, including those only `--bench` reached before, the fog, the terrain level and the sim's tick, speed,
  seed and checksum. bevy_egui's input absorbing is on: while egui wants the pointer or keyboard, Bevy's button
  state and input messages are cleared for the frame, so game input systems need no egui checks. Play and
  screenshot modes add it (not `--bench`); the editor's panels (M4-06 on) are further egui windows.
- `app/reload.rs`: `ReloadPlugin` (M4-02, play mode only): hot reload of `units.ron`, `buildings.ron`,
  `weapons.ron` and `ai.ron`. Polls the files' modification times twice a second (no file-watcher crate); on a
  change loads the rules again and, if they differ and pass `Rules::check_change`, sends them as
  `Command::SetRules` (first command of the next tick); `ai.ron` goes to every `AiPlayers` AI
  (`AiPlayers::set_levels`, each at the level it plays). A small egui notice under the top bar says what was
  reloaded, or why a file was not (parse error, or a change a running game cannot take). `models.ron` is not reloaded. Single-player only for
  now: in multiplayer the AI config would have to reach every peer too.
- `app/debug/bench.rs`: `--bench` runs the game in a window with vsync off (with `--size WxH`, drawn instead into an offscreen image of that size, the `OffscreenTarget` screenshots use, to measure a screen the machine lacks), steps through the same settings on its own, records frame times and per-pass GPU times (Bevy's `RenderDiagnosticsPlugin`, timestamp
  queries), prints one table and exits.
- `terrain/noise.rs`: float value noise and fBm (optionally tileable) for client visuals only.
- `screenshot.rs`: renders into an offscreen 1600×900 image, waits until the render world has no pipelines
  compiling, then `--frames` more frames, captures with Bevy's `Screenshot`, writes an opaque PNG and exits
  (code 1 with a message on failure or after a 300 s timeout). Works without a display server.

## Starting setup (`crates/game-setup`)
Engine-free: depends on `game-core` and `game-data` only, and follows `game-core`'s determinism rules (no floats,
no randomness but the seeds given, no hash-map iteration), since every machine of a game builds its starting
world here. Entry points take `&Rules`, return `Started { world, notes }` and typed errors (`StartError`,
`ProduceError`), and do not log: `Note`s say what is worth telling (a paved base, a reordered setup, a player
without a yard site) and the program logs them.
- `lib.rs`: the constants of the setup (`PLAYERS`, `START_BUILDING`, `GROUP`, …), `Started` and the re-exports;
  `note.rs` (`Note`), `error.rs` (`StartError`), `orders.rs` (`produce_orders`, `ProduceError`).
- `generated.rs` (`start`, `start_with`, `start_map`, `next_seed`): the starting setup until missions exist: map and simulation from one seed; two players, each
  with a construction yard on its own half of the map, at least 6 tiles from the centre line (rock sites are
  scored by the drive to ore on the player's side of the centre line plus one sand step of cost per tile from
  the site nearest a point 10 tiles west or east of the centre), a refinery beside it (the allowed site closest
  to that ore by drive),
  1000 credits (`World::set_credits`) and six units (tanks, harvesters) on the open tiles around the yard that
  can drive to the refinery (`World::spawn_building`, `World::spawn_unit` before the first step). The best 24
  yard sites are tried on a `Sketch` of the world (below); a trial counts if the refinery fits and every base still touches
  the walkable region richest in ore (buildings can wall in a ramp or a neck). Of those, the kept one has room
  for one of each building the yard makes (`room`), then gives every base ore of its own (each player's
  nearest ore field by path nearer its refinery than any enemy's, `without_own_ore`), then the most room (up to
  a proper base: 4 of each, walls aside, each with a free tile around it, where the AI's `find_site` puts them),
  then the best score. Until a trial has both room for one of each and ore of its own, the search goes on (up to
  240 sites, guided by `Plan::guess_own`); if a player still lacks ore of its own, setup starts over with that
  player placed last. A base still short of room for a proper base gets rock grown around its yard (`pave_cramped_bases`:
  flat sand and dunes at least 3 tiles from ore become rock in a circle widened until it fits, at most 16 tiles)
  and the setup runs again on that map (up to 3 rounds, fewer once a round paves nothing new); about a third of
  starts are paved. Setup takes about 0.1 to 0.3 s up to 256 × 256 and 0.5 to 1 s at 512 × 512
  (`cargo run --release -p game-setup --example setup_time -- 512` times it and prints each start's checksum,
  so a change can show it keeps every start as it was).
  `--example tick_time` times simulation ticks with armies of 50 to 500 units a side and in a game between
  computer players, and prints each run's final checksum, so a change can show it only changed the speed.
  `--example ai_match` plays one AI against another on many starts with the sides swapped: a level of `ai.ron` or
  a file with one level's settings (by default hard against `examples/plain_ai.ron`, the AI's plain behaviour
  before #86): run it after changing the AI.
  `--example research_soak` plays AI against AI on many starts with one side upgraded (emulated in data: copies
  of the factory and turret make upgraded copies of the units) and prints how often it wins; how the first
  research shortlist was chosen (#28, PLAN.md's Research section).
  **Keeping it fast (M4-12, #13):** no trial does work over the whole map. Trial buildings go up on one
  `game_core::Sketch` (a world copy whose buildings skip the pathfinder and vision refresh, rewound with
  `mark`/`rewind` after each trial and each `room`); drives to ore are `Survey` searches
  (`game_core::map::mapgen::drives::Drives`) that stop at the nearest ore, relying on drive costs being the same
  both ways; refinery sites are sought only within build distance of the base (`sites_near_base`); whether
  a base walls the richest ore off is asked of `OreRegions`, the regions from before the trial, unless the
  new buildings may split one (then the whole map is labelled again). Each of these gives exactly what the
  whole-map version gave: starts are bit for bit as before.
  R moves on to the next seed of a fixed SplitMix64 sequence (`next_seed`).
  `--seed` picks the first seed (`START_SEED`, 0, by default).
- `on_map.rs` (`start_on_map`, `editor_world`): on a map file (`--map`) none of
  the site search runs: the placed buildings in order, then credits and each player's placed units. On a map of
  `StartBases::Standard` (#64: files before version 4, generated maps) each played start first gets its
  standard base as pieces (`bases.rs`); a yard or refinery of it that does not fit is an error naming the player
  and start. `start_map` is what `--save-map` writes: the map a seed sets up on
  (paved, without buildings) with each yard's centre as the start, so the same bases come back when it is played.
- `siting/`: the generated-map base search above. `mod.rs` sets up the players in turn (`set_up_players`);
  `base.rs` picks a yard's and refinery's sites (`place_base`: its `Plan` scores the sites and builds and ranks
  the trials by `Rank`; `place_refinery`); `ore.rs` the ore measures (`Survey` for the trials,
  `field_drives`, `without_own_ore`, `home_tile`); `reach.rs` whether bases reach the richest ore
  (`reaches_ore`, `OreRegions`); `room.rs` the room to grow (`room`, `room_on`, `full_room`); `group.rs` the
  starting units (`spawn_group`); `tiles.rs` footprints, rings, sites and distances.
- `test_support.rs` (tests only): helpers the tests share (shipped rules, rock maps, the own-ore check).
- `paving.rs`: rock grown around a cramped yard, `pave_cramped_bases` for a generated map and `room_to_build`
  for the editor's Start tool (one start of a map file, room measured as the checks measure it).
- `bases.rs` (#64): the standard base on chosen starts of a map file: `build_start_bases` (every yard centred
  on its start, the placed buildings, a refinery beside each yard toward its own ore unless one is placed),
  `add_standard_bases` (those plus the starting group, as placed pieces in the order a game puts them up, so the
  map plays bit for bit as the standard bases did), `standard_bases` (public: the editor turns a map's standard
  bases into pieces, and gives a new start its base) and `placed_bases` (a map as a game plays it).
- `pieces.rs`: `check_placed_unit` / `check_placed_building` (whether a piece a map places can be) and placing it.
- `blank.rs`: `new_map`, a blank playable map (the editor's New, and tests).
- `check.rs` (M4-10): the map checks, on the start setup's own code: standard bases become pieces as
  `start_on_map` adds them (`placed_bases`), every placed building goes up, then per start whether its standard
  base is whole, whether it has buildings at all (`NoBuildings`, a warning), `room` against `full_room`, own ore
  (`field_drives`, `without_own_ore`), and whether it stands on the main ground (the largest `Pathfinder`
  region; every other region is reported closed). `MapCheck::plays` says whether a game can start on the map.

## Editor program (`crates/game-editor`)
The game and the editor are two programs (split 2026-12-09). `game-client` is a library (`src/lib.rs`: every
module above) plus the game program (`src/main.rs`); `game-editor` is a program on top of that library holding
the map editor and the unit designer, so the game carries no editor code. `game-editor`'s
arguments are its own (`args.rs`: a map file, `--seed`, `--windowed`, `--screenshot`/`--frames`, `--zoom`,
`--center`, `--pick`, `--designer`, `--fight`), parsed with the client's value parsers into the client's `Mode`
and `View`. `cargo build --release` builds both into `target/release`.
- `main.rs`: loads the rules and model recipes, then `run_editor` (map file or generated map) and `build_editor`.
- `editor/`: the map editor (M4-06), `game-editor [file]` (or the map generated from `--seed`); `build_editor`
  (in `main.rs`) builds it in play or screenshot mode with the shared `base` (window, debug tools, egui) and `scene` (sim,
  terrain, camera, sun, picking, fog) but none of the game's plugins. `edit/` (no Bevy, tested): `Doc`, the
  `MapData` being edited, changed only by `Op`s (`op.rs`) turned into invertible `Change`s (undo/redo, strokes as one step,
  dirty since save); `new_map` (`game_setup::blank`); `check` (would the file load). `mod.rs`: the `Editor` resource and plugin; `panel.rs`: the egui side panel;
  `actions.rs`: keys and buttons queue `Action`s that `perform` runs; `files.rs`: the map files (Open's list,
  labels, Save); `view.rs`: `show_doc` puts an unstepped `World` on the edited map
  into the `Sim` (`Sim::show_edit` bumps `Sim::revision`, so the terrain re-meshes only changed chunks; a new
  size goes through `Sim::replace` and gets a new camera); start rings drawn with gizmos. Play this map saves to
  a scratch file and runs the game program (`game-client` beside `game-editor`) as a child process (`--map`), the editor staying open
  (`play.rs`, `PlayError`; a refused save is a `MapSaveError`).
  `tools/` (M4-07; a module per tool, `brush.rs`, `height.rs`, `ramp.rs`, `start.rs` and `place.rs`, with `draw.rs`
  for what is drawn under the cursor and `input.rs` for the mouse and key systems): the toolbox at the top of the panel (sand, dunes, rock, mountain, ore, clear ore; keys 1 to
  6; brush size `[`/`]`; ore amount). `Brush` gives the round patch a brush covers and `swept` the tiles of a drag
  (a line of patches, so fast drags leave no gaps); `stroke` turns one frame of the left button and the picked
  tile (`Pointer`, after `PickingSet`) into `Op`s inside one `Doc` stroke. `draw_brush` outlines the patch on
  the sim's ground in its own gizmo group drawn over everything (`--pick` places it in a screenshot).
  M4-09 adds Height (key 7: left drag raises a level, right drag lowers, Shift+drag flattens to the level where
  the stroke began; each tile once per stroke, the `Stroke` remembers which) and Ramp (key 8: `ramp_at` picks the
  ramp down the cliff under the cursor, `draw_brush` shows it green or red, a click places it, a right click
  removes the ramp under the cursor). Heights are edited as `Op::Levels` and `Op::Ramps` on the document's
  `Relief`; after every change the document derives the corners the change can reach
  (`Relief::write_corners_at`), and a level edit that breaks a ramp takes the ramp away in the same undo step.
  M4-10 adds Start (key 9: a click places a start, up to 4, on sand too (#60): `start_spot` moves it in from
  the map's edge and lays a rock pad under the yard, refusing only a ramp or slope, a building, units or
  another start's yard; then `game_setup::room_to_build` lays the rock its base needs, so the checks pass, and
  `game_setup::standard_bases` gives it its yard, refinery and starting group as placed pieces (#64); all
  one undo step. A drag that begins on a start moves it with every piece of its player, onto flat rock only
  (`start_fits`) and where every moved piece fits (`pieces_moved`), one undo step; a right click removes it).
  The edited map always has `StartBases::Placed`: `Editor::new` and `Editor::replace_map` (New, Open, the
  generator) turn standard bases into pieces, so the Place tool moves, removes and replaces a start's yard,
  refinery and units like any piece. `checks.rs`: the live checks, run
  again on a background task (`AsyncComputeTaskPool`) once the map has changed and no stroke is open (a
  512-tile map takes ~0.3 s), listed under Checks in the panel per start, and drawn on the map: closed areas
  outlined red, a ring around a start with a problem
  (red: stops play, orange: a warning).
  `generator.rs` (M4-03): the Generator section of the panel, sliders for `MapGenParams` (size 48 to 512,
  `NEW_MAX_SIDE`; rock, mountain, dune and ore shares, seed with Next). Two stages, because the terrain alone
  takes milliseconds (12 ms at 128 tiles) and the start setup longer (0.2 s up to 256, up to 1 s at 512):
  while a slider is dragged `Action::Preview` makes the terrain without starts, letting
  go (or a click, Generate) `Action::Generate` makes the full map (`game_setup::start_map_with`). One job at a
  time on the `AsyncComputeTaskPool`; a newer job replaces a waiting one and a running full setup. Every map
  of one drag joins one `Doc` stroke, where repeated `Op::Replace`s merge into one step (first map to last).
  A refused job is a `GenerateError` (`generate_error.rs`: `BadSettings`, or the setup's `StartError`).
  Any other action or a paint stroke cancels the generator; the checks wait while it is busy.
  M4-11 adds Place (key 0: the building or unit type and player picked in the panel; a click puts a building
  centred on the cursor or a unit on the tile where it fits, `piece_fits` on the game's own placement rules; a drag
  that begins on a placed piece moves it; a right click removes it; `Op::Buildings`, `Op::Units`, and
  `Op::RemoveStart` takes a start's pieces with it and renumbers the later players). The editor's world is
  `game_setup::editor_world`: every placed piece that fits, drawn by the game's
  `BuildingsPlugin` and `UnitsPlugin` (added to the editor app with the `Roster`); `Sim::show_edit` bumps
  `Sim::pieces` when the buildings or units differ, and those views draw everything again then (an edited world
  numbers them afresh). The checks report each placed piece the game would refuse as a problem of its player's
  start. The side panel scrolls. Why a start or piece does not fit is a `StartSpotError` or `PieceError`
  (`fit_error.rs`), shown in the status line.

- `designer/` (X-17): the unit designer, the program's second view (`EditorView`: a switch at the top right,
  `--designer` starts in it; the map editor's input and panel systems run only in the Map view). `doc/` (no
  Bevy; `mod.rs` loads, checks and saves, `entries.rs` adds and removes, `references.rs` keeps references whole): `DataDoc`, the three rule files as their `game_data` serde types plus their text; `check` is the game's
  own conversion (`to_rules`, then `ai.ron` against it), `save` patches the changed files (`ron_edit::patch`)
  and is refused while the check fails. Its errors (`doc/error.rs`): `LoadError`, `CheckError` (whose message
  names entries in backticks, which `DataDoc::entry_in` uses to select the entry), `SaveError`, and `EditError`
  for a refused delete or rename. `panel.rs`: egui lists per table (units, buildings, weapons, armours), a
  form per entry (`entry_forms.rs`, on the `Form` rows of `form.rs`), the global values, Save/Revert and the check's message. A running game takes saved values
  through hot reload (M4-02). `DataDoc` also holds `ai.ron` (X-18: renames carry into its build order) and
  `models.ron` (X-19: a unit's model is renamed, copied and deleted with it; the check includes the recipes).
  `preview.rs`: the Units tab's turntable, a camera of its own on render layer 7 rendering the selected unit's
  model (built with the kit from the recipe as edited, on a plate with its selection ring) into an image egui
  shows; rebuilt when the recipe, palette, team colour or shown extras change, kept while the recipe is invalid;
  the camera is spawned on the first frame and is off while hidden.
  `model_form/` (`shape.rs`: one shape's form; `fields.rs`: the small fields): the form beside it (ring, parts, mounts, each shape's form, place, turn, size, paint,
  shading, mirror and copies; add, duplicate and remove shapes; extras; the shared palette), numbers rounded to
  thousandths.
  The test fight (X-20) is the program's third view (`EditorView::Fight`, shown in the switch only while it
  runs; `--fight` starts in one). `fight/` (no Bevy; `counters.rs`, tests only: the shipped roster's roles, X-02): `Fight::new` builds a flat 40×28 arena world under the
  designer's current rules (saved or not) with N units a side, nudged by the seed; `orders` gives each step's
  commands from the world alone (every second, each side's idle armed units attack-move to the enemy nearest
  their middle), so the live view and a run at once give the same fight; `score`/`end` count units, health
  left and damage dealt, and end it when a side is gone, no one left is armed, or after three minutes.
  `fight_view.rs`: the fight goes into the editor's own `Sim` (`Sim::replace`; the editor's `show_doc` stands
  aside in that view and puts the map back as a new world afterwards, `Editor::sim_taken`), with the fight's
  `ModelRecipes` and `Roster` (the map's are put aside and restored); a `FixedUpdate` system steps it at 20
  ticks/s (`Sim::step`), virtual time sped up to 1×–16× or paused; the editor app also has the game's
  `CombatViewPlugin` and `WrecksPlugin`, fed through `SimEvents`. A window shows the sides' counts, the
  verdict, Result now (runs the rest at once), Again, Next seed and Back.

## Game loop (client)
```
every frame:
  read input → push Commands into the pending queue (stamped for a future tick)
  accumulator += frame_time × game_speed
  while accumulator ≥ 1/20 s:  world.step(pending for this tick)   (capped steps per frame)
  alpha = accumulator / tick_length
  render with positions interpolated prev → current by alpha   (smooth at any refresh rate)
```
- **Game speed** (pause, 0.5×–8×) only changes the number of ticks run per second.
- **Replays** = seed + map + list of (tick, command).
- **Save games** = a serialized `World` snapshot, plus the replay log for verification.

## Determinism rules
These are summarised in CLAUDE.md and enforced by tests:
- Fixed-point `Fx` (i32, 16.16) and `FxVec`; integer square root; trigonometry via lookup tables.
- One seeded PCG32 `Rng` inside the world.
- Entities in `Vec`s sorted by id; no hash-map iteration; no threads inside `step`.
- A test runs two worlds with the same seed and command script and asserts identical checksums every tick.
- Enforced by the compiler where possible: `game-core` is `#![no_std]` (only `core` + `alloc`, so no clocks,
  threads, I/O or hash maps exist), its `clippy.toml` disallows `f32`/`f64`, and `clippy::float_arithmetic` is denied.

## Multiplayer model (later)
- **Lockstep with input delay:** commands issued at tick T execute at T+N (N ≈ 3–6 ticks, 150–300 ms),
  which hides network latency.
- Each tick, peers exchange their command batches (empty batches too) and a checksum every K ticks.
- **Transport:** UDP (via `quinn`/QUIC or a lightweight reliable-UDP layer) for desktop; WebRTC (`matchbox`)
  if a web build happens. A small relay or lobby server for NAT traversal.
- **On desync:** log both states for diffing (debug builds dump the full world).

## Campaign and missions
- **Mission file** (RON): map reference, players and factions, starting units and buildings, credits, tech level,
  objectives, triggers.
- **Triggers:** data-driven `when <condition> do <actions>`. For example: tick ≥ X, area entered, building destroyed,
  credits ≥ X → spawn wave, show message, reveal area, win/lose, set flag.
  If data triggers become too limiting: embed **Rhai** with `no_float` (keeps scripts deterministic).
- **Campaign file:** territory map, mission graph (choices → next mission), carried-over state (tech level, score).
- **Briefings:** client-side (illustrated stills with pan and zoom, narration, text, the mission map with
  objectives marked).

## Cutscenes
All cutscenes run **in the game engine**, using the same terrain, models, lighting and effects as play.
No pre-rendered video, so they always match the game's look and can be changed by editing text files.

**Three kinds:**
| Kind | When | Simulation |
|---|---|---|
| **Cinematic** | Intro, between missions, campaign ending | None. A client-only scene: a map (or part of one), actors, lights. Floats are fine |
| **In-mission scene** | Fired by a mission trigger: reinforcements arrive, a base is revealed, an enemy boss appears | The sim pauses (or keeps running with player control locked). Anything that changes gameplay goes through trigger actions inside `step`, so every player sees the same result |
| **Short camera moment** | Brief "look here" without taking control away for long: camera flies to an event and back | Sim keeps running; client only |

**Timeline file** (`assets/cutscenes/*.ron`): tracks of timed keyframes.
- **Camera:** spline paths with position and look-at keys, ease in/out, follow an actor, shake, field of view.
- **Actors:** spawn a model (unit, building or prop), move along a path, turn, aim turrets, fire, explode, despawn.
  In-mission scenes can also point at real sim units by id.
- **Effects and lighting:** particle bursts, decals, time of day and sun angle, fog, colour grade.
- **Sound:** music cues, sound effects, voice lines.
- **Text and framing:** subtitles with speaker name and portrait, title cards, letterbox bars, fades.
- **Control:** wait for time or for a sim event; skip (Esc or click; in-mission skip jumps to the scene's end
  state); replay seen cutscenes from the menu.

**Characters:** shown as portraits in dialogue boxes (images made for the project or by AI tools, chosen in M8).
Rigged and animated human figures are out of scope at first; vehicles, buildings, effects and camera work carry
the scenes.

**Verification without watching:** `--cutscene <file>` plays a timeline, `--screenshot-at <t>` saves frames at given
times, and `--record <dir>` writes a frame sequence that ffmpeg can turn into a video for the owner to review.

**Determinism:** cinematics never touch the sim. In-mission scenes are started and ended by sim trigger actions
(`StartCutscene`, `EndCutscene`), which are recorded in replays, so all players agree when control is locked. The
camera, actors that exist only for show, effects and text are client-only.

## Pathfinding
Today (`game-core`):
- `units/path/`: A* on the tile grid, 8 directions without cutting corners (the same rule movement uses), integer
  costs: tile weights 2 (sand, rock), 3 (dunes), +1 per slope step (ramps), step cost `70 or 99 × (w_from +
  w_to)`; octile heuristic, so paths are optimal. Cliffs are impassable tiles, so plateaus are reached only by
  ramps. Binary heap ordered by f, then larger g, then tile index; generation-stamped per-tile buffers reused
  between searches. Regions (4-connected) are labelled once per map: an unreachable goal is redirected to the
  nearest reachable tile (ring scan within 20 tiles; else the explored tile nearest the goal). `smooth`
  string-pulls the tile path into waypoints using the movement's own line check.
- `World` (time slicing, `world/paths.rs`): a FIFO path queue of unit ids; each tick serves it with `PATH_NODES_PER_TICK` (4096)
  node pops, pausing and resuming a search across ticks. A paused search is a pure function of map, start,
  goal and pops so far, which the checksum hashes. Units wait in place for their path; most paths finish in the
  tick they are ordered. A unit whose leg gets blocked (pushed off its line) requests a new path.
- Buildings (`base/building/`) block their footprint tiles on the map. Placing one calls `Pathfinder::refresh`
  (weights and regions recomputed, the search in progress restarted); units whose path now crosses it are
  blocked at its edge and re-path, and a target on a footprint counts as unreachable. Walls (M3-17,
  `BuildingType::wall`) are 1×1 buildings never queued: `PlaceBuilding` places one at once if the owner has a
  building that makes it (`Rules::walls_from`; `Rules::made_at` leaves walls out) and pays its cost then. Walls
  count toward the build distance of walls only, keep no player in the game, and armed units pick them last.
- `base/economy/` (M2-06): credits per player and the harvester loop (`mod.rs`: jobs and threats;
  `search.rs`: the ore and dock searches; `harvesters/`: the loop run on the world), run per harvester in id order before paths
  are served each tick: gather on ore (`per_tick` share of a per-second rate, no rounding drift) → full, drive
  to the nearest dock tile beside an own refinery → unload into credits (one per ore unit) → back to the nearest
  ore; rest 2 s when there is nothing to do; a player's move order takes it out of the loop until it stops.
- Orders (`command/`, `World::run_orders`, M2-12): `Command::Order` gives units an `Order` at once or queued
  (`queue`); a unit carries `order` (current player order) and `queue` (next first), both in the checksum. Each
  tick after commands, units whose order is done (a move: stopped; an unload: no longer returning to or
  unloading at that refinery) start the next queued order that can still start. `Harvest` (harvesters only) hands
  the harvester to its loop heading for that ore tile and ends the queue; `Unload` sends it to that refinery
  (docks of that one only) and continues the queue afterwards.
  "Nearest" is by path cost: a bounded Dijkstra flood with the pathfinder's step costs (ore: up to 65 536
  tiles; docks: only if one is in the harvester's region). Other harvesters' ore tiles count as claimed, so a
  group spreads over a field. Harvester stats (`HarvesterStats`) and the refinery flag come from the data files.
  Threats (M3-12): `World::threats` (in the checksum) remembers per player where its harvesters met an armed
  enemy: a circle of the enemy's weapon range plus `threat_margin` around the shooter of a shell that hit a
  harvester (`Projectile::from`), or around an armed enemy (a unit, or an armed building around its muzzle) the
  player sees covering a harvester that is gathering or returning;
  forgotten `threat_ticks` after last noted (both from `weapons.ron`). The ore search skips ore in or reachable
  only through a threat (one tile of clearance; inside a threat it starts in, a search steps only outward); a
  gathering harvester in a threat noted this tick or the last heads for a refinery, and a returning one whose
  way leads deeper into one plans its way home again. While a player has threats on record, its harvesters drive the search's own route
  (`path::corners`, no shortcuts) to ore and to refineries instead of the pathfinder's, which might cross one.
- `base/production/` (M2-07): every building carries a `Production` (queue of `Item`s, progress, credits spent,
  rally point); unit and building types with a `Recipe` (`made_at` building kind, cost, ticks; from the data
  files' `build` blocks) are made there. Each tick, after commands and before the economy, producers in id
  order advance their first item by one tick if the owner can pay that tick's share (`due`: the cost spread
  evenly, adding up exactly), so money shortfalls pause production and cancels refund what was paid. A
  finished unit rolls out on the free passable tile around the footprint nearest the rally point (or the
  middle of the south side) and drives to the rally point unless it is a harvester; with no room it waits. A
  finished building is ready and holds up its queue until `PlaceBuilding` takes it (lowest producer id first);
  placement during play needs one. At most `QUEUE_LIMIT` (5) items per queue.
- `base/power.rs` (M2-08): each building type supplies (positive `power`) or uses (negative) power while it
  stands; `World::power(player)` sums it from the buildings, so it is derived, not stored. A player who uses
  more than they supply produces at the supplied share, floored at the rules' `low_power_min_speed` percent:
  their producers advance only on ticks where `⌊(t+1)·n/d⌋ > ⌊t·n/d⌋` (the world tick), evenly spread and
  with no extra state; each advance costs as at full power, so items cost the same and take longer.
- Rule changes in a running game (M4-02): `Command::SetRules` replaces `World`'s rules at the start of a step
  if `Rules::check_change` passes: valid rules with the same unit and building types in the same order
  (weapons and armours may be appended), and per type the same footprint, harvester-ness, armed-ness,
  refinery and wall roles, and recipe `made_at`. Units take their type's new speed, units and buildings keep
  their share of full health (rounded up), harvesters' loads are cut to a smaller hold; the rules hash and the
  sighting tables are rebuilt. Everything else reads the rules when used, so it follows at once.
- `units/combat/` (M3-01, M3-02): units and buildings have `health` (from their type) and an armour type; weapon
  types (damage, range, reload ticks, projectile speed, percent against each armour type) and armour names
  come from `weapons.ron`. Each tick after the economy, armed units in id order settle their `aim` by their
  order (`Attack`: the target, chased; `AttackMove`/`Guard`: the nearest enemy within range plus
  `chase_range` of the unit or the guarded point, chased, then back on the way or to the post; anything else:
  the nearest enemy in range, without changing course), then fire when it is in range and `cooldown` is 0,
  launching a `Projectile` (sorted by id, in the checksum). After movement, projectiles fly (M3-10, below) and
  hit on arrival (`damage_to` its armour); then units and buildings at 0 health are removed
  (`destruction.rs`). An `Attack` ends when
  its target is gone, an `AttackMove` when the unit stops with no aim, a `Guard` when an order is queued
  after it. Only armed units take these orders; harvesters are never armed. Armed buildings (M3-16:
  `BuildingType::weapon`, the gun turret) fight after the units, in id order, like units without orders: from
  `muzzle` (the footprint's middle), keep their `Building::aim` while it is an enemy in sight and range, else take
  the nearest (units first), and fire when `Building::cooldown` is 0 (both in the checksum); while their owner is
  short of power they have no aim and hold fire.
  Finding the nearest enemy (`search.rs`, #36) looks units up in a `TargetGrid` (`units/unit_grid.rs`, 8-tile
  buckets), filed once a tick before combat, when no unit moves; buildings are scanned. Scanning every unit took
  13 ms a tick with 1000 idle units, the grid under 1 ms.
  Shells in fixed-point 3D (M3-10): a `Projectile` has a height in height steps beside its map position. It
  leaves `MUZZLE_LIFT` (1.75 steps, the fog-of-war eye) over the shooter's ground and flies at `HIT_LIFT` (1 step)
  over a unit or `BUILDING_HIT_LIFT` (4 steps, a level) over a building's nearest point. A weapon's `Flight`
  (`weapons.ron`: no `arc` block is `Direct`) sets its `Course`: `Guided` re-aims every tick and flies the
  straight line from where it is; `Arc(ArcPath)` is fixed at launch (`ceil(length / speed)` ticks, even steps over
  the ground, a parabola `rise × length` over the straight line at its middle) and lands on the target's point
  at launch, hitting only if the target is then within `hit_radius`. Each tick's stretch is sampled every
  `SAMPLE` (¼ tile) against `Map::height_at`; a shell below the ground there lands at that sample without
  effect. Every landing records `Event::ShellLanded`. Shooters need a clear line (the same check from muzzle to
  target along the straight line, or tick by tick along the arc a lobbed shell would fly, `ArcPath::caught`): units without a chasing order and armed buildings take only targets they have one to;
  chasers count a target without one as out of range and drive to the nearest firing spot
  (`World::firing_spot`: a tile in their region within range less half a tile, with a clear line), else at the
  target, planning again once their goal stops being one.
  High ground (M3-09, `high_ground.rs`; the numbers are `Rules::high_ground`, a `HighGround` from
  `weapons.ron`'s `high_ground_sight`/`high_ground_range`): a shooter's range (and its chase reach) grows by
  `HighGround::range` per plateau level (`Map::level_at`: a tile's lowest corner in whole levels) it stands above
  its target, for at most `MAX_LEVEL` levels; level or uphill it is the weapon's own. No one fires blind uphill: at
  a target on a higher level than the shooter's tile, only while its player sees it (`World::may_fire_at`, part of
  being in reach and of a firing spot), so an `Attack` followed out of sight up a plateau closes in instead.
- `destruction.rs` (M3-03): at the end of each step, wrecks whose time is up are cleared, then units and then
  buildings at 0 health are removed in id order (a building's tiles are unblocked, the pathfinder refreshed).
  Each leaves a `Wreck` (sorted by id, in the checksum: what it was, owner, position, expiry tick) lasting the
  rules' `wreck_ticks` (units) or `ruin_ticks` (buildings) from `weapons.ron`; wrecks are scenery and block
  nothing. Each removal records an `Event` (`UnitDestroyed`, `BuildingDestroyed`, with the wreck's id; shells
  record `ShellLanded` as they come down, before the removals) in
  `World::events`, which every step empties first: the step's output for the client, not state, so not in the
  checksum.
- `storm/` (M3-08): the map hazard that threatens everyone. With storm stats in the rules (`weapons.ron`'s
  optional `storm`) and storms switched on at setup (`World::set_storms`; a new world has them off, the game
  client on unless `--no-storms`), a storm forms after each calm over a random edge tile, drifts from one random
  tile centre to the next (the world's `Rng`, its first user in a step), and on forming and every `interval`
  ticks hits every unit and building within its radius, whoever owns it, for its damage against their armour.
  It blows out after its duration, and the next calm begins. Runs after the projectiles, before the dead are
  removed. `Weather` (on, the storm, the next storm's tick) is in the checksum.
- `outcome.rs` (M3-06): win and lose conditions. A player who owns something at setup joins the game
  (`Standing::Playing`, others `Absent`). After the dead are removed each step, a playing player who owns no
  building and no armed unit is `Defeated { tick }` (unarmed harvesters alone do not count) and a
  `PlayerDefeated` event follows the step's destructions. `World::outcome`: `Won(player)` for the last one
  playing, `Draw` if the rest fell together, `None` while two or more play or only one ever took part; once
  decided, no one else is defeated. The standings are in the checksum.
- `map/vision/` (M3-04): fog of war per player. Unit and building types have a `sight` radius in tiles (data
  files). At the end of each step (and after each setup spawn) every player's `Vision` is recomputed: tiles
  seen last step fade to explored, then each unit (from its tile) and building (from its footprint's middle
  tile, plus its own footprint) marks the tiles within `dx² + dy² ≤ r(r+1)` that are in line of sight. Line of
  sight compares tile ground heights (sum of corners) with the straight line from an eye above the viewer to a
  point above the far tile, sampled at the tiles the line passes (integer maths; ridges, mountains and plateau
  rims hide what lies behind them). A viewer's radius grows by `HighGround::sight` per level of the tile it looks
  from (M3-09), up to `Rules::MAX_SIGHT`. Rays per radius are precomputed (`Sighting`, derived from rules and
  map: every type's sight at every level the map has).
  Enemy buildings in sight are recorded as last seen (`Vision::remembered`) and forgotten once seen gone. The
  explored tiles and remembered buildings are in the checksum; visibility follows from the hashed state.
  Armed units only pick targets their owner sees (`World::sees`); an `Attack` order needs a visible target
  when given.
- `ai/` (M3-05): computer players. An `Ai` (plain data: its player, an `AiConfig` from `assets/data/ai.ron`,
  the attack waves under way, its scout) reads `&World` and returns `Command`s; it never changes the
  world, and it knows only what its player sees (`World::sees`, `Vision::remembered`) plus the terrain. Call
  `Ai::think` before every step, for each AI in player order, and append its commands to the tick's: every
  peer then issues the same ones. It decides every `think_interval` ticks, offset by player id: places ready
  buildings (`Ai::find_site`: nearest site that keeps a lane, cuts no ground near the base off from the
  map, by a flood fill over a square around the base, and does not split the open ground around its footprint
  into more groups, as a one-tile neck would; armed buildings by `Ai::guard_site`: beside the refinery, else
  the yard, with the fewest armed buildings within `GUARD_RADIUS`, toward the map centre), queues the next
  missing building of the build order, then with credits to spare those of the expand order over and over (a
  power plant first when it would be short), keeps harvesters at a share per refinery and otherwise makes
  armed units, and sets each factory's rally point to its doorstep on ground that reaches the far side. Units at
  home gather on high ground near the base, attack enemies near its buildings, and go out to protect harvesters
  if they are strong enough (`strength`: price less lost health). One fast unit scouts early (`scout`), nearest
  unexplored rock first. Waves (`wave`) leave once enough units are gathered, go for the target worth most for
  the drive and the known turrets (`targets`), hold those far ahead until the rear catches up, and drive home from
  a fight they are clearly losing. Every number is in `ai.ron`, once per difficulty
  (`game_data::Difficulty`: easy, medium, hard), where 0 turns most behaviours off. Driving distances
  come from `units/path/flood.rs` (`Distances`: Dijkstra over the tiles, shared with the harvesters' search for ore).
- `units/crowd/`: separation (units are discs 0.7 tiles wide, pushed apart along the line between them, capped
  per tick, never into impassable tiles or out of sight of their next waypoint), keep-right side steps for
  oncoming units, waypoint skipping when the one after is in sight, and arrival rules for groups (stop on
  touching an idle unit nearer the destination within a radius that grows with the group, or when stalled
  near it; give up after 10 s stalled anywhere). Uses a `UnitGrid` with a bucket per tile, in id order; all rules read a
  snapshot and are order-independent.

Later:
- Group moves: formation offsets; **flow fields** or one shared search when many units share a destination.
- Hierarchical A* over map chunks if maps grow large.

## Terrain height (core)
- `Map` carries an integer height per tile corner (`u8` steps; one plateau level = `Map::STEPS_PER_LEVEL` = 4
  steps). Slopes are exact and identical on every machine; the client builds its mesh from the same numbers.
- A tile's slope is its highest corner minus its lowest. Tiles up to `Map::MAX_WALK_SLOPE` (1 step) are
  walkable; steeper tiles are cliffs and block like mountains. Neighbouring walkable tiles share their edge's
  corners, so they always connect. Buildings need flat tiles (slope 0).
- A map's relief is a level per tile plus ramps (`relief::Relief`, M4-09); the corners follow from it by one
  rule shared by the generator, the map files and the editor (`Relief::write_corners`): a corner takes the
  lowest level of its tiles × `STEPS_PER_LEVEL`, then each ramp writes its wedge. A ramp climbs exactly one level
  (approach and top at `L ≥ 1`, run and foot at `L − 1`) and footprints never overlap (`Relief::check`).
  `Relief::recover` rebuilds levels and ramps from corners alone (for version 1 map files). The world sees only
  the corners, so the relief is not in the checksum.
- The generator (`mapgen::elevation`) raises solid highland to level 1 and mountains to level 2. A corner
  takes the lowest level of its tiles, so the plateau's outer ring of tiles is the cliff. Ramps are straight
  wedges 3 lanes wide and 4 tiles long, placed as a spanning tree over the walkable regions. Large plateaus
  then get spare ramps: the site farthest from the plateau's ramps by walking on it is built while that is at
  least `RAMP_SPACING` (32) steps, so no part of a big plateau has its only way down on the far side. A ramp that
  would cut a region apart is refused by a local check. `generate_with_report` lists the ramps and the
  regions left closed (tiny plateaus, ground walled in by mountains and the map edge), and its final levels
  (`ElevationReport::relief`).
- Every *base area* (4-connected buildable tiles holding a 3×3 square, `mapgen::ore::base_areas`) stays open and
  near ore, as far as the terrain mix allows. `mapgen::passes` keeps a 3-wide pass through any mountain ring
  around room for a base (mountains are selected again without the pass tiles, so the share holds).
  `mapgen::elevation` sinks a plateau no ramp fits to level 0, cliffs and all, and places the ramps again.
  `mapgen::ore` places ore after the heights: where a base area is more than `MAX_ORE_DRIVE` (30 sand steps)
  from ore, it raises the ore field a short drive away and selects the same number of ore tiles again.
  `ore::drive_costs` (Dijkstra with the pathfinder's costs from many sources, over the whole map) runs on
  `mapgen::drives::Drives`, which the start setup also uses directly: its buffers are reused between runs,
  changed tiles are `refresh`ed, and `run_until`/`nearest` stop as soon as the answer is known.
- `Map::height_at(FxVec)` gives the ground height under a point (bilinear over the tile's corners, exact on
  flat ground and ramps).
- Units move on the 2D grid (`FxVec`); their height comes from the map. Only projectiles (M3-10) and aircraft
  (later) carry a fixed-point height of their own, in the same height steps as `Map::height_at`.
- Line of sight (fog of war, direct fire) samples terrain height along the line with integer maths.

## Data files (`game-data`)
`lib.rs` re-exports the crate's API from its modules: `files.rs` (the serde types of the four data files and
`parse_*`), `rules/` (`to_rules`: `tables.rs` converts the unit, building and weapon tables, looking names up
through `Names`; `levels.rs` the base levels of `buildings.ron`; `mod.rs` the rest and loading), `ai.rs` (`to_ai`, `load_ai`),
`difficulty.rs` (`Difficulty`, and `ByDifficulty`: a value per level, as `ai.ron` holds), `ticks.rs` (seconds to ticks),
`decimal.rs`, `error.rs` (`DataError`, which keeps its cause; a refused value names its `DataEntry` and `ValueProblem`), `data_dir.rs` (`find_data_dir`), and the two
folders below.

## Saving data files (`game-data`, X-10)
`game_data::ron_edit::patch(old_text, &value)` gives the new text of a data file by editing the old text, so
the field docs (comments) and hand layout survive a save from a tool (the designer). It parses the old
text and the serialised value into small syntax trees with byte spans and rewrites only what differs: changed
scalars in place (`1` and `1.0` count as equal), added fields or entries in their neighbours' style, removed
ones with the comment lines right above. Fields and map entries match by key in any order; list entries by
their `name` field if all have one, else by position, in order (renamed entries, as many new as old between the
same matched neighbours, are paired in order and so keep their place and notes); anything whose shape changed is written out
whole (one line up to 100 columns, else one entry per line). The result must deserialise to the value, or the
save fails. `implicit_some` is honoured when the old file enables it. In `ron_edit/`: `tree.rs` parses,
`merge.rs` matches entries (`Matching`: keyed, named or by position) and collects the edits, `entries.rs`
makes an entry's removal or insertion, `render.rs` writes values out, `lines.rs` finds lines and indents.

## Map files (`game-data`, M4-05, format v2 in M4-09, v3 in M4-11)
`game_data::map_file`: RON files in `assets/maps/` holding a format version (4), the size, start positions (the
tile each player's base is around, 2 to 4), `bases` (`Placed` or `Standard`, below), terrain as one string of letters per row, the relief as one
string of level digits per row (`levels`, 0 to 8) and a list of ramps (`ramps: [(x, y, East)]`: the top tile of
the first lane, on the cliff ring, and the way down; 3 lanes by 4 tiles; the level taken from the tile above),
and ore as runs `(x, y, [amounts])` eastward. Rows keep the files readable and their diffs small. Corner heights
are not stored: they are derived by the shared rule (`game_core::relief`). Terrain and levels are independent: a
mountain is high because its level is. Loading (`load_map` → `MapData { map, relief, starts }`, the map's
corners written from the relief) refuses a file of another version, a wrong size or row length, a bad
character, a ramp off the map, not climbing exactly one level or overlapping another, ore off the map, on rock or
mountain, zero or given twice, and starts that are too few or many, off the map, shared or not on flat rock, each
with a `MapError` naming what and where. Writing (`save_map`, `MapData::to_text`) is the exact inverse and always
writes version 4. Version 3 (M4-11) adds `buildings` and `units` placed before the game starts, each
`(player, "type", x, y)` (a building by its north-west tile; types by name, so files survive changes to the data
files); the loader checks the player has a start and the tile is on the map, the game the rest. Version 2 files
load with none. Version 4 (#64) adds `bases`: `Placed`, the placed pieces are each player's whole base (what
the editor saves), or `Standard`, the game adds a yard centred on each start, a refinery unless one is placed
and the starting group unless units are placed (how every older file played; versions 2 and 3 load as it).
Version 1 files (corner heights as base-36 digits) still load: `Relief::recover` gives levels
(a tile's highest corner ÷ 4) and ramps (the generator's exact wedge), and the file is refused (`NotLevels`) if
they do not give the stored corners back. `game_setup::start_map` (`--save-map`; `start_map_with` for the editor's generator) carries the
generator's own levels and ramps. The client builds the world from a loaded map (`game_setup::start_on_map`): the placed
buildings of played players, then their placed units; with standard bases, those are first added as pieces (a
yard centred on each played start before the placed buildings, a refinery for each player not given one after
them, the starting group for each player given no units). A placed piece of
an unknown type or that does not fit stops the game with the reason (`PieceProblem`); pieces of starts not played
are left out. Map contents reach the checksum through the world's map and its initial buildings and units, as
before. In `map_file/`: `mod.rs` (`MapData`, `Placed`, `load_map`, `save_map`), `format.rs` (the RON form,
`parse_map`), `read.rs` (`MapFile::to_data`, its checks in the order above), `write.rs` (`MapData::to_file`,
`file_text`), `v1.rs` (the version 1 upgrade), `error.rs` (`MapError`); `test_maps.rs` and `round_trips.rs`
are tests only.

## Rendering (3D, Bevy)
- **Terrain:** the height layer becomes a mesh in chunks (32×32 tiles), each at a level of detail chosen by its
  on-screen error; only changed chunks are re-meshed. A terrain
  shader blends sand, dunes, rock and mountain from per-vertex weights, with triplanar mapping on cliffs so they
  don't stretch. Ore is drawn as crystal clusters merged into one mesh per chunk.
- **Models:** low-poly meshes built in code from primitives, with a faction-colour material slot. Many units of the
  same type are drawn with GPU instancing. Externally made models (glTF) can replace them later.
- **Lighting:** directional sun with cascaded shadow maps, sky and ambient light, ambient occlusion,
  physically based materials, tonemapping, anti-aliasing. A low-quality setting turns off the expensive parts.
- **Effects:** GPU particles (dust, smoke, fire, explosions, debris), decals (tracks, scorch marks), bloom and heat
  haze. Visual only; driven by sim events.
- **Camera:** perspective RTS camera: pan, zoom toward the cursor, rotation, pitch that changes with zoom.
  The maths is pure and unit tested; the camera follows terrain height. It can be driven by player input or by a
  script (cutscene timelines, "look here" moments), with smooth blends between the two.
- **Fog of war:** per-tile visibility grid from the sim, uploaded as a texture that the terrain and model shaders
  read (soft edges, explored areas darkened and desaturated); see `fog/` below.
- Interpolated positions for smooth motion at any refresh rate.
- **Screenshots:** render to an offscreen image and save a PNG, so it also works without a visible window.

## Software stack

| Area | Choice | Notes |
|---|---|---|
| Language | **Rust** (stable, 2024 edition) | Cargo workspace |
| Window, rendering, input | **Bevy 0.20.1** (pinned; features `3d` + `ui`) | 3D renderer on wgpu (Vulkan/Metal/DX12); replaced Macroquad 0.4 in M1-20 |
| Particles | **bevy_hanabi** (GPU particles) | Check it matches the pinned Bevy version |
| Editor, debug and tweak panels | **egui** via **bevy_egui** | Version must match Bevy |
| Game UI (heads-up interface, menus) | Bevy UI | Minimal modern RTS interface |
| Audio | **kira** (via bevy_kira_audio or directly) | Music crossfades, sound-effect mixing, 3D-positioned sounds |
| Data formats | **serde** + **RON** (JSON where tools need it) | Units, buildings, maps, missions, campaign |
| Hot reload | Polled modification times (`app/reload.rs`); **notify** if assets need it later | Data changes apply without restart |
| Mission scripting (if needed) | **Rhai** (`no_float`) | Deterministic embedded scripting |
| Networking (later) | **quinn** (QUIC/UDP) or **matchbox** (WebRTC) | Lockstep command exchange |
| Map editing | In-game editor (egui) + procedural generator | Tiled import optional |
| Tests | `cargo test`, determinism tests, headless sim runs, AI-vs-AI soak (CI: `.github/workflows/ci.yml`) | Screenshot mode in the client for visual checks |
| Lint and format | clippy (`-D warnings`), rustfmt | |
| Packaging | `cargo build --profile dist` per platform (fat LTO, stripped) | Linux first; Windows/macOS builds later (CI) |
| Content tools (outside code) | AI music/voice/image tools, asset packs, artists | All content original or properly licensed |

## Swapping the engine
Only `game-client` touches the engine, egui and kira. This paid off when the game moved from a 2D Macroquad client
to a 3D Bevy client: the simulation, map generator, fixed-point maths and tests carried over unchanged. The same
holds for any later move (Godot via godot-rust, a web frontend): rendering, UI and audio glue are rewritten;
simulation, AI, pathfinding, missions, data formats and networking stay as they are.
