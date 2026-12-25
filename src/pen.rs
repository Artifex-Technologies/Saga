//! The pen, read by Saga itself. winit knows no pens: to a program that asks for nothing else, a Wayland compositor gives the pen
//! as the pointer, without its pressure, its tilt or which end is down. With tablet-v2 (zwp_tablet_manager_v2) a program that
//! asks for the seat's tablets hears the pen as a pen, and nothing of it as the pointer.
//!
//! **Beside winit.** The window's Wayland connection is winit's. What this module makes on it is in an event queue of its own,
//! read by a thread of its own, as libwayland means a connection to be shared (`prepare_read`, then `read`: whoever reads puts
//! each event in its queue). The thread sleeps in poll(2) until something comes, hands over what the pen did (`Heard`, one for
//! each of the pen's frames) and asks for a frame to be drawn.
//!
//! **Only while a page is drawn on** (`Pen::take`): the thread, and what it asked the compositor for, are there while a page with
//! the Draw switch on is in front. Otherwise nothing is, and the pen is the compositor's pointer, as in any program. Giving it back
//! takes an answer of the compositor's (`Desk::give_back`); the thread waits for that, never the window.
//!
//! **What egui sees** (`Pen::give`): the pen's place, tip and side buttons as its own pointer events, so menus, buttons and
//! scroll bars work with the pen as with the mouse. The pressure and tilt of each move go beside them to the page (`InHand`).
//!
//! On X11, and where the compositor offers no tablet-v2, nothing of this runs and the pen is the pointer as before.

use eframe::egui::{self, pos2, vec2, CursorIcon, Event, Modifiers, PointerButton, Pos2, Vec2};
use eframe::wgpu::rwh::{HasDisplayHandle, RawDisplayHandle};
use std::collections::VecDeque;
use std::ffi::c_void;
use std::fs::File;
use std::io::{ErrorKind, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::ptr::NonNull;
use std::sync::{Arc, LazyLock, Mutex};
use wayland_client::{
    backend::{
        protocol::{Interface, Message, MessageDesc},
        smallvec::smallvec,
        Backend, ObjectId, WaylandError,
    },
    event_created_child,
    protocol::{wl_callback::WlCallback, wl_registry, wl_registry::WlRegistry, wl_seat::WlSeat},
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum,
};
use wayland_protocols::wp::cursor_shape::v1::client::{
    wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1},
    wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
};
use wayland_protocols::wp::tablet::zv2::client::{
    zwp_tablet_manager_v2::ZwpTabletManagerV2,
    zwp_tablet_pad_group_v2::{self, ZwpTabletPadGroupV2},
    zwp_tablet_pad_ring_v2::ZwpTabletPadRingV2,
    zwp_tablet_pad_strip_v2::ZwpTabletPadStripV2,
    zwp_tablet_pad_v2::{self, ZwpTabletPadV2},
    zwp_tablet_seat_v2::{self, ZwpTabletSeatV2},
    zwp_tablet_tool_v2::{self, ZwpTabletToolV2},
    zwp_tablet_v2::ZwpTabletV2,
};

/// How the pen is pressed at one place: how hard (0 to 1; none: a tool that cannot tell) and how far it leans (degrees along x
/// and y from upright).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Press {
    pub hard: Option<f32>,
    pub tilt: Vec2,
}

/// What one tool does, as of one of its frames.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Heard {
    /// Which tool: the pen's two ends are two.
    pub tool: u32,
    pub eraser: bool,
    /// Near the glass, over the window; else it has just gone.
    pub near: bool,
    /// Where, in the window's points as the desktop counts them.
    pub at: Pos2,
    pub press: Press,
    /// The tip and the two side buttons that are down.
    pub down: [bool; 3],
}

/// What the tip and the side buttons are to egui: the same buttons the compositor makes of them for other programs.
const BUTTONS: [PointerButton; 3] = [PointerButton::Primary, PointerButton::Secondary, PointerButton::Middle];

/// The pen as the page sees it this frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InHand {
    pub near: bool,
    /// It is the eraser end.
    pub eraser: bool,
    /// How it was pressed at each move of the pointer in this frame's input (none: the mouse moved, or a finger).
    pub moves: Vec<Option<Press>>,
}

/// What the reading thread and the window share.
#[derive(Default)]
struct Link {
    asked: Mutex<Asked>,
    heard: Mutex<VecDeque<Heard>>,
    /// The tool near the glass, to set how the pointer looks for it.
    look: Mutex<Option<Look>>,
}

/// What the window asks of the thread. It writes it here and then wakes the thread, which first takes in that it was woken and
/// then looks here: so nothing is asked in vain.
#[derive(Clone, Copy, Default)]
struct Asked {
    /// The pen is to be read.
    read: bool,
    /// It was let go since the thread last looked. (`read` can be true again by now.)
    let_go: bool,
    /// The window closes.
    end: bool,
    /// The thread's own word: all is given back, and it looks here no more.
    over: bool,
}

struct Look {
    tool: ZwpTabletToolV2,
    shape: Option<WpCursorShapeDeviceV1>,
    serial: u32,
}

impl Link {
    fn tell(&self, h: Heard) {
        // (held until it is told: what is let go is not heard of afterwards)
        let asked = self.asked.lock().unwrap();
        if !asked.read {
            return;
        }
        let mut heard = self.heard.lock().unwrap();
        let hovers = |o: &Heard| o.tool == h.tool && o.near && o.down == [false; 3];
        // of a pen in the air only where it came to it and where it is now count
        if hovers(&h) && heard.len() > 1 && heard.range(heard.len() - 2..).all(hovers) {
            heard.pop_back();
        }
        heard.push_back(h);
    }
}

/// The thread that reads, and the eventfd that wakes it. When it has ended it has the connection's side of it all, for the next
/// one (None: no tablet-v2 here, or the compositor is gone).
struct Reader {
    wake: Arc<File>,
    thread: std::thread::JoinHandle<Option<Desk>>,
}

#[derive(Default)]
pub struct Pen {
    link: Arc<Link>,
    /// What egui was told last (none: no pen near).
    now: Option<Heard>,
    /// The pen moved egui's pointer last, not the mouse.
    leads: bool,
    /// It was given back while near: egui's pointer goes with it, until the compositor's is there.
    gone: bool,
    in_hand: InHand,
    /// How the pointer was last asked to look, and for which coming of the pen.
    looks: Option<(u32, CursorIcon)>,
    /// The window's Wayland display; none: not on Wayland, without tablet-v2, or the window is closing.
    display: Option<NonNull<c_void>>,
    reader: Option<Reader>,
}

