//! The window on Wayland.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::time::{Duration, Instant};

use kbvm::lookup::LookupTable;
use kbvm::{GroupIndex, Keycode, Keysym, ModifierMask};
use wayland_client::backend::WaylandError;
use wayland_client::globals::{GlobalList, GlobalListContents, registry_queue_init};
use wayland_client::protocol::{
    wl_buffer::{self, WlBuffer},
    wl_callback::{self, WlCallback},
    wl_compositor::WlCompositor,
    wl_data_device::{self, WlDataDevice},
    wl_data_device_manager::WlDataDeviceManager,
    wl_data_offer::{self, WlDataOffer},
    wl_data_source::{self, WlDataSource},
    wl_keyboard::{self, WlKeyboard},
    wl_output::{self, WlOutput},
    wl_pointer::{self, WlPointer},
    wl_registry::{self, WlRegistry},
    wl_seat::{self, WlSeat},
    wl_shm::{self, WlShm},
    wl_shm_pool::WlShmPool,
    wl_surface::{self, WlSurface},
    wl_touch::{self, WlTouch},
};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop, event_created_child};
use wayland_protocols::wp::cursor_shape::v1::client::{wp_cursor_shape_device_v1, wp_cursor_shape_device_v1::WpCursorShapeDeviceV1, wp_cursor_shape_manager_v1::WpCursorShapeManagerV1};
use wayland_protocols::wp::fractional_scale::v1::client::{wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1, wp_fractional_scale_v1, wp_fractional_scale_v1::WpFractionalScaleV1};
use wayland_protocols::wp::viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter};
use wayland_protocols::xdg::activation::v1::client::{xdg_activation_token_v1::XdgActivationTokenV1, xdg_activation_v1::XdgActivationV1};
use wayland_protocols::xdg::decoration::zv1::client::{
    zxdg_decoration_manager_v1::ZxdgDecorationManagerV1,
    zxdg_toplevel_decoration_v1::{self, Mode, ZxdgToplevelDecorationV1},
};
use wayland_protocols::xdg::foreign::zv2::client::{
    zxdg_exported_v2::{self, ZxdgExportedV2},
    zxdg_exporter_v2::ZxdgExporterV2,
};
use wayland_protocols::xdg::shell::client::{
    xdg_surface::{self, XdgSurface},
    xdg_toplevel::{self, ResizeEdge, XdgToplevel},
    xdg_wm_base::{self, XdgWmBase},
};
use wayland_protocols::xdg::toplevel_icon::v1::client::{xdg_toplevel_icon_manager_v1::XdgToplevelIconManagerV1, xdg_toplevel_icon_v1::XdgToplevelIconV1};

use super::canvas::{Canvas, Picture, Rect, rect};
use super::pointer::{self, Shape};
use super::window::{Edges, Event, Key, Window, first_size, is_tiling, least_size};
use crate::base::{Res, Trouble, failed};
use crate::codes::{ALT, CTRL, LEFT, Mods, SHIFT, SUPER, X_OFFSET};
use crate::portal::APP;

const CALLED: Duration = Duration::from_millis(400); // the time that a desktop has to bring the window to the front
const PLAIN: [&str; 3] = ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING"];

macro_rules! trouble {
    ($($kind:ty),*) => { $(impl From<$kind> for Trouble {
        fn from(e: $kind) -> Trouble {
            Trouble::Failed(say!("The desktop closed the window: {e}", e = e))
        }
    })* };
}
trouble!(WaylandError, wayland_client::DispatchError, wayland_client::globals::GlobalError, wayland_client::globals::BindError);

/// Memory that the desktop reads the pictures from.
struct Memory {
    start: *mut u32,
    bytes: usize,
}

impl Memory {
    fn new(bytes: usize) -> Res<(Memory, OwnedFd)> {
        use rustix::fs::{MemfdFlags, ftruncate, memfd_create};
        use rustix::mm::{MapFlags, ProtFlags, mmap};
        let file = memfd_create("tux-clicker", MemfdFlags::CLOEXEC)?;
        ftruncate(&file, bytes as u64)?;
        // SAFETY: a new place in memory, as large as the file, which nobody makes smaller.
        let start = unsafe { mmap(std::ptr::null_mut(), bytes, ProtFlags::READ | ProtFlags::WRITE, MapFlags::SHARED, &file, 0)? };
        Ok((Memory { start: start.cast(), bytes }, file))
    }

    fn pixels(&mut self) -> &mut [u32] {
        // SAFETY: start and bytes are those of the place above, which lives as long as self, and starts at a whole page.
        unsafe { std::slice::from_raw_parts_mut(self.start, self.bytes / 4) }
    }
}

impl Drop for Memory {
    fn drop(&mut self) {
        // SAFETY: nobody can hold a part of it any more.
        let _ = unsafe { rustix::mm::munmap(self.start.cast(), self.bytes) };
    }
}

struct Buffer {
    buffer: WlBuffer,
    memory: Memory,
    /// The desktop still reads it.
    busy: bool,
    /// What has changed since it was last drawn.
    old: Rect,
}

impl Drop for Buffer {
    fn drop(&mut self) {
        self.buffer.destroy();
    }
}

struct Repeat {
    key: Key,
    next: Instant,
}

