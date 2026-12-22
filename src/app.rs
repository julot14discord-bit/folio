//! État d'une fenêtre et comportement (navigation, sélection, clavier, souris, commandes).
use crate::bus::*;
use crate::config::*;
use crate::edit::*;
use crate::fs::*;
use crate::gfx::*;
use crate::icons::Ic;
use crate::ops::{self, Op};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const TB: f32 = 54.0; // barre d'outils
pub const BB: f32 = 30.0; // barre de chemin
pub const TABS: f32 = 34.0;
pub const HEAD: f32 = 26.0; // en-tête de liste
pub const ROW: f32 = 26.0;
pub const COLW: f32 = 232.0;
pub const FILM: f32 = 96.0;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Hit {
    None,
    Close,
    Min,
    Max,
    Side(u16),
    SideEject(u16),
    SideBg,
    SideEdge,
    SideToggle,
    Back,
    Fwd,
    View(u8),
    SortBtn,
    NewBtn,
    MoreBtn,
    Search,
    SearchX,
    Tab(u16),
    TabX(u16),
    TabAdd,
    Item(u8, u32),
    Tri(u32),
    Head(u8),
    Bg(u8),
    Bar(u8),
    Seg(u16),
    Slider,
    Menu(u16),
    Scrim,
    Panel,
    QlX,
    QlOpen,
    Btn(u8),
    GoEdit,
    RenameEdit,
    Maj,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Act {
    Nop,
    Open,
    OpenTab,
    OpenWin,
    OpenWith,
    Look,
    Info,
    Rename,
    Zip,
    Unzip,
    Dup,
    Copy,
    Cut,
    Paste,
    CopyPath,
    Trash,
    Delete,
    Restore,
    EmptyTrash,
    Native,
    NewFolder,
    NewFile,
    Term,
    Refresh,
    SelAll,
    Back,
    Fwd,
    Up,
    View(View),
    Sort(Sort),
    Hidden,
    Ext,
    Theme(u8),
    NewTab,
    CloseTab,
    NextTab(i8),
    NewWin,
    Close,
    Search,
    Go,
    Undo,
    Side,
    AddFav,
    DelFav(u16),
    SideOpen(u16),
    SideTab(u16),
    Eject(u16),
    Replace,
    Unreplace,
    About,
    Explorer,
    Maj,
    Spot,
    SpotKey,
}

pub struct Mi {
    pub label: String,
    pub icon: Option<Ic>,
    pub key: &'static str,
    pub act: Act,
    pub on: bool,
    pub check: bool,
}
pub struct Menu {
    pub items: Vec<Option<Mi>>, // None = séparateur
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub t: f32,
    pub closing: bool,
    pub sel: Option<usize>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Sheet {
    Welcome,
    Delete,
    Empty,
    About,
    Message,
}
pub struct Dialog {
    pub kind: Sheet,
    pub title: String,
    pub text: String,
    pub btns: Vec<(&'static str, bool)>, // (libellé, principal)
    pub t: f32,
    pub closing: bool,
}

pub struct Ql {
    pub e: Rc<Entry>,
    pub from: R,
    pub t: f32,
    pub closing: bool,
    pub scroll: Scroll,
}

#[derive(Clone, Default)]
pub struct Scroll {
    pub pos: f32,
    pub to: f32,
    pub max: f32,
    pub last: Option<Instant>,
    pub bar: f32,
    pub soft: bool,
}
impl Scroll {
    pub fn wheel(&mut self, d: f32, soft: bool) {
        let over = if self.to < 0.0 { -self.to } else { (self.to - self.max).max(0.0) };
        let out = (self.to <= 0.0 && d < 0.0) || (self.to >= self.max && d > 0.0);
        // Résistance élastique au-delà des bords.
        self.to += if out { d * 0.32 * (1.0 - over / 90.0).max(0.0) } else { d };
        if !out {
            self.to = self.to.clamp(-40.0, self.max + 40.0);
        }
        self.last = Some(Instant::now());
        self.soft = soft;
    }
    pub fn go(&mut self, v: f32) {
        self.to = v.clamp(0.0, self.max);
        self.soft = false;
        self.last = Some(Instant::now());
    }
    pub fn show(&mut self, a: f32, b: f32, view: f32) {
        if a < self.to {
            self.go(a)
        } else if b > self.to + view {
            self.go(b - view)
        }
    }
    /// Renvoie vrai tant qu'une animation est en cours.
    pub fn tick(&mut self, dt: f32, max: f32, hot: bool) -> bool {
        self.max = max.max(0.0);
        let since = self.last.map(|t| t.elapsed().as_secs_f32()).unwrap_or(99.0);
        if since > 0.05 {
            let c = self.to.clamp(0.0, self.max);
            self.to += (c - self.to) * (1.0 - (-dt * 13.0).exp());
            if (self.to - c).abs() < 0.1 {
                self.to = c
            }
        }
        let k = if self.soft { 42.0 } else { 17.0 };
        self.pos += (self.to - self.pos) * (1.0 - (-dt * k).exp());
        let mv = (self.pos - self.to).abs() > 0.08;
        if !mv {
            self.pos = self.to;
        }
        let want = if self.max > 0.0 && (since < 0.9 || hot || mv) { 1.0 } else { 0.0 };
        self.bar += (want - self.bar) * (1.0 - (-dt * if want > 0.0 { 25.0 } else { 7.0 }).exp());
        if (self.bar - want).abs() < 0.01 {
            self.bar = want
        }
        mv || self.bar != want || (want > 0.0 && since < 0.95) || self.to < 0.0 || self.to > self.max
    }
}

pub struct Row {
    pub e: Rc<Entry>,
    pub depth: u8,
}
pub struct Pane {
    pub loc: Loc,
    pub root: Vec<Rc<Entry>>,
    pub kids: HashMap<String, Vec<Rc<Entry>>>,
    pub open: HashSet<String>,
    pub rows: Vec<Row>,
    pub sel: BTreeSet<usize>,
    pub focus: usize,
    pub anchor: usize,
    pub scroll: Scroll,
    pub req: u64,
    pub loading: bool,
    pub since: Instant,
    pub err: Option<String>,
    pub watch: Option<Watch>,
    pub pos: HashMap<u64, (f32, f32, f32)>,
    pub want: Vec<String>,
    pub free: Option<u64>,
    pub rename_new: bool,
    /// Colonnes et hauteur de ligne de la grille au dernier dessin.
    pub cols: (usize, f32),
}
impl Pane {
    pub fn cur(&self) -> Option<&Rc<Entry>> {
        self.sel.iter().next().and_then(|i| self.rows.get(*i)).map(|r| &r.e)
    }
    pub fn paths(&self) -> Vec<String> {
        self.sel.iter().filter_map(|i| self.rows.get(*i)).map(|r| r.e.path()).collect()
    }
    pub fn flatten(&mut self, tree: bool) {
        let keep: HashSet<String> = self.paths().into_iter().collect();
        let fp = self.rows.get(self.focus).map(|r| r.e.path());
        let mut out = Vec::with_capacity(self.root.len());
        fn add(p: &Pane, v: &[Rc<Entry>], d: u8, tree: bool, out: &mut Vec<Row>) {
            for e in v {
                out.push(Row { e: e.clone(), depth: d });
                if tree && e.is_dir && !p.open.is_empty() {
                    let k = e.path();
                    if p.open.contains(&k) {
                        if let Some(c) = p.kids.get(&k) {
                            add(p, c, d + 1, tree, out)
                        }
                    }
                }
            }
        }
        add(self, &self.root, 0, tree, &mut out);
        self.rows = out;
        self.sel.clear();
        if !keep.is_empty() {
            for (i, r) in self.rows.iter().enumerate() {
                if keep.contains(&r.e.path()) {
                    self.sel.insert(i);
                }
            }
        }
        self.focus = fp.and_then(|f| self.rows.iter().position(|r| r.e.path() == f)).unwrap_or(self.focus).min(self.rows.len().saturating_sub(1));
        self.anchor = self.focus;
    }
    pub fn resort(&mut self, s: Sort, d: bool, tree: bool) {
        let f = |v: &mut Vec<Rc<Entry>>| v.sort_by(|a, b| compare(a, b, s, d));
        if self.loc != Loc::Recents || s != Sort::Name {
            f(&mut self.root);
        }
        self.kids.values_mut().for_each(f);
        self.flatten(tree);
    }
}

pub struct Tab {
    pub panes: Vec<Pane>,
    pub ap: usize,
    pub view: View,
    pub sort: Sort,
    pub desc: bool,
    pub back: Vec<Loc>,
    pub fwd: Vec<Loc>,
    pub search: Option<Pane>,
    pub query: Ed,
    pub nav: f32,
    pub dir: f32,
    pub h: Scroll,
    pub film: Scroll,
    pub grow: f32,
}
impl Tab {
    pub fn pane(&self) -> &Pane {
        self.search.as_ref().unwrap_or(&self.panes[self.ap])
    }
    pub fn pane_mut(&mut self) -> &mut Pane {
        match &mut self.search {
            Some(p) => p,
            None => &mut self.panes[self.ap],
        }
    }
    pub fn at(&self, i: usize) -> &Pane {
        if self.search.is_some() {
            self.search.as_ref().unwrap()
        } else {
            &self.panes[i.min(self.panes.len() - 1)]
        }
    }
    pub fn at_mut(&mut self, i: usize) -> &mut Pane {
        if self.search.is_some() {
            self.search.as_mut().unwrap()
        } else {
            let n = self.panes.len() - 1;
            &mut self.panes[i.min(n)]
        }
    }
    /// Emplacement affiché dans le titre et cible des créations de fichiers.
    pub fn loc(&self) -> &Loc {
        &self.panes.last().unwrap().loc
    }
    pub fn columns(&self) -> bool {
        self.view == View::Columns && self.search.is_none()
    }
    /// La recherche s'affiche en liste ou en icônes, jamais en colonnes.
    pub fn shown(&self) -> View {
        if self.search.is_some() && self.view == View::Columns {
            View::List
        } else {
            self.view
        }
    }
}

pub enum Side {
    Head(&'static str),
    Item { loc: Loc, label: String, icon: Ic, fav: bool, eject: bool },
}

pub enum Thumb {
    Wait,
    None,
    Raw(Img),
    Ok(Bmp, Instant),
}
pub enum Pv {
    Wait,
    None,
    Raw(Img, u32, u32),
    Ok(Bmp, u32, u32, Instant),
    Text(Rc<str>),
}
#[derive(Default)]
pub struct Cache {
    pub thumbs: HashMap<(String, u16), Thumb>,
    pub arts: HashMap<(u8, u8, String, u32), Bmp>,
    pub pv: HashMap<String, Pv>,
    pub wall: Option<Img>,
    pub drives: Vec<Drive>,
}
thread_local! {
    pub static CFG: RefCell<Config> = RefCell::new(Config::load());
    pub static CACHE: RefCell<Cache> = Default::default();
}
static REQ: AtomicU64 = AtomicU64::new(1);

/// Actions qui ouvrent une boucle modale ou modifient les fenêtres : exécutées sans emprunt en cours.
pub enum Later {
    Drag(Vec<String>),
    Native { paths: Vec<String>, bg: Option<String> },
    Close,
    Window(Option<Loc>),
}

pub struct Down {
    pub hit: Hit,
    pub x: f32,
    pub y: f32,
    pub moved: bool,
    pub solo: bool,
    pub grab: f32,
}
pub struct Marquee {
    pub pane: usize,
    pub x0: f32,
    pub y0: f32,
    pub base: BTreeSet<usize>,
}
pub struct Rename {
    pub pane: usize,
    pub path: String,
    pub ed: Ed,
}
pub struct Drop {
    pub hit: Hit,
    pub since: Instant,
    pub paths: Vec<String>,
}

pub struct Win {
    pub hwnd: HWND,
    pub gfx: Option<Gfx>,
    pub w: f32,
    pub h: f32,
    pub scale: f32,
    pub tabs: Vec<Tab>,
    pub cur: usize,
    pub active: bool,
    pub maxed: bool,
    pub dark: bool,
    pub mouse: (f32, f32),
    pub hits: Vec<(R, Hit)>,
    pub hot: Hit,
    pub down: Option<Down>,
    pub hover: HashMap<Hit, f32>,
    pub side: Vec<Side>,
    pub side_t: f32,
    pub side_scroll: Scroll,
    pub tabs_t: f32,
    pub seg: f32,
    pub icon: f32,
    pub search_w: f32,
    pub search_on: bool,
    pub gen: Arc<AtomicU64>,
    pub menu: Option<Menu>,
    pub ql: Option<Ql>,
    pub dlg: Option<Dialog>,
    pub go: Option<(Ed, f32)>,
    pub toast: Option<(String, Instant)>,
    pub rename: Option<Rename>,
    pub marquee: Option<Marquee>,
    pub drop: Option<Drop>,
    pub undo: Vec<Undo>,
    pub later: Vec<Later>,
    pub cut: HashSet<String>,
    pub typed: (Vec<u16>, Option<Instant>),
    pub focus_rect: R,
    pub busy: bool,
    pub last: Option<Instant>,
    pub blink: Instant,
    pub loc_cache: (Loc, String),
    pub frames: u32,
}

fn special(p: &str) -> Option<(Ic, &'static str)> {
    thread_local! {
        static K: Vec<(String, Ic, &'static str)> = {
            let mut v: Vec<(String, Ic, &'static str)> = [
                (&FOLDERID_Desktop, Ic::Monitor, "Bureau"),
                (&FOLDERID_Documents, Ic::FileText, ""),
                (&FOLDERID_Downloads, Ic::CircleArrowDown, "Téléchargements"),
                (&FOLDERID_Pictures, Ic::Image, "Images"),
                (&FOLDERID_Music, Ic::Music, "Musique"),
                (&FOLDERID_Videos, Ic::Film, "Vidéos"),
                (&FOLDERID_Profile, Ic::House, ""),
                (&FOLDERID_ProgramFiles, Ic::LayoutGrid, "Programmes"),
                (&FOLDERID_ProgramFilesX86, Ic::LayoutGrid, "Programmes (x86)"),
                (&FOLDERID_SkyDrive, Ic::Cloud, ""),
            ]
            .iter()
            .filter_map(|(k, i, n)| known(*k).map(|p| (p.to_lowercase(), *i, *n)))
            .collect();
            if let Some(u) = known(&FOLDERID_UserProfiles) {
                v.push((u.to_lowercase(), Ic::House, "Utilisateurs"));
            }
            v
        };
    }
    let l = p.to_lowercase();
    K.with(|k| k.iter().find(|x| x.0 == l).map(|x| (x.1, x.2)))
}
pub fn emblem(p: &str) -> Option<Ic> {
    special(p).map(|x| x.0)
}
/// Nom affiché d'un dossier système (« Downloads » devient « Téléchargements »), comme dans Windows.
pub fn nice(p: &str) -> Option<String> {
    special(p).filter(|x| !x.1.is_empty()).map(|x| x.1.to_string())
}

impl Win {
    pub fn new(hwnd: HWND, scale: f32, w: f32, h: f32) -> Win {
        let c = CFG.with(|c| c.borrow().clone());
        let mut s = Win {
            hwnd,
            gfx: None,
            w,
            h,
            scale,
            tabs: vec![],
            cur: 0,
            active: true,
            maxed: false,
            dark: false,
            mouse: (-1.0, -1.0),
            hits: vec![],
            hot: Hit::None,
            down: None,
            hover: Default::default(),
            side: vec![],
            side_t: c.side as u8 as f32,
            side_scroll: Default::default(),
            tabs_t: 0.0,
            seg: c.view as u8 as f32,
            icon: c.icon,
            search_w: 0.0,
            search_on: false,
            gen: Default::default(),
            menu: None,
            ql: None,
            dlg: None,
            go: None,
            toast: None,
            rename: None,
            marquee: None,
            drop: None,
            undo: vec![],
            later: vec![],
            cut: Default::default(),
            typed: (vec![], None),
            focus_rect: R::default(),
            busy: true,
            last: None,
            blink: Instant::now(),
            loc_cache: (Loc::Computer, String::new()),
            frames: 0,
        };
        s.apply_theme();
        s.build_side();
        s
    }
    pub fn id(&self) -> isize {
        self.hwnd.0 as isize
    }
    pub fn tab(&self) -> &Tab {
        &self.tabs[self.cur]
    }
    pub fn tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.cur]
    }
    pub fn redraw(&self) {
        unsafe {
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }
    pub fn apply_theme(&mut self) {
        self.dark = match CFG.with(|c| c.borrow().theme) {
            1 => false,
            2 => true,
            _ => ops::system_dark(),
        };
        crate::set_dark(self.hwnd, self.dark);
    }
    pub fn say(&mut self, s: impl Into<String>) {
        self.toast = Some((s.into(), Instant::now()));
        self.redraw();
    }

    pub fn build_side(&mut self) {
        let mut v = vec![Side::Head("Favoris")];
        let it = |loc, label: &str, icon| Side::Item { loc, label: label.into(), icon, fav: false, eject: false };
        v.push(it(Loc::Recents, "Récents", Ic::Clock));
        v.push(it(Loc::Apps, "Applications", Ic::LayoutGrid));
        for (k, l) in [
            (&FOLDERID_Desktop, "Bureau"),
            (&FOLDERID_Documents, "Documents"),
            (&FOLDERID_Downloads, "Téléchargements"),
            (&FOLDERID_Pictures, "Images"),
            (&FOLDERID_Music, "Musique"),
            (&FOLDERID_Videos, "Vidéos"),
        ] {
            if let Some(p) = known(k) {
                let ic = emblem(&p).unwrap_or(Ic::Folder);
                v.push(it(Loc::Dir(p), l, ic));
            }
        }
        for f in CFG.with(|c| c.borrow().favs.clone()) {
            v.push(Side::Item { label: base(&f), loc: Loc::Dir(f), icon: Ic::Folder, fav: true, eject: false });
        }
        v.push(Side::Head("Emplacements"));
        if let Some(p) = known(&FOLDERID_Profile) {
            let n = base(&p);
            v.push(it(Loc::Dir(p), &n, Ic::House));
        }
        v.push(it(Loc::Computer, "Ordinateur", Ic::Laptop));
        CACHE.with(|c| {
            for d in &c.borrow().drives {
                v.push(Side::Item { loc: Loc::Dir(d.root.clone()), label: d.label.clone(), icon: if d.ty == 4 { Ic::Network } else if d.ty == 2 { Ic::Usb } else { Ic::HardDrive }, fav: false, eject: d.ty == 2 || d.ty == 5 });
            }
        });
        if let Some(p) = known(&FOLDERID_SkyDrive) {
            if exists(&p) {
                v.push(it(Loc::Dir(p), "OneDrive", Ic::Cloud));
            }
        }
        v.push(it(Loc::Trash, "Corbeille", Ic::Trash2));
        self.side = v;
    }

    // ---------- chargement ----------
    pub fn new_pane(&self, loc: Loc) -> Pane {
        let mut p = Pane {
            loc,
            root: vec![],
            kids: Default::default(),
            open: Default::default(),
            rows: vec![],
            sel: Default::default(),
            focus: 0,
            anchor: 0,
            scroll: Default::default(),
            req: 0,
            loading: false,
            since: Instant::now(),
            err: None,
            watch: None,
            pos: Default::default(),
            want: vec![],
            free: None,
            rename_new: false,
            cols: (0, 0.0),
        };
        self.load(&mut p);
        p
    }
    pub fn load(&self, p: &mut Pane) {
        p.req = REQ.fetch_add(1, Ordering::Relaxed);
        p.loading = true;
        p.since = Instant::now();
        let (win, req, loc, hid) = (self.id(), p.req, p.loc.clone(), CFG.with(|c| c.borrow().hidden));
        let l2 = loc.clone();
        spawn(move || {
            let res = list(&loc, hid);
            post(Msg::Listed { win, req, loc, res });
        });
        for k in p.open.clone() {
            self.load_kids(p.req, k);
        }
        if let Loc::Dir(d) = l2 {
            if p.watch.is_none() {
                let (d2, id) = (d.clone(), self.id());
                p.watch = Watch::new(&d, move || post(Msg::Changed { win: id, dir: d2.clone() }));
            }
            let id = self.id();
            spawn(move || {
                let mut f = 0u64;
                unsafe {
                    if windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(&windows::core::HSTRING::from(long(&d)), Some(&mut f), None, None).is_ok() {
                        post(Msg::Space { win: id, dir: d, free: f })
                    }
                }
            });
        }
    }
    fn load_kids(&self, req: u64, path: String) {
        let (win, hid) = (self.id(), CFG.with(|c| c.borrow().hidden));
        spawn(move || {
            let items = list(&Loc::Dir(path.clone()), hid).unwrap_or_default();
            post(Msg::Kids { win, req, path, items });
        });
    }

    fn all_panes(&mut self) -> impl Iterator<Item = (&mut Pane, Sort, bool, bool)> {
        self.tabs.iter_mut().flat_map(|t| {
            let (s, d, tree) = (t.sort, t.desc, t.view == View::List);
            t.panes.iter_mut().chain(t.search.iter_mut()).map(move |p| (p, s, d, tree))
        })
    }

    pub fn on_msg(&mut self, m: Msg) {
        match m {
            Msg::Listed { req, res, loc, .. } => {
                let mut ren = None;
                let mut scroll = false;
                for (p, s, d, tree) in self.all_panes() {
                    if p.req != req {
                        continue;
                    }
                    p.loading = false;
                    match res {
                        Ok(v) => {
                            p.err = None;
                            p.root = v.into_iter().map(Rc::new).collect();
                            p.resort(s, d, tree);
                            if !p.want.is_empty() {
                                let w = std::mem::take(&mut p.want);
                                let idx: BTreeSet<usize> = p.rows.iter().enumerate().filter(|(_, r)| w.iter().any(|x| x.eq_ignore_ascii_case(&r.e.path()))).map(|x| x.0).collect();
                                if let Some(f) = idx.iter().next() {
                                    p.focus = *f;
                                    p.anchor = *f;
                                    scroll = true;
                                    if std::mem::take(&mut p.rename_new) {
                                        ren = Some(());
                                    }
                                    p.sel = idx;
                                } else {
                                    p.want = w; // le fichier n'est pas encore visible : prochain rafraîchissement
                                    if p.since.elapsed().as_secs() > 3 {
                                        p.want.clear()
                                    }
                                }
                            }
                        }
                        Err(e) => {
                            p.err = Some(e);
                            p.root.clear();
                            p.flatten(false);
                        }
                    }
                    break;
                }
                let _ = loc;
                if scroll {
                    self.reveal();
                }
                if ren.is_some() {
                    self.act(Act::Rename);
                }
                self.sync_columns();
            }
            Msg::Kids { req, path, items, .. } => {
                for (p, s, d, tree) in self.all_panes() {
                    if p.req == req {
                        let mut v: Vec<Rc<Entry>> = items.into_iter().map(Rc::new).collect();
                        v.sort_by(|a, b| compare(a, b, s, d));
                        p.kids.insert(path, v);
                        p.flatten(tree);
                        break;
                    }
                }
            }
            Msg::Found { gen, items, done, .. } => {
                if gen != self.gen.load(Ordering::Relaxed) {
                    return;
                }
                let t = self.tab_mut();
                let (s, d) = (t.sort, t.desc);
                if let Some(p) = &mut t.search {
                    if p.req != gen {
                        p.root.clear();
                        p.req = gen;
                        p.scroll = Default::default();
                    }
                    p.root.extend(items.into_iter().map(Rc::new));
                    p.loading = !done;
                    p.resort(s, d, false);
                }
            }
            Msg::Changed { dir, .. } => {
                let mut todo = vec![];
                for (ti, t) in self.tabs.iter().enumerate() {
                    for (pi, p) in t.panes.iter().enumerate() {
                        if p.loc.dir() == Some(&dir) {
                            todo.push((ti, pi))
                        }
                    }
                }
                for (ti, pi) in todo {
                    self.reload(ti, pi);
                }
            }
            Msg::Space { dir, free, .. } => {
                for (p, ..) in self.all_panes() {
                    if p.loc.dir() == Some(&dir) {
                        p.free = Some(free)
                    }
                }
            }
            Msg::OpDone { select, undo, err, rename, undone, .. } => {
                if undone {
                    self.say("Action annulée");
                }
                if let Some(e) = err {
                    self.message("Opération impossible", &e);
                }
                if let Some(u) = undo {
                    self.undo.push(u);
                    if self.undo.len() > 50 {
                        self.undo.remove(0);
                    }
                }
                let n = self.tabs.len();
                for ti in 0..n {
                    for pi in 0..self.tabs[ti].panes.len() {
                        let p = &mut self.tabs[ti].panes[pi];
                        let mine = p.loc.dir().is_some_and(|d| select.first().and_then(|s| parent(s)).is_some_and(|x| x.eq_ignore_ascii_case(d.trim_end_matches('\\')) || x.eq_ignore_ascii_case(d)));
                        if mine && ti == self.cur {
                            p.want = select.clone();
                            p.rename_new = rename;
                        }
                        if mine || p.loc == Loc::Trash || p.watch.is_none() {
                            self.reload(ti, pi);
                        }
                    }
                }
            }
            _ => {}
        }
        self.redraw();
    }
    pub fn reload(&mut self, ti: usize, pi: usize) {
        let mut p = std::mem::replace(&mut self.tabs[ti].panes[pi], dummy());
        self.load(&mut p);
        self.tabs[ti].panes[pi] = p;
    }

    // ---------- navigation ----------
    pub fn make_tab(&self, loc: Loc) -> Tab {
        let c = CFG.with(|c| c.borrow().clone());
        Tab {
            panes: vec![self.new_pane(loc)],
            ap: 0,
            view: c.view,
            sort: c.sort,
            desc: c.desc,
            back: vec![],
            fwd: vec![],
            search: None,
            query: Ed::default(),
            nav: 1.0,
            dir: 0.0,
            h: Default::default(),
            film: Default::default(),
            grow: 0.0,
        }
    }
    pub fn add_tab(&mut self, loc: Loc) {
        let t = self.make_tab(loc);
        let at = if self.tabs.is_empty() { 0 } else { self.cur + 1 };
        self.tabs.insert(at, t);
        self.switch(at);
    }
    pub fn switch(&mut self, i: usize) {
        self.end_rename(true);
        self.search_on = false;
        self.gen.fetch_add(1, Ordering::Relaxed);
        self.cur = i.min(self.tabs.len() - 1);
        self.tab_mut().nav = 0.35;
        self.tab_mut().dir = 0.0;
        if !self.tab().query.t.is_empty() {
            self.run_search(); // les résultats arrivés pendant l'absence ont été ignorés
        }
        self.sync_title();
    }
    pub fn sync_title(&mut self) {
        let t = self.tab().loc().title();
        unsafe {
            let _ = SetWindowTextW(self.hwnd, &windows::core::HSTRING::from(t));
        }
        self.redraw();
    }
    pub fn go_to(&mut self, loc: Loc) {
        if self.tab().loc() == &loc && self.tab().search.is_none() {
            return;
        }
        let from = self.tab().loc().clone();
        let deeper = match (&from, &loc) {
            (Loc::Dir(a), Loc::Dir(b)) => {
                if a.starts_with(b.as_str()) {
                    -1.0
                } else {
                    1.0
                }
            }
            _ => 0.0,
        };
        let t = self.tab_mut();
        if from != loc {
            t.back.push(from);
            t.fwd.clear();
        }
        self.nav_raw(loc, deeper);
    }
    fn nav_raw(&mut self, loc: Loc, dir: f32) {
        self.end_rename(true);
        self.clear_search();
        // En remontant, on sélectionne le dossier d'où l'on vient.
        let came = match (self.tab().loc(), &loc) {
            (Loc::Dir(a), Loc::Dir(b)) if a.len() > b.len() && a.starts_with(b.as_str()) => {
                let rest = a[b.len()..].trim_start_matches('\\');
                Some(join(b, rest.split('\\').next().unwrap()))
            }
            _ => None,
        };
        let mut p = self.new_pane(loc);
        p.want = came.into_iter().collect();
        // Un dossier local se lit en quelques millisecondes : on l'attend pour éviter un écran vide.
        let t = self.tab_mut();
        t.panes = vec![p];
        t.ap = 0;
        t.nav = 0.0;
        t.dir = dir;
        t.h = Default::default();
        t.film = Default::default();
        self.sync_title();
    }
    fn hist(&mut self, back: bool) {
        let cur = self.tab().loc().clone();
        let t = self.tab_mut();
        let (a, b) = if back { (&mut t.back, &mut t.fwd) } else { (&mut t.fwd, &mut t.back) };
        if let Some(l) = a.pop() {
            b.push(cur);
            self.nav_raw(l, if back { -1.0 } else { 1.0 });
        }
    }
    fn up(&mut self) {
        match self.tab().loc().clone() {
            Loc::Dir(p) => match parent(&p) {
                Some(u) => self.go_to(Loc::Dir(u)),
                None => self.go_to(Loc::Computer),
            },
            Loc::Computer => {}
            _ => self.go_to(Loc::Computer),
        }
    }

    /// Vue en colonnes : ajuste les colonnes de droite à la sélection.
    pub fn sync_columns(&mut self) {
        if !self.tab().columns() {
            return;
        }
        let ap = self.tab().ap;
        let want = {
            let p = &self.tab().panes[ap];
            if p.sel.len() == 1 {
                p.cur().filter(|e| e.is_dir).map(|e| Loc::Dir(e.path()))
            } else {
                None
            }
        };
        let next = self.tab().panes.get(ap + 1).map(|p| p.loc.clone());
        if next == want {
            return;
        }
        if want.is_none() && self.tab().panes[ap].loading && self.tab().panes[ap].rows.is_empty() {
            return;
        }
        let np = want.map(|l| self.new_pane(l));
        let t = self.tab_mut();
        t.panes.truncate(ap + 1);
        t.panes.extend(np);
        t.h.to = f32::MAX; // borné au prochain affichage
        t.h.last = None;
        t.grow = 0.0;
        self.sync_title();
    }

    pub fn set_view(&mut self, v: View) {
        self.end_rename(true);
        let t = self.tab_mut();
        if t.view == v {
            return;
        }
        if t.view == View::Columns {
            // On garde le dossier où se trouve la sélection.
            let keep = if t.panes[t.ap].sel.is_empty() { t.panes.len() - 1 } else { t.ap };
            let p = t.panes.swap_remove(keep);
            t.panes = vec![p];
            t.ap = 0;
        }
        t.view = v;
        t.nav = 0.0;
        t.dir = 0.0;
        let (s, d) = (t.sort, t.desc);
        for p in &mut t.panes {
            p.pos.clear();
            p.scroll = Default::default();
            p.resort(s, d, v == View::List);
        }
        if v == View::Gallery && t.panes[0].sel.is_empty() && !t.panes[0].rows.is_empty() {
            t.panes[0].sel.insert(0);
        }
        CFG.with(|c| c.borrow_mut().view = v);
        self.sync_columns();
        self.reveal();
        self.redraw();
    }

    // ---------- géométrie ----------
    pub fn side_px(&self) -> f32 {
        let w = CFG.with(|c| c.borrow().side_w).min(self.w * 0.45);
        (w + 16.0) * self.side_t
    }
    pub fn content(&self) -> R {
        let x = self.side_px();
        r(x, 0.0, (self.w - x).max(50.0), self.h)
    }
    pub fn top(&self) -> f32 {
        TB + TABS * self.tabs_t
    }
    /// Grille d'icônes : (colonnes, pas horizontal, hauteur de case).
    pub fn grid(&self) -> (usize, f32, f32) {
        let w = self.content().w - 28.0;
        let cw = (self.icon + 42.0).max(108.0);
        let c = ((w / cw).floor() as usize).max(1);
        (c, w / c as f32, self.icon + 58.0)
    }
    /// Rectangle d'un élément dans le repère du contenu (hors défilement).
    pub fn item_rect(&self, i: usize) -> R {
        match self.tab().shown() {
            View::Icons => {
                let (c, pw, ph) = self.grid();
                r(14.0 + (i % c) as f32 * pw, 8.0 + (i / c) as f32 * ph, pw, ph)
            }
            View::Gallery => r(i as f32 * 78.0, 0.0, 78.0, FILM),
            _ => r(0.0, 4.0 + i as f32 * ROW, self.content().w, ROW),
        }
    }
    pub fn view_h(&self) -> f32 {
        self.h - self.top() - BB - if self.tab().shown() == View::List { HEAD } else { 0.0 }
    }
    pub fn reveal(&mut self) {
        let vh = self.view_h();
        let vw = self.content().w;
        let f = self.tab().pane().focus;
        let q = self.item_rect(f);
        let n = self.tab().pane().rows.len();
        let last = if n > 0 { self.item_rect(n - 1).bottom() + 10.0 } else { 0.0 };
        let gal = self.tab().shown() == View::Gallery;
        let t = self.tab_mut();
        if gal {
            t.film.max = (n as f32 * 78.0 + 24.0 - vw).max(0.0);
            let c = q.cx() + 12.0 - vw / 2.0;
            t.film.go(c);
        } else {
            let p = t.pane_mut();
            p.scroll.max = (last - vh).max(0.0);
            p.scroll.show(q.y - 8.0, q.bottom() + 8.0, vh);
        }
    }

    // ---------- sélection ----------
    pub fn select(&mut self, pane: usize, i: usize, ctrl: bool, shift: bool) {
        self.end_rename(true);
        if self.tab().columns() && self.tab().ap != pane {
            self.tab_mut().ap = pane;
        }
        let p = self.tab_mut().at_mut(pane);
        if i >= p.rows.len() {
            return;
        }
        if shift {
            let (a, b) = (p.anchor.min(i), p.anchor.max(i));
            if !ctrl {
                p.sel.clear();
            }
            p.sel.extend(a..=b);
        } else if ctrl {
            if !p.sel.remove(&i) {
                p.sel.insert(i);
            }
            p.anchor = i;
        } else {
            p.sel.clear();
            p.sel.insert(i);
            p.anchor = i;
        }
        p.focus = i;
        self.sync_columns();
        self.ql_follow();
        if self.tab().shown() == View::Gallery {
            self.reveal();
        }
        self.redraw();
    }
    fn ql_follow(&mut self) {
        if let (Some(q), Some(e)) = (&self.ql, self.tab().pane().cur()) {
            if !q.closing && q.e.path() != e.path() {
                let e = e.clone();
                let q = self.ql.as_mut().unwrap();
                q.e = e;
                q.scroll = Default::default();
            }
        }
    }
    fn move_sel(&mut self, dx: i32, dy: i32, shift: bool) {
        let v = self.tab().shown();
        if self.tab().columns() && dx != 0 {
            let t = self.tab_mut();
            if dx > 0 && t.ap + 1 < t.panes.len() && !t.panes[t.ap + 1].rows.is_empty() {
                t.ap += 1;
                let i = t.ap;
                self.select(i, self.tab().panes[i].focus, false, false);
            } else if dx < 0 && t.ap > 0 {
                t.panes[t.ap].sel.clear();
                t.ap -= 1;
                self.sync_columns();
            }
            self.redraw();
            return;
        }
        if v == View::List && dx != 0 && self.tab().search.is_none() {
            let p = self.tab().pane();
            if let Some(rw) = p.rows.get(p.focus) {
                let (path, d, f, dep) = (rw.e.path(), rw.e.is_dir, p.focus, rw.depth);
                let is_open = p.open.contains(&path);
                if dx > 0 && d && !is_open || dx < 0 && is_open {
                    self.toggle(f);
                } else if dx < 0 && dep > 0 {
                    if let Some(j) = (0..f).rev().find(|j| p.rows[*j].depth < dep) {
                        self.select(0, j, false, false);
                        self.reveal();
                    }
                }
            }
            return;
        }
        let cols = if v == View::Icons { self.grid().0 as i32 } else { 1 };
        let (ap, p) = (self.tab().ap, self.tab().pane());
        let n = p.rows.len() as i32;
        if n == 0 {
            return;
        }
        let f = p.focus as i32;
        let i = if p.sel.is_empty() {
            if p.focus > 0 { f } else { 0 }
        } else if v == View::Gallery {
            (f + dx + dy).clamp(0, n - 1)
        } else {
            let j = f + dx + dy * cols;
            if j < 0 {
                if dy < 0 && cols > 1 { f } else { 0 }
            } else if j >= n {
                if dy > 0 && cols > 1 && f / cols == (n - 1) / cols { f } else { n - 1 }
            } else {
                j
            }
        };
        self.select(ap, i as usize, false, shift);
        self.reveal();
    }
    pub fn toggle(&mut self, i: usize) {
        let p = self.tab_mut().pane_mut();
        let Some(rw) = p.rows.get(i) else { return };
        let k = rw.e.path();
        if p.open.remove(&k) {
            p.flatten(true);
        } else {
            p.open.insert(k.clone());
            let req = p.req;
            if p.kids.contains_key(&k) {
                p.flatten(true);
            }
            self.load_kids(req, k);
        }
        self.redraw();
    }

    // ---------- recherche ----------
    pub fn clear_search(&mut self) {
        self.gen.fetch_add(1, Ordering::Relaxed);
        self.search_on = false;
        let t = self.tab_mut();
        t.search = None;
        t.query = Ed::default();
    }
    pub fn run_search(&mut self) {
        let my = self.gen.fetch_add(1, Ordering::Relaxed) + 1;
        let q = self.tab().query.text().trim().to_string();
        if q.is_empty() {
            self.tab_mut().search = None;
            self.redraw();
            return;
        }
        let root = self.tab().loc().clone();
        let hid = CFG.with(|c| c.borrow().hidden);
        let had = self.tab_mut().search.take();
        let keep = had.is_some();
        let mut p = had.unwrap_or_else(|| {
            let mut p = dummy();
            p.scroll = Default::default();
            p
        });
        p.loc = Loc::Search(root.id(), q.clone());
        p.loading = true;
        p.since = Instant::now();
        p.sel.clear();
        let t = self.tab_mut();
        t.search = Some(p);
        if !keep {
            t.nav = 0.0;
            t.dir = 0.0;
        }
        let (gen, win) = (self.gen.clone(), self.id());
        spawn(move || {
            // Laisse le temps de finir de taper.
            std::thread::sleep(std::time::Duration::from_millis(110));
            if gen.load(Ordering::Relaxed) != my {
                return;
            }
            search(root, &q, hid, &gen, my, |items, done| post(Msg::Found { win, gen: my, items, done }));
        });
        self.redraw();
    }

    // ---------- renommage ----------
    pub fn end_rename(&mut self, ok: bool) {
        let Some(rn) = self.rename.take() else { return };
        self.redraw();
        let new = rn.ed.text().trim().trim_end_matches('.').to_string();
        let old = base(&rn.path);
        if !ok || new.is_empty() || new == old {
            return;
        }
        if new.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) {
            self.message("Nom non autorisé", "Un nom de fichier ne peut pas contenir les caractères \\ / : * ? \" < > |");
            return;
        }
        ops::run(self.id(), Op::Rename { path: rn.path, new });
    }

    // ---------- boîtes et menus ----------
    pub fn message(&mut self, title: &str, text: &str) {
        self.dlg = Some(Dialog { kind: Sheet::Message, title: title.into(), text: text.into(), btns: vec![("OK", true)], t: 0.0, closing: false });
        self.redraw();
    }
    pub fn welcome(&mut self) {
        self.dlg = Some(Dialog {
            kind: Sheet::Welcome,
            title: "Remplacer l’Explorateur Windows ?".into(),
            text: "Vos dossiers, vos disques et Win + E s’ouvriront dans Folio. Folio se copiera dans vos programmes et restera prêt en arrière-plan pour s’afficher instantanément. Réversible à tout moment depuis le menu •••.".into(),
            btns: vec![("Plus tard", false), ("Remplacer", true)],
            t: 0.0,
            closing: false,
        });
        self.redraw();
    }
    fn dlg_btn(&mut self, i: usize) {
        let Some(d) = &mut self.dlg else { return };
        d.closing = true;
        let (k, ok) = (d.kind, d.btns.get(i).is_some_and(|b| b.1));
        match k {
            Sheet::Welcome => {
                CFG.with(|c| {
                    c.borrow_mut().asked = true;
                    c.borrow().save()
                });
                if ok {
                    self.act(Act::Replace)
                }
            }
            Sheet::Delete if ok => ops::run(self.id(), Op::Delete(self.tab().pane().paths())),
            Sheet::Empty if ok => ops::run(self.id(), Op::EmptyTrash),
            _ => {}
        }
        self.redraw();
    }

    fn mi(label: &str, icon: Ic, key: &'static str, act: Act) -> Option<Mi> {
        Some(Mi { label: label.into(), icon: Some(icon), key, act, on: true, check: false })
    }
    fn mc(label: impl Into<String>, act: Act, check: bool) -> Option<Mi> {
        Some(Mi { label: label.into(), icon: None, key: "", act, on: true, check })
    }
    pub fn popup(&mut self, items: Vec<Option<Mi>>, x: f32, y: f32) {
        let mut w: f32 = 190.0;
        if let Some(g) = &self.gfx {
            for i in items.iter().flatten() {
                let k = if i.key.is_empty() { 0.0 } else { g.sh.measure(i.key, F::Reg, 12.0) + 26.0 };
                w = w.max(g.sh.measure(&i.label, F::Reg, 13.0) + k + 58.0);
            }
        }
        let w = w.min(360.0);
        let h = menu_h(&items);
        let x = if x + w > self.w - 6.0 { (x - w).max(6.0) } else { x };
        let y = y.min(self.h - h - 6.0).max(6.0);
        self.menu = Some(Menu { items, x, y, w, t: 0.0, closing: false, sel: None });
        self.redraw();
    }
    pub fn item_menu(&mut self, x: f32, y: f32) {
        let p = self.tab().pane();
        let n = p.sel.len();
        let Some(e) = p.cur().cloned() else { return };
        let mi = Self::mi;
        if self.tab().loc() == &Loc::Trash {
            let v = vec![mi("Remettre à sa place", Ic::Undo2, "", Act::Restore), None, mi("Supprimer définitivement…", Ic::CircleX, "", Act::Delete), None, mi("Vider la corbeille…", Ic::Trash2, "", Act::EmptyTrash)];
            return self.popup(v, x, y);
        }
        let name = if n > 1 {
            format!("{n} éléments")
        } else {
            let l: Vec<char> = e.name.chars().collect();
            let s: String = if l.len() > 24 { l[..13].iter().collect::<String>() + "…" + &l[l.len() - 9..].iter().collect::<String>() } else { e.name.clone() };
            format!("« {s} »")
        };
        if e.kind == Kind::App {
            return self.popup(vec![mi("Ouvrir", Ic::ExternalLink, "Entrée", Act::Open), None, mi("Options Windows…", Ic::Ellipsis, "", Act::Native)], x, y);
        }
        let mut v = vec![mi("Ouvrir", Ic::ExternalLink, "Entrée", Act::Open)];
        if e.is_dir {
            v.push(mi("Ouvrir dans un nouvel onglet", Ic::Plus, "", Act::OpenTab));
            v.push(mi("Ouvrir dans une nouvelle fenêtre", Ic::AppWindow, "", Act::OpenWin));
        } else if n == 1 {
            v.push(mi("Ouvrir avec…", Ic::AppWindow, "", Act::OpenWith));
        }
        v.push(None);
        if e.kind != Kind::Drive {
            v.push(mi("Placer dans la corbeille", Ic::Trash2, "Suppr", Act::Trash));
            v.push(None);
        }
        v.push(mi("Lire les informations", Ic::Info, "Alt Entrée", Act::Info));
        if e.kind != Kind::Drive {
            if n == 1 {
                v.push(mi("Renommer", Ic::Pencil, "F2", Act::Rename));
            }
            v.push(mi(&format!("Compresser {name}"), Ic::Archive, "", Act::Zip));
            if e.kind == Kind::Archive {
                v.push(mi("Décompresser", Ic::PackageOpen, "", Act::Unzip));
            }
            v.push(mi("Dupliquer", Ic::CirclePlus, "Ctrl D", Act::Dup));
        }
        v.push(mi("Coup d’œil", Ic::Eye, "Espace", Act::Look));
        v.push(None);
        v.push(mi(&format!("Copier {name}"), Ic::Copy, "Ctrl C", Act::Copy));
        if e.kind != Kind::Drive {
            v.push(mi("Couper", Ic::Scissors, "Ctrl X", Act::Cut));
        }
        v.push(mi("Copier le chemin", Ic::Link, "Ctrl ⇧ C", Act::CopyPath));
        v.push(None);
        if e.is_dir && n == 1 {
            v.push(mi("Ajouter à la barre latérale", Ic::PanelLeft, "", Act::AddFav));
        }
        v.push(mi("Plus d’options Windows…", Ic::Ellipsis, "", Act::Native));
        self.popup(v, x, y);
    }
    fn bg_menu(&mut self, x: f32, y: f32) {
        let mi = Self::mi;
        let t = self.tab();
        let (s, d) = (t.sort, t.loc().dir().is_some() && t.search.is_none());
        let mut v = vec![];
        if t.loc() == &Loc::Trash {
            v.push(mi("Vider la corbeille…", Ic::Trash2, "", Act::EmptyTrash));
            v.push(None);
        }
        if d {
            v.push(mi("Nouveau dossier", Ic::FolderPlus, "Ctrl ⇧ N", Act::NewFolder));
            v.push(mi("Nouveau fichier texte", Ic::FilePlus, "", Act::NewFile));
            let mut p = mi("Coller", Ic::ClipboardPaste, "Ctrl V", Act::Paste);
            p.as_mut().unwrap().on = ops::has_files();
            v.push(p);
            v.push(None);
            v.push(mi("Lire les informations", Ic::Info, "", Act::Info));
            v.push(mi("Ouvrir dans le Terminal", Ic::Terminal, "", Act::Term));
            v.push(None);
        }
        for (l, k) in SORTS {
            v.push(Self::mc(l, Act::Sort(k), s == k));
        }
        v.push(None);
        v.push(mi("Actualiser", Ic::RefreshCw, "F5", Act::Refresh));
        if d {
            v.push(mi("Plus d’options Windows…", Ic::Ellipsis, "", Act::Native));
        }
        self.popup(v, x, y);
    }
    fn more_menu(&mut self, x: f32, y: f32) {
        let c = CFG.with(|c| c.borrow().clone());
        let (mi, mc) = (Self::mi, Self::mc);
        let rep = crate::install::active();
        let v = vec![
            mi("Nouvelle fenêtre", Ic::AppWindow, "Ctrl N", Act::NewWin),
            mi("Nouvel onglet", Ic::Plus, "Ctrl T", Act::NewTab),
            mi("Aller au dossier…", Ic::Folder, "Ctrl L", Act::Go),
            mi("Spotlight", Ic::Search, "Ctrl K", Act::Spot),
            mi("Annuler", Ic::Undo2, "Ctrl Z", Act::Undo),
            None,
            mc("Apparence automatique", Act::Theme(0), c.theme == 0),
            mc("Apparence claire", Act::Theme(1), c.theme == 1),
            mc("Apparence sombre", Act::Theme(2), c.theme == 2),
            None,
            mc("Afficher les fichiers cachés", Act::Hidden, c.hidden),
            mc("Afficher les extensions", Act::Ext, c.ext),
            None,
            mc("Ctrl K dans tout Windows", Act::SpotKey, c.spot),
            mc("Remplacer l’Explorateur Windows", if rep { Act::Unreplace } else { Act::Replace }, rep),
            mi("Ouvrir dans l’Explorateur Windows", Ic::ExternalLink, "", Act::Explorer),
            None,
            match crate::maj::version() {
                Some(v) => mi(&format!("Mettre à jour vers {v}"), Ic::CircleArrowDown, "", Act::Maj),
                None => mi("Rechercher une mise à jour", Ic::RefreshCw, "", Act::Maj),
            },
            mi("À propos de Folio", Ic::Info, "", Act::About),
        ];
        self.popup(v, x, y);
    }
    fn side_menu(&mut self, i: u16, x: f32, y: f32) {
        let mi = Self::mi;
        let Some(Side::Item { fav, eject, loc, .. }) = self.side.get(i as usize) else { return };
        let mut v = vec![mi("Ouvrir", Ic::ExternalLink, "", Act::SideOpen(i)), mi("Ouvrir dans un nouvel onglet", Ic::Plus, "", Act::SideTab(i))];
        if *fav {
            v.push(None);
            v.push(mi("Retirer de la barre latérale", Ic::CircleX, "", Act::DelFav(i)));
        }
        if *eject {
            v.push(None);
            v.push(mi("Éjecter", Ic::Eject, "", Act::Eject(i)));
        }
        if *loc == Loc::Trash {
            v.push(None);
            v.push(mi("Vider la corbeille…", Ic::Trash2, "", Act::EmptyTrash));
        }
        self.popup(v, x, y);
    }

    // ---------- commandes ----------
    fn set_cfg(&mut self, f: impl FnOnce(&mut Config)) {
        CFG.with(|c| {
            f(&mut c.borrow_mut());
            c.borrow().save();
        });
    }
    pub fn open_sel(&mut self) {
        let v: Vec<Rc<Entry>> = {
            let p = self.tab().pane();
            p.sel.iter().filter_map(|i| p.rows.get(*i)).map(|r| r.e.clone()).collect()
        };
        if self.tab().loc() == &Loc::Trash {
            if !v.is_empty() {
                self.say("Remettez d’abord cet élément à sa place pour l’ouvrir");
            }
            return;
        }
        if v.len() == 1 && v[0].is_dir {
            return self.go_to(Loc::Dir(v[0].path()));
        }
        for (i, e) in v.iter().take(20).enumerate() {
            let p = e.path();
            if e.is_dir {
                if i > 0 || v.len() > 1 {
                    self.add_tab(Loc::Dir(p))
                }
            } else {
                // Un raccourci vers un dossier s'ouvre dans Folio.
                if e.ext == "lnk" {
                    if let Some(t) = resolve_lnk(&p) {
                        if is_dir(&t) {
                            self.go_to(Loc::Dir(norm(&t)));
                            continue;
                        }
                    }
                }
                ops::open(p, None, None, None);
            }
        }
    }
    pub fn act(&mut self, a: Act) {
        let id = self.id();
        let paths = self.tab().pane().paths();
        let dir = self.tab().loc().dir().map(|s| s.to_string());
        let in_trash = self.tab().loc() == &Loc::Trash;
        let files = !paths.is_empty() && !in_trash && !paths.iter().any(|p| p.starts_with("shell:") || p.len() <= 3);
        match a {
            Act::Nop => {}
            Act::Open => self.open_sel(),
            Act::OpenTab => {
                for p in paths.into_iter().filter(|p| is_dir(p)) {
                    self.add_tab(Loc::Dir(p))
                }
            }
            Act::OpenWin => {
                for p in paths.into_iter().filter(|p| is_dir(p)) {
                    self.later.push(Later::Window(Some(Loc::Dir(p))))
                }
            }
            Act::OpenWith => {
                if let Some(p) = paths.first() {
                    ops::open(p.clone(), Some("openas"), None, None)
                }
            }
            Act::Look => {
                if let Some(q) = &mut self.ql {
                    q.closing = !q.closing;
                } else if let Some(e) = self.tab().pane().cur().cloned() {
                    self.ql = Some(Ql { e, from: self.focus_rect, t: 0.0, closing: false, scroll: Default::default() });
                }
            }
            Act::Info => {
                if let Some(p) = paths.first().cloned().or(dir) {
                    ops::open(p, Some("properties"), None, None)
                }
            }
            Act::Rename => {
                if files && paths.len() == 1 {
                    let e = self.tab().pane().cur().unwrap().clone();
                    let mut ed = Ed::new(&e.name);
                    ed.anchor = 0;
                    ed.caret = if e.is_dir || e.ext.is_empty() { ed.t.len() } else { ed.t.len() - e.ext.encode_utf16().count() - 1 };
                    self.rename = Some(Rename { pane: self.tab().ap, path: e.path(), ed });
                    self.blink = Instant::now();
                    self.reveal();
                }
            }
            Act::Zip if files => {
                self.say("Compression en cours…");
                ops::run(id, Op::Zip(paths))
            }
            Act::Unzip if files => {
                self.say("Décompression en cours…");
                ops::run(id, Op::Unzip(paths))
            }
            Act::Dup if files => ops::run(id, Op::Duplicate(paths)),
            Act::Copy | Act::Cut if !paths.is_empty() && !in_trash => {
                let cut = a == Act::Cut && files;
                let n = paths.len();
                if ops::clip_files(self.hwnd, &paths, cut).is_ok() {
                    self.cut = if cut { paths.into_iter().collect() } else { Default::default() };
                    self.say(match (n, cut) {
                        (1, false) => "Élément copié".to_string(),
                        (_, false) => format!("{n} éléments copiés"),
                        (1, true) => "Élément coupé".to_string(),
                        (_, true) => format!("{n} éléments coupés"),
                    });
                }
            }
            Act::Paste => {
                if let Some(d) = dir {
                    let (v, cut) = ops::get_files(self.hwnd);
                    if !v.is_empty() {
                        if cut {
                            self.cut.clear();
                            ops::clip_clear(self.hwnd);
                            ops::run(id, Op::Move { src: v, dst: d })
                        } else {
                            ops::run(id, Op::Copy { src: v, dst: d })
                        }
                    }
                }
            }
            Act::CopyPath => {
                let v = if paths.is_empty() { dir.into_iter().collect() } else { paths };
                if !v.is_empty() {
                    ops::clip_text(self.hwnd, &v.join("\r\n"));
                    self.say("Chemin copié");
                }
            }
            Act::Trash if files => {
                let p = self.tab_mut().pane_mut();
                let f = p.sel.iter().next().copied().unwrap_or(0);
                p.sel.clear();
                p.focus = f;
                self.sync_columns();
                ops::run(id, Op::Trash(paths))
            }
            Act::Delete if !paths.is_empty() && (files || in_trash) => {
                let what = if paths.len() == 1 { format!("« {} »", self.tab().pane().cur().unwrap().name) } else { format!("ces {} éléments", paths.len()) };
                self.dlg = Some(Dialog { kind: Sheet::Delete, title: format!("Supprimer définitivement {what} ?"), text: "Cette action est irréversible.".into(), btns: vec![("Annuler", false), ("Supprimer", true)], t: 0.0, closing: false });
            }
            Act::Restore => ops::run(id, Op::Restore(paths)),
            Act::EmptyTrash => {
                self.dlg = Some(Dialog {
                    kind: Sheet::Empty,
                    title: "Vider la corbeille ?".into(),
                    text: "Tous les éléments qu’elle contient seront supprimés définitivement. Cette action est irréversible.".into(),
                    btns: vec![("Annuler", false), ("Vider la corbeille", true)],
                    t: 0.0,
                    closing: false,
                });
            }
            Act::Native => {
                let bg = if paths.is_empty() { dir } else { None };
                self.later.push(Later::Native { paths, bg })
            }
            Act::NewFolder | Act::NewFile => {
                if let Some(d) = dir {
                    self.clear_search();
                    ops::run(id, if a == Act::NewFolder { Op::NewFolder(d) } else { Op::NewFile(d) })
                }
            }
            Act::Term => {
                if let Some(d) = dir {
                    let wt = known(&FOLDERID_LocalAppData).map(|p| p + r"\Microsoft\WindowsApps\wt.exe");
                    match wt {
                        Some(w) if exists(&w) => ops::open(w, None, Some(format!("-d \"{}{}\"", d.trim_end_matches('\\'), if d.len() <= 3 { "\\." } else { "" })), Some(d)),
                        _ => ops::open("powershell.exe".into(), None, None, Some(d)),
                    }
                }
            }
            Act::Refresh => {
                CACHE.with(|c| {
                    c.borrow_mut().thumbs.clear();
                    c.borrow_mut().pv.clear();
                });
                crate::refresh_drives();
                for i in 0..self.tab().panes.len() {
                    self.reload(self.cur, i);
                }
            }
            Act::SelAll => {
                let p = self.tab_mut().pane_mut();
                p.sel = (0..p.rows.len()).collect();
                self.sync_columns();
            }
            Act::Back => self.hist(true),
            Act::Fwd => self.hist(false),
            Act::Up => self.up(),
            Act::View(v) => self.set_view(v),
            Act::Sort(s) => {
                let t = self.tab_mut();
                t.desc = t.sort == s && !t.desc;
                t.sort = s;
                let (d, tree) = (t.desc, t.view == View::List);
                for p in t.panes.iter_mut().chain(t.search.iter_mut()) {
                    p.resort(s, d, tree)
                }
                self.set_cfg(|c| {
                    c.sort = s;
                    c.desc = d
                });
            }
            Act::Hidden => {
                self.set_cfg(|c| c.hidden = !c.hidden);
                for i in 0..self.tabs.len() {
                    for j in 0..self.tabs[i].panes.len() {
                        self.reload(i, j)
                    }
                }
            }
            Act::Ext => self.set_cfg(|c| c.ext = !c.ext),
            Act::Theme(n) => {
                self.set_cfg(|c| c.theme = n);
                crate::theme_changed();
                self.apply_theme();
            }
            Act::NewTab => {
                let l = self.tab().loc().clone();
                self.add_tab(l)
            }
            Act::CloseTab => self.close_tab(self.cur),
            Act::NextTab(d) => {
                let n = self.tabs.len() as i32;
                self.switch((self.cur as i32 + d as i32).rem_euclid(n) as usize)
            }
            Act::NewWin => self.later.push(Later::Window(Some(self.tab().loc().clone()))),
            Act::Close => self.later.push(Later::Close),
            Act::Search => {
                self.end_rename(true);
                self.search_on = true;
                self.blink = Instant::now();
                let q = &mut self.tab_mut().query;
                q.anchor = 0;
                q.caret = q.t.len();
            }
            Act::Go => {
                self.end_rename(true);
                let mut e = Ed::new(&dir.unwrap_or_default());
                e.anchor = 0;
                self.go = Some((e, 0.0));
                self.blink = Instant::now();
            }
            Act::Undo => match self.undo.pop() {
                Some(u) => {
                    ops::run(id, Op::Undo(u))
                }
                None => self.say("Rien à annuler"),
            },
            Act::Side => self.set_cfg(|c| c.side = !c.side),
            Act::AddFav => {
                self.set_cfg(|c| {
                    for p in paths {
                        if !c.favs.contains(&p) {
                            c.favs.push(p)
                        }
                    }
                });
                self.build_side();
            }
            Act::DelFav(i) => {
                if let Some(Side::Item { loc: Loc::Dir(p), .. }) = self.side.get(i as usize) {
                    let p = p.clone();
                    self.set_cfg(|c| c.favs.retain(|f| *f != p));
                    self.build_side();
                }
            }
            Act::SideOpen(i) | Act::SideTab(i) => {
                if let Some(Side::Item { loc, .. }) = self.side.get(i as usize) {
                    let l = loc.clone();
                    if matches!(a, Act::SideTab(_)) {
                        self.add_tab(l)
                    } else {
                        self.go_to(l)
                    }
                }
            }
            Act::Eject(i) => {
                if let Some(Side::Item { loc: Loc::Dir(p), .. }) = self.side.get(i as usize) {
                    ops::run(id, Op::Eject(p.clone()))
                }
            }
            Act::Replace => match crate::install::enable() {
                Ok(()) => {
                    crate::set_resident(true);
                    self.set_cfg(|c| c.asked = true);
                    self.say("Folio remplace maintenant l’Explorateur Windows")
                }
                Err(e) => self.message("Le remplacement a échoué", &e),
            },
            Act::Unreplace => {
                crate::install::disable();
                crate::set_resident(false);
                self.say("L’Explorateur Windows est rétabli")
            }
            Act::Spot => post(Msg::Spot),
            Act::SpotKey => {
                let on = !CFG.with(|c| c.borrow().spot);
                self.set_cfg(|c| c.spot = on);
                self.say(match (crate::hotkey(on), on) {
                    (false, _) => "Ctrl K est déjà pris par une autre application",
                    (_, true) => "Ctrl K ouvre Spotlight partout",
                    _ => "Ctrl K ouvre Spotlight seulement dans Folio",
                })
            }
            Act::Maj => {
                if crate::maj::version().is_none() {
                    crate::maj::ask()
                } else if ops::BUSY.load(std::sync::atomic::Ordering::SeqCst) > 0 {
                    self.say("Attendez la fin de l’opération en cours")
                } else {
                    crate::maj::install()
                }
            }
            Act::About => {
                self.dlg = Some(Dialog {
                    kind: Sheet::About,
                    title: "Folio".into(),
                    text: format!("Version {}\nExplorateur de fichiers écrit en Rust, affiché par la carte graphique.\nPolice Inter (OFL) · icônes Lucide (ISC)", env!("CARGO_PKG_VERSION")),
                    btns: vec![("OK", true)],
                    t: 0.0,
                    closing: false,
                });
            }
            Act::Explorer => {
                let a = match self.tab().pane().cur() {
                    Some(e) if files => format!("/select,\"{}\"", e.path()),
                    _ => dir.map(|d| format!("\"{d}\"")).unwrap_or_default(),
                };
                let w = std::env::var("SystemRoot").unwrap_or(r"C:\Windows".into());
                ops::open(format!("{w}\\explorer.exe"), None, Some(a), None)
            }
            _ => {}
        }
        self.redraw();
    }
    pub fn close_tab(&mut self, i: usize) {
        if self.tabs.len() <= 1 {
            self.later.push(Later::Close);
            return;
        }
        self.end_rename(true);
        self.tabs.remove(i);
        let c = if i < self.cur { self.cur - 1 } else { self.cur };
        self.switch(c.min(self.tabs.len() - 1));
    }

    // ---------- clavier ----------
    pub fn typing(&self) -> bool {
        self.rename.is_some() || self.search_on || self.go.is_some()
    }
    pub fn on_key(&mut self, vk: u16, ctrl: bool, shift: bool, alt: bool) -> bool {
        self.blink = Instant::now();
        self.redraw();
        let k = VIRTUAL_KEY(vk);
        if self.dlg.as_ref().is_some_and(|d| !d.closing) {
            let d = self.dlg.as_ref().unwrap();
            let i = if k == VK_RETURN {
                d.btns.iter().position(|b| b.1)
            } else if k == VK_ESCAPE {
                Some(0)
            } else {
                None
            };
            if let Some(i) = i {
                self.dlg_btn(i)
            }
            return true;
        }
        if let Some(m) = &mut self.menu {
            if !m.closing {
                let n = m.items.len();
                let ok = |i: usize, m: &Menu| m.items[i].as_ref().is_some_and(|x| x.on);
                match k {
                    VK_ESCAPE => m.closing = true,
                    VK_DOWN | VK_UP => {
                        let mut i = m.sel.unwrap_or(if k == VK_DOWN { n - 1 } else { 0 });
                        for _ in 0..n {
                            i = if k == VK_DOWN { (i + 1) % n } else { (i + n - 1) % n };
                            if ok(i, m) {
                                break;
                            }
                        }
                        m.sel = Some(i);
                    }
                    VK_RETURN | VK_SPACE => {
                        if let Some(i) = m.sel {
                            self.menu_pick(i)
                        }
                    }
                    _ => {}
                }
                return true;
            }
        }
        if let Some((ed, _)) = &mut self.go {
            match k {
                VK_ESCAPE => self.go = None,
                VK_RETURN => {
                    let l = Loc::parse(&ed.text());
                    match &l {
                        Loc::Dir(p) if is_dir(p) => {
                            self.go = None;
                            self.go_to(l)
                        }
                        Loc::Dir(p) if exists(p) => {
                            let p = p.clone();
                            self.go = None;
                            self.show_file(&p);
                        }
                        Loc::Dir(_) => self.say("Ce dossier est introuvable"),
                        _ => {
                            self.go = None;
                            self.go_to(l)
                        }
                    }
                }
                _ => {
                    ed.key(vk, ctrl, shift, self.hwnd);
                }
            }
            return true;
        }
        if let Some(rn) = &mut self.rename {
            match k {
                VK_ESCAPE => self.end_rename(false),
                VK_RETURN | VK_TAB => self.end_rename(true),
                _ => {
                    rn.ed.key(vk, ctrl, shift, self.hwnd);
                }
            }
            return true;
        }
        if self.search_on {
            match k {
                VK_ESCAPE => {
                    self.clear_search();
                    return true;
                }
                VK_RETURN | VK_DOWN => {
                    self.search_on = false;
                    if self.tab().pane().sel.is_empty() {
                        self.move_sel(0, 0, false);
                    }
                    return true;
                }
                _ => {
                    let h = self.hwnd;
                    match self.tab_mut().query.key(vk, ctrl, shift, h) {
                        Ek::Changed => {
                            self.run_search();
                            return true;
                        }
                        Ek::Moved => return true,
                        Ek::Ignored if !ctrl => return true,
                        _ => {}
                    }
                }
            }
        }
        if self.ql.as_ref().is_some_and(|q| !q.closing) {
            match k {
                VK_ESCAPE | VK_SPACE => {
                    self.act(Act::Look);
                    return true;
                }
                VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_RETURN | VK_DELETE => {}
                _ => return true,
            }
            if k == VK_DELETE || k == VK_RETURN {
                self.ql.as_mut().unwrap().closing = true;
            }
        }
        // Une espace au milieu d'un nom saisi au clavier n'ouvre pas Coup d'œil.
        if k == VK_SPACE && self.typed.1.is_some_and(|t| t.elapsed().as_millis() < 900) {
            return false;
        }
        let a = match (k, ctrl, shift, alt) {
            (VK_RETURN, false, _, false) => Act::Open,
            (VK_RETURN, _, _, true) => Act::Info,
            (VK_RETURN, true, _, _) => Act::OpenTab,
            (VK_SPACE, false, _, false) => Act::Look,
            (VK_F2, ..) => Act::Rename,
            (VK_F5, ..) | (VK_R, true, ..) => Act::Refresh,
            (VK_BACK, false, ..) => Act::Up,
            (VK_UP, _, _, true) | (VK_UP, true, ..) => Act::Up,
            (VK_LEFT, _, _, true) => Act::Back,
            (VK_RIGHT, _, _, true) => Act::Fwd,
            (VK_DELETE, _, true, _) => Act::Delete,
            (VK_DELETE, ..) => {
                if self.tab().loc() == &Loc::Trash {
                    Act::Delete
                } else {
                    Act::Trash
                }
            }
            (VK_DOWN, true, ..) => Act::Open,
            (VK_A, true, ..) => Act::SelAll,
            (VK_C, true, true, _) => Act::CopyPath,
            (VK_C, true, ..) => Act::Copy,
            (VK_X, true, ..) => Act::Cut,
            (VK_V, true, ..) => Act::Paste,
            (VK_Z, true, ..) => Act::Undo,
            (VK_D, true, ..) => Act::Dup,
            (VK_N, true, true, _) => Act::NewFolder,
            (VK_N, true, ..) => Act::NewWin,
            (VK_T, true, ..) => Act::NewTab,
            (VK_W, true, ..) => Act::CloseTab,
            (VK_TAB, true, s, _) => Act::NextTab(if s { -1 } else { 1 }),
            (VK_F, true, ..) | (VK_F3, ..) => Act::Search,
            (VK_K, true, ..) => Act::Spot,
            (VK_L, true, ..) | (VK_F4, _, _, false) => Act::Go,
            (VK_H, true, ..) => Act::Hidden,
            (VK_B, true, ..) => Act::Side,
            (VK_1, true, ..) | (VK_2, true, ..) | (VK_3, true, ..) | (VK_4, true, ..) => Act::View(VIEWS[(vk - VK_1.0) as usize]),
            _ => Act::Nop,
        };
        if a != Act::Nop {
            self.act(a);
            return true;
        }
        if ctrl || alt {
            if ctrl && (k == VK_OEM_PLUS || k == VK_ADD || k == VK_OEM_MINUS || k == VK_SUBTRACT) {
                self.zoom_icons(if k == VK_OEM_PLUS || k == VK_ADD { 12.0 } else { -12.0 });
                return true;
            }
            return false;
        }
        match k {
            VK_LEFT => self.move_sel(-1, 0, shift),
            VK_RIGHT => self.move_sel(1, 0, shift),
            VK_UP => self.move_sel(0, -1, shift),
            VK_DOWN => self.move_sel(0, 1, shift),
            VK_ESCAPE => {
                self.tab_mut().pane_mut().sel.clear();
                self.cut.clear();
                if self.tab().search.is_some() {
                    self.clear_search();
                }
                self.sync_columns();
            }
            VK_HOME | VK_END | VK_PRIOR | VK_NEXT => {
                let n = self.tab().pane().rows.len();
                if n > 0 {
                    let page = match self.tab().shown() {
                        View::Icons => {
                            let (c, _, h) = self.grid();
                            c * ((self.view_h() / h) as usize).max(1)
                        }
                        _ => ((self.view_h() / ROW) as usize).max(1),
                    };
                    let f = self.tab().pane().focus;
                    let i = match k {
                        VK_HOME => 0,
                        VK_END => n - 1,
                        VK_PRIOR => f.saturating_sub(page),
                        _ => (f + page).min(n - 1),
                    };
                    self.select(self.tab().ap, i, false, shift);
                    self.reveal();
                }
            }
            _ => return false,
        }
        true
    }
    pub fn on_char(&mut self, c: u16) {
        if c < 32 || c == 127 {
            return;
        }
        self.blink = Instant::now();
        self.redraw();
        if self.dlg.is_some() || self.menu.as_ref().is_some_and(|m| !m.closing) {
            return;
        }
        if let Some((e, _)) = &mut self.go {
            return e.insert(&[c]);
        }
        if let Some(rn) = &mut self.rename {
            return rn.ed.insert(&[c]);
        }
        if self.search_on {
            self.tab_mut().query.insert(&[c]);
            return self.run_search();
        }
        if self.ql.is_some() || c == 32 && self.typed.1.map_or(true, |t| t.elapsed().as_millis() > 900) {
            return;
        }
        // Saisie rapide : va au premier élément dont le nom commence ainsi.
        if self.typed.1.map_or(true, |t| t.elapsed().as_millis() > 900) {
            self.typed.0.clear();
        }
        self.typed.0.push(c);
        self.typed.1 = Some(Instant::now());
        let q = Entry::new("".into(), String::from_utf16_lossy(&self.typed.0), true).key;
        let p = self.tab().pane();
        let n = p.rows.len();
        let st = if self.typed.0.len() == 1 && !p.sel.is_empty() { p.focus + 1 } else { p.focus };
        if let Some(i) = (0..n).map(|i| (st + i) % n).find(|i| p.rows[*i].e.key.starts_with(&q)) {
            self.select(self.tab().ap, i, false, false);
            self.reveal();
        }
    }
    pub fn show_file(&mut self, p: &str) {
        if let Some(d) = parent(p) {
            self.go_to(Loc::Dir(d));
            let p = p.to_string();
            self.tab_mut().panes[0].want = vec![p];
        }
    }
    pub fn zoom_icons(&mut self, d: f32) {
        self.set_icon(CFG.with(|c| c.borrow().icon) + d)
    }
    fn set_icon(&mut self, v: f32) {
        CFG.with(|c| c.borrow_mut().icon = v.clamp(40.0, 176.0));
        self.redraw();
    }

    // ---------- souris ----------
    pub fn hit(&self, x: f32, y: f32) -> Hit {
        self.hits.iter().rev().find(|h| h.0.has(x, y)).map(|h| h.1).unwrap_or(Hit::None)
    }
    pub fn rect_of(&self, h: Hit) -> Option<R> {
        self.hits.iter().rev().find(|x| x.1 == h).map(|x| x.0)
    }
    pub fn menu_pick(&mut self, i: usize) {
        let Some(m) = &mut self.menu else { return };
        if let Some(Some(it)) = m.items.get(i) {
            if it.on {
                m.closing = true;
                let a = it.act;
                self.act(a);
            }
        }
    }
    pub fn on_down(&mut self, x: f32, y: f32, ctrl: bool, shift: bool, dbl: bool) {
        self.mouse = (x, y);
        let hit = self.hit(x, y);
        self.redraw();
        if self.menu.as_ref().is_some_and(|m| !m.closing) {
            if !matches!(hit, Hit::Menu(_) | Hit::Panel) {
                self.menu.as_mut().unwrap().closing = true;
                // Comme sous macOS, le clic qui ferme un menu ne fait rien d'autre.
            }
            self.down = Some(Down { hit, x, y, moved: false, solo: false, grab: 0.0 });
            return;
        }
        let mut dn = Down { hit, x, y, moved: false, solo: false, grab: 0.0 };
        if !matches!(hit, Hit::RenameEdit) && self.rename.is_some() {
            self.end_rename(true);
        }
        if !matches!(hit, Hit::Search | Hit::SearchX) && self.search_on {
            self.search_on = false;
        }
        match hit {
            Hit::Item(p, i) => {
                let sel = self.tab().at(p as usize).sel.contains(&(i as usize)) && !(self.tab().columns() && self.tab().ap != p as usize);
                if dbl && !ctrl && !shift {
                    self.select(p as usize, i as usize, false, false);
                    let dir = self.tab().at(p as usize).rows.get(i as usize).is_some_and(|r| r.e.is_dir);
                    if !(self.tab().columns() && dir) {
                        self.open_sel();
                    }
                    dn.hit = Hit::None;
                } else if sel && !ctrl && !shift {
                    dn.solo = true; // la sélection multiple n'est réduite qu'au relâchement
                } else {
                    self.select(p as usize, i as usize, ctrl, shift);
                }
            }
            Hit::Bg(p) => {
                let pi = p as usize;
                if self.tab().columns() && self.tab().ap != pi {
                    self.tab_mut().ap = pi.min(self.tab().panes.len() - 1);
                }
                let gal = self.tab().shown() == View::Gallery;
                let pn = self.tab_mut().at_mut(pi);
                if !ctrl && !shift && !gal {
                    pn.sel.clear();
                }
                if !gal {
                    let o = self.pane_org(pi);
                    let pn = self.tab().at(pi);
                    self.marquee = Some(Marquee { pane: pi, x0: x - o.x, y0: y - o.y + pn.scroll.pos, base: pn.sel.clone() });
                }
                self.sync_columns();
            }
            Hit::Tri(i) => self.toggle(i as usize),
            Hit::Search => {
                if !self.search_on {
                    self.act(Act::Search)
                } else if let (Some(q), Some(g)) = (self.rect_of(Hit::Search), self.gfx.take()) {
                    self.tab_mut().query.click(&g, F::Reg, 13.0, x - q.x - 30.0, shift);
                    self.gfx = Some(g);
                }
            }
            Hit::RenameEdit | Hit::GoEdit => {
                if let (Some(q), Some(g)) = (self.rect_of(hit), self.gfx.take()) {
                    if hit == Hit::GoEdit {
                        if let Some((e, _)) = &mut self.go {
                            e.click(&g, F::Reg, 17.0, x - q.x, shift)
                        }
                    } else if let Some(rn) = &mut self.rename {
                        rn.ed.click(&g, F::Reg, 12.0, x - q.x - 5.0, shift)
                    }
                    self.gfx = Some(g);
                }
            }
            Hit::Bar(p) => {
                let q = self.rect_of(hit).unwrap();
                dn.grab = y - q.y;
                let _ = p;
            }
            Hit::Slider => self.slide(x),
            Hit::Scrim => {
                if self.go.is_some() {
                    self.go = None
                } else if let Some(q) = &mut self.ql {
                    q.closing = true
                }
            }
            Hit::Tab(i) => {
                if i as usize != self.cur {
                    self.switch(i as usize)
                }
            }
            _ => {}
        }
        self.down = Some(dn);
    }
    /// Origine du contenu défilant d'une colonne.
    pub fn pane_org(&self, p: usize) -> R {
        let c = self.content();
        let t = self.tab();
        if t.columns() {
            r(c.x + p as f32 * COLW - t.h.pos, self.top(), COLW, self.view_h())
        } else {
            let h = if t.shown() == View::List { HEAD } else { 0.0 };
            r(c.x, self.top() + h, c.w, self.view_h())
        }
    }
    fn slide(&mut self, x: f32) {
        if let Some(q) = self.rect_of(Hit::Slider) {
            let t = ((x - q.x - 8.0) / (q.w - 16.0)).clamp(0.0, 1.0);
            self.set_icon(40.0 + t * 136.0);
        }
    }
    pub fn on_move(&mut self, x: f32, y: f32, held: bool) {
        self.mouse = (x, y);
        let h = self.hit(x, y);
        if h != self.hot {
            self.hot = h;
            self.redraw();
        }
        if let (Some(m), Hit::Menu(i)) = (&mut self.menu, h) {
            m.sel = m.items.get(i as usize).and_then(|x| x.as_ref()).filter(|x| x.on).map(|_| i as usize);
            self.redraw();
        } else if let (Some(m), true) = (&mut self.menu, matches!(h, Hit::Panel | Hit::Scrim)) {
            m.sel = None;
        }
        if !held {
            self.down = None;
            self.marquee = None;
            return;
        }
        let Some(d) = &mut self.down else { return };
        let far = (x - d.x).abs().max((y - d.y).abs()) > 5.0;
        let first = far && !d.moved;
        d.moved |= far;
        let (hit, grab, moved) = (d.hit, d.grab, d.moved);
        match hit {
            Hit::Item(p, _) if first => {
                let v = self.tab().at(p as usize).paths();
                if !v.is_empty() && self.tab().loc() != &Loc::Trash {
                    self.down = None;
                    self.later.push(Later::Drag(v));
                }
            }
            Hit::Bg(_) if moved => self.marquee_update(),
            Hit::SideEdge => {
                CFG.with(|c| c.borrow_mut().side_w = (x - 12.0).clamp(160.0, 360.0));
                self.redraw();
            }
            Hit::Slider => self.slide(x),
            Hit::Bar(p) => {
                let o = self.pane_org(p as usize);
                let s = &mut self.tab_mut().at_mut(p as usize).scroll;
                let (_, bh) = bar_geom(o.h, s.max, 0.0);
                let v = (y - grab - o.y - 3.0) / (o.h - 6.0 - bh).max(1.0) * s.max;
                s.go(v);
                s.pos = s.to;
                self.redraw();
            }
            Hit::Search | Hit::RenameEdit | Hit::GoEdit => {
                if let (Some(q), Some(g)) = (self.rect_of(hit), self.gfx.take()) {
                    match hit {
                        Hit::Search => self.tab_mut().query.click(&g, F::Reg, 13.0, x - q.x - 30.0, true),
                        Hit::GoEdit => {
                            if let Some((e, _)) = &mut self.go {
                                e.click(&g, F::Reg, 17.0, x - q.x, true)
                            }
                        }
                        _ => {
                            if let Some(rn) = &mut self.rename {
                                rn.ed.click(&g, F::Reg, 12.0, x - q.x - 5.0, true)
                            }
                        }
                    }
                    self.gfx = Some(g);
                    self.redraw();
                }
            }
            _ => {}
        }
    }
    pub fn marquee_rect(&self) -> Option<R> {
        let m = self.marquee.as_ref()?;
        let o = self.pane_org(m.pane);
        let (x, y) = (self.mouse.0 - o.x, self.mouse.1 - o.y + self.tab().at(m.pane).scroll.pos);
        Some(r(m.x0.min(x), m.y0.min(y), (x - m.x0).abs(), (y - m.y0).abs()))
    }
    pub fn marquee_update(&mut self) {
        let Some(q) = self.marquee_rect() else { return };
        let m = self.marquee.as_ref().unwrap();
        let (pi, mut sel) = (m.pane, m.base.clone());
        let n = self.tab().at(pi).rows.len();
        let icons = self.tab().shown() == View::Icons;
        // On ne teste que les rangées concernées, même avec des milliers de fichiers.
        let (a, b) = if icons {
            let (c, _, h) = self.grid();
            ((((q.y - 8.0) / h).floor().max(0.0) as usize) * c, (((q.bottom() - 8.0) / h).ceil().max(0.0) as usize) * c)
        } else {
            ((((q.y - 4.0) / ROW).floor().max(0.0)) as usize, ((q.bottom() - 4.0) / ROW).ceil().max(0.0) as usize)
        };
        for i in a.min(n)..b.min(n) {
            let mut c = self.item_rect(i);
            if icons {
                c = r(c.cx() - self.icon / 2.0 - 4.0, c.y + 4.0, self.icon + 8.0, c.h - 22.0);
            }
            if c.hits(&q) {
                sel.insert(i);
            }
        }
        let p = self.tab_mut().at_mut(pi);
        if let Some(f) = sel.iter().next() {
            p.focus = *f;
            p.anchor = *f;
        }
        p.sel = sel;
        self.redraw();
    }
    pub fn on_up(&mut self, x: f32, y: f32) {
        self.redraw();
        let Some(d) = self.down.take() else { return };
        self.marquee = None;
        let hit = self.hit(x, y);
        if let Some(m) = &self.menu {
            if !m.closing {
                if let Hit::Menu(i) = hit {
                    self.menu_pick(i as usize)
                }
                return;
            }
        }
        if let (Hit::Item(p, i), true, false) = (d.hit, d.solo, d.moved) {
            return self.select(p as usize, i as usize, false, false);
        }
        if matches!(d.hit, Hit::Bg(_)) {
            self.sync_columns();
        }
        if d.hit == Hit::SideEdge || d.hit == Hit::Slider {
            CFG.with(|c| c.borrow().save());
        }
        if hit != d.hit {
            return;
        }
        let below = |s: &Self| s.rect_of(hit).map(|q| (q.x, q.bottom() + 6.0)).unwrap_or((x, y));
        match hit {
            Hit::Close => self.act(Act::Close),
            Hit::Min => unsafe {
                let _ = ShowWindow(self.hwnd, SW_MINIMIZE);
            },
            Hit::Max => crate::toggle_max(self.hwnd),
            Hit::Side(i) => self.act(Act::SideOpen(i)),
            Hit::SideEject(i) => self.act(Act::Eject(i)),
            Hit::SideToggle => self.act(Act::Side),
            Hit::Maj => self.act(Act::Maj),
            Hit::Back => self.act(Act::Back),
            Hit::Fwd => self.act(Act::Fwd),
            Hit::View(i) => self.set_view(VIEWS[i as usize]),
            Hit::NewBtn => self.act(Act::NewFolder),
            Hit::SortBtn => {
                let (a, b) = below(self);
                let (s, d) = (self.tab().sort, self.tab().desc);
                let v = SORTS.iter().map(|(l, k)| Self::mc(if s == *k { format!("{l}{}", if d { "  ↑" } else { "  ↓" }) } else { l.to_string() }, Act::Sort(*k), s == *k)).collect();
                self.popup(v, a, b)
            }
            Hit::MoreBtn => {
                let (a, b) = below(self);
                self.more_menu(a, b)
            }
            Hit::SearchX => self.clear_search(),
            Hit::TabX(i) => self.close_tab(i as usize),
            Hit::TabAdd => self.act(Act::NewTab),
            Hit::Head(i) => self.act(Act::Sort(SORTS[i as usize].1)),
            Hit::Seg(i) => {
                if let Some((l, _)) = self.crumbs().into_iter().nth(i as usize) {
                    self.go_to(l)
                }
            }
            Hit::QlX => self.act(Act::Look),
            Hit::QlOpen => {
                self.act(Act::Look);
                self.act(Act::Open)
            }
            Hit::Btn(i) => self.dlg_btn(i as usize),
            _ => {}
        }
    }
    pub fn on_right(&mut self, x: f32, y: f32) {
        if self.dlg.is_some() || self.go.is_some() || self.ql.is_some() {
            return;
        }
        self.end_rename(true);
        self.menu = None;
        self.mouse = (x, y);
        match self.hit(x, y) {
            Hit::Item(p, i) => {
                let t = self.tab();
                if !t.at(p as usize).sel.contains(&(i as usize)) || (t.columns() && t.ap != p as usize) {
                    self.select(p as usize, i as usize, false, false);
                }
                self.item_menu(x, y)
            }
            Hit::Bg(p) => {
                let pi = p as usize;
                let t = self.tab_mut();
                if t.columns() {
                    t.ap = pi.min(t.panes.len() - 1)
                }
                t.pane_mut().sel.clear();
                self.sync_columns();
                self.bg_menu(x, y)
            }
            Hit::Side(i) => self.side_menu(i, x, y),
            _ => {}
        }
        self.redraw();
    }
    pub fn on_middle(&mut self, x: f32, y: f32) {
        match self.hit(x, y) {
            Hit::Item(p, i) => {
                self.select(p as usize, i as usize, false, false);
                self.act(Act::OpenTab)
            }
            Hit::Side(i) => self.act(Act::SideTab(i)),
            Hit::Tab(i) | Hit::TabX(i) => self.close_tab(i as usize),
            _ => {}
        }
    }
    pub fn on_wheel(&mut self, d: f32, horiz: bool, ctrl: bool, shift: bool) {
        self.redraw();
        // Molette classique : crans de 120. Pavé tactile : petits incréments très fréquents.
        let soft = d.abs() < 119.0;
        let px = -d / 120.0 * 104.0;
        if let Some(m) = &self.menu {
            if !m.closing {
                return;
            }
        }
        if let Some(q) = &mut self.ql {
            q.scroll.wheel(px, soft);
            return;
        }
        if self.dlg.is_some() || self.go.is_some() {
            return;
        }
        if ctrl {
            return self.zoom_icons(d / 120.0 * 10.0);
        }
        let (x, y) = self.mouse;
        if x < self.side_px() {
            self.side_scroll.wheel(px, soft);
            return;
        }
        let hz = horiz || shift;
        let px = if horiz { -px } else { px };
        let v = self.tab().shown();
        if v == View::Gallery {
            self.tab_mut().film.wheel(px, soft);
        } else if self.tab().columns() {
            if hz {
                self.tab_mut().h.wheel(px, soft);
            } else {
                let c = self.content();
                let i = ((x - c.x + self.tab().h.pos) / COLW).max(0.0) as usize;
                if i < self.tab().panes.len() {
                    self.tab_mut().panes[i].scroll.wheel(px, soft);
                }
            }
        } else if !hz {
            self.tab_mut().pane_mut().scroll.wheel(px, soft);
        }
        let _ = y;
    }

    /// Fil d'Ariane de l'emplacement courant.
    pub fn crumbs(&mut self) -> Vec<(Loc, String)> {
        let loc = self.tab().loc().clone();
        let mut v = vec![];
        if let Loc::Dir(p) = &loc {
            let mut c = Some(p.clone());
            while let Some(x) = c {
                let n = if parent(&x).is_none() {
                    // Le nom du volume est demandé une seule fois : l'appel peut être lent.
                    if self.loc_cache.0 != Loc::Dir(x.clone()) {
                        self.loc_cache = (Loc::Dir(x.clone()), if x.starts_with(r"\\") { x.clone() } else { drive_label(&x) });
                    }
                    self.loc_cache.1.clone()
                } else {
                    nice(&x).unwrap_or_else(|| base(&x))
                };
                c = parent(&x);
                v.push((Loc::Dir(x), n));
            }
            v.reverse();
        } else {
            v.push((loc.clone(), loc.title()));
        }
        v
    }

    // ---------- glisser-déposer ----------
    pub fn drop_target(&self, h: Hit) -> Option<Loc> {
        let t = self.tab();
        match h {
            Hit::Item(p, i) => {
                let pn = t.at(p as usize);
                match pn.rows.get(i as usize) {
                    Some(rw) if rw.e.is_dir && pn.loc != Loc::Trash => Some(Loc::Dir(rw.e.path())),
                    _ => pn.loc.dir().map(|d| Loc::Dir(d.into())),
                }
            }
            Hit::Bg(p) => Some(t.at(p as usize).loc.clone()).filter(|l| matches!(l, Loc::Dir(_) | Loc::Trash)),
            Hit::Side(i) => match self.side.get(i as usize) {
                Some(Side::Item { loc: l @ (Loc::Dir(_) | Loc::Trash), .. }) => Some(l.clone()),
                _ => None,
            },
            Hit::Tab(i) => self.tabs.get(i as usize).map(|t| t.loc().clone()).filter(|l| matches!(l, Loc::Dir(_))),
            _ => None,
        }
    }
    /// 0 : rien, 1 : copie, 2 : déplacement.
    pub fn drag_over(&mut self, x: f32, y: f32, ctrl: bool, shift: bool) -> u32 {
        self.mouse = (x, y);
        let h = self.hit(x, y);
        let tgt = self.drop_target(h);
        let Some(d) = &mut self.drop else { return 0 };
        if d.hit != h {
            d.hit = h;
            d.since = Instant::now();
        }
        let r = match tgt {
            Some(Loc::Trash) => 2,
            Some(Loc::Dir(t)) => {
                let lt = t.to_lowercase();
                let selfdrop = d.paths.iter().any(|p| {
                    let p = p.to_lowercase();
                    lt == p || lt.starts_with(&(p + "\\"))
                });
                let same = d.paths.iter().all(|p| parent(p).is_some_and(|x| x.eq_ignore_ascii_case(&t)));
                if d.paths.is_empty() || selfdrop || (same && !ctrl) {
                    0
                } else if ctrl {
                    1
                } else if shift || d.paths[0].get(..2).map(|s| s.to_lowercase()) == t.get(..2).map(|s| s.to_lowercase()) {
                    2
                } else {
                    1
                }
            }
            _ => 0,
        };
        self.redraw();
        r
    }
    pub fn dropped(&mut self, eff: u32) {
        let Some(d) = self.drop.take() else { return };
        self.redraw();
        if eff == 0 {
            return;
        }
        match self.drop_target(d.hit) {
            Some(Loc::Trash) => ops::run(self.id(), Op::Trash(d.paths)),
            Some(Loc::Dir(t)) => ops::run(self.id(), if eff == 1 { Op::Copy { src: d.paths, dst: t } } else { Op::Move { src: d.paths, dst: t } }),
            _ => {}
        }
    }
}

pub const SORTS: [(&str, Sort); 4] = [("Trier par nom", Sort::Name), ("Trier par date", Sort::Date), ("Trier par taille", Sort::Size), ("Trier par type", Sort::Kind)];

pub fn menu_h(v: &[Option<Mi>]) -> f32 {
    v.iter().map(|i| if i.is_some() { 25.0 } else { 11.0 }).sum::<f32>() + 12.0
}
pub fn bar_geom(vh: f32, max: f32, pos: f32) -> (f32, f32) {
    let h = ((vh - 6.0) * vh / (vh + max)).max(28.0);
    let t = if max > 0.0 { (pos / max).clamp(0.0, 1.0) } else { 0.0 };
    (3.0 + t * (vh - 6.0 - h), h)
}
fn dummy() -> Pane {
    Pane {
        loc: Loc::Computer,
        root: vec![],
        kids: Default::default(),
        open: Default::default(),
        rows: vec![],
        sel: Default::default(),
        focus: 0,
        anchor: 0,
        scroll: Default::default(),
        req: 0,
        loading: false,
        since: Instant::now(),
        err: None,
        watch: None,
        pos: Default::default(),
        want: vec![],
        free: None,
        rename_new: false,
            cols: (0, 0.0),
    }
}
