use zi_desktop::lock;

#[derive(Clone, Copy, PartialEq, Eq)]
enum CaptureMode { Off, Armed, Selecting(u16, u16) }

#[derive(Clone, Copy, PartialEq, Eq)]
enum LockMode { Off, Set, Confirm, Unlock, Unavailable }

struct SessionLock {
    mode: LockMode,
    input: [u8; 32],
    len: usize,
    first: [u8; 32],
    first_len: usize,
    message: &'static [u8],
}

impl SessionLock {
    const fn new() -> Self {
        Self { mode: LockMode::Off, input: [0; 32], len: 0, first: [0; 32], first_len: 0,
            message: b"" }
    }
    fn start(&mut self) -> Result<(), &'static [u8]> {
        *self = Self::new();
        match user::lock_begin() {
            Ok(0) => self.mode = LockMode::Set,
            Ok(1) => self.mode = LockMode::Unlock,
            _ => { self.mode = LockMode::Unavailable; self.message = b"Lock settings could not be read"; }
        }
        Ok(())
    }
    /// Lock a new desktop when a passphrase exists. A crash or reboot must not
    /// bypass the lock, so a damaged credential leaves the session locked.
    fn arm(&mut self) {
        *self = Self::new();
        match user::lock_state() {
            Ok(0) | Ok(2) => return,
            Ok(1) => {},
            _ => { self.mode = LockMode::Unavailable; self.message = b"Lock settings could not be read"; return; }
        }
        self.mode = LockMode::Unlock;
    }
    fn handle(&mut self, key: u8) {
        match key {
            27 if matches!(self.mode, LockMode::Set | LockMode::Confirm) => { *self = Self::new(); }
            8 if self.len != 0 => { self.len -= 1; self.input[self.len] = 0; }
            b'\n' => match self.mode {
                LockMode::Set if self.len >= 4 => {
                    self.first = self.input; self.first_len = self.len;
                    self.input.fill(0); self.len = 0; self.mode = LockMode::Confirm; self.message = b"";
                }
                LockMode::Set => self.message = b"Use at least 4 characters",
                LockMode::Confirm if self.input[..self.len] == self.first[..self.first_len] => {
                    let mut salt = [0; 16];
                    if user::random(&mut salt).is_err() { self.message = b"Hardware randomness unavailable"; }
                    else {
                        let mut credential = lock::credential(&self.input[..self.len], salt);
                        if user::lock_set(&credential).is_ok() {
                            self.mode = LockMode::Unlock; self.message = b"";
                            self.first.fill(0); self.first_len = 0;
                        } else { self.message = b"Could not save lock settings"; }
                        credential.fill(0);
                    }
                    self.input.fill(0); self.len = 0;
                }
                LockMode::Confirm => {
                    self.input.fill(0); self.len = 0; self.first.fill(0); self.first_len = 0;
                    self.mode = LockMode::Set; self.message = b"Passphrases did not match";
                }
                LockMode::Unlock => {
                    let mut salt = [0; 16];
                    if user::lock_salt(&mut salt).is_ok() {
                        let mut candidate = lock::credential(&self.input[..self.len], salt);
                        match user::lock_verify(&candidate) {
                            Ok(_) => *self = Self::new(),
                            Err(aunivra_tiny_abi::error::TIMEOUT) => self.message = b"Please wait before trying again",
                            Err(_) => self.message = b"Incorrect passphrase",
                        }
                        candidate.fill(0);
                    } else { self.message = b"Lock settings could not be read"; }
                    self.input.fill(0); self.len = 0;
                }
                LockMode::Unavailable => { self.arm(); }
                LockMode::Off => {}
            },
            b if (32..=126).contains(&b) && self.len < self.input.len() => {
                self.input[self.len] = b; self.len += 1;
            }
            _ => {}
        }
    }
}

// Desktop interaction. All window placement is owned by the workspace layout.
impl Desktop {
    fn choose_clip(&mut self) {
        if self.clip_selected < self.clip_history.count {
            let n = self.clip_history.lengths[self.clip_selected];
            self.clipboard.fill(0);
            self.clipboard[..n].copy_from_slice(&self.clip_history.entries[self.clip_selected][..n]);
            self.clip_len = n; self.paste = None;
        }
        self.clipboard_panel = false;
    }
    fn clear_clipboard(&mut self) {
        self.clipboard.fill(0); self.clip_len = 0; self.paste = None;
        self.clip_history.clear(); self.clip_selected = 0;
    }
    fn load_layout(&mut self) {
        let mut bytes = [0; LAYOUT_BYTES];
        if let Ok(n) = user::read(b"data/zi-layout", &mut bytes) {
            if let Some(layout) = Layout::decode(&bytes[..n]) { self.layout = layout; }
        }
    }

    fn save_layout(&mut self) {
        if user::save(b"data/zi-layout", &self.layout.encode()).is_err() {
            self.notify(b"Could not save desktop layout");
        }
    }

    fn notify(&mut self, message: &'static [u8]) {
        self.notice = message;
        self.notice_until = user::ticks().wrapping_add(4 * TICKS_PER_SECOND);
    }

    fn start_lock(&mut self) {
        self.clear_panels();
        if let Err(message) = self.lock.start() { self.notify(message); }
    }

    fn image_memory(&mut self) -> bool {
        if self.capture_heap { return true; }
        const HEAP_SIZE: usize = 1280 * 1024;
        let size = render::BUFFER_SIZE + HEAP_SIZE;
        let Ok(memory) = (unsafe { user::pages(size.div_ceil(4096)) }) else {
            self.notify(b"Not enough memory for images"); return false;
        };
        self.buffers = memory;
        unsafe { HEAP.lock().init(memory.add(render::BUFFER_SIZE), HEAP_SIZE); }
        self.capture_heap = true;
        true
    }

