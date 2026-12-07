# Backlog

Status: `todo` · `doing` · `done` · `superseded` (replaced by a later item, named in the row).
Items are ordered by priority within each milestone, except where a section gives a work order.
IDs are stable; add new items at the end of the right section.

## M1: Skeleton

**Work order after the switch to 3D:** M1-18 (look prototype) → M1-08 (determinism test first, so it guards every
later sim change) → M1-19 → M1-20 → M1-21 → M1-26 → M1-27 → M1-22 → M1-23 → M1-24 → M1-25 → M1-12, M1-13, M1-14, M1-15 → M1-17.

**Lessons from the look prototype (M1-18, branch `look-prototype`, tag `m1-18-look-prototype`; read its
`crates/look-proto` for the terrain and model-kit code when doing M1-21 and M1-24):** plateau outlines that follow tiles exactly
look stair-stepped, so blur the level mask before meshing (M1-21); ramps read clearly only as explicit straight
wedges; vertex colours are linear (convert the sRGB palette); `unlit` materials ignore emissive; boulders and
strong sun shadows carry most of the look; units need larger faction-colour areas to read at overview distance.

| ID | Item | Done when | Status |
|---|---|---|---|
| M1-01 | Cargo workspace: `game-core`, `game-client`; release/dev profiles (dependencies optimised in dev); `.gitignore` | `cargo build --workspace` succeeds | done |
| M1-02 | Fixed-point math: `Fx` (i32 16.16), `FxVec`, `+ - * /`, integer sqrt length, `step_towards` | Unit tests for arithmetic, rounding, length | done |
| M1-03 | Seeded RNG (PCG32) inside the sim; `range`, state readable for checksum | Same seed → same sequence test | done |
| M1-04 | Map model: terrain enum (sand, dunes, rock, mountain), ore layer, passable/buildable queries | Unit tests | done |
| M1-05 | Procedural map generator: integer value-noise fBm; parameters for size, seed, rock %, mountain %, dunes %, ore % | Same params → identical map; percentages within tolerance | done |
| M1-06 | `World` + `Command` + `step()` at 20 ticks/s; units with position, previous position, target, speed | Units move toward targets; never enter mountains | done |
| M1-07 | `World::checksum()` (FNV-1a over all state) | Changes when state changes | done |
| M1-08 | **Determinism test:** two worlds with the same seed and scripted commands → identical checksums for 1000+ ticks | Test passes; also a different seed → different checksum | done (`crates/game-core/tests/determinism.rs`: 2000 ticks, 40 units, generated map, frozen checksum trace) |
| M1-09 | Client window (Macroquad): fullscreen by default, `--windowed`, F11 / Alt+Enter toggle, Esc quits | Runs fullscreen on Linux | done (ported to Bevy in M1-20) |
| M1-10 | Map rendering: bake the map to a texture with placeholder pixel art (per-pixel noise, dune ripples, cliff shading, ore speckles), nearest filtering | Screenshot looks like readable terrain | superseded by M1-21 |
| M1-11 | Camera: WASD/arrows, edge scroll, middle-drag, wheel zoom toward cursor in steps, clamped to the map | Smooth control at all zoom levels | superseded by M1-22 |
| M1-12 | Fixed-timestep loop with accumulator and interpolated rendering | Motion smooth at 60/144 Hz | todo |
| M1-13 | Selection: click, drag box, Shift adds; right-click → `Move` command with formation offsets. Uses the 3D picking of M1-25 | Units obey; selection visible (ring on the ground) | todo |
| M1-14 | Game speed: pause (P), slower/faster (−/+) from 0.5× to 8× | Overlay shows speed; sim stays deterministic | todo |
| M1-15 | Debug overlay (F1): FPS, tick, speed, seed, checksum, selection count; R = new random map | Visible and correct | in progress (FPS, average and worst frame time over the last second, top left, F3 toggles: `perf.rs`; the rest todo) |
| M1-16 | Screenshot mode `--screenshot <path>` (renders N frames, saves PNG, exits) | Claude can verify visuals | done (ported to Bevy in M1-20: offscreen, no window) |
| M1-17 | README: how to build, run and control the game | Present | todo |
| M1-18 | **Look prototype** (Bevy, separate branch, throwaway code): a patch of generated map as 3D terrain with height, 2–3 low-poly units and a building made in code, sun with shadows, ambient occlusion, one explosion effect, RTS camera; screenshots from overview and close up | The owner has seen the screenshots and confirmed or changed art style, height in play and camera rotation; PLAN.md open decisions updated | done (branch `look-prototype`; all three confirmed) |
| M1-19 | **Elevation in the core:** `Map` gets an integer height layer (per tile corner, so slopes are exact); generator makes plateaus, cliffs and ramps from its noise; passability between tiles follows cliffs and ramps; heights in `checksum()` | Tests: same params → same heights; every plateau reachable by a ramp unless the generator marks it closed; cliffs block, ramps don't | done (`Map` corner heights, slope-based passability, `height_at`; `mapgen/elevation.rs`: plateaus, cliff rings, 3×4 ramps as a spanning tree; closed regions under 3% of walkable ground on 40 sampled 128² seeds, mostly ground walled in by mountains) |
| M1-20 | **Bevy client:** replace Macroquad in `game-client`; the sim `World` lives in a Bevy resource; port the window modes (fullscreen, `--windowed`, F11 / Alt+Enter, Esc), CLI arguments (`--zoom`, `--center` become camera distance and focus) and the screenshot mode (offscreen render to PNG, works headless). Remove the 2D pixel-art and 2D camera code | All existing CLI flags work; `--screenshot` writes a correct PNG on this machine; clippy clean | done (Bevy 0.20.1 with `3d` + `ui` features; `Sim` resource stepped in `FixedUpdate` at 20 Hz; `--zoom` is now the camera distance in tiles (5–150); screenshots render offscreen with no window, wait until no render pipelines are compiling, and also work without a display server or GPU access (llvmpipe); placeholder flat-shaded terrain mesh and a basic pan/zoom camera until M1-21/M1-22) |
| M1-21 | **Terrain mesh:** chunked mesh built from the height layer, smooth normals with sharp cliff edges; terrain material blends sand, dunes, rock and mountain (splat weights + triplanar mapping on cliffs); ore as small crystal clusters; re-mesh of changed chunks | Screenshot: terrain types, cliffs and ramps are readable from overview and close up | done (`terrain/`: 4 vertices per tile side; walkable tiles exactly on the sim's ground, cliff tiles reshaped from the Gaussian-blurred ground pushed through a terrace curve (rounded outlines, flat top and foot, steep noisy face), noise peaks inside mountains; 32×32-tile chunks plus a 32-tile margin that continues the edge, dimmed; crease-angle normals; `ExtendedMaterial` WESL shader blending code-made texture layers by per-vertex weights with height-based borders, triplanar strata on steep faces, dune ripples, ramp ruts, ore stain; ore as 1–3 crystal clusters per tile by amount; changed tiles re-mesh only the chunks they reach, tested against a full rebuild) |
| M1-22 | **RTS camera:** perspective; pan (WASD/arrows, edge scroll, middle-drag) at a speed that scales with zoom; smooth wheel zoom toward the cursor with pitch that steepens when zoomed out; rotation (Q/E or Alt+drag) and a reset to north; follows terrain height; clamped to the map. Camera maths stays pure and tested. Designed so a script can drive it later (cutscenes) | Smooth control at all distances; unit tests for the maths | done (`camera/rig.rs` pure maths + `camera/mod.rs` Bevy systems; target pose eased by a current pose (~0.3 s, frame-rate independent) so scripts can drive it via `set_target`/`snap`; pitch 38° close to 62° far; wheel zoom keeps the ground point under the cursor; WASD/arrows/edge pan at 0.9 × distance tiles/s, middle-drag grabs the ground, Q/E or Alt+drag rotate, Home faces north the short way; focus follows a distance-scaled, eased terrain average, eye kept above the terrain; `--yaw <deg>`; 21 maths tests. Zoom anchors on the plane through the focus until M1-25 picking; feel in a live window still to be checked by the owner) |
| M1-23 | **Lighting and image baseline:** directional sun with cascaded shadows, sky and ambient light, ambient occlusion, tonemapping, anti-aliasing; graphics quality setting (low / high) | Screenshots at both qualities look right; 60 FPS on a 128×128 map on this machine at high | todo |
| M1-24 | **Low-poly model kit:** code that builds meshes from primitives (box, bevelled box, prism, cylinder, wedge) with flat or soft normals and a faction-colour material slot; a first tank (hull + turning turret) and harvester. Models sit behind one interface so loaded higher-poly glTF models can replace them later | Screenshot: models read clearly at overview distance; faction colours distinct | done (`models/`: `kit.rs` mesh builder (box, bevelled box, prism/frustum/cone, cylinder, wedge; flat or crease-angle soft normals; linear vertex colours) with a faction-colour slot: faction areas are a separate grey mesh drawn with a per-faction material, so all factions share meshes. Interface: `ModelKind` + `TeamColor` → `spawn_model`, a root with named parts (`Body`, `Turret`) from a `Blueprint` per kind, which a glTF loader can fill later; `TurretYaw` turns the turret on its own. First tank (hex turret, wide coloured track guards) and six-wheeled harvester (coloured cargo tank) in 4 placeholder colours. Temporary showcase near the map centre (`showcase::SHOW_SHOWCASE`). Screenshots at zoom 12 and 80: models read clearly, colours distinct at overview. 22 tests. Owner still to confirm the look) |
| M1-25 | **3D picking:** mouse ray → terrain point (ray march against the height field) and → unit (bounding shapes); screen-space box select of units | Clicking hits the right tile on slopes and cliff tops; tests for the ray maths | done (`picking/ray.rs` pure maths: camera ray/projection, ray vs the sim height field (clipped to the map box, 1/8-tile march + bisection), ray vs oriented unit boxes (nearest hit, hidden behind the terrain hit), screen-rectangle box select in any drag direction; `picking/mod.rs`: `Picker` system param (`pick`, `box_select` for M1-13, unit bounds from the meshes' boxes in model space), `Pointer` resource each frame, F4 debug marker, `--pick <x,y>` in screenshot mode marks and logs the pick. Picks the sim ground: exact on walkable tiles; drawn cliff faces and peaks are reshaped, so clicks there can land up to about a tile off, on impassable tiles only. Wheel zoom now anchors on the terrain hit under the cursor. 16 picking tests plus zoom and args tests; screenshots: ramp, cliff top, cliff foot and units (also rotated) hit correctly. Marker and zoom feel in a live window still to be checked by the owner) |
| M1-26 | **Terrain LOD:** each chunk meshed at 4, 2 and 1 cells per tile side; the camera's distance to each chunk picks the level; skirts or stitched edges hide seams between chunks at different levels; shadow passes use the same levels | Zoomed-out view draws ≥4× fewer triangles; no visible cracks in screenshots; 60 FPS zoomed out on the Iris Xe | done (`mesh.rs` levels 0–2 with skirts and a per-level error; `lod.rs` picks the coarsest level under 1 px error, and level ≥1 once full-detail cells are under 3 px; zoomed out 1.21M → 285k terrain triangles (4.2×), screenshots match full detail, crack test over all level pairs; `--terrain-lod N` forces a level; F3 overlay shows terrain triangles. The 60 FPS goal was **not** met: about 40 FPS zoomed out on the Iris Xe, so triangles were not the limit; moved to M1-27) |
| M1-27 | **Zoomed-out frame rate:** find what costs frame time zoomed out on the Iris Xe with the debug keys F5–F8 (shadows, ore crystals, SMAA, terrain level) and the window size, then fix it (suspects: 248k ore crystal triangles drawn into 4 shadow cascades, shadow distance, per-pixel terrain shader cost at high resolution) | 60 FPS zoomed out on the Iris Xe | in progress (`--bench` measures each setting and the GPU time per render pass and prints a table. Round 1 at 1920×1200: GPU 12.9 ms, 60 FPS; the 40 FPS is on the 3440×1440 screen. Main pass 10 ms, mostly terrain; shadows ~3 ms, ore ~2 ms, SMAA 0.7 ms. Ore now has a far mesh, 8× fewer triangles and no shadow, under 16 px per tile; F9/F10 measure soft shadows and terrain shader detail. Round 2 at 3440×1440: GPU 18.6 ms, 48 FPS; terrain at full detail with 3–4 px cells (561k triangles) costs ~5 ms, receiving shadows ~5 ms, shader detail ~0; minimum cell size raised from 3 to 5 px. Round 3: GPU 16.0 ms, 55 FPS (vsync turns misses into 33 ms frames, so the GPU needs ≲14 ms); shadows ~5.5 ms, filter only 0.3 ms of it; bench now measures shadow map size, 2 cascades and a depth prepass. Round 4 at 1920×1080 (laptop screen): GPU 11.7 ms, 75 FPS with everything on; depth prepass +1.3 ms (dropped from the bench); shadow map 1024 + 2 cascades 10.2 ms, plus hard edges 9.5 ms (−19%), so about 12 ms expected at 3440×1440. Close-up screenshots showed that 2 cascades with fixed bounds lose unit shadows up close (first cascade 60 tiles), so the cascades are now **fitted to the zoom**: 2 cascades, the first ending at 1.15 × camera distance, the last at 3 × (refit on 4% zoom change; `app.rs` `sun_cascades`, `fit_sun_cascades`). **New defaults:** fitted cascades + 1024 shadow map + soft edges; close up it matches the old 2048/4-cascade look, mid and far look the same. The debug plugin now runs in every mode, so `Toggles::DEFAULT` is the one place the defaults live. `--bench` steps: defaults, shadows off, SMAA off, terrain coarsest, hard edges (candidate for a low quality level), shadow map 2048, old shadows. **Next:** the owner runs `--bench` on the 3440×1440 screen; if the defaults are still over ~14 ms GPU, use hard edges or a lower render resolution at low quality (M1-23)) |

## M2: Movement & economy

| ID | Item | Done when | Status |
|---|---|---|---|
| M2-01 | A* pathfinding on the tile grid with terrain costs, slope costs, cliffs blocking except at ramps; binary heap; reusable buffers | Tests: finds optimal paths, uses ramps, handles no-path | todo |
| M2-02 | Time-sliced path requests (fixed node budget per tick) | 50 simultaneous orders don't spike frame time | todo |
| M2-03 | Unit separation and simple local avoidance (deterministic) | Units don't stack; no jitter deadlocks in tests | todo |
| M2-04 | Data files: `assets/data/units.ron`, `buildings.ron` loaded via `game-data` | Stats come from files | todo |
| M2-05 | Buildings: footprint, placement rules (flat rock only, adjacent to own base), construction yard | Can place valid buildings; invalid ones rejected (with a red ghost preview) | todo |
| M2-06 | Economy: credits, harvester AI (find ore → harvest → return to refinery → unload), ore depletion | Harvest loop runs on its own | todo |
| M2-07 | Production queue (multiple items, cancel, rally point) | Works from the interface | todo |
| M2-08 | Power: plants produce, buildings consume; low power slows production | Shown in interface | todo |
| M2-09 | Heads-up interface (replaces the sidebar idea): resources and power at the top, build and production panel, selection panel, minimap (click to move the camera, pings) | Usable with the mouse | todo |
| M2-10 | Placeholder sprites generated in code for units and buildings (per-faction colours) | Readable at all zooms | superseded by M1-24 and M2-11 |
| M2-11 | Building models from the model kit (construction yard, refinery, power plant, factory) and a construction animation (building rises, scaffold) | Screenshot: buildings distinct and readable | todo |
| M2-12 | Modern order controls: control groups (Ctrl+number, double-tap to jump), Shift-queued orders with waypoint markers, smart right-click (move / harvest / attack by target) | Works in play | todo |
| M2-13 | Unit motion feel (client only): turn rates, hulls tilt to follow slopes, independent turret rotation, track marks | Looks right in screenshots and play | todo |

## M3: Combat & opponent

| ID | Item | Done when | Status |
|---|---|---|---|
| M3-01 | Health, armour types, weapons (range, damage, reload), projectiles | Combat tests | todo |
| M3-02 | Attack, attack-move, guard, auto-target nearest enemy in range | Works in play | todo |
| M3-03 | Death, destruction, lasting wrecks, explosion events | Events reach the client | todo |
| M3-04 | Fog of war (explored and visible per player) with line of sight over terrain height + rendering (soft-edged, darkened and desaturated) | Enemies hidden outside vision; ridges block sight in tests | todo |
| M3-05 | AI player v1: build order, harvesting, defence, attack waves; issues `Command`s only | Beats a passive player; loses to an active one | todo |
| M3-06 | Win/lose conditions + end screen | Game ends correctly | todo |
| M3-07 | AI-vs-AI headless soak test (10k ticks, two runs, identical checksums) | Runs in CI and locally | todo |
| M3-08 | Map hazard (placeholder creature or storm that threatens everyone) | Present and toggleable | todo |
| M3-09 | High ground: units on higher ground get extra sight and range; firing uphill at units out of sight is not allowed | Tests for each rule | todo |
| M3-10 | Ballistic projectiles in fixed-point 3D: arcs for artillery, straight shots for direct fire, terrain blocks or catches shells | Tests: a ridge stops a direct shot; arcs land where computed | todo |
| M3-11 | Aircraft at altitude: fly over cliffs, separate targeting rules (only some weapons hit air) | Tests; works in play | todo |

## M4: Tools

| ID | Item | Done when | Status |
|---|---|---|---|
| M4-01 | egui integration via `bevy_egui` + debug/tweak panel | Panel toggles in game | todo |
| M4-02 | Hot reload of data files (notify) | Editing `units.ron` updates the running game | todo |
| M4-03 | Generator window with live sliders + seed; "open in editor" | Map regenerates while dragging | todo |
| M4-04 | Map editor: paint terrain/ore, raise/lower/flatten heights, place ramps, start positions, buildings, units; undo/redo | Can make a map from scratch | todo |
| M4-05 | Map file format (RON) save/load including heights; "play this map" | Round-trip test | todo |

## Later milestones (to be broken down)
- **M5 Audio, effects & feel:** kira music manager (calm/battle crossfade), 3D-positioned sound effects with voice
  limits, generated placeholder sounds, GPU particles, decals, bloom and heat haze, settings menu with graphics
  quality.
- **M6 Campaign & cutscenes:** mission format + triggers, campaign map, briefings, save games, faction
  differences, first missions. Cutscene work, planned so far:
  - Timeline format (RON) and player: camera, actor, effect, lighting, sound and text tracks; skip and replay
  - Scripted camera: spline paths, look-at, follow, shake; smooth blend to and from player control
  - In-mission scenes: `StartCutscene` / `EndCutscene` trigger actions in the sim, player control locked, skip jumps
    to the end state
  - Cinematic scenes without a sim (intro, between missions)
  - Dialogue boxes with speaker name, portrait and subtitles; letterbox, title cards, fades
  - `--cutscene`, `--screenshot-at` and `--record` flags so Claude can check scenes and the owner can review videos
  - Timeline preview tool (egui): scrub, play from any time, capture the current view as a camera key
- **M7 Multiplayer:** `game-net` lockstep, lobby/relay, desync detection, replays.
- **M8 Identity & content:** setting, name, final models (higher-poly glTF loaded through the model interface of M1-24) and audio, polish, packaging.
