//! Windows, for programs: opening one, drawing in it, hearing about it.
//!
//! ```ignore
//! let mut window = Window::open(b"counter", 240, 120)?;
//! let theme = Theme::new(window.format());
//! window.surface().fill(Rect::new(0, 0, 240, 120), theme.panel);
//! window.damage(Rect::new(0, 0, 240, 120));
//! loop {
//!     let mut buffer = [0u8; MESSAGE];
//!     match window.event(&mut buffer)? {
//!         Event::Pointer { x, y, buttons } => { /* ... */ }
//!         Event::Close => return 0,
//!         _ => {}
//!     }
//! }
//! ```
//!
//! The window's pixels are memory this program created and maps; the
//! window server maps the same memory, read-only, and copies from it to
//! the screen when told which part changed (`damage`). The window's
//! channel carries everything else. Dropping the `Window` closes the
//! channel, and with it the window - as does the program ending, however
//! it ends.

use abi::rights::{DUPLICATE, READ, TRANSFER};
use core::cell::Cell;
use gfx::{Format, Rect, Surface};
use gui::frames::{Pacer, Stats};
use gui::protocol::{Event, Open, PopupAsk, Request};

use crate::{Error, Handle};

/// Enough for any message the server sends.
pub const MESSAGE: usize = abi::MESSAGE_MAX as usize;

/// How long the server has to answer an OPEN, in ticks.
pub const OPEN_WAIT: u64 = 300;

/// Why a window could not be opened.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WindowError {
    /// This program was not given "windows" (or there is no screen).
    NoServer,
    /// The size or title cannot be asked for.
    Invalid,
    /// The server said no: why, in its words.
    Refused([u8; 64], usize),
    /// A system call failed on the way.
    System(Error),
}

impl WindowError {
    pub fn describe(&self) -> &str {
        match self {
            WindowError::NoServer => "there is no window server for this program",
            WindowError::Invalid => "a window of that size or title cannot be asked for",
            WindowError::Refused(why, length) => core::str::from_utf8(&why[..*length]).unwrap_or("refused"),
            WindowError::System(_) => "a system call failed",
        }
    }
}

impl From<Error> for WindowError {
    fn from(error: Error) -> Self {
        WindowError::System(error)
    }
}

/// An open window.
pub struct Window {
    channel: Handle,
    memory: Handle,
    pixels: *mut u32,
    width: u32,
    height: u32,
    id: u32,
    format: Format,
    /// The memory that came with the last `Event::Paste`, until `pasted`
    /// reads it (K120).
    paste: Cell<Option<Handle>>,
    /// The server's copy of new pixels after `resize` (K40), handed over
    /// with the next `damage` - once they are drawn.
    resized: Cell<Option<Handle>>,
    /// The file that came with the last `Event::Chosen` (K279), until
    /// `chosen` takes it.
    chosen: Cell<Option<Handle>>,
    /// Frame pacing (window-frames-1): `present` asks the server when a
    /// frame is shown, and `until_frame` waits for the answer - which
    /// every event read passes to it (`receive`).
    pacer: Cell<Pacer>,
    /// The scale its pixels are drawn at (desktop-k232-1): 1 until
    /// `scales` and the display's `Event::Scale`.
    scale: Cell<u8>,
    /// The file that came with the last `Event::Dropped`
    /// (desktop-k232-1), until `dropped` takes it.
    dropped: Cell<Option<Handle>>,
}

/// A notification (K126): `text` shown by the window server for a while,
/// at the screen's top right - from any program that may open windows,
/// with one or not.
pub fn notify(text: &str) -> Result<(), WindowError> {
    let mut message = [0u8; 1 + gui::protocol::NOTICE_MAX];
    let length = gui::protocol::Notice { text }.encode(&mut message).ok_or(WindowError::Invalid)?;
    let server = crate::services().ok_or(WindowError::NoServer)?.lookup("windows").map_err(|_| WindowError::NoServer)?;
    let sent = crate::send(server, &message[..length], &[]);
    let _ = crate::close(server);
    sent.map_err(|_| WindowError::NoServer)
}

impl Window {
    /// Opens a window whose content is `width` x `height` pixels, with
    /// `title`; waits for the server's answer.
    pub fn open(title: &[u8], width: u32, height: u32) -> Result<Window, WindowError> {
        let request = Open { width, height, title };
        let mut message = [0u8; 64];
        let length = request.encode(&mut message).ok_or(WindowError::Invalid)?;
        let server = crate::services().ok_or(WindowError::NoServer)?.lookup("windows").map_err(|_| WindowError::NoServer)?;
        let result = Self::open_with(server, &message[..length], width, height, OPEN_WAIT);
        let _ = crate::close(server);
        result
    }