/// Everything that the desktop tells.
struct State {
    events: Vec<Event>,
    shm: WlShm,
    surface: WlSurface,
    pointer: Option<WlPointer>,
    /// What sets the look of this pointer.
    shape_device: Option<WpCursorShapeDeviceV1>,
    keyboard: Option<WlKeyboard>,
    touch: Option<WlTouch>,
    /// The first finger on the window, which does what the left button does. More of them do nothing.
    finger: Option<i32>,
    // size and place
    text_size: i32,
    size: (i32, i32),
    asked_size: Option<(i32, i32)>,
    room: Option<(i32, i32)>,
    usual_size: (i32, i32),
    filled: bool,
    asked_filled: bool,
    activated: bool,
    asked_activated: bool,
    configured: bool,
    scale: f64,
    fractional: bool,
    outputs: HashMap<u32, i32>,
    on_outputs: Vec<u32>,
    /// The desktop draws the frame.
    decorated: bool,
    // pictures
    buffers: Vec<Buffer>,
    buffer_size: (i32, i32),
    waiting: bool,
    // input
    serial: u32,
    enter_serial: u32,
    focused: bool,
    layouts: Vec<(Vec<u8>, LookupTable)>,
    group: u32,
    mods: u32,
    delay: Duration,
    rate: Option<Duration>,
    repeat: Option<Repeat>,
    steps: Option<f64>,
    scrolled: f64,
    // clipboard
    copied: String,
    /// It is there while the clipboard has that.
    source: Option<WlDataSource>,
    offers: HashMap<u32, Vec<String>>,
    offer: Option<WlDataOffer>,
    /// By which other programs know the window.
    name: String,
}

/// What makes a window of the surface.
struct Role {
    xdg: XdgSurface,
    toplevel: XdgToplevel,
    decoration: Option<ZxdgToplevelDecorationV1>,
}

impl Role {
    fn new(shell: &XdgWmBase, surface: &WlSurface, title: &str, decorations: Option<&ZxdgDecorationManagerV1>, q: &QueueHandle<State>) -> Role {
        let xdg = shell.get_xdg_surface(surface, q, ());
        let toplevel = xdg.get_toplevel(q, ());
        toplevel.set_title(title.into());
        toplevel.set_app_id(APP.into());
        let decoration = decorations.map(|d| d.get_toplevel_decoration(&toplevel, q, ()));
        Role { xdg, toplevel, decoration }
    }

    fn end(&self) {
        if let Some(decoration) = &self.decoration {
            decoration.destroy();
        }
        self.toplevel.destroy();
        self.xdg.destroy();
    }
}

pub struct Wayland {
    connection: Connection,
    queue: EventQueue<State>,
    state: State,
    role: Role,
    shell: XdgWmBase,
    decorations: Option<ZxdgDecorationManagerV1>,
    icon: Option<(XdgToplevelIconManagerV1, XdgToplevelIconV1)>,
    title: String,
    seat: WlSeat,
    viewport: Option<WpViewport>,
    activation: Option<XdgActivationV1>,
    exporter: Option<ZxdgExporterV2>,
    /// The window has a name for as long as this is there.
    exported: Option<ZxdgExportedV2>,
    /// When it was asked to come to the front.
    called: Option<Instant>,
    clipboard: Option<(WlDataDeviceManager, WlDataDevice)>,
    cursor_surface: WlSurface,
    cursor: Option<Shape>,
    cursor_buffer: Option<Buffer>,
    shapes: Option<WpCursorShapeManagerV1>,
}

