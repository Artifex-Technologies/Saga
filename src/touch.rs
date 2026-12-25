//! A finger or the pen. A finger reaches Notes as a touch; egui's winit glue also makes the first finger on the screen move the
//! pointer and press its left button, right after the touch's own event: a touch that starts is followed by a pointer move and
//! a press, one that moves by a move, one that ends by a release and the pointer gone, one cancelled by the pointer gone. Those
//! follow-ups are told apart here from the mouse's pointer events (the pen's too, where the compositor has no tablet-v2; else
//! pen.rs adds its own afterwards), so a press is known to be a finger's (`finger`), and every press counts (`gesture`).
//!
//! Palm rejection: while the pen is near, or it (or a mouse button) is down, every touch is dropped with what egui made of it,
//! so a hand resting on the screen moves nothing; a touch that began then stays dropped until it ends. A finger already there
//! when the pen comes is dropped from then on, and what it had begun on the page is taken back (`palm`).

use eframe::egui::{vec2, Event, Modifiers, PointerButton, Pos2, TouchId, TouchPhase};
use std::collections::HashMap;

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
    /// The touch egui turns into the pointer, and where it is.
    pointer: Option<(TouchId, Pos2)>,
    /// Touches dropped until they end, and whether egui knows of them (they began before the pen came).
    dropped: HashMap<u64, bool>,
    /// The press now is a finger's.
    pub finger: bool,
    /// Counts the presses.
    pub gesture: u64,
    /// The pen came near this frame, and the finger that pressed before it is the hand: what it began is taken back.
    pub palm: bool,
}

/// The pointer egui made of a finger ends, and not as a tap: it goes a little way off and back first.
fn let_go(at: Pos2) -> [Event; 4] {
    let up = Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE };
    [Event::PointerMoved(at + vec2(50.0, 0.0)), Event::PointerMoved(at), up, Event::PointerGone]
}

impl Touches {
    /// The pen's (or the mouse's) press.
    pub fn pressed(&mut self) {
        self.finger = false;
        self.gesture += 1;
    }

