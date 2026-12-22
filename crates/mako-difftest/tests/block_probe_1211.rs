//! The real client's per-position answers (`1.21.11-block-probe`): the position's number, where
//! plants sit inside their cell and which of a block's listed models it shows.

use std::collections::HashMap;
use std::error::Error;

use mako_world_v774::position::{JavaRandom, block_offset, position_seed};

type Result = std::result::Result<(), Box<dyn Error>>;

const RECORD: &str = include_str!("../traces/1.21.11-block-probe/position.txt");

#[test]
fn positions_decide_offsets_and_models_like_1_21_11() -> Result {
    let mut positions = Vec::new();
    let (mut offsets, mut picked) = (0, 0);
    for line in RECORD.lines() {
        let mut words = line.split(' ');
        match words.next().ok_or("empty line")? {
            "seed" => {
                let mut number = || words.next().ok_or("short seed line");
                let at = [
                    number()?.parse::<i32>()?,
                    number()?.parse::<i32>()?,
                    number()?.parse::<i32>()?,
                ];
                assert_eq!(
                    position_seed(at[0], at[1], at[2]),
                    number()?.parse::<i64>()?,
                    "seed at {at:?}"
                );
                positions.push(at);
            }
            "offset" => {
                let name = words.next().ok_or("name")?;
                let values = words.next().ok_or("values")?;
                for (at, value) in positions.iter().zip(values.split(',')) {
                    let theirs = value
                        .split(':')
                        .map(str::parse)
                        .collect::<std::result::Result<Vec<f64>, _>>()?;
                    assert_eq!(
                        block_offset(name, at[0], at[2]).to_vec(),
                        theirs,
                        "{name} at {at:?}"
                    );
                    offsets += 1;
                }
            }
            "picks" => {
                let name = words.next().ok_or("name")?;
                let total: i32 = words.next().ok_or("total")?.parse()?;
                // Fire and the chorus plant combine several lists with their own weights.
                if matches!(name, "fire" | "soul_fire" | "chorus_plant") {
                    continue;
                }
                let multipart = name == "bamboo";
                let mut models = HashMap::new();
                let mut seen = HashMap::new();
                for (at, word) in positions.iter().zip(words) {
                    let theirs: i32 = word.parse()?;
                    let mut seed = position_seed(at[0], at[1], at[2]);
                    if multipart {
                        seed = JavaRandom::new(seed).next_long();
                    }
                    let ours = JavaRandom::new(seed).next_int(total);
                    // Stone's record holds the place in its list; the others number the
                    // models as they were first seen.
                    if name == "stone" {
                        assert_eq!(ours, theirs, "stone at {at:?}");
                    }
                    assert_eq!(
                        *models.entry(ours).or_insert(theirs),
                        theirs,
                        "{name} {at:?}"
                    );
                    assert_eq!(*seen.entry(theirs).or_insert(ours), ours, "{name} {at:?}");
                    picked += 1;
                }
                assert_eq!(seen.len(), total as usize, "{name}");
            }
            other => return Err(format!("unknown record {other}").into()),
        }
    }
    assert!(
        offsets == 37 * positions.len() && picked == 35 * positions.len(),
        "{offsets} {picked}"
    );
    Ok(())
}
