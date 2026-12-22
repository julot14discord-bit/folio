#![windows_subsystem = "windows"]
//! Folio : explorateur de fichiers fluide pour Windows.
mod app;
mod art;
mod bus;
mod config;
mod draw;
mod drop;
mod edit;
mod fs;
mod gfx;
mod icons;
mod install;
mod maj;
mod media;
mod ops;
mod spot;

use app::*;
use bus::*;
use fs::Loc;
use gfx::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::time::Instant;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::System::Ole::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Controls::{MARGINS, WM_MOUSELEAVE};
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

type WinRc = Rc<RefCell<Win>>;
thread_local! {
    static WINS: RefCell<HashMap<isize, WinRc>> = Default::default();
    static SHARED: RefCell<Option<Rc<Shared>>> = const { RefCell::new(None) };
    static RX: RefCell<Option<Receiver<Msg>>> = const { RefCell::new(None) };
    static T0: Cell<Option<Instant>> = const { Cell::new(None) };
}
static RESIDENT: AtomicBool = AtomicBool::new(false);
static WINE: AtomicBool = AtomicBool::new(false);
const WM_LATE: u32 = WM_APP + 2;
const CLASS: PCWSTR = w!("FolioWindow");
const HOST: PCWSTR = w!("FolioHost");

pub fn set_resident(on: bool) {
    RESIDENT.store(on, Ordering::Relaxed);
}
fn hinst() -> HINSTANCE {
    unsafe { GetModuleHandleW(None).map(|h| h.into()).unwrap_or_default() }
}
fn chrono(s: &str) {
    if let (Some(f), Some(t)) = (std::env::var_os("FOLIO_CHRONO"), T0.get()) {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(f) {
            let _ = writeln!(f, "{:7.1} ms  {s}", t.elapsed().as_secs_f64() * 1000.0);
        }
    }
}