    /// This frame's input with the touches the pen (`near` or down) rules out taken away, and what the presses in it were.
    pub fn filter(&mut self, events: &mut Vec<Event>, near: bool) {
        let mut out = Vec::with_capacity(events.len());
        self.palm = false;
        if let Some((t, at)) = self.pointer.filter(|(t, _)| near && !self.dropped.contains_key(&t.0)) {
            self.dropped.insert(t.0, true);
            self.palm = true;
            out.extend(let_go(at));
        }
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
                Event::Touch { device_id, id, phase, pos, .. } => {
                    let id = *id;
                    if *phase == TouchPhase::Start && (near || self.pen_down) {
                        self.dropped.insert(id.0, false);
                    }
                    let drop = self.dropped.get(&id.0).copied();
                    let as_pointer = match self.pointer {
                        None => *phase == TouchPhase::Start,
                        Some((p, _)) => p == id,
                    };
                    if as_pointer {
                        expect = match phase {
                            TouchPhase::Start => vec![Follow::Moved, Follow::Press],
                            TouchPhase::Move => vec![Follow::Moved],
                            TouchPhase::End => vec![Follow::Release, Follow::Gone],
                            TouchPhase::Cancel => vec![Follow::Gone],
                        };
                        drop_expected = drop.is_some();
                        self.pointer = Some((id, *pos));
                    }
                    if matches!(phase, TouchPhase::End | TouchPhase::Cancel) {
                        self.dropped.remove(&id.0);
                        if as_pointer {
                            self.pointer = None;
                        }
                    }
                    if let Some(known) = drop {
                        // (egui would think for ever that the finger is still there)
                        if known && matches!(phase, TouchPhase::End | TouchPhase::Cancel) {
                            out.push(Event::Touch { device_id: *device_id, id, phase: TouchPhase::Cancel, pos: *pos, force: None });
                        }
                        continue;
                    }
                }
                // the pen's (or the mouse's) own
                Event::PointerButton { button: PointerButton::Primary, pressed, .. } => {
                    self.pen_down = *pressed;
                    if *pressed {
                        self.pressed();
                        // a finger already down is the hand: dropped from now on
                        if let Some((t, _)) = self.pointer {
                            self.dropped.entry(t.0).or_insert(true);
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
        t.filter(&mut e, false);
        assert_eq!(e.len(), 3, "a finger's events go through");
        assert!(t.finger && t.gesture == 1);
        let mut e = touch(1, TouchPhase::End, pos2(10.0, 10.0));
        t.filter(&mut e, false);
        let mut e = pen(true, pos2(5.0, 5.0));
        t.filter(&mut e, false);
        assert!(!t.finger && t.gesture == 2, "the pen's press is the pen's");
    }

    #[test]
    fn a_palm_is_ignored_while_the_pen_is_down() {
        let mut t = Touches::default();
        let mut e = pen(true, pos2(5.0, 5.0));
        t.filter(&mut e, false);
        // the palm comes down, moves and lifts, with the pen moving between
        let mut e = touch(7, TouchPhase::Start, pos2(300.0, 300.0));
        e.push(Event::PointerMoved(pos2(6.0, 6.0)));
        e.extend(touch(7, TouchPhase::Move, pos2(310.0, 300.0)));
        e.extend(touch(7, TouchPhase::End, pos2(310.0, 300.0)));
        t.filter(&mut e, false);
        assert_eq!(e, vec![Event::PointerMoved(pos2(6.0, 6.0))], "only the pen's move is left");
        assert!(!t.finger);
        let mut e = pen(false, pos2(6.0, 6.0));
        t.filter(&mut e, false);
        // after the pen is up, a finger is a finger again
        let mut e = touch(8, TouchPhase::Start, pos2(1.0, 1.0));
        t.filter(&mut e, false);
        assert_eq!(e.len(), 3);
        assert!(t.finger);
    }

    #[test]
    fn the_pen_on_a_resting_finger_drops_the_finger() {
        let mut t = Touches::default();
        let mut e = touch(3, TouchPhase::Start, pos2(1.0, 1.0));
        t.filter(&mut e, false);
        let mut e = pen(true, pos2(50.0, 50.0));
        t.filter(&mut e, false);
        assert!(!t.finger);
        let mut e = touch(3, TouchPhase::Move, pos2(2.0, 2.0));
        e.extend(touch(3, TouchPhase::End, pos2(2.0, 2.0)));
        t.filter(&mut e, false);
        assert!(matches!(e[..], [Event::Touch { phase: TouchPhase::Cancel, .. }]), "only that it is gone: {e:?}");
    }

    /// While the pen is near, fingers and the palm do nothing, its tip up or down; when it has gone they are fingers again.
    #[test]
    fn a_palm_is_ignored_while_the_pen_is_near() {
        let mut t = Touches::default();
        let hover = Event::PointerMoved(pos2(5.0, 5.0));
        let mut e = touch(7, TouchPhase::Start, pos2(300.0, 300.0));
        e.push(hover.clone());
        t.filter(&mut e, true);
        assert_eq!(e, [hover], "only the pen's move is left");
        assert!(!t.finger && !t.palm && t.gesture == 0);
        // the pen gone, the hand still there: it stays the hand until it lifts
        let mut e = touch(7, TouchPhase::Move, pos2(310.0, 300.0));
        e.extend(touch(7, TouchPhase::End, pos2(310.0, 300.0)));
        t.filter(&mut e, false);
        assert!(e.is_empty(), "{e:?}");
        let mut e = touch(8, TouchPhase::Start, pos2(1.0, 1.0));
        t.filter(&mut e, false);
        assert!(e.len() == 3 && t.finger, "a finger again");
    }

    /// The hand was there first: what egui made of it ends when the pen comes, not as a tap, and it is called the palm once.
    #[test]
    fn the_pen_coming_near_ends_what_the_hand_began() {
        let mut t = Touches::default();
        let at = pos2(40.0, 40.0);
        t.filter(&mut touch(3, TouchPhase::Start, at), false);
        assert!(t.finger && !t.palm);
        let mut e = touch(3, TouchPhase::Move, at);
        t.filter(&mut e, true);
        assert!(t.palm);
        let ends = |e: &Event| matches!(e, Event::PointerButton { button: PointerButton::Primary, pressed: false, .. });
        assert!(e.iter().filter(|e| ends(e)).count() == 1 && e.last() == Some(&Event::PointerGone), "{e:?}");
        let off = e.iter().any(|e| matches!(e, Event::PointerMoved(p) if p.distance(at) > 10.0));
        assert!(off, "it went away from where it pressed: no tap");
        let mut e = touch(3, TouchPhase::Move, at);
        t.filter(&mut e, true);
        assert!(e.is_empty() && !t.palm, "{e:?}");
        let mut e = touch(3, TouchPhase::End, at);
        t.filter(&mut e, true);
        assert!(matches!(e[..], [Event::Touch { phase: TouchPhase::Cancel, .. }]), "egui hears that it lifted: {e:?}");
    }
}