impl Wayland {
    pub fn open(title: &str, text_size: i32, icon: &[Picture]) -> Res<Wayland> {
        let Ok(connection) = Connection::connect_to_env() else { return failed("The Wayland desktop doesn't answer.") };
        let (globals, queue) = registry_queue_init::<State>(&connection)?;
        let q = queue.handle();
        let compositor: WlCompositor = globals.bind(&q, 1..=6, ())?;
        let shm: WlShm = globals.bind(&q, 1..=1, ())?;
        let shell: XdgWmBase = globals.bind(&q, 1..=6, ())?;
        let seat: WlSeat = globals.bind(&q, 1..=8, ())?;
        for global in globals.contents().clone_list().iter().filter(|g| g.interface == "wl_output") {
            let _: WlOutput = globals.registry().bind(global.name, global.version.min(4), &q, global.name);
        }
        let surface = compositor.create_surface(&q, ());
        let scaler = bound::<WpFractionalScaleManagerV1>(&globals, &q);
        let viewport = bound::<WpViewporter>(&globals, &q).map(|v| v.get_viewport(&surface, &q, ()));
        if let (Some(scaler), Some(_)) = (&scaler, &viewport) {
            scaler.get_fractional_scale(&surface, &q, ());
        }
        let decorations = bound(&globals, &q);
        let role = Role::new(&shell, &surface, title, decorations.as_ref(), &q);
        let clipboard = globals.bind::<WlDataDeviceManager, _, _>(&q, 1..=3, ()).ok().map(|m| {
            let device = m.get_data_device(&seat, &q, ());
            (m, device)
        });
        let state = State {
            events: vec![],
            shm,
            surface: surface.clone(),
            pointer: None,
            shape_device: None,
            keyboard: None,
            touch: None,
            finger: None,
            text_size,
            size: first_size(text_size, None),
            asked_size: None,
            room: None,
            usual_size: (0, 0),
            filled: false,
            asked_filled: false,
            activated: false,
            asked_activated: false,
            configured: false,
            scale: 1.0,
            fractional: scaler.is_some() && viewport.is_some(),
            outputs: HashMap::new(),
            on_outputs: vec![],
            decorated: false,
            buffers: vec![],
            buffer_size: (0, 0),
            waiting: false,
            serial: 0,
            enter_serial: 0,
            focused: false,
            layouts: vec![],
            group: 0,
            mods: 0,
            delay: Duration::from_millis(500),
            rate: Some(Duration::from_millis(40)),
            repeat: None,
            steps: None,
            scrolled: 0.0,
            copied: String::new(),
            source: None,
            offers: HashMap::new(),
            offer: None,
            name: String::new(),
        };
        let mut new = Wayland {
            cursor_surface: compositor.create_surface(&q, ()),
            shapes: bound(&globals, &q),
            activation: bound(&globals, &q),
            exporter: bound(&globals, &q),
            exported: None,
            connection,
            queue,
            state,
            role,
            shell,
            decorations,
            icon: None,
            title: title.into(),
            seat,
            viewport,
            called: None,
            clipboard,
            cursor: None,
            cursor_buffer: None,
        };
        new.prepare();
        if let Some(manager) = bound::<XdgToplevelIconManagerV1>(&globals, &q) {
            // without this, desktops only know the icon of apps that have a menu entry
            let one = manager.create_icon(&q, ());
            for picture in icon {
                if let Ok(buffer) = new.buffer(picture.w, picture.h) {
                    one.add_buffer(&buffer.buffer, 1);
                    let mut buffer = std::mem::ManuallyDrop::new(buffer); // the desktop keeps it for as long as the window is there
                    buffer.memory.pixels()[..picture.pixels.len()].copy_from_slice(&picture.pixels);
                }
            }
            manager.set_icon(&new.role.toplevel, Some(&one));
            new.icon = Some((manager, one));
        }
        new.appear()?;
        new.activate(&std::env::var("XDG_ACTIVATION_TOKEN").unwrap_or_default());
        Ok(new)
    }

    /// Asks the desktop for the window's size, which comes before the first picture.
    fn appear(&mut self) -> Res<()> {
        self.state.surface.commit();
        let end = Instant::now() + Duration::from_secs(10);
        while !self.state.configured {
            self.queue.blocking_dispatch(&mut self.state)?;
            if Instant::now() > end {
                return failed("The desktop doesn't give the window a size.");
            }
        }
        Ok(())
    }

    /// The frame is that of the desktop, if it has one for its windows.
    fn prepare(&self) {
        if let Some(decoration) = &self.role.decoration {
            decoration.set_mode(Mode::ServerSide);
        }
        let least = least_size(self.state.text_size);
        self.role.toplevel.set_min_size(least.0, least.1);
    }

    fn activate(&self, token: &str) {
        if let Some(activation) = self.activation.as_ref().filter(|_| !token.is_empty()) {
            activation.activate(token.into(), &self.state.surface);
        }
    }

    /// Wayland lets no window come to the front, or back from the panel, without a token of the program that called it. So it goes away, and comes as a new one.
    fn come_anew(&mut self) -> Res<()> {
        let q = self.queue.handle();
        let state = &mut self.state;
        state.surface.attach(None, 0, 0);
        state.surface.commit();
        self.role.end();
        self.role = Role::new(&self.shell, &state.surface, &self.title, self.decorations.as_ref(), &q);
        if let Some((manager, icon)) = &self.icon {
            manager.set_icon(&self.role.toplevel, Some(icon));
        }
        if state.filled {
            self.role.toplevel.set_maximized();
        }
        (state.configured, state.waiting) = (false, false);
        state.buffers.clear();
        self.prepare();
        self.appear()
    }

    fn buffer(&self, w: i32, h: i32) -> Res<Buffer> {
        let q = self.queue.handle();
        let bytes = w as usize * h as usize * 4;
        let (memory, file) = Memory::new(bytes)?;
        let pool = self.state.shm.create_pool(file.as_fd(), bytes as i32, &q, ());
        let buffer = pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Argb8888, &q, ());
        pool.destroy();
        Ok(Buffer { buffer, memory, busy: false, old: rect(0, 0, w, h) })
    }

    fn put_cursor(&mut self) {
        let (Some(pointer), Some(shape)) = (self.state.pointer.clone(), self.cursor) else { return };
        let q = self.queue.handle();
        let serial = self.state.enter_serial;
        if let Some(manager) = &self.shapes {
            use wp_cursor_shape_device_v1::Shape as Its;
            let device = self.state.shape_device.get_or_insert_with(|| manager.get_pointer(&pointer, &q, ()));
            let its = match shape {
                Shape::Arrow => Its::Default,
                Shape::Text => Its::Text,
                Shape::Columns => Its::EwResize,
                Shape::Rows => Its::NsResize,
                Shape::Falling => Its::NwseResize,
                Shape::Rising => Its::NeswResize,
            };
            device.set_shape(serial, its);
            return;
        }
        let scale = self.state.scale.ceil() as i32;
        if let Some((picture, x, y)) = pointer::load(shape, scale) {
            let (w, h) = ((picture.w + scale - 1) / scale * scale, (picture.h + scale - 1) / scale * scale); // desktops want whole pixels of the look
            let Ok(mut buffer) = self.buffer(w, h) else { return };
            for y in 0..picture.h {
                let from = (y * picture.w) as usize;
                buffer.memory.pixels()[(y * w) as usize..][..picture.w as usize].copy_from_slice(&picture.pixels[from..from + picture.w as usize]);
            }
            let surface = &self.cursor_surface;
            if surface.version() >= 3 {
                surface.set_buffer_scale(scale);
            }
            surface.attach(Some(&buffer.buffer), 0, 0);
            surface.damage(0, 0, i32::MAX, i32::MAX);
            surface.commit();
            pointer.set_cursor(serial, Some(surface), x / scale, y / scale);
            self.cursor_buffer = Some(buffer);
        }
    }
}