fn main() {
    T0.set(Some(Instant::now()));
    std::panic::set_hook(Box::new(|i| {
        let d = std::env::temp_dir().join("folio-erreur.txt");
        let _ = std::fs::write(d, format!("Folio {}\n{i}\n", env!("CARGO_PKG_VERSION")));
    }));
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |f: &str| args.iter().any(|a| a == f);
    unsafe {
        let _ = OleInitialize(None);
        if flag("--desinstaller") {
            let ok = MessageBoxW(None, w!("Désinstaller Folio et rétablir l’Explorateur Windows ?"), w!("Folio"), MB_OKCANCEL | MB_ICONQUESTION);
            if ok == IDOK {
                if let Ok(h) = FindWindowExW(HWND_MESSAGE, None, HOST, None) {
                    SendMessageW(h, WM_CLOSE, WPARAM(1), LPARAM(0));
                }
                install::uninstall();
            }
            return;
        }
        let path = args.iter().find(|a| !a.starts_with("--")).cloned();
        let quiet = flag("--veille");

        // Relancé par une mise à jour : on attend que l'ancienne version ait rendu la place.
        let maj = args.iter().find_map(|a| a.strip_prefix("--apres-maj=")).and_then(|p| p.parse::<u32>().ok());
        if let Some(pid) = maj {
            if let Ok(p) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
                WaitForSingleObject(p, 10000);
                let _ = CloseHandle(p);
            }
            maj::clean();
        }

        // Une seule instance : la suivante transmet son dossier et s'arrête aussitôt.
        let _mx = CreateMutexW(None, true, w!("Local\\Folio.Instance"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            for _ in 0..40 {
                if let Ok(h) = FindWindowExW(HWND_MESSAGE, None, HOST, None) {
                    if quiet {
                        return;
                    }
                    let mut pid = 0;
                    GetWindowThreadProcessId(h, Some(&mut pid));
                    let _ = AllowSetForegroundWindow(pid);
                    let d: Vec<u16> = path.clone().unwrap_or_default().encode_utf16().collect();
                    let c = COPYDATASTRUCT { dwData: 1, cbData: (d.len() * 2) as u32, lpData: d.as_ptr() as _ };
                    let mut r = 0usize;
                    if SendMessageTimeoutW(h, WM_COPYDATA, WPARAM(0), LPARAM(&c as *const _ as _), SMTO_ABORTIFHUNG, 4000, Some(&mut r)).0 != 0 {
                        return;
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }

        // Le périphérique graphique est créé pendant que le reste se prépare.
        let dev = std::thread::spawn(create_device);
        RX.with(|r| *r.borrow_mut() = Some(bus::init()));
        let ntdll = GetModuleHandleW(w!("ntdll.dll")).unwrap_or_default();
        WINE.store(GetProcAddress(ntdll, s!("wine_get_version")).is_some(), Ordering::Relaxed);

        let icon = LoadIconW(hinst(), PCWSTR(1 as _)).unwrap_or_default();
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst(),
            hIcon: icon,
            lpszClassName: CLASS,
            ..Default::default()
        });
        RegisterClassExW(&WNDCLASSEXW { cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(hostproc), hInstance: hinst(), lpszClassName: HOST, ..Default::default() });
        let host = CreateWindowExW(WINDOW_EX_STYLE(0), HOST, None, WINDOW_STYLE(0), 0, 0, 0, 0, HWND_MESSAGE, None, hinst(), None).expect("host");
        bus::set_host(host);
        RESIDENT.store(quiet || install::active(), Ordering::Relaxed);
        chrono("classes et réglages");

        media::start_workers();
        refresh_drives();
        media::load_wallpaper();
        let first = if quiet {
            None
        } else {
            Some(match path {
                Some(p) => start_loc(&p),
                None => (home(), None),
            })
        };
        match dev.join().ok().and_then(|d| d.ok()).and_then(|d| Shared::new(d).ok()) {
            Some(s) => SHARED.with(|x| *x.borrow_mut() = Some(s)),
            None => {
                MessageBoxW(None, w!("Folio n’a pas pu initialiser l’affichage (Direct2D). Mettez à jour votre pilote graphique."), w!("Folio"), MB_ICONERROR);
                return;
            }
        }
        chrono("carte graphique prête");
        if let Some((l, sel)) = first {
            if let Some(h) = open_window(l, sel) {
                let ask = !CFG.with(|c| c.borrow().asked) && !install::active();
                if ask && !flag("--sans-accueil") {
                    with(h, |w| w.welcome());
                }
                if maj.is_some() {
                    with(h, |w| w.say(format!("Folio {} est installé", env!("CARGO_PKG_VERSION"))));
                }
            }
        }
        maj::start();
        hotkey(CFG.with(|c| c.borrow().spot));
        spot::warm();
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        CFG.with(|c| c.borrow().save());
        // Sortie directe : les fils de travail n'ont rien à terminer proprement.
        ExitProcess(0);
    }
}

/// Réserve ou libère Ctrl K pour tout Windows.
pub fn hotkey(on: bool) -> bool {
    unsafe {
        let _ = UnregisterHotKey(host(), 1);
        !on || RegisterHotKey(host(), 1, MOD_CONTROL | MOD_NOREPEAT, VK_K.0 as u32).is_ok()
    }
}

fn home() -> Loc {
    fs::known(&windows::Win32::UI::Shell::FOLDERID_Profile).map(Loc::Dir).unwrap_or(Loc::Computer)
}
/// Emplacement à ouvrir pour un argument : dossier, ou fichier à sélectionner.
fn start_loc(p: &str) -> (Loc, Option<String>) {
    match Loc::parse(p) {
        Loc::Dir(d) if fs::is_dir(&d) => (Loc::Dir(d), None),
        Loc::Dir(d) if !d.is_empty() && fs::exists(&d) => match fs::parent(&d) {
            Some(x) => (Loc::Dir(x), Some(d)),
            None => (home(), None),
        },
        Loc::Dir(_) => (home(), None),
        l => (l, None),
    }
}

pub fn refresh_drives() {
    spawn(|| post(Msg::Drives(fs::drives())));
}

fn with<T>(h: HWND, f: impl FnOnce(&mut Win) -> T) -> Option<T> {
    let w = WINS.with(|w| w.borrow().get(&(h.0 as isize)).cloned())?;
    let mut b = w.try_borrow_mut().ok()?;
    Some(f(&mut b))
}
fn all() -> Vec<HWND> {
    WINS.with(|w| w.borrow().keys().map(|k| HWND(*k as _)).collect())
}
pub fn theme_changed() {
    for h in all() {
        with(h, |w| {
            w.apply_theme();
            w.redraw()
        });
    }
}

pub fn set_dark(h: HWND, dark: bool) {
    unsafe {
        let v = BOOL(dark as i32);
        let _ = DwmSetWindowAttribute(h, DWMWA_USE_IMMERSIVE_DARK_MODE, &v as *const _ as _, 4);
    }
}
/// Position de la fenêtre dans son écran, et taille de l'écran (en unités logiques).
pub fn win_origin(h: HWND, s: f32) -> ((f32, f32), (f32, f32)) {
    unsafe {
        let mut p = POINT::default();
        let _ = ClientToScreen(h, &mut p);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi);
        let m = mi.rcMonitor;
        (((p.x - m.left) as f32 / s, (p.y - m.top) as f32 / s), ((m.right - m.left).max(1) as f32 / s, (m.bottom - m.top).max(1) as f32 / s))
    }
}
pub fn toggle_max(h: HWND) {
    unsafe {
        let _ = PostMessageW(h, WM_SYSCOMMAND, WPARAM(if IsZoomed(h).as_bool() { SC_RESTORE } else { SC_MAXIMIZE } as usize), LPARAM(0));
    }
}

