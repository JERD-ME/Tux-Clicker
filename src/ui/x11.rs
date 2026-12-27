//! The window on X11.

use std::os::fd::{AsFd, BorrowedFd};

use kbvm::Keysym;
use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::Event as X;
use x11rb::protocol::render::{self, ConnectionExt as _};
use x11rb::protocol::xkb::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ButtonPressEvent, ChangeWindowAttributesAux, ClientMessageEvent, ConnectionExt as _, CreateGCAux, CreateWindowAux, EventMask, Gcontext, Gravity, ImageFormat, KeyPressEvent, PropMode,
    SelectionNotifyEvent, VisualClass, Window as XWindow, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use super::canvas::{Canvas, Picture, Rect};
use super::pointer::Shape;
use super::window::{Cursor, Edges, Event, Key, Window, first_size, is_tiling, least_size};
use crate::base::{Res, failed};
use crate::codes::{ALT, CTRL, Mods, SHIFT, SUPER, X_OFFSET, from_x_button};
use crate::portal::APP;

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        CLIPBOARD, TARGETS, UTF8_STRING, TUX_CLICKER_PASTE,
        WM_PROTOCOLS, WM_DELETE_WINDOW, WM_STATE, WM_CHANGE_STATE, WM_CLIENT_MACHINE,
        _MOTIF_WM_HINTS, _GTK_SHOW_WINDOW_MENU,
        _NET_ACTIVE_WINDOW, _NET_STARTUP_ID, _NET_STARTUP_INFO, _NET_STARTUP_INFO_BEGIN,
        _NET_WM_ICON, _NET_WM_MOVERESIZE, _NET_WM_NAME, _NET_WM_PID, _NET_WM_PING, _NET_WM_STATE,
        _NET_WM_STATE_FULLSCREEN, _NET_WM_STATE_MAXIMIZED_HORZ, _NET_WM_STATE_MAXIMIZED_VERT,
    }
}

pub struct X11 {
    x: RustConnection,
    root: XWindow,
    window: XWindow,
    gc: Gcontext,
    atoms: Atoms,
    size: (i32, i32),
    scale: f64,
    filled: bool,
    own_frame: bool,
    depth: u8,
    /// Where red, green and blue are in a pixel. None: as everywhere.
    masks: Option<[u32; 3]>,
    signs: Vec<u32>,
    signs_each: usize,
    first_key: u8,
    down: [u8; 32],
    argb: Option<render::Pictformat>,
    cursors: Option<x11rb::cursor::Handle>,
    copied: String,
    /// The last press of a mouse button: its number, and where.
    press: (u8, i16, i16),
    time: u32,
}