impl Pen {
    /// The pen of the window behind `handle`, not taken yet.
    pub fn of(handle: &impl HasDisplayHandle) -> Pen {
        let display = match handle.display_handle().map(|h| h.as_raw()) {
            Ok(RawDisplayHandle::Wayland(w)) => Some(w.display),
            _ => None,
        };
        let mut pen = Pen::default();
        pen.display = display;
        pen
    }

    /// The pen is Saga's (`want`), or the compositor's pointer again; changed only while nothing of it is down.
    pub fn take(&mut self, want: bool, ctx: &egui::Context) {
        let Some(display) = self.display else { return };
        let asked = *self.link.asked.lock().unwrap();
        if self.reader.as_ref().is_some_and(|r| r.thread.is_finished()) && !asked.over {
            // no tablet-v2 here, or the compositor is gone
            return self.end();
        }
        if want == asked.read || self.now.is_some_and(|n| n.down != [false; 3]) {
            return;
        }
        self.ask(|a| (a.read, a.let_go) = (want, a.let_go || !want));
        if !want {
            self.gone = self.now.take().is_some() && self.leads;
            ctx.request_repaint();
        } else if self.link.asked.lock().unwrap().over || self.reader.is_none() {
            let old = self.reader.take().and_then(|r| r.thread.join().ok().flatten());
            let desk = old.unwrap_or_else(|| Desk::new(display, self.link.clone(), ctx.clone()));
            *self.link.asked.lock().unwrap() = Asked { read: true, ..Asked::default() };
            self.reader = start(desk);
        }
    }

    /// Asks something of the thread. What the pen did until then is of no interest once it is let go.
    fn ask(&self, what: impl FnOnce(&mut Asked)) {
        let mut asked = self.link.asked.lock().unwrap();
        what(&mut asked);
        if !asked.read {
            self.link.heard.lock().unwrap().clear();
        }
        drop(asked);
        if let Some(r) = &self.reader {
            let _ = (&*r.wake).write(&1u64.to_ne_bytes());
        }
    }

    /// The end of it, before the window's connection is closed: the thread is gone then. It does not wait for the compositor.
    pub fn end(&mut self) {
        self.ask(|a| a.end = true);
        if let Some(desk) = self.reader.take().and_then(|r| r.thread.join().ok().flatten()) {
            // The compositor may not have read yet that all this is given back, and what it still sends needs its objects. They go
            // with the connection.
            std::mem::forget((desk.queue, desk.conn));
        }
        self.display = None;
    }

    /// The pen is near the page, or was a moment ago and egui has not been told yet, or comes there now.
    pub fn is_near(&self) -> bool {
        self.now.is_some() || self.link.heard.lock().unwrap().iter().any(|h| h.near)
    }

    /// More of what the pen did waits for the next frame (`give`).
    pub fn waits(&self) -> bool {
        !self.link.heard.lock().unwrap().is_empty()
    }

    /// What the pen did since the last frame, as egui's pointer events among those in `events` (`zoom`: egui's own zoom of the
    /// window; `held`: it thinks the pointer's button is down). At most one press or release goes in, so that a quick tap is both
    /// to every control; the rest waits. True when its tip came down.
    pub fn give(&mut self, zoom: f32, modifiers: Modifiers, held: bool, events: &mut Vec<Event>) -> bool {
        let before = self.now;
        let (mut pens, mut presses) = (vec![], vec![]);
        let mut heard = self.link.heard.lock().unwrap();
        let mut pressed = false;
        while let Some(&h) = heard.front() {
            let same = self.now.is_none_or(|n| n.tool == h.tool);
            if !h.near && (self.now.is_none() || !same) {
                heard.pop_front();
                continue;
            }
            // another tool, or none: what the last one held is let go
            let stays = h.near && same;
            let was = self.now.unwrap_or(Heard { down: [false; 3], ..h });
            let down = if stays { h.down } else { [false; 3] };
            if down != was.down && std::mem::replace(&mut pressed, true) {
                break;
            }
            // (a press is told with the place and the pressure it came with)
            if stays && (self.now.is_none() || was != h) {
                pens.push(Event::PointerMoved((h.at.to_vec2() / zoom).to_pos2()));
                presses.push(Some(h.press));
                self.leads = true;
            }
            let pos = (if stays { h.at } else { was.at }.to_vec2() / zoom).to_pos2();
            for (k, button) in BUTTONS.into_iter().enumerate().filter(|(k, _)| was.down[*k] != down[*k]) {
                pens.push(Event::PointerButton { pos, button, pressed: down[k], modifiers });
            }
            self.now = stays.then_some(h);
            if !h.near && std::mem::take(&mut self.leads) {
                pens.push(Event::PointerGone);
            }
            if stays || !h.near {
                heard.pop_front();
            }
        }
        if std::mem::take(&mut self.gone) {
            events.insert(0, Event::PointerGone);
        }
        if before.is_some() {
            // The compositor's pointer left the window as the pen came (told late, maybe), and is there again when the pen has
            // gone: what is told of it comes after what the pen did. While the pen holds something, a nudged mouse does not
            // pull at it.
            let holds = |n: Option<Heard>| n.is_some_and(|n| n.down != [false; 3]);
            let pulls = holds(before) && holds(self.now);
            let mut there = false;
            events.retain(|e| match e {
                Event::PointerMoved(_) => std::mem::replace(&mut there, true) || !pulls,
                Event::PointerGone => there,
                _ => true,
            });
        }
        let others = events.iter().filter(|e| matches!(e, Event::PointerMoved(_))).count();
        self.in_hand.moves = vec![None; others];
        if before.is_some() {
            self.leads &= others == 0;
            events.splice(0..0, pens);
            self.in_hand.moves.splice(0..0, presses);
        } else {
            // The compositor's pointer has left, and does not let go here any more of what it held (moving the window by its
            // title strip, a compositor keeps the release).
            let lets_go = |e: &Event| matches!(e, Event::PointerButton { button: PointerButton::Primary, pressed: false, .. });
            if let (Some(n), true) = (self.now, held && !events.iter().any(lets_go)) {
                let pos = (n.at.to_vec2() / zoom).to_pos2();
                events.push(Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, modifiers });
            }
            events.extend(pens);
            self.in_hand.moves.extend(presses);
        }
        self.in_hand.near = self.now.is_some();
        self.in_hand.eraser = self.now.is_some_and(|n| n.eraser);
        self.now.is_some_and(|n| n.down[0]) && !before.is_some_and(|n| n.down[0])
    }

    pub fn in_hand(&self) -> &InHand {
        &self.in_hand
    }

    /// How the pointer looks where the pen is: as egui would have the mouse's. The compositor draws it, and shows an arrow until
    /// it is told.
    pub fn look(&mut self, icon: CursorIcon) {
        let look = self.link.look.lock().unwrap();
        let Some(Look { tool, shape: Some(shape), serial }) = look.as_ref() else { return };
        if self.looks != Some((*serial, icon)) {
            self.looks = Some((*serial, icon));
            // (sent with the window's next frame)
            match shape_of(icon) {
                Some(s) => shape.set_shape(*serial, s),
                None => tool.set_cursor(*serial, None, 0, 0),
            }
        }
    }

    /// What the thread would hand over (the tests' pen).
    #[cfg(test)]
    pub fn hear(&self, h: Heard) {
        self.link.asked.lock().unwrap().read = true;
        self.link.tell(h);
    }
}

