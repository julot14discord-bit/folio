//! Champ de texte minimal (renommage, recherche, « Aller au dossier »).
use crate::gfx::*;
use windows::Win32::Foundation::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

#[derive(Default, Clone)]
pub struct Ed {
    pub t: Vec<u16>,
    pub caret: usize,
    pub anchor: usize,
    pub sx: f32,
}
#[derive(PartialEq)]
pub enum Ek {
    Ignored,
    Moved,
    Changed,
}
impl Ed {
    pub fn new(s: &str) -> Ed {
        let t: Vec<u16> = s.encode_utf16().collect();
        let n = t.len();
        Ed { t, caret: n, anchor: n, sx: 0.0 }
    }
    pub fn text(&self) -> String {
        String::from_utf16_lossy(&self.t)
    }
    pub fn range(&self) -> (usize, usize) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }
    pub fn insert(&mut self, s: &[u16]) {
        let (a, b) = self.range();
        self.t.splice(a..b, s.iter().copied());
        self.caret = a + s.len();
        self.anchor = self.caret;
    }
    fn step(&self, back: bool, word: bool) -> usize {
        let sp = |c: u16| c == 32 || c == b'-' as u16 || c == b'_' as u16 || c == b'.' as u16 || c == b'\\' as u16;
        let mut i = self.caret;
        if back {
            i = i.saturating_sub(1);
            if word {
                while i > 0 && !(sp(self.t[i - 1]) && !sp(self.t[i])) {
                    i -= 1
                }
            }
            if i > 0 && (0xDC00..0xE000).contains(&self.t[i]) {
                i -= 1
            }
        } else if i < self.t.len() {
            i += 1;
            if word {
                while i < self.t.len() && !(sp(self.t[i - 1]) && !sp(self.t[i])) {
                    i += 1
                }
            }
            if i < self.t.len() && (0xDC00..0xE000).contains(&self.t[i]) {
                i += 1
            }
        }
        i
    }
    pub fn key(&mut self, vk: u16, ctrl: bool, shift: bool, hwnd: HWND) -> Ek {
        let mv = |s: &mut Self, p: usize| {
            s.caret = p;
            if !shift {
                s.anchor = p
            }
            Ek::Moved
        };
        match VIRTUAL_KEY(vk) {
            VK_LEFT => {
                let p = if !shift && self.caret != self.anchor { self.range().0 } else { self.step(true, ctrl) };
                mv(self, p)
            }
            VK_RIGHT => {
                let p = if !shift && self.caret != self.anchor { self.range().1 } else { self.step(false, ctrl) };
                mv(self, p)
            }
            VK_HOME => mv(self, 0),
            VK_END => mv(self, self.t.len()),
            VK_BACK | VK_DELETE => {
                if self.caret == self.anchor {
                    self.anchor = self.step(vk == VK_BACK.0, ctrl);
                }
                self.insert(&[]);
                Ek::Changed
            }
            VK_A if ctrl => {
                self.anchor = 0;
                self.caret = self.t.len();
                Ek::Moved
            }
            VK_C | VK_X if ctrl => {
                let (a, b) = self.range();
                if a < b {
                    crate::ops::clip_text(hwnd, &String::from_utf16_lossy(&self.t[a..b]));
                    if vk == VK_X.0 {
                        self.insert(&[]);
                        return Ek::Changed;
                    }
                }
                Ek::Moved
            }
            VK_V if ctrl => {
                if let Some(s) = crate::ops::get_text(hwnd) {
                    let s: Vec<u16> = s.replace(['\r', '\n', '\t'], " ").trim().encode_utf16().collect();
                    self.insert(&s);
                }
                Ek::Changed
            }
            _ => Ek::Ignored,
        }
    }
    fn layout(&self, g: &Gfx, f: F, sz: f32) -> std::rc::Rc<Layout> {
        g.sh.layout(&self.text(), f, sz, Al::L, 20000.0, 0)
    }
    /// Abscisse du caractère `i` : largeur du texte qui le précède.
    fn x_of(&self, g: &Gfx, f: F, sz: f32, i: usize) -> f32 {
        if i == 0 {
            return 0.0;
        }
        g.sh.advance(&String::from_utf16_lossy(&self.t[..i]), f, sz)
    }
    pub fn width(&self, g: &Gfx, f: F, sz: f32) -> f32 {
        self.layout(g, f, sz).w
    }
    /// Place le curseur sous la souris (`x` relatif au bord gauche du champ).
    pub fn click(&mut self, g: &Gfx, f: F, sz: f32, x: f32, extend: bool) {
        let x = x + self.sx;
        let (mut lo, mut hi) = (0, self.t.len());
        while lo < hi {
            let m = (lo + hi) / 2;
            let mid = (self.x_of(g, f, sz, m) + self.x_of(g, f, sz, m + 1)) / 2.0;
            if x > mid {
                lo = m + 1
            } else {
                hi = m
            }
        }
        if lo > 0 && lo < self.t.len() && (0xDC00..0xE000).contains(&self.t[lo]) {
            lo -= 1
        }
        self.caret = lo;
        if !extend {
            self.anchor = self.caret
        }
    }
    pub fn draw(&mut self, g: &Gfx, f: F, sz: f32, q: R, col: C, sel: C, caret: C, blink: bool) {
        let l = self.layout(g, f, sz);
        let cx = self.x_of(g, f, sz, self.caret);
        if cx - self.sx > q.w - 2.0 {
            self.sx = cx - q.w + 2.0
        }
        if cx < self.sx {
            self.sx = cx
        }
        self.sx = self.sx.min((l.w - q.w + 2.0).max(0.0));
        g.clip(q);
        let (a, b) = self.range();
        let lh = sz * 1.45;
        if a < b {
            let (x0, x1) = (self.x_of(g, f, sz, a), self.x_of(g, f, sz, b));
            g.rrect(r(q.x + x0 - self.sx, q.cy() - lh / 2.0, x1 - x0, lh), 2.0, sel);
        }
        g.layout_at(&l, q.x - self.sx, q.y + (q.h - l.h) / 2.0, col);
        if blink && a == b {
            g.rect(r(q.x + cx - self.sx, q.cy() - lh / 2.0, 1.5, lh), caret);
        }
        g.unclip();
    }
}
