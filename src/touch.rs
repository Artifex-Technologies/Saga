//! A finger or the pen. Until Notes reads the pen itself (tablet-v2), the pen reaches it as the mouse (its tip the left button)
//! and a finger as a touch; egui's winit glue also makes the first finger on the screen move the pointer and press its left
//! button, right after the touch's own event: a touch that starts is followed by a pointer move and a press, one that moves by
//! a move, one that ends by a release and the pointer gone, one cancelled by the pointer gone. Those follow-ups are told apart
//! here from the pen's own events, so a press is known to be a finger's (`finger`), and every press counts (`gesture`).
//!
//! Palm rejection: while the pen (or a mouse button) is down, every touch is dropped with what egui made of it, so a hand
//! resting on the screen moves nothing; a touch that began then stays dropped until it ends. When the pen comes down on a
//! finger already there, that finger is dropped from then on.

use eframe::egui::{Event, PointerButton, TouchId, TouchPhase};
use std::collections::HashSet;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Follow {
    Moved,
    Press,
    Release,
    Gone,
}

fn follows(e: &Event, f: Follow) -> bool {
    matches!(
        (e, f),
        (Event::PointerMoved(_), Follow::Moved)
            | (Event::PointerButton { button: PointerButton::Primary, pressed: true, .. }, Follow::Press)
            | (Event::PointerButton { button: PointerButton::Primary, pressed: false, .. }, Follow::Release)
            | (Event::PointerGone, Follow::Gone)
    )
}

#[derive(Default)]
pub struct Touches {
    /// The pen (or a mouse button) is down.
    pen_down: bool,
    /// The touch egui turns into the pointer.
    pointer: Option<TouchId>,
    /// Touches dropped until they end.
    dropped: HashSet<u64>,
    /// The press now is a finger's.
    pub finger: bool,
    /// Counts the presses.
    pub gesture: u64,
}

impl Touches {
    /// This frame's input with the touches the pen rules out taken away, and what the presses in it were.
    pub fn filter(&mut self, events: &mut Vec<Event>) {
        let mut out = Vec::with_capacity(events.len());
        // what egui made of the last touch, still to come, and whether it goes
        let mut expect: Vec<Follow> = vec![];
        let mut drop_expected = false;
        for e in events.drain(..) {
            if let Some(&f) = expect.first() {
                if follows(&e, f) {
                    expect.remove(0);
                    if drop_expected {
                        continue;
                    }
                    if f == Follow::Press {
                        self.finger = true;
                        self.gesture += 1;
                    }
                    out.push(e);
                    continue;
                }
                expect.clear();
            }
            match &e {
                Event::Touch { id, phase, .. } => {
                    let id = *id;
                    if *phase == TouchPhase::Start && self.pen_down {
                        self.dropped.insert(id.0);
                    }
                    let drop = self.dropped.contains(&id.0);
                    let as_pointer = match phase {
                        TouchPhase::Start if self.pointer.is_none() => {
                            self.pointer = Some(id);
                            true
                        }
                        _ => self.pointer == Some(id),
                    };
                    if as_pointer {
                        expect = match phase {
                            TouchPhase::Start => vec![Follow::Moved, Follow::Press],
                            TouchPhase::Move => vec![Follow::Moved],
                            TouchPhase::End => vec![Follow::Release, Follow::Gone],
                            TouchPhase::Cancel => vec![Follow::Gone],
                        };
                        drop_expected = drop;
                    }
                    if matches!(phase, TouchPhase::End | TouchPhase::Cancel) {
                        self.dropped.remove(&id.0);
                        if as_pointer {
                            self.pointer = None;
                        }
                    }
                    if drop {
                        continue;
                    }
                }
                // the pen's (or the mouse's) own
                Event::PointerButton { button: PointerButton::Primary, pressed, .. } => {
                    self.pen_down = *pressed;
                    if *pressed {
                        self.finger = false;
                        self.gesture += 1;
                        // a finger already down is the hand: dropped from now on
                        if let Some(t) = self.pointer {
                            self.dropped.insert(t.0);
                        }
                    }
                }
                _ => {}
            }
            out.push(e);
        }
        *events = out;
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use eframe::egui::{pos2, Modifiers, Pos2, TouchDeviceId};

    pub fn touch(id: u64, phase: TouchPhase, at: Pos2) -> Vec<Event> {
        let mut v = vec![Event::Touch { device_id: TouchDeviceId(1), id: TouchId(id), phase, pos: at, force: None }];
        // what egui's winit glue adds for the touch it turns into the pointer (the first one down)
        let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        match phase {
            TouchPhase::Start => v.extend([Event::PointerMoved(at), button(true)]),
            TouchPhase::Move => v.push(Event::PointerMoved(at)),
            TouchPhase::End => v.extend([button(false), Event::PointerGone]),
            TouchPhase::Cancel => v.push(Event::PointerGone),
        }
        v
    }

    pub fn pen(pressed: bool, at: Pos2) -> Vec<Event> {
        vec![Event::PointerMoved(at), Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]
    }

    #[test]
    fn a_finger_is_told_from_the_pen() {
        let mut t = Touches::default();
        let mut e = touch(1, TouchPhase::Start, pos2(10.0, 10.0));
        t.filter(&mut e);
        assert_eq!(e.len(), 3, "a finger's events go through");
        assert!(t.finger && t.gesture == 1);
        let mut e = touch(1, TouchPhase::End, pos2(10.0, 10.0));
        t.filter(&mut e);
        let mut e = pen(true, pos2(5.0, 5.0));
        t.filter(&mut e);
        assert!(!t.finger && t.gesture == 2, "the pen's press is the pen's");
    }

    #[test]
    fn a_palm_is_ignored_while_the_pen_is_down() {
        let mut t = Touches::default();
        let mut e = pen(true, pos2(5.0, 5.0));
        t.filter(&mut e);
        // the palm comes down, moves and lifts, with the pen moving between
        let mut e = touch(7, TouchPhase::Start, pos2(300.0, 300.0));
        e.push(Event::PointerMoved(pos2(6.0, 6.0)));
        e.extend(touch(7, TouchPhase::Move, pos2(310.0, 300.0)));
        e.extend(touch(7, TouchPhase::End, pos2(310.0, 300.0)));
        t.filter(&mut e);
        assert_eq!(e, vec![Event::PointerMoved(pos2(6.0, 6.0))], "only the pen's move is left");
        assert!(!t.finger);
        let mut e = pen(false, pos2(6.0, 6.0));
        t.filter(&mut e);
        // after the pen is up, a finger is a finger again
        let mut e = touch(8, TouchPhase::Start, pos2(1.0, 1.0));
        t.filter(&mut e);
        assert_eq!(e.len(), 3);
        assert!(t.finger);
    }

    #[test]
    fn the_pen_on_a_resting_finger_drops_the_finger() {
        let mut t = Touches::default();
        let mut e = touch(3, TouchPhase::Start, pos2(1.0, 1.0));
        t.filter(&mut e);
        let mut e = pen(true, pos2(50.0, 50.0));
        t.filter(&mut e);
        assert!(!t.finger);
        let mut e = touch(3, TouchPhase::Move, pos2(2.0, 2.0));
        e.extend(touch(3, TouchPhase::End, pos2(2.0, 2.0)));
        t.filter(&mut e);
        assert!(e.is_empty(), "{e:?}");
    }
}