impl Drop for Pen {
    fn drop(&mut self) {
        self.end();
    }
}

/// egui's pointer as the compositor names it; None: none is drawn.
fn shape_of(icon: CursorIcon) -> Option<Shape> {
    Some(match icon {
        CursorIcon::None => return None,
        CursorIcon::PointingHand => Shape::Pointer,
        CursorIcon::Text => Shape::Text,
        CursorIcon::Crosshair => Shape::Crosshair,
        CursorIcon::Grab => Shape::Grab,
        CursorIcon::Grabbing => Shape::Grabbing,
        CursorIcon::NotAllowed | CursorIcon::NoDrop => Shape::NotAllowed,
        CursorIcon::ResizeHorizontal | CursorIcon::ResizeColumn => Shape::EwResize,
        CursorIcon::ResizeVertical | CursorIcon::ResizeRow => Shape::NsResize,
        _ => Shape::Default,
    })
}

/// The thread for `desk`; None when the system has no more of them.
fn start(desk: Desk) -> Option<Reader> {
    // SAFETY: a new descriptor, given to one owner.
    let wake = Arc::new(match unsafe { libc::eventfd(0, libc::EFD_CLOEXEC) } {
        -1 => return None,
        fd => unsafe { File::from_raw_fd(fd) },
    });
    let woken = wake.clone();
    let thread = std::thread::Builder::new().name("notes-pen".into()).spawn(move || desk.listen(&woken)).ok()?;
    Some(Reader { wake, thread })
}

// ---------------------------------------------------------------- the thread's side: the compositor

/// What Saga has of the compositor's for the pen, and the event queue it is in.
struct Desk {
    /// Dropped before the connection's share is.
    queue: Option<EventQueue<Desk>>,
    conn: Connection,
    link: Arc<Link>,
    ctx: egui::Context,
    manager: Option<ZwpTabletManagerV2>,
    shapes: Option<WpCursorShapeManagerV1>,
    seats: Vec<Seat>,
    tablets: Vec<ZwpTabletV2>,
    tools: Vec<Tool>,
    /// What is of no use any more: given back when nobody reads (`read`).
    away: Vec<Box<dyn FnOnce() + Send>>,
    /// The tablet seats given back, until the compositor has said that it knows (`answered`).
    leaving: Vec<ZwpTabletSeatV2>,
    answered: bool,
    /// The compositor has told all it offers.
    listed: bool,
    /// Something new for the window.
    news: bool,
}

struct Seat {
    name: u32,
    seat: WlSeat,
    tablets: Option<ZwpTabletSeatV2>,
}

struct Tool {
    tool: ZwpTabletToolV2,
    shape: Option<WpCursorShapeDeviceV1>,
    now: Heard,
}

/// Which answer of the compositor's: it has listed all it offers, or it knows that the tablet seats are given back.
enum Answer {
    Listed,
    Left,
}

impl Desk {
    fn new(display: NonNull<c_void>, link: Arc<Link>, ctx: egui::Context) -> Desk {
        // SAFETY: the window's own display, open for as long as winit's event loop is; `Pen::end` ends all this before that
        // (as the program ends, and wherever `Pen` is dropped).
        let conn = Connection::from_backend(unsafe { Backend::from_foreign_display(display.as_ptr().cast()) });
        let queue = conn.new_event_queue();
        conn.display().get_registry(&queue.handle(), ());
        conn.display().sync(&queue.handle(), Answer::Listed);
        Desk {
            queue: Some(queue),
            conn,
            link,
            ctx,
            manager: None,
            shapes: None,
            seats: vec![],
            tablets: vec![],
            tools: vec![],
            away: vec![],
            leaving: vec![],
            answered: false,
            listed: false,
            news: false,
        }
    }

    /// The pen taken and read as the window asks. None when there is nothing to come back to: no tablet-v2, or no compositor.
    fn listen(mut self, woken: &File) -> Option<Desk> {
        let mut queue = self.queue.take()?;
        if !self.read(&mut queue, woken) {
            // (what it held in the window is let go there)
            self.give_back(&queue.handle());
            self.ctx.request_repaint();
            return None;
        }
        self.queue = Some(queue);
        Some(self)
    }