    fn release_image_memory(&mut self) {
        if !self.capture_heap || self.image.is_some() { return; }
        *HEAP.lock() = linked_list_allocator::Heap::empty();
        if let Ok(memory) = unsafe { user::pages(render::BUFFER_SIZE.div_ceil(4096)) } { self.buffers = memory; }
        self.capture_heap = false;
    }

    fn open_image(&mut self, path: &[u8]) {
        if !self.image_memory() { return; }
        let mut bytes = [0; 4096];
        self.image = user::read(path, &mut bytes).ok().and_then(|n| zi_desktop::png::decode(&bytes[..n]));
        if self.image.is_none() {
            self.notify(b"Unsupported or damaged PNG"); self.release_image_memory();
        } else {
            let n = path.len().min(self.image_name.len());
            self.image_name[..n].copy_from_slice(&path[..n]); self.image_name_len = n;
        }
    }

    fn screenshot(&mut self, area: Rect) {
        self.capture = CaptureMode::Off;
        self.notice = b"";
        if !self.image_memory() { return; }
        self.hide_cursor = true;
        self.paint(SCREEN);
        self.hide_cursor = false;
        let colors = palette_colors(self.prefs).map(|(r,g,b)| {
            let q = |v: u8| ((u16::from(v >> 2) * 255 + 31) / 63) as u8;
            (q(r), q(g), q(b))
        });
        let planes = unsafe { core::slice::from_raw_parts(self.buffers, 4 * render::PLANE) };
        let data = zi_desktop::png::screenshot(planes, area, colors);
        let mut saved = None;
        if let Some(ref bytes) = data {
            if bytes.len() <= 4096 {
                let mut names = [0; 1024];
                if let Ok(n) = user::list(b"data", &mut names) {
                    let mut path = *b"data/shot00.png";
                    for number in 1..=99 {
                        path[9] = b'0' + number / 10; path[10] = b'0' + number % 10;
                        if !names[..n].split(|&b| b == b'\n').any(|s| s.eq_ignore_ascii_case(&path[5..])) {
                            if user::save(&path, bytes).is_ok() { saved = Some(path); }
                            break;
                        }
                    }
                }
            }
        }
        drop(data);
        if let Some(path) = saved { self.open_image(&path); }
        else { self.notify(b"Screenshot could not be saved. Try a smaller region."); self.release_image_memory(); }
    }

    fn capture_rect(&self, x: u16, y: u16) -> Rect {
        let (a,b) = match self.capture { CaptureMode::Selecting(a,b) => (a,b), _ => (x,y) };
        Rect::new(a.min(x), b.min(y), a.abs_diff(x).max(1), b.abs_diff(y).max(1))
    }

    fn start_capture(&mut self, region: bool) {
        self.clear_panels();
        if region {
            self.capture = CaptureMode::Armed;
            self.notify(b"Drag to select a region. Esc cancels.");
        } else { self.screenshot(SCREEN); }
    }

    fn close_image(&mut self) {
        self.image = None;
        self.release_image_memory();
    }

    fn preferences(&mut self) -> bool {
        let mut bytes = [0; PREF_BYTES];
        let Ok(n) = user::read(b"data/prefs", &mut bytes) else { return false; };
        let p = preferences(&bytes[..n]);
        let changed = self.prefs != p;
        self.prefs = p;
        changed
    }

    fn toggle_pref(&mut self, index: usize) {
        let mut next = self.prefs;
        next[index] ^= 1;
        if user::save(b"data/prefs", &next).is_ok() {
            self.prefs = next;
            palette(next);
        } else { self.notify(b"Could not save settings"); }
    }