impl X11 {
    pub fn open(title: &str, text_size: i32, own_frame: bool, icon: &[Picture]) -> Res<X11> {
        let (x, root) = crate::x11::connect()?;
        let screen = x.setup().roots.iter().find(|s| s.root == root).cloned();
        let Some(screen) = screen else { return failed("The X server has no screen.") };
        let atoms = Atoms::new(&x)?.reply()?;
        let settings = x11rb::resource_manager::new_from_default(&x).ok();
        let dpi = settings.as_ref().and_then(|s| s.get_value::<f64>("Xft.dpi", "").ok().flatten()).unwrap_or(96.0);
        let scale = (dpi / 96.0).clamp(1.0, 4.0);
        let room = (screen.width_in_pixels as f64 / scale, screen.height_in_pixels as f64 / scale);
        let real = |(w, h): (i32, i32)| ((w as f64 * scale).round() as i32, (h as f64 * scale).round() as i32);
        let size = real(first_size(text_size, Some((room.0 as i32, room.1 as i32))));

        let window = x.generate_id()?;
        let events = EventMask::EXPOSURE
            | EventMask::STRUCTURE_NOTIFY
            | EventMask::PROPERTY_CHANGE
            | EventMask::FOCUS_CHANGE
            | EventMask::KEY_PRESS
            | EventMask::KEY_RELEASE
            | EventMask::BUTTON_PRESS
            | EventMask::BUTTON_RELEASE
            | EventMask::POINTER_MOTION
            | EventMask::ENTER_WINDOW
            | EventMask::LEAVE_WINDOW;
        let place = ((screen.width_in_pixels as i32 - size.0) / 2, (screen.height_in_pixels as i32 - size.1) / 2);
        x.create_window(x11rb::COPY_DEPTH_FROM_PARENT, window, root, place.0 as i16, place.1 as i16, size.0 as u16, size.1 as u16, 0, WindowClass::INPUT_OUTPUT, 0, &CreateWindowAux::new().event_mask(events).bit_gravity(Gravity::NORTH_WEST))?;
        let gc = x.generate_id()?;
        x.create_gc(gc, window, &CreateGCAux::new().graphics_exposures(0))?;

        let text = |name: Atom, kind: Atom, text: &[u8]| x.change_property8(PropMode::REPLACE, window, name, kind, text);
        text(AtomEnum::WM_NAME.into(), AtomEnum::STRING.into(), title.as_bytes())?;
        text(atoms._NET_WM_NAME, atoms.UTF8_STRING, title.as_bytes())?;
        text(AtomEnum::WM_CLASS.into(), AtomEnum::STRING.into(), format!("{APP}\0{APP}\0").as_bytes())?;
        text(atoms.WM_CLIENT_MACHINE, AtomEnum::STRING.into(), rustix::system::uname().nodename().to_bytes())?;
        x.change_property32(PropMode::REPLACE, window, atoms.WM_PROTOCOLS, AtomEnum::ATOM, &[atoms.WM_DELETE_WINDOW, atoms._NET_WM_PING])?;
        x.change_property32(PropMode::REPLACE, window, atoms._NET_WM_PID, AtomEnum::CARDINAL, &[std::process::id()])?;
        let mut pictures = vec![];
        for one in icon {
            pictures.extend([one.w as u32, one.h as u32]);
            pictures.extend(&one.pixels);
        }
        x.change_property32(PropMode::REPLACE, window, atoms._NET_WM_ICON, AtomEnum::CARDINAL, &pictures)?;
        let least = real(least_size(text_size));
        let mut hints = x11rb::properties::WmSizeHints::new();
        hints.min_size = Some((least.0.min(size.0), least.1.min(size.1)));
        hints.size = Some((x11rb::properties::WmSizeHintsSpecification::ProgramSpecified, size.0, size.1));
        hints.set_normal_hints(&x, window)?;
        let mut hints = x11rb::properties::WmHints::new();
        hints.input = Some(true);
        hints.set(&x, window)?;

        if x.xkb_use_extension(1, 0)?.reply().is_ok_and(|r| r.supported) {
            let repeat = xkb::PerClientFlag::DETECTABLE_AUTO_REPEAT;
            let _ = x.xkb_per_client_flags(xkb::ID::USE_CORE_KBD.into(), repeat, repeat, xkb::BoolCtrl::default(), xkb::BoolCtrl::default(), xkb::BoolCtrl::default())?.reply();
        }
        let visual = screen.allowed_depths.iter().flat_map(|d| &d.visuals).find(|v| v.visual_id == screen.root_visual);
        let masks = visual.filter(|v| v.class == VisualClass::TRUE_COLOR).map(|v| [v.red_mask, v.green_mask, v.blue_mask]).filter(|m| *m != [0xff0000, 0xff00, 0xff]);
        let argb = x.render_query_pict_formats().ok().and_then(|c| c.reply().ok()).and_then(|r| r.formats.iter().find(|f| f.depth == 32 && f.direct.alpha_mask == 0xff && f.direct.red_shift == 16).map(|f| f.id));
        let number = x.setup().roots.iter().position(|s| s.root == root).unwrap_or(0);
        let cursors = settings.and_then(|s| x11rb::cursor::Handle::new(&x, number, &s).ok()?.reply().ok());
        let mut new = X11 {
            root,
            window,
            gc,
            atoms,
            size,
            scale,
            filled: false,
            own_frame,
            depth: screen.root_depth,
            masks,
            signs: vec![],
            signs_each: 1,
            first_key: x.setup().min_keycode,
            down: [0; 32],
            argb,
            cursors,
            copied: String::new(),
            press: (0, 0, 0),
            time: x11rb::CURRENT_TIME,
            x,
        };
        new.read_signs()?;
        new.frame(own_frame);
        new.started()?;
        new.x.map_window(window)?;
        new.x.flush()?;
        Ok(new)
    }