    /// True once there is nothing left to do; false when the connection or tablet-v2 is not there (any more).
    fn read(&mut self, queue: &mut EventQueue<Desk>, woken: &File) -> bool {
        loop {
            if queue.dispatch_pending(self).is_err() || self.listed && self.manager.is_none() {
                return false;
            }
            if std::mem::take(&mut self.news) {
                self.ctx.request_repaint();
            }
            let Some(guard) = queue.prepare_read() else { continue };
            // From here until the guard goes nobody reads the connection, winit neither. So no event comes to an object that is
            // just being given back, or in the name of one that has got its number since.
            let done = self.follow(&queue.handle());
            self.away.drain(..).for_each(|give| give());
            let room = match self.conn.flush() {
                Ok(()) => 0,
                // the socket is full: nobody else may come to send the rest
                Err(WaylandError::Io(e)) if e.kind() == ErrorKind::WouldBlock => libc::POLLOUT,
                Err(_) => return false,
            };
            if done {
                return true;
            }
            let wait = |fd, events| libc::pollfd { fd, events, revents: 0 };
            let mut fds = [wait(guard.connection_fd().as_raw_fd(), libc::POLLIN | room), wait(woken.as_raw_fd(), libc::POLLIN)];
            // SAFETY: an array of two and its length (interrupted, it leaves both at 0).
            unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) };
            if fds[1].revents != 0 {
                let _ = (&*woken).read(&mut [0; 8]);
            }
            if fds[0].revents & !libc::POLLOUT != 0 {
                match guard.read() {
                    Err(WaylandError::Io(e)) if e.kind() == ErrorKind::WouldBlock => {}
                    Err(_) => return false,
                    Ok(_) => {}
                }
            }
        }
    }

    /// Does what the window asks, one thing after the other. True when nothing is left to do and the thread can end.
    fn follow(&mut self, qh: &QueueHandle<Desk>) -> bool {
        let asked = {
            let mut a = self.link.asked.lock().unwrap();
            Asked { let_go: std::mem::take(&mut a.let_go), ..*a }
        };
        if asked.let_go || asked.end {
            self.give_back(qh);
        }
        if asked.end {
            return true;
        }
        if std::mem::take(&mut self.answered) {
            self.leaving.drain(..).for_each(|s| drop(self.conn.backend().destroy_object(&s.id())));
        }
        if !self.leaving.is_empty() {
            return false;
        }
        let mut a = self.link.asked.lock().unwrap();
        // (let go again just now: it was woken for that too)
        a.over = !a.read && !a.let_go;
        if let (true, true, Some(m)) = (a.read, self.listed, &self.manager) {
            // the tablets of every seat asked for: from now on the compositor gives the pen as a pen
            for s in self.seats.iter_mut().filter(|s| s.tablets.is_none()) {
                s.tablets = Some(m.get_tablet_seat(&s.seat, qh, ()));
            }
        }
        a.over
    }

    /// The tablets and tools given back: the pen is the compositor's pointer again.
    ///
    /// Until the compositor has read that, it may tell a tablet seat of a new tablet or tool (all of them, if it has not
    /// answered yet that the seat was asked for). Such an event makes an object here, and libwayland ends the connection over the next
    /// one if the seat it comes to is gone. So the seat's own object stays until the compositor has answered.
    fn give_back(&mut self, qh: &QueueHandle<Desk>) {
        for t in std::mem::take(&mut self.tools) {
            self.drop_tool(t);
        }
        for t in std::mem::take(&mut self.tablets) {
            self.away.push(Box::new(move || t.destroy()));
        }
        let seats: Vec<ZwpTabletSeatV2> = self.seats.iter_mut().filter_map(|s| s.tablets.take()).collect();
        if !seats.is_empty() {
            seats.iter().for_each(|s| self.destroyed_there(s));
            self.leaving.extend(seats);
            self.conn.display().sync(qh, Answer::Left);
        }
    }

    /// Tells the compositor that `seat` is destroyed, and keeps it here. (`seat.destroy()` does both at once.)
    fn destroyed_there(&self, seat: &ZwpTabletSeatV2) {
        static KEPT: LazyLock<Interface> = LazyLock::new(|| {
            let seat = ZwpTabletSeatV2::interface();
            const DESTROY: &[MessageDesc] = &[MessageDesc {
                name: "destroy",
                signature: &[],
                since: 1,
                is_destructor: false,
                child_interface: None,
                arg_interfaces: &[],
            }];
            Interface { name: seat.name, version: seat.version, requests: DESTROY, events: seat.events, c_ptr: seat.c_ptr }
        });
        // SAFETY: the object is there, `seat` holds it and nobody else destroys it; its interface is the same but for the one word.
        if let Ok(sender_id) = unsafe { ObjectId::from_ptr(&KEPT, seat.id().as_ptr()) } {
            let destroy = Message { sender_id, opcode: zwp_tablet_seat_v2::REQ_DESTROY_OPCODE, args: smallvec![] };
            let _ = self.conn.backend().send_request(destroy, None, None);
        }
    }

    /// A tool that is no more: gone from the window, if it was near.
    fn drop_tool(&mut self, mut t: Tool) {
        if t.now.near {
            t.now = Heard { near: false, down: [false; 3], ..t.now };
            self.link.tell(t.now);
            self.news = true;
        }
        let mut look = self.link.look.lock().unwrap();
        if look.as_ref().is_some_and(|l| l.tool == t.tool) {
            *look = None;
        }
        self.away.push(Box::new(move || {
            t.shape.iter().for_each(|s| s.destroy());
            t.tool.destroy();
        }));
    }
}

impl Dispatch<WlRegistry, ()> for Desk {
    fn event(d: &mut Desk, reg: &WlRegistry, e: wl_registry::Event, _: &(), _: &Connection, qh: &QueueHandle<Desk>) {
        match e {
            wl_registry::Event::Global { name, interface, .. } => match interface.as_str() {
                "wl_seat" => d.seats.push(Seat { name, seat: reg.bind(name, 1, qh, ()), tablets: None }),
                "zwp_tablet_manager_v2" => d.manager = Some(reg.bind(name, 1, qh, ())),
                "wp_cursor_shape_manager_v1" => d.shapes = Some(reg.bind(name, 1, qh, ())),
                _ => {}
            },
            wl_registry::Event::GlobalRemove { name } => d.seats.retain(|s| s.name != name),
            _ => {}
        }
    }
}

impl Dispatch<WlCallback, Answer> for Desk {
    fn event(d: &mut Desk, _: &WlCallback, _: <WlCallback as Proxy>::Event, to: &Answer, _: &Connection, _: &QueueHandle<Desk>) {
        match to {
            Answer::Listed => d.listed = true,
            Answer::Left => d.answered = true,
        }
    }
}