    fn rect(&self, i: usize) -> Rect { self.layout.places[i].rect }
    fn visible(&self, i: usize) -> bool {
        self.windows[i].id != 0 && !self.windows[i].minimized
            && self.layout.places[i].desktop == self.workspace
            && self.hidden & (1 << self.workspace) == 0
    }
    fn active(&self) -> Option<usize> {
        self.order.iter().rev().copied().find(|&i| self.visible(i))
    }
    fn clear_panels(&mut self) {
        self.menu = false;
        self.searching = false;
        self.context = None;
        self.quick = false;
        self.clipboard_panel = false;
    }
    fn focus(&mut self, i: usize) {
        self.workspace = self.layout.places[i].desktop;
        self.hidden &= !(1 << self.workspace);
        self.windows[i].minimized = false;
        if let Some(p) = self.order.iter().position(|&n| n == i) {
            self.order.copy_within(p + 1.., p);
            self.order[APP_COUNT - 1] = i;
        }
    }
    fn open(&mut self, i: usize) {
        self.clear_panels();
        if self.windows[i].id == 0 {
            let id = match user::spawn(COMMANDS[i]) {
                Ok(id) => id,
                Err(_) => { self.notify(b"Could not open application"); return; }
            };
            let _ = user::write(b"ZIYOU: OPEN ");
            let _ = user::write(APP_NAMES[i]);
            let _ = user::write(b"\n");
            self.layout.places[i].desktop = self.workspace;
            let w = &mut self.windows[i];
            w.id = id;
            w.minimized = false;
            w.frame_len = 0;
            w.received = 0;
            w.key_len = 0;
            w.scroll_x = 0;
            w.scroll_y = 0;
        }
        self.focus(i);
    }
    fn close(&mut self, i: usize) {
        if self.windows[i].id != 0 { let _ = user::close(self.windows[i].id); }
        self.windows[i].id = 0;
        self.windows[i].frame_len = 0;
        self.windows[i].key_len = 0;
    }
    fn show_desktop(&mut self) {
        self.hidden ^= 1 << self.workspace;
        self.clear_panels();
    }
    fn switch_desktop(&mut self, next: bool) {
        self.workspace = if next { (self.workspace + 1) % DESKTOPS }
            else { (self.workspace + DESKTOPS - 1) % DESKTOPS };
        self.clear_panels();
        self.notify(match self.workspace {
            0 => b"Desktop 1", 1 => b"Desktop 2", 2 => b"Desktop 3", _ => b"Desktop 4",
        });
    }
    fn tile(&mut self, i: usize, tile: Tile) {
        self.layout.places[i].tile(tile);
        self.windows[i].scroll_x = 0;
        self.windows[i].scroll_y = 0;
        self.save_layout();
    }
    fn maximize(&mut self, i: usize) {
        if self.rect(i) == Tile::Full.rect() {
            self.layout.places[i].restore();
            self.windows[i].scroll_x = 0;
            self.windows[i].scroll_y = 0;
            self.save_layout();
        } else { self.tile(i, Tile::Full); }
    }
    fn switch_window(&mut self) {
        let active = self.active();
        let next = self.order.iter().rev().copied().find(|&i| self.visible(i) && Some(i) != active);
        if let Some(i) = next { self.focus(i); }
        self.clear_panels();
    }
    fn search(&mut self) {
        self.clear_panels();
        self.searching = true;
        self.query_len = 0;
        self.search_index = 0;
    }
    fn search_item(&self, index: usize) -> Option<(&'static [u8], Action)> {
        let query = &self.query[..self.query_len];
        let matches = |name: &[u8]| query.is_empty() || name.windows(query.len())
            .any(|part| part.eq_ignore_ascii_case(query));
        let mut n = 0;
        for (label, action) in APP_NAMES.iter().copied().zip(0..APP_COUNT)
            .map(|(label, i)| (label, Action::Open(i)))
            .chain([(b"Show desktop" as &[u8], Action::ShowDesktop),
                (b"Next desktop", Action::NextDesktop), (b"System settings", Action::Settings),
                (b"Lock desktop", Action::Lock), (b"Clipboard", Action::Clipboard),
                (b"Screenshot", Action::Screenshot(false)), (b"Region screenshot", Action::Screenshot(true))])
        {
            if matches(label) {
                if n == index { return Some((label, action)); }
                n += 1;
            }
        }
        None
    }
    fn search_count(&self) -> usize {
        (0..APP_COUNT + 7).take_while(|&i| self.search_item(i).is_some()).count()
    }
    fn execute(&mut self, action: Action) {
        self.clear_panels();
        match action {
            Action::Open(i) => self.open(i),
            Action::Pin(i) => { self.layout.pinned ^= 1 << i; self.save_layout(); }
            Action::Move(i) => {
                self.layout.places[i].desktop = (self.layout.places[i].desktop + 1) % DESKTOPS;
                self.save_layout();
            }
            Action::Maximize(i) => self.maximize(i),
            Action::Minimize(i) => self.windows[i].minimized = true,
            Action::Close(i) => self.close(i),
            Action::Search => self.search(),
            Action::ShowDesktop => self.show_desktop(),
            Action::NextDesktop => self.switch_desktop(true),
            Action::Settings => self.open(3),
            Action::Lock => self.start_lock(),
            Action::Clipboard => { self.clip_selected = 0; self.clipboard_panel = true; }
            Action::Screenshot(region) => self.start_capture(region),
        }
    }

    fn context_item(&self, target: Target, index: usize) -> Option<(&'static [u8], Action)> {
        match target {
            Target::Desktop => [
                (b"Search" as &[u8], Action::Search), (b"Show desktop", Action::ShowDesktop),
                (b"Next desktop", Action::NextDesktop), (b"Settings", Action::Settings),
                (b"Lock desktop", Action::Lock),
            ].get(index).copied(),
            Target::App(i) | Target::Window(i) => {
                let pinned = self.layout.pinned & (1 << i) != 0;
                let running = self.windows[i].id != 0;
                match index {
                    0 => Some((if running { b"Focus" } else { b"Open" }, Action::Open(i))),
                    1 => Some((if pinned { b"Unpin taskbar" } else { b"Pin to taskbar" }, Action::Pin(i))),
                    2 if running => Some((b"Move to next desktop", Action::Move(i))),
                    3 if running => Some((if self.rect(i) == Tile::Full.rect() { b"Restore" } else { b"Maximize" }, Action::Maximize(i))),
                    4 if running => Some((b"Minimize", Action::Minimize(i))),
                    5 if running => Some((b"Close", Action::Close(i))),
                    _ => None,
                }
            }
        }
    }
    fn context_rect(&self, c: Context) -> Rect {
        let count = (0..6).take_while(|&i| self.context_item(c.target, i).is_some()).count();
        let h = 4 + count as u16 * 22;
        Rect::new(c.x.min(WIDTH - 184), c.y.min(HEIGHT - h), 184, h)
    }
    fn context_at(&mut self, x: u16, y: u16) {
        self.clear_panels();
        let mut target = Target::Desktop;
        if y >= HEIGHT {
            for i in 0..APP_COUNT {
                if self.task_rect(i).contains(x, y) && self.task_present(i) { target = Target::App(i); break; }
            }
        } else {
            for &i in self.order.iter().rev() {
                if self.visible(i) && self.rect(i).contains(x, y) {
                    target = Target::Window(i); break;
                }
            }
            if matches!(target, Target::Desktop) && x < 76 {
                let i = (y / 66) as usize;
                if i < APP_COUNT { target = Target::App(i); }
            }
        }
        self.context = Some(Context { target, x, y });
    }
    fn task_present(&self, i: usize) -> bool {
        self.windows[i].id != 0 || self.layout.pinned & (1 << i) != 0
    }
    fn task_rect(&self, i: usize) -> Rect {
        let step = if self.prefs[RESOURCE] != 0 { 49 } else { 65 };
        Rect::new(88 + i as u16 * step, 453, step - 3, 24)
    }
    fn bar_visible(&self) -> bool {
        self.prefs[AUTO_HIDE] == 0 || self.mouse.1 >= 467 || self.menu || self.quick || self.context.is_some()
    }