fn bound<T: Proxy + 'static>(globals: &GlobalList, q: &QueueHandle<State>) -> Option<T>
where
    State: Dispatch<T, ()>,
{
    globals.bind(q, 1..=1, ()).ok()
}

impl Window for Wayland {
    fn file(&self) -> BorrowedFd<'_> {
        self.connection.as_fd()
    }

    fn events(&mut self) -> Res<Vec<Event>> {
        let entered = self.state.enter_serial;
        loop {
            self.queue.dispatch_pending(&mut self.state)?;
            match self.queue.flush() {
                Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                other => other?,
            }
            let Some(guard) = self.queue.prepare_read() else { continue };
            match guard.read() {
                Ok(0) => break,
                Ok(_) => {}
                Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(e) => return Err(e.into()),
            }
        }
        self.queue.dispatch_pending(&mut self.state)?;
        if self.state.enter_serial != entered {
            self.put_cursor();
        }
        if let Some(repeat) = &mut self.state.repeat
            && let Some(rate) = self.state.rate
            && repeat.next <= Instant::now()
        {
            self.state.events.push(Event::Key(repeat.key.clone()));
            repeat.next = Instant::now() + rate;
        }
        if self.state.activated {
            self.called = None;
        } else if self.called.is_some_and(|then| then.elapsed() > CALLED) {
            self.called = None;
            self.come_anew()?;
        }
        let _ = self.queue.flush();
        Ok(std::mem::take(&mut self.state.events))
    }

    fn patience(&self) -> Option<f64> {
        self.state.rate?; // some turn off that a held key comes again
        self.state.repeat.as_ref().map(|r| r.next.saturating_duration_since(Instant::now()).as_secs_f64())
    }

    fn size(&self) -> (i32, i32) {
        let ((w, h), scale) = (self.state.size, self.state.scale);
        ((w as f64 * scale).round() as i32, (h as f64 * scale).round() as i32)
    }

    fn scale(&self) -> f64 {
        self.state.scale
    }

    fn filled(&self) -> bool {
        self.state.filled
    }

    fn wants_frame(&self) -> bool {
        !self.state.decorated && !is_tiling()
    }

    fn ready(&self) -> bool {
        self.state.configured && !self.state.waiting && (self.state.buffers.len() < 3 || self.state.buffers.iter().any(|b| !b.busy))
    }

    fn show(&mut self, canvas: &Canvas, part: Rect) -> Res<()> {
        let (w, h) = (canvas.w, canvas.h);
        if self.state.buffer_size != (w, h) {
            self.state.buffer_size = (w, h);
            self.state.buffers.clear();
        }
        for buffer in &mut self.state.buffers {
            buffer.old = buffer.old.or(part);
        }
        let free = match self.state.buffers.iter().position(|b| !b.busy) {
            Some(n) => n,
            None => {
                let new = self.buffer(w, h)?;
                self.state.buffers.push(new);
                self.state.buffers.len() - 1
            }
        };
        let q = self.queue.handle();
        let state = &mut self.state;
        let buffer = &mut state.buffers[free];
        let old = std::mem::take(&mut buffer.old);
        let target = buffer.memory.pixels();
        for y in old.y..old.bottom() {
            let line = (y * w + old.x) as usize..(y * w + old.right()) as usize;
            target[line.clone()].copy_from_slice(&canvas.pixels[line]);
        }
        buffer.busy = true;
        let surface = &state.surface;
        surface.attach(Some(&buffer.buffer), 0, 0);
        if surface.version() >= 4 {
            surface.damage_buffer(part.x, part.y, part.w, part.h);
        } else {
            surface.damage(0, 0, i32::MAX, i32::MAX);
        }
        if let Some(viewport) = &self.viewport {
            viewport.set_destination(state.size.0, state.size.1);
        } else if surface.version() >= 3 {
            surface.set_buffer_scale(state.scale as i32);
        }
        self.role.xdg.set_window_geometry(0, 0, state.size.0, state.size.1);
        surface.frame(&q, ());
        state.waiting = true;
        surface.commit();
        let _ = self.queue.flush();
        Ok(())
    }

    fn cursor(&mut self, shape: Shape) {
        self.cursor = Some(shape);
        self.put_cursor();
    }

    fn drag(&mut self) {
        self.role.toplevel._move(&self.seat, self.state.serial);
    }

    fn pull(&mut self, edges: Edges) {
        let edge = match (edges.left, edges.right, edges.top, edges.bottom) {
            (true, _, true, _) => ResizeEdge::TopLeft,
            (_, true, true, _) => ResizeEdge::TopRight,
            (true, _, _, true) => ResizeEdge::BottomLeft,
            (_, true, _, true) => ResizeEdge::BottomRight,
            (true, ..) => ResizeEdge::Left,
            (_, true, ..) => ResizeEdge::Right,
            (_, _, true, _) => ResizeEdge::Top,
            _ => ResizeEdge::Bottom,
        };
        self.role.toplevel.resize(&self.seat, self.state.serial, edge);
    }

    fn menu(&mut self, x: i32, y: i32) {
        let scale = self.state.scale;
        self.role.toplevel.show_window_menu(&self.seat, self.state.serial, (x as f64 / scale) as i32, (y as f64 / scale) as i32);
    }

    fn minimize(&mut self) {
        self.role.toplevel.set_minimized();
    }

    fn maximize(&mut self, on: bool) {
        if on {
            self.role.toplevel.set_maximized();
        } else {
            self.role.toplevel.unset_maximized();
            self.role.toplevel.unset_fullscreen();
        }
    }

    fn raise(&mut self, token: &str) {
        self.activate(token);
        self.called = Some(Instant::now());
    }

    fn copy(&mut self, text: &str) {
        let q = self.queue.handle();
        if let Some((manager, device)) = &self.clipboard {
            self.state.copied = text.into();
            let source = manager.create_data_source(&q, ());
            for kind in PLAIN {
                source.offer(kind.into());
            }
            device.set_selection(Some(&source), self.state.serial);
            self.state.source = Some(source);
        }
    }

    fn paste(&mut self) {
        if self.state.source.is_some() {
            // nobody would write it while we wait below
            self.state.events.push(Event::Pasted(self.state.copied.clone()));
            return;
        }
        let Some(offer) = &self.state.offer else { return };
        let Some(kind) = self.state.offers.get(&offer.id().protocol_id()).and_then(|kinds| PLAIN.iter().find(|p| kinds.iter().any(|k| k == *p))) else { return };
        let Ok((from, to)) = rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC) else { return };
        offer.receive(kind.to_string(), to.as_fd());
        drop(to);
        let _ = self.queue.flush();
        // Numbers and names are short, so what doesn't come at once isn't one
        if crate::base::wait_for(&[from.as_fd()], Some(0.3))[0] {
            let mut data = [0u8; 256];
            if let Ok(got) = std::fs::File::from(from).read(&mut data) {
                self.state.events.push(Event::Pasted(String::from_utf8_lossy(&data[..got]).into_owned()));
            }
        }
    }

    fn name(&mut self) -> String {
        let Some(exporter) = &self.exporter else { return String::new() };
        self.state.name.clear();
        let new = exporter.export_toplevel(&self.state.surface, &self.queue.handle(), ());
        if let Some(old) = self.exported.replace(new) {
            old.destroy();
        }
        if self.queue.roundtrip(&mut self.state).is_err() || self.state.name.is_empty() { String::new() } else { format!("wayland:{}", self.state.name) }
    }
}