impl Dispatch<ZwpTabletSeatV2, ()> for Desk {
    fn event(d: &mut Desk, seat: &ZwpTabletSeatV2, e: zwp_tablet_seat_v2::Event, _: &(), _: &Connection, qh: &QueueHandle<Desk>) {
        let leaves = d.leaving.contains(seat);
        match e {
            zwp_tablet_seat_v2::Event::TabletAdded { id } if leaves => d.away.push(Box::new(move || id.destroy())),
            zwp_tablet_seat_v2::Event::ToolAdded { id } if leaves => d.away.push(Box::new(move || id.destroy())),
            zwp_tablet_seat_v2::Event::TabletAdded { id } => d.tablets.push(id),
            zwp_tablet_seat_v2::Event::ToolAdded { id } => {
                let shape = d.shapes.as_ref().map(|s| s.get_tablet_tool_v2(&id, qh, ()));
                let now = Heard { tool: id.id().protocol_id(), ..Heard::default() };
                d.tools.push(Tool { tool: id, shape, now });
            }
            // (a tablet's own buttons and rings are not used here: they are given back when all of them were named)
            _ => {}
        }
    }

    event_created_child!(Desk, ZwpTabletSeatV2, [
        zwp_tablet_seat_v2::EVT_TABLET_ADDED_OPCODE => (ZwpTabletV2, ()),
        zwp_tablet_seat_v2::EVT_TOOL_ADDED_OPCODE => (ZwpTabletToolV2, ()),
        zwp_tablet_seat_v2::EVT_PAD_ADDED_OPCODE => (ZwpTabletPadV2, ()),
    ]);
}

impl Dispatch<ZwpTabletV2, ()> for Desk {
    fn event(d: &mut Desk, t: &ZwpTabletV2, e: <ZwpTabletV2 as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Desk>) {
        if matches!(e, wayland_protocols::wp::tablet::zv2::client::zwp_tablet_v2::Event::Removed) {
            d.tablets.retain(|o| o != t);
            let t = t.clone();
            d.away.push(Box::new(move || t.destroy()));
        }
    }
}