    fn key(&mut self, key: u8) {
        if self.lock.mode != LockMode::Off {
            if key == b'\n' && (self.lock.mode == LockMode::Unlock || self.lock.mode == LockMode::Confirm) {
                self.lock.message = b"Checking passphrase...";
                self.paint(SCREEN);
            }
            self.lock.handle(key);
            return;
        }
        if self.image.is_some() {
            if key == 27 { self.close_image(); }
            return;
        }
        if self.capture != CaptureMode::Off {
            if key == 27 { self.capture = CaptureMode::Off; self.notice = b""; }
            return;
        }
        if self.searching {
            match key {
                27 => self.clear_panels(),
                8 if self.query_len > 0 => { self.query_len -= 1; self.search_index = 0; }
                0x80 => self.search_index = self.search_index.saturating_sub(1),
                0x81 => self.search_index = (self.search_index + 1).min(self.search_count().saturating_sub(1)),
                b'\n' => if let Some((_, action)) = self.search_item(self.search_index) { self.execute(action); },
                b if (32..=126).contains(&b) && self.query_len < self.query.len() => {
                    self.query[self.query_len] = b; self.query_len += 1; self.search_index = 0;
                }
                _ => {}
            }
            return;
        }
        if self.clipboard_panel {
            match key {
                27 => self.clipboard_panel = false,
                0x80 => self.clip_selected = self.clip_selected.saturating_sub(1),
                0x81 => self.clip_selected = (self.clip_selected + 1).min(self.clip_history.count.saturating_sub(1)),
                b'\n' => self.choose_clip(),
                _ => {}
            }
            return;
        }
        if self.context.is_some() || self.quick {
            if key == 27 { self.clear_panels(); }
            return;
        }
        match key {
            shortcut::FILES => self.open(0),
            shortcut::TERMINAL => self.open(6),
            shortcut::LOCK => self.start_lock(),
            shortcut::DESKTOP => self.show_desktop(),
            shortcut::SEARCH => self.search(),
            shortcut::SETTINGS => self.open(3),
            shortcut::TASKS => self.open(4),
            shortcut::SWITCH => self.switch_window(),
            shortcut::PREVIOUS_DESKTOP => self.switch_desktop(false),
            shortcut::NEXT_DESKTOP => self.switch_desktop(true),
            shortcut::SNAP_LEFT | shortcut::SNAP_RIGHT | shortcut::SNAP_UP | shortcut::SNAP_DOWN => {
                if let Some(i) = self.active() {
                    let rect = self.rect(i);
                    let half = rect == Tile::Left.rect() || rect == Tile::Right.rect();
                    let tile = match key {
                        shortcut::SNAP_LEFT => Tile::Left,
                        shortcut::SNAP_RIGHT => Tile::Right,
                        shortcut::SNAP_UP if half => self.layout.places[i].vertical_tile(true),
                        shortcut::SNAP_DOWN if half => self.layout.places[i].vertical_tile(false),
                        shortcut::SNAP_UP => Tile::Full,
                        _ if rect == Tile::Full.rect() => { self.maximize(i); return; }
                        _ => { self.windows[i].minimized = true; return; }
                    };
                    self.tile(i, tile);
                }
            }
            shortcut::PASTE_PLAIN | shortcut::PASTE => {
                if let Some(i) = self.active() {
                    if i == 0 && key == shortcut::PASTE { self.windows[i].enqueue(&[key]); }
                    if self.clip_len != 0 { self.paste = Some((i, 0)); }
                }
            }
            shortcut::SCREENSHOT => self.start_capture(false),
            shortcut::REGION => self.start_capture(true),
            23 => if let Some(i) = self.active() { self.close(i); },
            0x85..=0x88 => if let Some(i) = self.active() {
                let mut r = self.rect(i);
                match key {
                    0x85 => r.y = r.y.saturating_sub(10),
                    0x86 => r.y = (r.y + 10).min(HEIGHT - r.h),
                    0x87 => r.x = r.x.saturating_sub(10),
                    _ => r.x = (r.x + 10).min(WIDTH - r.w),
                }
                self.layout.places[i].manual(r); self.save_layout();
            },
            k if (0x90..0x90 + APP_COUNT as u8).contains(&k) => self.open((k - 0x90) as usize),
            _ if self.menu => {
                if key == 27 { self.menu = false; }
                else if (b'1'..b'1' + APP_COUNT as u8).contains(&key) { self.open((key - b'1') as usize); }
            }
            9 => if let Some(i) = self.active() { self.windows[i].enqueue(&[key]); },
            _ => if let Some(i) = self.active() { self.windows[i].enqueue(&[key]); },
        }
    }

