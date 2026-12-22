//! The outline of block states against the real client's (`1.21.11-block-probe`, every 17th
//! state of the game).

use std::collections::HashMap;
use std::error::Error;

use mako_physics_v774::outline;

const RECORD: &str = include_str!("../traces/1.21.11-block-probe/outlines.txt");

#[test]
fn block_outlines_match_1_21_11() -> Result<(), Box<dyn Error>> {
    let mut states = 0;
    for line in RECORD.lines() {
        let mut fields = line.split('|');
        let (name, properties, theirs) = (
            fields.next().ok_or("name")?,
            fields.next().ok_or("properties")?,
            fields.next().ok_or("boxes")?,
        );
        let properties: HashMap<&str, &str> = properties
            .split(',')
            .filter_map(|p| p.split_once('='))
            .collect();
        let shape = outline::find(name, |key| properties.get(key).copied())
            .ok_or_else(|| format!("no outline for {name}"))?;
        let theirs = theirs
            .split(';')
            .filter(|one| !one.is_empty())
            .map(|one| one.split(',').map(str::parse).collect())
            .collect::<Result<Vec<Vec<f64>>, _>>()?;
        let ours: Vec<Vec<f64>> = outline::boxes(shape).iter().map(|b| b.to_vec()).collect();
        assert_eq!(ours, theirs, "{line}");
        states += 1;
    }
    assert!(states > 1700, "{states}");
    Ok(())
}
