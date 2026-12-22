//! Spotlight : barre de recherche au milieu de l'écran (applications, fichiers, web avec Brave).
use crate::app::*;
use crate::bus::*;
use crate::draw::{art, pal, thumb};
use crate::edit::{Ed, Ek};
use crate::fs::*;
use crate::gfx::*;
use crate::icons::Ic;
use crate::ops;
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, Condvar, Mutex, Once, RwLock};
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

// ---------- correspondance ----------
/// Minuscules sans accents.
fn fold(s: &str) -> String {
    s.chars()
        .flat_map(|c| c.to_lowercase())
        .map(|c| match c {
            'à' | 'â' | 'ä' | 'á' | 'ã' | 'å' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'î' | 'ï' | 'í' | 'ì' => 'i',
            'ô' | 'ö' | 'ó' | 'ò' | 'õ' => 'o',
            'ù' | 'û' | 'ü' | 'ú' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            '’' => '\'',
            c => c,
        })
        .collect()
}
/// Le mot commence-t-il un mot du nom ?
fn at_word(k: &str, w: &str) -> bool {
    k.match_indices(w).any(|(i, _)| i == 0 || !k[..i].ends_with(|c: char| c.is_alphanumeric()))
}
/// Pertinence de `k` pour la recherche `q` (déjà simplifiés tous les deux).
fn score(k: &str, q: &str) -> Option<i32> {
    if !q.split_whitespace().all(|w| k.contains(w)) {
        return None;
    }
    let s = if k == q {
        100
    } else if k.starts_with(q) {
        80
    } else if at_word(k, q) {
        60
    } else if q.split_whitespace().all(|w| at_word(k, w)) {
        50
    } else {
        25
    };
    Some(s * 10 - (k.len() as i32).min(90))
}

// ---------- index ----------
/// Un dossier racine et tout ce qu'il contient ; les noms sont rangés bout à bout.
struct Shard {
    root: String,
    at: Instant,
    hot: bool,
    dirs: Vec<Arc<str>>,
    names: String,
    keys: String,
    items: Vec<Item>,
}
struct Item {
    dir: u32,
    name: (u32, u16),
    key: (u32, u16),
    is_dir: bool,
    mtime: u64,
}
static INDEX: RwLock<Vec<Arc<Shard>>> = RwLock::new(vec![]);
static BUILDING: AtomicBool = AtomicBool::new(false);
type Apps = Arc<Vec<(Entry, String)>>;
static APPS: Mutex<Option<(Instant, Apps)>> = Mutex::new(None);
static BRAVE: Mutex<Option<String>> = Mutex::new(None);
const MAX: usize = 1_000_000;