fn open_window(loc: Loc, sel: Option<String>) -> Option<HWND> {
    unsafe {
        let shared = SHARED.with(|s| s.borrow().clone())?;
        let c = CFG.with(|c| c.borrow().win);
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let (mut dx, mut dy) = (96, 96);
        let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        let s = dx as f32 / 96.0;
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let wa = mi.rcWork;
        let (ww, wh) = (wa.right - wa.left, wa.bottom - wa.top);
        let n = WINS.with(|w| w.borrow().len()) as i32;
        let saved = RECT { left: c.0, top: c.1, right: c.0 + c.2, bottom: c.1 + c.3 };
        let visible = c.2 > 200 && !MonitorFromRect(&saved, MONITOR_DEFAULTTONULL).is_invalid();
        let (mut x, mut y, mut w, mut h) = if visible {
            (c.0, c.1, c.2, c.3)
        } else {
            let (w, h) = (((1120.0 * s) as i32).min(ww - 40), ((720.0 * s) as i32).min(wh - 40));
            (wa.left + (ww - w) / 2, wa.top + (wh - h) / 2, w, h)
        };
        if n > 0 {
            x += (28.0 * s) as i32 * n;
            y += (28.0 * s) as i32 * n;
        }
        w = w.max(300);
        h = h.max(200);
        let hwnd = CreateWindowExW(WINDOW_EX_STYLE(0), CLASS, w!("Folio"), WS_OVERLAPPEDWINDOW, x, y, w, h, None, None, hinst(), None).ok()?;
        chrono("HWND");
        let s = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
        let round = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &round as *const _ as _, 4);
        let _ = DwmExtendFrameIntoClientArea(hwnd, &MARGINS { cxLeftWidth: 0, cxRightWidth: 0, cyTopHeight: 1, cyBottomHeight: 0 });
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        let (pw, ph) = (rc.right.max(1) as u32, rc.bottom.max(1) as u32);
        let mut win = Win::new(hwnd, s, pw as f32 / s, ph as f32 / s);
        chrono("état initial");
        win.gfx = Gfx::new(shared, hwnd, pw, ph, s).ok();
        chrono("surfaces");
        upload_wall(&win);
        win.tabs = vec![win.make_tab(loc)];
        if let Some(p) = sel {
            win.tabs[0].panes[0].want = vec![p];
        }
        win.sync_title();
        chrono("onglet");
        WINS.with(|m| m.borrow_mut().insert(hwnd.0 as isize, Rc::new(RefCell::new(win))));
        let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        chrono("fenêtre créée");
        // Laisse quelques millisecondes à la lecture du dossier : la première image est déjà complète.
        let t = Instant::now();
        while t.elapsed().as_millis() < 45 {
            drain();
            if with(hwnd, |w| !w.tabs[0].panes[0].loading).unwrap_or(true) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        chrono("dossier lu");
        paint(hwnd);
        chrono("première image");
        let _ = ShowWindow(hwnd, if c.4 && n == 0 { SW_SHOWMAXIMIZED } else { SW_SHOW });
        let _ = SetForegroundWindow(hwnd);
        chrono("fenêtre affichée");
        // Tout ce qui n'est pas nécessaire à la première image vient après.
        let _ = PostMessageW(hwnd, WM_LATE, WPARAM(0), LPARAM(0));
        Some(hwnd)
    }
}

