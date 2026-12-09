//! [`Staging`]: what the screenshot-only flags set up, and how their values are parsed.

use std::ffi::OsString;

use super::ArgError;
use super::values::{lossy, parse_pick, parse_tile, set_once, tile, value};

/// What a screenshot sets up before its first frame: changes to the starting world, scripted
/// input and markers to show. Only [`Mode::Screenshot`](super::Mode::Screenshot) has one; the flags are refused
/// without `--screenshot` ([`ArgError::NeedsScreenshot`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Staging {
    /// Pick at this pixel (x, y from the top left) as if the cursor were there, mark the pick
    /// in the image and log it.
    pub pick: Option<(f32, f32)>,
    /// Select the units inside this box (pixels: x0, y0, x1, y1) as if it had been dragged,
    /// and draw the box.
    pub select: Option<[f32; 4]>,
    /// Show a building placement preview, green or red by the placement rules.
    pub ghost: Option<GhostSpec>,
    /// Run the simulation this many ticks (no orders) before the first frame, to show the
    /// game some time after the start.
    pub ticks: Option<u64>,
    /// Players who play by the computer opponent's rules while `ticks` run (the rest stay
    /// idle).
    pub ai: Vec<u8>,
    /// Unit and building type names to queue for player 0 at the start (each at its first
    /// producer that makes it), before `ticks` run.
    pub produce: Vec<String>,
    /// The rally point (a tile) of player 0's first producer.
    pub rally: Option<(i32, i32)>,
    /// A ping (one that does not fade) on this tile.
    pub ping: Option<(i32, i32)>,
    /// Buildings (type name, north-west tile) to give player 0 at the start, before `produce`
    /// and `ticks`. Placed without the distance rule.
    pub place: Vec<(String, (i32, i32))>,
    /// Units (type name, owner, tile) to add at the start, after `place` and before `produce`
    /// and `ticks`.
    pub spawn: Vec<(String, u8, (i32, i32))>,
    /// Show the `place`d buildings under construction, this percent done.
    pub construct: Option<u8>,
    /// Tiles to right-click in turn once the `select` box is selected, all but the first
    /// queued (as with Shift).
    pub orders: Vec<(i32, i32)>,
}

/// `--ghost`: a placement preview of the building type `name` with its north-west tile at
/// `origin`; for a wall, the line dragged from there `to` this tile, if given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GhostSpec {
    pub name: String,
    pub origin: (i32, i32),
    pub to: Option<(i32, i32)>,
}

/// The options that fill in [`Staging`], so only apply to `--screenshot`.
pub(super) const STAGING_FLAGS: [&str; 12] = [
    "--pick",
    "--select",
    "--ghost",
    "--ticks",
    "--ai",
    "--produce",
    "--rally",
    "--ping",
    "--place",
    "--spawn",
    "--order",
    "--construct",
];

impl Staging {
    /// Takes the value of `flag`, one of [`STAGING_FLAGS`], from `args`.
    pub(super) fn take(
        &mut self,
        flag: &'static str,
        args: &mut impl Iterator<Item = OsString>,
    ) -> Result<(), ArgError> {
        match flag {
            "--pick" => set_once(&mut self.pick, parse_pick(value(args, flag)?)?, flag),
            "--select" => set_once(&mut self.select, parse_select(value(args, flag)?)?, flag),
            "--ghost" => set_once(&mut self.ghost, parse_ghost(value(args, flag)?)?, flag),
            "--ticks" => set_once(&mut self.ticks, parse_ticks(value(args, flag)?)?, flag),
            "--ai" => set_list(&mut self.ai, parse_ai(value(args, flag)?)?, flag),
            "--produce" => set_list(&mut self.produce, parse_produce(value(args, flag)?)?, flag),
            "--rally" => set_once(&mut self.rally, tile(args, flag)?, flag),
            "--ping" => set_once(&mut self.ping, tile(args, flag)?, flag),
            "--place" => {
                let raw = value(args, flag)?;
                let place =
                    parse_named_tile(&raw).ok_or_else(|| ArgError::InvalidPlace(lossy(&raw)))?;
                self.place.push(place);
                Ok(())
            }
            "--spawn" => {
                let raw = value(args, flag)?;
                let spawn = parse_spawn(&raw).ok_or_else(|| ArgError::InvalidSpawn(lossy(&raw)))?;
                self.spawn.push(spawn);
                Ok(())
            }
            "--order" => {
                self.orders.push(tile(args, flag)?);
                Ok(())
            }
            "--construct" => {
                let percent = parse_construct(value(args, flag)?)?;
                set_once(&mut self.construct, percent, flag)
            }
            _ => unreachable!("{flag} is in STAGING_FLAGS but not handled"),
        }
    }

