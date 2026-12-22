use aunivra_tiny_abi::{key as shortcut, user::{self, Args}};
use zi_apps::file_store::{Name, Trash, disk};
use zi_apps::archive;
use zi_apps::places::{self, Places};
use zi_apps::text;
use zi_ui::*;

#[derive(Clone, Copy, PartialEq)]
enum Location { Root, Data, Trash }
#[derive(Clone, Copy, PartialEq)]
enum Mode { List, New, NewDir, Rename, Bulk, ZipName, Archive, Transfer, Edit, View, Menu, Delete, Recover, Places, Storage, Properties, Filter, Find, Replace }
#[derive(Clone, Copy)]
enum Undo { None, Rename(Name, Name), RenameDir(Name, Name), Restore(usize), Trash(Name), Created(Name) }

#[derive(Clone, Copy)]
struct Transfer {
    source: [Name; 12], destination: [Name; 12], total: usize, done: usize, cut: bool, paused: bool,
}

#[derive(Clone, Copy)]
struct Usage { name: Name, size: usize, directory: bool }
impl Usage { const EMPTY: Self = Self { name: Name::EMPTY, size: 0, directory: false }; }

struct Files {
    tabs: [Location; 4], dirs: [Name; 4], tab: usize, tab_count: usize,
    names: [u8; 1024], len: usize, selected: usize, first: usize, marked: u16, hidden: bool,
    mode: Mode, current: Name, field: [u8; 32], field_len: usize,
    body: [u8; 4096], body_len: usize, cursor: usize, all: bool, dirty: bool,
    menu_y: u16, last_click: Option<(usize, u32)>, is_dir: bool,
    undo: [Undo; 12], undo_len: usize, status: &'static [u8],
    archive_count: usize, archive_selected: usize, archive_first: usize,
    copied: [Name; 12], copied_len: usize, cut: bool, transfer: Option<Transfer>,
    places: Places, places_ready: bool, bookmarks: bool, place_selected: usize,
    usage: [Usage; 12], usage_len: usize, usage_first: usize,
    sort: u8, filter: [u8; 32], filter_len: usize,
    query: [u8; 32], query_len: usize, replacement: [u8; 32], replacement_len: usize,
    replace_focus: bool, search_return: Mode,
    property_mode: Option<u16>, property_size: Option<usize>,
}

