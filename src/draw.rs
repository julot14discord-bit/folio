//! Affichage : une passe par image, uniquement quand quelque chose bouge.
use crate::app::*;
use crate::art;
use crate::config::*;
use crate::fs::*;
use crate::gfx::*;
use crate::icons::Ic;
use crate::media;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::time::Instant;

pub struct Pal {
    pub bg: C,
    pub text: C,
    pub sub: C,
    pub faint: C,
    pub line: C,
    pub accent: C,
    pub side: C,
    pub bar: C,
    pub ctl: C,
    pub ctl_line: C,
    pub hover: C,
    pub press: C,
    pub sel: C,
    pub stripe: C,
    pub menu: C,
    pub field: C,
}
pub fn pal(dark: bool) -> Pal {
    if dark {
        Pal {
            bg: rgb(0x1E1E20),
            text: rgba(0xFFFFFF, 0.90),
            sub: rgba(0xEBEBF5, 0.58),
            faint: rgba(0xEBEBF5, 0.32),
            line: rgba(0xFFFFFF, 0.09),
            accent: rgb(0x0A84FF),
            side: rgba(0x26262A, 0.80),
            bar: rgba(0x1E1E20, 0.74),
            ctl: rgba(0x47474C, 0.62),
            ctl_line: rgba(0xFFFFFF, 0.11),
            hover: rgba(0xFFFFFF, 0.08),
            press: rgba(0xFFFFFF, 0.15),
            sel: rgba(0xFFFFFF, 0.12),
            stripe: rgba(0xFFFFFF, 0.035),
            menu: rgba(0x2A2A2E, 0.74),
            field: rgb(0x2C2C2F),
        }
    } else {
        Pal {
            bg: rgb(0xFFFFFF),
            text: rgba(0x000000, 0.86),
            sub: rgba(0x3C3C43, 0.66),
            faint: rgba(0x3C3C43, 0.38),
            line: rgba(0x000000, 0.09),
            accent: rgb(0x007AFF),
            side: rgba(0xF4F5F8, 0.78),
            bar: rgba(0xFFFFFF, 0.76),
            ctl: rgba(0xFFFFFF, 0.80),
            ctl_line: rgba(0x000000, 0.075),
            hover: rgba(0x000000, 0.055),
            press: rgba(0x000000, 0.11),
            sel: rgba(0x000000, 0.10),
            stripe: rgba(0x000000, 0.028),
            menu: rgba(0xF7F7F9, 0.72),
            field: rgb(0xFFFFFF),
        }
    }
}

