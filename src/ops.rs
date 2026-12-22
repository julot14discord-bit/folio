//! Opérations sur les fichiers via le Shell : copie, déplacement, corbeille, presse-papiers,
//! glisser-déposer, menu contextuel natif.
use crate::bus::*;
use crate::fs::*;
use std::cell::RefCell;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Ole::*;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::Common::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub fn item(p: &str) -> Result<IShellItem> {
    unsafe { SHCreateItemFromParsingName(&HSTRING::from(p), None) }
}

pub enum Op {
    Copy { src: Vec<String>, dst: String },
    Move { src: Vec<String>, dst: String },
    Trash(Vec<String>),
    Delete(Vec<String>),
    Rename { path: String, new: String },
    Duplicate(Vec<String>),
    NewFolder(String),
    NewFile(String),
    Restore(Vec<String>),
    EmptyTrash,
    Undo(Undo),
    Zip(Vec<String>),
    Unzip(Vec<String>),
    Eject(String),
}

/// Premier nom libre : « nom », « nom 2 », « nom 3 »...
fn free_name(dir: &str, stem: &str, ext: &str) -> String {
    let e = if ext.is_empty() { String::new() } else { format!(".{ext}") };
    let mut n = format!("{stem}{e}");
    let mut i = 2;
    while exists(&join(dir, &n)) {
        n = format!("{stem} {i}{e}");
        i += 1;
    }
    n
}
fn split_ext(name: &str, dir: bool) -> (String, String) {
    match name.rfind('.') {
        Some(i) if i > 0 && !dir => (name[..i].into(), name[i + 1..].into()),
        _ => (name.into(), String::new()),
    }
}

enum Fail {
    Win(Error),
    Msg(String),
}
impl From<Error> for Fail {
    fn from(e: Error) -> Fail {
        Fail::Win(e)
    }
}

fn is_cancel(e: &Error) -> bool {
    let c = e.code().0 as u32;
    c == 0x800704C7 || c == 0x80270000 || c == 0x80004004
}

/// Une étape élémentaire confiée au Shell.
enum St {
    Copy(String, String, Option<String>),
    Move(String, String),
    Del(String),
    Rename(String, String),
}

unsafe fn fileop(owner: isize, flags: u32, steps: &[St]) -> Result<()> {
    let r = (|| {
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        op.SetOperationFlags(FILEOPERATION_FLAGS(flags))?;
        let _ = op.SetOwnerWindow(HWND(owner as _));
        for s in steps {
            match s {
                St::Copy(a, d, None) => op.CopyItem(&item(a)?, &item(d)?, None, None)?,
                St::Copy(a, d, Some(n)) => op.CopyItem(&item(a)?, &item(d)?, &HSTRING::from(n), None)?,
                St::Move(a, d) => op.MoveItem(&item(a)?, &item(d)?, None, None)?,
                St::Del(a) => op.DeleteItem(&item(a)?, None)?,
                St::Rename(a, n) => op.RenameItem(&item(a)?, &HSTRING::from(n), None)?,
            }
        }
        op.PerformOperations()
    })();
    match r {
        Err(e) if e.code() == E_NOTIMPL => fileop_classic(owner, flags, steps),
        r => r,
    }
}
/// Même travail avec l'ancienne API, pour les systèmes sans IFileOperation (Wine).
unsafe fn fileop_classic(owner: isize, flags: u32, steps: &[St]) -> Result<()> {
    for s in steps {
        let (f, a, b) = match s {
            St::Copy(a, d, n) => (FO_COPY, a, Some(join(d, &n.clone().unwrap_or(base(a))))),
            St::Move(a, d) => (FO_MOVE, a, Some(join(d, &base(a)))),
            St::Del(a) => (FO_DELETE, a, None),
            St::Rename(a, n) => (FO_RENAME, a, Some(join(&parent(a).unwrap_or_default(), n))),
        };
        let z = |s: &str| s.encode_utf16().chain([0, 0]).collect::<Vec<u16>>();
        let (a, b) = (z(a), b.map(|b| z(&b)));
        let mut o = SHFILEOPSTRUCTW {
            hwnd: HWND(owner as _),
            wFunc: f,
            pFrom: PCWSTR(a.as_ptr()),
            pTo: b.as_ref().map_or(PCWSTR::null(), |b| PCWSTR(b.as_ptr())),
            fFlags: (flags & 0xFFFF) as u16,
            ..Default::default()
        };
        let c = SHFileOperationW(&mut o);
        if o.fAnyOperationsAborted.as_bool() || c == 1223 {
            return Err(Error::from_hresult(HRESULT(0x800704C7u32 as i32)));
        }
        if c != 0 {
            return Err(Error::from_hresult(HRESULT::from_win32(c as u32)));
        }
    }
    Ok(())
}