fn build(root: &str, hot: bool, skip: &HashSet<String>) -> Shard {
    let mut s = Shard { root: root.into(), at: Instant::now(), hot, dirs: vec![], names: String::new(), keys: String::new(), items: vec![] };
    let mut queue = std::collections::VecDeque::from([root.to_string()]);
    while let Some(d) = queue.pop_front() {
        let n = s.dirs.len() as u32;
        s.dirs.push(d.as_str().into());
        let _ = scan(&d, false, |e| {
            if e.is_dir {
                let p = e.path();
                if skip.contains(&p.to_lowercase()) {
                    return true;
                }
                // Jonctions ignorées (boucles), et dossiers de code qui noieraient tout le reste.
                if e.attr & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0 && e.name != "node_modules" && !e.name.starts_with('$') {
                    queue.push_back(p);
                }
            }
            let k = fold(&e.name);
            s.items.push(Item { dir: n, name: (s.names.len() as u32, e.name.len() as u16), key: (s.keys.len() as u32, k.len() as u16), is_dir: e.is_dir, mtime: e.mtime });
            s.names += &e.name;
            s.keys += &k;
            s.items.len() < MAX
        });
        if s.items.len() >= MAX {
            break;
        }
    }
    s.names.shrink_to_fit();
    s.keys.shrink_to_fit();
    s.items.shrink_to_fit();
    s
}
/// Met à jour l'index en arrière-plan : dossiers courants souvent, le reste du disque rarement.
pub fn refresh() {
    if BUILDING.swap(true, SeqCst) {
        return;
    }
    spawn(|| {
        unsafe {
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
        }
        if APPS.lock().unwrap().as_ref().is_none_or(|a| a.0.elapsed().as_secs() > 60) {
            let mut v: Vec<(Entry, String)> = list(&Loc::Apps, false).unwrap_or_default().into_iter().map(|mut e| {
                if e.ext == "lnk" {
                    // Menu Démarrer lu directement : on masque l'extension du raccourci.
                    e.full = Some(e.path());
                    e.name.truncate(e.name.len() - 4);
                }
                let k = fold(&e.name);
                (e, k)
            }).collect();
            let mut seen = HashSet::new();
            v.retain(|x| seen.insert(x.1.clone()));
            *APPS.lock().unwrap() = Some((Instant::now(), Arc::new(v)));
            *BRAVE.lock().unwrap() = find_brave();
            post(Msg::SpotTick);
        }
        let mut roots: Vec<(String, bool)> = vec![];
        let mut add = |p: Option<String>, hot: bool| {
            if let Some(p) = p {
                if !roots.iter().any(|r| r.0.eq_ignore_ascii_case(&p)) {
                    roots.push((p, hot))
                }
            }
        };
        for k in [FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Pictures, FOLDERID_Videos, FOLDERID_Music] {
            add(known(&k), true);
        }
        add(known(&FOLDERID_PublicDesktop), true);
        add(known(&FOLDERID_Profile), false);
        // Lecteur Z: de Wine : toute la machine hôte.
        let wine = crate::WINE.load(SeqCst);
        for d in drives() {
            if d.ty == 3 && !(wine && d.root.starts_with('Z')) {
                add(Some(d.root), false)
            }
        }
        // Chaque racine laisse les autres de côté ; Windows et les programmes ne sont pas des fichiers personnels.
        let mut skip: HashSet<String> = roots.iter().map(|r| r.0.to_lowercase()).collect();
        for k in [FOLDERID_Windows, FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86, FOLDERID_ProgramData, FOLDERID_UserProfiles, FOLDERID_LocalAppData, FOLDERID_LocalAppDataLow, FOLDERID_RoamingAppData] {
            skip.extend(known(&k).map(|p| p.to_lowercase()));
        }
        INDEX.write().unwrap().retain(|s| roots.iter().any(|r| r.0 == s.root));
        for (r, hot) in roots {
            let max = if hot { 20 } else { 900 };
            if INDEX.read().unwrap().iter().any(|s| s.root == r && s.at.elapsed().as_secs() < max && s.hot == hot) {
                continue;
            }
            let s = Arc::new(build(&r, hot, &skip));
            let mut v = INDEX.write().unwrap();
            v.retain(|x| x.root != r);
            v.push(s);
            drop(v);
            post(Msg::SpotTick);
        }
        BUILDING.store(false, SeqCst);
        post(Msg::SpotTick);
    });
}
/// Prépare l'index un peu après le démarrage, pour que la première recherche soit immédiate.
pub fn warm() {
    spawn(|| {
        std::thread::sleep(Duration::from_secs(4));
        refresh();
    });
}

fn find_files(q: &str, my: u64) -> Option<Vec<Entry>> {
    let shards = INDEX.read().unwrap().clone();
    let mut best: Vec<(i32, usize, usize)> = vec![];
    let now = now();
    for (si, s) in shards.iter().enumerate() {
        for (i, it) in s.items.iter().enumerate() {
            if i & 0xFFF == 0 && GEN.load(SeqCst) != my {
                return None;
            }
            let k = &s.keys[it.key.0 as usize..it.key.0 as usize + it.key.1 as usize];
            let Some(mut n) = score(k, q) else { continue };
            let days = now.saturating_sub(it.mtime) / 864_000_000_000;
            n += match days {
                0..=1 => 60,
                2..=7 => 40,
                8..=30 => 20,
                _ => 0,
            };
            n += if s.hot { 60 } else { 0 } + if it.is_dir { 30 } else { 0 };
            n -= 8 * s.dirs[it.dir as usize].matches('\\').count().min(12) as i32;
            if best.len() < 24 || n > best[best.len() - 1].0 {
                let p = best.partition_point(|b| b.0 >= n);
                best.insert(p, (n, si, i));
                best.truncate(24);
            }
        }
    }
    let mut out = vec![];
    for (_, si, i) in best {
        let (s, it) = (&shards[si], &shards[si].items[i]);
        let mut e = Entry::new(s.dirs[it.dir as usize].clone(), s.names[it.name.0 as usize..it.name.0 as usize + it.name.1 as usize].to_string(), it.is_dir);
        e.mtime = it.mtime;
        if exists(&e.path()) {
            out.push(e);
        }
        if out.len() == ROWS {
            break;
        }
    }
    Some(out)
}
fn now() -> u64 {
    let f = unsafe { windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() };
    ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64
}