    /// Refuses a flag given without the one it needs: `--ai` players play while `--ticks` run,
    /// `--construct` shows the `--place`d buildings, `--order`s go to the `--select`ion.
    pub(super) fn check(&self) -> Result<(), ArgError> {
        let needs = [
            ("--ai", !self.ai.is_empty(), "--ticks", self.ticks.is_some()),
            (
                "--construct",
                self.construct.is_some(),
                "--place",
                !self.place.is_empty(),
            ),
            (
                "--order",
                !self.orders.is_empty(),
                "--select",
                self.select.is_some(),
            ),
        ];
        match needs.iter().find(|(_, given, _, met)| *given && !*met) {
            Some(&(flag, _, other, _)) => Err(ArgError::Needs(flag, other)),
            None => Ok(()),
        }
    }
}

/// Fills the empty list `slot` with `values`, or refuses an option given twice.
fn set_list<T>(slot: &mut Vec<T>, values: Vec<T>, flag: &'static str) -> Result<(), ArgError> {
    if !slot.is_empty() {
        return Err(ArgError::Repeated(flag));
    }
    *slot = values;
    Ok(())
}

/// Parses a number of ticks.
fn parse_ticks(value: OsString) -> Result<u64, ArgError> {
    value
        .to_str()
        .and_then(|s| s.parse::<u64>().ok())
        .ok_or_else(|| ArgError::InvalidTicks(lossy(&value)))
}

/// Parses `P,P,...`: player numbers.
fn parse_ai(value: OsString) -> Result<Vec<u8>, ArgError> {
    value
        .to_str()
        .and_then(|s| s.split(',').map(|p| p.parse::<u8>().ok()).collect())
        .ok_or_else(|| ArgError::InvalidAi(lossy(&value)))
}

/// Parses `NAME,NAME,...`: type names, none empty (checked against the data when the game
/// starts).
fn parse_produce(value: OsString) -> Result<Vec<String>, ArgError> {
    value
        .to_str()
        .map(|s| s.split(',').map(str::to_owned).collect::<Vec<_>>())
        .filter(|names| names.iter().all(|n| !n.is_empty()))
        .ok_or_else(|| ArgError::InvalidProduce(lossy(&value)))
}

/// Parses a percentage, 0 to 100.
fn parse_construct(value: OsString) -> Result<u8, ArgError> {
    value
        .to_str()
        .and_then(|s| s.parse::<u8>().ok())
        .filter(|&p| p <= 100)
        .ok_or_else(|| ArgError::InvalidConstruct(lossy(&value)))
}

/// Parses an `X0,Y0,X1,Y1` box of pixels inside the screenshot.
#[expect(clippy::cast_precision_loss, reason = "screenshot sizes are small")]
fn parse_select(value: OsString) -> Result<[f32; 4], ArgError> {
    let size = [
        crate::screenshot::WIDTH as f32,
        crate::screenshot::HEIGHT as f32,
    ];
    value
        .to_str()
        .and_then(|s| {
            let v: Vec<f32> = s
                .split(',')
                .map(|p| p.parse().ok())
                .collect::<Option<_>>()?;
            <[f32; 4]>::try_from(v).ok()
        })
        .filter(|r| {
            r.iter()
                .enumerate()
                .all(|(i, &v)| (0.0..=size[i % 2]).contains(&v))
        })
        .ok_or_else(|| ArgError::InvalidSelect(lossy(&value)))
}

