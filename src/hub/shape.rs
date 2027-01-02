use kebbie_hub_protocol::{Board, Group};
use serde::Deserialize;

// The board shape the pinned protocol speaks; a pin that moves without a reduction for its new shape fails pins_match_the_shape_reductions_were_written_for.
pub const SPEAKS: u32 = 1;

// A hub that names no board shape serves an app from before the shapes were counted, which reads shape 0.
#[derive(Debug, Default, Deserialize)]
pub struct Reads {
    #[serde(default)]
    pub board: u32,
    #[serde(default)]
    pub retracts: bool,
}

pub fn reduce(mut board: Board, reads: u32) -> Board {
    if reads < 1 {
        for item in &mut board.items {
            if item.group == Group::ToCheck {
                item.group = Group::NeedsYou;
            }
            for question in item.kebbie_questions.iter_mut().flatten() {
                question.check = None;
            }
        }
    }
    board
}

pub fn left_out(reads: u32) -> Option<&'static str> {
    (reads < SPEAKS).then_some("The hub's app reads an older board: a check after a push shows under Needs you, without what the task ran, until the hub updates.")
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::BTreeMap;

    use super::*;

    const WRITTEN_FOR: &str = "867819ddfe80798340fbdcd444ded2efdf10ec8f";
    use crate::hub::board::{Seen, build};

    pub(crate) fn to_check() -> Board {
        let mut item = crate::status::tests::task(Some("idle"), Some("ready"), 0);
        crate::status::tests::in_phase(&mut item, crate::phase::Phase::NeedsYou(crate::phase::Why::Verify));
        item.check = Some(crate::verify_after::Held { what: "the refunds page shows totals on your phone".to_string(), why: Some("only your iPhone renders them".to_string()), landed: Some("abc1234 Add refunds".to_string()), ran: vec![crate::verify_after::Ran { command: "curl -s https://app.example".to_string(), exit: Some(0) }], ..Default::default() });
        let address = crate::peers::address(&item.name, &item.place);
        let asked = crate::kebbie_questions::Asked { id: "kq-1".to_string(), address: address.clone(), kind: crate::kebbie_questions::Kind::Solved, text: "billing is out. Check: the refunds page shows totals on your phone.".to_string(), stage: None, at: 9 };
        let mut needs_you = crate::status::tests::task(Some("blocked"), Some("needs-you"), 0);
        needs_you.name = "refunds".to_string();
        build(&[item, needs_you], &[], Vec::new(), None, &Seen { kebbie: BTreeMap::from([(address, vec![asked])]), ..Seen::default() })
    }

    fn read_by_shape_zero(board: &Board) -> Result<(), String> {
        let read: kebbie_hub_protocol_baseline::Board = serde_json::from_value(serde_json::to_value(board).unwrap()).map_err(|error| error.to_string())?;
        read.check().map_err(str::to_string)
    }

    #[test]
    fn a_board_with_a_check_waiting_on_the_user_is_unreadable_by_the_app_before_shape_one() {
        let board = to_check();
        assert_eq!(board.items[0].group, Group::ToCheck);
        assert!(board.items[0].kebbie_questions.as_ref().unwrap()[0].check.is_some());
        assert!(read_by_shape_zero(&board).is_err(), "the fault: the hub's older app throws the whole board out");
    }

    #[test]
    fn a_board_reduced_to_the_shape_the_hub_reads_opens_in_that_app_and_keeps_everything_else() {
        let board = to_check();
        let reduced = reduce(board.clone(), 0);
        read_by_shape_zero(&reduced).unwrap();
        assert_eq!(reduced.items[0].group, Group::NeedsYou, "the check waits on the user, so it goes out as Needs you");
        assert!(reduced.items[0].kebbie_questions.as_ref().unwrap()[0].check.is_none());
        assert_eq!(reduced.items[1], board.items[1], "a task the shape does not touch goes out as it is");
        assert_eq!(reduce(board.clone(), SPEAKS), board, "a hub that reads this shape gets the whole board");
        assert!(left_out(0).is_some() && left_out(SPEAKS).is_none());
    }

    #[test]
    fn a_hub_that_names_no_board_shape_reads_shape_zero() {
        assert_eq!(serde_json::from_str::<Reads>(r#"{"signup":"open","plans":false,"needs_setup":false}"#).unwrap().board, 0);
        assert_eq!(serde_json::from_str::<Reads>(r#"{"signup":"open","plans":false,"needs_setup":false,"board":1}"#).unwrap().board, 1);
    }

    #[test]
    fn pins_match_the_shape_reductions_were_written_for() {
        let manifest = include_str!("../../Cargo.toml");
        let pins: Vec<&str> = manifest.lines().filter(|line| line.starts_with("kebbie-hub") && !line.starts_with("kebbie-hub-protocol-baseline")).filter_map(|line| line.split("rev = \"").nth(1)?.split('"').next()).collect();
        assert_eq!(pins.len(), 4, "{manifest}");
        assert!(pins.iter().all(|pin| *pin == WRITTEN_FOR), "a new hub pin may speak a board shape the live app rejects: add its reduction to hub::shape, raise SPEAKS, then WRITTEN_FOR; pins {pins:?}");
    }
}