/// Un seul fil cherche ; une nouvelle frappe interrompt la recherche en cours.
static GEN: AtomicU64 = AtomicU64::new(0);
static ASK: Mutex<Option<(u64, String)>> = Mutex::new(None);
static CV: Condvar = Condvar::new();
fn ask(gen: u64, q: String) {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        spawn(|| loop {
            let (g, q) = {
                let mut a = ASK.lock().unwrap();
                loop {
                    if let Some(x) = a.take() {
                        break x;
                    }
                    a = CV.wait(a).unwrap();
                }
            };
            if let Some(items) = find_files(&q, g) {
                post(Msg::SpotFiles { gen: g, items });
            }
        })
    });
    *ASK.lock().unwrap() = Some((gen, q));
    CV.notify_one();
}

// ---------- Brave ----------
fn find_brave() -> Option<String> {
    for hive in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        let mut b = [0u16; 1024];
        let mut n = 2048u32;
        let ok = unsafe { RegGetValueW(hive, w!("Software\\Microsoft\\Windows\\CurrentVersion\\App Paths\\brave.exe"), None, RRF_RT_REG_SZ, None, Some(b.as_mut_ptr() as _), Some(&mut n)).is_ok() };
        let p = from_wide(&b).trim_matches('"').to_string();
        if ok && exists(&p) {
            return Some(p);
        }
    }
    ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
        .iter()
        .filter_map(|v| std::env::var(v).ok())
        .map(|d| format!("{d}\\BraveSoftware\\Brave-Browser\\Application\\brave.exe"))
        .find(|p| exists(p))
}
fn url(q: &str) -> String {
    let mut s = String::from("https://search.brave.com/search?q=");
    for b in q.trim().bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            s.push(b as char)
        } else {
            s += &format!("%{b:02X}")
        }
    }
    s
}
/// Dans Brave s'il est installé, sinon Brave Search dans le navigateur par défaut.
fn web(q: &str) {
    let u = url(q);
    match BRAVE.lock().unwrap().clone().or_else(find_brave) {
        Some(b) => ops::open(b, None, Some(format!("\"{u}\"")), None),
        None => ops::open(u, None, None, None),
    }
}

// ---------- fenêtre ----------
const CLASS: PCWSTR = w!("FolioSpotlight");
const ROWS: usize = 8;
const M: f32 = 60.0; // marge pour l'ombre
const W: f32 = 680.0;
const BAR: f32 = 62.0;
const ROW: f32 = 46.0;
const HEAD: f32 = 28.0;
const FULL: f32 = BAR + 2.0 * HEAD + ROWS as f32 * ROW + 9.0 + ROW + 10.0;

#[derive(Clone)]
enum Row {
    App(Entry),
    File(Entry),
    Web,
}
impl Row {
    fn id(&self) -> String {
        match self {
            Row::App(e) | Row::File(e) => e.path(),
            Row::Web => String::new(),
        }
    }
}
struct Spot {
    hwnd: HWND,
    gfx: Gfx,
    pos: POINT,
    size: SIZE,
    dc: HDC,
    bmp: HBITMAP,
    bits: *mut u8,
    shot: Option<Img>,
    blurred: bool,
    dark: bool,
    ed: Ed,
    files: Vec<Entry>,
    rows: Vec<Row>,
    sel: usize,
    moved: bool,
    sel_y: Option<f32>,
    h: f32,
    gen: u64,
    pending: bool,
    enter: bool,
    born: Instant,
    closing: Option<Instant>,
    last: Instant,
    blink: Instant,
    mouse: POINT,
    drag: bool,
}
impl Spot {
    fn free(self) -> Gfx {
        unsafe {
            let _ = DeleteDC(self.dc);
            let _ = DeleteObject(self.bmp);
        }
        self.gfx
    }
}
thread_local! {
    static SPOT: RefCell<Option<Spot>> = const { RefCell::new(None) };
    /// Surfaces gardées d'une ouverture à l'autre : la barre apparaît sans attendre.
    static IDLE: RefCell<Option<Gfx>> = const { RefCell::new(None) };
}
fn on<T>(f: impl FnOnce(&mut Spot) -> T) -> Option<T> {
    SPOT.with(|s| s.try_borrow_mut().ok()?.as_mut().map(f))
}