    fn client_click(&mut self, i: usize, x: u16, y: u16, button: u8) {
        let view = Viewport::new(self.rect(i), i);
        if !view.area.contains(x, y) { return; }
        let cx = x - view.area.x + self.windows[i].scroll_x;
        let cy = y - view.area.y + self.windows[i].scroll_y;
        self.windows[i].enqueue(&[0xff, (cx % 127 + 1) as u8, (cx / 127 + 1) as u8,
            (cy % 127 + 1) as u8, (cy / 127 + 1) as u8, button]);
    }

    fn right_click(&mut self, x: u16, y: u16) {
        if self.lock.mode != LockMode::Off { return; }
        if self.capture != CaptureMode::Off { self.capture = CaptureMode::Off; self.notice = b""; return; }
        if self.image.is_some() { return; }
        for &i in self.order.iter().rev() {
            if self.visible(i) && Viewport::new(self.rect(i), i).area.contains(x, y) {
                self.focus(i);
                if i == 0 { self.client_click(i, x, y, 2); }
                else { self.context = Some(Context { target: Target::Window(i), x, y }); }
                return;
            }
        }
        self.context_at(x, y);
    }

    fn panel_click(&mut self, x: u16, y: u16) -> bool {
        if let Some(c) = self.context {
            let r = self.context_rect(c);
            if r.contains(x, y) && y >= r.y + 2 {
                if let Some((_, action)) = self.context_item(c.target, ((y - r.y - 2) / 22) as usize) {
                    self.execute(action);
                }
            }
            self.context = None;
            return true;
        }
        if self.searching {
            if (110..530).contains(&x) && (151..301).contains(&y) {
                let i = self.search_index.saturating_sub(5) + ((y - 151) / 25) as usize;
                if let Some((_, action)) = self.search_item(i) { self.execute(action); }
            } else if !(110..530).contains(&x) || !(83..320).contains(&y) { self.clear_panels(); }
            return true;
        }
        if self.clipboard_panel {
            if (170..470).contains(&x) && (135..265).contains(&y) {
                let i = usize::from((y - 135) / 25);
                if i < self.clip_history.count { self.clip_selected = i; }
            } else if (280..310).contains(&y) {
                match x { 175..=263 => self.choose_clip(), 270..=357 => self.clear_clipboard(),
                    _ => self.clipboard_panel = false }
            } else { self.clipboard_panel = false; }
            return true;
        }
        if self.quick {
            if (404..638).contains(&x) && (266..441).contains(&y) {
                match (y - 266) / 25 {
                    0 => self.toggle_pref(DARK), 1 => self.toggle_pref(AUTO_HIDE),
                    2 => self.toggle_pref(RESOURCE), 3 => self.toggle_pref(MINIMAL),
                      4 => self.open(3), 5 => self.start_lock(), 6 => { self.clear_panels(); self.clip_selected = 0; self.clipboard_panel = true; },
                    _ => {}
                }
            }
            self.quick = false;
            return true;
        }
        false
    }

    fn click(&mut self, x: u16, y: u16) {
        if self.lock.mode != LockMode::Off { return; }
        if self.image.is_some() {
            if x >= 610 && y < 28 { self.close_image(); }
            return;
        }
        match self.capture {
            CaptureMode::Armed => { self.capture = CaptureMode::Selecting(x, y); self.notice = b""; return; }
            CaptureMode::Selecting(..) => { self.screenshot(self.capture_rect(x, y)); return; }
            CaptureMode::Off => {}
        }
        if self.panel_click(x, y) { return; }
        if y >= HEIGHT && self.bar_visible() {
            if x < 85 { self.menu = !self.menu; return; }
            if x >= 559 { self.menu = false; self.quick = true; return; }
            for i in 0..APP_COUNT {
                if self.task_rect(i).contains(x, y) && self.task_present(i) {
                    if self.active() == Some(i) { self.windows[i].minimized = true; }
                    else { self.open(i); }
                    self.menu = false; return;
                }
            }
            return;
        }
        if self.menu {
            if x < 180 && (240..450).contains(&y) { self.open(((y - 240) / 30) as usize); }
            else { self.menu = false; }
            return;
        }
        for &i in self.order.iter().rev() {
            let r = self.rect(i);
            if !self.visible(i) || !r.contains(x, y) { continue; }
            let (lx, ly) = (x - r.x, y - r.y);
            if ly < 23 {
                if lx >= r.w - 23 { self.close(i); }
                else if lx >= r.w - 43 { self.windows[i].minimized = true; }
                else if lx >= r.w - 63 { self.maximize(i); }
                else {
                    let now = user::ticks();
                    if self.last_title.is_some_and(|(j, t)| i == j && now.wrapping_sub(t) <= 8) {
                        self.last_title = None; self.drag = None; self.maximize(i);
                    } else {
                        self.last_title = Some((i, now)); self.focus(i); self.drag = Some(Drag::Move(i, lx, ly));
                    }
                }
            } else if lx >= r.w - 12 && ly >= r.h - 12 {
                self.focus(i); self.drag = Some(Drag::Resize(i, r.x, r.y));
            } else {
                self.focus(i);
                let view = Viewport::new(r, i);
                let track = if view.vertical.is_some_and(|t| t.contains(x, y)) { view.vertical.map(|t| (t, true)) }
                    else if view.horizontal.is_some_and(|t| t.contains(x, y)) { view.horizontal.map(|t| (t, false)) }
                    else { None };
                if let Some((track, vertical)) = track {
                    let max = if vertical { view.max_y } else { view.max_x };
                    let pos = if vertical { self.windows[i].scroll_y } else { self.windows[i].scroll_x };
                    let thumb = Viewport::thumb(track, max, pos, vertical);
                    let (coord, start, size) = if vertical { (y, thumb.y, thumb.h) } else { (x, thumb.x, thumb.w) };
                    let grab = if thumb.contains(x, y) { coord - start } else { size / 2 };
                    let pos = Viewport::scroll_at(track, max, coord, grab, vertical);
                    if vertical { self.windows[i].scroll_y = pos; } else { self.windows[i].scroll_x = pos; }
                    self.drag = Some(Drag::Scroll(i, vertical, grab));
                  } else {
                      self.client_click(i, x, y, 1);
                      if i == 0 && view.area.contains(x, y) {
                          let cy = y - view.area.y + self.windows[i].scroll_y;
                          if (39..199).contains(&cy) {
                              self.drag = Some(Drag::Client(i, x, y)); self.drag_dirty = false;
                          }
                      }
                  }
            }
            return;
        }
        if x < 76 {
            let i = (y / 66) as usize;
            if i < APP_COUNT { self.drag = Some(Drag::Icon(i, x, y)); }
        }
    }

