//! One button of the mouse on X11, for clicks that go on only while it is held down. No permission is needed there. What happens to a mouse is told to
//! every program that asks for it, and what this app clicks comes from a mouse of its own.
//!
//! Where the app clicks with the same button, it takes the mouse for itself while the user holds it, and hands on everything else meanwhile, such as each
//! move. When the button is let go, or this app ends for whatever reason, the X server gives the mouse back.

use std::os::fd::AsFd;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Instant;

use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xinput::{self, ConnectionExt as _, DeviceClassData, DeviceType, Fp3232, GrabOwner, HierarchyChange, HierarchyChangeData, HierarchyChangeDataAttachSlave, RawButtonPressEvent, ValuatorMode, XIEventMask};
use x11rb::protocol::xproto::{ConnectionExt as _, GrabMode, GrabStatus, Window};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;

use crate::base::{Bell, Res, Trouble, failed, wait_for};
use crate::codes::x_button;
use crate::finger::{Finger, Watch};
use crate::logs;
use crate::x11::{BUTTON_PRESS, BUTTON_RELEASE, MOTION, connect};

/// How a mouse tells of a move: by how much on each axis, or the new place out of a range.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Axis {
    By,
    At(f64, f64),
}

/// The mouse that is ours just now.
struct Taken {
    device: u16,
    axes: [Axis; 2],
    /// These went down since then, and are down on the mouse of our own.
    since: Vec<u8>,
    /// The X server has let go of everything that was down before.
    lifted: bool,
    /// What is left of the moves: a pointer goes by whole pixels only.
    rest: [f64; 2],
}

pub struct Button {
    bell: Arc<Bell>,
    thread: Option<JoinHandle<()>>,
}

struct Work {
    x: RustConnection,
    root: Window,
    size: [f64; 2],
    watch: Watch,
    /// The one to listen for, as X11 counts.
    button: u8,
    finger: Finger,
    /// The mouse on which the finger is.
    on: Option<u16>,
    taken: Option<Taken>,
    /// Those that are looked at already, and whether they are real.
    known: Vec<(u16, bool)>,
}

fn number(n: Fp3232) -> f64 {
    n.integral as f64 + n.frac as f64 / 4_294_967_296.0
}

/// The numbers of the first two axes, as far as the event has them.
fn first_two(event: &RawButtonPressEvent) -> [Option<f64>; 2] {
    let mask = event.valuator_mask.first().copied().unwrap_or(0);
    let mut values = event.axisvalues.iter().map(|n| number(*n));
    [1, 2].map(|bit| if mask & bit != 0 { values.next() } else { None })
}

/// Pixels to go now, and what is left for the next time.
fn whole(rest: f64, by: f64) -> (i16, f64) {
    let all = rest + by;
    let now = all.trunc().clamp(i16::MIN.into(), i16::MAX.into());
    (now as i16, all - now)
}

impl Button {
    /// Listens for it until this is dropped. failed_with: why a button that is held can't be used. lost: the X server is gone.
    pub fn new(watch: Watch, finger: Finger, failed_with: impl Fn(Trouble) + Send + 'static, lost: impl Fn() + Send + 'static) -> Res<Button> {
        let (x, root) = connect()?;
        let version = x.xinput_xi_query_version(2, 2)?.reply()?;
        if (version.major_version, version.minor_version) < (2, 1) {
            return failed("This X server is too old to tell when a mouse button is held down.");
        }
        let about = x.get_geometry(root)?.reply()?;
        let work = Work { x, root, size: [about.width.into(), about.height.into()], button: x_button(watch.button), watch, finger, on: None, taken: None, known: vec![] };
        work.listen(false)?;
        let bell = Arc::new(Bell::new()?);
        let end = bell.clone();
        let thread = std::thread::Builder::new().name("mouse".into()).spawn(move || {
            let mut work = work;
            let result = work.go(&end, &failed_with);
            work.finger.let_go(); // nobody will say that any more
            if result.is_err() {
                lost();
            }
        })?;
        Ok(Button { bell, thread: Some(thread) })
    }
}

