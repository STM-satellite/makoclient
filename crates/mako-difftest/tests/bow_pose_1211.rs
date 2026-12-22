//! The drawn bow in the right hand against the item matrix the real 1.21.11 client built for
//! every recorded frame of a draw (scenario `1.21.11-hand-pose/03_bowd`).

use std::error::Error;

use mako_render::first_person::{Bobbing, HandPose, HandStyle, HandUse};

#[test]
fn a_drawn_bow_sits_where_the_real_client_puts_it_1_21_11() -> Result<(), Box<dyn Error>> {
    let mut frames = 0;
    for line in include_str!("../traces/1.21.11-hand-pose/bow.txt").lines() {
        if line.starts_with('#') {
            continue;
        }
        let numbers = line
            .split(' ')
            .map(str::parse::<f32>)
            .collect::<Result<Vec<_>, _>>()?;
        let [used, partial, matrix @ ..] = numbers.as_slice() else {
            return Err(format!("short line: {line}").into());
        };
        let drawn = used + partial;
        // The hand starts at the bottom when the use starts and rises 0.4 a tick.
        let at = |tick: f32| (0.4 * tick).min(1.0);
        let height = at(used - 1.0) + (at(*used) - at(used - 1.0)) * partial;
        let pose = HandPose {
            left: false,
            style: HandStyle::default(),
            lowered: 1.0 - height,
            swing: 0.0,
            bobbing: Bobbing::default(),
            using: HandUse::Bow { drawn },
            sway: [0.0; 2],
            pitch: 0.0,
        };
        let ours = pose.item_modern().transpose().to_cols_array();
        for (index, (ours, real)) in ours.iter().zip(matrix).enumerate() {
            assert!(
                (ours - real).abs() < 1e-4,
                "drawn {drawn}, value {index}: ours {ours}, real {real}"
            );
        }
        frames += 1;
    }
    assert!(frames > 20);
    Ok(())
}