    fn pointer_move(&mut self, x: u16, y: u16) {
        let Some(drag) = self.drag else { return; };
        match drag {
            Drag::Move(i, dx, dy) => {
                let mut r = self.rect(i);
                if self.layout.places[i].previous.is_some() {
                    self.layout.places[i].restore();
                    r = self.rect(i);
                    let dx = dx.min(r.w - 64);
                    self.drag = Some(Drag::Move(i, dx, dy));
                }
                let dx = match self.drag { Some(Drag::Move(_, dx, _)) => dx, _ => dx };
                r.x = x.saturating_sub(dx).min(WIDTH - r.w);
                r.y = y.saturating_sub(dy).min(HEIGHT - r.h);
                self.layout.places[i].manual(r);
                self.drag_dirty = true;
            }
            Drag::Resize(i, left, top) => {
                let mut r = self.rect(i);
                r.w = x.saturating_sub(left).saturating_add(1).clamp(140, WIDTH - left);
                r.h = y.saturating_sub(top).saturating_add(1).clamp(85, HEIGHT - top);
                self.layout.places[i].manual(r);
                let view = Viewport::new(r, i);
                self.windows[i].scroll_x = self.windows[i].scroll_x.min(view.max_x);
                self.windows[i].scroll_y = self.windows[i].scroll_y.min(view.max_y);
                self.drag_dirty = true;
            }
            Drag::Scroll(i, vertical, grab) => {
                let view = Viewport::new(self.rect(i), i);
                if let Some(track) = if vertical { view.vertical } else { view.horizontal } {
                    let max = if vertical { view.max_y } else { view.max_x };
                    let pos = Viewport::scroll_at(track, max, if vertical { y } else { x }, grab, vertical);
                    if vertical { self.windows[i].scroll_y = pos; } else { self.windows[i].scroll_x = pos; }
                }
            }
            Drag::Client(_, start_x, start_y) => {
                self.drag_dirty |= x.abs_diff(start_x) >= 5 || y.abs_diff(start_y) >= 5;
            }
            Drag::Icon(..) => {}
        }
    }

    fn release_drag(&mut self, x: u16, y: u16) {
        if let CaptureMode::Selecting(a, b) = self.capture {
            if a.abs_diff(x) >= 4 && b.abs_diff(y) >= 4 { self.screenshot(self.capture_rect(x, y)); }
            return;
        }
        match self.drag.take() {
            Some(Drag::Move(i, ..)) if self.drag_dirty => {
                if let Some(tile) = Tile::at_edge(x, y) { self.tile(i, tile); }
                else { self.save_layout(); }
            }
            Some(Drag::Resize(..)) if self.drag_dirty => self.save_layout(),
            Some(Drag::Client(i, ..)) if self.drag_dirty => {
                let view = Viewport::new(self.rect(i), i);
                if view.area.contains(x, y) {
                    let cx = x - view.area.x + self.windows[i].scroll_x;
                    let cy = y - view.area.y + self.windows[i].scroll_y;
                    self.windows[i].enqueue(&[0xfc, (cx % 127 + 1) as u8, (cx / 127 + 1) as u8,
                        (cy % 127 + 1) as u8, (cy / 127 + 1) as u8]);
                }
            }
            Some(Drag::Icon(i, start_x, start_y)) => {
                if y >= HEIGHT && (x != start_x || y != start_y) {
                    self.layout.pinned |= 1 << i; self.save_layout();
                } else if x.abs_diff(start_x) < 8 && y.abs_diff(start_y) < 8 { self.open(i); }
            }
            _ => {}
        }
        self.drag_dirty = false;
    }

    fn pump_paste(&mut self) {
        let Some((i, pos)) = self.paste else { return; };
        if self.windows[i].id == 0 || pos >= self.clip_len { self.paste = None; return; }
        if self.windows[i].key_len <= self.windows[i].keys.len() - 2 {
            self.windows[i].enqueue(&[0xfd, self.clipboard[pos]]);
            self.paste = Some((i, pos + 1));
        }
    }