    /// Tells the desktop that the start is over, or it would show a clock at the pointer for a while.
    fn started(&self) -> Res<()> {
        let id = std::env::var("DESKTOP_STARTUP_ID").unwrap_or_default();
        if id.is_empty() {
            return Ok(());
        }
        self.x.change_property8(PropMode::REPLACE, self.window, self.atoms._NET_STARTUP_ID, self.atoms.UTF8_STRING, id.as_bytes())?;
        let message = format!("remove: ID=\"{}\"\0", id.replace('\\', "\\\\").replace('"', "\\\""));
        for (n, part) in message.as_bytes().chunks(20).enumerate() {
            let mut data = [0u8; 20];
            data[..part.len()].copy_from_slice(part);
            let kind = if n == 0 { self.atoms._NET_STARTUP_INFO_BEGIN } else { self.atoms._NET_STARTUP_INFO };
            self.x.send_event(false, self.root, EventMask::PROPERTY_CHANGE, ClientMessageEvent::new(8, self.window, kind, data))?;
        }
        Ok(())
    }

    fn read_signs(&mut self) -> Res<()> {
        let setup = self.x.setup();
        let (first, count) = (setup.min_keycode, setup.max_keycode - setup.min_keycode + 1);
        let map = self.x.get_keyboard_mapping(first, count)?.reply()?;
        (self.first_key, self.signs_each, self.signs) = (first, map.keysyms_per_keycode.max(1) as usize, map.keysyms);
        Ok(())
    }

    /// What is on a key. The first four are: the first layout, without and with Shift, and the second one.
    fn sign(&self, key: u8, column: usize) -> u32 {
        if column >= self.signs_each {
            return 0;
        }
        key.checked_sub(self.first_key).and_then(|k| self.signs.get(k as usize * self.signs_each + column)).copied().unwrap_or(0)
    }

    fn key(&mut self, e: &KeyPressEvent, down: bool) -> Option<Key> {
        let code = e.detail.checked_sub(X_OFFSET)? as u16;
        let state = u16::from(e.state);
        let group = if state >> 13 & 3 != 0 && self.sign(e.detail, 2) != 0 { 2 } else { 0 };
        let sign = self.sign(e.detail, group);
        let shifted = match self.sign(e.detail, group + 1) {
            0 => sign,
            other => other,
        };
        let pad = (0xff80..=0xffbd).contains(&shifted);
        let shift = state & 1 != 0;
        let typed = if if pad { shift != (state & 16 != 0) } else { shift } { shifted } else { sign };
        let mut mods = Mods(0);
        for (one, bit) in [(SHIFT, 1), (CTRL, 4), (ALT, 8), (SUPER, 64)] {
            mods = mods.with(one, state & bit != 0);
        }
        let (byte, bit) = (e.detail as usize / 8, 1 << (e.detail % 8));
        let again = down && self.down[byte] & bit != 0;
        self.down[byte] = if down { self.down[byte] | bit } else { self.down[byte] & !bit };
        Some(Key { code, sign: Keysym(sign), letter: Keysym(typed).char(), mods, down, again })
    }