pub fn toggle(sh: Rc<Shared>) {
    // Pendant la fermeture animée, un nouvel appui rouvre la barre.
    match on(|s| s.closing.is_some()) {
        Some(false) => return close(),
        Some(true) => destroy(),
        None => {}
    }
    refresh();
    unsafe { open(sh) };
}
fn close() {
    on(|s| s.closing.get_or_insert_with(Instant::now).elapsed());
    frame();
}
pub fn destroy() {
    // Retiré avant la destruction : les messages qu'elle envoie ne trouvent plus rien.
    if let Some(s) = SPOT.with(|s| s.try_borrow_mut().ok().and_then(|mut s| s.take())) {
        GEN.fetch_add(1, SeqCst);
        let h = s.hwnd;
        IDLE.with(|i| *i.borrow_mut() = Some(s.free()));
        unsafe {
            let _ = DestroyWindow(h);
        }
    }
}
/// Le périphérique graphique a changé : plus rien n'est réutilisable.
pub fn reset() {
    destroy();
    IDLE.with(|i| *i.borrow_mut() = None);
}

unsafe fn open(sh: Rc<Shared>) {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(proc),
            hInstance: crate::hinst(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        });
    });
    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
    let (mut dx, mut dy) = (96, 96);
    let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = GetMonitorInfoW(mon, &mut mi);
    let wa = mi.rcWork;
    let (ww, wh) = ((wa.right - wa.left) as f32, (wa.bottom - wa.top) as f32);
    // Sur un très petit écran, tout rétrécit pour tenir.
    let s = (dx as f32 / 96.0).min(ww / (W + 20.0)).min(wh / (FULL + 20.0));
    let size = SIZE { cx: ((W + 2.0 * M) * s).round() as i32, cy: ((FULL + 2.0 * M) * s).round() as i32 };
    // La barre au milieu de l'écran, remontée juste assez pour que les résultats tiennent dessous.
    let top = ((wh - BAR * s) / 2.0).min(wh - (FULL + 24.0) * s).max(0.0);
    let pos = POINT { x: wa.left + ((ww - size.cx as f32) / 2.0) as i32, y: wa.top + (top - M * s) as i32 };

    // Ce qui se trouve derrière la barre, pour l'effet de verre dépoli.
    let screen = GetDC(None);
    let dc = CreateCompatibleDC(screen);
    let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: size.cx, biHeight: -size.cy, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
    let mut bits = std::ptr::null_mut();
    let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, None, 0).unwrap_or_default();
    if bits.is_null() {
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        return;
    }
    SelectObject(dc, bmp);
    let shot = BitBlt(dc, 0, 0, size.cx, size.cy, screen, pos.x, pos.y, SRCCOPY).is_ok().then(|| {
        let _ = GdiFlush();
        let mut d = std::slice::from_raw_parts(bits as *const u8, (size.cx * size.cy * 4) as usize).to_vec();
        d.chunks_exact_mut(4).for_each(|p| p[3] = 255);
        Img { w: size.cx as u32, h: size.cy as u32, d }
    });
    ReleaseDC(None, screen);

    let free = || {
        let _ = DeleteDC(dc);
        let _ = DeleteObject(bmp);
    };
    let Ok(hwnd) = CreateWindowExW(WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST, CLASS, w!("Spotlight"), WS_POPUP, pos.x, pos.y, size.cx, size.cy, None, None, crate::hinst(), None) else {
        return free();
    };
    let (pw, ph) = (size.cx as u32, size.cy as u32);
    let old = IDLE.with(|i| i.borrow_mut().take()).filter(|g| g.resize(pw, ph, s).is_ok());
    let Some(gfx) = old.or_else(|| Gfx::layer(sh, pw, ph, s).ok()) else {
        free();
        let _ = DestroyWindow(hwnd);
        return;
    };
    let dark = match CFG.with(|c| c.borrow().theme) {
        1 => false,
        2 => true,
        _ => ops::system_dark(),
    };
    let t = Instant::now();
    SPOT.with(|x| {
        *x.borrow_mut() = Some(Spot {
            hwnd,
            gfx,
            pos,
            size,
            dc,
            bmp,
            bits: bits as *mut u8,
            shot,
            blurred: false,
            dark,
            ed: Ed::default(),
            files: vec![],
            rows: vec![],
            sel: 0,
            moved: false,
            sel_y: None,
            h: BAR,
            gen: 0,
            pending: false,
            enter: false,
            born: t,
            closing: None,
            last: t,
            blink: t,
            mouse: pt,
            drag: false,
        })
    });
    frame();
    let _ = ShowWindow(hwnd, SW_SHOW);
    let _ = SetForegroundWindow(hwnd);
    let _ = SetFocus(hwnd);
}

