use super::*;
use crate::ui::board::Hit;

#[test]
fn the_travelling_frame_is_wiped_when_it_has_arrived() {
    let zone = Zone::Play;
    let goal = Rect::new(400., 100., 200., 60.);
    let board = Board {
        gold: Some(zone),
        hits: vec![Hit {
            zone,
            bounds: goal,
            label: "Play".into(),
        }],
        ..Board::default()
    };
    // The last picture was at 0.13 seconds, with the frame a little before its goal.
    let mut glide = Glide {
        to: Some((zone, goal)),
        from: Some(Rect::new(100., 100., 200., 60.)),
        since: 0.,
        painted: true,
    };
    let again = glide.area(0.15).expect("one more picture");
    assert!(again.x < 400. && again.max_x() > 600.);
    glide.paint(&board, 0.15);
    assert!(glide.area(0.16).is_none(), "and no more than one");
}