impl Dispatch<ZwpTabletToolV2, ()> for Desk {
    fn event(d: &mut Desk, tool: &ZwpTabletToolV2, e: zwp_tablet_tool_v2::Event, _: &(), _: &Connection, _: &QueueHandle<Desk>) {
        use zwp_tablet_tool_v2::{ButtonState, Capability, Event as E, Type};
        let Some(i) = d.tools.iter().position(|t| t.tool == *tool) else { return };
        let t = &mut d.tools[i];
        let now = &mut t.now;
        match e {
            E::Type { tool_type } => now.eraser = tool_type == WEnum::Value(Type::Eraser),
            E::Capability { capability: WEnum::Value(Capability::Pressure) } => now.press.hard = Some(0.0),
            E::ProximityIn { serial, .. } => {
                now.near = true;
                *d.link.look.lock().unwrap() = Some(Look { tool: tool.clone(), shape: t.shape.clone(), serial });
            }
            E::ProximityOut => (now.near, now.down) = (false, [false; 3]),
            E::Down { .. } => now.down[0] = true,
            E::Up => now.down[0] = false,
            E::Motion { x, y } => now.at = pos2(x as f32, y as f32),
            E::Pressure { pressure } => now.press.hard = now.press.hard.map(|_| pressure as f32 / 65535.0),
            E::Tilt { tilt_x, tilt_y } => now.press.tilt = vec2(tilt_x as f32, tilt_y as f32),
            // the kernel's BTN_STYLUS and BTN_STYLUS2
            E::Button { button: b @ (0x14b | 0x14c), state, .. } => {
                now.down[b as usize - 0x14a] = state == WEnum::Value(ButtonState::Pressed);
            }
            E::Frame { .. } => {
                d.link.tell(*now);
                d.news = true;
            }
            E::Removed => {
                let t = d.tools.remove(i);
                d.drop_tool(t);
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwpTabletPadV2, ()> for Desk {
    fn event(d: &mut Desk, pad: &ZwpTabletPadV2, e: zwp_tablet_pad_v2::Event, _: &(), _: &Connection, _: &QueueHandle<Desk>) {
        if let zwp_tablet_pad_v2::Event::Done = e {
            let pad = pad.clone();
            d.away.push(Box::new(move || pad.destroy()));
        }
    }

    event_created_child!(Desk, ZwpTabletPadV2, [zwp_tablet_pad_v2::EVT_GROUP_OPCODE => (ZwpTabletPadGroupV2, ())]);
}

impl Dispatch<ZwpTabletPadGroupV2, ()> for Desk {
    fn event(d: &mut Desk, group: &ZwpTabletPadGroupV2, e: zwp_tablet_pad_group_v2::Event, _: &(), _: &Connection, _: &QueueHandle<Desk>) {
        use zwp_tablet_pad_group_v2::Event as E;
        let group = group.clone();
        match e {
            E::Ring { ring } => d.away.push(Box::new(move || ring.destroy())),
            E::Strip { strip } => d.away.push(Box::new(move || strip.destroy())),
            E::Done => d.away.push(Box::new(move || group.destroy())),
            _ => {}
        }
    }

    event_created_child!(Desk, ZwpTabletPadGroupV2, [
        zwp_tablet_pad_group_v2::EVT_RING_OPCODE => (ZwpTabletPadRingV2, ()),
        zwp_tablet_pad_group_v2::EVT_STRIP_OPCODE => (ZwpTabletPadStripV2, ()),
    ]);
}

wayland_client::delegate_noop!(Desk: ignore WlSeat);
wayland_client::delegate_noop!(Desk: ignore ZwpTabletPadRingV2);
wayland_client::delegate_noop!(Desk: ignore ZwpTabletPadStripV2);
wayland_client::delegate_noop!(Desk: ZwpTabletManagerV2);
wayland_client::delegate_noop!(Desk: WpCursorShapeManagerV1);
wayland_client::delegate_noop!(Desk: WpCursorShapeDeviceV1);

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::os::unix::net::UnixStream;
    use std::sync::Condvar;
    use std::time::{Duration, Instant};

    fn at(x: f32, hard: f32) -> Heard {
        Heard { tool: 1, near: true, at: pos2(x, 10.0), press: Press { hard: Some(hard), tilt: Vec2::ZERO }, ..Heard::default() }
    }

    fn down(x: f32, hard: f32) -> Heard {
        Heard { down: [true, false, false], ..at(x, hard) }
    }

    fn gone(tool: u32) -> Heard {
        Heard { tool, near: false, ..at(0.0, 0.0) }
    }

    /// The events of one frame, in short: m (moved), P and p (pressed, released), G (gone).
    fn frame(p: &mut Pen, zoom: f32, mut e: Vec<Event>) -> (String, Vec<Event>) {
        p.give(zoom, Modifiers::NONE, false, &mut e);
        let short = e.iter().map(|e| match e {
            Event::PointerMoved(_) => "m",
            Event::PointerButton { pressed: true, .. } => "P",
            Event::PointerButton { .. } => "p",
            Event::PointerGone => "G",
            _ => "?",
        });
        (short.collect(), e)
    }

    fn told(p: &mut Pen, heard: &[Heard]) -> String {
        heard.iter().for_each(|h| p.hear(*h));
        frame(p, 1.0, vec![]).0
    }

    #[test]
    fn the_pen_is_eguis_pointer_in_the_order_it_moved() {
        let mut p = Pen::default();
        assert_eq!(told(&mut p, &[]), "");
        for h in [at(4.0, 0.0), at(70.0, 0.0), at(80.0, 0.0), at(2.0, 0.0), down(2.0, 0.3), down(8.0, 0.5), down(16.0, 0.9)] {
            p.hear(h);
        }
        let (short, e) = frame(&mut p, 2.0, vec![]);
        assert_eq!(short, "mmmPmm", "a pen in the air is only its last place");
        let places: Vec<f32> = e.iter().filter_map(|e| if let Event::PointerMoved(p) = e { Some(p.x) } else { None }).collect();
        assert_eq!(places, [2.0, 1.0, 1.0, 4.0, 8.0], "in the window's points at its zoom");
        assert!(matches!(e[3], Event::PointerButton { pos, button: PointerButton::Primary, .. } if pos == pos2(1.0, 5.0)));
        let hard: Vec<Option<f32>> = p.in_hand().moves.iter().map(|m| m.unwrap().hard).collect();
        assert_eq!(hard, [Some(0.0), Some(0.0), Some(0.3), Some(0.5), Some(0.9)], "a press for each move");
        assert!(p.in_hand().near && !p.in_hand().eraser && !p.waits());
        assert_eq!(told(&mut p, &[]), "");
        assert!(p.in_hand().moves.is_empty() && p.in_hand().near);
    }

    #[test]
    fn two_quick_taps_are_two_to_every_control() {
        let mut p = Pen::default();
        let taps = [down(5.0, 0.4), at(5.0, 0.0), down(5.0, 0.4), at(5.0, 0.0), gone(1)];
        let mut frames = vec![told(&mut p, &taps)];
        while p.waits() {
            assert!(p.is_near());
            frames.push(frame(&mut p, 1.0, vec![]).0);
        }
        assert_eq!(frames, ["mP", "mp", "mP", "mpG"], "one press or release a frame");
        assert!(!p.is_near() && !p.in_hand().near);
    }

    #[test]
    fn the_side_buttons_are_the_right_and_the_middle_one() {
        let mut p = Pen::default();
        for (k, b) in [(1, PointerButton::Secondary), (2, PointerButton::Middle)] {
            let mut h = at(3.0, 0.0);
            h.down[k] = true;
            p.hear(h);
            let (_, e) = frame(&mut p, 1.0, vec![]);
            assert!(matches!(e[1], Event::PointerButton { button, pressed: true, .. } if button == b), "{e:?}");
            assert_eq!(told(&mut p, &[at(3.0, 0.0)]), "mp");
        }
    }

    #[test]
    fn a_pen_that_goes_away_holds_nothing_and_hovers_nowhere() {
        // pulled away with the tip and a button down (its frame says it is gone)
        let mut p = Pen::default();
        assert_eq!(told(&mut p, &[Heard { down: [true, true, false], ..at(4.0, 0.5) }]), "mPP");
        assert_eq!(told(&mut p, &[gone(1)]), "ppG");
        assert_eq!(told(&mut p, &[gone(1)]), "", "said once");
        // the mouse moved after it: the pointer is the mouse's and stays
        assert_eq!(told(&mut p, &[at(4.0, 0.0)]), "m");
        let mouse = Event::PointerMoved(pos2(90.0, 90.0));
        assert_eq!(frame(&mut p, 1.0, vec![mouse]).0, "m");
        assert_eq!(told(&mut p, &[gone(1)]), "");
        // the mouse's pointer leaves as the pen comes: the pen's place counts
        assert_eq!(told(&mut p, &[at(4.0, 0.0)]), "m");
        assert_eq!(frame(&mut p, 1.0, vec![Event::PointerGone]).0, "");
    }

    /// A slow frame: the end of a stroke, the pen gone and the compositor's pointer there in its place all come at once. That
    /// pointer comes after the stroke, not into it; and a mouse nudged while the pen draws does not pull at the line.
    #[test]
    fn the_other_pointer_comes_after_the_pen_and_not_into_its_stroke() {
        let mut p = Pen::default();
        assert_eq!(told(&mut p, &[down(4.0, 0.5)]), "mP");
        let mouse = Event::PointerMoved(pos2(90.0, 90.0));
        p.hear(down(5.0, 0.5));
        assert_eq!(frame(&mut p, 1.0, vec![Event::PointerGone, mouse.clone()]).0, "m");
        assert_eq!(p.in_hand().moves.len(), 1);
        for h in [down(6.0, 0.5), down(7.0, 0.4), at(8.0, 0.0), gone(1)] {
            p.hear(h);
        }
        let (short, e) = frame(&mut p, 1.0, vec![Event::PointerGone, mouse.clone()]);
        assert_eq!(short, "mmmpGm");
        assert_eq!(e.last(), Some(&mouse));
        let from: Vec<bool> = p.in_hand().moves.iter().map(Option::is_some).collect();
        assert_eq!(from, [true, true, true, false]);
        // the pen coming: the pointer was there before it
        p.hear(at(3.0, 0.0));
        let (short, e) = frame(&mut p, 1.0, vec![mouse, Event::PointerGone]);
        assert_eq!((short.as_str(), &e[2]), ("mGm", &Event::PointerMoved(pos2(3.0, 10.0))));
        assert!(p.in_hand().moves[0].is_none() && p.in_hand().moves[1].is_some());
    }

    #[test]
    fn turned_round_it_is_the_eraser_and_the_tip_is_up() {
        let mut p = Pen::default();
        let eraser = |h: Heard| Heard { tool: 2, eraser: true, ..h };
        assert_eq!(told(&mut p, &[down(4.0, 0.5)]), "mP");
        // the other end comes near before the first was told to go
        p.hear(eraser(down(9.0, 0.5)));
        assert_eq!(frame(&mut p, 1.0, vec![]).0, "p");
        assert!(p.waits() && p.in_hand().moves.is_empty());
        assert_eq!(frame(&mut p, 1.0, vec![]).0, "mP");
        assert!(p.in_hand().eraser);
        assert_eq!(told(&mut p, &[gone(1)]), "", "the first end, going late");
        assert!(p.in_hand().eraser && p.in_hand().near);
        assert_eq!(told(&mut p, &[eraser(at(9.0, 0.0)), eraser(gone(2)), at(4.0, 0.0)]), "mpGm");
        assert!(!p.in_hand().eraser && p.in_hand().near);
    }

    // ------------------------------------------------------------ taken and given back

    /// So long a test waits for what never comes.
    const LONG: Duration = Duration::from_secs(60);

    /// A made-up compositor, on a thread of its own at the other end of a window's connection. To each tablet seat it is asked for
    /// it tells of a tablet, a pad with a ring, and a pen, which is at once where the number of that seat is (1, 2, ...).
    struct Fake {
        peer: UnixStream,
        seen: Arc<(Mutex<Seen>, Condvar)>,
    }

    #[derive(Default)]
    struct Seen {
        objects: HashMap<u32, &'static Interface>,
        /// Every request it has read: its object and its name.
        sent: Vec<(u32, &'static str)>,
        /// It reads this request and does nothing more while that is so.
        stops_at: &'static str,
        /// So many objects are its own, and so many of the seats were asked for.
        made: u32,
        seats: u32,
    }

    /// An event as it goes over the wire.
    fn event(id: u32, opcode: u16, args: &[&[u8]]) -> Vec<u8> {
        let args = args.concat();
        [&id.to_ne_bytes()[..], &((args.len() as u32 + 8) << 16 | u32::from(opcode)).to_ne_bytes(), &args].concat()
    }

    fn string(s: &str) -> Vec<u8> {
        let mut b = [&(s.len() as u32 + 1).to_ne_bytes()[..], s.as_bytes(), &[0]].concat();
        b.resize(b.len().next_multiple_of(4), 0);
        b
    }

    fn globals() -> [&'static Interface; 3] {
        [WlSeat::interface(), ZwpTabletManagerV2::interface(), WpCursorShapeManagerV1::interface()]
    }

    impl Seen {
        /// Notes the first whole request in `wire`: its object, its name and what it was given.
        fn next(&mut self, wire: &mut Vec<u8>) -> Option<(u32, &'static str, Vec<u32>)> {
            let word = |b: &[u8]| u32::from_ne_bytes(b.try_into().unwrap());
            let (id, head) = (word(wire.get(..4)?), word(wire.get(4..8)?));
            let args: Vec<u32> = wire.get(8..(head >> 16) as usize)?.chunks(4).map(word).collect();
            wire.drain(..(head >> 16) as usize);
            let asked = &self.objects[&id].requests[(head & 0xffff) as usize];
            self.sent.push((id, asked.name));
            Some((id, asked.name, args))
        }

        /// An object of its own, told of by the event `opcode` of `by`.
        fn makes(&mut self, by: u32, opcode: u16, kind: &'static Interface) -> (u32, Vec<u8>) {
            let id = 0xff00_0000 + self.made;
            self.made += 1;
            self.objects.insert(id, kind);
            (id, event(by, opcode, &[&id.to_ne_bytes()]))
        }

        /// A tablet with a pad and a pen, told to the tablet seat `by`; the pen is at `x`.
        fn plugged_in(&mut self, by: u32, x: u32) -> Vec<u8> {
            let (_, tablet) = self.makes(by, zwp_tablet_seat_v2::EVT_TABLET_ADDED_OPCODE, ZwpTabletV2::interface());
            let (pad, pad_added) = self.makes(by, zwp_tablet_seat_v2::EVT_PAD_ADDED_OPCODE, ZwpTabletPadV2::interface());
            let (group, with_group) = self.makes(pad, zwp_tablet_pad_v2::EVT_GROUP_OPCODE, ZwpTabletPadGroupV2::interface());
            let (_, ring) = self.makes(group, zwp_tablet_pad_group_v2::EVT_RING_OPCODE, ZwpTabletPadRingV2::interface());
            let pad_done =
                [event(group, zwp_tablet_pad_group_v2::EVT_DONE_OPCODE, &[]), event(pad, zwp_tablet_pad_v2::EVT_DONE_OPCODE, &[])];
            let (tool, tool_added) = self.makes(by, zwp_tablet_seat_v2::EVT_TOOL_ADDED_OPCODE, ZwpTabletToolV2::interface());
            let moved = event(tool, zwp_tablet_tool_v2::EVT_MOTION_OPCODE, &[&(x * 256).to_ne_bytes(), &[0; 4]]);
            let frame = event(tool, zwp_tablet_tool_v2::EVT_FRAME_OPCODE, &[&[0; 4]]);
            [tablet, pad_added, with_group, ring, pad_done.concat(), tool_added, moved, frame].concat()
        }

        fn answer(&mut self, id: u32, name: &str, args: &[u32]) -> Vec<u8> {
            let deleted = |id: u32| event(1, 1, &[&id.to_ne_bytes()]);
            match name {
                "sync" => [event(args[0], 0, &[&[0; 4]]), deleted(args[0])].concat(),
                "get_registry" => {
                    self.objects.insert(args[0], WlRegistry::interface());
                    let global = |(n, i): (usize, &Interface)| {
                        event(args[0], 0, &[&(n as u32).to_ne_bytes(), &string(i.name), &i.version.to_ne_bytes()])
                    };
                    globals().into_iter().enumerate().flat_map(global).collect()
                }
                "bind" => {
                    self.objects.insert(args[args.len() - 1], globals()[args[0] as usize]);
                    vec![]
                }
                "get_tablet_seat" => {
                    self.objects.insert(args[0], ZwpTabletSeatV2::interface());
                    self.seats += 1;
                    self.plugged_in(args[0], self.seats)
                }
                "get_tablet_tool_v2" => {
                    self.objects.insert(args[0], WpCursorShapeDeviceV1::interface());
                    vec![]
                }
                "destroy" => {
                    self.objects.remove(&id);
                    // (its own numbers it does not have to give back)
                    if id < 0xff00_0000 {
                        deleted(id)
                    } else {
                        vec![]
                    }
                }
                _ => vec![],
            }
        }
    }

    impl Fake {
        /// The compositor, a window's connection to it, and that window's pen.
        fn start() -> (Fake, Connection, Pen) {
            let (ours, peer) = UnixStream::pair().unwrap();
            let window = Connection::from_socket(ours).unwrap();
            let fake = Fake { peer, seen: Default::default() };
            fake.seen.0.lock().unwrap().objects.insert(1, window.display().id().interface());
            let (seen, mut peer) = (fake.seen.clone(), fake.peer.try_clone().unwrap());
            std::thread::spawn(move || {
                let (mut wire, mut bytes) = (vec![], [0; 4096]);
                while let Ok(n @ 1..) = peer.read(&mut bytes) {
                    wire.extend_from_slice(&bytes[..n]);
                    let mut now = seen.0.lock().unwrap();
                    while let Some((id, name, args)) = now.next(&mut wire) {
                        seen.1.notify_all();
                        now = seen.1.wait_while(now, |s| s.stops_at == name).unwrap();
                        let _ = peer.write_all(&now.answer(id, name, &args));
                    }
                }
            });
            let mut pen = Pen::default();
            pen.display = NonNull::new(window.backend().display_ptr().cast());
            (fake, window, pen)
        }

        fn stops_at(&self, name: &'static str) {
            self.seen.0.lock().unwrap().stops_at = name;
            self.seen.1.notify_all();
        }

        /// Waits until it has read a request of that name, `n` of them in all, and gives the last one's object.
        fn read(&self, name: &str, n: usize) -> u32 {
            let of_it = |s: &Seen| s.sent.iter().filter(|s| s.1 == name).map(|s| s.0).collect::<Vec<_>>();
            let (seen, late) = self.seen.1.wait_timeout_while(self.seen.0.lock().unwrap(), LONG, |s| of_it(s).len() < n).unwrap();
            assert!(!late.timed_out(), "no {name}, only {:?}", seen.sent);
            *of_it(&seen).last().unwrap()
        }
    }

    fn until(what: &str, mut is: impl FnMut() -> bool) {
        let end = Instant::now() + LONG;
        while !is() {
            assert!(Instant::now() < end, "{what}");
            std::thread::yield_now();
        }
    }

    impl Pen {
        /// Waits until the pen of the `n`th tablet seat is heard.
        fn heard_of(&self, n: u32) {
            until(&format!("the pen of seat {n} is not heard"), || {
                self.link.heard.lock().unwrap().back().is_some_and(|h| h.at.x == n as f32)
            });
        }

        /// Waits until the thread has seen that the pen was let go.
        fn let_go(&self) {
            until("it is not let go", || !self.link.asked.lock().unwrap().let_go);
        }
    }

    /// The Draw switch turned on, off and on again before the compositor has answered the first time: what it then tells the first
    /// tablet seat ends nothing, and the pen is heard by the second.
    #[test]
    fn the_draw_switch_does_not_wait_for_the_compositor() {
        let ctx = egui::Context::default();
        let (fake, window, mut pen) = Fake::start();
        fake.stops_at("get_tablet_seat");
        pen.take(true, &ctx);
        fake.read("get_tablet_seat", 1);
        pen.take(false, &ctx);
        pen.let_go();
        pen.take(true, &ctx);
        fake.stops_at("");
        pen.heard_of(2);
        window.roundtrip().expect("the window's connection is still there");
        // and over and over, however far each has come
        for k in 0..400 {
            pen.take(k % 2 == 1, &ctx);
            (0..k % 7).for_each(|_| std::thread::yield_now());
        }
        let last = || fake.seen.0.lock().unwrap().seats;
        until("the pen is not heard at last", || pen.link.heard.lock().unwrap().back().is_some_and(|h| h.at.x == last() as f32));
        window.roundtrip().expect("the window's connection is still there");
        pen.end();
    }

    /// A tablet plugged in just as the pen is given back: the compositor tells of it before it reads that.
    #[test]
    fn a_tablet_can_come_as_the_pen_is_given_back() {
        let ctx = egui::Context::default();
        let (fake, window, mut pen) = Fake::start();
        pen.take(true, &ctx);
        pen.heard_of(1);
        let seat = *fake.seen.0.lock().unwrap().objects.iter().find(|(_, i)| i.name == "zwp_tablet_seat_v2").unwrap().0;
        // (the pad and what is on it were given back as soon as they were told of)
        fake.read("destroy", 3);
        fake.stops_at("destroy");
        pen.take(false, &ctx);
        fake.read("destroy", 4);
        let more = fake.seen.0.lock().unwrap().plugged_in(seat, 9);
        (&fake.peer).write_all(&more).unwrap();
        fake.stops_at("");
        pen.take(true, &ctx);
        pen.heard_of(2);
        window.roundtrip().expect("the window's connection is still there");
        // nothing of the first seat is left with the compositor, nor of what came late
        let there = |kind: &str| fake.seen.0.lock().unwrap().objects.values().filter(|i| i.name == kind).count();
        for (kind, n) in [("zwp_tablet_seat_v2", 1), ("zwp_tablet_v2", 1), ("zwp_tablet_tool_v2", 1), ("zwp_tablet_pad_v2", 0)] {
            until(&format!("{n} {kind}"), || there(kind) == n);
        }
        pen.end();
        until("a tablet seat stays", || there("zwp_tablet_seat_v2") == 0);
    }

    /// The window closes while the compositor still has all of it before it: nobody waits, and what is yet told does no harm to
    /// anyone else on the connection.
    #[test]
    fn the_window_closes_without_the_compositors_answer() {
        let ctx = egui::Context::default();
        for switch in [&[true][..], &[true, false], &[true, false, true]] {
            let (fake, window, mut pen) = Fake::start();
            fake.stops_at("get_tablet_seat");
            for on in switch {
                pen.take(*on, &ctx);
                fake.read("get_tablet_seat", 1);
            }
            let mut other = Pen::default();
            other.display = pen.display;
            pen.end();
            assert!(pen.reader.is_none() && Arc::strong_count(&pen.link) == 1, "the thread is gone");
            pen.take(true, &ctx);
            assert!(pen.reader.is_none(), "and no other comes");
            fake.stops_at("");
            other.take(true, &ctx);
            other.heard_of(2);
            window.roundtrip().expect("the window's connection is still there");
            other.end();
        }
    }
}