/// Dessine une image et programme la suivante.
fn frame() {
    let Some((h, res, end)) = on(|s| {
        let r = s.render();
        (s.hwnd, r, s.closing.is_some_and(|t| t.elapsed().as_millis() >= 110))
    }) else {
        return;
    };
    match res {
        Err(_) => {
            crate::rebuild_all();
        }
        Ok(_) if end => destroy(),
        Ok(busy) => unsafe {
            SetTimer(h, 1, if busy { 10 } else { 265 }, None);
        },
    }
}
/// Une icône ou l'index est prêt.
pub fn redraw() {
    frame()
}
pub fn tick() {
    if on(|s| s.query(false)).is_some() {
        frame()
    }
}
pub fn found(gen: u64, items: Vec<Entry>) {
    let go = on(|s| {
        if gen != s.gen {
            return false;
        }
        s.files = items;
        s.pending = false;
        s.build();
        std::mem::take(&mut s.enter)
    });
    match go {
        Some(true) => run(false),
        Some(false) => frame(),
        None => {}
    }
}
/// Ouvre la ligne choisie (ou cherche directement sur Brave).
fn run(brave: bool) {
    let Some(Some((row, q))) = on(|s| {
        let q = s.ed.text().trim().to_string();
        if q.is_empty() || s.closing.is_some() {
            return None;
        }
        // Entrée tapée avant l'arrivée des fichiers : on attend de savoir s'il y en a.
        if !brave && s.pending && !s.moved && matches!(s.rows.first(), Some(Row::Web)) {
            s.enter = true;
            return None;
        }
        Some((if brave { Row::Web } else { s.rows.get(s.sel)?.clone() }, q))
    }) else {
        return;
    };
    match row {
        Row::Web => web(&q),
        Row::File(e) if e.is_dir => {
            destroy();
            crate::open_window(Loc::Dir(e.path()), None);
            return;
        }
        Row::App(e) | Row::File(e) => ops::open(e.path(), None, None, None),
    }
    close();
}