    fn draw_window(&self, r: &mut Renderer, i: usize) {
        let w = &self.windows[i];
        let b = self.rect(i);
        if r.clip.intersection(b).is_none() { return; }
        r.bevel(b, false);
        r.fill(Rect::new(b.x + 3, b.y + 3, b.w - 6, 19),
            if self.active() == Some(i) { TITLE } else { SHADOW });
        r.text(b.x + 8, b.y + 4, WHITE, APP_NAMES[i]);
        let close = Rect::new(b.x + b.w - 22, b.y + 4, 17, 17);
        let mini = Rect::new(b.x + b.w - 42, b.y + 4, 17, 17);
        let max = Rect::new(b.x + b.w - 62, b.y + 4, 17, 17);
        for button in [close, mini, max] { r.bevel(button, false); }
        r.text(close.x + 5, close.y, BLACK, b"x");
        r.fill(Rect::new(mini.x + 4, mini.y + 11, 9, 2), BLACK);
        r.fill(Rect::new(max.x + 4, max.y + 4, 9, 9), BLACK);
        r.fill(Rect::new(max.x + 5, max.y + 6, 7, 6), FACE);
        let view = Viewport::new(b, i);
        r.fill(view.area, FACE);
        if w.frame_len >= 2 { r.frame(view.area, &w.frame[..w.frame_len], w.scroll_x, w.scroll_y); }
        for (track, max, pos, vertical) in [
            (view.vertical, view.max_y, w.scroll_y, true),
            (view.horizontal, view.max_x, w.scroll_x, false),
        ] {
            if let Some(track) = track {
                r.fill(track, SHADOW);
                r.bevel(Viewport::thumb(track, max, pos, vertical), false);
            }
        }
        for n in 0..3 {
            r.fill(Rect::new(b.x + b.w - 5 - n * 3, b.y + b.h - 5, 1, 1 + n * 3), SHADOW);
        }
    }

    fn draw_panels(&self, r: &mut Renderer) {
        if self.menu {
            r.bevel(Rect::new(2, 240, 178, 210), false);
            for i in 0..APP_COUNT {
                let y = 241 + i as u16 * 30;
                r.icon(i, 9, y + 2); r.text(40, y + 5, BLACK, APP_NAMES[i]);
            }
        }
        if let Some(c) = self.context {
            let b = self.context_rect(c);
            r.bevel(b, false);
            for n in 0..6 {
                if let Some((label, _)) = self.context_item(c.target, n) {
                    r.text(b.x + 8, b.y + 3 + n as u16 * 22, BLACK, label);
                }
            }
        }
        if self.searching {
            let b = Rect::new(110, 83, 420, 237);
            r.bevel(b, false);
            r.text(122, 90, BLACK, b"System search");
            r.bevel(Rect::new(120, 111, 400, 30), true);
            r.text(128, 117, BLACK, &self.query[..self.query_len]);
            let start = self.search_index.saturating_sub(5);
            for row in 0..6 {
                let n = start + row;
                if let Some((label, _)) = self.search_item(n) {
                    let y = 151 + row as u16 * 25;
                    if n == self.search_index { r.fill(Rect::new(120, y, 400, 24), SELECT); }
                    r.text(128, y + 3, if n == self.search_index { WHITE } else { BLACK }, label);
                }
            }
        }
        if self.quick {
            let b = Rect::new(404, 260, 234, 190);
            r.bevel(b, false);
            for (i, (name, flag)) in [
                (b"Dark mode" as &[u8], Some(DARK)), (b"Hide taskbar", Some(AUTO_HIDE)),
                  (b"CPU and RAM indicator", Some(RESOURCE)), (b"Minimal mode", Some(MINIMAL)),
                (b"Settings", None), (b"Lock desktop", None), (b"Clipboard", None),
            ].into_iter().enumerate() {
                let y = 266 + i as u16 * 25;
                if let Some(flag) = flag {
                    r.bevel(Rect::new(412, y + 2, 18, 18), true);
                    if self.prefs[flag] != 0 { r.text(417, y + 2, BLACK, b"x"); }
                }
                r.text(437, y + 3, BLACK, name);
            }
        }
        if self.clipboard_panel {
            r.bevel(Rect::new(160, 100, 320, 220), false);
            r.text(172, 108, BLACK, b"Clipboard history");
            r.bevel(Rect::new(170, 133, 300, 139), true);
            if self.clip_history.count == 0 { r.text(178, 143, MUTED, b"Empty"); }
            else {
                for row in 0..self.clip_history.count {
                    let y = 136 + row as u16 * 26;
                    if row == self.clip_selected { r.fill(Rect::new(173, y, 294, 25), SELECT); }
                    let line = &self.clip_history.entries[row][..self.clip_history.lengths[row].min(35)];
                    let end = line.iter().position(|&b| b == b'\n').unwrap_or(line.len());
                    r.text(178, y + 3, if row == self.clip_selected { WHITE } else { BLACK }, &line[..end]);
                }
            }
            for (x, text) in [(175, b"Use" as &[u8]), (270, b"Clear"), (365, b"Close")] {
                r.bevel(Rect::new(x, 280, 88, 28), false);
                r.text(x + 12, 285, BLACK, text);
            }
        }
        if let Some(image) = self.image.as_ref() {
            r.bevel(Rect::new(4, 3, 632, 443), false);
            r.fill(Rect::new(8, 7, 624, 20), TITLE);
            r.text(15, 9, WHITE, &self.image_name[..self.image_name_len]);
            r.bevel(Rect::new(612, 7, 17, 17), false);
            r.text(617, 7, BLACK, b"x");
            r.fill(Rect::new(9, 31, 622, 409), SHADOW);
            let mut w = u32::from(image.width).min(610);
            let mut h = w * u32::from(image.height) / u32::from(image.width);
            if h > 397 { h = 397; w = h * u32::from(image.width) / u32::from(image.height); }
            let dest = Rect::new((640 - w as u16) / 2, 32 + (406 - h as u16) / 2, w.max(1) as u16, h.max(1) as u16);
            r.image(dest, image, &palette_colors(self.prefs));
        }
    }