impl Drop for Button {
    fn drop(&mut self) {
        self.bell.ring();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Work {
    /// moves: also tells of those, which are many.
    fn listen(&self, moves: bool) -> Res<()> {
        let mut what = XIEventMask::RAW_BUTTON_PRESS | XIEventMask::RAW_BUTTON_RELEASE | XIEventMask::HIERARCHY;
        if moves {
            what |= XIEventMask::RAW_MOTION;
        }
        self.x.xinput_xi_select_events(self.root, &[xinput::EventMask { deviceid: xinput::Device::ALL.into(), mask: vec![what] }])?.check()?;
        Ok(())
    }

    fn go(&mut self, end: &Bell, failed_with: &impl Fn(Trouble)) -> Res<()> {
        loop {
            while let Some(event) = self.x.poll_for_event()? {
                self.hear(event)?;
            }
            if self.finger.due().is_some_and(|due| due <= Instant::now()) {
                self.hold(failed_with)?;
                continue; // with the answers of the X server, some events may have come already
            }
            let left = self.finger.due().map(|due| due.saturating_duration_since(Instant::now()).as_secs_f64());
            if wait_for(&[self.x.stream().as_fd(), end.as_fd()], left)[1] {
                return self.give_back();
            }
        }
    }

    /// Whether this is a mouse that somebody has in their hand. The X server has one for programs that click, and each master, which gathers what comes from
    /// all others, isn't one either.
    fn is_real(&mut self, device: u16) -> Res<bool> {
        if let Some((_, real)) = self.known.iter().find(|(one, _)| *one == device) {
            return Ok(*real);
        }
        let about = self.x.xinput_xi_query_device(device)?.reply().ok().and_then(|reply| reply.infos.into_iter().next());
        let real = about.is_some_and(|about| {
            let name = String::from_utf8_lossy(&about.name);
            matches!(about.type_, DeviceType::SLAVE_POINTER | DeviceType::FLOATING_SLAVE) && !name.contains("XTEST") && !name.contains("Tux Clicker")
        });
        self.known.push((device, real));
        Ok(real)
    }

    fn hear(&mut self, event: Event) -> Res<()> {
        match event {
            Event::XinputHierarchy(_) => {
                self.known.clear();
                let there = self.on.map(|on| self.x.xinput_xi_query_device(on).map(|asked| asked.reply().is_ok())).transpose()?;
                if there == Some(false) {
                    self.finger.let_go(); // unplugged
                    self.give_back()?;
                }
            }
            Event::XinputRawButtonPress(e) if self.is_real(e.deviceid)? => {
                let button = e.detail as u8;
                if button == self.button && self.on.is_none_or(|on| on == e.deviceid) {
                    self.on = Some(e.deviceid);
                    self.finger.press(Instant::now(), &self.watch);
                }
                if self.is_taken(e.deviceid) && !(button == self.button && self.finger.is_held()) {
                    self.fake(BUTTON_PRESS, button)?;
                    self.taken.iter_mut().for_each(|taken| taken.since.push(button));
                }
            }
            Event::XinputRawButtonRelease(e) if self.is_real(e.deviceid)? => {
                let button = e.detail as u8;
                let held = button == self.button && self.finger.is_held();
                if button == self.button && self.on == Some(e.deviceid) {
                    self.finger.let_go();
                }
                if self.is_taken(e.deviceid) && !held {
                    let since = self.taken.as_mut().is_some_and(|taken| taken.since.extract_if(.., |one| *one == button).count() > 0);
                    if !since && self.taken.as_ref().is_some_and(|taken| taken.lifted) {
                        return self.end_if_over();
                    }
                    if !since {
                        self.fake(BUTTON_PRESS, button)?; // the desktop has it for down, and only listens to one that is down on our own mouse as well
                    }
                    self.fake(BUTTON_RELEASE, button)?;
                }
                self.end_if_over()?;
            }
            Event::XinputRawMotion(e) => self.moved(&e)?,
            _ => {}
        }
        Ok(())
    }

    /// Nobody holds a button any more that only our own mouse has for down.
    fn end_if_over(&mut self) -> Res<()> {
        if self.finger.is_up() && self.taken.as_ref().is_none_or(|taken| taken.since.is_empty()) { self.give_back() } else { Ok(()) }
    }

    fn is_taken(&self, device: u16) -> bool {
        self.taken.as_ref().is_some_and(|taken| taken.device == device)
    }

    fn fake(&self, kind: u8, button: u8) -> Res<()> {
        self.x.xtest_fake_input(kind, button, 0, x11rb::NONE, 0, 0, 0)?;
        self.x.flush()?;
        Ok(())
    }

    fn moved(&mut self, event: &RawButtonPressEvent) -> Res<()> {
        let Some(taken) = self.taken.as_mut().filter(|taken| taken.device == event.deviceid) else { return Ok(()) };
        let (mut by, mut to) = ([0i16; 2], [None; 2]);
        for (n, value) in first_two(event).into_iter().enumerate() {
            match (value, taken.axes[n]) {
                (Some(value), Axis::By) => (by[n], taken.rest[n]) = whole(taken.rest[n], value),
                (Some(value), Axis::At(least, most)) => to[n] = Some((value - least) / (most - least) * self.size[n]),
                (None, _) => {}
            }
        }
        if to != [None; 2] {
            let at = self.x.query_pointer(self.root)?.reply()?;
            let [x, y] = [to[0].unwrap_or(at.root_x.into()), to[1].unwrap_or(at.root_y.into())];
            self.x.xtest_fake_input(MOTION, 0, 0, self.root, x as i16, y as i16, 0)?;
        } else if by != [0, 0] {
            self.x.xtest_fake_input(MOTION, 1, 0, x11rb::NONE, by[0], by[1], 0)?;
        }
        self.x.flush()?;
        Ok(())
    }

    /// The button is down for so long that it counts as held.
    fn hold(&mut self, failed_with: &impl Fn(Trouble)) -> Res<()> {
        if self.finger.is_ours() {
            self.finger.leave();
            return Ok(());
        }
        let Some(device) = self.on.filter(|_| self.watch.hide) else {
            self.finger.hold();
            return Ok(());
        };
        if let Some(taken) = &mut self.taken {
            // it is ours since the button was held the last time, because another one is still down
            taken.since.retain(|one| *one != self.button);
            self.fake(BUTTON_RELEASE, self.button)?;
            self.finger.hold();
            return Ok(());
        }
        let axes = self.axes(device)?;
        self.listen(true)?;
        let (mut answer, mut since) = self.grab(device)?;
        let lifted = answer != GrabStatus::SUCCESS;
        if lifted {
            // the program under the pointer has the mouse for as long as a button is down on it
            self.lift(device)?;
            if self.finger.due().is_none() {
                return self.listen(false);
            }
            (answer, since) = self.grab(device)?;
        }
        if answer != GrabStatus::SUCCESS {
            logs::note(&format!("The X server doesn't give the mouse: {answer:?}"));
            self.listen(false)?;
            self.finger.leave();
            failed_with(Trouble::Failed(later!("Another program keeps the mouse for itself.").into()));
            return Ok(());
        }
        let mut taken = Some(Taken { device, axes, since: vec![], lifted, rest: [0.0; 2] });
        // some of what has arrived by now was before that, when the desktop still had the mouse
        while let Some((event, number)) = self.x.poll_for_event_with_sequence()? {
            if number >= since && taken.is_some() {
                self.taken = taken.take();
            }
            self.hear(event)?;
        }
        if self.finger.due().is_none() {
            // it was let go in this very moment
            if taken.is_some() {
                self.taken = taken;
                self.give_back()?;
            }
            return Ok(());
        }
        self.taken = self.taken.take().or(taken);
        if !lifted {
            // The X server has the button for down, without a mouse that holds it. It lets go of it as soon as our own mouse does
            self.fake(BUTTON_PRESS, self.button)?;
            self.fake(BUTTON_RELEASE, self.button)?;
        }
        self.x.get_input_focus()?.reply()?; // with this answer, it has done that
        self.finger.hold();
        Ok(())
    }

    /// Asks for the mouse. Says the answer, and the number of the request, by which to tell what came before it.
    fn grab(&self, device: u16) -> Res<(GrabStatus, u64)> {
        let normal = XIEventMask::BUTTON_PRESS | XIEventMask::BUTTON_RELEASE | XIEventMask::MOTION;
        let raw = XIEventMask::RAW_BUTTON_PRESS | XIEventMask::RAW_BUTTON_RELEASE | XIEventMask::RAW_MOTION; // these are what is listened to
        let asked = self.x.xinput_xi_grab_device(self.root, x11rb::CURRENT_TIME, x11rb::NONE, device, GrabMode::ASYNC, GrabMode::ASYNC, GrabOwner::NO_OWNER, &[u32::from(normal | raw)])?;
        let number = asked.sequence_number();
        Ok((asked.reply()?.status, number))
    }

    /// Has the X server let go of everything that is down on this mouse, by putting it where it is already.
    fn lift(&mut self, device: u16) -> Res<()> {
        let about = self.x.xinput_xi_query_device(device)?.reply()?;
        let Some(master) = about.infos.first().map(|info| info.attachment) else { return Ok(()) };
        let change = HierarchyChange { len: 2, data: HierarchyChangeData::AttachSlave(HierarchyChangeDataAttachSlave { deviceid: device, master }) };
        let asked = self.x.xinput_xi_change_hierarchy(&[change])?;
        let number = asked.sequence_number();
        asked.check()?;
        let mut told = vec![];
        while let Some((event, since)) = self.x.poll_for_event_with_sequence()? {
            if let Event::XinputRawButtonRelease(e) = &event
                && since >= number
                && e.deviceid == device
                && !told.contains(&e.detail)
            {
                told.push(e.detail); // this is the X server. If the user lets go as well, that comes after it
                continue;
            }
            self.hear(event)?;
        }
        Ok(())
    }

    fn axes(&self, device: u16) -> Res<[Axis; 2]> {
        let about = self.x.xinput_xi_query_device(device)?.reply()?;
        let classes = about.infos.iter().flat_map(|info| &info.classes);
        let mut axes = [Axis::By; 2];
        for class in classes {
            if let DeviceClassData::Valuator(one) = &class.data
                && let Some(axis) = axes.get_mut(usize::from(one.number))
                && one.mode == ValuatorMode::ABSOLUTE
                && number(one.max) > number(one.min)
            {
                *axis = Axis::At(number(one.min), number(one.max));
            }
        }
        Ok(axes)
    }

    /// The desktop has the mouse again.
    fn give_back(&mut self) -> Res<()> {
        self.on = None;
        if let Some(taken) = self.taken.take() {
            self.x.xinput_xi_ungrab_device(x11rb::CURRENT_TIME, taken.device)?;
            for button in taken.since {
                self.fake(BUTTON_RELEASE, button)?;
            }
            self.listen(false)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_moves_add_up() {
        let mut rest = 0.0;
        let mut steps = vec![];
        for by in [0.4, 0.4, 0.4, -0.2, -1.5, 3.0] {
            let step;
            (step, rest) = whole(rest, by);
            steps.push(step);
        }
        assert_eq!(steps, [0, 0, 1, 0, -1, 2]);
    }

    #[test]
    fn the_axes_of_an_event_are_told_apart() {
        let value = |integral, frac| Fp3232 { integral, frac };
        let event = |mask, values: &[Fp3232]| RawButtonPressEvent { valuator_mask: vec![mask], axisvalues: values.to_vec(), ..RawButtonPressEvent::default() };
        assert_eq!(first_two(&event(3, &[value(2, 1 << 31), value(-1, 1 << 31)])), [Some(2.5), Some(-0.5)]);
        assert_eq!(first_two(&event(0b110, &[value(4, 0), value(15, 0)])), [None, Some(4.0)]);
        assert_eq!(first_two(&event(0b1000, &[value(15, 0)])), [None, None]);
    }
}