impl Spot {
    /// `typed` : la recherche a changé (sinon seul l'index a changé).
    fn query(&mut self, typed: bool) {
        let q = fold(self.ed.text().trim());
        if typed {
            self.sel = 0;
            self.moved = false;
            self.enter = false;
            // Les résultats précédents encore valables restent affichés en attendant les nouveaux.
            self.files.retain(|e| !q.is_empty() && score(&fold(&e.name), &q).is_some());
        }
        self.gen = GEN.fetch_add(1, SeqCst) + 1;
        self.pending = !q.is_empty();
        if self.pending {
            ask(self.gen, q);
        }
        self.build();
    }
    fn build(&mut self) {
        let old = self.rows.get(self.sel).map(|r| r.id());
        let q = fold(self.ed.text().trim());
        self.rows.clear();
        if q.is_empty() {
            self.files.clear();
            self.sel = 0;
            return;
        }
        let apps = APPS.lock().unwrap().as_ref().map(|a| a.1.clone()).unwrap_or_default();
        let mut v: Vec<(i32, &Entry)> = apps
            .iter()
            .filter_map(|(e, k)| {
                let bad = ["uninstall", "desinstall"].iter().any(|b| k.contains(b));
                Some((score(k, &q)? - if bad { 400 } else { 0 }, e))
            })
            .collect();
        v.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
        v.truncate(if self.files.is_empty() { ROWS } else { 4.max(ROWS.saturating_sub(self.files.len())) });
        let names: HashSet<String> = v.iter().map(|a| a.1.name.to_lowercase()).collect();
        self.rows.extend(v.into_iter().map(|a| Row::App(a.1.clone())));
        // Un raccourci du Bureau vers une application déjà listée ferait doublon.
        let f = self.files.iter().filter(|e| e.ext != "lnk" || !names.contains(&e.name[..e.name.len() - 4].to_lowercase()));
        let n = ROWS - self.rows.len();
        self.rows.extend(f.take(n).cloned().map(Row::File).collect::<Vec<_>>());
        self.rows.push(Row::Web);
        self.sel = match old {
            Some(o) if self.moved => self.rows.iter().position(|r| r.id() == o).unwrap_or(0),
            _ => 0,
        };
    }
    /// Position verticale de chaque ligne, titres des groupes et hauteur totale.
    fn places(&self) -> (Vec<f32>, Vec<(f32, &'static str)>, f32) {
        let (mut ys, mut heads, mut y, mut g) = (vec![], vec![], BAR, 0);
        for r in &self.rows {
            let k = match r {
                Row::App(_) => 1,
                Row::File(_) => 2,
                Row::Web => 3,
            };
            if k != g {
                g = k;
                if k == 3 {
                    y += if self.rows.len() > 1 { 9.0 } else { 6.0 };
                } else {
                    heads.push((y, if k == 1 { "Applications" } else { "Fichiers et dossiers" }));
                    y += HEAD;
                }
            }
            ys.push(y);
            y += ROW;
        }
        (ys, heads, if self.rows.is_empty() { BAR } else { y + 10.0 })
    }
    fn at(&self, x: f32, y: f32) -> Option<usize> {
        let (x, y) = (x - M, y - M);
        self.places().0.iter().position(|t| (8.0..W - 8.0).contains(&x) && y >= *t && y < t + ROW)
    }

    fn render(&mut self) -> Result<bool> {
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f32().clamp(0.001, 0.03);
        self.last = now;
        let mut busy = false;
        let p = pal(self.dark);
        let g = &self.gfx;
        let (ys, heads, full) = self.places();
        let mut near = |c: f32, to: f32, k: f32| {
            let v = c + (to - c) * (1.0 - (-dt * k).exp());
            if (v - to).abs() < 0.3 {
                to
            } else {
                busy = true;
                v
            }
        };
        self.h = near(self.h, full, 26.0);
        let sel_y = ys.get(self.sel).map(|t| self.sel_y.map_or(*t, |c| near(c, *t, 40.0)));
        self.sel_y = sel_y;

        // Ouverture : la barre grandit très légèrement en apparaissant.
        let t = (self.born.elapsed().as_secs_f32() / 0.16).min(1.0);
        let e = 1.0 - (1.0 - t).powi(3);
        let out = self.closing.map(|t| (t.elapsed().as_secs_f32() / 0.11).min(1.0)).unwrap_or(0.0);
        busy |= t < 1.0 || self.closing.is_some();

        g.begin();
        if !self.blurred {
            self.blurred = true;
            g.target(Tgt::Content);
            g.clear(p.bg);
            if let Some(b) = self.shot.take().and_then(|i| g.bitmap(i.w, i.h, &i.d)) {
                g.image(&b, r(0.0, 0.0, W + 2.0 * M, FULL + 2.0 * M), 1.0);
            }
            g.blur(Tgt::Content, 0, Tgt::Back);
        }
        g.target(Tgt::Back);
        g.clear(rgba(0, 0.0));
        g.zoom(M + W / 2.0, M + BAR / 2.0, 0.955 + 0.045 * e - 0.02 * out);
        let q = r(M, M, W, self.h);
        let rad = 26.0;
        g.shadow(q, rad, 26.0, 14.0, if self.dark { 0.55 } else { 0.34 });
        g.glass(q, rad, 0, p.menu, 1.0);

        // Champ de saisie.
        g.icon(Ic::Search, M + 21.0, M + BAR / 2.0 - 11.5, 23.0, p.sub, 2.1);
        let first = BUILDING.load(SeqCst) && INDEX.read().unwrap().iter().all(|s| s.hot);
        let right = if first && !self.ed.t.is_empty() { 110.0 } else { 0.0 };
        let f = r(M + 58.0, M + 8.0, W - 82.0 - right, BAR - 16.0);
        if self.ed.t.is_empty() {
            g.text("Rechercher un fichier, une app ou sur Brave", F::Reg, 21.0, f, Al::L, p.faint);
        }
        if right > 0.0 {
            g.text("Indexation…", F::Reg, 12.0, r(M + W - 124.0, M, 100.0, BAR), Al::R, p.faint);
        }
        let on = self.blink.elapsed().as_millis() % 1060 < 530;
        self.ed.draw(g, F::Reg, 21.0, f, p.text, p.accent.fade(0.35), p.accent, on);

        // Résultats.
        if self.h > BAR + 1.0 {
            g.clip(r(q.x, q.y + BAR, q.w, self.h - BAR - 1.0));
            g.rect(r(M + 18.0, M + BAR - 0.5, W - 36.0, 1.0), p.line);
            for (y, s) in &heads {
                g.text(s, F::Semi, 11.0, r(M + 22.0, M + y + 5.0, 300.0, HEAD - 5.0), Al::L, p.sub);
            }
            if let Some(y) = sel_y {
                g.rrect(r(M + 9.0, M + y, W - 18.0, ROW), 11.0, p.accent);
            }
            let text = self.ed.text();
            for (i, row) in self.rows.iter().enumerate() {
                let y = M + ys[i];
                let lit = i == self.sel;
                let (c, c2) = if lit { (rgb(0xFFFFFF), rgba(0xFFFFFF, 0.8)) } else { (p.text, p.sub) };
                let ico = r(M + 20.0, y + 8.0, 30.0, 30.0);
                let tx = M + 62.0;
                match row {
                    Row::App(e) => {
                        picture(g, e, ico, &mut busy);
                        g.text(&e.name, F::Med, 14.0, r(tx, y, W - 90.0, ROW), Al::L, c);
                    }
                    Row::File(e) => {
                        picture(g, e, ico, &mut busy);
                        let show = CFG.with(|c| c.borrow().ext);
                        g.text(&e.label(show), F::Med, 14.0, r(tx, y + 5.0, W - 90.0, 19.0), Al::L, c);
                        g.text(&e.dir, F::Reg, 11.5, r(tx, y + 24.0, W - 90.0, 16.0), Al::L, c2);
                    }
                    Row::Web => {
                        if i > 0 {
                            g.rect(r(M + 18.0, y - 5.0, W - 36.0, 1.0), p.line);
                        }
                        let b = BRAVE.lock().unwrap().clone().and_then(|b| thumb(g, &b, 30.0, true, false, &mut busy));
                        match b {
                            Some((b, a)) => g.image(&b, ico.inset(1.0), a),
                            None => g.icon(Ic::Search, ico.x + 5.0, ico.y + 5.0, 20.0, if lit { c } else { p.accent }, 2.0),
                        }
                        g.text(&format!("Rechercher « {} » sur Brave", text.trim()), F::Med, 14.0, r(tx, y, W - 190.0, ROW), Al::L, c);
                        g.text("Ctrl Entrée", F::Reg, 12.0, r(M + W - 126.0, y, 100.0, ROW), Al::R, c2);
                    }
                }
            }
            g.unclip();
        }
        g.stroke(q, rad, if self.dark { rgba(0xFFFFFF, 0.16) } else { rgba(0, 0.12) }, 0.0);

        let (w, h) = (self.size.cx as usize * 4, self.size.cy as usize);
        let bits = self.bits;
        g.read(|src, pitch| unsafe {
            for y in 0..h {
                std::ptr::copy_nonoverlapping(src.add(y * pitch), bits.add(y * w), w);
            }
        })?;
        unsafe {
            let bl = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: (255.0 * e * (1.0 - out)) as u8, AlphaFormat: AC_SRC_ALPHA as u8 };
            UpdateLayeredWindow(self.hwnd, None, Some(&self.pos), Some(&self.size), self.dc, Some(&POINT::default()), COLORREF(0), Some(&bl), ULW_ALPHA)?;
        }
        Ok(busy)
    }
}
fn picture(g: &Gfx, e: &Entry, q: R, busy: &mut bool) {
    let icon = matches!(e.kind, Kind::Exe | Kind::Link | Kind::App);
    let th = if icon || matches!(e.kind, Kind::Image | Kind::Video | Kind::Pdf) { thumb(g, &e.path(), q.w, icon, e.kind == Kind::Image, busy) } else { None };
    let a = th.as_ref().map_or(0.0, |t| t.1);
    if a < 1.0 {
        if let Some(b) = art(g, e, q.w) {
            g.image(&b, q, 1.0 - a);
        }
    }
    if let Some((b, a)) = th {
        let k = q.w / b.w.max(b.h);
        let i = r(q.cx() - b.w * k / 2.0, q.cy() - b.h * k / 2.0, b.w * k, b.h * k);
        if icon {
            g.image(&b, i, a)
        } else {
            g.image_round(&b, i, 4.0, a)
        }
    }
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let zero = LRESULT(0);
    let key = |v: VIRTUAL_KEY| GetKeyState(v.0 as i32) < 0;
    let pt = || {
        let k = on(|s| s.gfx.scale.get()).unwrap_or(1.0);
        ((l.0 & 0xFFFF) as i16 as f32 / k, ((l.0 >> 16) & 0xFFFF) as i16 as f32 / k)
    };
    let cursor = || {
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        p
    };
    match m {
        WM_TIMER => {
            // Windows refuse parfois le premier plan au premier essai.
            if GetForegroundWindow() != h && on(|s| s.closing.is_none() && s.born.elapsed().as_millis() < 400) == Some(true) {
                let _ = SetForegroundWindow(h);
            }
            frame();
            zero
        }
        WM_ACTIVATE => {
            if w.0 & 0xFFFF == WA_INACTIVE as usize {
                close();
            }
            zero
        }
        WM_KEYDOWN => {
            let vk = VIRTUAL_KEY(w.0 as u16);
            let ctrl = key(VK_CONTROL) && !key(VK_MENU);
            match vk {
                VK_ESCAPE => close(),
                VK_K if ctrl => close(),
                VK_RETURN => run(ctrl),
                VK_UP | VK_DOWN | VK_TAB => {
                    let up = vk == VK_UP || (vk == VK_TAB && key(VK_SHIFT));
                    on(|s| {
                        let n = s.rows.len();
                        if n > 0 {
                            s.sel = (s.sel + if up { n - 1 } else { 1 }) % n;
                            s.moved = true;
                            s.enter = false;
                        }
                    });
                    frame();
                }
                _ => {
                    // Le presse-papiers peut envoyer des messages : la barre est rangée pendant ce temps.
                    let Some(mut ed) = on(|s| std::mem::take(&mut s.ed)) else { return zero };
                    let k = ed.key(vk.0, ctrl, key(VK_SHIFT), h);
                    on(|s| {
                        s.ed = ed;
                        s.blink = Instant::now();
                        if k == Ek::Changed {
                            s.query(true)
                        }
                    });
                    if k != Ek::Ignored {
                        frame()
                    }
                }
            }
            zero
        }
        WM_CHAR => {
            if w.0 >= 32 && w.0 != 127 {
                on(|s| {
                    s.ed.insert(&[w.0 as u16]);
                    s.blink = Instant::now();
                    s.query(true)
                });
                frame();
            }
            zero
        }
        WM_MOUSEMOVE => {
            let (x, y) = pt();
            let c = cursor();
            let ch = on(|s| {
                if s.drag {
                    let mut ed = std::mem::take(&mut s.ed);
                    ed.click(&s.gfx, F::Reg, 21.0, x - M - 58.0, true);
                    s.ed = ed;
                    return true;
                }
                // Une ligne apparue sous une souris immobile n'est pas un choix.
                if (c.x, c.y) == (s.mouse.x, s.mouse.y) {
                    return false;
                }
                s.mouse = c;
                match s.at(x, y) {
                    Some(i) if i != s.sel => {
                        s.sel = i;
                        s.moved = true;
                        true
                    }
                    _ => false,
                }
            });
            if ch == Some(true) {
                frame()
            }
            zero
        }
        WM_LBUTTONDOWN => {
            let (x, y) = pt();
            let inside = on(|s| r(M, M, W, s.h).has(x, y)) == Some(true);
            if !inside {
                close(); // clic dans l'ombre
            } else if y < M + BAR {
                SetCapture(h);
                on(|s| {
                    let mut ed = std::mem::take(&mut s.ed);
                    ed.click(&s.gfx, F::Reg, 21.0, x - M - 58.0, key(VK_SHIFT));
                    s.ed = ed;
                    s.drag = true;
                    s.blink = Instant::now();
                });
                frame();
            }
            zero
        }
        WM_LBUTTONUP => {
            let (x, y) = pt();
            if on(|s| std::mem::take(&mut s.drag)) == Some(true) {
                let _ = ReleaseCapture();
            } else if on(|s| s.at(x, y).map(|i| {
                s.sel = i;
                s.moved = true;
            })) == Some(Some(())) {
                run(false)
            }
            zero
        }
        WM_SETCURSOR => {
            let c = cursor();
            let text = on(|s| (0.0..BAR).contains(&((c.y - s.pos.y) as f32 / s.gfx.scale.get() - M))) == Some(true);
            SetCursor(LoadCursorW(None, if text { IDC_IBEAM } else { IDC_ARROW }).unwrap_or_default());
            LRESULT(1)
        }
        WM_CLOSE => {
            close();
            zero
        }
        _ => DefWindowProcW(h, m, w, l),
    }
}