impl State {
    /// The finger is gone. pressed: what it touched counts as pressed.
    fn lift(&mut self, pressed: bool) {
        if self.finger.take().is_some() {
            let (button, leave) = (Event::Button(LEFT, false), Event::Leave);
            self.events.extend(if pressed { [button, leave] } else { [leave, button] });
        }
    }

    fn active(&mut self, focused: bool, activated: bool) {
        let is = |s: &State| if s.keyboard.is_some() { s.focused } else { s.activated };
        let before = is(self);
        (self.focused, self.activated) = (focused, activated);
        if is(self) != before {
            self.events.push(Event::Active(is(self)));
        }
    }

    fn rescale(&mut self, scale: f64) {
        if scale > 0.0 && scale != self.scale {
            self.scale = scale;
            self.events.push(Event::Size);
        }
    }

    /// For desktops that only know whole scales: the largest one of the screens that the window is on.
    fn scale_of_outputs(&mut self) {
        if !self.fractional && self.surface.version() < 6 && self.surface.version() >= 3 {
            let scale = self.on_outputs.iter().filter_map(|o| self.outputs.get(o)).max().copied().unwrap_or(1);
            self.rescale(scale as f64);
        }
    }

    fn key(&self, code: u16, down: bool) -> Key {
        let place = Keycode::from_x11(code as u32 + X_OFFSET as u32);
        let table = self.layouts.last().map(|l| &l.1);
        let look = |mods: u32| table.and_then(|t| t.lookup(GroupIndex(self.group), ModifierMask(mods), place).into_iter().next());
        let mut mods = Mods(0);
        for (one, bit) in [(SHIFT, 1), (CTRL, 4), (ALT, 8), (SUPER, 64)] {
            mods = mods.with(one, self.mods & bit != 0);
        }
        Key { code, sign: look(0).map_or(Keysym(0), |k| k.keysym()), letter: look(self.mods).and_then(|k| k.char()), mods, down, again: false }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    /// A screen was plugged in, or is gone.
    fn event(s: &mut State, registry: &WlRegistry, event: wl_registry::Event, _: &GlobalListContents, _: &Connection, q: &QueueHandle<State>) {
        match event {
            wl_registry::Event::Global { name, interface, version } if interface == "wl_output" => {
                let _: WlOutput = registry.bind(name, version.min(4), q, name);
            }
            wl_registry::Event::GlobalRemove { name } if s.outputs.remove(&name).is_some() => {
                s.on_outputs.retain(|o| *o != name);
                s.scale_of_outputs();
            }
            _ => {}
        }
    }
}

impl Dispatch<XdgWmBase, ()> for State {
    fn event(_: &mut State, shell: &XdgWmBase, event: xdg_wm_base::Event, _: &(), _: &Connection, _: &QueueHandle<State>) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            shell.pong(serial);
        }
    }
}