unsafe fn newitem(owner: isize, dir: &str, name: &str, attr: u32) -> Result<()> {
    let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
    op.SetOperationFlags(FOF_ALLOWUNDO)?;
    let _ = op.SetOwnerWindow(HWND(owner as _));
    op.NewItem(&item(dir)?, attr, &HSTRING::from(name), None, None)?;
    op.PerformOperations()
}

/// Opérations en cours : on ne redémarre pas au milieu d'une copie.
pub static BUSY: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Lance l'opération dans son propre fil : l'interface reste fluide pendant les copies.
pub fn run(win: isize, op: Op) {
    BUSY.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    spawn(move || {
        unsafe {
            let _ = OleInitialize(None);
        }
        let rename = matches!(op, Op::NewFolder(_) | Op::NewFile(_));
        let undone = matches!(op, Op::Undo(_));
        let (select, undo, err) = match exec(win, op) {
            Ok((s, u)) => (s, u, None),
            Err(Fail::Win(e)) if is_cancel(&e) => (vec![], None, None),
            Err(Fail::Win(e)) => (vec![], None, Some(e.message().trim().to_string())),
            Err(Fail::Msg(m)) => (vec![], None, Some(m)),
        };
        let undone = undone && err.is_none();
        BUSY.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        post(Msg::OpDone { win, select, undo, err, rename, undone });
    });
}