    /// As `open`, but on `server` - a channel to the window server this
    /// program was given, not the registry's "windows" - and waiting up
    /// to `wait` ticks for the answer. The terminal opens its window so
    /// (K115): on a channel of its own, which tells the server the
    /// window is the terminal's, and patiently - a window server being
    /// replaced takes longer than OPEN_WAIT to come back.
    pub fn open_on(server: Handle, title: &[u8], width: u32, height: u32, wait: u64) -> Result<Window, WindowError> {
        let request = Open { width, height, title };
        let mut message = [0u8; 64];
        let length = request.encode(&mut message).ok_or(WindowError::Invalid)?;
        Self::open_with(server, &message[..length], width, height, wait)
    }

    /// A popup or dialog of this window (K233, k233-popup-1): asked on
    /// this window's channel - its new window answered as `open`'s, on a
    /// channel of its own. A menu or tool tip draws at this window's
    /// scale; its first event after opening is `Event::Placed`.
    pub fn popup(&self, ask: &PopupAsk) -> Result<Window, WindowError> {
        let mut message = [0u8; 64];
        let length = Request::Popup(*ask).encode(&mut message).ok_or(WindowError::Invalid)?;
        let window = Self::open_with(self.channel, &message[..length], ask.width, ask.height, OPEN_WAIT)?;
        if ask.kind != gui::popup::Kind::Dialog {
            window.scale.set(self.scale.get());
        }
        Ok(window)
    }

    fn open_with(server: Handle, message: &[u8], width: u32, height: u32, wait: u64) -> Result<Window, WindowError> {
        // The pixels: whole pages, mapped here to draw in.
        let size = (u64::from(width) * u64::from(height) * 4).next_multiple_of(crate::page_size());
        let memory = crate::memory_create(size)?;
        let pixels = match crate::memory_map(memory, true) {
            Ok(pixels) => pixels.cast::<u32>(),
            Err(error) => {
                let _ = crate::close(memory);
                return Err(error.into());
            }
        };
        // From here on, a failure must undo the mapping and the memory:
        // `Window`'s Drop does, so build one now with what there is.
        let mut window = Window { channel: 0, memory, pixels, width, height, id: 0, format: Format::XRGB8888, paste: Cell::new(None), resized: Cell::new(None), chosen: Cell::new(None), pacer: Cell::new(Pacer::new()), scale: Cell::new(1), dropped: Cell::new(None) };
        let (ours, theirs) = crate::channel_create()?;
        window.channel = ours;
        // The server gets a copy it can only read.
        // DUPLICATE: so that the server can leave a copy in its hold
        // (K204) - still only to read.
        let seen = match crate::duplicate(memory, READ | DUPLICATE | TRANSFER) {
            Ok(seen) => seen,
            Err(error) => {
                let _ = crate::close(theirs);
                return Err(error.into());
            }
        };
        if let Err(error) = crate::send(server, message, &[theirs, seen]) {
            let _ = crate::close(theirs);
            let _ = crate::close(seen);
            return Err(error.into());
        }
        let mut answer = [0u8; MESSAGE];
        let deadline = crate::ticks() + wait;
        if crate::object_wait_until(&[ours], deadline)?.is_none() {
            return Err(WindowError::System(Error::TimedOut));
        }
        let n = window.receive(&mut answer)?;
        match Event::decode(&answer[..n]) {
            Some(Event::Opened { id, format }) => {
                window.id = id;
                window.format = format;
                Ok(window)
            }
            Some(Event::Refused(why)) => {
                let mut kept = [0u8; 64];
                let length = why.len().min(kept.len());
                kept[..length].copy_from_slice(&why[..length]);
                Err(WindowError::Refused(kept, length))
            }
            _ => Err(WindowError::System(Error::InvalidArgument)),
        }
    }

    /// The window's number, as the server knows it.
    pub fn id(&self) -> u32 {
        self.id
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// The pixel format to draw in: the screen's.
    pub fn format(&self) -> Format {
        self.format
    }

    /// The channel, to wait on together with other things.
    pub fn handle(&self) -> Handle {
        self.channel
    }

    /// The window's pixels, to draw on. Nothing shows until `damage`.
    pub fn surface(&mut self) -> Surface<'_> {
        let count = self.width as usize * self.height as usize;
        // SAFETY: the mapping holds at least width x height pixels (made
        // so in `open`), lives as long as `self`, and is written only
        // through this slice while `self` is borrowed mutably. The server
        // only reads it.
        let pixels = unsafe { core::slice::from_raw_parts_mut(self.pixels, count) };
        Surface::new(pixels, self.width, self.height, self.width as usize).expect("exactly width x height pixels")
    }