impl Dispatch<XdgSurface, ()> for State {
    fn event(s: &mut State, surface: &XdgSurface, event: xdg_surface::Event, _: &(), _: &Connection, _: &QueueHandle<State>) {
        let xdg_surface::Event::Configure { serial } = event else { return };
        surface.ack_configure(serial);
        let size = match s.asked_size.take() {
            Some(size) => size,
            None if s.usual_size.0 == 0 => first_size(s.text_size, s.room),
            None if s.filled && !s.asked_filled && s.usual_size.0 > 0 => s.usual_size,
            None => s.size,
        };
        if !s.asked_filled {
            s.usual_size = size;
        }
        if !s.configured || size != s.size || s.asked_filled != s.filled {
            s.events.push(Event::Size);
        }
        (s.size, s.filled, s.configured) = (size, s.asked_filled, true);
        let (focused, activated) = (s.focused, s.asked_activated);
        s.active(focused, activated);
    }
}

impl Dispatch<XdgToplevel, ()> for State {
    fn event(s: &mut State, _: &XdgToplevel, event: xdg_toplevel::Event, _: &(), _: &Connection, _: &QueueHandle<State>) {
        match event {
            xdg_toplevel::Event::Configure { width, height, states } => {
                let has = |state: xdg_toplevel::State| states.as_chunks::<4>().0.iter().any(|one| u32::from_ne_bytes(*one) == state as u32);
                s.asked_size = (width > 0 && height > 0).then_some((width, height));
                s.asked_filled = has(xdg_toplevel::State::Maximized) || has(xdg_toplevel::State::Fullscreen);
                s.asked_activated = has(xdg_toplevel::State::Activated);
            }
            xdg_toplevel::Event::ConfigureBounds { width, height } => s.room = (width > 0 && height > 0).then_some((width, height + 90)), // it has left out the panels already
            xdg_toplevel::Event::Close => s.events.push(Event::Close),
            _ => {}
        }
    }
}

impl Dispatch<ZxdgExportedV2, ()> for State {
    fn event(s: &mut State, _: &ZxdgExportedV2, event: zxdg_exported_v2::Event, _: &(), _: &Connection, _: &QueueHandle<State>) {
        if let zxdg_exported_v2::Event::Handle { handle } = event {
            s.name = handle;
        }
    }
}

impl Dispatch<ZxdgToplevelDecorationV1, ()> for State {
    fn event(s: &mut State, _: &ZxdgToplevelDecorationV1, event: zxdg_toplevel_decoration_v1::Event, _: &(), _: &Connection, _: &QueueHandle<State>) {
        if let zxdg_toplevel_decoration_v1::Event::Configure { mode } = event {
            s.decorated = mode == WEnum::Value(Mode::ServerSide);
            s.events.push(Event::Size);
        }
    }
}

impl Dispatch<WpFractionalScaleV1, ()> for State {
    fn event(s: &mut State, _: &WpFractionalScaleV1, event: wp_fractional_scale_v1::Event, _: &(), _: &Connection, _: &QueueHandle<State>) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            s.rescale(scale as f64 / 120.0);
        }
    }
}

impl Dispatch<WlSurface, ()> for State {
    fn event(s: &mut State, surface: &WlSurface, event: wl_surface::Event, _: &(), _: &Connection, _: &QueueHandle<State>) {
        if *surface != s.surface {
            return; // the pointer
        }
        match event {
            wl_surface::Event::Enter { output } => s.on_outputs.extend(output.data::<u32>()),
            wl_surface::Event::Leave { output } => s.on_outputs.retain(|o| Some(o) != output.data::<u32>()),
            wl_surface::Event::PreferredBufferScale { factor } if !s.fractional => s.rescale(factor as f64),
            _ => {}
        }
        s.scale_of_outputs();
    }
}

impl Dispatch<WlOutput, u32> for State {
    fn event(s: &mut State, _: &WlOutput, event: wl_output::Event, name: &u32, _: &Connection, _: &QueueHandle<State>) {
        if let wl_output::Event::Scale { factor } = event {
            s.outputs.insert(*name, factor);
            s.scale_of_outputs();
        }
    }
}

impl Dispatch<WlBuffer, ()> for State {
    fn event(s: &mut State, buffer: &WlBuffer, event: wl_buffer::Event, _: &(), _: &Connection, _: &QueueHandle<State>) {
        if let wl_buffer::Event::Release = event
            && let Some(one) = s.buffers.iter_mut().find(|b| b.buffer == *buffer)
        {
            one.busy = false;
        }
    }
}