impl Files {
    fn new() -> Self {
        Self { tabs: [Location::Data; 4], dirs: [Name::EMPTY; 4], tab: 0, tab_count: 1, names: [0; 1024], len: 0,
            selected: 0, first: 0, marked: 0, hidden: false, mode: Mode::List,
            current: Name::EMPTY, field: [0; 32], field_len: 0, body: [0; 4096], body_len: 0,
            cursor: 0, all: false, dirty: false, menu_y: 0, last_click: None, is_dir: false,
            undo: [Undo::None; 12], undo_len: 0, status: b"",
            archive_count: 0, archive_selected: 0, archive_first: 0,
            copied: [Name::EMPTY; 12], copied_len: 0, cut: false, transfer: None,
            places: Places::new(), places_ready: true, bookmarks: false, place_selected: 0,
            usage: [Usage::EMPTY; 12], usage_len: 0, usage_first: 0,
            sort: 0, filter: [0;32], filter_len: 0, query: [0;32], query_len: 0,
            replacement: [0;32], replacement_len: 0, replace_focus: false, search_return: Mode::Edit,
            property_mode: None, property_size: None }
    }
    fn load_places(&mut self) {
        let mut bytes = [0; places::BYTES];
        match user::read(b"data/zi-places", &mut bytes) {
            Ok(n) => match Places::decode(&bytes[..n]) {
                Some(places) => self.places = places,
                None => { self.places_ready = false; self.status = b"Places index is damaged"; }
            },
            Err(aunivra_tiny_abi::error::MISSING) => {},
            Err(_) => { self.places_ready = false; self.status = b"Cannot read places index"; }
        }
    }
    fn save_places(&mut self, previous: Places) -> bool {
        if !self.places_ready || user::save(b"data/zi-places", &self.places.encode()).is_err() {
            self.places = previous; self.status = b"Cannot save places. Check free slots."; return false;
        }
        true
    }
    fn remember(&mut self, name: Name) {
        if !self.places_ready { return; }
        let previous = self.places;
        if self.places.accessed(name) { self.save_places(previous); }
    }
    fn show_places(&mut self, bookmarks: bool) {
        self.mode = Mode::Places; self.bookmarks = bookmarks; self.place_selected = 0; self.status = b"";
    }
    fn place_list(&self) -> &[Name] {
        if self.bookmarks { &self.places.bookmarks } else { &self.places.recent }
    }
    fn bookmark_folder(&mut self) {
        if self.location() != Location::Data { self.status = b"Open a data folder first"; return; }
        let previous = self.places;
        match self.places.bookmark(self.dirs[self.tab]) {
            Ok(()) => if self.save_places(previous) { self.bookmarks = true; self.place_selected = 0; self.status = b"Folder bookmarked"; },
            Err(e) => self.status = e,
        }
    }
    fn remove_place(&mut self) {
        if self.place_list().get(self.place_selected).is_none_or(|n| n.empty()) { return; }
        let previous = self.places;
        self.places.remove(self.bookmarks, self.place_selected);
        if self.save_places(previous) { self.place_selected = 0; self.status = b"Removed from places"; }
    }
    fn open_place(&mut self) {
        let Some(name) = self.place_list().get(self.place_selected).copied().filter(|n| !n.empty()) else { return; };
        if !matches!(disk::exists(name), Ok(true)) { self.status = b"This place no longer exists"; return; }
        if self.bookmarks {
            let (path, n) = name.path(); let mut list = [0; 1024];
            if user::list(&path[..n], &mut list).is_err() { self.status = b"This folder is unavailable"; return; }
            self.tabs[self.tab] = Location::Data; self.dirs[self.tab] = name;
            self.mode = Mode::List; self.status = b""; self.refresh();
        } else {
            let parent = name.parent().unwrap_or(Name::EMPTY);
            let leaf = name.bytes().rsplit(|&b| b == b'/').next().unwrap();
            self.tabs[self.tab] = Location::Data; self.dirs[self.tab] = parent;
            self.mode = Mode::List; self.status = b""; self.refresh();
            let selected = self.names().position(|n| n.eq_ignore_ascii_case(leaf));
            if let Some(i) = selected { self.selected = i; self.first = i.saturating_sub(7); self.open(); }
            else { self.mode = Mode::Places; self.status = b"This file is unavailable"; }
        }
    }
    fn show_storage(&mut self) {
        self.usage = [Usage::EMPTY; 12]; self.usage_len = 0; self.usage_first = 0;
        self.status = b"";
        let mut dirs = [Name::EMPTY; 13]; let mut next = 0; let mut count = 1;
        let mut list = [0; 1024]; let mut data = [0; 4096];
        while next < count {
            let dir = dirs[next]; next += 1;
            let (path, n) = if dir.empty() {
                let mut path = [0; 37]; path[..4].copy_from_slice(b"data"); (path, 4)
            } else { dir.path() };
            let Ok(n) = user::list(&path[..n], &mut list) else { self.status = b"Some folders could not be read"; continue; };
            for raw in list[..n].split(|&b| b == b'\n').filter(|n| !n.is_empty()) {
                if self.usage_len == self.usage.len() { break; }
                let directory = raw.ends_with(b"/");
                let leaf = raw.strip_suffix(b"/").unwrap_or(raw);
                let Some(name) = dir.join(leaf) else { continue; };
                let size = if directory {
                    if count < dirs.len() { dirs[count] = name; count += 1; }
                    0
                } else {
                    let (path, n) = name.path();
                    match user::read(&path[..n], &mut data) {
                        Ok(size) => size,
                        Err(_) => { self.status = b"Some files could not be read"; 0 }
                    }
                };
                self.usage[self.usage_len] = Usage { name, size, directory }; self.usage_len += 1;
            }
        }
        self.usage[..self.usage_len].sort_unstable_by(|a, b| b.size.cmp(&a.size));
        self.mode = Mode::Storage;
    }
    fn open_terminal(&self) {
        match self.location() {
            Location::Root => open_terminal(b"/"),
            Location::Data => {
                let dir = self.dirs[self.tab].bytes();
                let mut path = [0; 38]; path[..5].copy_from_slice(b"/data");
                let len = if dir.is_empty() { 5 } else {
                    path[5] = b'/'; path[6..6 + dir.len()].copy_from_slice(dir); 6 + dir.len()
                };
                open_terminal(&path[..len]);
            }
            Location::Trash => {}
        }
    }
    fn location(&self) -> Location { self.tabs[self.tab] }
    fn label(loc: Location) -> &'static [u8] {
        match loc { Location::Root => b"Root", Location::Data => b"Data", Location::Trash => b"Trash" }
    }
    fn refresh(&mut self) {
        self.len = 0;
        if self.location() == Location::Trash {
            match disk::load_trash() {
                Ok(trash) => for name in trash.names.iter().filter(|n| !n.empty()) {
                    let b = name.bytes();
                    if self.len + b.len() < self.names.len() {
                        self.names[self.len..self.len+b.len()].copy_from_slice(b); self.len += b.len();
                        self.names[self.len] = b'\n'; self.len += 1;
                    }
                },
                Err(e) => self.status = e,
            }
        } else {
            let data = self.location() == Location::Data;
            let (path, n) = if data && !self.dirs[self.tab].empty() { self.dirs[self.tab].path() }
                else { let mut p = [0; 37]; let s = if data { b"data".as_slice() } else { b"/".as_slice() };
                    p[..s.len()].copy_from_slice(s); (p, s.len()) };
            self.len = user::list(&path[..n], &mut self.names).unwrap_or(0);
            if data && !self.hidden {
                let mut start = 0; let mut written = 0;
                while start < self.len {
                    let n = self.names[start..self.len].iter().position(|&b| b == b'\n').unwrap_or(self.len - start);
                    if n != 0 && !Name::new(self.names[start..start+n].strip_suffix(b"/").unwrap_or(&self.names[start..start+n])).is_some_and(|name| name.reserved()) {
                        self.names.copy_within(start..start+n, written); written += n;
                        self.names[written] = b'\n'; written += 1;
                    }
                    start += n + 1;
                }
                self.len = written;
            }
        }
        self.sort_listing();
        self.selected = 0; self.first = 0; self.marked = 0; self.last_click = None;
    }
    fn sort_listing(&mut self) {
        let original = self.names;
        let mut entries = [(0usize, 0usize); 64];
        let mut count = 0;
        let mut start = 0;
        while start < self.len && count < entries.len() {
            let len = original[start..self.len].iter().position(|&b| b == b'\n').unwrap_or(self.len-start);
            let name = &original[start..start+len];
            let matches = self.filter_len == 0 || name.windows(self.filter_len)
                .any(|w| w.eq_ignore_ascii_case(&self.filter[..self.filter_len]));
            if len != 0 && matches { entries[count] = (start, len); count += 1; }
            start += len + 1;
        }
        if self.sort != 0 {
            fn extension(s: &[u8]) -> &[u8] {
                s.iter().rposition(|&c| c == b'.').map_or(b"".as_slice(), |n| &s[n+1..])
            }
            let key = |e: (usize, usize)| &original[e.0..e.0+e.1];
            entries[..count].sort_unstable_by(|&a, &b| {
                let (a, b) = (key(a), key(b));
                let dir_order = b.ends_with(b"/").cmp(&a.ends_with(b"/"));
                let type_order = if self.sort == 2 {
                    extension(a).iter().map(u8::to_ascii_lowercase).cmp(extension(b).iter().map(u8::to_ascii_lowercase))
                } else { core::cmp::Ordering::Equal };
                dir_order.then(type_order).then_with(|| a.iter().map(u8::to_ascii_lowercase).cmp(b.iter().map(u8::to_ascii_lowercase)))
            });
        }
        self.len = 0;
        for &(start, len) in &entries[..count] {
            if self.len + len + 1 > self.names.len() { break; }
            self.names[self.len..self.len+len].copy_from_slice(&original[start..start+len]);
            self.len += len; self.names[self.len] = b'\n'; self.len += 1;
        }
    }
    fn start_filter(&mut self) {
        self.field[..self.filter_len].copy_from_slice(&self.filter[..self.filter_len]);
        self.field_len = self.filter_len; self.mode = Mode::Filter; self.status = b"";
    }
    fn apply_filter(&mut self) {
        self.filter[..self.field_len].copy_from_slice(&self.field[..self.field_len]);
        self.filter_len = self.field_len; self.mode = Mode::List;
        self.status = if self.filter_len == 0 { b"Filter cleared" } else { b"Filter active. Esc clears." };
        self.refresh();
    }
    fn show_properties(&mut self) {
        let Some(name) = self.selected_name() else { return; };
        self.is_dir = self.selected_is_dir(); self.current = name;
        let (path, n) = match self.location() {
            Location::Data => name.path(),
            Location::Trash => match disk::trash_slot(name) { Ok(i) => Trash::slot(i).path(), Err(e) => { self.status = e; return; } },
            Location::Root => { let mut path = [0;37]; path[..name.bytes().len()].copy_from_slice(name.bytes()); (path, name.bytes().len()) }
        };
        self.property_mode = user::file_mode(&path[..n]).ok();
        self.property_size = if self.is_dir { None } else { user::read(&path[..n], &mut [0;4096]).ok() };
        self.mode = Mode::Properties; self.status = b"";
    }
    fn start_search(&mut self, replace: bool) {
        self.search_return = self.mode; self.replace_focus = false;
        self.mode = if replace { Mode::Replace } else { Mode::Find }; self.status = b"";
    }
    fn search_key(&mut self, key: u8) {
        match key {
            27 => { self.mode = self.search_return; self.status = b""; }
            9 if self.mode == Mode::Replace => self.replace_focus = !self.replace_focus,
            b'\n' => {
                if self.query_len == 0 { self.status = b"Enter text to find"; return; }
                if self.mode == Mode::Find {
                    let found = text::find_next(&self.body[..self.body_len], &self.query[..self.query_len], self.cursor);
                    self.mode = self.search_return; self.all = false;
                    if let Some(pos) = found { self.cursor = pos + self.query_len; self.status = b"Match found"; }
                    else { self.status = b"No match"; }
                } else {
                    let mut output = [0;4096];
                    let Some((len, count)) = text::replace_all(&self.body[..self.body_len], &self.query[..self.query_len],
                        &self.replacement[..self.replacement_len], &mut output) else { self.status = b"Result exceeds file limit"; return; };
                    self.mode = self.search_return;
                    if count == 0 { self.status = b"No match"; return; }
                    self.body[..len].copy_from_slice(&output[..len]); self.body_len = len;
                    self.cursor = 0; self.all = false; self.autosave(); self.status = b"Matches replaced";
                }
            }
            _ => {
                let (field, len) = if self.mode == Mode::Replace && self.replace_focus {
                    (&mut self.replacement, &mut self.replacement_len)
                } else { (&mut self.query, &mut self.query_len) };
                if key == 8 { *len = len.saturating_sub(1); }
                else if (32..=126).contains(&key) && *len < field.len() { field[*len] = key; *len += 1; }
            }
        }
    }
    fn names(&self) -> impl Iterator<Item = &[u8]> {
        self.names[..self.len].split(|&b| b == b'\n').filter(|n| !n.is_empty())
    }
    fn selected_name(&self) -> Option<Name> {
        let raw = self.names().nth(self.selected)?;
        let raw = raw.strip_suffix(b"/").unwrap_or(raw);
        if self.location() == Location::Data { self.dirs[self.tab].join(raw) } else { Name::from_path(raw) }
    }
    fn go(&mut self, loc: Location) {
        self.filter_len = 0;
        self.tabs[self.tab] = loc; self.dirs[self.tab] = Name::EMPTY;
        self.mode = Mode::List; self.status = b""; self.refresh();
    }
    fn go_parent(&mut self) {
        let dir = self.dirs[self.tab];
        if !dir.empty() { self.filter_len = 0; self.dirs[self.tab] = dir.parent().unwrap_or(Name::EMPTY); self.refresh(); }
    }
    fn breadcrumb(&mut self, x: u16) {
        if self.location() != Location::Data { return; }
        let dir = self.dirs[self.tab];
        if dir.empty() { return; }
        let char_index = usize::from(x.saturating_sub(10) / 8);
        let n = char_index.saturating_sub(6).min(dir.bytes().len());
        let prefix = if char_index <= 5 { None } else {
            let end = dir.bytes()[n..].iter().position(|&b| b == b'/').map_or(dir.bytes().len(), |p| n + p);
            Name::from_path(&dir.bytes()[..end])
        };
        self.dirs[self.tab] = prefix.unwrap_or(Name::EMPTY); self.refresh();
    }
    fn selected_is_dir(&self) -> bool { self.names().nth(self.selected).is_some_and(|n| n.ends_with(b"/")) }
    fn add_undo(&mut self, item: Undo) {
        if self.undo_len == self.undo.len() { self.undo.copy_within(1.., 0); self.undo_len -= 1; }
        self.undo[self.undo_len] = item; self.undo_len += 1;
    }
    fn undo(&mut self) {
        if self.undo_len == 0 { self.status = b"Nothing to undo"; return; }
        let result = match self.undo[self.undo_len-1] {
            Undo::Rename(old, new) => disk::move_file(new, old),
            Undo::RenameDir(old, new) => disk::move_directory(new, old),
            Undo::Restore(i) => disk::restore(i),
            Undo::Trash(name) => disk::trash(name).map(|_| ()),
            Undo::Created(name) => disk::trash(name).map(|_| ()),
            Undo::None => Ok(()),
        };
        match result {
            Ok(()) => { self.undo_len -= 1; self.status = b"Undone"; self.refresh(); }
            Err(e) => self.status = e,
        }
    }
    fn field_mode(&mut self, mode: Mode) {
        self.field.fill(0); self.field_len = 0;
        if mode == Mode::Rename {
            if let Some(name) = self.selected_name() {
                if name.reserved() { self.status = b"System files are protected here"; return; }
                self.is_dir = self.selected_is_dir();
                let leaf = name.bytes().rsplit(|&b| b == b'/').next().unwrap();
                self.field[..leaf.len()].copy_from_slice(leaf); self.field_len = leaf.len();
            } else { return; }
        }
        self.mode = mode; self.status = b"";
    }
    fn apply_field(&mut self) {
        if self.mode == Mode::ZipName { self.create_archive(); return; }
        let field = &self.field[..self.field_len];
        if self.mode == Mode::Bulk {
            if field.is_empty() { self.status = b"Enter a prefix"; return; }
            let mut old = [Name::EMPTY; 12]; let mut new = old; let mut count = 0;
            let names = self.names;
            for (i, raw) in names[..self.len].split(|&b| b == b'\n').filter(|n| !n.is_empty()).enumerate() {
                if (self.marked == 0 && i == self.selected) || (i < 16 && self.marked & (1 << i) != 0) {
                    let Some(name) = self.dirs[self.tab].join(raw).filter(|n| !n.reserved()) else { self.status = b"Select files only"; return; };
                    let Some(dest) = name.prefixed(field) else { self.status = b"A resulting name is invalid or too long"; return; };
                    if !matches!(disk::exists(dest), Ok(false)) { self.status = b"A destination already exists"; return; }
                    if count == old.len() { self.status = b"Too many selected files"; return; }
                    old[count] = name; new[count] = dest; count += 1;
                }
            }
            if count == 0 { self.status = b"Select files first"; return; }
            for i in 0..count {
                match disk::move_file(old[i], new[i]) {
                    Ok(()) => self.add_undo(Undo::Rename(old[i], new[i])),
                    Err(e) => { self.status = e; self.mode = Mode::List; self.refresh(); return; }
                }
            }
            self.mode = Mode::List; self.status = b"Renamed selected files"; self.refresh(); return;
        }
        let parent = if self.mode == Mode::Rename {
            self.selected_name().and_then(Name::parent).unwrap_or(Name::EMPTY)
        } else { self.dirs[self.tab] };
        let Some(name) = parent.join(field).filter(|n| !n.reserved()) else { self.status = b"Invalid file name"; return; };
        if self.mode == Mode::Rename {
            let Some(old) = self.selected_name() else { return; };
            let result = if self.is_dir { disk::move_directory(old, name) } else { disk::move_file(old, name) };
            match result {
                Ok(()) => {
                    self.add_undo(if self.is_dir { Undo::RenameDir(old, name) } else { Undo::Rename(old, name) });
                    self.mode = Mode::List; self.status = b"Renamed"; self.refresh();
                }
                Err(e) => self.status = e,
            }
        } else if !matches!(disk::exists(name), Ok(false)) { self.status = b"File already exists"; }
        else if self.mode == Mode::NewDir {
            let (path, n) = name.path();
            self.status = if user::mkdir(&path[..n]).is_ok() { b"Folder created" } else { b"Cannot create folder" };
            self.mode = Mode::List; self.refresh();
        }
        else { self.begin_edit(name); }
    }
    fn begin_edit(&mut self, name: Name) {
        if user::read(b"data/zi-recovery", &mut self.body).is_ok() { self.mode = Mode::Recover; return; }
        self.current = name; self.body_len = 0; self.cursor = 0; self.all = false;
        self.dirty = false; self.mode = Mode::Edit; self.status = b"";
    }
    fn open(&mut self) {
        let Some(raw) = self.names().nth(self.selected) else { return; };
        if self.location() == Location::Root && raw == b"data/" { self.go(Location::Data); return; }
        if self.location() == Location::Data && raw.ends_with(b"/") {
            if let Some(dir) = self.dirs[self.tab].join(&raw[..raw.len()-1]) {
                self.filter_len = 0; self.dirs[self.tab] = dir; self.status = b""; self.refresh();
            }
            return;
        }
        let Some(name) = self.selected_name() else { return; };
        let (path, n) = match self.location() {
            Location::Data => name.path(),
            Location::Trash => match disk::trash_slot(name) { Ok(i) => Trash::slot(i).path(), Err(e) => { self.status = e; return; } },
            Location::Root => { let mut p = [0; 37]; p[..name.bytes().len()].copy_from_slice(name.bytes()); (p, name.bytes().len()) },
        };
        if name.bytes().ends_with(b".png") || name.bytes().ends_with(b".PNG") {
            if self.location() == Location::Data { self.remember(name); }
            open_image(&path[..n]); return;
        }
        if name.bytes().ends_with(b".zip") || name.bytes().ends_with(b".ZIP") {
            if let Ok(len) = user::read(&path[..n], &mut self.body) {
                if let Some(count) = archive::count(&self.body[..len]) {
                    self.current = name; self.body_len = len; self.archive_count = count;
                    self.archive_selected = 0; self.archive_first = 0; self.mode = Mode::Archive; self.status = b"";
                    if self.location() == Location::Data { self.remember(name); }
                    return;
                }
            }
            self.status = b"Unsupported or damaged ZIP"; return;
        }
        let editable = self.location() == Location::Data && !name.reserved();
        if editable && user::read(b"data/zi-recovery", &mut self.body).is_ok() { self.mode = Mode::Recover; return; }
        match user::read(&path[..n], &mut self.body) {
            Ok(len) if self.body[..len].iter().all(|&b| b == b'\n' || (32..=126).contains(&b)) => {
                self.current = name; self.body_len = len; self.cursor = len; self.all = false; self.dirty = false;
                self.mode = if editable { Mode::Edit } else { Mode::View }; self.status = b"";
                if self.location() == Location::Data { self.remember(name); }
            }
            _ => self.status = b"This file cannot be displayed as text",
        }
    }
    fn autosave(&mut self) {
        self.dirty = true;
        let name = self.current.bytes();
        let n = 1 + name.len() + self.body_len;
        if n > 4096 { self.status = b"Recovery limit reached. Save your file."; return; }
        let mut data = [0; 4096]; data[0] = name.len() as u8;
        data[1..1+name.len()].copy_from_slice(name);
        data[1+name.len()..n].copy_from_slice(&self.body[..self.body_len]);
        self.status = if user::save(b"data/zi-recovery", &data[..n]).is_ok() { b"" } else { b"Recovery unavailable. Save your file." };
    }
    fn save(&mut self) {
        let (path, n) = self.current.path();
        if user::save(&path[..n], &self.body[..self.body_len]).is_err() { self.status = b"Save failed. Check free slots."; return; }
        let _ = user::remove(b"data/zi-recovery");
        self.dirty = false; self.mode = Mode::List; self.status = b"Saved"; self.refresh();
        self.remember(self.current);
    }
    fn insert(&mut self, b: u8) {
        if b != b'\n' && !(32..=126).contains(&b) { return; }
        if self.all { self.body_len = 0; self.cursor = 0; self.all = false; }
        if self.body_len == self.body.len() { self.status = b"File is full"; return; }
        self.body.copy_within(self.cursor..self.body_len, self.cursor + 1);
        self.body[self.cursor] = b; self.cursor += 1; self.body_len += 1; self.autosave();
    }
    fn copy_path(&mut self) {
        let Some(name) = self.selected_name() else { return; };
        let name = if self.location() == Location::Trash {
            match disk::trash_slot(name) { Ok(i) => Trash::slot(i), Err(e) => { self.status = e; return; } }
        } else { name };
        let mut path = [0; 38]; path[0] = b'/';
        let prefix = if self.location() != Location::Root { path[1..6].copy_from_slice(b"data/"); 6 } else { 1 };
        path[prefix..prefix+name.bytes().len()].copy_from_slice(name.bytes());
        copy_text(&path[..prefix+name.bytes().len()]); self.status = b"Path copied";
    }
    fn delete(&mut self) {
        if self.location() == Location::Root { return; }
        let Some(name) = self.selected_name() else { return; };
        if name.reserved() { self.status = b"System files are protected here"; return; }
        self.is_dir = self.selected_is_dir();
        self.current = name; self.mode = Mode::Delete;
    }
    fn confirm_delete(&mut self) {
        let result = if self.is_dir && self.location() == Location::Data {
            let (path, n) = self.current.path();
            user::remove(&path[..n]).map(|_| ()).map_err(|_| b"Only empty folders can be deleted" as zi_apps::file_store::Failure)
        } else if self.location() == Location::Trash {
            disk::trash_slot(self.current).and_then(disk::purge).map(|_| ())
        } else { disk::trash(self.current).map(|i| self.add_undo(Undo::Restore(i))) };
        self.status = match result {
            Ok(()) => if self.location() == Location::Trash || self.is_dir { b"Deleted permanently" } else { b"Moved to Trash" },
            Err(e) => e,
        };
        self.mode = Mode::List; self.refresh();
    }
    fn restore(&mut self) {
        let Some(name) = self.selected_name() else { return; };
        match disk::trash_slot(name).and_then(disk::restore) {
            Ok(()) => { self.add_undo(Undo::Trash(name)); self.status = b"Restored"; self.refresh(); }
            Err(e) => self.status = e,
        }
    }
    fn copy_selection(&mut self, cut: bool) {
        if self.location() != Location::Data { return; }
        self.copied_len = 0;
        let names = self.names; let mut copied = [Name::EMPTY; 12]; let mut count = 0;
        for (i, raw) in names[..self.len].split(|&b| b == b'\n').filter(|n| !n.is_empty()).enumerate() {
            if (self.marked == 0 && i == self.selected) || (i < 16 && self.marked & (1 << i) != 0) {
                let Some(name) = self.dirs[self.tab].join(raw).filter(|n| !n.reserved()) else {
                    self.status = b"Select files only"; return;
                };
                if count == copied.len() { self.status = b"Too many selected files"; return; }
                copied[count] = name; count += 1;
            }
        }
        if count == 0 { self.status = b"Select files first"; return; }
        self.copied = copied; self.copied_len = count; self.cut = cut;
        self.status = if cut { b"Files ready to move" } else { b"Files copied. Open a folder and paste." };
    }
    fn start_transfer(&mut self, dir: Name) {
        if self.copied_len == 0 { self.status = b"No files to paste"; return; }
        let mut destination = [Name::EMPTY; 12];
        for i in 0..self.copied_len {
            let source = self.copied[i]; let leaf = source.bytes().rsplit(|&b| b == b'/').next().unwrap();
            let Some(mut name) = dir.join(leaf) else { self.status = b"Destination name is too long"; return; };
            if name.bytes().eq_ignore_ascii_case(source.bytes()) {
                if self.cut { self.status = b"Choose another folder"; return; }
                let Some(copy) = source.prefixed(b"copy-") else { self.status = b"Copy name is too long"; return; };
                name = copy;
            }
            if !matches!(disk::exists(name), Ok(false)) || destination[..i].iter().any(|n| n.bytes().eq_ignore_ascii_case(name.bytes())) {
                self.status = b"A destination already exists"; return;
            }
            destination[i] = name;
        }
        self.transfer = Some(Transfer { source: self.copied, destination, total: self.copied_len, done: 0, cut: self.cut, paused: false });
        self.mode = Mode::Transfer; self.status = b"";
    }
    fn transfer_step(&mut self) {
        let Some(mut transfer) = self.transfer.take() else { self.mode = Mode::List; return; };
        if transfer.paused { self.transfer = Some(transfer); return; }
        let i = transfer.done; let src = transfer.source[i]; let dst = transfer.destination[i];
        let result = if transfer.cut { disk::move_file(src, dst) } else { disk::copy_file(src, dst) };
        match result {
            Ok(()) => {
                self.add_undo(if transfer.cut { Undo::Rename(src, dst) } else { Undo::Created(dst) });
                transfer.done += 1;
                if transfer.done < transfer.total { self.transfer = Some(transfer); return; }
                self.status = if transfer.cut { b"Files moved" } else { b"Files copied" };
            }
            Err(e) => self.status = e,
        }
        if transfer.cut { self.copied_len = 0; }
        self.mode = Mode::List; self.refresh();
    }
    fn cancel_transfer(&mut self) {
        if self.transfer.take().is_some_and(|t| t.cut && t.done != 0) { self.copied_len = 0; }
        self.mode = Mode::List; self.status = b"Transfer cancelled. Completed files were kept."; self.refresh();
    }
    fn zip_name(&mut self) {
        self.field.fill(0); self.field_len = 0;
        if self.marked == 0 {
            if let Some(name) = self.selected_name() {
                let leaf = name.bytes().rsplit(|&b| b == b'/').next().unwrap();
                if leaf.len() + 4 <= self.field.len() {
                    let n = leaf.len(); self.field[..n].copy_from_slice(leaf);
                    self.field[n..n+4].copy_from_slice(b".zip"); self.field_len = n + 4;
                }
            }
        }
        if self.field_len == 0 { self.field[..11].copy_from_slice(b"archive.zip"); self.field_len = 11; }
        self.mode = Mode::ZipName; self.status = b"";
    }
    fn create_archive(&mut self) {
        let Some(dest) = self.dirs[self.tab].join(&self.field[..self.field_len]).filter(|n| !n.reserved()) else {
            self.status = b"Invalid archive name"; return;
        };
        if !matches!(disk::exists(dest), Ok(false)) { self.status = b"Archive already exists"; return; }
        let mut output = [0; 4096]; let mut input = [0; 4096];
        let mut writer = archive::Writer::new(&mut output); let mut count = 0;
        let names = self.names;
        for (i, raw) in names[..self.len].split(|&b| b == b'\n').filter(|n| !n.is_empty()).enumerate() {
            if (self.marked == 0 && i == self.selected) || (i < 16 && self.marked & (1 << i) != 0) {
                let Some(leaf) = Name::new(raw).filter(|n| !n.reserved()) else { self.status = b"Select files only"; return; };
                let Some(source) = self.dirs[self.tab].join(raw) else { self.status = b"Invalid source"; return; };
                let (path, n) = source.path();
                let Ok(len) = user::read(&path[..n], &mut input) else { self.status = b"Cannot read source"; return; };
                if writer.add(leaf, &input[..len]).is_none() { self.status = b"ZIP exceeds 4096 bytes"; return; }
                count += 1;
            }
        }
        if count == 0 { self.status = b"Select files first"; return; }
        let Some(len) = writer.finish() else { self.status = b"Cannot finish ZIP"; return; };
        let (path, n) = dest.path();
        if user::save(&path[..n], &output[..len]).is_err() { self.status = b"Cannot save ZIP"; return; }
        self.mode = Mode::List; self.status = b"ZIP created"; self.refresh();
    }
    fn extract_archive(&mut self, all: bool) {
        let dir = if self.location() == Location::Data { self.dirs[self.tab] } else { Name::EMPTY };
        let range = if all { 0..self.archive_count } else { self.archive_selected..self.archive_selected.saturating_add(1).min(self.archive_count) };
        let mut data = [0; 4096]; let mut done = 0; let mut skipped = 0;
        for i in range {
            let result = (|| {
                let entry = archive::entry(&self.body[..self.body_len], i)?;
                let leaf = entry.name.rsplit(|&b| b == b'/').next()?;
                let dest = dir.join(leaf).filter(|n| !n.reserved())?;
                if !matches!(disk::exists(dest), Ok(false)) { return None; }
                let len = entry.extract(&mut data)?;
                let (path, n) = dest.path(); user::save(&path[..n], &data[..len]).ok()?;
                Some(())
            })();
            if result.is_some() { done += 1; } else { skipped += 1; }
        }
        self.status = match (done, skipped) {
            (0, _) => b"Nothing extracted. Check size or existing files.",
            (_, 0) => b"Extracted here",
            _ => b"Extracted some files. Others were skipped.",
        };
    }
    fn menu_action(&mut self, index: usize) {
        self.mode = Mode::List;
        match (self.location(), index) {
            (_, 0) => self.open(),
            (Location::Data, 1) => self.field_mode(Mode::Rename),
            (Location::Data, 2) | (Location::Root, 1) => self.copy_path(),
            (Location::Data, 3) | (Location::Trash, 2) => self.delete(),
            (Location::Trash, 1) => self.restore(),
            (Location::Data, 4) => self.zip_name(),
            (Location::Data, 5) => self.copy_selection(false),
            (Location::Data, 6) => self.copy_selection(true),
            (Location::Data, 7) => self.start_transfer(self.dirs[self.tab]),
            (Location::Data, 8) | (Location::Root, 2) => self.open_terminal(),
            (Location::Data, 9) | (Location::Root, 3) | (Location::Trash, 3) => self.show_properties(),
            _ => {}
        }
    }
    fn menu_labels(&self) -> &'static [&'static [u8]] {
        match self.location() {
            Location::Data => &[b"Open", b"Rename", b"Copy path", b"Move to Trash", b"Compress to ZIP",
                b"Copy files", b"Cut files", b"Paste files", b"Open terminal here", b"Properties"],
            Location::Root => &[b"Open", b"Copy path", b"Open terminal here", b"Properties"],
            Location::Trash => &[b"View", b"Restore", b"Delete permanently", b"Properties"],
        }
    }
    fn key(&mut self, key: u8) {
        match self.mode {
            Mode::List => match key {
                0x80 if self.selected > 0 => { self.selected -= 1; self.first = self.first.min(self.selected); }
                0x81 if self.selected + 1 < self.names().count() => { self.selected += 1; if self.selected >= self.first + 8 { self.first += 1; } }
                b'\n' => self.open(),
                b'n' | b'N' if self.location() == Location::Data => self.field_mode(Mode::New),
                b'f' | b'F' if self.location() == Location::Data => self.field_mode(Mode::NewDir),
                8 if self.location() == Location::Data => self.go_parent(),
                b'r' | b'R' if self.location() == Location::Data => self.field_mode(Mode::Rename),
                b'b' | b'B' if self.location() == Location::Data => self.field_mode(Mode::Bulk),
                b'z' | b'Z' if self.location() == Location::Data => self.zip_name(),
                b'u' | b'U' => self.undo(),
                b'h' | b'H' => { self.hidden = !self.hidden; self.refresh(); }
                b't' | b'T' => self.go(Location::Trash),
                b'v' | b'V' => self.show_places(false),
                b'k' | b'K' => self.show_places(true),
                b'a' | b'A' => { self.show_places(true); self.bookmark_folder(); }
                b'i' | b'I' => self.show_storage(),
                b'p' | b'P' => self.show_properties(),
                b'/' => self.start_filter(),
                b's' | b'S' => {
                    self.sort = (self.sort + 1) % 3;
                    self.status = match self.sort { 1 => b"Sorted by name", 2 => b"Sorted by type", _ => b"Storage order" };
                    self.refresh();
                }
                27 if self.filter_len != 0 => { self.filter_len = 0; self.status = b"Filter cleared"; self.refresh(); }
                b'e' | b'E' => self.open_terminal(),
                b' ' if self.location() == Location::Data && self.selected < 16 => self.marked ^= 1 << self.selected,
                shortcut::SELECT_ALL if self.location() == Location::Data => self.marked = (1u16 << self.names().count().min(12)) - 1,
                shortcut::COPY => self.copy_selection(false),
                shortcut::CUT => self.copy_selection(true),
                shortcut::PASTE if self.location() == Location::Data => self.start_transfer(self.dirs[self.tab]),
                0x84 if self.location() != Location::Root => self.delete(),
                b'+' if self.tab_count < 4 => {
                    self.tabs[self.tab_count] = self.location(); self.dirs[self.tab_count] = self.dirs[self.tab];
                    self.tab = self.tab_count; self.tab_count += 1; self.refresh();
                }
                b'[' if self.tab > 0 => { self.tab -= 1; self.refresh(); }
                b']' if self.tab + 1 < self.tab_count => { self.tab += 1; self.refresh(); }
                _ => {}
            },
            Mode::New | Mode::NewDir | Mode::Rename | Mode::Bulk | Mode::ZipName => match key {
                27 => { self.mode = Mode::List; self.status = b""; }
                8 if self.field_len > 0 => self.field_len -= 1,
                b'\n' if self.field_len > 0 => self.apply_field(),
                b if (b.is_ascii_alphanumeric() || b".-_".contains(&b)) && self.field_len < 32 => {
                    self.field[self.field_len] = b; self.field_len += 1;
                }
                _ => {}
            },
            Mode::Filter => match key {
                27 => { self.mode = Mode::List; self.status = b""; }
                b'\n' => self.apply_filter(),
                8 => self.field_len = self.field_len.saturating_sub(1),
                b if (32..=126).contains(&b) && self.field_len < self.field.len() => {
                    self.field[self.field_len] = b; self.field_len += 1;
                }
                _ => {}
            },
            Mode::Find | Mode::Replace => self.search_key(key),
            Mode::Properties => if key == 27 || key == b'\n' { self.mode = Mode::List; },
            Mode::Edit | Mode::View => match key {
                27 => { self.mode = Mode::List; self.refresh(); }
                19 if self.mode == Mode::Edit => self.save(),
                6 => self.start_search(false),
                18 if self.mode == Mode::Edit => self.start_search(true),
                shortcut::SELECT_ALL => self.all = true,
                shortcut::COPY | shortcut::CUT if self.all => {
                    copy_text(&self.body[..self.body_len]);
                    if key == shortcut::CUT && self.mode == Mode::Edit && self.body_len <= 1024 {
                        self.body_len = 0; self.cursor = 0; self.all = false; self.autosave();
                    } else if self.body_len > 1024 { self.status = b"Clipboard limited to 1024 bytes"; }
                }
                0x82 => { self.cursor = self.cursor.saturating_sub(1); self.all = false; }
                0x83 => { self.cursor = (self.cursor + 1).min(self.body_len); self.all = false; }
                8 | 0x84 if self.mode == Mode::Edit => {
                    if self.all { self.body_len = 0; self.cursor = 0; self.all = false; self.autosave(); }
                    else if (key == 8 && self.cursor > 0) || (key == 0x84 && self.cursor < self.body_len) {
                        if key == 8 { self.cursor -= 1; }
                        self.body.copy_within(self.cursor+1..self.body_len, self.cursor); self.body_len -= 1; self.autosave();
                    }
                }
                b if self.mode == Mode::Edit => self.insert(b),
                _ => {}
            },
            Mode::Menu => match key {
                27 => self.mode = Mode::List,
                b'1'..=b'9' => self.menu_action((key - b'1') as usize),
                _ => {}
            },
            Mode::Archive => match key {
                27 => { self.mode = Mode::List; self.refresh(); }
                0x80 if self.archive_selected > 0 => {
                    self.archive_selected -= 1; self.archive_first = self.archive_first.min(self.archive_selected);
                }
                0x81 if self.archive_selected + 1 < self.archive_count => {
                    self.archive_selected += 1;
                    if self.archive_selected >= self.archive_first + 8 { self.archive_first += 1; }
                }
                b'\n' => self.extract_archive(false),
                b'a' | b'A' => self.extract_archive(true),
                _ => {}
            },
            Mode::Transfer => match key {
                27 => self.cancel_transfer(),
                b' ' => if let Some(t) = &mut self.transfer { t.paused = !t.paused; },
                _ => {}
            },
            Mode::Delete => match key { b'\n' => self.confirm_delete(), 27 => self.mode = Mode::List, _ => {} },
            Mode::Recover => match key {
                27 => self.mode = Mode::List,
                b'd' | b'D' => { let _ = user::remove(b"data/zi-recovery"); self.mode = Mode::List; self.status = b"Recovery discarded"; }
                b'\n' | b'r' | b'R' => self.restore_recovery(),
                _ => {}
            },
            Mode::Places => match key {
                27 => { self.mode = Mode::List; self.status = b""; }
                b'1' | b'2' => { self.bookmarks = key == b'2'; self.place_selected = 0; self.status = b""; }
                0x80 if self.place_selected > 0 => self.place_selected -= 1,
                0x81 if self.place_list().get(self.place_selected + 1).is_some_and(|n| !n.empty()) => self.place_selected += 1,
                b'\n' => self.open_place(),
                b'a' | b'A' => self.bookmark_folder(),
                b'd' | b'D' => self.remove_place(),
                b'i' | b'I' => self.show_storage(),
                _ => {}
            },
            Mode::Storage => match key {
                27 => { self.mode = Mode::List; self.status = b""; }
                0x80 if self.usage_first > 0 => self.usage_first -= 1,
                0x81 if self.usage_first + 8 < self.usage_len => self.usage_first += 1,
                _ => {}
            },
        }
    }
    fn restore_recovery(&mut self) {
        let mut data = [0; 4096];
        let Ok(n) = user::read(b"data/zi-recovery", &mut data) else { self.status = b"Recovery unavailable"; return; };
        let len = usize::from(data[0]);
        if len == 0 || len > 32 || n < len+1 { self.status = b"Recovery is damaged"; return; }
        let Some(name) = Name::from_path(&data[1..1+len]).filter(|n| !n.reserved()) else { self.status = b"Recovery is damaged"; return; };
        self.current = name; self.body_len = n - len - 1;
        self.body[..self.body_len].copy_from_slice(&data[1+len..n]);
        self.cursor = self.body_len; self.all = false; self.dirty = true; self.mode = Mode::Edit; self.status = b"Recovered draft";
    }

    fn cursor_position(&self) -> (usize, usize) {
        let (mut row, mut col) = (0, 0);
        for &b in &self.body[..self.cursor.min(self.body_len)] {
            if b == b'\n' { row += 1; col = 0; }
            else { col += 1; if col == 39 { row += 1; col = 0; } }
        }
        (row, col)
    }
    fn draw(&self) {
        let mut c = Canvas::new();
        match self.mode {
            Mode::List | Mode::Menu => {
                for i in 0..self.tab_count {
                    let x = 8 + i as u16 * 66;
                    c.bevel(x, 5, 63, 25, i == self.tab);
                    c.text(x + 5, 10, BLACK, Self::label(self.tabs[i]));
                }
                if self.tab_count < 4 { c.button(8 + self.tab_count as u16 * 66, 5, 32, b"+"); }
                c.bevel(8, 36, 326, 170, true);
                for (i, name) in self.names().enumerate().skip(self.first).take(8) {
                    let y = 39 + (i - self.first) as u16 * 20;
                    let marked = i < 16 && self.marked & (1 << i) != 0;
                    if i == self.selected || marked { c.fill(11, y, 320, 20, SELECT); }
                    let x = if self.marked != 0 { 41 } else { 17 };
                    if self.marked != 0 { c.text(16, y + 2, WHITE, if marked { b"[x]" } else { b"[ ]" }); }
                    c.text(x, y + 2, if i == self.selected || marked { WHITE } else { BLACK }, name);
                }
                match self.location() {
                    Location::Data => {
                        for (x, label) in [(8,b"Open" as &[u8]),(90,b"New"),(172,b"Trash"),(254,b"Undo")] { c.button(x, 212, 76, label); }
                    }
                    Location::Root => { c.button(8, 212, 76, b"Open"); c.button(254, 212, 76, b"Undo"); }
                    Location::Trash => {
                        for (x, label) in [(8,b"View" as &[u8]),(90,b"Restore"),(172,b"Delete"),(254,b"Undo")] { c.button(x, 212, 76, label); }
                    }
                }
                for (x, label) in [(8,b"Root" as &[u8]),(89,b"Data"),(170,b"Trash"),(251,b"Hidden")] {
                    c.bevel(x, 245, 76, 25, x == 251 && self.hidden);
                    c.text(x + 7, 250, BLACK, label);
                }
                let mut crumb = [0; 38];
                let n = match self.location() {
                    Location::Root => { crumb[0] = b'/'; 1 }
                    Location::Trash => { crumb[..6].copy_from_slice(b"/Trash"); 6 }
                    Location::Data => {
                        crumb[..5].copy_from_slice(b"/data"); let dir = self.dirs[self.tab].bytes();
                        if dir.is_empty() { 5 } else { crumb[5] = b'/'; crumb[6..6+dir.len()].copy_from_slice(dir); 6+dir.len() }
                    }
                };
                c.text(10, 276, MUTED, &crumb[..n.min(19)]);
                if self.location() != Location::Trash { c.button(165, 270, 76, b"Terminal"); }
                c.button(245, 270, 82, b"Places");
                if self.mode == Mode::Menu {
                    let labels = self.menu_labels();
                    c.bevel(95, self.menu_y, 235, 4 + labels.len() as u16 * 22, false);
                    for (i, label) in labels.iter().enumerate() { c.text(105, self.menu_y + 3 + i as u16 * 22, BLACK, label); }
                }
            }
            Mode::New | Mode::NewDir | Mode::Rename | Mode::Bulk | Mode::ZipName | Mode::Filter => {
                c.text(10, 10, BLACK, match self.mode {
                    Mode::New => b"New file name", Mode::NewDir => b"New folder name",
                    Mode::Rename => if self.is_dir { b"Rename folder" } else { b"Rename file" },
                    Mode::Filter => b"Filter names (empty clears)",
                    Mode::ZipName => b"Create ZIP archive", _ => b"Add prefix to selected files",
                });
                c.bevel(10, 34, 320, 26, true); c.text(16, 39, BLACK, &self.field[..self.field_len]);
                c.button(10, 68, 88, b"Apply"); c.button(104, 68, 88, b"Cancel");
                if self.mode == Mode::New { c.button(198, 68, 120, b"Folder"); }
                if self.mode == Mode::NewDir { c.button(198, 68, 120, b"File"); }
            }
            Mode::Archive => {
                c.text(10, 5, BLACK, b"ZIP archive");
                c.bevel(8, 36, 326, 170, true);
                for i in self.archive_first..(self.archive_first + 8).min(self.archive_count) {
                    let y = 39 + (i - self.archive_first) as u16 * 20;
                    if i == self.archive_selected { c.fill(11, y, 320, 20, SELECT); }
                    let name = archive::entry(&self.body[..self.body_len], i).map_or(b"Unsupported entry".as_slice(), |e| e.name);
                    c.text(17, y + 2, if i == self.archive_selected { WHITE } else { BLACK }, &name[..name.len().min(39)]);
                }
                c.button(8, 212, 110, b"Extract here"); c.button(124, 212, 100, b"Extract all");
                c.button(230, 212, 96, b"Back");
            }
            Mode::Transfer => if let Some(t) = self.transfer {
                c.text(12, 12, BLACK, if t.cut { b"Moving files" } else { b"Copying files" });
                c.bevel(12, 42, 310, 24, true);
                let progress = (304 * t.done / t.total.max(1)) as u16;
                if progress != 0 { c.fill(15, 45, progress, 18, SELECT); }
                let mut a = [0; 10]; let mut b = [0; 10];
                let done = decimal(t.done as u32, &mut a); let total = decimal(t.total as u32, &mut b);
                c.text(12, 75, BLACK, done); c.text(12 + done.len() as u16 * 8, 75, BLACK, b" of");
                c.text(44 + done.len() as u16 * 8, 75, BLACK, total);
                c.button(12, 108, 88, if t.paused { b"Resume" } else { b"Pause" });
                c.button(108, 108, 88, b"Cancel");
            },
            Mode::Edit | Mode::View => {
                c.text(10, 4, BLACK, self.current.bytes());
                c.bevel(8, 25, 326, 166, true);
                let (cursor_row, cursor_col) = self.cursor_position();
                let first = cursor_row.saturating_sub(7);
                let (mut row, mut col, mut start) = (0usize, 0usize, 0usize);
                for i in 0..=self.body_len {
                    let end = i == self.body_len || self.body[i] == b'\n' || col == 39;
                    if end {
                        if row >= first && row < first + 8 {
                            let y = 29 + (row - first) as u16 * 17;
                            if self.all { c.fill(12, y, 316, 17, SELECT); }
                            c.text(14, y, if self.all { WHITE } else { BLACK }, &self.body[start..i]);
                        }
                        if i == self.body_len { break; }
                        if self.body[i] == b'\n' { start = i + 1; } else { start = i; }
                        row += 1; col = 0;
                    }
                    if i < self.body_len && self.body[i] != b'\n' { col += 1; }
                }
                if !self.all && cursor_row >= first && cursor_row < first + 8 {
                    c.fill(14 + cursor_col as u16 * 8, 44 + (cursor_row - first) as u16 * 17, 7, 2, BLACK);
                }
                if self.mode == Mode::Edit { c.button(8, 201, 88, b"Save"); }
                c.button(102, 201, 88, b"Back");
                if self.dirty { c.text(205, 206, MUTED, b"Modified"); }
                c.text(10, 232, MUTED, if self.mode == Mode::Edit { b"Ctrl+F Find   Ctrl+R Replace" } else { b"Ctrl+F Find" });
            }
            Mode::Find | Mode::Replace => {
                c.text(10, 10, BLACK, if self.mode == Mode::Find { b"Find text" } else { b"Replace all matches" });
                c.bevel(10, 34, 310, 26, !self.replace_focus);
                c.text(16, 39, BLACK, &self.query[..self.query_len]);
                if self.mode == Mode::Replace {
                    c.text(10, 66, MUTED, b"Replace with (Tab switches fields)");
                    c.bevel(10, 86, 310, 26, self.replace_focus);
                    c.text(16, 91, BLACK, &self.replacement[..self.replacement_len]);
                }
                c.button(10, 122, 96, if self.mode == Mode::Find { b"Find next" } else { b"Replace" });
                c.button(112, 122, 96, b"Cancel");
            }
            Mode::Properties => {
                c.text(10, 10, BLACK, b"File properties");
                c.text(10, 36, BLACK, self.current.bytes());
                c.text(10, 62, MUTED, if self.is_dir { b"Type: Folder" } else { b"Type: File" });
                if let Some(mode) = self.property_mode {
                    let digits = [b'0'+((mode>>6)&7) as u8, b'0'+((mode>>3)&7) as u8, b'0'+(mode&7) as u8];
                    c.text(10, 88, MUTED, b"Mode:"); c.text(58, 88, BLACK, &digits);
                } else { c.text(10, 88, MUTED, b"Mode unavailable"); }
                if let Some(size) = self.property_size {
                    let mut buf = [0;10]; c.text(10, 114, MUTED, b"Bytes:");
                    c.text(66, 114, BLACK, decimal(size as u32, &mut buf));
                }
                c.button(10, 146, 88, b"Back");
            }
            Mode::Delete => {
                c.text(10, 12, BLACK, if self.is_dir { b"Delete empty folder permanently?" }
                    else if self.location() == Location::Trash { b"Delete permanently?" } else { b"Move to Trash?" });
                c.text(10, 34, BLACK, self.current.bytes());
                c.button(10, 62, 88, b"Confirm"); c.button(104, 62, 88, b"Cancel");
            }
            Mode::Recover => {
                c.text(10, 12, BLACK, b"An unsaved document was recovered.");
                c.button(10, 44, 96, b"Restore"); c.button(112, 44, 96, b"Discard");
            }
            Mode::Places => {
                c.bevel(8, 5, 100, 25, !self.bookmarks); c.text(16, 10, BLACK, b"Recent files");
                c.bevel(114, 5, 108, 25, self.bookmarks); c.text(122, 10, BLACK, b"Bookmarks");
                c.bevel(8, 36, 326, 170, true);
                for (i, name) in self.place_list().iter().filter(|n| !n.empty()).enumerate() {
                    let y = 39 + i as u16 * 20;
                    if i == self.place_selected { c.fill(11, y, 320, 20, SELECT); }
                    c.text(17, y + 2, if i == self.place_selected { WHITE } else { BLACK }, name.bytes());
                }
                if self.place_list().iter().all(|n| n.empty()) { c.text(17, 45, MUTED, b"No entries yet"); }
                c.button(8, 212, 76, b"Open"); c.button(90, 212, 76, b"Remove");
                c.button(172, 212, 154, b"Bookmark folder"); c.button(8, 245, 76, b"Back");
                c.button(90, 245, 94, b"Storage");
            }
            Mode::Storage => {
                c.text(10, 5, BLACK, b"Data storage");
                let mut a = [0; 10]; let mut b = [0; 10]; let mut d = [0; 10];
                let slots = decimal(self.usage_len as u32, &mut a);
                let bytes = decimal(self.usage[..self.usage_len].iter().map(|u| u.size as u32).sum(), &mut b);
                c.text(10, 24, MUTED, slots); c.text(10 + slots.len() as u16 * 8, 24, MUTED, b"/12 slots, ");
                let x = 10 + (slots.len() as u16 + 11) * 8;
                c.text(x, 24, MUTED, bytes); c.text(x + bytes.len() as u16 * 8, 24, MUTED, b" bytes used");
                c.bevel(8, 44, 326, 168, true);
                for (i, item) in self.usage[..self.usage_len].iter().enumerate().skip(self.usage_first).take(8) {
                    let y = 47 + (i - self.usage_first) as u16 * 20;
                    let name = item.name.bytes();
                    c.text(17, y, BLACK, &name[..name.len().min(27)]);
                    if item.directory { c.text(248, y, MUTED, b"Folder"); }
                    else {
                        let size = decimal(item.size as u32, &mut d);
                        c.text(248, y, MUTED, size);
                    }
                }
                c.button(8, 220, 76, b"Back");
            }
        }
        c.text(10, 294, RED, self.status);
        c.present();
    }
    fn right_click(&mut self, x: u16, y: u16) {
        if self.mode != Mode::List || !(39..199).contains(&y) { return; }
        let i = self.first + usize::from((y - 39) / 20);
        if i >= self.names().count() { return; }
        self.selected = i; self.menu_y = y.clamp(39, if self.location() == Location::Data { 70 } else { 105 }); self.mode = Mode::Menu;
        let _ = x;
    }
    fn drop_on(&mut self, x: u16, y: u16) {
        if self.mode != Mode::List { return; }
        let trash = (170..246).contains(&x) && (245..270).contains(&y);
        let data = (89..165).contains(&x) && (245..270).contains(&y);
        if trash && self.location() == Location::Data { self.delete(); }
        else if data && self.location() == Location::Trash { self.restore(); }
        else if self.location() == Location::Data {
            let target = if (5..30).contains(&y) {
                let tab = usize::from(x.saturating_sub(8) / 66);
                if tab < self.tab_count && self.tabs[tab] == Location::Data { Some(self.dirs[tab]) } else { None }
            } else if (39..199).contains(&y) {
                let i = self.first + usize::from((y - 39) / 20);
                self.names().nth(i).and_then(|n| n.strip_suffix(b"/")).and_then(|n| self.dirs[self.tab].join(n))
            } else { None };
            if let Some(dir) = target {
                self.copy_selection(true);
                if self.copied_len != 0 { self.start_transfer(dir); }
            }
        }
    }
    fn click(&mut self, x: u16, y: u16) {
        match self.mode {
            Mode::List if (5..30).contains(&y) => {
                let i = usize::from(x.saturating_sub(8) / 66);
                if i < self.tab_count { self.tab = i; self.refresh(); }
                else if self.tab_count < 4 && i == self.tab_count {
                    self.tabs[self.tab_count] = self.location(); self.dirs[self.tab_count] = self.dirs[self.tab];
                    self.tab = self.tab_count; self.tab_count += 1; self.refresh();
                }
            }
            Mode::List if (39..199).contains(&y) => {
                let i = self.first + usize::from((y - 39) / 20);
                if i < self.names().count() {
                    let now = user::ticks();
                    if self.last_click.is_some_and(|(j,t)| i == j && now.wrapping_sub(t) <= 8) { self.open(); }
                    else { self.selected = i; self.last_click = Some((i, now)); }
                }
            }
            Mode::List if (212..237).contains(&y) => {
                let button = x.saturating_sub(8) / 82;
                match (self.location(), button) {
                    (_, 0) => self.open(), (Location::Data, 1) => self.field_mode(Mode::New),
                    (Location::Data, 2) => self.delete(), (Location::Trash, 1) => self.restore(),
                    (Location::Trash, 2) => self.delete(), (_, 3) => self.undo(), _ => {}
                }
            }
            Mode::List if (245..270).contains(&y) => match x.saturating_sub(8) / 81 {
                0 => self.go(Location::Root), 1 => self.go(Location::Data), 2 => self.go(Location::Trash),
                3 => { self.hidden = !self.hidden; self.refresh(); }, _ => {}
            },
            Mode::List if (270..295).contains(&y) && x >= 245 => self.show_places(false),
            Mode::List if (270..295).contains(&y) && (165..241).contains(&x) => self.open_terminal(),
            Mode::List if (276..293).contains(&y) => self.breadcrumb(x),
            Mode::Menu => {
                if (95..330).contains(&x) && y >= self.menu_y + 2 {
                    let i = usize::from((y - self.menu_y - 2) / 22);
                    if i < self.menu_labels().len() { self.menu_action(i); return; }
                }
                self.mode = Mode::List;
            }
            Mode::New | Mode::NewDir | Mode::Rename | Mode::Bulk | Mode::ZipName if (68..93).contains(&y) => {
                if x < 100 { self.key(b'\n'); }
                else if x >= 198 && self.mode == Mode::New { self.mode = Mode::NewDir; }
                else if x >= 198 && self.mode == Mode::NewDir { self.mode = Mode::New; }
                else { self.key(27); }
            }
            Mode::Filter if (68..93).contains(&y) => {
                if x < 100 { self.apply_filter(); } else { self.key(27); }
            }
            Mode::Find | Mode::Replace if (34..60).contains(&y) => self.replace_focus = false,
            Mode::Replace if (86..112).contains(&y) => self.replace_focus = true,
            Mode::Find | Mode::Replace if (122..147).contains(&y) => {
                self.search_key(if x < 110 { b'\n' } else { 27 });
            }
            Mode::Properties if (146..171).contains(&y) => self.mode = Mode::List,
            Mode::Archive if (39..199).contains(&y) => {
                let i = self.archive_first + usize::from((y - 39) / 20);
                if i < self.archive_count { self.archive_selected = i; }
            }
            Mode::Archive if (212..237).contains(&y) => {
                if x < 120 { self.extract_archive(false); }
                else if x < 226 { self.extract_archive(true); }
                else { self.key(27); }
            }
            Mode::Transfer if (108..133).contains(&y) => {
                if x < 104 { self.key(b' '); } else { self.cancel_transfer(); }
            }
            Mode::Edit | Mode::View if (201..226).contains(&y) => {
                if self.mode == Mode::Edit && x < 100 { self.save(); } else { self.key(27); }
            }
            Mode::Delete if (62..87).contains(&y) => { if x < 100 { self.confirm_delete(); } else { self.mode = Mode::List; } }
            Mode::Recover if (44..69).contains(&y) => { if x < 110 { self.restore_recovery(); } else { self.key(b'd'); } }
            Mode::Places if (5..30).contains(&y) => { self.key(if x < 111 { b'1' } else { b'2' }); }
            Mode::Places if (39..199).contains(&y) => {
                let i = usize::from((y - 39) / 20);
                if self.place_list().get(i).is_some_and(|n| !n.empty()) { self.place_selected = i; }
            }
            Mode::Places if (212..237).contains(&y) => {
                if x < 86 { self.open_place(); } else if x < 168 { self.remove_place(); } else { self.bookmark_folder(); }
            }
            Mode::Places if (245..270).contains(&y) && x < 86 => self.key(27),
            Mode::Places if (245..270).contains(&y) && (90..184).contains(&x) => self.show_storage(),
            Mode::Storage if (220..245).contains(&y) && x < 86 => self.key(27),
            _ => {}
        }
    }
}

fn main(_: Args) -> u8 {
    let mut files = Files::new();
    files.load_places();
    files.refresh();
    let mut recovery = [0; 4096];
    if user::read(b"data/zi-recovery", &mut recovery).is_ok() { files.mode = Mode::Recover; }
    loop {
        files.draw();
        let transferring = files.mode == Mode::Transfer;
        let input = if transferring { try_event() } else { event() };
        if transferring && input.is_none() { files.transfer_step(); }
        match input {
            Some(Event::Key(k)) => files.key(k),
            Some(Event::Click(x, y)) => files.click(x, y),
            Some(Event::RightClick(x, y)) => files.right_click(x, y),
            Some(Event::Drop(x, y)) => files.drop_on(x, y),
            Some(Event::Paste(b)) if files.mode == Mode::Edit => files.insert(b),
            _ => {}
        }
        if transferring { let _ = user::sleep(aunivra_tiny_abi::TICKS_PER_SECOND / 5); }
    }
}