    fn draw_lock(&self, r: &mut Renderer) {
        r.fill(SCREEN, DESKTOP);
        r.bevel(Rect::new(128, 135, 384, 185), false);
        let title: &[u8] = match self.lock.mode {
            LockMode::Set => b"Set a desktop passphrase",
            LockMode::Confirm => b"Confirm your passphrase",
            _ => b"Desktop locked",
        };
        r.text(145, 150, BLACK, title);
        r.bevel(Rect::new(144, 184, 350, 29), true);
        let stars = [b'*'; 32];
        r.text(151, 190, BLACK, &stars[..self.lock.len]);
        r.text(145, 223, MUTED, if self.lock.mode == LockMode::Unlock { b"Press Enter to unlock" } else { b"Press Enter to continue" });
        if matches!(self.lock.mode, LockMode::Set | LockMode::Confirm) {
            r.text(145, 244, MUTED, b"Esc cancels setup");
        }
        r.text(145, 278, BLACK, self.lock.message);
    }

    fn draw_bar(&self, r: &mut Renderer) {
        if !self.bar_visible() { return; }
        r.bevel(BAR, false);
        r.bevel(Rect::new(3, 453, 79, 24), self.menu);
        r.text(10, 456, BLACK, b"Start");
        for i in 0..APP_COUNT {
            if !self.task_present(i) { continue; }
            let b = self.task_rect(i);
            r.bevel(b, self.active() == Some(i));
            let name: &[u8] = match i { 1 => b"Calc", 3 => b"Setup", _ => APP_NAMES[i] };
            let max = ((b.w - 7) / 8) as usize;
            r.text(b.x + 4, b.y + 3, BLACK, &name[..name.len().min(max)]);
        }
        if self.prefs[RESOURCE] != 0 {
            let b = Rect::new(435, 453, 119, 24);
            r.bevel(b, true);
            let mut label = [0; 16]; let mut n = 0;
            label[n] = b'C'; n += 1;
            let mut digits = [0; 10]; let cpu = decimal(u32::from(self.cpu_percent), &mut digits);
            label[n..n+cpu.len()].copy_from_slice(cpu); n += cpu.len();
            label[n..n+3].copy_from_slice(b"% R"); n += 3;
            let ram = decimal(u32::from(self.ram_percent), &mut digits);
            label[n..n+ram.len()].copy_from_slice(ram); n += ram.len(); label[n] = b'%'; n += 1;
            r.text(440, 456, BLACK, &label[..n]);
        }
        r.bevel(Rect::new(559, 453, 78, 24), true);
        let n = if self.prefs[SECONDS] != 0 { 8 } else { 5 };
        r.text(565, 456, BLACK, &self.time[..n]);
    }

    fn paint(&self, clip: Rect) {
        let Some(clip) = clip.intersection(SCREEN) else { return; };
        // Only the desktop accesses these pages, and painting is synchronous.
        let buffers = unsafe { core::slice::from_raw_parts_mut(self.buffers, render::BUFFER_SIZE) };
        let mut r = Renderer::new(clip, buffers);
        r.minimal = self.prefs[MINIMAL] != 0;
        if self.lock.mode != LockMode::Off { self.draw_lock(&mut r); }
        else {
            r.fill(SCREEN, DESKTOP);
            for i in 0..APP_COUNT {
                let y = 7 + i as u16 * 66;
                r.icon(i, 18, y);
                let name = APP_NAMES[i];
                let x = 38u16.saturating_sub((name.len() as u16 * 8) / 2);
                r.text(x + 1, y + 27, BLACK, name);
                r.text(x, y + 26, WHITE, name);
            }
            for &i in &self.order { if self.visible(i) { self.draw_window(&mut r, i); } }
            self.draw_bar(&mut r);
            self.draw_panels(&mut r);
            if let CaptureMode::Selecting(..) = self.capture {
                let b = self.capture_rect(self.mouse.0, self.mouse.1);
                r.fill(Rect::new(b.x, b.y, b.w, 2), WHITE);
                r.fill(Rect::new(b.x, b.y.saturating_add(b.h).saturating_sub(2), b.w, 2), WHITE);
                r.fill(Rect::new(b.x, b.y, 2, b.h), WHITE);
                r.fill(Rect::new(b.x.saturating_add(b.w).saturating_sub(2), b.y, 2, b.h), WHITE);
            }
            if !self.notice.is_empty() {
                let width = (self.notice.len() as u16 * 8 + 16).min(420);
                r.bevel(Rect::new(640 - width - 4, 4, width, 25), false);
                r.text(644 - width, 8, BLACK, self.notice);
            }
        }
        let (x, y) = self.mouse;
        const OUTLINE: [u8; 16] = [0x80, 0xc0, 0xe0, 0xf0, 0xf8, 0xfc, 0xfe, 0xff, 0xf8, 0xd8, 0x8c, 0x0c, 0x06, 0x06, 0x03, 0];
        const INSIDE: [u8; 16] = [0, 0x40, 0x60, 0x70, 0x78, 0x7c, 0x7e, 0x78, 0x68, 0x48, 0x04, 0x04, 0x02, 0x02, 0, 0];
        if !self.hide_cursor {
            r.mask(x, y, BLACK, &OUTLINE);
            r.mask(x, y, WHITE, &INSIDE);
        }
        r.flush();
    }
}