impl Dispatch<WlCallback, ()> for State {
    fn event(s: &mut State, _: &WlCallback, event: wl_callback::Event, _: &(), _: &Connection, _: &QueueHandle<State>) {
        if let wl_callback::Event::Done { .. } = event {
            s.waiting = false;
        }
    }
}

impl Dispatch<WlSeat, ()> for State {
    fn event(s: &mut State, seat: &WlSeat, event: wl_seat::Event, _: &(), _: &Connection, q: &QueueHandle<State>) {
        let wl_seat::Event::Capabilities { capabilities: WEnum::Value(can) } = event else { return };
        if can.contains(wl_seat::Capability::Pointer) != s.pointer.is_some() {
            if let Some(device) = s.shape_device.take() {
                device.destroy();
            }
            match s.pointer.take() {
                Some(gone) if gone.version() >= 3 => gone.release(),
                Some(_) => {}
                None => s.pointer = Some(seat.get_pointer(q, ())),
            }
            s.events.push(Event::Leave);
        }
        if can.contains(wl_seat::Capability::Keyboard) != s.keyboard.is_some() {
            match s.keyboard.take() {
                Some(gone) if gone.version() >= 3 => gone.release(),
                Some(_) => {}
                None => s.keyboard = Some(seat.get_keyboard(q, ())),
            }
            s.repeat = None;
            let activated = s.activated;
            s.active(false, activated);
        }
        if can.contains(wl_seat::Capability::Touch) != s.touch.is_some() {
            match s.touch.take() {
                Some(gone) if gone.version() >= 3 => gone.release(),
                Some(_) => {}
                None => s.touch = Some(seat.get_touch(q, ())),
            }
            s.lift(false);
        }
    }
}

