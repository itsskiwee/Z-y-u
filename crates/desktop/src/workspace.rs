use zi_ui::{APP_COUNT, SIZES};

pub const WIDTH: u16 = 640;
pub const HEIGHT: u16 = 450;
pub const DESKTOPS: u8 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
}

impl Rect {
    pub const fn new(x: u16, y: u16, w: u16, h: u16) -> Self {
        Self { x, y, w, h }
    }
    pub fn contains(self, x: u16, y: u16) -> bool {
        x >= self.x && y >= self.y && x - self.x < self.w && y - self.y < self.h
    }
    pub fn intersection(self, b: Self) -> Option<Self> {
        let x = self.x.max(b.x);
        let y = self.y.max(b.y);
        let r = (self.x as u32 + self.w as u32).min(b.x as u32 + b.w as u32);
        let d = (self.y as u32 + self.h as u32).min(b.y as u32 + b.h as u32);
        (r > x as u32 && d > y as u32)
            .then(|| Self::new(x, y, (r - x as u32) as u16, (d - y as u32) as u16))
    }
    pub fn union(self, b: Self) -> Self {
        let x = self.x.min(b.x);
        let y = self.y.min(b.y);
        let right = self.x.saturating_add(self.w).max(b.x.saturating_add(b.w));
        let bottom = self.y.saturating_add(self.h).max(b.y.saturating_add(b.h));
        Self::new(x, y, right - x, bottom - y)
    }
    pub fn valid_window(self) -> bool {
        self.w >= 140 && self.h >= 85 && self.x <= WIDTH - self.w.min(WIDTH)
            && self.y <= HEIGHT - self.h.min(HEIGHT) && self.w <= WIDTH && self.h <= HEIGHT
    }
    fn encode(self, out: &mut [u8]) {
        for (chunk, n) in out.chunks_exact_mut(2).zip([self.x, self.y, self.w, self.h]) {
            chunk.copy_from_slice(&n.to_le_bytes());
        }
    }
    fn decode(bytes: &[u8]) -> Self {
        let n = |i| u16::from_le_bytes([bytes[i], bytes[i + 1]]);
        Self::new(n(0), n(2), n(4), n(6))
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Placement {
    pub rect: Rect,
    pub previous: Option<Rect>,
    pub desktop: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tile { Full, Left, Right, TopLeft, TopRight, BottomLeft, BottomRight }

impl Tile {
    pub fn rect(self) -> Rect {
        match self {
            Self::Full => Rect::new(0, 0, WIDTH, HEIGHT),
            Self::Left => Rect::new(0, 0, WIDTH / 2, HEIGHT),
            Self::Right => Rect::new(WIDTH / 2, 0, WIDTH / 2, HEIGHT),
            Self::TopLeft => Rect::new(0, 0, WIDTH / 2, HEIGHT / 2),
            Self::TopRight => Rect::new(WIDTH / 2, 0, WIDTH / 2, HEIGHT / 2),
            Self::BottomLeft => Rect::new(0, HEIGHT / 2, WIDTH / 2, HEIGHT / 2),
            Self::BottomRight => Rect::new(WIDTH / 2, HEIGHT / 2, WIDTH / 2, HEIGHT / 2),
        }
    }
    pub fn at_edge(x: u16, y: u16) -> Option<Self> {
        match (x <= 5, x >= WIDTH - 6, y <= 5, y >= HEIGHT - 6) {
            (true, _, true, _) => Some(Self::TopLeft),
            (_, true, true, _) => Some(Self::TopRight),
            (true, _, _, true) => Some(Self::BottomLeft),
            (_, true, _, true) => Some(Self::BottomRight),
            (true, _, _, _) => Some(Self::Left),
            (_, true, _, _) => Some(Self::Right),
            (_, _, true, _) => Some(Self::Full),
            _ => None,
        }
    }
}

impl Placement {
    pub fn tile(&mut self, tile: Tile) {
        if self.previous.is_none() { self.previous = Some(self.rect); }
        self.rect = tile.rect();
    }
    pub fn restore(&mut self) {
        if let Some(rect) = self.previous.take() { self.rect = rect; }
    }
    pub fn manual(&mut self, rect: Rect) {
        if rect.valid_window() { self.rect = rect; self.previous = None; }
    }
    pub fn vertical_tile(&self, upper: bool) -> Tile {
        if self.rect == Tile::Left.rect() {
            if upper { Tile::TopLeft } else { Tile::BottomLeft }
        } else if self.rect == Tile::Right.rect() {
            if upper { Tile::TopRight } else { Tile::BottomRight }
        } else if self.rect.x < WIDTH / 2 {
            if upper { Tile::TopLeft } else { Tile::BottomLeft }
        } else {
            if upper { Tile::TopRight } else { Tile::BottomRight }
        }
    }
}

#[derive(Clone, Copy)]
pub struct Viewport {
    pub area: Rect,
    pub vertical: Option<Rect>,
    pub horizontal: Option<Rect>,
    pub max_x: u16,
    pub max_y: u16,
}

impl Viewport {
    pub fn new(window: Rect, app: usize) -> Self {
        let mut area = Rect::new(window.x + 4, window.y + 24, window.w - 8, window.h - 28);
        let (cw, ch) = (SIZES[app].0 - 8, SIZES[app].1 - 28);
        let vertical = ch > area.h || (cw > area.w && ch > area.h.saturating_sub(10));
        let horizontal = cw > area.w || (vertical && cw > area.w.saturating_sub(10));
        if vertical { area.w -= 10; }
        if horizontal { area.h -= 10; }
        Self {
            area,
            vertical: vertical.then_some(Rect::new(area.x + area.w, area.y, 10, area.h)),
            horizontal: horizontal.then_some(Rect::new(area.x, area.y + area.h, area.w, 10)),
            max_x: cw.saturating_sub(area.w),
            max_y: ch.saturating_sub(area.h),
        }
    }
    pub fn thumb(track: Rect, max: u16, pos: u16, vertical: bool) -> Rect {
        let length = if vertical { track.h } else { track.w };
        let total = u32::from(length) + u32::from(max);
        let size = ((u32::from(length) * u32::from(length) / total.max(1)) as u16).max(12).min(length);
        let offset = if max == 0 { 0 } else { u32::from(pos.min(max)) * u32::from(length - size) / u32::from(max) } as u16;
        if vertical { Rect::new(track.x, track.y + offset, track.w, size) }
        else { Rect::new(track.x + offset, track.y, size, track.h) }
    }
    pub fn scroll_at(track: Rect, max: u16, coordinate: u16, grab: u16, vertical: bool) -> u16 {
        let thumb = Self::thumb(track, max, 0, vertical);
        let (start, length, size) = if vertical { (track.y, track.h, thumb.h) } else { (track.x, track.w, thumb.w) };
        let travel = length.saturating_sub(size);
        if travel == 0 { return 0; }
        let offset = coordinate.saturating_sub(start).saturating_sub(grab).min(travel);
        (u32::from(offset) * u32::from(max) / u32::from(travel)) as u16
    }
}

pub const LAYOUT_BYTES: usize = 2 + APP_COUNT * 18;

pub struct Layout {
    pub places: [Placement; APP_COUNT],
    pub pinned: u8,
}

impl Layout {
    pub const fn new() -> Self {
        let mut places = [Placement { rect: Rect::new(0, 0, 140, 85), previous: None, desktop: 0 }; APP_COUNT];
        let mut i = 0;
        while i < APP_COUNT {
            let x = 92 + i as u16 * 19;
            let y = 35 + i as u16 * 15;
            let max_x = 632 - SIZES[i].0;
            let max_y = 446 - SIZES[i].1;
            places[i].rect = Rect::new(if x < max_x { x } else { max_x },
                if y < max_y { y } else { max_y }, SIZES[i].0, SIZES[i].1);
            i += 1;
        }
        Self { places, pinned: 0 }
    }
    pub fn encode(&self) -> [u8; LAYOUT_BYTES] {
        let mut out = [0; LAYOUT_BYTES];
        out[0] = 1;
        out[1] = self.pinned;
        for (i, p) in self.places.iter().enumerate() {
            let dst = &mut out[2 + i * 18..2 + (i + 1) * 18];
            p.rect.encode(&mut dst[..8]);
            if let Some(previous) = p.previous { previous.encode(&mut dst[8..16]); dst[17] = 1; }
            dst[16] = p.desktop;
        }
        out
    }
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != LAYOUT_BYTES || bytes[0] != 1 { return None; }
        let mut layout = Self::new();
        layout.pinned = bytes[1] & ((1 << APP_COUNT) - 1);
        for (i, p) in layout.places.iter_mut().enumerate() {
            let src = &bytes[2 + i * 18..2 + (i + 1) * 18];
            let rect = Rect::decode(&src[..8]);
            let previous = Rect::decode(&src[8..16]);
            if !rect.valid_window() || src[16] >= DESKTOPS || src[17] > 1
                || (src[17] == 1 && !previous.valid_window()) { return None; }
            *p = Placement { rect, previous: (src[17] == 1).then_some(previous), desktop: src[16] };
        }
        Some(layout)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tiling_restores_original_and_layout_round_trips() {
        let mut l = Layout::new();
        let original = l.places[0].rect;
        l.places[0].tile(Tile::Left);
        l.places[0].tile(l.places[0].vertical_tile(true));
        l.places[0].desktop = 3;
        l.pinned = 5;
        let mut loaded = Layout::decode(&l.encode()).unwrap();
        assert_eq!(loaded.places[0].rect, Tile::TopLeft.rect());
        assert_eq!(loaded.places[0].desktop, 3);
        assert_eq!(loaded.pinned, 5);
        loaded.places[0].restore();
        assert_eq!(loaded.places[0].rect, original);
    }
    #[test]
    fn corrupt_layout_is_rejected() {
        let mut bytes = Layout::new().encode();
        bytes[2] = 255;
        bytes[3] = 255;
        assert!(Layout::decode(&bytes).is_none());
        assert_eq!(Tile::at_edge(0, 449), Some(Tile::BottomLeft));
    }
}