fn upload_wall(w: &Win) {
    CACHE.with(|c| {
        if let (Some(i), Some(g)) = (&c.borrow().wall, &w.gfx) {
            g.set_wallpaper(i.w, i.h, &i.d)
        }
    })
}

/// Après une perte du périphérique (pilote mis à jour, veille...), tout est reconstruit.
fn rebuild_all() {
    spot::reset();
    for h in all() {
        with(h, |w| w.gfx = None);
    }
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        c.thumbs.clear();
        c.arts.clear();
        c.pv.clear();
    });
    SHARED.with(|s| *s.borrow_mut() = None);
    let Some(sh) = create_device().ok().and_then(|d| Shared::new(d).ok()) else { return };
    SHARED.with(|s| *s.borrow_mut() = Some(sh.clone()));
    for h in all() {
        with(h, |w| {
            w.gfx = Gfx::new(sh.clone(), h, (w.w * w.scale).round() as u32, (w.h * w.scale).round() as u32, w.scale).ok();
            upload_wall(w);
            w.redraw();
        });
    }
}
fn paint(h: HWND) {
    if let Some(Err(_)) = with(h, |w| w.render()) {
        rebuild_all();
    }
}

fn drain() {
    loop {
        let Some(m) = RX.with(|r| r.borrow().as_ref().and_then(|r| r.try_recv().ok())) else { return };
        let to = |id: isize, m: Msg| {
            let h = HWND(id as _);
            with(h, |w| w.on_msg(m));
            flush(h);
        };
        let redraw = || all().into_iter().for_each(|h| unsafe {
            let _ = InvalidateRect(h, None, false);
        });
        match m {
            Msg::Thumb { path, px, img } => {
                CACHE.with(|c| c.borrow_mut().thumbs.insert((path, px), img.map(Thumb::Raw).unwrap_or(Thumb::None)));
                redraw();
                spot::redraw()
            }
            Msg::Preview { path, data } => {
                let v = match data {
                    Preview::Image(i, w, h) => Pv::Raw(i, w, h),
                    Preview::Text(t) => Pv::Text(t.into()),
                    Preview::None => Pv::None,
                };
                CACHE.with(|c| c.borrow_mut().pv.insert(path, v));
                redraw()
            }
            Msg::Wall(i) => {
                CACHE.with(|c| c.borrow_mut().wall = Some(i));
                for h in all() {
                    with(h, |w| upload_wall(w));
                }
                redraw()
            }
            Msg::Drives(d) => {
                CACHE.with(|c| c.borrow_mut().drives = d);
                for h in all() {
                    with(h, |w| {
                        w.build_side();
                        for i in 0..w.tabs.len() {
                            for j in 0..w.tabs[i].panes.len() {
                                if w.tabs[i].panes[j].loc == Loc::Computer && !w.tabs[i].panes[j].loading {
                                    w.reload(i, j)
                                }
                            }
                        }
                    });
                }
                redraw()
            }
            Msg::OpDone { win: 0, select, undo, err, rename, undone } => {
                if let Some(h) = all().first() {
                    to(h.0 as isize, Msg::OpDone { win: 0, select, undo, err, rename, undone })
                } else if let Some(e) = err {
                    // Ouvert depuis Spotlight, sans fenêtre pour l'afficher.
                    spawn(move || unsafe {
                        MessageBoxW(None, &HSTRING::from(e), w!("Folio"), MB_ICONWARNING | MB_SETFOREGROUND);
                    });
                }
            }
            Msg::Spot => {
                if let Some(s) = SHARED.with(|s| s.borrow().clone()) {
                    spot::toggle(s)
                }
            }
            Msg::SpotTick => spot::tick(),
            Msg::SpotFiles { gen, items } => spot::found(gen, items),
            Msg::MajTick => redraw(),
            Msg::MajSay(s) => {
                for h in all() {
                    with(h, |w| w.say(s.clone()));
                }
            }
            Msg::MajErr(e) => {
                redraw();
                if let Some(h) = front() {
                    with(h, |w| w.message("Mise à jour impossible", &e));
                }
            }
            Msg::MajOk(exe) => restart(exe),
            Msg::Listed { win, .. } | Msg::Kids { win, .. } | Msg::Found { win, .. } | Msg::Changed { win, .. } | Msg::OpDone { win, .. } | Msg::Space { win, .. } => to(win, m),
        }
    }
}