fn exec(win: isize, op: Op) -> std::result::Result<(Vec<String>, Option<Undo>), Fail> {
    let undo_fl = FOF_ALLOWUNDO.0 | FOF_NOCONFIRMMKDIR.0;
    unsafe {
        match op {
            Op::Copy { src, dst } => {
                // Coller dans le dossier d'origine crée une copie à côté.
                let (same, src): (Vec<String>, Vec<String>) = src.into_iter().partition(|s| parent(s).is_some_and(|p| p.eq_ignore_ascii_case(&dst)));
                if !same.is_empty() {
                    let (mut o, mut u) = exec(win, Op::Duplicate(same))?;
                    if !src.is_empty() {
                        let (o2, u2) = exec(win, Op::Copy { src, dst })?;
                        o.extend(o2);
                        if let (Some(Undo::Created(a)), Some(Undo::Created(b))) = (&mut u, u2) {
                            a.extend(b);
                        }
                    }
                    return Ok((o, u));
                }
                let out: Vec<String> = src.iter().map(|s| join(&dst, &base(s))).collect();
                let new: Vec<String> = out.iter().filter(|p| !exists(p)).cloned().collect();
                let st: Vec<St> = src.iter().map(|s| St::Copy(s.clone(), dst.clone(), None)).collect();
                fileop(win, undo_fl, &st)?;
                Ok((out, (!new.is_empty()).then_some(Undo::Created(new))))
            }
            Op::Move { src, dst } => {
                let src: Vec<String> = src.into_iter().filter(|s| !parent(s).is_some_and(|p| p.eq_ignore_ascii_case(&dst)) && !s.eq_ignore_ascii_case(&dst)).collect();
                if src.is_empty() {
                    return Ok((vec![], None));
                }
                let pairs: Vec<(String, String)> = src.iter().map(|s| (s.clone(), join(&dst, &base(s)))).collect();
                let new: Vec<_> = pairs.iter().filter(|p| !exists(&p.1)).cloned().collect();
                let st: Vec<St> = src.iter().map(|s| St::Move(s.clone(), dst.clone())).collect();
                fileop(win, undo_fl, &st)?;
                Ok((pairs.into_iter().map(|p| p.1).collect(), (!new.is_empty()).then_some(Undo::Move(new))))
            }
            Op::Trash(v) => {
                // FOFX_RECYCLEONDELETE garantit le passage par la corbeille ;
                // FOF_WANTNUKEWARNING prévient si un fichier ne peut pas y aller.
                let st: Vec<St> = v.iter().cloned().map(St::Del).collect();
                fileop(win, undo_fl | FOF_NOCONFIRMATION.0 | FOF_WANTNUKEWARNING.0 | FOFX_RECYCLEONDELETE.0, &st)?;
                Ok((vec![], Some(Undo::Trashed(v))))
            }
            Op::Delete(v) => {
                let st: Vec<St> = v.iter().cloned().map(St::Del).collect();
                fileop(win, FOF_NOCONFIRMATION.0, &st)?;
                Ok((vec![], None))
            }
            Op::Rename { path, new } => {
                fileop(win, FOF_ALLOWUNDO.0, &[St::Rename(path.clone(), new.clone())])?;
                let to = join(&parent(&path).unwrap_or_default(), &new);
                Ok((vec![to.clone()], Some(Undo::Rename { from: path, to })))
            }
            Op::Duplicate(v) => {
                let (mut out, mut steps) = (vec![], vec![]);
                for s in &v {
                    let dir = parent(s).unwrap_or_default();
                    let (st, ex) = split_ext(&base(s), is_dir(s));
                    let n = free_name(&dir, &format!("{st} copie"), &ex);
                    out.push(join(&dir, &n));
                    steps.push(St::Copy(s.clone(), dir, Some(n)));
                }
                fileop(win, undo_fl, &steps)?;
                Ok((out.clone(), Some(Undo::Created(out))))
            }
            Op::NewFolder(dir) => {
                let n = free_name(&dir, "Nouveau dossier", "");
                let p = join(&dir, &n);
                if std::fs::create_dir(long(&p)).is_err() {
                    // Dossier protégé : le Shell propose l'élévation.
                    newitem(win, &dir, &n, 0x10)?;
                }
                Ok((vec![p.clone()], Some(Undo::Created(vec![p]))))
            }
            Op::NewFile(dir) => {
                let n = free_name(&dir, "Sans titre", "txt");
                let p = join(&dir, &n);
                if std::fs::File::create_new(long(&p)).is_err() {
                    newitem(win, &dir, &n, 0x80)?;
                }
                Ok((vec![p.clone()], Some(Undo::Created(vec![p]))))
            }
            Op::Restore(v) => {
                for (it, e) in trash_items() {
                    if v.contains(&e.path()) {
                        let m: IContextMenu = it.BindToHandler(None, &BHID_SFUIObject)?;
                        verb(&m, "undelete", win)?;
                    }
                }
                Ok((vec![], None))
            }
            Op::EmptyTrash => {
                let _ = SHEmptyRecycleBinW(HWND(win as _), None, SHERB_NOCONFIRMATION | SHERB_NOSOUND);
                Ok((vec![], None))
            }
            Op::Undo(u) => match u {
                Undo::Rename { from, to } => {
                    fileop(win, 0, &[St::Rename(to, base(&from))])?;
                    Ok((vec![from], None))
                }
                Undo::Move(v) => {
                    let st: Vec<St> = v.iter().filter(|(_, b)| exists(b)).map(|(a, b)| St::Move(b.clone(), parent(a).unwrap_or_default())).collect();
                    fileop(win, undo_fl, &st)?;
                    Ok((v.into_iter().map(|x| x.0).collect(), None))
                }
                Undo::Created(v) => {
                    let v: Vec<String> = v.into_iter().filter(|p| exists(p)).collect();
                    if !v.is_empty() {
                        exec(win, Op::Trash(v))?;
                    }
                    Ok((vec![], None))
                }
                Undo::Trashed(v) => {
                    let mut all = trash_items();
                    all.sort_by(|a, b| b.1.mtime.cmp(&a.1.mtime));
                    let mut lost = 0;
                    for p in &v {
                        let (d, n) = (parent(p).unwrap_or_default(), base(p));
                        if let Some((it, _)) = all.iter().find(|(_, e)| e.extra.trim_end_matches('\\').eq_ignore_ascii_case(d.trim_end_matches('\\')) && e.name.eq_ignore_ascii_case(&n)) {
                            let m: IContextMenu = it.BindToHandler(None, &BHID_SFUIObject)?;
                            verb(&m, "undelete", win)?;
                        } else {
                            lost += 1;
                        }
                    }
                    if lost > 0 {
                        return Err(Fail::Msg("L’élément n’est plus dans la corbeille.".into()));
                    }
                    Ok((v, None))
                }
            },
            Op::Zip(v) => {
                let dir = parent(&v[0]).unwrap_or_default();
                let stem = if v.len() == 1 { split_ext(&base(&v[0]), is_dir(&v[0])).0 } else { "Archive".into() };
                let n = free_name(&dir, &stem, "zip");
                let mut a = vec!["-a".into(), "-c".into(), "-f".into(), n.clone(), "--".into()];
                a.extend(v.iter().map(|p| base(p)));
                tar(&dir, &a)?;
                let p = join(&dir, &n);
                Ok((vec![p.clone()], Some(Undo::Created(vec![p]))))
            }
            Op::Unzip(v) => {
                let mut out = vec![];
                for z in v {
                    let dir = parent(&z).unwrap_or_default();
                    let n = free_name(&dir, &split_ext(&base(&z), false).0, "");
                    let p = join(&dir, &n);
                    std::fs::create_dir(long(&p)).map_err(|e| Fail::Msg(e.to_string()))?;
                    out.push(p.clone());
                    if let Err(e) = tar(&p, &["-x".into(), "-f".into(), z]) {
                        let _ = std::fs::remove_dir(long(&p)); // seulement s'il est resté vide
                        return Err(e);
                    }
                }
                Ok((out.clone(), Some(Undo::Created(out))))
            }
            Op::Eject(root) => {
                let m: IContextMenu = item(&root)?.BindToHandler(None, &BHID_SFUIObject)?;
                verb(&m, "eject", win)?;
                Ok((vec![], None))
            }
        }
    }
}

