//! Which clicks a block or the held item takes, against the real client's
//! (`1.21.11-block-use-probe`, every 997th state with thirty items).

use std::collections::HashMap;
use std::error::Error;

use mako_physics_v774::{Click, click_on};

const RECORD: &str = include_str!("../traces/1.21.11-block-probe/clicks.txt");

#[test]
fn taken_clicks_match_1_21_11() -> Result<(), Box<dyn Error>> {
    let mut clicks = 0;
    for line in RECORD.lines() {
        let mut fields = line.split('|');
        let (name, properties, item, theirs) = (
            fields.next().ok_or("name")?,
            fields.next().ok_or("properties")?,
            fields.next().ok_or("item")?,
            fields.next().ok_or("outcome")?,
        );
        let properties: HashMap<&str, &str> = properties
            .split(',')
            .filter_map(|p| p.split_once('='))
            .collect();
        let ours = click_on(
            name,
            |key| properties.get(key).copied(),
            (item != "-").then_some(item),
        );
        let theirs = match theirs {
            "S" => Some(Click::Swing),
            "C" => Some(Click::Consume),
            "V" => Some(Click::ServerSwing),
            _ => None,
        };
        assert_eq!(ours, theirs, "{line}");
        clicks += 1;
    }
    assert!(clicks > 800, "{clicks}");
    Ok(())
}