    fn event(&mut self, event: X, out: &mut Vec<Event>) -> Res<()> {
        match event {
            X::Expose(_) => out.push(Event::Size),
            X::ConfigureNotify(e) if e.window == self.window => {
                let size = (e.width as i32, e.height as i32);
                if size != self.size {
                    self.size = size;
                    out.push(Event::Size);
                }
            }
            X::PropertyNotify(e) if e.atom == self.atoms._NET_WM_STATE => {
                let state = self.x.get_property(false, self.window, self.atoms._NET_WM_STATE, AtomEnum::ATOM, 0, 64)?.reply()?;
                let all: Vec<u32> = state.value32().map(|v| v.collect()).unwrap_or_default();
                let has = |atom| all.contains(&atom);
                self.filled = has(self.atoms._NET_WM_STATE_FULLSCREEN) || has(self.atoms._NET_WM_STATE_MAXIMIZED_HORZ) && has(self.atoms._NET_WM_STATE_MAXIMIZED_VERT);
                out.push(Event::Size);
            }
            X::FocusIn(e) if !matches!(u8::from(e.mode), 1 | 2) && u8::from(e.detail) != 5 => out.push(Event::Active(true)), // not when a hotkey was pressed somewhere
            X::FocusOut(e) if !matches!(u8::from(e.mode), 1 | 2) && u8::from(e.detail) != 5 => {
                self.down = [0; 32];
                out.push(Event::Active(false));
            }
            X::EnterNotify(e) => out.push(Event::Move(e.event_x as f64, e.event_y as f64)),
            X::LeaveNotify(_) => out.push(Event::Leave),
            X::MotionNotify(e) => out.push(Event::Move(e.event_x as f64, e.event_y as f64)),
            X::ButtonPress(e) => self.button(&e, true, out),
            X::ButtonRelease(e) => self.button(&e, false, out),
            X::KeyPress(e) => {
                self.time = e.time;
                out.extend(self.key(&e, true).map(Event::Key));
            }
            X::KeyRelease(e) => out.extend(self.key(&e, false).map(Event::Key)),
            X::MappingNotify(_) => self.read_signs()?,
            X::ClientMessage(e) if e.type_ == self.atoms.WM_PROTOCOLS && e.format == 32 => {
                let words = e.data.as_data32();
                if words[0] == self.atoms.WM_DELETE_WINDOW {
                    out.push(Event::Close);
                } else if words[0] == self.atoms._NET_WM_PING {
                    let answer = ClientMessageEvent::new(32, self.root, self.atoms.WM_PROTOCOLS, words);
                    self.x.send_event(false, self.root, EventMask::SUBSTRUCTURE_NOTIFY | EventMask::SUBSTRUCTURE_REDIRECT, answer)?;
                }
            }
            X::SelectionRequest(e) => {
                let property = if e.property == x11rb::NONE { e.target } else { e.property };
                let fine = if e.target == self.atoms.TARGETS {
                    self.x.change_property32(PropMode::REPLACE, e.requestor, property, AtomEnum::ATOM, &[self.atoms.TARGETS, self.atoms.UTF8_STRING, AtomEnum::STRING.into()])?;
                    true
                } else if e.target == self.atoms.UTF8_STRING || e.target == u32::from(AtomEnum::STRING) {
                    self.x.change_property8(PropMode::REPLACE, e.requestor, property, e.target, self.copied.as_bytes())?;
                    true
                } else {
                    false
                };
                let answer = SelectionNotifyEvent { response_type: 31, sequence: 0, time: e.time, requestor: e.requestor, selection: e.selection, target: e.target, property: if fine { property } else { x11rb::NONE } };
                self.x.send_event(false, e.requestor, EventMask::NO_EVENT, answer)?;
            }
            X::SelectionNotify(e) if e.property == self.atoms.TUX_CLICKER_PASTE => {
                let text = self.x.get_property(true, self.window, e.property, self.atoms.UTF8_STRING, 0, 64)?.reply()?;
                out.push(Event::Pasted(String::from_utf8_lossy(&text.value).into_owned()));
            }
            _ => {}
        }
        Ok(())
    }

    fn button(&mut self, e: &ButtonPressEvent, down: bool, out: &mut Vec<Event>) {
        self.time = e.time;
        self.press = (e.detail, e.root_x, e.root_y);
        match e.detail {
            4 | 5 if down => out.push(Event::Wheel(if e.detail == 4 { -1.0 } else { 1.0 })),
            n => {
                if let Some(code) = from_x_button(n) {
                    out.push(Event::Move(e.event_x as f64, e.event_y as f64));
                    out.push(Event::Button(code, down));
                }
            }
        }
    }

    /// Asks the window manager for something.
    fn ask(&self, kind: Atom, words: [u32; 5]) {
        let message = ClientMessageEvent::new(32, self.window, kind, words);
        let _ = self.x.send_event(false, self.root, EventMask::SUBSTRUCTURE_NOTIFY | EventMask::SUBSTRUCTURE_REDIRECT, message);
        let _ = self.x.flush();
    }

    /// The window manager moves or resizes it from here on. It needs the pointer for that, which this window has while a button is down.
    fn hand_over(&self, how: u32) {
        let _ = self.x.ungrab_pointer(x11rb::CURRENT_TIME);
        self.ask(self.atoms._NET_WM_MOVERESIZE, [self.press.1 as u32, self.press.2 as u32, how, 1, 1]);
    }