    /// The pixels for code that cannot hold a Surface (libc's taaj/window.h,
    /// c-window-1): width x height of them, row after row, `width` apart,
    /// each in `format`'s layout (XRGB8888 today). Valid until the next
    /// successful `resize` or the Window is dropped - a failed `resize`
    /// keeps these, still valid; written only while no Surface from
    /// `surface` is alive.
    pub fn pixels_raw(&mut self) -> *mut u32 {
        self.pixels
    }

    /// Makes the window `width` x `height` (K40), in answer to an
    /// `Event::Resize` - the size it asked, or near it, as suits the
    /// program (whole cells, say). Only then: the display takes a
    /// window's new pixels only after it sent Resize (display.rs,
    /// `resize_asked`), and a resize of the program's own would give it
    /// pixels nobody shows. New pixels, blank, to draw on (`surface`).
    /// The server goes on showing the old
    /// ones until the next `damage`, which hands the new ones over first
    /// - so nothing half drawn is ever seen. Each side at least 1, at
    /// most SIZE_MAX.
    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), WindowError> {
        if !(1..=gui::protocol::SIZE_MAX).contains(&width) || !(1..=gui::protocol::SIZE_MAX).contains(&height) {
            return Err(WindowError::Invalid);
        }
        let size = (width as u64 * height as u64 * 4).next_multiple_of(crate::page_size());
        let memory = crate::memory_create(size)?;
        let pixels = match crate::memory_map(memory, true) {
            Ok(pixels) => pixels.cast::<u32>(),
            Err(error) => {
                let _ = crate::close(memory);
                return Err(error.into());
            }
        };
        // DUPLICATE: so that the server can leave a copy in its hold
        // (K204) - still only to read.
        let seen = match crate::duplicate(memory, READ | DUPLICATE | TRANSFER) {
            Ok(seen) => seen,
            Err(error) => {
                let _ = crate::memory_unmap(pixels.cast());
                let _ = crate::close(memory);
                return Err(error.into());
            }
        };
        // The old pixels: the server has its own handle to them, and shows
        // them until it has the new.
        let _ = crate::memory_unmap(self.pixels.cast());
        let _ = crate::close(self.memory);
        if let Some(earlier) = self.resized.replace(Some(seen)) {
            let _ = crate::close(earlier);
        }
        (self.memory, self.pixels, self.width, self.height) = (memory, pixels, width, height);
        Ok(())
    }

    /// Tells the server this part changed. If its queue is full, the
    /// damage is lost for now - the next damage, or the next time the
    /// server draws the window, shows it. After `resize`, it hands the
    /// new pixels over first (`Request::Resized`).
    pub fn damage(&self, rect: Rect) {
        self.damage_sent(rect);
    }

    /// `damage`, saying whether the damage reached the server's queue
    /// (window-frames-2); a resize not yet handed over goes first.
    fn damage_sent(&self, rect: Rect) -> bool {
        self.hand_over_resize();
        let rect = rect.clip(&Rect::new(0, 0, self.width, self.height));
        let mut message = [0u8; 16];
        Request::Damage(rect).encode(&mut message).is_some_and(|n| crate::send(self.channel, &message[..n], &[]).is_ok())
    }

    /// After `resize`, the new pixels handed over (`Request::Resized`),
    /// once: before the next damage, or the next buffer.
    fn hand_over_resize(&self) {
        if let Some(seen) = self.resized.take() {
            let mut message = [0u8; 16];
            let sent = Request::Resized { width: self.width, height: self.height }
                .encode(&mut message)
                .map(|n| crate::send(self.channel, &message[..n], &[seen]));
            if !matches!(sent, Some(Ok(()))) {
                let _ = crate::close(seen);
            }
        }
    }

    /// This window's pixels are the GPU resource shared as `share`
    /// (k229-compose-1, `Request::Buffer`): `proof`, the share's proof
    /// from the GPU's driver (`gpu3d::Gpu3d::share`), goes with it - it
    /// leaves this process either way. 0 and None: the window's memory
    /// again. A resize not yet handed over goes first, so the server
    /// takes the resource for the new size. Answered by
    /// `Event::Buffered`: until it says 0, the server shows the memory.
    pub fn buffer(&self, share: u32, proof: Option<Handle>) -> Result<(), Error> {
        self.hand_over_resize();
        let mut message = [0u8; 8];
        let handles: &[Handle] = match proof.as_ref() {
            Some(proof) => core::slice::from_ref(proof),
            None => &[],
        };
        let sent = match Request::Buffer(share).encode(&mut message) {
            Some(n) => crate::send(self.channel, &message[..n], handles),
            None => Err(Error::InvalidArgument),
        };
        if sent.is_err() {
            if let Some(proof) = proof {
                let _ = crate::close(proof);
            }
        }
        sent
    }

    /// A frame drawn: `rect` damaged, and the server asked to say when
    /// it is on the screen (window-frames-1, `Request::Frame`). Then wait
    /// for events until `until_frame` - the answer - before drawing the
    /// next: a frame drawn sooner would be drawn over before it is seen.
    /// A server that does not answer is paced by the tick.
    ///
    /// Asked only if the damage reached the server (window-frames-2,
    /// TheJat-WSL's review, mail 449): with it dropped, the server would
    /// say "shown" of pixels it never got - the frame is then paced by
    /// the clock (`gui::frames::Pacer::present`).
    pub fn present(&self, rect: Rect) {
        let damaged = self.damage_sent(rect);
        let mut pacer = self.pacer.get();
        let channel = self.channel;
        pacer.present(damaged, crate::monotonic_ns(), |serial| {
            let mut message = [0u8; 8];
            Request::Frame(serial).encode(&mut message).is_some_and(|n| crate::send(channel, &message[..n], &[]).is_ok())
        });
        self.pacer.set(pacer);
    }

    /// Nanoseconds until the next frame should be drawn - 0: now. While
    /// the last frame's answer is awaited, until it comes (at most
    /// `gui::frames::GIVE_UP_NS`), then until the time to start it so
    /// that it is presented just before the server's next composition
    /// (`gui::frames::Pacer`); before the server has answered once, a
    /// tick after the last frame was due.
    pub fn until_frame(&self) -> u64 {
        self.pacer.get().until(crate::monotonic_ns())
    }

    /// Whether an event comes before the next frame is due
    /// (`until_frame`): waits until one does, or until then - to the
    /// nanosecond, not a whole tick (`event_by`'s): the pacer aims a
    /// frame at a few milliseconds before the server's next composition,
    /// and a wait rounded up to the tick would start it after that
    /// composition (window-frames-1's Bugs 3).
    pub fn event_before_frame(&self) -> bool {
        let deadline = crate::monotonic_ns().saturating_add(self.until_frame());
        loop {
            match crate::object_wait_for_or_signal_ns(&[[self.channel, abi::wait::READY]], Some(deadline)) {
                Ok(Some(_)) => return true,
                Err(Error::Interrupted) => continue,
                _ => return false,
            }
        }
    }

    /// What the server said of the frames presented: shown, throttled,
    /// discarded, and the time from present to screen.
    pub fn frame_stats(&self) -> Stats {
        self.pacer.get().stats
    }

    /// The counts and times started again from 0: for a program timing
    /// a stretch of frames, whose longest must be of that stretch only.
    pub fn frame_stats_reset(&self) {
        let mut pacer = self.pacer.get();
        pacer.stats = Stats::default();
        self.pacer.set(pacer);
    }

    /// Paced by the tick even when the server answers - the pacing
    /// before window-frames-1, kept to measure the two against each
    /// other (glspin --tick).
    pub fn pace_by_tick(&self, on: bool) {
        let mut pacer = self.pacer.get();
        pacer.tick_only = on;
        self.pacer.set(pacer);
    }

    /// Tells the server the next damage shows `count` new characters of
    /// text (K44): what a terminal says, for the desktop benchmark's key
    /// to screen. Lost, like damage, if the server's queue is full.
    pub fn wrote(&self, count: u32) {
        let mut message = [0u8; 8];
        if let Some(n) = Request::Wrote(count).encode(&mut message) {
            let _ = crate::send(self.channel, &message[..n], &[]);
        }
    }

    pub fn set_title(&self, title: &[u8]) {
        let mut message = [0u8; 64];
        if let Some(n) = Request::Title(title).encode(&mut message) {
            let _ = crate::send(self.channel, &message[..n], &[]);
        }
    }

    /// Answers `Event::Copy` (K120): `text` is what is selected. It goes
    /// to the server in a memory object of its own, which the server
    /// keeps as the clipboard and hands read-only copies of to whoever
    /// the user pastes into.
    pub fn copy(&self, text: &[u8]) -> Result<(), Error> {
        let length = text.len().min(gui::protocol::CLIPBOARD_MAX as usize);
        let memory = crate::memory_create((length.max(1) as u64).next_multiple_of(crate::page_size()))?;
        let result = (|| {
            // Written, not mapped (memrw-2, K281): at most CLIPBOARD_MAX
            // bytes, one MEMORY_WRITE into the fresh object. None for an
            // empty selection: the kernel refuses a write of 0 bytes, and
            // the object is fresh (clipboard-libc-1's bug).
            if length > 0 {
                crate::memory_write_or_map(memory, 0, &text[..length])?;
            }
            let given = crate::duplicate(memory, READ | DUPLICATE | TRANSFER)?;
            let mut message = [0u8; 8];
            let n = Request::Copied(length as u32).encode(&mut message).ok_or(Error::InvalidArgument)?;
            crate::send(self.channel, &message[..n], &[given]).inspect_err(|_| {
                let _ = crate::close(given);
            })
        })();
        let _ = crate::close(memory);
        result
    }

    /// Starts a drag (K233) of `text`, while the user's press in this
    /// window is held and has moved (`gui::drag::far_enough`): the
    /// display shows it by the pointer, and where the press is let go,
    /// over another window's content, that window is sent it as a paste.
    /// Sealed, as a wallpaper is: what is dropped is what was dragged.
    /// The display refuses it (and logs why) if no press is held here.
    pub fn drag(&self, text: &[u8]) -> Result<(), Error> {
        // Never cut, and never with a control character (`gui::drag::safe`):
        // the display would refuse it anyway.
        let length = text.len();
        if length == 0 || length > gui::protocol::CLIPBOARD_MAX as usize || !gui::drag::safe(text) {
            return Err(Error::InvalidArgument);
        }
        let memory = crate::memory_create((length as u64).next_multiple_of(crate::page_size()))?;
        let result = (|| {
            // Written, not mapped (memrw-2, K281): at most CLIPBOARD_MAX
            // bytes, one MEMORY_WRITE into the fresh object.
            crate::memory_write_or_map(memory, 0, &text[..length])?;
            crate::memory_seal(memory)?;
            let given = crate::duplicate(memory, READ | DUPLICATE | TRANSFER)?;
            let mut message = [0u8; 8];
            let n = Request::Drag(length as u32).encode(&mut message).ok_or(Error::InvalidArgument)?;
            crate::send(self.channel, &message[..n], &[given]).inspect_err(|_| {
                let _ = crate::close(given);
            })
        })();
        let _ = crate::close(memory);
        result
    }

    /// Tells the display this program draws at any scale it is told
    /// (desktop-k232-1): from now on an `Event::Scale` comes whenever the
    /// monitor holding most of the window has another, then a `Resize`
    /// to the window's size at it. Answer each Scale with `scaled`, then
    /// the Resize as ever (`resize`, drawn, `damage`). Every size, place
    /// and rectangle stays in the window's own pixels; text drawn `scale`
    /// times bigger is the same size on the screen, and sharp.
    pub fn scales(&self) {
        self.scaled(self.scale.get());
    }

    /// The answer to `Event::Scale(scale)` (desktop-k232-1): the pixels
    /// handed over from the next `resize` on are drawn at it. Before
    /// that `resize`, so the display reads them right.
    pub fn scaled(&self, scale: u8) {
        let mut message = [0u8; 4];
        if let Some(n) = Request::Scaled(scale).encode(&mut message) {
            if crate::send(self.channel, &message[..n], &[]).is_ok() {
                self.scale.set(scale);
            }
        }
    }

    /// The scale the window's pixels are drawn at, as last told the
    /// display (`scaled`): 1 for a program that never said `scales`.
    pub fn scale(&self) -> u8 {
        self.scale.get()
    }

    /// Files may be dropped on this window (desktop-k232-1, K233), or no
    /// longer: each comes as `Event::Dropped`, its file then `dropped`.
    pub fn drops(&self, on: bool) {
        let mut message = [0u8; 4];
        if let Some(n) = Request::Drops(on).encode(&mut message) {
            let _ = crate::send(self.channel, &message[..n], &[]);
        }
    }

    /// A file dragged (desktop-k232-1, K233), with the drag of its path
    /// `drag` started, or alone: `file` - a channel to that file only, a
    /// copy this program made of its own (`files::File::share`) - and its
    /// plain `name`. Dropped on a window that takes drops, that window
    /// gets the file, able to write it only if `writable` (and only if
    /// `file` was opened so: the file service decides that, not this);
    /// dropped on one that does not, the path is pasted, and the file
    /// given to no one. `file` is given away, sent or not.
    pub fn drag_file(&self, file: Handle, writable: bool, name: &str) -> Result<(), Error> {
        let mut message = [0u8; 4 + gui::chooser::NAME_MAX];
        let Some(n) = (Request::DragFile { writable, name }).encode(&mut message) else {
            let _ = crate::close(file);
            return Err(Error::InvalidArgument);
        };
        crate::send(self.channel, &message[..n], &[file]).inspect_err(|_| {
            let _ = crate::close(file);
        })
    }

    /// The file the last `Event::Dropped` brought (desktop-k232-1): that
    /// file only, open to read (to write too only if the event said
    /// `writable`). Taken once; `files::File::from_handle` reads it.
    pub fn dropped(&self) -> Option<Handle> {
        self.dropped.take()
    }

    /// Makes `pixels` (`width` x `height`, in the screen's format, as a
    /// window's are) the desktop's picture (K231), or with `None` takes it
    /// away. The pixels go in a memory object of their own, sealed: the
    /// server maps it and draws from it for as long as it is the
    /// wallpaper, so it must not change under it, and this program may end.
    pub fn wallpaper(&self, picture: Option<(u32, u32, &[u32])>) -> Result<(), Error> {
        let (width, height, pixels) = picture.unwrap_or((0, 0, &[]));
        let count = width as usize * height as usize;
        if pixels.len() < count {
            return Err(Error::InvalidArgument);
        }
        let bytes = (count.max(1) as u64 * 4).next_multiple_of(crate::page_size());
        let memory = crate::memory_create(bytes)?;
        let result = (|| {
            let base = crate::memory_map(memory, true)?;
            // SAFETY: a fresh mapping of at least `count` x 4 bytes.
            unsafe { base.cast::<u32>().copy_from_nonoverlapping(pixels.as_ptr(), count) };
            let _ = crate::memory_unmap(base);
            crate::memory_seal(memory)?;
            let given = crate::duplicate(memory, READ | DUPLICATE | TRANSFER)?;
            let mut message = [0u8; 12];
            let n = (Request::Wallpaper { width, height }).encode(&mut message).ok_or(Error::InvalidArgument)?;
            crate::send(self.channel, &message[..n], &[given]).inspect_err(|_| {
                let _ = crate::close(given);
            })
        })();
        let _ = crate::close(memory);
        result
    }

    /// The text of the last `Event::Paste` (K120), into `out` - as much as
    /// fits - and the memory it came in closed. Empty if there was none.
    pub fn pasted<'b>(&self, length: u32, out: &'b mut [u8]) -> &'b [u8] {
        let Some(memory) = self.paste.take() else { return &[] };
        let size = crate::memory_size(memory).unwrap_or(0);
        let n = (length as usize).min(size as usize).min(out.len());
        let n = n.min(abi::MEMORY_COPY_MAX as usize);
        // Copied, not mapped (memrw-2, K281): one MEMORY_READ. Nothing
        // copied, nothing given: an empty paste (a failed map once gave
        // `out`'s old bytes as the paste - memrw-2's Bugs).
        let n = if crate::memory_read_or_map(memory, 0, &mut out[..n]).is_ok() { n } else { 0 };
        let _ = crate::close(memory);
        &out[..n]
    }

    /// Asks for the user's attention (K126): the window's task bar button
    /// is marked until the window has the focus - which it does not take.
    pub fn attention(&self) {
        let mut message = [0u8; 4];
        if let Some(n) = Request::Attention.encode(&mut message) {
            let _ = crate::send(self.channel, &message[..n], &[]);
        }
    }

    /// Text for the screen reader to say (K127): what the window has just
    /// shown. The display says it only while the reader is on and this
    /// window has the focus; a newer text cuts it off. Cut to SAY_MAX
    /// bytes, at a character's edge.
    pub fn say(&self, text: &[u8]) {
        let mut end = text.len().min(gui::protocol::SAY_MAX);
        while end > 0 && end < text.len() && (text[end] & 0xC0) == 0x80 {
            end -= 1;
        }
        let mut message = [0u8; gui::protocol::SAY_MAX + 1];
        if let Some(n) = Request::Say(&text[..end]).encode(&mut message) {
            let _ = crate::send(self.channel, &message[..n], &[]);
        }
    }

    /// This window is the input method's (K234): never focused; while
    /// the user has it on, the keys meant for the window with the focus
    /// come to it (`Event::InputMethod`).
    pub fn input_method(&self) {
        let mut message = [0u8; 2];
        if let Some(n) = Request::InputMethod.encode(&mut message) {
            let _ = crate::send(self.channel, &message[..n], &[]);
        }
    }

    /// Text the input method typed (K234), into the window its keys were
    /// meant for - in pieces of at most TITLE_MAX bytes, whole characters.
    pub fn commit(&self, text: &[u8]) {
        let mut rest = text;
        while !rest.is_empty() {
            let mut end = rest.len().min(gui::protocol::TITLE_MAX);
            while end > 0 && end < rest.len() && (rest[end] & 0xC0) == 0x80 {
                end -= 1;
            }
            let mut message = [0u8; gui::protocol::TITLE_MAX + 1];
            if let Some(n) = Request::Commit(&rest[..end]).encode(&mut message) {
                let _ = crate::send(self.channel, &message[..n], &[]);
            }
            rest = &rest[end..];
        }
    }

    /// Where the caret is, in the window's pixels (K234): an input
    /// method's window is put under it.
    pub fn caret(&self, x: u16, y: u16, height: u16) {
        let mut message = [0u8; 8];
        if let Some(n) = (Request::Caret { x, y, height }).encode(&mut message) {
            let _ = crate::send(self.channel, &message[..n], &[]);
        }
    }

    /// Every move of the pointer over the window (true), as
    /// `Event::Pointer` with buttons 0 when none are held - or only those
    /// from a press to its release (false), as a window starts. The moves
    /// come at most one a frame. For a terminal whose program asked for
    /// any-motion reporting (xterm's mode 1003), a hover.
    pub fn motion(&self, on: bool) {
        let mut message = [0u8; 4];
        if let Some(n) = Request::Motion(on).encode(&mut message) {
            let _ = crate::send(self.channel, &message[..n], &[]);
        }
    }

    /// Asks the user for a file, in the file chooser's window (K279):
    /// to open, or to save with `name` suggested (a plain name, never a
    /// path). The answer is `Event::Chosen`, then `chosen` gives the file.
    /// False if the request is not one the server takes (a name with a
    /// `/`, too long a title).
    pub fn choose(&self, save: bool, title: &str, name: &str) -> bool {
        self.choose_kinds(save, title, name, "")
    }

    /// As `choose`, taking only files of `kinds` (K279's extension
    /// rules, small-power-1): `png` or `png,jpg,jpeg` - extensions
    /// without their dot (`gui::chooser::kinds_valid`). The chooser shows
    /// only files of those kinds, and a save's name gets the first one's
    /// extension when it has none of them. False for kinds not valid.
    pub fn choose_kinds(&self, save: bool, title: &str, name: &str, kinds: &str) -> bool {
        let mut message = [0u8; 5 + gui::chooser::TITLE_MAX + gui::chooser::NAME_MAX + gui::chooser::KINDS_TEXT_MAX];
        match (Request::Choose { save, title, name, kinds }).encode(&mut message) {
            Some(n) => crate::send(self.channel, &message[..n], &[]).is_ok(),
            None => false,
        }
    }

    /// The file the last `Event::Chosen` brought: open to read for an
    /// open, to write only for a save (its channel refuses reads, k275-
    /// chooser-1). Taken once; one not taken is closed by the next
    /// answer.
    pub fn chosen(&self) -> Option<Handle> {
        self.chosen.take()
    }

    /// A save's file is written (`kept`) or given up: the chooser puts
    /// it in place of the file chosen, or removes it.
    pub fn done(&self, kept: bool) {
        let mut message = [0u8; 2];
        if let Some(n) = Request::Done(kept).encode(&mut message) {
            let _ = crate::send(self.channel, &message[..n], &[]);
        }
    }

    /// How opaque the window's content is (K231): 255 solid, as a window
    /// starts; less, and the windows and desk behind show through. The
    /// display takes the nearest of its steps and never goes below a
    /// little over half (`gui::desktop::opacity`); the title bar and
    /// border stay solid.
    pub fn opacity(&self, opacity: u8) {
        let mut message = [0u8; 4];
        if let Some(n) = Request::Opacity(opacity).encode(&mut message) {
            let _ = crate::send(self.channel, &message[..n], &[]);
        }
    }

    /// Cover the whole screen (true), or not any more (K125,
    /// k125-lock-1): allowed only if the program's manifest says
    /// `fullscreen` and the window has the focus - the answer comes as
    /// `Event::Fullscreen` (`FULL_ON`, or `FULL_REFUSED`), and a resize to
    /// the screen's size with it. The user's Super+F does it for any
    /// window.
    pub fn fullscreen(&self, on: bool) {
        let mut message = [0u8; 4];
        if let Some(n) = Request::Fullscreen(on).encode(&mut message) {
            let _ = crate::send(self.channel, &message[..n], &[]);
        }
    }

    /// Open `path` as the desk opens a file or folder (files-launch-1,
    /// `Request::OpenPath`): the terminal's shell starts the program that
    /// opens its kind with that program's own rights, not this one's.
    /// Only if this program's manifest says `opens`, while the window has
    /// the focus, and not more than four in a second (the display
    /// says why in its log when it refuses); nothing answers. False if
    /// the path is not one the desk can carry (`open_path_valid`: an
    /// absolute path of printable ASCII, no blank or quote, at most
    /// LAUNCH_MAX bytes) or could not be sent.
    pub fn open_path(&self, path: &str) -> bool {
        let mut message = [0u8; 1 + gui::protocol::LAUNCH_MAX];
        match Request::OpenPath(path).encode(&mut message) {
            Some(n) => crate::send(self.channel, &message[..n], &[]).is_ok(),
            None => false,
        }
    }

    /// One of the user's settings (K121's `settings`): `kind` is the
    /// display's message for it (`abi::display::ACCEL`...), `value` its
    /// value.
    pub fn setting(&self, kind: u8, value: u8) {
        let mut message = [0u8; 4];
        if let Some(n) = (Request::Setting { kind, value }).encode(&mut message) {
            let _ = crate::send(self.channel, &message[..n], &[]);
        }
    }

    /// Whether an event comes before tick `at`: waits until one does, or
    /// until then (a program with something to do at a time).
    pub fn event_by(&self, at: u64) -> bool {
        matches!(crate::object_wait_until(&[self.channel], at), Ok(Some(_)))
    }

    /// Waits for the next event about the window. `Err(PeerClosed)`:
    /// the server is gone, and the window with it. After `Event::Paste`,
    /// `pasted` has its text.
    pub fn event<'b>(&self, buffer: &'b mut [u8; MESSAGE]) -> Result<Event<'b>, Error> {
        loop {
            let n = self.receive(buffer)?;
            // A message this library cannot read is skipped: a newer
            // server may say more than this program knows.
            if Event::decode(&buffer[..n]).is_some() {
                return Event::decode(&buffer[..n]).ok_or(Error::InvalidArgument);
            }
        }
    }

    /// One message, read when the window's channel is ready (an object
    /// wait said so): its event, or None for a message this library
    /// cannot read - skipped, as `event` does, but without waiting for
    /// another (app-wait-1: `App::next_or` must not wait past its
    /// deadline or its extra handles). `Err(PeerClosed)`: the server is
    /// gone.
    pub fn event_once<'b>(&self, buffer: &'b mut [u8; MESSAGE]) -> Result<Option<Event<'b>>, Error> {
        let n = self.receive(buffer)?;
        Ok(Event::decode(&buffer[..n]))
    }

    /// One message. Its handles are closed - but for the memory a PASTE
    /// brings, kept for `pasted`.
    fn receive(&self, buffer: &mut [u8]) -> Result<usize, Error> {
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        let (n, count) = crate::receive(self.channel, buffer, &mut handles)?;
        let mut handles = &handles[..count];
        // A frame's answer, or a server started again whose answer to a
        // frame asked of the one before will not come (window-frames-1):
        // the pacer told, whoever reads the event.
        match Event::decode(&buffer[..n]) {
            Some(Event::Shown { serial, outcome, time, .. }) => {
                let mut pacer = self.pacer.get();
                pacer.answered(serial, outcome, time);
                self.pacer.set(pacer);
            }
            Some(Event::Redraw) => {
                let mut pacer = self.pacer.get();
                pacer.forget();
                self.pacer.set(pacer);
            }
            _ => {}
        }
        if let (Some(Event::Paste(_)), [memory, rest @ ..]) = (Event::decode(&buffer[..n]), handles) {
            if let Some(old) = self.paste.replace(Some(*memory)) {
                let _ = crate::close(old);
            }
            handles = rest;
        }
        // The chooser's answer: the file of a pick not taken before is
        // closed whatever this one says, and only a Picked answer's
        // handle is kept (k275-chooser-1, `gui::chooser::chosen_handles`).
        if let Some((file, rest)) = gui::chooser::chosen_handles(Event::decode(&buffer[..n]).as_ref(), handles) {
            if let Some(old) = self.chosen.replace(file) {
                let _ = crate::close(old);
            }
            handles = rest;
        }
        // A dropped file (desktop-k232-1): kept for `dropped`, an older
        // one not taken let go.
        if let (Some(Event::Dropped { .. }), [file, rest @ ..]) = (Event::decode(&buffer[..n]), handles) {
            if let Some(old) = self.dropped.replace(Some(*file)) {
                let _ = crate::close(old);
            }
            handles = rest;
        }
        for &handle in handles {
            let _ = crate::close(handle);
        }
        Ok(n)
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        if let Some(memory) = self.paste.take() {
            let _ = crate::close(memory);
        }
        if let Some(memory) = self.resized.take() {
            let _ = crate::close(memory);
        }
        if let Some(file) = self.chosen.take() {
            let _ = crate::close(file);
        }
        if let Some(file) = self.dropped.take() {
            let _ = crate::close(file);
        }
        if self.channel != 0 {
            let _ = crate::close(self.channel);
        }
        let _ = crate::memory_unmap(self.pixels.cast());
        let _ = crate::close(self.memory);
    }
}