fn front() -> Option<HWND> {
    let v = all();
    let f = unsafe { GetForegroundWindow() };
    v.iter().find(|h| **h == f).or(v.first()).copied()
}
/// Lance la version qui vient d'être mise en place, dans le même dossier, et s'arrête.
fn restart(exe: std::path::PathBuf) {
    if ops::BUSY.load(Ordering::SeqCst) > 0 {
        // Une copie a démarré entre-temps : la nouvelle version servira au prochain lancement.
        if let Some(h) = front() {
            with(h, |w| w.message("Mise à jour prête", "Une opération est en cours. Fermez Folio quand elle sera finie : la nouvelle version s’ouvrira au prochain lancement."));
        }
        return;
    }
    let dir = front().and_then(|h| with(h, |w| w.tab().loc().dir().map(|d| d.to_string()))).flatten();
    CFG.with(|c| c.borrow().save());
    let mut c = std::process::Command::new(exe);
    c.arg(format!("--apres-maj={}", std::process::id()));
    if let Some(d) = dir {
        c.arg(d);
    } else if front().is_none() {
        c.arg("--veille");
    }
    if let Ok(p) = c.spawn() {
        unsafe {
            let _ = AllowSetForegroundWindow(p.id());
            ExitProcess(0);
        }
    }
}

/// Exécute les actions différées, sans emprunt de la fenêtre en cours.
fn flush(h: HWND) {
    loop {
        let Some(v) = with(h, |w| std::mem::take(&mut w.later)) else { return };
        if v.is_empty() {
            break;
        }
        for l in v {
            match l {
                Later::Close => unsafe {
                    let _ = PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0));
                },
                Later::Window(l) => {
                    open_window(l.unwrap_or_else(home), None);
                }
                Later::Drag(p) => {
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    ops::drag(h, &p);
                    with(h, |w| {
                        w.drop = None;
                        w.down = None;
                        w.redraw()
                    });
                }
                Later::Native { paths, bg } => {
                    let mut p = POINT::default();
                    unsafe {
                        let _ = GetCursorPos(&mut p);
                    }
                    let r = ops::native_menu(h, &paths, bg.as_deref(), p.x, p.y);
                    if r.as_deref() == Some("rename") {
                        with(h, |w| w.act(Act::Rename));
                    }
                }
            }
        }
    }
    // Clignotement du curseur de texte, seulement pendant la saisie.
    unsafe {
        if with(h, |w| w.typing()).unwrap_or(false) {
            SetTimer(h, 1, 265, None);
        } else {
            let _ = KillTimer(h, 1);
        }
    }
}

unsafe extern "system" fn hostproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_BUS => {
            drain();
            LRESULT(0)
        }
        WM_HOTKEY => {
            post(Msg::Spot);
            LRESULT(0)
        }
        WM_COPYDATA => {
            let c = &*(l.0 as *const COPYDATASTRUCT);
            let s = if c.cbData >= 2 { String::from_utf16_lossy(std::slice::from_raw_parts(c.lpData as *const u16, c.cbData as usize / 2)) } else { String::new() };
            T0.set(Some(Instant::now()));
            let (loc, sel) = if s.is_empty() { (home(), None) } else { start_loc(&s) };
            open_window(loc, sel);
            LRESULT(1)
        }
        WM_CLOSE => {
            if w.0 == 1 {
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(h, m, w, l),
    }
}