    fn make_cursor(&self, picture: &Picture, x: i32, y: i32) -> Res<Option<u32>> {
        let Some(format) = self.argb else { return Ok(None) };
        let c = &self.x;
        let (pixmap, gc, drawing, cursor) = (c.generate_id()?, c.generate_id()?, c.generate_id()?, c.generate_id()?);
        let (w, h) = (picture.w as u16, picture.h as u16);
        c.create_pixmap(32, pixmap, self.root, w, h)?;
        c.create_gc(gc, pixmap, &CreateGCAux::new())?;
        let data: Vec<u8> = picture.pixels.iter().flat_map(|p| self.bytes(*p)).collect();
        c.put_image(ImageFormat::Z_PIXMAP, pixmap, gc, w, h, 0, 0, 0, 32, &data)?;
        c.render_create_picture(drawing, pixmap, format, &render::CreatePictureAux::new())?;
        c.render_create_cursor(cursor, drawing, x as u16, y as u16)?;
        c.render_free_picture(drawing)?;
        c.free_gc(gc)?;
        c.free_pixmap(pixmap)?;
        Ok(Some(cursor))
    }

    fn bytes(&self, pixel: u32) -> [u8; 4] {
        if self.x.setup().image_byte_order == x11rb::protocol::xproto::ImageOrder::LSB_FIRST { pixel.to_le_bytes() } else { pixel.to_be_bytes() }
    }

    /// The pixels as this screen wants them, which is seldom another way than ours.
    fn converted(&self, pixels: &[u32], out: &mut Vec<u8>) {
        let Some(masks) = self.masks else {
            out.extend(pixels.iter().flat_map(|p| self.bytes(*p)));
            return;
        };
        let each = self.x.setup().pixmap_formats.iter().find(|f| f.depth == self.depth).map_or(4, |f| f.bits_per_pixel as usize / 8);
        for pixel in pixels {
            let value = placed(*pixel, masks);
            out.extend(&self.bytes(value)[..each]);
        }
        while !out.len().is_multiple_of(4) {
            out.push(0);
        }
    }
}

/// A pixel of ours for a screen that has more or fewer steps of each color, such as 1024 or 32, or has them in other places.
fn placed(pixel: u32, masks: [u32; 3]) -> u32 {
    let part = |n: usize| {
        let (ours, first) = (pixel >> (16 - 8 * n) & 0xff, masks[n].trailing_zeros().min(31));
        let most = masks[n] >> first;
        (((ours as u64 * most as u64 + 127) / 255) as u32) << first
    };
    part(0) | part(1) | part(2)
}