/// `tar.exe` (bsdtar) est fourni avec Windows 10 et 11 et sait lire et écrire les .zip.
fn tar(dir: &str, args: &[String]) -> std::result::Result<(), Fail> {
    use std::os::windows::process::CommandExt;
    let exe = format!("{}\\System32\\tar.exe", std::env::var("SystemRoot").unwrap_or(r"C:\Windows".into()));
    let o = std::process::Command::new(exe).args(args).current_dir(dir).creation_flags(0x08000000).output().map_err(|e| Fail::Msg(e.to_string()))?;
    if o.status.success() {
        Ok(())
    } else {
        let m = String::from_utf8_lossy(&o.stderr);
        Err(Fail::Msg(m.lines().next().unwrap_or("L’archive n’a pas pu être traitée.").into()))
    }
}

unsafe fn verb(m: &IContextMenu, v: &str, win: isize) -> Result<()> {
    let h = CreatePopupMenu()?;
    let r = (|| {
        m.QueryContextMenu(h, 0, 1, 0x7FFF, CMF_NORMAL)?;
        let vb = std::ffi::CString::new(v).unwrap();
        m.InvokeCommand(&CMINVOKECOMMANDINFO {
            cbSize: std::mem::size_of::<CMINVOKECOMMANDINFO>() as u32,
            hwnd: HWND(win as _),
            lpVerb: PCSTR(vb.as_ptr() as _),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        })
    })();
    let _ = DestroyMenu(h);
    r
}