fn key(v: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(v.0 as i32) < 0 }
}
fn xy(l: LPARAM) -> (i32, i32) {
    ((l.0 & 0xFFFF) as i16 as i32, ((l.0 >> 16) & 0xFFFF) as i16 as i32)
}
fn client(h: HWND, l: LPARAM) -> (f32, f32) {
    let (x, y) = xy(l);
    let mut p = POINT { x, y };
    unsafe {
        let _ = ScreenToClient(h, &mut p);
    }
    let s = with(h, |w| w.scale).unwrap_or(1.0);
    (p.x as f32 / s, p.y as f32 / s)
}

unsafe extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let r = handle(h, m, w, l);
    match r {
        Some(r) => r,
        None => DefWindowProcW(h, m, w, l),
    }
}

unsafe fn handle(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
    let zero = Some(LRESULT(0));
    let pt = || {
        let (x, y) = xy(l);
        let s = with(h, |w| w.scale).unwrap_or(1.0);
        (x as f32 / s, y as f32 / s)
    };
    match m {
        WM_NCCALCSIZE if w.0 != 0 => {
            // Toute la fenêtre est à nous, sauf les bords de redimensionnement invisibles.
            let p = &mut *(l.0 as *mut NCCALCSIZE_PARAMS);
            let top = p.rgrc[0].top;
            let zoomed = IsZoomed(h).as_bool();
            if WINE.load(Ordering::Relaxed) && !zoomed {
                return zero;
            }
            let r = DefWindowProcW(h, m, w, l);
            if r.0 != 0 {
                return Some(r);
            }
            let d = GetDpiForWindow(h);
            p.rgrc[0].top = top + if zoomed { GetSystemMetricsForDpi(SM_CXPADDEDBORDER, d) + GetSystemMetricsForDpi(SM_CYSIZEFRAME, d) } else { 0 };
            zero
        }
        WM_NCHITTEST => {
            let d = DefWindowProcW(h, m, w, l);
            if d.0 as u32 != HTCLIENT && !WINE.load(Ordering::Relaxed) {
                return Some(d);
            }
            let (x, y) = client(h, l);
            with(h, |s| {
                let e = 5.0;
                if !s.maxed {
                    let wine = WINE.load(Ordering::Relaxed);
                    let (lf, rt, bt) = (wine && x < e, wine && x >= s.w - e, wine && y >= s.h - e);
                    let c = match (y < e, bt, lf || (y < e && x < 12.0), rt || (y < e && x > s.w - 12.0)) {
                        (true, _, true, _) => HTTOPLEFT,
                        (true, _, _, true) => HTTOPRIGHT,
                        (true, ..) => HTTOP,
                        (_, true, true, _) => HTBOTTOMLEFT,
                        (_, true, _, true) => HTBOTTOMRIGHT,
                        (_, true, ..) => HTBOTTOM,
                        (_, _, true, _) => HTLEFT,
                        (_, _, _, true) => HTRIGHT,
                        _ => HTCLIENT,
                    };
                    if c != HTCLIENT {
                        return LRESULT(c as isize);
                    }
                }
                let c = match s.hit(x, y) {
                    // Affiche les dispositions d'ancrage de Windows 11 au survol du bouton vert.
                    Hit::Max if !WINE.load(Ordering::Relaxed) => HTMAXBUTTON,
                    Hit::None | Hit::SideBg if y < s.top().max(52.0) => HTCAPTION,
                    _ => HTCLIENT,
                };
                LRESULT(c as isize)
            })
        }
        WM_NCMOUSEMOVE => {
            let (x, y) = client(h, l);
            with(h, |s| s.on_move(x, y, false));
            let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE | TME_NONCLIENT, hwndTrack: h, dwHoverTime: 0 });
            None
        }
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if w.0 as u32 == HTMAXBUTTON => {
            with(h, |s| {
                s.down = Some(Down { hit: Hit::Max, x: 0.0, y: 0.0, moved: false, solo: false, grab: 0.0 });
                s.redraw()
            });
            zero
        }
        WM_NCLBUTTONUP if w.0 as u32 == HTMAXBUTTON => {
            if with(h, |s| s.down.take().is_some_and(|d| d.hit == Hit::Max)).unwrap_or(false) {
                toggle_max(h)
            }
            zero
        }
        WM_NCLBUTTONDOWN => {
            with(h, |s| {
                s.end_rename(true);
                s.search_on = false;
                if let Some(m) = &mut s.menu {
                    m.closing = true
                }
                s.redraw()
            });
            None
        }
        WM_NCMOUSELEAVE | WM_MOUSELEAVE => {
            with(h, |s| {
                s.mouse = (-1.0, -1.0);
                s.hot = Hit::None;
                s.redraw()
            });
            zero
        }
        WM_PAINT => {
            let _ = ValidateRect(h, None);
            paint(h);
            zero
        }
        WM_LATE => {
            drop::register(h);
            zero
        }
        WM_ERASEBKGND => Some(LRESULT(1)),
        WM_SIZE => {
            if w.0 as u32 == SIZE_MINIMIZED {
                return zero;
            }
            let (pw, ph) = xy(l);
            let bad = with(h, |s| {
                s.maxed = w.0 as u32 == SIZE_MAXIMIZED;
                s.w = pw as f32 / s.scale;
                s.h = ph as f32 / s.scale;
                s.last = None;
                s.gfx.as_ref().is_some_and(|g| g.resize(pw as u32, ph as u32, s.scale).is_err())
            });
            if bad == Some(true) {
                rebuild_all()
            }
            if IsWindowVisible(h).as_bool() {
                paint(h);
            }
            zero
        }
        WM_MOVE => {
            with(h, |s| s.redraw());
            None
        }
        WM_DPICHANGED => {
            with(h, |s| s.scale = (w.0 & 0xFFFF) as f32 / 96.0);
            let r = &*(l.0 as *const RECT);
            let _ = SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            zero
        }
        WM_GETMINMAXINFO => {
            let s = GetDpiForWindow(h).max(96) as f32 / 96.0;
            let i = &mut *(l.0 as *mut MINMAXINFO);
            i.ptMinTrackSize = POINT { x: (700.0 * s) as i32, y: (420.0 * s) as i32 };
            zero
        }
        WM_ACTIVATE => {
            with(h, |s| {
                s.active = w.0 & 0xFFFF != 0;
                if !s.active {
                    if let Some(m) = &mut s.menu {
                        m.closing = true
                    }
                }
                s.redraw()
            });
            None
        }
        WM_SETCURSOR if (l.0 & 0xFFFF) as u32 == HTCLIENT => {
            let c = with(h, |s| match s.hot {
                Hit::SideEdge => IDC_SIZEWE,
                Hit::Search | Hit::RenameEdit | Hit::GoEdit => IDC_IBEAM,
                _ => IDC_ARROW,
            })
            .unwrap_or(IDC_ARROW);
            SetCursor(LoadCursorW(None, c).unwrap_or_default());
            Some(LRESULT(1))
        }
        WM_MOUSEMOVE => {
            let (x, y) = pt();
            with(h, |s| s.on_move(x, y, w.0 & 1 != 0));
            let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 });
            flush(h);
            zero
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let (x, y) = pt();
            SetCapture(h);
            with(h, |s| s.on_down(x, y, key(VK_CONTROL), key(VK_SHIFT), m == WM_LBUTTONDBLCLK));
            flush(h);
            zero
        }
        WM_LBUTTONUP => {
            let (x, y) = pt();
            let _ = ReleaseCapture();
            with(h, |s| s.on_up(x, y));
            flush(h);
            zero
        }
        WM_RBUTTONUP => {
            let (x, y) = pt();
            with(h, |s| s.on_right(x, y));
            flush(h);
            zero
        }
        WM_MBUTTONUP => {
            let (x, y) = pt();
            with(h, |s| s.on_middle(x, y));
            flush(h);
            zero
        }
        WM_XBUTTONUP => {
            with(h, |s| s.act(if (w.0 >> 16) & 1 != 0 { Act::Back } else { Act::Fwd }));
            flush(h);
            Some(LRESULT(1))
        }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            let d = ((w.0 >> 16) & 0xFFFF) as i16 as f32;
            let (x, y) = client(h, l);
            with(h, |s| {
                s.mouse = (x, y);
                s.on_wheel(d, m == WM_MOUSEHWHEEL, w.0 & 8 != 0, w.0 & 4 != 0)
            });
            zero
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let vk = w.0 as u16;
            if vk == VK_APPS.0 || (vk == VK_F10.0 && key(VK_SHIFT)) {
                with(h, |s| {
                    let q = s.focus_rect;
                    if !s.tab().pane().sel.is_empty() {
                        s.item_menu(q.cx(), q.cy())
                    }
                });
                return zero;
            }
            let used = with(h, |s| s.on_key(vk, key(VK_CONTROL), key(VK_SHIFT), key(VK_MENU))).unwrap_or(false);
            flush(h);
            if used {
                zero
            } else {
                None
            }
        }
        WM_CHAR => {
            with(h, |s| s.on_char(w.0 as u16));
            flush(h);
            zero
        }
        WM_SYSCHAR => zero,
        WM_SYSCOMMAND if (w.0 & 0xFFF0) as u32 == SC_KEYMENU => zero,
        WM_TIMER => {
            with(h, |s| s.redraw());
            zero
        }
        WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR => ops::menu_msg(m, w, l),
        WM_SETTINGCHANGE => {
            theme_changed();
            if w.0 as u32 == SPI_SETDESKWALLPAPER.0 {
                media::load_wallpaper();
            }
            None
        }
        WM_DEVICECHANGE => {
            refresh_drives();
            None
        }
        WM_CLOSE => {
            let mut p = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
            let _ = GetWindowPlacement(h, &mut p);
            let mut r = RECT::default();
            let z = IsZoomed(h).as_bool();
            if z || GetWindowRect(h, &mut r).is_err() || IsIconic(h).as_bool() {
                r = p.rcNormalPosition;
            }
            CFG.with(|c| {
                c.borrow_mut().win = (r.left, r.top, r.right - r.left, r.bottom - r.top, z);
                c.borrow().save();
            });
            let _ = RevokeDragDrop(h);
            let _ = DestroyWindow(h);
            zero
        }
        WM_NCDESTROY => {
            let gone = WINS.with(|w| w.borrow_mut().remove(&(h.0 as isize)));
            drop_later(gone);
            if WINS.with(|w| w.borrow().is_empty()) {
                if RESIDENT.load(Ordering::Relaxed) {
                    // En veille : on rend la mémoire, la prochaine fenêtre s'ouvrira instantanément.
                    CACHE.with(|c| {
                        let mut c = c.borrow_mut();
                        c.thumbs.clear();
                        c.pv.clear();
                    });
                    SHARED.with(|s| {
                        if let Some(s) = s.borrow().as_ref() {
                            s.trim()
                        }
                    });
                    let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
                } else {
                    PostQuitMessage(0);
                }
            }
            None
        }
        _ => None,
    }
}
fn drop_later(w: Option<WinRc>) {
    std::mem::drop(w);
}
pub fn drag_enter(h: HWND, paths: Vec<String>) {
    with(h, |w| {
        w.drop = Some(Drop { hit: Hit::None, since: Instant::now(), paths });
    });
}
/// Molette tournée pendant qu'un fichier est tenu au-dessus de la fenêtre.
pub fn drag_wheel(h: HWND, mut p: POINT, d: f32, hz: bool) {
    unsafe {
        let _ = ScreenToClient(h, &mut p);
    }
    with(h, |s| {
        s.mouse = (p.x as f32 / s.scale, p.y as f32 / s.scale);
        s.on_wheel(d, hz, false, false)
    });
}
pub fn drag_at(h: HWND, x: i32, y: i32, ctrl: bool, shift: bool) -> u32 {
    let mut p = POINT { x, y };
    unsafe {
        let _ = ScreenToClient(h, &mut p);
    }
    let r = with(h, |w| {
        let s = w.scale;
        w.drag_over(p.x as f32 / s, p.y as f32 / s, ctrl, shift)
    })
    .unwrap_or(0);
    unsafe {
        let _ = UpdateWindow(h);
    }
    r
}
pub fn drag_end(h: HWND, eff: Option<u32>) {
    with(h, |w| match eff {
        Some(e) => w.dropped(e),
        None => {
            w.drop = None;
            w.redraw()
        }
    });
    flush(h);
}