/// Parses `NAME,X,Y`: a type name (checked against the data when the game starts) and a
/// tile.
fn parse_named_tile(value: &OsString) -> Option<(String, (i32, i32))> {
    let (name, tile) = value.to_str()?.split_once(',')?;
    (!name.is_empty()).then_some(())?;
    Some((name.to_string(), parse_tile(&tile.into())?))
}

/// Parses `NAME,X,Y`, or `NAME,X,Y,X2,Y2`: a line dragged from X,Y to X2,Y2.
fn parse_ghost(value: OsString) -> Result<GhostSpec, ArgError> {
    let ghost = || {
        let text = value.to_str()?;
        let parts: Vec<&str> = text.split(',').collect();
        let (start, to) = match parts.len() {
            5 => (
                parts[..3].join(","),
                Some(parse_tile(&parts[3..].join(",").into())?),
            ),
            _ => (text.to_string(), None),
        };
        let (name, origin) = parse_named_tile(&start.into())?;
        Some(GhostSpec { name, origin, to })
    };
    ghost().ok_or_else(|| ArgError::InvalidGhost(lossy(&value)))
}

/// Parses `NAME,PLAYER,X,Y`.
fn parse_spawn(value: &OsString) -> Option<(String, u8, (i32, i32))> {
    let (name, rest) = value.to_str()?.split_once(',')?;
    let (player, tile) = rest.split_once(',')?;
    (!name.is_empty()).then_some(())?;
    Some((
        name.to_string(),
        player.parse().ok()?,
        parse_tile(&tile.into())?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::args::tests::{staged, staged_err};

    #[test]
    fn select_is_a_box_inside_the_screenshot() {
        assert_eq!(
            staged(&["--select", "700,300.5,900,500"]).select,
            Some([700.0, 300.5, 900.0, 500.0])
        );
        for bad in ["1,2,3", "1,2,3,4,5", "0,0,1700,10", "a,b,c,d", "-1,0,1,1"] {
            assert_eq!(
                staged_err(&["--select", bad]),
                ArgError::InvalidSelect(bad.into()),
                "--select {bad}"
            );
        }
    }

    #[test]
    fn ghost_is_a_building_name_and_a_tile() {
        assert_eq!(
            staged(&["--ghost", "refinery,40,-2"]).ghost,
            Some(GhostSpec {
                name: "refinery".into(),
                origin: (40, -2),
                to: None
            })
        );
        assert_eq!(
            staged(&["--ghost", "wall,4,5,9,6"]).ghost,
            Some(GhostSpec {
                name: "wall".into(),
                origin: (4, 5),
                to: Some((9, 6))
            })
        );
        for bad in [
            "refinery",
            "refinery,1",
            ",1,2",
            "a,1,2,3",
            "a,1,2,3,x",
            ",1,2,3,4",
            "a,1,2,3,4,5",
            "a,b,c",
            "a,1.5,2",
        ] {
            assert_eq!(
                staged_err(&["--ghost", bad]),
                ArgError::InvalidGhost(bad.into()),
                "--ghost {bad}"
            );
        }
    }

    #[test]
    fn produce_is_a_list_of_names() {
        assert_eq!(
            staged(&["--produce", "power_plant,tank"]).produce,
            ["power_plant", "tank"]
        );
        for bad in [",", "a,,b", "a,"] {
            assert_eq!(
                staged_err(&["--produce", bad]),
                ArgError::InvalidProduce(bad.into())
            );
        }
        assert_eq!(
            staged_err(&["--produce", "a", "--produce", "b"]),
            ArgError::Repeated("--produce")
        );
    }

    #[test]
    fn rally_and_ping_are_tiles() {
        assert_eq!(staged(&["--rally", "4,-2"]).rally, Some((4, -2)));
        assert_eq!(staged(&["--ping", "7,9"]).ping, Some((7, 9)));
    }

    #[test]
    fn ticks_run_the_sim_before_a_screenshot() {
        assert_eq!(staged(&["--ticks", "1200"]).ticks, Some(1200));
        for bad in ["-1", "1.5", "x"] {
            assert_eq!(
                staged_err(&["--ticks", bad]),
                ArgError::InvalidTicks(bad.into())
            );
        }
    }

    #[test]
    fn ai_players_play_while_the_ticks_run() {
        assert_eq!(staged(&["--ticks", "9", "--ai", "1,0"]).ai, [1, 0]);
        for bad in ["", "1,", "x", "256", "-1"] {
            let error = staged_err(&["--ticks", "9", "--ai", bad]);
            assert!(
                matches!(error, ArgError::InvalidAi(_) | ArgError::MissingValue(_)),
                "--ai {bad}: {error:?}"
            );
        }
        assert_eq!(
            staged_err(&["--ai", "1"]),
            ArgError::Needs("--ai", "--ticks")
        );
        assert_eq!(
            staged_err(&["--ticks", "9", "--ai", "1", "--ai", "0"]),
            ArgError::Repeated("--ai")
        );
    }

    #[test]
    fn pick_is_a_pixel_inside_the_screenshot() {
        assert_eq!(staged(&["--pick", "800,450.5"]).pick, Some((800.0, 450.5)));
        for bad in ["800", "1601,10", "10,-1", "a,b", "NaN,3"] {
            assert_eq!(
                staged_err(&["--pick", bad]),
                ArgError::InvalidPick(bad.into()),
                "--pick {bad}"
            );
        }
        assert_eq!(
            staged_err(&["--pick", "1,1", "--pick", "2,2"]),
            ArgError::Repeated("--pick")
        );
    }

    #[test]
    fn spawn_repeats() {
        assert_eq!(
            staged(&["--spawn", "tank,1,4,5", "--spawn", "harvester,0,-1,2"]).spawn,
            [
                ("tank".to_string(), 1, (4, 5)),
                ("harvester".to_string(), 0, (-1, 2))
            ]
        );
        for bad in ["tank,1,4", "tank,256,4,5", ",1,4,5", "tank,1,4,5,6"] {
            assert_eq!(
                staged_err(&["--spawn", bad]),
                ArgError::InvalidSpawn(bad.into())
            );
        }
    }

    #[test]
    fn place_repeats_and_construct_needs_it() {
        let staging = staged(&[
            "--place",
            "factory,4,5",
            "--place",
            "refinery,10,5",
            "--construct",
            "40",
        ]);
        assert_eq!(
            staging.place,
            vec![("factory".into(), (4, 5)), ("refinery".into(), (10, 5))]
        );
        assert_eq!(staging.construct, Some(40));
        assert_eq!(
            staged_err(&["--place", "factory,4"]),
            ArgError::InvalidPlace("factory,4".into())
        );
        assert_eq!(
            staged_err(&["--construct", "40"]),
            ArgError::Needs("--construct", "--place")
        );
        assert_eq!(
            staged_err(&["--place", "factory,4,5", "--construct", "101"]),
            ArgError::InvalidConstruct("101".into())
        );
    }

    #[test]
    fn orders_repeat_and_need_a_selection() {
        assert_eq!(
            staged(&["--select", "1,1,2,2", "--order", "4,5", "--order", "6,7"]).orders,
            [(4, 5), (6, 7)]
        );
        assert_eq!(
            staged_err(&["--order", "4,5"]),
            ArgError::Needs("--order", "--select")
        );
    }
}