impl Dispatch<WlPointer, ()> for State {
    fn event(s: &mut State, _: &WlPointer, event: wl_pointer::Event, _: &(), _: &Connection, _: &QueueHandle<State>) {
        match event {
            wl_pointer::Event::Enter { serial, surface_x, surface_y, .. } => {
                s.enter_serial = serial;
                s.events.push(Event::Move(surface_x * s.scale, surface_y * s.scale));
            }
            wl_pointer::Event::Motion { surface_x, surface_y, .. } => s.events.push(Event::Move(surface_x * s.scale, surface_y * s.scale)),
            wl_pointer::Event::Leave { .. } => s.events.push(Event::Leave),
            wl_pointer::Event::Button { serial, button, state, .. } => {
                s.serial = serial;
                s.events.push(Event::Button(button as u16, state == WEnum::Value(wl_pointer::ButtonState::Pressed)));
            }
            // a wheel says its steps in one of three ways, and all of them come before the frame
            wl_pointer::Event::AxisValue120 { axis: WEnum::Value(wl_pointer::Axis::VerticalScroll), value120 } => s.steps = Some(s.steps.unwrap_or(0.0) + value120 as f64 / 120.0),
            wl_pointer::Event::AxisDiscrete { axis: WEnum::Value(wl_pointer::Axis::VerticalScroll), discrete } => s.steps = Some(s.steps.unwrap_or(0.0) + discrete as f64),
            wl_pointer::Event::Axis { axis: WEnum::Value(wl_pointer::Axis::VerticalScroll), value, .. } => {
                s.scrolled += value / 15.0;
                if s.pointer.as_ref().is_some_and(|p| p.version() < 5) {
                    s.events.push(Event::Wheel(std::mem::take(&mut s.scrolled)));
                }
            }
            wl_pointer::Event::Frame => {
                let (steps, scrolled) = (s.steps.take(), std::mem::take(&mut s.scrolled));
                if steps.is_some() || scrolled != 0.0 {
                    s.events.push(Event::Wheel(steps.unwrap_or(scrolled)));
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<WlTouch, ()> for State {
    fn event(s: &mut State, _: &WlTouch, event: wl_touch::Event, _: &(), _: &Connection, _: &QueueHandle<State>) {
        match event {
            wl_touch::Event::Down { serial, id, x, y, .. } if s.finger.is_none() => {
                (s.serial, s.finger) = (serial, Some(id));
                s.events.extend([Event::Move(x * s.scale, y * s.scale), Event::Button(LEFT, true)]);
            }
            wl_touch::Event::Motion { id, x, y, .. } if s.finger == Some(id) => s.events.push(Event::Move(x * s.scale, y * s.scale)),
            wl_touch::Event::Up { id, .. } if s.finger == Some(id) => s.lift(true),
            wl_touch::Event::Cancel => s.lift(false),
            _ => {}
        }
    }
}

impl Dispatch<WlKeyboard, ()> for State {
    fn event(s: &mut State, _: &WlKeyboard, event: wl_keyboard::Event, _: &(), _: &Connection, _: &QueueHandle<State>) {
        match event {
            wl_keyboard::Event::Keymap { format: WEnum::Value(wl_keyboard::KeymapFormat::XkbV1), fd, size } => {
                let text = layout_text(&fd, size as usize).unwrap_or_default();
                // Our own virtual keyboard has the same layout as the real one, and desktops change between them at every click of it
                if let Some(known) = s.layouts.iter().position(|l| l.0 == text) {
                    let known = s.layouts.remove(known);
                    s.layouts.push(known);
                } else if let Ok(map) = kbvm::xkb::Context::default().keymap_from_bytes(&mut Vec::new(), None, &text) {
                    if s.layouts.len() > 3 {
                        s.layouts.remove(0);
                    }
                    s.layouts.push((text, map.to_builder().build_lookup_table()));
                }
            }
            wl_keyboard::Event::Enter { serial, .. } => {
                s.serial = serial;
                let activated = s.activated;
                s.active(true, activated);
            }
            wl_keyboard::Event::Leave { .. } => {
                s.repeat = None;
                let activated = s.activated;
                s.active(false, activated);
            }
            wl_keyboard::Event::Modifiers { mods_depressed, mods_latched, mods_locked, group, .. } => {
                s.mods = mods_depressed | mods_latched | mods_locked;
                s.group = group;
            }
            wl_keyboard::Event::Key { serial, key, state, .. } => {
                s.serial = serial;
                let down = state == WEnum::Value(wl_keyboard::KeyState::Pressed);
                let key = s.key(key as u16, down);
                if down && Mods::of_key(key.code).is_none() {
                    s.repeat = Some(Repeat { key: Key { again: true, ..key.clone() }, next: Instant::now() + s.delay });
                } else if s.repeat.as_ref().is_some_and(|r| r.key.code == key.code) {
                    s.repeat = None;
                }
                s.events.push(Event::Key(key));
            }
            wl_keyboard::Event::RepeatInfo { rate, delay } => {
                s.rate = (rate > 0).then(|| Duration::from_secs_f64(1.0 / rate as f64));
                s.delay = Duration::from_millis(delay.max(0) as u64);
            }
            _ => {}
        }
    }
}

fn layout_text(file: &OwnedFd, size: usize) -> Res<Vec<u8>> {
    use rustix::mm::{MapFlags, ProtFlags, mmap, munmap};
    // SAFETY: the desktop says that the file has this size, and doesn't change it any more. It is copied at once.
    let mut text = unsafe {
        let start = mmap(std::ptr::null_mut(), size, ProtFlags::READ, MapFlags::PRIVATE, file, 0)?;
        let text = std::slice::from_raw_parts(start.cast::<u8>(), size).to_vec();
        munmap(start, size)?;
        text
    };
    while text.last() == Some(&0) {
        text.pop();
    }
    Ok(text)
}

impl Dispatch<WlDataDevice, ()> for State {
    fn event(s: &mut State, _: &WlDataDevice, event: wl_data_device::Event, _: &(), _: &Connection, _: &QueueHandle<State>) {
        match event {
            wl_data_device::Event::DataOffer { id } => {
                s.offers.insert(id.id().protocol_id(), vec![]);
            }
            wl_data_device::Event::Selection { id } => {
                if let Some(old) = std::mem::replace(&mut s.offer, id) {
                    s.offers.remove(&old.id().protocol_id());
                    old.destroy();
                }
            }
            // something is dragged over the window, which takes nothing
            wl_data_device::Event::Enter { id: Some(id), .. } => {
                s.offers.remove(&id.id().protocol_id());
                id.destroy();
            }
            _ => {}
        }
    }

    event_created_child!(State, WlDataDevice, [wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, ())]);
}

impl Dispatch<WlDataOffer, ()> for State {
    fn event(s: &mut State, offer: &WlDataOffer, event: wl_data_offer::Event, _: &(), _: &Connection, _: &QueueHandle<State>) {
        if let wl_data_offer::Event::Offer { mime_type } = event {
            s.offers.entry(offer.id().protocol_id()).or_default().push(mime_type);
        }
    }
}

impl Dispatch<WlDataSource, ()> for State {
    fn event(s: &mut State, source: &WlDataSource, event: wl_data_source::Event, _: &(), _: &Connection, _: &QueueHandle<State>) {
        match event {
            wl_data_source::Event::Send { fd, .. } => {
                let text = s.copied.clone();
                std::thread::spawn(move || std::fs::File::from(fd).write_all(text.as_bytes())); // whoever wants it may take their time
            }
            // another program has copied something, or this one has once more
            wl_data_source::Event::Cancelled => {
                s.source.take_if(|now| now == source);
                source.destroy();
            }
            _ => {}
        }
    }
}

delegate_noop!(State: ignore WlShm);
delegate_noop!(State: ignore XdgToplevelIconManagerV1);
delegate_noop!(State: ignore WpCursorShapeDeviceV1);
delegate_noop!(State: WlCompositor);
delegate_noop!(State: WlShmPool);
delegate_noop!(State: WlDataDeviceManager);
delegate_noop!(State: WpViewporter);
delegate_noop!(State: WpViewport);
delegate_noop!(State: WpFractionalScaleManagerV1);
delegate_noop!(State: ZxdgDecorationManagerV1);
delegate_noop!(State: XdgActivationV1);
delegate_noop!(State: ZxdgExporterV2);
delegate_noop!(State: ignore XdgActivationTokenV1);
delegate_noop!(State: WpCursorShapeManagerV1);
delegate_noop!(State: XdgToplevelIconV1);