/// Ouvre avec l'application par défaut (ou un verbe précis), hors du fil d'interface.
pub fn open(path: String, vb: Option<&'static str>, args: Option<String>, dir: Option<String>) {
    spawn(move || unsafe {
        let _ = OleInitialize(None);
        let (p, a) = (HSTRING::from(&path), HSTRING::from(args.unwrap_or_default()));
        let v = HSTRING::from(vb.unwrap_or_default());
        let d = HSTRING::from(dir.or_else(|| parent(&path)).unwrap_or_default());
        let mut i = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOASYNC | if vb == Some("properties") || vb == Some("openas") { SEE_MASK_INVOKEIDLIST } else { 0 },
            lpFile: PCWSTR(p.as_ptr()),
            lpVerb: if vb.is_some() { PCWSTR(v.as_ptr()) } else { PCWSTR::null() },
            lpParameters: if a.is_empty() { PCWSTR::null() } else { PCWSTR(a.as_ptr()) },
            lpDirectory: PCWSTR(d.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        if let Err(e) = ShellExecuteExW(&mut i) {
            if !is_cancel(&e) {
                post(Msg::OpDone { win: 0, select: vec![], undo: None, err: Some(format!("Impossible d’ouvrir « {} ». {}", base(&path), e.message().trim())), rename: false, undone: false });
            }
        }
        if vb == Some("properties") {
            // La fenêtre de propriétés vit dans ce fil : on traite ses messages jusqu'à sa fermeture.
            let mut m = MSG::default();
            let mut seen = 0;
            loop {
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
                let mut any = false;
                let _ = EnumThreadWindows(windows::Win32::System::Threading::GetCurrentThreadId(), Some(visible), LPARAM(&mut any as *mut _ as _));
                if any {
                    seen = 1000;
                }
                seen += 1;
                if (!any && seen > 1010) || seen > 1_000_000 || (seen < 1000 && seen > 400) {
                    break;
                }
                MsgWaitForMultipleObjects(None, false, 25, QS_ALLINPUT);
            }
        }
    });
}
unsafe extern "system" fn visible(h: HWND, l: LPARAM) -> BOOL {
    if IsWindowVisible(h).as_bool() {
        *(l.0 as *mut bool) = true;
        return FALSE;
    }
    TRUE
}

// --- presse-papiers ---
fn dropfiles(paths: &[String]) -> Vec<u8> {
    let mut v = vec![0u8; 20];
    v[0] = 20;
    v[16] = 1; // Unicode
    for p in paths {
        v.extend(wide(p).iter().flat_map(|c| c.to_le_bytes()));
    }
    v.extend([0, 0]);
    v
}
unsafe fn put(fmt: u32, d: &[u8]) -> Result<()> {
    let h = GlobalAlloc(GMEM_MOVEABLE, d.len())?;
    let p = GlobalLock(h);
    std::ptr::copy_nonoverlapping(d.as_ptr(), p as *mut u8, d.len());
    let _ = GlobalUnlock(h);
    SetClipboardData(fmt, HANDLE(h.0))?;
    Ok(())
}
pub fn clip_files(win: HWND, paths: &[String], cut: bool) -> Result<()> {
    unsafe {
        OpenClipboard(win)?;
        let r = (|| {
            EmptyClipboard()?;
            put(CF_HDROP.0 as u32, &dropfiles(paths))?;
            put(RegisterClipboardFormatW(w!("Preferred DropEffect")), &(if cut { 2u32 } else { 5 }).to_le_bytes())
        })();
        let _ = CloseClipboard();
        r
    }
}
pub fn clip_text(win: HWND, s: &str) {
    unsafe {
        if OpenClipboard(win).is_ok() {
            let _ = EmptyClipboard();
            let b: Vec<u8> = wide(s).iter().flat_map(|c| c.to_le_bytes()).collect();
            let _ = put(CF_UNICODETEXT.0 as u32, &b);
            let _ = CloseClipboard();
        }
    }
}
pub fn get_text(win: HWND) -> Option<String> {
    unsafe {
        OpenClipboard(win).ok()?;
        let r = GetClipboardData(CF_UNICODETEXT.0 as u32).ok().and_then(|h| {
            let g = HGLOBAL(h.0);
            let p = GlobalLock(g) as *const u16;
            if p.is_null() {
                return None;
            }
            let s = PCWSTR(p).to_string().ok();
            let _ = GlobalUnlock(g);
            s
        });
        let _ = CloseClipboard();
        r
    }
}
unsafe fn hdrop_paths(h: HDROP) -> Vec<String> {
    let n = DragQueryFileW(h, u32::MAX, None);
    (0..n)
        .map(|i| {
            let l = DragQueryFileW(h, i, None) as usize;
            let mut b = vec![0u16; l + 1];
            DragQueryFileW(h, i, Some(&mut b));
            from_wide(&b)
        })
        .collect()
}
pub fn has_files() -> bool {
    unsafe { IsClipboardFormatAvailable(CF_HDROP.0 as u32).is_ok() }
}
/// Fichiers du presse-papiers et indicateur « couper ».
pub fn get_files(win: HWND) -> (Vec<String>, bool) {
    unsafe {
        if OpenClipboard(win).is_err() {
            return (vec![], false);
        }
        let v = GetClipboardData(CF_HDROP.0 as u32).map(|h| hdrop_paths(HDROP(h.0))).unwrap_or_default();
        let mut cut = false;
        if let Ok(h) = GetClipboardData(RegisterClipboardFormatW(w!("Preferred DropEffect"))) {
            let g = HGLOBAL(h.0);
            let p = GlobalLock(g) as *const u32;
            if !p.is_null() {
                cut = *p & 2 != 0;
                let _ = GlobalUnlock(g);
            }
        }
        let _ = CloseClipboard();
        (v, cut)
    }
}
pub fn clip_clear(win: HWND) {
    unsafe {
        if OpenClipboard(win).is_ok() {
            let _ = EmptyClipboard();
            let _ = CloseClipboard();
        }
    }
}

// --- objets Shell pour une sélection ---
struct Pidls(Vec<*mut ITEMIDLIST>);
impl Drop for Pidls {
    fn drop(&mut self) {
        for p in &self.0 {
            unsafe { CoTaskMemFree(Some(*p as _)) }
        }
    }
}
fn array(paths: &[String]) -> Result<IShellItemArray> {
    unsafe {
        let mut v = Pidls(vec![]);
        for p in paths {
            let mut id = std::ptr::null_mut();
            SHParseDisplayName(&HSTRING::from(p), None, &mut id, 0, None)?;
            v.0.push(id);
        }
        let c: Vec<*const ITEMIDLIST> = v.0.iter().map(|p| *p as *const _).collect();
        SHCreateShellItemArrayFromIDLists(&c)
    }
}

/// Glisser vers une autre fenêtre ou application. Bloque (boucle modale) jusqu'au dépôt.
pub fn drag(win: HWND, paths: &[String]) {
    unsafe {
        let r: Result<IDataObject> = array(paths).and_then(|a| a.BindToHandler(None, &BHID_DataObject)).or_else(|_| ui_object(paths));
        if let Ok(d) = r {
            let fx = DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK;
            if SHDoDragDrop(win, &d, None, fx).is_err() {
                let mut e = DROPEFFECT_NONE;
                let _ = DoDragDrop(&d, &IDropSource::from(Source), fx, &mut e);
            }
        }
    }
}
/// Repli pour des fichiers d'un même dossier.
unsafe fn ui_object<T: Interface>(paths: &[String]) -> Result<T> {
    let mut ids = vec![];
    let mut dir: Option<IShellFolder> = None;
    for p in paths {
        let id = parse(p)?;
        let mut last = std::ptr::null_mut();
        dir = Some(SHBindToParent(id, Some(&mut last))?);
        ids.push(last as *const ITEMIDLIST);
    }
    dir.ok_or(Error::from(E_FAIL))?.GetUIObjectOf(None, &ids, None)
}
unsafe fn parse(p: &str) -> Result<*const ITEMIDLIST> {
    let mut id = std::ptr::null_mut();
    SHParseDisplayName(&HSTRING::from(p), None, &mut id, 0, None)?;
    Ok(id)
}
#[implement(IDropSource)]
struct Source;
impl IDropSource_Impl for Source_Impl {
    fn QueryContinueDrag(&self, esc: BOOL, keys: windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS) -> HRESULT {
        if esc.as_bool() {
            DRAGDROP_S_CANCEL
        } else if keys.0 & 1 == 0 {
            DRAGDROP_S_DROP
        } else {
            S_OK
        }
    }
    fn GiveFeedback(&self, _: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

thread_local! {
    static CM: RefCell<Option<(Option<IContextMenu2>, Option<IContextMenu3>)>> = const { RefCell::new(None) };
}
/// Transmet au menu natif les messages dont dépendent ses sous-menus (« Envoyer vers »...).
pub fn menu_msg(m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
    let c = CM.with(|c| c.try_borrow().ok().and_then(|c| c.clone()))?;
    unsafe {
        if let Some(c3) = &c.1 {
            let mut r = LRESULT(0);
            if c3.HandleMenuMsg2(m, w, l, Some(&mut r)).is_ok() {
                return Some(r);
            }
        } else if let Some(c2) = &c.0 {
            if c2.HandleMenuMsg(m, w, l).is_ok() {
                return Some(LRESULT(0));
            }
        }
    }
    None
}
/// Menu contextuel complet de Windows. Renvoie le verbe choisi s'il doit être traité par Folio.
pub fn native_menu(win: HWND, paths: &[String], background: Option<&str>, x: i32, y: i32) -> Option<String> {
    unsafe {
        let m: IContextMenu = match background {
            Some(d) => item(d).and_then(|i| i.BindToHandler::<_, IShellFolder>(None, &BHID_SFObject)).and_then(|f| f.CreateViewObject(win)).ok()?,
            None => array(paths).and_then(|a| a.BindToHandler(None, &BHID_SFUIObject)).or_else(|_| ui_object(paths)).ok()?,
        };
        let h = CreatePopupMenu().ok()?;
        let _ = m.QueryContextMenu(h, 0, 1, 0x7FFF, CMF_NORMAL | CMF_CANRENAME | CMF_EXPLORE);
        CM.with(|c| *c.borrow_mut() = Some((m.cast().ok(), m.cast().ok())));
        let id = TrackPopupMenuEx(h, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, x, y, win, None).0;
        CM.with(|c| *c.borrow_mut() = None);
        let mut out = None;
        if id > 0 {
            let mut b = [0u8; 64];
            let v = m.GetCommandString(id as usize - 1, GCS_VERBA, None, PSTR(b.as_mut_ptr()), 63).ok().map(|_| String::from_utf8_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(0)]).to_string()).unwrap_or_default();
            if v == "rename" {
                out = Some(v);
            } else {
                let _ = m.InvokeCommand(&CMINVOKECOMMANDINFO {
                    cbSize: std::mem::size_of::<CMINVOKECOMMANDINFO>() as u32,
                    hwnd: win,
                    lpVerb: PCSTR((id as usize - 1) as *const u8),
                    nShow: SW_SHOWNORMAL.0,
                    ..Default::default()
                });
            }
        }
        let _ = DestroyMenu(h);
        out
    }
}

// --- réception d'un dépôt ---
pub fn data_paths(d: &IDataObject) -> Vec<String> {
    unsafe {
        let f = FORMATETC { cfFormat: CF_HDROP.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
        let Ok(mut m) = d.GetData(&f) else { return vec![] };
        let v = hdrop_paths(HDROP(m.u.hGlobal.0));
        ReleaseStgMedium(&mut m);
        v
    }
}

/// Apparence sombre des applications dans les réglages Windows.
pub fn system_dark() -> bool {
    unsafe {
        let mut v = 1u32;
        let mut n = 4u32;
        let _ = RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut _ as _),
            Some(&mut n),
        );
        v == 0
    }
}