impl Window for X11 {
    fn file(&self) -> BorrowedFd<'_> {
        self.x.stream().as_fd()
    }

    fn events(&mut self) -> Res<Vec<Event>> {
        let mut out = vec![];
        self.x.flush()?;
        while let Some(event) = self.x.poll_for_event()? {
            self.event(event, &mut out)?;
        }
        self.x.flush()?;
        Ok(out)
    }

    fn patience(&self) -> Option<f64> {
        None
    }

    fn size(&self) -> (i32, i32) {
        self.size
    }

    fn scale(&self) -> f64 {
        self.scale
    }

    fn filled(&self) -> bool {
        self.filled
    }

    fn wants_frame(&self) -> bool {
        self.own_frame && !is_tiling()
    }

    fn ready(&self) -> bool {
        true
    }

    fn show(&mut self, canvas: &Canvas, part: Rect) -> Res<()> {
        let most = (self.x.maximum_request_bytes().min(1 << 20) - 64) / 4;
        let rows = (most as i32 / part.w.max(1)).max(1);
        let mut y = part.y;
        while y < part.bottom() {
            let high = rows.min(part.bottom() - y);
            let mut data = Vec::with_capacity((part.w * high * 4) as usize);
            for line in y..y + high {
                let from = (line * canvas.w + part.x) as usize;
                self.converted(&canvas.pixels[from..from + part.w as usize], &mut data);
            }
            self.x.put_image(ImageFormat::Z_PIXMAP, self.window, self.gc, part.w as u16, high as u16, part.x as i16, y as i16, 0, self.depth, &data)?;
            y += high;
        }
        self.x.flush()?;
        Ok(())
    }

    fn cursor(&mut self, cursor: Cursor) {
        let usual = |shape: Shape| {
            let names: &[&str] = match shape {
                Shape::Arrow => &["left_ptr"],
                Shape::Text => &["xterm", "text"],
                Shape::Columns => &["ew-resize", "sb_h_double_arrow"],
                Shape::Rows => &["ns-resize", "sb_v_double_arrow"],
                Shape::Falling => &["nwse-resize", "bottom_right_corner"],
                Shape::Rising => &["nesw-resize", "bottom_left_corner"],
            };
            names.iter().filter_map(|name| self.cursors.as_ref()?.load_cursor(&self.x, name).ok()).find(|c| *c != x11rb::NONE)
        };
        let made = match cursor {
            Cursor::Drawn(picture, x, y) => self.make_cursor(&picture, x, y).ok().flatten(),
            Cursor::Usual(shape) => usual(shape),
        };
        let _ = self.x.change_window_attributes(self.window, &ChangeWindowAttributesAux::new().cursor(made.unwrap_or(x11rb::NONE)));
        if let Some(made) = made {
            let _ = self.x.free_cursor(made); // it lives on for as long as the window has it
        }
        let _ = self.x.flush();
    }

    fn drag(&mut self) {
        self.hand_over(8);
    }

    fn pull(&mut self, edges: Edges) {
        self.hand_over(match (edges.left, edges.right, edges.top, edges.bottom) {
            (true, _, true, _) => 0,
            (_, true, true, _) => 2,
            (_, true, _, true) => 4,
            (true, _, _, true) => 6,
            (_, _, true, _) => 1,
            (_, true, ..) => 3,
            (_, _, _, true) => 5,
            _ => 7,
        });
    }

    fn menu(&mut self, _x: i32, _y: i32) {
        let _ = self.x.ungrab_pointer(x11rb::CURRENT_TIME);
        self.ask(self.atoms._GTK_SHOW_WINDOW_MENU, [0, self.press.1 as u32, self.press.2 as u32, 0, 0]);
    }

    fn minimize(&mut self) {
        self.ask(self.atoms.WM_CHANGE_STATE, [3, 0, 0, 0, 0]);
    }

    fn maximize(&mut self, on: bool) {
        let a = &self.atoms;
        self.ask(a._NET_WM_STATE, [on as u32, a._NET_WM_STATE_MAXIMIZED_HORZ, a._NET_WM_STATE_MAXIMIZED_VERT, 1, 0]);
        if !on {
            self.ask(a._NET_WM_STATE, [0, a._NET_WM_STATE_FULLSCREEN, 0, 1, 0]);
        }
    }

    fn raise(&mut self, _token: &str) {
        let _ = self.x.map_window(self.window); // it may be minimized
        self.ask(self.atoms._NET_ACTIVE_WINDOW, [2, x11rb::CURRENT_TIME, 0, 0, 0]);
    }

    fn copy(&mut self, text: &str) {
        self.copied = text.into();
        let _ = self.x.set_selection_owner(self.window, self.atoms.CLIPBOARD, self.time);
        let _ = self.x.flush();
    }

    fn paste(&mut self) {
        let _ = self.x.convert_selection(self.window, self.atoms.CLIPBOARD, self.atoms.UTF8_STRING, self.atoms.TUX_CLICKER_PASTE, self.time);
        let _ = self.x.flush();
    }

    fn name(&mut self) -> String {
        format!("x11:{:x}", self.window)
    }

    fn frame(&mut self, own: bool) {
        self.own_frame = own;
        let hints = [2u32, 0, u32::from(!(own && !is_tiling())), 0, 0]; // only the part about the frame counts
        let _ = self.x.change_property32(PropMode::REPLACE, self.window, self.atoms._MOTIF_WM_HINTS, self.atoms._MOTIF_WM_HINTS, &hints);
        let _ = self.x.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_are_as_bright_on_every_screen() {
        assert_eq!(placed(0xffff_ffff, [0x3ff0_0000, 0xf_fc00, 0x3ff]), 0x3fff_ffff);
        assert_eq!(placed(0xffff_0000, [0xf800, 0x7e0, 0x1f]), 0xf800);
        assert_eq!(placed(0xff12_3456, [0xff, 0xff00, 0xff_0000]), 0x56_3412);
        assert_eq!(placed(0xff80_0000, [0x3ff0_0000, 0xf_fc00, 0x3ff]) >> 20, 514);
    }
}