fn near(cur: &mut f32, to: f32, k: f32, dt: f32) -> bool {
    *cur += (to - *cur) * (1.0 - (-dt * k).exp());
    if (*cur - to).abs() < 0.002 {
        *cur = to;
        return false;
    }
    true
}
/// Décélération franche puis très douce.
fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(4)
}
fn hash(s: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

impl Win {
    fn hv(&self, h: Hit) -> f32 {
        self.hover.get(&h).copied().unwrap_or(0.0)
    }
    fn down_on(&self, h: Hit) -> bool {
        self.down.as_ref().is_some_and(|d| d.hit == h) && self.hot == h
    }
    fn reg(&mut self, q: R, h: Hit) {
        self.hits.push((q, h));
    }

    /// Dessine une image. `Err` : périphérique graphique perdu.
    pub fn render(&mut self) -> windows::core::Result<()> {
        let Some(g) = self.gfx.take() else { return Ok(()) };
        let now = Instant::now();
        // Après une pause, on repart d'un pas de temps normal pour ne sauter aucune animation.
        let dt = match self.last {
            Some(l) if self.busy => (now - l).as_secs_f32().clamp(0.0005, 0.04),
            _ => 1.0 / 120.0,
        };
        self.last = Some(now);
        self.busy = false;
        self.frames = self.frames.wrapping_add(1);
        let p = pal(self.dark);
        self.tick(dt);
        self.hits.clear();

        let overlay = self.menu.is_some() || self.ql.is_some() || self.dlg.is_some() || self.go.is_some();
        let base = if overlay { Tgt::Scene } else { Tgt::Back };
        g.begin();
        let hold = {
            let t = self.tab();
            let pn = t.pane();
            pn.loading && pn.rows.is_empty() && t.nav == 0.0 && pn.since.elapsed().as_millis() < 140 && self.frames > 1
        };
        if hold {
            // Le nouveau dossier arrive dans quelques millisecondes : l'ancien reste affiché.
            self.busy = true;
            let c = self.content();
            self.reg(c, Hit::None);
        } else {
            g.target(Tgt::Content);
            g.clear(p.bg);
            self.draw_content(&g, &p);
        }
        g.blur(Tgt::Content, 0, base);
        g.clear(p.bg);
        let t = self.tab();
        let k = if hold { 1.0 } else { ease(t.nav) };
        let c = self.content();
        g.blit(Tgt::Content, k, (1.0 - k) * 26.0 * t.dir, if t.dir == 0.0 { (1.0 - k) * 8.0 } else { 0.0 }, Some(c));
        self.draw_chrome(&g, &p, k);
        if overlay {
            g.blur(Tgt::Scene, 1, Tgt::Back);
            g.blit(Tgt::Scene, 1.0, 0.0, 0.0, None);
            self.draw_overlays(&g, &p);
        }
        self.draw_toast(&g, &p);
        let m = self.mouse;
        let h = if m.0 >= 0.0 { self.hit(m.0, m.1) } else { Hit::None };
        if h != self.hot && self.down.is_none() {
            self.hot = h;
            self.busy = true;
        }
        let res = g.end(true);
        self.gfx = Some(g);
        match res {
            Ok(true) => {}
            Ok(false) => std::thread::sleep(std::time::Duration::from_millis(15)), // fenêtre masquée
            Err(e) => return Err(e),
        }
        if self.busy {
            self.redraw();
        }
        Ok(())
    }

    fn tick(&mut self, dt: f32) {
        let mut b = false;
        // Survols.
        let hot = self.hot;
        if hot != Hit::None {
            self.hover.entry(hot).or_insert(0.0);
        }
        self.hover.retain(|h, v| {
            let on = *h == hot;
            b |= near(v, on as u8 as f32, if on { 28.0 } else { 12.0 }, dt);
            on || *v > 0.0
        });
        let cfg = CFG.with(|c| c.borrow().clone());
        b |= near(&mut self.side_t, cfg.side as u8 as f32, 13.0, dt);
        b |= near(&mut self.tabs_t, (self.tabs.len() > 1) as u8 as f32, 16.0, dt);
        let v = self.tab().view as u8 as f32;
        b |= near(&mut self.seg, v, 18.0, dt);
        if (self.icon - cfg.icon).abs() > 0.2 {
            self.icon += (cfg.icon - self.icon) * (1.0 - (-dt * 20.0).exp());
            b = true;
        } else {
            self.icon = cfg.icon;
        }
        let sw = if self.search_on || !self.tab().query.t.is_empty() { 1.0 } else { 0.0 };
        b |= near(&mut self.search_w, sw, 15.0, dt);

        let sh = self.side.iter().map(|s| if matches!(s, Side::Head(_)) { 30.0 } else { 29.0 }).sum::<f32>() + 16.0;
        let vis = self.h - 16.0 - 46.0 - if crate::maj::version().is_some() { 46.0 } else { 0.0 };
        b |= self.side_scroll.tick(dt, sh - vis, false);

        let (vh, cw) = (self.view_h(), self.content().w);
        let shown = self.tab().shown();
        let (gc, _, gh) = self.grid();
        if shown == View::Icons {
            // Quand la grille change, on garde sous les yeux les mêmes fichiers.
            let q = self.tab_mut().pane_mut();
            let (c0, h0) = std::mem::replace(&mut q.cols, (gc, gh));
            if c0 > 0 && (c0, h0) != (gc, gh) && q.scroll.pos > 1.0 {
                let row = q.scroll.pos / h0;
                let new = if c0 == gc { row } else { ((row.round() as usize * c0 + gc / 2) / gc) as f32 };
                let d = new * gh - q.scroll.pos;
                q.scroll.pos += d;
                q.scroll.to += d;
                q.pos.values_mut().for_each(|v| v.1 += d);
            }
        }
        let ncol = {
            let t = self.tab();
            t.panes.len() as f32 * COLW + if self.preview_entry().is_some() { 300.0 } else { 0.0 }
        };
        let hot = self.hot;
        // Défilement automatique pendant une sélection au lasso.
        if let Some(m) = &self.marquee {
            let pi = m.pane;
            let o = self.pane_org(pi);
            let y = self.mouse.1;
            let d = if y < o.y { y - o.y } else if y > o.bottom() { y - o.bottom() } else { 0.0 };
            if d != 0.0 && self.down.as_ref().is_some_and(|d| d.moved) {
                let s = &mut self.tab_mut().at_mut(pi).scroll;
                s.to = (s.to + d * dt * 12.0).clamp(0.0, s.max);
                s.pos = s.to;
                self.marquee_update();
                b = true;
            }
        }
        let t = self.tab_mut();
        let ready = {
            let p = t.pane();
            !p.loading || !p.rows.is_empty() || p.since.elapsed().as_millis() >= 140
        };
        if t.nav < 1.0 {
            if ready {
                t.nav = (t.nav + dt / 0.30).min(1.0);
            }
            b = true;
        }
        b |= near(&mut t.grow, 1.0, 14.0, dt);
        let columns = t.columns();
        let nsearch = t.search.is_some();
        for (i, p) in t.panes.iter_mut().chain(t.search.iter_mut()).enumerate() {
            let n = p.rows.len();
            let h = match shown {
                View::Icons => 8.0 + n.div_ceil(gc) as f32 * gh + 10.0,
                _ => 8.0 + n as f32 * ROW,
            };
            let hb = hot == Hit::Bar(i as u8) || (nsearch && matches!(hot, Hit::Bar(_)));
            b |= p.scroll.tick(dt, h - vh, hb);
            if p.loading && p.rows.is_empty() {
                b = true;
            }
        }
        if columns {
            if t.h.to == f32::MAX {
                t.h.to = (ncol - cw).max(0.0);
            }
            b |= t.h.tick(dt, ncol - cw, false);
        }
        let n = t.pane().rows.len() as f32;
        b |= t.film.tick(dt, n * 78.0 + 24.0 - cw, false);

        if let Some(m) = &mut self.menu {
            b |= near(&mut m.t, if m.closing { 0.0 } else { 1.0 }, if m.closing { 22.0 } else { 34.0 }, dt);
            if m.closing && m.t < 0.02 {
                self.menu = None;
                b = true;
            }
        }
        if let Some(q) = &mut self.ql {
            b |= near(&mut q.t, if q.closing { 0.0 } else { 1.0 }, if q.closing { 22.0 } else { 16.0 }, dt);
            b |= q.scroll.tick(dt, q.scroll.max, false);
            if q.closing && q.t < 0.02 {
                self.ql = None;
                b = true;
            }
        }
        if let Some(d) = &mut self.dlg {
            b |= near(&mut d.t, if d.closing { 0.0 } else { 1.0 }, 18.0, dt);
            if d.closing && d.t < 0.02 {
                self.dlg = None;
                b = true;
            }
        }
        if let Some((_, v)) = &mut self.go {
            b |= near(v, 1.0, 20.0, dt);
        }
        if self.toast.is_some() {
            b = true;
        }
        // Dossiers à ressort : maintenir un fichier au-dessus d'un dossier l'ouvre.
        if let Some(d) = &self.drop {
            b = true;
            if d.since.elapsed().as_millis() > 850 {
                let h = d.hit;
                let open = match h {
                    Hit::Item(p, i) => self.tab().at(p as usize).rows.get(i as usize).filter(|r| r.e.is_dir).map(|r| Loc::Dir(r.e.path())),
                    Hit::Side(_) => self.drop_target(h).filter(|l| *l != Loc::Trash),
                    _ => None,
                };
                self.drop.as_mut().unwrap().since = Instant::now();
                if let (Some(l), false) = (open, self.tab().columns()) {
                    self.go_to(l);
                } else if let Hit::Tab(i) = h {
                    if i as usize != self.cur {
                        self.switch(i as usize)
                    }
                }
            }
        }
        self.busy |= b;
    }

    fn preview_entry(&self) -> Option<Rc<Entry>> {
        let t = self.tab();
        let p = &t.panes[t.ap];
        if t.columns() && p.sel.len() == 1 {
            p.cur().filter(|e| !e.is_dir).cloned()
        } else {
            None
        }
    }

    // ---------- icônes de fichiers ----------
    fn thumb(&mut self, g: &Gfx, path: &str, px: f32, icon: bool, wic: bool) -> Option<(Bmp, f32)> {
        let n = (px * g.scale.get()).ceil() as u32;
        let n = [24u32, 32, 48, 64, 96, 128, 192, 256, 384, 512].into_iter().find(|b| *b >= n).unwrap_or(512) as u16;
        CACHE.with(|c| {
            let mut c = c.borrow_mut();
            if c.thumbs.len() > 3000 {
                c.thumbs.clear();
            }
            match c.thumbs.get_mut(&(path.to_string(), n)) {
                Some(Thumb::Ok(b, t)) => {
                    let a = (t.elapsed().as_secs_f32() / 0.16).min(1.0);
                    if a < 1.0 {
                        self.busy = true
                    }
                    Some((b.clone(), a))
                }
                Some(x @ Thumb::Raw(_)) => {
                    let Thumb::Raw(i) = std::mem::replace(x, Thumb::None) else { unreachable!() };
                    let b = g.bitmap(i.w, i.h, &i.d)?;
                    *x = Thumb::Ok(b.clone(), Instant::now());
                    self.busy = true;
                    Some((b, 0.0))
                }
                Some(_) => None,
                None => {
                    c.thumbs.insert((path.to_string(), n), Thumb::Wait);
                    if let Some(old) = media::request(media::Req { path: path.to_string(), px: n, icon, wic }) {
                        c.thumbs.remove(&(old.path, old.px));
                    }
                    None
                }
            }
        })
    }

    fn art(&self, g: &Gfx, e: &Entry, px: f32) -> Option<Bmp> {
        let n = (px * g.scale.get()).round().max(8.0) as u32;
        let em = if e.kind == Kind::Folder && n >= 28 { emblem(&e.path()) } else { None };
        let ext = if e.is_dir || n < 30 { String::new() } else { e.ext.clone() };
        let key = (e.kind as u8, em.map(|i| i as u8 + 1).unwrap_or(0), ext, n);
        if let Some(b) = CACHE.with(|c| c.borrow().arts.get(&key).cloned()) {
            return Some(b);
        }
        let b = g.offscreen(n, |g| match e.kind {
            Kind::Folder => art::folder(g, n as f32, em),
            Kind::Drive => art::drive(g, n as f32, false),
            k => art::doc(g, n as f32, k, &key.2),
        })?;
        CACHE.with(|c| {
            let mut c = c.borrow_mut();
            // L'agrandissement progressif crée beaucoup de tailles intermédiaires.
            if c.arts.len() > 600 {
                c.arts.clear()
            }
            c.arts.insert(key, b.clone())
        });
        Some(b)
    }

    /// Icône ou miniature d'un élément, centrée dans le carré `q`.
    fn file_icon(&mut self, g: &Gfx, e: &Entry, q: R, op: f32) {
        // Pendant un changement de taille, on réutilise la taille finale pour rester net et rapide.
        let px = if (self.icon - CFG.with(|c| c.borrow().icon)).abs() > 0.2 && q.w == self.icon { CFG.with(|c| c.borrow().icon) } else { q.w };
        let icon = matches!(e.kind, Kind::Exe | Kind::Link | Kind::App);
        let media = matches!(e.kind, Kind::Image | Kind::Video | Kind::Pdf) || (q.w >= 48.0 && matches!(e.kind, Kind::Doc | Kind::Slides | Kind::Sheet));
        let mut under = 1.0;
        let th = if icon || media { self.thumb(g, &e.full.clone().unwrap_or_else(|| e.path()), px, icon, e.kind == Kind::Image) } else { None };
        if let Some((_, a)) = &th {
            under = 1.0 - a;
        }
        if under > 0.0 {
            if let Some(b) = self.art(g, e, px) {
                g.image(&b, q, op * under);
            }
        }
        if let Some((b, a)) = th {
            if icon {
                let d = q.w * 0.04;
                g.image(&b, q.inset(d), op * a);
            } else {
                let m = q.w * 0.05;
                let k = ((q.w - 2.0 * m) / b.w.max(b.h)).min(1.6);
                let (w, h) = (b.w * k, b.h * k);
                let i = r(q.cx() - w / 2.0, q.cy() - h / 2.0, w, h);
                if q.w >= 40.0 {
                    let rad = (q.w * 0.035).clamp(2.0, 6.0);
                    g.shadow(i, rad, 4.0, 1.2, 0.32 * op * a);
                    g.image_round(&b, i, rad, op * a);
                    g.stroke(i, rad, rgba(0, 0.10 * op * a), 0.0);
                } else {
                    g.image_round(&b, i, 1.5, op * a);
                }
            }
        }
    }

    fn preview(&mut self, g: &Gfx, e: &Entry) -> Option<Pr> {
        if e.is_dir || e.kind == Kind::App {
            return None;
        }
        let path = e.path();
        CACHE.with(|c| {
            let mut c = c.borrow_mut();
            if c.pv.len() > 24 {
                let keep = c.pv.remove(&path);
                c.pv.clear();
                if let Some(k) = keep {
                    c.pv.insert(path.clone(), k);
                }
            }
            match c.pv.get_mut(&path) {
                None => {
                    c.pv.insert(path.clone(), Pv::Wait);
                    media::load_preview(path, e.kind);
                    None
                }
                Some(Pv::Text(t)) => Some(Pr::Text(t.clone())),
                Some(Pv::Ok(b, w, h, t)) => {
                    let a = (t.elapsed().as_secs_f32() / 0.18).min(1.0);
                    self.busy |= a < 1.0;
                    Some(Pr::Img(b.clone(), *w, *h, a))
                }
                Some(x @ Pv::Raw(..)) => {
                    let Pv::Raw(i, w, h) = std::mem::replace(x, Pv::None) else { unreachable!() };
                    let b = g.bitmap(i.w, i.h, &i.d)?;
                    *x = Pv::Ok(b.clone(), w, h, Instant::now());
                    self.busy = true;
                    Some(Pr::Img(b, w, h, 0.0))
                }
                _ => None,
            }
        })
    }
    /// Aperçu dans un cadre ; à défaut, grande icône.
    fn draw_preview(&mut self, g: &Gfx, p: &Pal, e: &Entry, q: R, scroll: f32) -> f32 {
        match self.preview(g, e) {
            Some(Pr::Img(b, ow, oh, a)) => {
                let k = (q.w / b.w).min(q.h / b.h).min((ow as f32 / b.w).max(1.0) * if ow < 128 { 3.0 } else { 1.0 });
                let (w, h) = (b.w * k, b.h * k);
                let i = r(q.cx() - w / 2.0, q.cy() - h / 2.0, w, h);
                if a < 1.0 {
                    let s = q.w.min(q.h).min(256.0);
                    self.file_icon(g, e, r(q.cx() - s / 2.0, q.cy() - s / 2.0, s, s), 1.0 - a);
                }
                g.shadow(i, 6.0, 16.0, 5.0, 0.26 * a);
                g.image_round(&b, i, 6.0, a);
                g.stroke(i, 6.0, rgba(if self.dark { 0xFFFFFF } else { 0 }, 0.08 * a), 0.0);
                let _ = oh;
                0.0
            }
            Some(Pr::Text(t)) => {
                g.rrect(q, 8.0, if self.dark { rgb(0x161618) } else { rgb(0xFFFFFF) });
                g.stroke(q, 8.0, p.line, 0.0);
                let l = g.sh.layout(&t, F::Reg, 12.0, Al::L, q.w - 32.0, 0);
                g.clip(q.inset(1.0));
                g.layout_at(&l, q.x + 16.0, q.y + 14.0 - scroll, p.text);
                g.unclip();
                (l.h + 28.0 - q.h).max(0.0)
            }
            None => {
                let s = q.w.min(q.h).min(256.0);
                self.file_icon(g, e, r(q.cx() - s / 2.0, q.cy() - s / 2.0, s, s), 1.0);
                0.0
            }
        }
    }

    // ---------- contenu ----------
    fn draw_content(&mut self, g: &Gfx, p: &Pal) {
        let c = self.content();
        self.reg(c, Hit::Bg(self.tab().ap as u8));
        match self.tab().shown() {
            View::Icons => self.draw_icons(g, p),
            View::List => self.draw_list(g, p),
            View::Columns => self.draw_columns(g, p),
            View::Gallery => self.draw_gallery(g, p),
        }
        if !self.tab().columns() {
            let o = r(c.x, self.top(), c.w, self.h - self.top() - BB);
            self.draw_empty(g, p, self.tab().ap, o);
        }
        // Lasso de sélection.
        if self.down.as_ref().is_some_and(|d| d.moved) {
            if let Some(q) = self.marquee_rect() {
                let m = self.marquee.as_ref().unwrap().pane;
                let o = self.pane_org(m);
                let s = self.tab().at(m).scroll.pos;
                let q = r(q.x + o.x, q.y + o.y - s, q.w, q.h);
                g.rrect(q, 3.0, if self.dark { rgba(0xFFFFFF, 0.10) } else { rgba(0x5A6B80, 0.13) });
                g.stroke(q, 3.0, if self.dark { rgba(0xFFFFFF, 0.35) } else { rgba(0x5A6B80, 0.45) }, 0.0);
            }
        }
    }

    fn draw_empty(&mut self, g: &Gfx, p: &Pal, pane: usize, o: R) {
        let pn = self.tab().at(pane);
        if !pn.rows.is_empty() {
            return;
        }
        let y = o.cy() - 40.0;
        if pn.loading {
            let el = pn.since.elapsed().as_secs_f32();
            if el > 0.25 {
                spinner(g, o.cx(), o.cy(), 11.0, el, p.sub, ((el - 0.25) / 0.2).min(1.0));
            }
            self.busy = true;
            return;
        }
        let (ic, t, s) = match (&pn.err, &pn.loc) {
            (Some(e), _) => (Ic::Lock, "Impossible d’afficher ce dossier".to_string(), e.clone()),
            (_, Loc::Search(_, q)) => (Ic::Search, "Aucun résultat".into(), format!("Rien ne correspond à « {q} ».")),
            (_, Loc::Trash) => (Ic::Trash2, "La corbeille est vide".into(), String::new()),
            (_, Loc::Recents) => (Ic::Clock, "Aucun fichier récent".into(), String::new()),
            _ => (Ic::Folder, "Ce dossier est vide".into(), String::new()),
        };
        if o.w > 220.0 {
            g.icon(ic, o.cx() - 24.0, y - 30.0, 48.0, p.faint, 1.6);
        }
        g.text(&t, F::Semi, if o.w > 260.0 { 16.0 } else { 12.0 }, r(o.x + 8.0, y + 30.0, o.w - 16.0, 24.0), Al::C, p.sub);
        if !s.is_empty() && o.w > 260.0 {
            g.text(&s, F::Reg, 13.0, r(o.x + 16.0, y + 54.0, o.w - 32.0, 22.0), Al::C, p.faint);
        }
    }

    fn scrollbar(&mut self, g: &Gfx, i: usize, o: R) {
        let (pos, max, a) = {
            let s = &self.tab().at(i).scroll;
            (s.pos, s.max, s.bar)
        };
        if max <= 0.0 {
            return;
        }
        let (y, h) = bar_geom(o.h, max, pos);
        let hv = self.hv(Hit::Bar(i as u8)).max(self.down.as_ref().is_some_and(|d| d.hit == Hit::Bar(i as u8)) as u8 as f32);
        let w = 6.0 + 3.0 * hv;
        let c = if self.dark { rgba(0xFFFFFF, 0.42) } else { rgba(0, 0.36) };
        g.rrect(r(o.right() - w - 3.0, o.y + y, w, h), w / 2.0, c.fade(a * (0.85 + 0.4 * hv)));
        self.reg(r(o.right() - 13.0, o.y + y, 13.0, h), Hit::Bar(i as u8));
    }

    fn dim(&self, e: &Entry) -> f32 {
        if !self.cut.is_empty() && self.cut.contains(&e.path()) || e.hidden() {
            0.45
        } else {
            1.0
        }
    }

    fn draw_icons(&mut self, g: &Gfx, p: &Pal) {
        let o = self.pane_org(0);
        let (cols, _, ch) = self.grid();
        let ap = self.tab().ap;
        let (sp, n) = {
            let q = self.tab().pane();
            (q.scroll.pos, q.rows.len())
        };
        let a = (((sp - self.top() - 8.0) / ch).floor().max(0.0) as usize) * cols;
        let b = ((((sp + self.h) / ch).ceil().max(0.0) as usize + 1) * cols).min(n);
        let ext = CFG.with(|c| c.borrow().ext);
        let ic = self.icon;
        let dt = 1.0 / 60.0;
        let mut pos = std::mem::take(&mut self.tab_mut().pane_mut().pos);
        let first = pos.is_empty();
        let mut seen = std::collections::HashMap::with_capacity(b.saturating_sub(a));
        let drop = self.drop.as_ref().map(|d| d.hit);
        let mut edit = None;
        for i in a..b {
            let (e, sel, foc) = {
                let q = self.tab().pane();
                (q.rows[i].e.clone(), q.sel.contains(&i), q.focus == i)
            };
            let cell = self.item_rect(i);
            // Les icônes glissent vers leur nouvelle place (redimensionnement, tri, suppression).
            let k = hash(&e.path());
            let (mut x, mut y, mut al) = pos.get(&k).copied().unwrap_or((cell.x, cell.y, if first { 1.0 } else { 0.0 }));
            let kk = 1.0 - (-dt * 17.0f32).exp();
            if (x - cell.x).abs() > 0.3 || (y - cell.y).abs() > 0.3 {
                x += (cell.x - x) * kk;
                y += (cell.y - y) * kk;
                self.busy = true;
            } else {
                x = cell.x;
                y = cell.y;
            }
            if al < 1.0 {
                al = (al + 0.09).min(1.0);
                self.busy = true;
            }
            seen.insert(k, (x, y, al));
            let cell = r(o.x + x, o.y + y - sp, cell.w, cell.h);
            let q = r((cell.cx() - ic / 2.0).round(), (cell.y + 8.0).round(), ic, ic);
            let h = Hit::Item(ap as u8, i as u32);
            let tgt_drop = drop == Some(h) && e.is_dir;
            let hot = self.hv(h);
            if sel || tgt_drop {
                g.rrect(q.inset(-5.0), 9.0, if tgt_drop { p.accent.fade(0.30) } else { p.sel });
            } else if hot > 0.0 {
                g.rrect(q.inset(-5.0), 9.0, p.hover.fade(hot * 0.7));
            }
            let op = al * self.dim(&e);
            self.file_icon(g, &e, q, op);
            let lab = e.label(ext);
            let lw = cell.w - 12.0;
            let l = g.sh.layout(&lab, F::Reg, 12.0, Al::C, lw, 2);
            let ly = q.bottom() + 8.0;
            let lr = r(cell.cx() - l.w / 2.0 - 5.0, ly - 1.5, l.w + 10.0, l.h + 3.0);
            let renaming = self.rename.as_ref().is_some_and(|r| r.pane == ap && r.path == e.path());
            if renaming {
                edit = Some((cell.cx(), ly));
            } else {
                if sel {
                    let act = self.active && !self.typing();
                    g.rrect(lr, 5.0, if act { p.accent } else { p.sel });
                }
                let c = if sel && self.active && !self.typing() { rgb(0xFFFFFF) } else { p.text };
                g.layout_at(&l, cell.x + 6.0, ly, c.fade(op.max(0.5)));
                // Capacité libre des disques, comme une étiquette secondaire.
                if e.kind == Kind::Drive && l.lines == 1 {
                    g.text(&format!("{} libres", size_str(e.size)), F::Reg, 10.5, r(cell.x, ly + l.h + 1.0, cell.w, 15.0), Al::C, p.sub);
                }
            }
            if foc {
                self.focus_rect = q;
            }
            let x0 = lr.x.min(q.x - 5.0);
            let hr = r(x0, q.y - 5.0, (lr.right().max(q.right() + 5.0)) - x0, lr.bottom() - q.y + 6.0);
            self.reg(hr, h);
        }
        self.tab_mut().pane_mut().pos = seen;
        pos.clear();
        if let Some((cx, y)) = edit {
            self.draw_rename(g, p, cx, y, true, 0.0);
        }
        self.scrollbar(g, ap, o);
    }

    fn draw_rename(&mut self, g: &Gfx, p: &Pal, x: f32, y: f32, center: bool, maxw: f32) {
        let Some(mut rn) = self.rename.take() else { return };
        let w = (rn.ed.width(g, F::Reg, 12.0) + 14.0).clamp(70.0, if center { 260.0 } else { maxw });
        let q = if center { r(x - w / 2.0, y - 3.0, w, 21.0) } else { r(x, y, w, 21.0) };
        g.rrect(q.inset(-3.0), 7.0, p.accent.fade(0.35));
        g.rrect(q, 4.5, p.field);
        g.stroke(q, 4.5, p.accent, 1.0);
        let b = self.blink.elapsed().as_millis() % 1060 < 560;
        rn.ed.draw(g, F::Reg, 12.0, r(q.x + 5.0, q.y, q.w - 9.0, q.h), p.text, p.accent.fade(0.32), p.accent, b);
        self.reg(q, Hit::RenameEdit);
        self.rename = Some(rn);
    }

    /// Colonnes de la liste : (décalage x, largeur) pour nom, date, taille, type.
    fn list_cols(&self) -> [(f32, f32); 4] {
        let w = self.content().w - 24.0;
        let kind = if w > 620.0 { 150.0 } else { 0.0 };
        let size = if w > 430.0 { 86.0 } else { 0.0 };
        let date = if w > 330.0 { 166.0 } else { 0.0 };
        let name = w - kind - size - date;
        [(12.0, name), (12.0 + name, date), (12.0 + name + date, size), (12.0 + name + date + size, kind)]
    }

    fn draw_list(&mut self, g: &Gfx, p: &Pal) {
        let o = self.pane_org(0);
        let ap = self.tab().ap;
        let cols = self.list_cols();
        let (sp, n) = {
            let q = self.tab().pane();
            (q.scroll.pos, q.rows.len())
        };
        let a = ((sp - o.y - 4.0) / ROW).floor().max(0.0) as usize;
        let b = (((sp + self.h) / ROW).ceil().max(0.0) as usize + 1).min(n);
        let ext = CFG.with(|c| c.borrow().ext);
        let search = self.tab().search.is_some();
        let drop = self.drop.as_ref().map(|d| d.hit);
        let mut edit = None;
        // Lignes alternées jusqu'en bas, comme dans le Finder.
        let rows = ((self.h + sp) / ROW).ceil().max(0.0) as usize + 1;
        for i in (a..rows.max(b)).filter(|i| i % 2 == 1) {
            g.rrect(r(o.x + 10.0, o.y + 4.0 + i as f32 * ROW - sp, o.w - 20.0, ROW), 6.0, p.stripe);
        }
        for i in a..b {
            let (e, dep, sel, prev, next, foc, open) = {
                let q = self.tab().pane();
                let rw = &q.rows[i];
                (rw.e.clone(), rw.depth as f32, q.sel.contains(&i), i > 0 && q.sel.contains(&(i - 1)), q.sel.contains(&(i + 1)), q.focus == i, rw.e.is_dir && q.open.contains(&rw.e.path()))
            };
            let y = o.y + 4.0 + i as f32 * ROW - sp;
            let row = r(o.x + 10.0, y, o.w - 20.0, ROW);
            let h = Hit::Item(ap as u8, i as u32);
            let on = sel && self.active && !self.typing();
            if sel {
                // Les lignes voisines sélectionnées forment un seul bloc arrondi.
                let c = if on { p.accent } else { p.sel };
                g.clip(row);
                g.rrect(r(row.x, row.y - if prev { 10.0 } else { 0.0 }, row.w, row.h + if prev { 10.0 } else { 0.0 } + if next { 10.0 } else { 0.0 }), 6.0, c);
                g.unclip();
            } else {
                let hv = self.hv(h);
                if hv > 0.0 {
                    g.rrect(row, 6.0, p.hover.fade(hv * 0.8));
                }
            }
            if drop == Some(h) && e.is_dir {
                g.rrect(row, 6.0, p.accent.fade(0.22));
                g.stroke(row, 6.0, p.accent, 1.5);
            }
            let (tc, sc) = if on { (rgb(0xFFFFFF), rgba(0xFFFFFF, 0.78)) } else { (p.text, p.sub) };
            let op = self.dim(&e);
            let x = o.x + cols[0].0 + 4.0 + dep * 18.0;
            self.reg(row, h);
            if e.is_dir && !search && e.kind == Kind::Folder {
                let id = Hit::Tri(i as u32);
                let key = hash(&e.path());
                let t = {
                    let pn = self.tab_mut().pane_mut();
                    let v = pn.pos.entry(key).or_insert((open as u8 as f32, 0.0, 0.0));
                    let mv = near(&mut v.0, open as u8 as f32, 20.0, 1.0 / 60.0);
                    let r = v.0;
                    self.busy |= mv;
                    r
                };
                g.icon_rot(Ic::ChevronRight, x + 8.0, row.cy(), 13.0, sc, 2.0, t * std::f32::consts::FRAC_PI_2);
                self.reg(r(x - 2.0, y, 20.0, ROW), id);
            }
            let iq = r((x + 19.0).round(), (row.cy() - 9.5).round(), 19.0, 19.0);
            self.file_icon(g, &e, iq, op);
            if foc {
                self.focus_rect = iq;
            }
            let nx = iq.right() + 7.0;
            let nw = o.x + cols[0].0 + cols[0].1 - nx - 12.0;
            if self.rename.as_ref().is_some_and(|r| r.path == e.path()) {
                edit = Some((nx - 6.0, row.cy() - 10.5, nw + 6.0));
            } else {
                let lab = e.label(ext);
                let w = g.text(&lab, F::Reg, 13.0, r(nx, y, nw, ROW), Al::L, tc.fade(op.max(0.5)));
                if search {
                    let d = e.dir.rsplit('\\').next().unwrap_or("").to_string();
                    let x = nx + w.min(nw) + 10.0;
                    let rw = nx + nw - x;
                    if rw > 50.0 {
                        g.text(&format!("— {d}"), F::Reg, 11.5, r(x, y, rw, ROW), Al::L, sc.fade(0.8));
                    }
                }
            }
            for (j, c) in cols.iter().enumerate().skip(1) {
                if c.1 <= 0.0 {
                    continue;
                }
                let s = match j {
                    1 => date_str(e.mtime),
                    2 if e.kind == Kind::Drive => format!("{} libres", size_str(e.size)),
                    2 if e.is_dir => "--".into(),
                    2 => size_str(e.size),
                    _ => kind_label(e.kind, &e.ext),
                };
                let q = if j == 2 { r(o.x + c.0, y, c.1 - 14.0, ROW) } else { r(o.x + c.0 + 8.0, y, c.1 - 14.0, ROW) };
                g.text(&s, F::Reg, 12.0, q, if j == 2 { Al::R } else { Al::L }, sc);
            }
        }
        if let Some((x, y, w)) = edit {
            self.draw_rename(g, p, x, y, false, w.max(80.0));
        }
        self.scrollbar(g, ap, o);
    }

    fn draw_columns(&mut self, g: &Gfx, p: &Pal) {
        let c = self.content();
        let n = self.tab().panes.len();
        let grow = ease(self.tab().grow);
        let drop = self.drop.as_ref().map(|d| d.hit);
        let ext = CFG.with(|c| c.borrow().ext);
        let mut edit = None;
        for pi in 0..n {
            let mut o = self.pane_org(pi);
            if pi + 1 == n && pi > 0 {
                o.x -= (1.0 - grow) * 22.0; // la nouvelle colonne se déploie
            }
            if o.right() < c.x || o.x > c.right() {
                continue;
            }
            let fade = if pi + 1 == n && pi > 0 { grow } else { 1.0 };
            self.reg(r(o.x, 0.0, o.w, self.h), Hit::Bg(pi as u8));
            g.clip(r(o.x, 0.0, o.w, self.h));
            let (sp, cnt) = {
                let q = &self.tab().panes[pi];
                (q.scroll.pos, q.rows.len())
            };
            let a = ((sp - o.y - 4.0) / ROW).floor().max(0.0) as usize;
            let b = (((sp + self.h) / ROW).ceil().max(0.0) as usize + 1).min(cnt);
            for i in a..b {
                let (e, sel, foc) = {
                    let q = &self.tab().panes[pi];
                    (q.rows[i].e.clone(), q.sel.contains(&i), q.focus == i)
                };
                let row = r(o.x + 7.0, o.y + 4.0 + i as f32 * ROW - sp, o.w - 15.0, ROW);
                let h = Hit::Item(pi as u8, i as u32);
                let on = sel && pi == self.tab().ap && self.active && !self.typing();
                if sel {
                    g.rrect(row, 6.0, if on { p.accent } else { p.sel });
                } else if self.hv(h) > 0.0 {
                    g.rrect(row, 6.0, p.hover.fade(self.hv(h)));
                }
                if drop == Some(h) && e.is_dir {
                    g.rrect(row, 6.0, p.accent.fade(0.22));
                    g.stroke(row, 6.0, p.accent, 1.5);
                }
                let tc = if on { rgb(0xFFFFFF) } else { p.text };
                let iq = r(row.x + 7.0, (row.cy() - 9.5).round(), 19.0, 19.0);
                let op = self.dim(&e);
                self.file_icon(g, &e, iq, fade * op);
                if foc && pi == self.tab().ap {
                    self.focus_rect = iq;
                }
                let nw = row.right() - iq.right() - if e.is_dir { 28.0 } else { 12.0 };
                if self.rename.as_ref().is_some_and(|r| r.path == e.path()) {
                    edit = Some((iq.right() + 1.0, row.cy() - 10.5, row.right() - iq.right() - 4.0));
                } else {
                    let lab = e.label(ext);
                    g.text(&lab, F::Reg, 13.0, r(iq.right() + 7.0, row.y, nw, ROW), Al::L, tc.fade(fade * op.max(0.5)));
                }
                if e.is_dir {
                    g.icon(Ic::ChevronRight, row.right() - 17.0, row.cy() - 6.0, 12.0, if on { rgba(0xFFFFFF, 0.9) } else { p.faint }, 2.0);
                }
                self.reg(row, h);
            }
            let vo = r(o.x, o.y, o.w - 1.0, o.h);
            self.draw_empty(g, p, pi, vo);
            g.unclip();
            let px = 1.0 / self.scale;
            g.rect(r(o.right() - px, self.top(), px, o.h), p.line);
            self.scrollbar(g, pi, vo);
        }
        if let Some((x, y, w)) = edit {
            self.draw_rename(g, p, x, y, false, w.max(80.0));
        }
        if let Some(e) = self.preview_entry() {
            let o = self.pane_org(n);
            let o = r(o.x, o.y, (c.right() - o.x).max(300.0), o.h);
            let ph = (o.h * 0.5).clamp(120.0, 360.0);
            self.draw_preview(g, p, &e, r(o.x + 24.0, o.y + 20.0, o.w - 48.0, ph), 0.0);
            self.draw_info(g, p, &e, r(o.x + 24.0, o.y + ph + 36.0, o.w - 48.0, 200.0));
        }
    }

    fn draw_info(&mut self, g: &Gfx, p: &Pal, e: &Entry, q: R) {
        let l = g.sh.layout(&e.name, F::Semi, 15.0, Al::L, q.w, 2);
        g.layout_at(&l, q.x, q.y, p.text);
        let mut y = q.y + l.h + 3.0;
        let sub = if e.kind == Kind::Drive {
            format!("{} libres sur {}", size_str(e.size), size_str(e.total))
        } else if e.is_dir {
            kind_label(e.kind, "")
        } else {
            format!("{} – {}", kind_label(e.kind, &e.ext), size_str(e.size))
        };
        g.text(&sub, F::Reg, 12.0, r(q.x, y, q.w, 18.0), Al::L, p.sub);
        y += 30.0;
        let mut rows = vec![];
        if e.ctime > 0 {
            rows.push(("Création", date_str(e.ctime)));
        }
        if e.mtime > 0 {
            rows.push(("Modification", date_str(e.mtime)));
        }
        if e.kind == Kind::Image {
            if let Some(Pr::Img(_, w, h, _)) = self.preview(g, e) {
                rows.push(("Dimensions", format!("{w} × {h}")));
            }
        }
        if !rows.is_empty() {
            g.text("Informations", F::Semi, 12.0, r(q.x, y, q.w, 18.0), Al::L, p.text);
            y += 23.0;
        }
        for (a, b) in rows {
            g.text(a, F::Reg, 12.0, r(q.x, y, q.w, 18.0), Al::L, p.sub);
            g.text(&b, F::Reg, 12.0, r(q.x + 90.0, y, q.w - 90.0, 18.0), Al::R, p.text);
            y += 21.0;
            g.rect(r(q.x, y - 2.0, q.w, 1.0 / self.scale), p.line);
        }
    }

    fn draw_gallery(&mut self, g: &Gfx, p: &Pal) {
        let c = self.content();
        let top = self.top();
        let ap = self.tab().ap;
        let fy = self.h - BB - FILM;
        let cur = self.tab().pane().cur().cloned();
        if let Some(e) = &cur {
            let info = if c.w > 700.0 { 250.0 } else { 0.0 };
            let q = r(c.x + 30.0, top + 18.0, c.w - 60.0 - info, fy - top - 44.0);
            self.focus_rect = q;
            self.draw_preview(g, p, e, q, 0.0);
            let i = self.tab().pane().focus as u32;
            self.reg(q, Hit::Item(ap as u8, i));
            if info > 0.0 {
                let x = c.right() - info;
                g.rect(r(x, top, 1.0 / self.scale, fy - top), p.line);
                self.draw_info(g, p, e, r(x + 20.0, top + 24.0, info - 40.0, 200.0));
            }
        }
        g.rect(r(c.x, fy, c.w, 1.0 / self.scale), p.line);
        let n = self.tab().pane().rows.len();
        let sp = self.tab().film.pos;
        // Moins d'éléments que de place : la pellicule est centrée.
        let x0 = c.x + ((c.w - n as f32 * 78.0) / 2.0).max(12.0);
        let a = ((sp - 12.0) / 78.0).floor().max(0.0) as usize;
        let b = (((sp + c.w) / 78.0).ceil().max(0.0) as usize + 1).min(n);
        for i in a..b {
            let (e, sel) = {
                let q = self.tab().pane();
                (q.rows[i].e.clone(), q.sel.contains(&i))
            };
            let q = r(x0 + i as f32 * 78.0 - sp, fy + 9.0, 78.0, 78.0);
            let h = Hit::Item(ap as u8, i as u32);
            if sel {
                g.rrect(q.inset(2.0), 9.0, p.sel);
                g.stroke(q.inset(2.0), 9.0, p.accent, 2.0);
            } else if self.hv(h) > 0.0 {
                g.rrect(q.inset(2.0), 9.0, p.hover.fade(self.hv(h)));
            }
            self.file_icon(g, &e, q.inset(8.0), self.dim(&e));
            self.reg(q, h);
        }
    }

    // ---------- habillage ----------
    fn capsule(&self, g: &Gfx, p: &Pal, q: R) {
        g.shadow(q, q.h / 2.0, 5.0, 1.4, if self.dark { 0.28 } else { 0.10 });
        g.rrect(q, q.h / 2.0, p.ctl);
        g.stroke(q, q.h / 2.0, p.ctl_line, 0.0);
    }
    fn tool(&mut self, g: &Gfx, p: &Pal, q: R, ic: Ic, h: Hit, on: bool) {
        let v = self.hv(h);
        if on && v > 0.0 {
            let c = if self.down_on(h) { p.press } else { p.hover };
            g.rrect(q.inset(3.0), (q.h - 6.0) / 2.0, c.fade(v));
        }
        let s = 17.0;
        g.icon(ic, q.cx() - s / 2.0, q.cy() - s / 2.0, s, if on { p.text.fade(0.88) } else { p.faint.fade(0.7) }, 1.7);
        if on {
            self.reg(q, h);
        }
    }

    fn draw_chrome(&mut self, g: &Gfx, p: &Pal, fade: f32) {
        let c = self.content();
        let top = self.top();
        let px = 1.0 / self.scale;
        // Bandeau supérieur : verre dépoli dès que du contenu passe dessous.
        let list = self.tab().shown() == View::List;
        let th = top + if list { HEAD } else { 0.0 };
        let under = match self.tab().shown() {
            View::Gallery => 0.0,
            View::Columns => self.tab().panes.iter().map(|p| p.scroll.pos).fold(0.0, f32::max),
            _ => self.tab().pane().scroll.pos,
        };
        let u = (under / 14.0).clamp(0.0, 1.0);
        let bar = r(c.x, 0.0, c.w, th);
        g.rect(bar, p.bg);
        g.glass(bar, 0.0, 0, p.bar, fade);
        self.reg(bar, Hit::None);
        g.rect(r(c.x, th - px, c.w, px), p.line.fade(if list { 1.0 } else { u }));
        // Bandeau inférieur.
        let bb = r(c.x, self.h - BB, c.w, BB);
        g.rect(bb, p.bg);
        g.glass(bb, 0.0, 0, p.bar, fade);
        self.reg(bb, Hit::None);
        g.rect(r(c.x, bb.y, c.w, px), p.line);

        if list {
            self.draw_head(g, p, r(c.x, top, c.w, HEAD));
        }
        if self.tabs_t > 0.01 {
            self.draw_tabs(g, p, r(c.x, TB, c.w, TABS * self.tabs_t));
        }
        self.draw_toolbar(g, p, c);
        self.draw_status(g, p, bb);
        self.draw_side(g, p);
    }

    fn draw_head(&mut self, g: &Gfx, p: &Pal, q: R) {
        let cols = self.list_cols();
        let (s, d) = (self.tab().sort, self.tab().desc);
        for (i, (l, k)) in [("Nom", Sort::Name), ("Date de modification", Sort::Date), ("Taille", Sort::Size), ("Type", Sort::Kind)].iter().enumerate() {
            let (x, w) = cols[i];
            if w <= 0.0 {
                continue;
            }
            let h = Hit::Head(i as u8);
            let cq = r(q.x + x, q.y, w, q.h);
            let on = s == *k;
            let pad = if i == 0 { 23.0 } else { 8.0 };
            let c = if on { p.text } else { p.sub.mix(p.text, self.hv(h) * 0.6) };
            let tw = g.sh.measure(l, F::Med, 11.5);
            let tx = if i == 2 { cq.right() - 14.0 - tw } else { cq.x + pad };
            g.text(l, if on { F::Semi } else { F::Med }, 11.5, r(tx, q.y, tw + 14.0, q.h), Al::L, c);
            if on {
                let ax = if i == 2 { tx - 15.0 } else { tx + tw + 5.0 };
                g.icon(if d { Ic::ChevronDown } else { Ic::ChevronUp }, ax, q.cy() - 5.5, 11.0, p.sub, 1.8);
            }
            if i > 0 {
                g.rect(r(cq.x, q.y + 6.0, 1.0 / self.scale, q.h - 12.0), p.line);
            }
            self.reg(cq, h);
        }
    }

    fn draw_tabs(&mut self, g: &Gfx, p: &Pal, q: R) {
        let n = self.tabs.len();
        g.clip(q);
        let y = q.bottom() - TABS + 2.0;
        let track = r(q.x + 10.0, y, q.w - 20.0 - 32.0, 26.0);
        g.rrect(track, 13.0, p.hover);
        let w = track.w / n as f32;
        for i in 0..n {
            let t = r(track.x + i as f32 * w, y, w, 26.0);
            let h = Hit::Tab(i as u16);
            let cur = i == self.cur;
            if cur {
                let b = t.inset(1.5);
                g.shadow(b, 11.5, 3.0, 1.0, if self.dark { 0.3 } else { 0.14 });
                g.rrect(b, 11.5, if self.dark { rgb(0x58585D) } else { rgb(0xFFFFFF) });
            } else if self.hv(h) > 0.0 {
                g.rrect(t.inset(1.5), 11.5, p.hover.fade(self.hv(h)));
            }
            if self.drop.as_ref().is_some_and(|d| d.hit == h) {
                g.stroke(t.inset(1.5), 11.5, p.accent, 2.0);
            }
            let s = self.tabs[i].loc().title();
            g.text(&s, F::Med, 12.0, r(t.x + 26.0, y, t.w - 52.0, 26.0), Al::C, if cur { p.text } else { p.sub });
            self.reg(t, h);
            let xh = Hit::TabX(i as u16);
            let v = self.hv(h).max(self.hv(xh));
            if v > 0.0 {
                let b = r(t.x + 7.0, y + 5.0, 16.0, 16.0);
                g.rrect(b, 5.0, p.press.fade(self.hv(xh)));
                g.icon(Ic::X, b.x + 2.5, b.y + 2.5, 11.0, p.sub.fade(v), 1.8);
                self.reg(b, xh);
            }
        }
        let a = r(q.right() - 36.0, y, 26.0, 26.0);
        g.rrect(a, 13.0, p.hover.mix(p.press, self.hv(Hit::TabAdd)));
        g.icon(Ic::Plus, a.x + 6.0, a.y + 6.0, 14.0, p.text.fade(0.8), 1.8);
        self.reg(a, Hit::TabAdd);
        g.unclip();
    }

    fn draw_toolbar(&mut self, g: &Gfx, p: &Pal, c: R) {
        let y = 11.0;
        let hgt = 32.0;
        // Barre latérale masquée : les boutons de fenêtre prennent place ici.
        let mut x = c.x + 10.0 + (1.0 - self.side_t) * 112.0;
        let (cb, cf) = (!self.tab().back.is_empty(), !self.tab().fwd.is_empty());
        let nav = r(x, y, 70.0, hgt);
        self.capsule(g, p, nav);
        g.rect(r(nav.cx(), y + 9.0, 1.0 / self.scale, hgt - 18.0), p.line);
        self.tool(g, p, r(x, y, 35.0, hgt), Ic::ChevronLeft, Hit::Back, cb);
        self.tool(g, p, r(x + 35.0, y, 35.0, hgt), Ic::ChevronRight, Hit::Fwd, cf);
        x += 84.0;

        // De droite à gauche : recherche, actions, présentation.
        let open = ease(self.search_w);
        let room = c.w - 84.0 - 10.0 - (1.0 - self.side_t) * 112.0;
        let full = if room > 640.0 { 200.0 } else { 32.0 };
        let wide = (room * 0.42).clamp(170.0, 260.0);
        let sw = full + (wide - full) * open;
        let sq = r(c.right() - 12.0 - sw, y, sw, hgt);
        self.capsule(g, p, sq);
        if self.search_on {
            g.stroke(sq.inset(-2.5), hgt / 2.0 + 2.5, p.accent.fade(0.45 * open), 3.0);
        }
        let hvs = self.hv(Hit::Search);
        if !self.search_on && hvs > 0.0 {
            g.rrect(sq, hgt / 2.0, p.hover.fade(hvs * 0.6));
        }
        g.icon(Ic::Search, sq.x + 8.5, sq.y + 8.5, 15.0, p.sub, 1.8);
        self.reg(sq, Hit::Search);
        if sw > 90.0 {
            let tq = r(sq.x + 30.0, sq.y, sq.w - 30.0 - 26.0, sq.h);
            let blink = self.search_on && self.blink.elapsed().as_millis() % 1060 < 560;
            if self.tab().query.t.is_empty() {
                g.text("Rechercher", F::Reg, 13.0, tq, Al::L, p.faint);
            }
            let (on, sel) = (self.search_on, p.accent.fade(0.3));
            let q = &mut self.tab_mut().query;
            q.draw(g, F::Reg, 13.0, tq, p.text, if on { sel } else { rgba(0, 0.0) }, p.accent, blink);
            if !q.t.is_empty() {
                let b = r(sq.right() - 25.0, sq.y + 8.0, 16.0, 16.0);
                g.circle(b.cx(), b.cy(), 7.5, p.faint.fade(0.7 + 0.3 * self.hv(Hit::SearchX)));
                g.icon(Ic::X, b.x + 3.5, b.y + 3.5, 9.0, p.bg, 1.8);
                self.reg(b, Hit::SearchX);
            }
        }
        let mut rx = sq.x - 10.0;
        let acts = r(rx - 105.0, y, 105.0, hgt);
        self.capsule(g, p, acts);
        self.tool(g, p, r(acts.x, y, 35.0, hgt), Ic::ArrowUpDown, Hit::SortBtn, true);
        let can = self.tab().loc().dir().is_some();
        self.tool(g, p, r(acts.x + 35.0, y, 35.0, hgt), Ic::FolderPlus, Hit::NewBtn, can);
        self.tool(g, p, r(acts.x + 70.0, y, 35.0, hgt), Ic::Ellipsis, Hit::MoreBtn, true);
        rx = acts.x - 10.0;
        let vw = 35.0 * 4.0;
        let vq = r(rx - vw, y, vw, hgt);
        self.capsule(g, p, vq);
        // La pastille glisse d'une présentation à l'autre.
        let pill = r(vq.x + 3.0 + self.seg * 35.0, y + 3.0, 29.0, hgt - 6.0);
        g.rrect(pill, 13.0, p.press);
        for (i, ic) in [Ic::LayoutGrid, Ic::List, Ic::Columns3, Ic::GalleryThumbnails].into_iter().enumerate() {
            self.tool(g, p, r(vq.x + 35.0 * i as f32, y, 35.0, hgt), ic, Hit::View(i as u8), true);
        }
        let tw = vq.x - 12.0 - x;
        if tw > 30.0 {
            let t = if let (Some(_), Loc::Dir(_) | Loc::Recents | Loc::Apps | Loc::Trash | Loc::Computer) = (&self.tab().search, self.tab().loc()) {
                format!("Recherche dans « {} »", self.tab().loc().title())
            } else {
                match self.tab().loc() {
                    // Le libellé d'un disque vient du cache pour ne jamais bloquer l'affichage.
                    Loc::Dir(d) if d.len() <= 3 => self.crumbs().pop().map(|x| x.1).unwrap_or_default(),
                    l => l.title(),
                }
            };
            g.text(&t, F::Disp, 15.5, r(x, y, tw, hgt), Al::L, p.text);
        }
    }

    fn draw_status(&mut self, g: &Gfx, p: &Pal, q: R) {
        let (n, k, size, only_files, free, busy) = {
            let pn = if self.tab().columns() && self.tab().pane().sel.is_empty() { self.tab().panes.last().unwrap() } else { self.tab().pane() };
            let k = pn.sel.len();
            let (mut s, mut of) = (0u64, k > 0);
            if k < 5000 {
                for i in &pn.sel {
                    if let Some(rw) = pn.rows.get(*i) {
                        of &= !rw.e.is_dir;
                        s += rw.e.size;
                    }
                }
            }
            (pn.rows.len(), k, s, of, pn.free, pn.loading && matches!(pn.loc, Loc::Search(..)))
        };
        let pl = |n: usize| if n > 1 { "éléments" } else { "élément" };
        let mut s = if k > 0 { format!("{k} sur {n} sélectionné{}", if k > 1 { "s" } else { "" }) } else { format!("{n} {}", pl(n)) };
        if only_files && self.tab().loc() != &Loc::Apps {
            s += &format!(", {}", size_str(size));
        } else if let (Some(f), 0) = (free, k) {
            s += &format!(", {} disponibles", size_str(f));
        }
        let icons = self.tab().shown() == View::Icons;
        let mut rx = q.right() - 14.0;
        if icons && q.w > 520.0 {
            let sl = r(rx - 86.0, q.y, 86.0, q.h);
            let t = (CFG.with(|c| c.borrow().icon) - 40.0) / 136.0;
            g.rrect(r(sl.x + 8.0, q.cy() - 1.5, sl.w - 16.0, 3.0), 1.5, p.press);
            g.rrect(r(sl.x + 8.0, q.cy() - 1.5, (sl.w - 16.0) * t, 3.0), 1.5, p.accent.fade(0.9));
            let kx = sl.x + 8.0 + (sl.w - 16.0) * t;
            g.shadow(r(kx - 6.0, q.cy() - 6.0, 12.0, 12.0), 6.0, 3.0, 1.0, 0.3);
            g.circle(kx, q.cy(), 6.0 + self.hv(Hit::Slider) * 0.7, rgb(0xFFFFFF));
            self.reg(sl, Hit::Slider);
            rx = sl.x - 12.0;
        }
        let tw = g.sh.measure(&s, F::Reg, 11.5).min(q.w * 0.5) + 2.0;
        g.text(&s, F::Reg, 11.5, r(rx - tw, q.y, tw, q.h), Al::R, p.sub);
        rx -= tw + 14.0;
        if busy {
            let el = self.tab().pane().since.elapsed().as_secs_f32();
            spinner(g, rx - 6.0, q.cy(), 6.0, el, p.sub, 1.0);
            self.busy = true;
            rx -= 22.0;
        }
        // Fil d'Ariane : les premiers segments disparaissent si la place manque.
        let cr = self.crumbs();
        let ws: Vec<f32> = cr.iter().map(|c| g.sh.measure(&c.1, F::Reg, 11.5).min(170.0) + 21.0).collect();
        let avail = rx - q.x - 14.0;
        let mut st = 0;
        while st + 1 < cr.len() && ws[st..].iter().sum::<f32>() + 14.0 * (cr.len() - st) as f32 > avail {
            st += 1
        }
        let mut x = q.x + 14.0;
        for i in st..cr.len() {
            let w = ws[i].min(rx - x);
            if w < 30.0 {
                break;
            }
            let h = Hit::Seg(i as u16);
            let b = r(x, q.y, w, q.h);
            let last = i + 1 == cr.len();
            let kind = if parent_none(&cr[i].0) { Kind::Drive } else { Kind::Folder };
            let mut e = Entry::new("".into(), String::new(), true);
            e.kind = kind;
            if let Loc::Dir(d) = &cr[i].0 {
                e.full = Some(d.clone());
            }
            if let Loc::Dir(_) = cr[i].0 {
                if let Some(b2) = self.art(g, &e, 15.0) {
                    g.image(&b2, r(x, q.cy() - 7.5, 15.0, 15.0), 1.0);
                }
            } else {
                g.icon(loc_icon(&cr[i].0), x + 1.0, q.cy() - 6.5, 13.0, p.sub, 1.7);
            }
            g.text(&cr[i].1, F::Reg, 11.5, r(x + 19.0, q.y, w - 19.0, q.h), Al::L, p.sub.mix(p.text, if last { 0.6 } else { self.hv(h) }));
            self.reg(b, h);
            x += w;
            if !last {
                g.icon(Ic::ChevronRight, x + 2.0, q.cy() - 5.0, 10.0, p.faint, 1.9);
                x += 14.0;
            }
        }
    }

    fn draw_side(&mut self, g: &Gfx, p: &Pal) {
        let t = self.side_t;
        let w = CFG.with(|c| c.borrow().side_w).min(self.w * 0.45);
        let q = r(8.0 - (1.0 - t) * (w + 26.0), 8.0, w, self.h - 16.0);
        if t > 0.005 {
            g.shadow(q, 13.0, 9.0, 2.0, if self.dark { 0.34 } else { 0.13 });
            let (win, mon) = crate::win_origin(self.hwnd, self.scale);
            g.rrect(q, 13.0, if self.dark { rgb(0x2A2A2E) } else { rgb(0xF3F4F7) });
            g.wallpaper(q, 13.0, win, mon, 1.0);
            g.rrect(q, 13.0, p.side);
            g.stroke(q, 13.0, if self.dark { rgba(0xFFFFFF, 0.10) } else { rgba(0xFFFFFF, 0.85) }, 1.0);
            g.stroke(q.inset(-0.5), 13.5, rgba(0, if self.dark { 0.4 } else { 0.07 }), 0.0);
            self.reg(q, Hit::SideBg);
            let maj = crate::maj::version();
            let list = r(q.x, q.y + 44.0, q.w, q.h - 46.0 - if maj.is_some() { 46.0 } else { 0.0 });
            if maj.is_some() {
                let b = r(q.x + 10.0, q.bottom() - 42.0, q.w - 20.0, 32.0);
                let mut c = p.accent.mix(rgb(0xFFFFFF), 0.12 * self.hv(Hit::Maj));
                if self.down_on(Hit::Maj) {
                    c = c.mix(rgb(0), 0.15);
                }
                match crate::maj::progress() {
                    Some(n) => {
                        g.rrect(b, 9.0, p.accent.fade(0.45));
                        g.clip(r(b.x, b.y, b.w * n as f32 / 100.0, b.h));
                        g.rrect(b, 9.0, p.accent);
                        g.unclip();
                        g.text(&format!("Téléchargement {n} %"), F::Semi, 13.0, b, Al::C, rgb(0xFFFFFF));
                    }
                    None => {
                        g.rrect(b, 9.0, c);
                        g.icon(Ic::CircleArrowDown, b.x + 11.0, b.cy() - 8.0, 16.0, rgb(0xFFFFFF), 1.9);
                        g.text("Mettre à jour", F::Semi, 13.0, r(b.x + 22.0, b.y, b.w - 24.0, b.h), Al::C, rgb(0xFFFFFF));
                    }
                }
                self.reg(b, Hit::Maj);
            }
            g.clip(list);
            let mut y = list.y - self.side_scroll.pos;
            let cur = self.tab().loc().clone();
            let drop = self.drop.as_ref().map(|d| d.hit);
            let side = std::mem::take(&mut self.side);
            // L'emplacement actif est l'entrée exacte, une seule fois.
            let act = side.iter().position(|s| matches!(s, Side::Item { loc, .. } if *loc == cur));
            for (i, s) in side.iter().enumerate() {
                match s {
                    Side::Head(l) => {
                        g.text(l, F::Semi, 11.0, r(q.x + 18.0, y + 9.0, q.w - 30.0, 18.0), Al::L, p.faint.mix(p.sub, 0.5));
                        y += 30.0;
                    }
                    Side::Item { label, icon, eject, .. } => {
                        let b = r(q.x + 9.0, y, q.w - 18.0, 28.0);
                        let h = Hit::Side(i as u16);
                        if y > -40.0 && y < self.h {
                            let on = act == Some(i);
                            if on {
                                g.rrect(b, 8.0, if self.dark { rgba(0xFFFFFF, 0.14) } else { rgba(0, 0.085) });
                            } else if self.hv(h) > 0.0 {
                                g.rrect(b, 8.0, p.hover.fade(self.hv(h) * 0.75));
                            }
                            if drop == Some(h) {
                                g.rrect(b, 8.0, p.accent.fade(0.2));
                                g.stroke(b, 8.0, p.accent, 1.5);
                            }
                            g.icon(*icon, b.x + 9.0, b.cy() - 8.0, 16.0, p.accent, 1.65);
                            g.text(label, F::Reg, 13.0, r(b.x + 33.0, b.y, b.w - 40.0 - if *eject { 20.0 } else { 0.0 }, b.h), Al::L, p.text);
                            let vis = r(b.x, b.y.max(list.y), b.w, b.bottom().min(list.bottom()) - b.y.max(list.y));
                            self.reg(vis, h);
                            if *eject {
                                let eh = Hit::SideEject(i as u16);
                                g.icon(Ic::Eject, b.right() - 22.0, b.cy() - 6.5, 13.0, p.sub.mix(p.text, self.hv(eh)), 1.7);
                                self.reg(r(b.right() - 28.0, b.y, 26.0, b.h), eh);
                            }
                        }
                        y += 29.0;
                    }
                }
            }
            self.side = side;
            g.unclip();
            let mx = self.side_scroll.max;
            if mx > 0.0 {
                let (by, bh) = bar_geom(list.h, mx, self.side_scroll.pos);
                g.rrect(r(q.right() - 8.0, list.y + by, 5.0, bh), 2.5, (if self.dark { rgba(0xFFFFFF, 0.4) } else { rgba(0, 0.3) }).fade(self.side_scroll.bar));
            }
            self.reg(r(q.right() - 3.0, 0.0, 10.0, self.h), Hit::SideEdge);
        }
        // Feux de circulation : ancrés à la fenêtre, donc toujours au même endroit.
        let (tx, ty) = (27.0, 28.0);
        let grp = [Hit::Close, Hit::Min, Hit::Max].iter().map(|h| self.hv(*h)).fold(0.0, f32::max);
        for (i, (h, col, gl)) in [(Hit::Close, 0xFF5F57, 0x7A1712), (Hit::Min, 0xFEBC2E, 0x8A5A05), (Hit::Max, 0x28C840, 0x0B5F17)].into_iter().enumerate() {
            let x = tx + i as f32 * 21.0;
            let mut c = rgb(col);
            if !self.active && grp < 0.05 {
                c = if self.dark { rgb(0x55555A) } else { rgb(0xCFCFD3) };
            }
            if self.down_on(h) {
                c = c.mix(rgb(0), 0.2);
            }
            g.circle(x, ty, 6.6, c);
            g.stroke(r(x - 6.6, ty - 6.6, 13.2, 13.2), 6.6, rgba(0, 0.12), 0.0);
            if grp > 0.0 {
                let k = rgb(gl).fade(grp);
                match i {
                    0 => g.icon(Ic::X, x - 5.5, ty - 5.5, 11.0, k, 1.35),
                    1 => g.icon(Ic::Minus, x - 5.5, ty - 5.5, 11.0, k, 1.35),
                    _ => g.icon(if self.maxed { Ic::Minus } else { Ic::Plus }, x - 5.5, ty - 5.5, 11.0, k, 1.35),
                }
            }
            self.reg(r(x - 10.5, ty - 11.0, 21.0, 22.0), h);
        }
        let bx = 8.0 + (w - 36.0) * t + (1.0 - t) * 78.0;
        let b = r(bx, 14.0, 28.0, 28.0);
        let v = self.hv(Hit::SideToggle);
        g.rrect(b, 8.0, p.hover.fade(v));
        g.icon(Ic::PanelLeft, b.x + 6.0, b.y + 6.0, 16.0, p.sub.mix(p.text, 0.3 + 0.5 * v), 1.7);
        self.reg(b, Hit::SideToggle);
    }

    // ---------- par-dessus ----------
    fn draw_overlays(&mut self, g: &Gfx, p: &Pal) {
        let all = r(0.0, 0.0, self.w, self.h);
        if self.ql.is_some() {
            self.reg(all, Hit::Scrim);
            self.draw_ql(g, p);
        }
        if let Some((mut ed, t)) = self.go.take() {
            self.reg(all, Hit::Scrim);
            g.rect(all, rgba(0, 0.10 * t));
            let w = (self.w - 80.0).min(600.0);
            let q = r((self.w - w) / 2.0, self.h * 0.26 - (1.0 - t) * 12.0, w, 58.0);
            g.shadow(q, 20.0, 34.0, 14.0, 0.34 * t);
            g.glass(q, 20.0, 1, p.menu, t);
            g.stroke(q, 20.0, if self.dark { rgba(0xFFFFFF, 0.16) } else { rgba(0xFFFFFF, 0.8) }, 1.0);
            g.stroke(q.inset(-0.5), 20.5, rgba(0, 0.14), 0.0);
            self.reg(q, Hit::Panel);
            g.icon(Ic::Folder, q.x + 20.0, q.cy() - 11.0, 22.0, p.accent.fade(t), 1.7);
            let tq = r(q.x + 56.0, q.y, q.w - 76.0, q.h);
            if ed.t.is_empty() {
                g.text("Aller au dossier…", F::Reg, 17.0, tq, Al::L, p.faint);
            }
            ed.draw(g, F::Reg, 17.0, tq, p.text.fade(t), p.accent.fade(0.3), p.accent, self.blink.elapsed().as_millis() % 1060 < 560);
            self.reg(tq, Hit::GoEdit);
            self.go = Some((ed, t));
        }
        if self.dlg.is_some() {
            self.reg(all, Hit::Panel);
            self.draw_dialog(g, p);
        }
        if self.menu.is_some() {
            if self.menu.as_ref().is_some_and(|m| !m.closing) {
                self.reg(all, Hit::Scrim);
            }
            self.draw_menu(g, p);
        }
    }

    fn draw_menu(&mut self, g: &Gfx, p: &Pal) {
        let m = self.menu.take().unwrap();
        let q = r(m.x, m.y, m.w, menu_h(&m.items));
        let a = m.t;
        if !m.closing {
            g.zoom(q.x, q.y, 0.965 + 0.035 * a);
        }
        g.shadow(q, 11.0, 22.0, 8.0, 0.30 * a);
        // Le flou suit l'échelle de l'écran, pas celle du menu : on le dessine sans zoom.
        g.reset_tf();
        g.glass(q, 11.0, 1, p.menu, a);
        g.stroke(q, 11.0, (if self.dark { rgba(0xFFFFFF, 0.15) } else { rgba(0xFFFFFF, 0.75) }).fade(a), 1.0);
        g.stroke(q.inset(-0.5), 11.5, rgba(0, 0.16 * a), 0.0);
        if !m.closing {
            self.reg(q, Hit::Panel);
        }
        let mut y = q.y + 6.0;
        for (i, it) in m.items.iter().enumerate() {
            let Some(it) = it else {
                g.rect(r(q.x + 14.0, y + 5.0, q.w - 28.0, 1.0 / self.scale), p.line.fade(1.3 * a));
                y += 11.0;
                continue;
            };
            let b = r(q.x + 5.0, y, q.w - 10.0, 25.0);
            let on = m.sel == Some(i);
            if on {
                g.rrect(b, 7.0, p.accent.fade(a));
            }
            let c = if on { rgb(0xFFFFFF) } else if it.on { p.text } else { p.faint }.fade(a);
            if it.check {
                g.icon(Ic::Check, b.x + 9.0, b.cy() - 7.0, 14.0, c, 2.2);
            } else if let Some(ic) = it.icon {
                g.icon(ic, b.x + 9.0, b.cy() - 7.0, 14.0, c.fade(0.85), 1.6);
            }
            g.text(&it.label, F::Reg, 13.0, r(b.x + 31.0, y, b.w - 40.0, 25.0), Al::L, c);
            if !it.key.is_empty() {
                g.text(it.key, F::Reg, 12.0, r(b.x + 31.0, y, b.w - 41.0, 25.0), Al::R, if on { rgba(0xFFFFFF, 0.75) } else { p.faint }.fade(a));
            }
            if !m.closing {
                self.reg(b, Hit::Menu(i as u16));
            }
            y += 25.0;
        }
        self.menu = Some(m);
    }

    fn draw_dialog(&mut self, g: &Gfx, p: &Pal) {
        let d = self.dlg.take().unwrap();
        let a = d.t;
        g.rect(r(0.0, 0.0, self.w, self.h), rgba(0, 0.22 * a));
        let w = if d.kind == Sheet::Welcome { 400.0 } else { 340.0 };
        let tl = g.sh.layout(&d.title, F::Semi, 15.0, Al::C, w - 48.0, 0);
        let bl = g.sh.layout(&d.text, F::Reg, 13.0, Al::C, w - 56.0, 0);
        let ih = 76.0;
        let h = 24.0 + ih + 12.0 + tl.h + 8.0 + bl.h + 22.0 + 34.0 + 20.0;
        let q = r((self.w - w) / 2.0, (self.h - h) / 2.0 - (1.0 - a) * 10.0, w, h);
        g.shadow(q, 22.0, 40.0, 18.0, 0.40 * a);
        g.glass(q, 22.0, 1, if self.dark { rgba(0x2A2A2E, 0.86) } else { rgba(0xFAFAFC, 0.86) }, a);
        g.stroke(q, 22.0, (if self.dark { rgba(0xFFFFFF, 0.15) } else { rgba(0xFFFFFF, 0.9) }).fade(a), 1.0);
        g.stroke(q.inset(-0.5), 22.5, rgba(0, 0.14 * a), 0.0);
        let mut y = q.y + 24.0;
        let iq = r(q.cx() - ih / 2.0, y, ih, ih);
        match d.kind {
            Sheet::Delete | Sheet::Empty => {
                g.circle(iq.cx(), iq.cy(), 32.0, rgba(0xFF3B30, 0.14 * a));
                g.icon(Ic::Trash2, iq.cx() - 17.0, iq.cy() - 17.0, 34.0, rgb(0xFF3B30).fade(a), 2.2);
            }
            Sheet::Message => {
                g.circle(iq.cx(), iq.cy(), 32.0, rgba(0xFF9F0A, 0.16 * a));
                g.icon(Ic::TriangleAlert, iq.cx() - 17.0, iq.cy() - 18.0, 34.0, rgb(0xFF9F0A).fade(a), 2.2);
            }
            _ => {
                // Logo : dossier sur tuile claire.
                g.shadow(iq, 17.0, 8.0, 3.0, 0.26 * a);
                g.vgrad(iq, 17.0, rgb(0xFDFEFF).fade(a), rgb(0xDCE6F1).fade(a));
                let e = Entry::new("".into(), "x".into(), true);
                if let Some(b) = self.art(g, &e, 52.0) {
                    g.image(&b, r(iq.cx() - 26.0, iq.cy() - 27.0, 52.0, 52.0), a);
                }
            }
        }
        y += ih + 12.0;
        g.layout_at(&tl, q.x + 24.0, y, p.text.fade(a));
        y += tl.h + 8.0;
        g.layout_at(&bl, q.x + 28.0, y, p.sub.fade(a));
        y += bl.h + 22.0;
        let n = d.btns.len() as f32;
        let bw = (w - 40.0 - 10.0 * (n - 1.0)) / n;
        for (i, (l, main)) in d.btns.iter().enumerate() {
            let b = r(q.x + 20.0 + i as f32 * (bw + 10.0), y, bw, 34.0);
            let h = Hit::Btn(i as u8);
            let danger = matches!(d.kind, Sheet::Delete | Sheet::Empty);
            let c = if *main { if danger { rgb(0xFF3B30) } else { p.accent } } else { p.press };
            g.rrect(b, 17.0, c.fade(a));
            let v = self.hv(h);
            g.rrect(b, 17.0, if self.down_on(h) { rgba(0, 0.18) } else { rgba(0xFFFFFF, 0.12 * v) });
            g.text(l, F::Med, 13.0, b, Al::C, if *main { rgb(0xFFFFFF) } else { p.text }.fade(a));
            if !d.closing {
                self.reg(b, h);
            }
        }
        self.dlg = Some(d);
    }

    fn draw_ql(&mut self, g: &Gfx, p: &Pal) {
        let mut ql = self.ql.take().unwrap();
        let t = ql.t;
        let a = (t * 1.6).min(1.0);
        g.rect(r(0.0, 0.0, self.w, self.h), rgba(0, 0.16 * t));
        let pv = self.preview(g, &ql.e);
        let (mw, mh) = (self.w - 90.0, self.h - 90.0);
        let head = 44.0;
        let (w, h) = match &pv {
            Some(Pr::Img(b, ow, _, _)) => {
                let k = ((mw - 16.0) / b.w).min((mh - head - 8.0) / b.h).min((*ow as f32 / b.w / self.scale).max(if *ow < 300 { 1.4 } else { 0.6 }));
                ((b.w * k + 16.0).max(360.0), (b.h * k + head + 8.0).max(220.0))
            }
            Some(Pr::Text(_)) => (mw.min(720.0), mh.min(820.0)),
            None => (mw.min(560.0), mh.min(300.0)),
        };
        let full = r((self.w - w) / 2.0, (self.h - h) / 2.0, w, h);
        let q = if ql.from.w > 0.0 { ql.from.lerp(&full, t) } else { full };
        let rad = 14.0 * (q.w / 200.0).min(1.0);
        g.shadow(q, rad, 40.0, 16.0, 0.42 * a);
        g.glass(q, rad, 1, if self.dark { rgba(0x242427, 0.88) } else { rgba(0xF6F6F8, 0.88) }, a);
        g.stroke(q, rad, (if self.dark { rgba(0xFFFFFF, 0.14) } else { rgba(0xFFFFFF, 0.9) }).fade(a), 1.0);
        g.stroke(q.inset(-0.5), rad + 0.5, rgba(0, 0.18 * a), 0.0);
        self.reg(q, Hit::Panel);
        let k = ((t - 0.35) / 0.65).clamp(0.0, 1.0);
        if q.w > 120.0 {
            g.clip(q);
            let body = r(q.x + 8.0, q.y + head, q.w - 16.0, q.h - head - 8.0);
            let e = ql.e.clone();
            if pv.is_some() {
                ql.scroll.max = self.draw_preview(g, p, &e, body, ql.scroll.pos);
            } else {
                let s = (body.h - 40.0).min(180.0).max(20.0);
                self.file_icon(g, &e, r(body.x + 30.0, body.cy() - s / 2.0 - 6.0, s, s), 1.0);
                let ix = body.x + 30.0 + s + 28.0;
                if body.right() - ix > 90.0 {
                    self.draw_info(g, p, &e, r(ix, body.y + 34.0, body.right() - ix - 22.0, 180.0));
                }
            }
            let xb = r(q.x + 11.0, q.y + 9.0, 26.0, 26.0);
            g.circle(xb.cx(), xb.cy(), 12.0, p.hover.mix(p.press, self.hv(Hit::QlX)).fade(k));
            g.icon(Ic::X, xb.x + 6.5, xb.y + 6.5, 13.0, p.text.fade(0.8 * k), 1.9);
            self.reg(xb, Hit::QlX);
            let bw = 78.0;
            let ob = r(q.right() - bw - 11.0, q.y + 9.0, bw, 26.0);
            g.rrect(ob, 13.0, p.hover.mix(p.press, self.hv(Hit::QlOpen)).fade(k));
            g.text("Ouvrir", F::Med, 12.5, ob, Al::C, p.text.fade(k));
            self.reg(ob, Hit::QlOpen);
            g.text(&e.name, F::Semi, 13.0, r(q.x + 46.0, q.y, q.w - 46.0 - bw - 22.0, head), Al::L, p.text.fade(k));
            g.unclip();
        }
        self.ql = Some(ql);
    }

    fn draw_toast(&mut self, g: &Gfx, _p: &Pal) {
        let Some((s, t)) = &self.toast else { return };
        let e = t.elapsed().as_secs_f32();
        if e > 2.4 {
            self.toast = None;
            return;
        }
        let a = ease(e / 0.28).min(1.0 - ((e - 2.05) / 0.35).clamp(0.0, 1.0));
        let c = self.content();
        let w = g.sh.measure(s, F::Med, 13.0) + 36.0;
        let q = r(c.cx() - w / 2.0, self.h - BB - 54.0 + (1.0 - a) * 14.0, w, 36.0);
        g.shadow(q, 18.0, 16.0, 6.0, 0.28 * a);
        g.rrect(q, 18.0, (if self.dark { rgb(0x4A4A4F) } else { rgb(0x2B2B2E) }).fade(0.95 * a));
        g.text(s, F::Med, 13.0, q, Al::C, rgb(0xFFFFFF).fade(a));
    }
}

pub enum Pr {
    Img(Bmp, u32, u32, f32),
    Text(Rc<str>),
}

fn parent_none(l: &Loc) -> bool {
    matches!(l, Loc::Dir(p) if parent(p).is_none())
}
pub fn loc_icon(l: &Loc) -> Ic {
    match l {
        Loc::Recents => Ic::Clock,
        Loc::Apps => Ic::LayoutGrid,
        Loc::Trash => Ic::Trash2,
        Loc::Computer => Ic::Laptop,
        _ => Ic::Folder,
    }
}

/// Roue d'attente à douze rayons.
fn spinner(g: &Gfx, x: f32, y: f32, rad: f32, t: f32, c: C, op: f32) {
    let n = 8;
    let st = (t * 10.0) as i32;
    for i in 0..n {
        let a = i as f32 / n as f32 * std::f32::consts::TAU;
        let k = ((i - st).rem_euclid(n)) as f32 / n as f32;
        let (s, co) = a.sin_cos();
        let d = rad * 0.72;
        g.circle(x + s * d, y - co * d, rad * 0.19, c.fade((0.2 + 0.8 * k) * op));
    }
}
