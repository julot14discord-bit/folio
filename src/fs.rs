//! Accès au système de fichiers : listes, emplacements virtuels, tri, recherche, surveillance.
use std::cmp::Ordering;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering as AO};
use std::sync::Arc;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Time::*;
use windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY;
use windows::Win32::UI::Shell::*;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
pub fn from_wide(b: &[u16]) -> String {
    let n = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf16_lossy(&b[..n])
}
/// Chemin long (`\\?\`) pour dépasser la limite de 260 caractères.
pub fn long(p: &str) -> String {
    if p.len() < 240 || p.starts_with(r"\\") {
        p.into()
    } else {
        format!(r"\\?\{p}")
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Kind {
    Folder,
    Drive,
    Image,
    Video,
    Audio,
    Pdf,
    Doc,
    Sheet,
    Slides,
    Text,
    Code,
    Archive,
    Exe,
    Link,
    Font,
    Disk,
    App,
    Other,
}

pub fn kind_of(ext: &str) -> Kind {
    use Kind::*;
    match ext {
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "tif" | "tiff" | "ico" | "heic" | "heif" | "avif" | "jfif" | "svg" | "psd" | "raw" | "cr2" | "nef" | "arw" | "dng" => Image,
        "mp4" | "mkv" | "avi" | "mov" | "wmv" | "webm" | "m4v" | "flv" | "mpg" | "mpeg" | "ts" | "3gp" => Video,
        "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" | "wma" | "opus" | "aiff" | "mid" => Audio,
        "pdf" => Pdf,
        "doc" | "docx" | "odt" | "rtf" | "pages" | "epub" => Doc,
        "xls" | "xlsx" | "ods" | "csv" | "numbers" | "xlsm" => Sheet,
        "ppt" | "pptx" | "odp" | "key" => Slides,
        "txt" | "md" | "log" | "nfo" => Text,
        "rs" | "js" | "tsx" | "jsx" | "py" | "c" | "cpp" | "h" | "hpp" | "cs" | "java" | "html" | "htm" | "css" | "json" | "xml" | "yml" | "yaml" | "toml" | "ini" | "cfg" | "conf" | "sh" | "bat" | "cmd" | "ps1" | "lua" | "php" | "go"
        | "rb" | "sql" | "kt" | "swift" | "vue" | "reg" | "gitignore" | "lock" => Code,
        "zip" | "rar" | "7z" | "tar" | "gz" | "xz" | "bz2" | "tgz" | "cab" | "jar" => Archive,
        "exe" | "msi" | "com" | "scr" | "msix" | "appx" => Exe,
        "lnk" | "url" => Link,
        "ttf" | "otf" | "woff" | "woff2" | "ttc" => Font,
        "iso" | "img" | "vhd" | "vhdx" => Disk,
        _ => Other,
    }
}

pub fn kind_label(k: Kind, ext: &str) -> String {
    let e = ext.to_uppercase();
    match k {
        Kind::Folder => "Dossier".into(),
        Kind::Drive => "Disque".into(),
        Kind::Image => format!("Image {e}"),
        Kind::Video => format!("Vidéo {e}"),
        Kind::Audio => format!("Audio {e}"),
        Kind::Pdf => "Document PDF".into(),
        Kind::Doc => format!("Document {e}"),
        Kind::Sheet => format!("Feuille de calcul {e}"),
        Kind::Slides => format!("Présentation {e}"),
        Kind::Text => "Texte brut".into(),
        Kind::Code => format!("Source {e}"),
        Kind::Archive => format!("Archive {e}"),
        Kind::Exe => if ext == "msi" { "Programme d’installation".into() } else { "Application".into() },
        Kind::Link => "Raccourci".into(),
        Kind::Font => format!("Police {e}"),
        Kind::Disk => "Image disque".into(),
        Kind::App => "Application".into(),
        Kind::Other => {
            if e.is_empty() {
                "Document".into()
            } else {
                format!("Fichier {e}")
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub dir: Arc<str>,
    pub name: String,
    /// Chemin explicite lorsque `dir + name` ne convient pas (corbeille, applications, disques).
    pub full: Option<String>,
    pub ext: String,
    pub is_dir: bool,
    pub kind: Kind,
    pub size: u64,
    pub mtime: u64,
    pub ctime: u64,
    pub attr: u32,
    /// Emplacement d'origine (corbeille) ou capacité totale (disques).
    pub extra: String,
    pub total: u64,
    pub key: Vec<u16>,
}
impl Entry {
    pub fn new(dir: Arc<str>, name: String, is_dir: bool) -> Entry {
        let ext = if is_dir { String::new() } else { Path::new(&name).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default() };
        let kind = if is_dir { Kind::Folder } else { kind_of(&ext) };
        let key = sort_key(&name);
        Entry { dir, name, full: None, ext, is_dir, kind, size: 0, mtime: 0, ctime: 0, attr: 0, extra: String::new(), total: 0, key }
    }
    pub fn path(&self) -> String {
        match &self.full {
            Some(f) => f.clone(),
            None => join(&self.dir, &self.name),
        }
    }
    pub fn hidden(&self) -> bool {
        self.attr & (FILE_ATTRIBUTE_HIDDEN.0 | FILE_ATTRIBUTE_SYSTEM.0) != 0 || self.name.starts_with('.')
    }
    pub fn label(&self, show_ext: bool) -> String {
        if self.kind == Kind::Folder {
            if let Some(n) = crate::app::nice(&self.path()) {
                return n;
            }
        }
        if self.kind == Kind::Link || (!show_ext && !self.is_dir && self.kind != Kind::App && !self.ext.is_empty()) {
            self.name[..self.name.len() - self.ext.len() - 1].to_string()
        } else {
            self.name.clone()
        }
    }
}

pub fn join(dir: &str, name: &str) -> String {
    if dir.ends_with('\\') {
        format!("{dir}{name}")
    } else {
        format!("{dir}\\{name}")
    }
}
pub fn parent(p: &str) -> Option<String> {
    let t = p.trim_end_matches('\\');
    let i = t.rfind('\\')?;
    if t.starts_with(r"\\") && t[2..].matches('\\').count() < 2 {
        return None;
    }
    Some(if i == 2 && t.as_bytes()[1] == b':' { t[..3].to_string() } else { t[..i].to_string() })
}
pub fn base(p: &str) -> String {
    let t = p.trim_end_matches('\\');
    if t.len() == 2 && t.ends_with(':') {
        return t.to_string();
    }
    t.rsplit('\\').next().unwrap_or(t).to_string()
}

/// Clé de tri naturelle : sans casse ni accents, nombres comparés par valeur.
fn sort_key(s: &str) -> Vec<u16> {
    let mut out = Vec::with_capacity(s.len() + 4);
    let ch: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < ch.len() {
        if ch[i].is_ascii_digit() {
            let st = i;
            while i < ch.len() && ch[i].is_ascii_digit() {
                i += 1
            }
            let mut a = st;
            while a + 1 < i && ch[a] == '0' {
                a += 1
            }
            out.push(0x30);
            out.push((i - a) as u16);
            out.extend(ch[a..i].iter().map(|c| *c as u16));
        } else {
            for c in ch[i].to_lowercase() {
                let c = match c {
                    'à' | 'â' | 'ä' | 'á' | 'ã' | 'å' => 'a',
                    'é' | 'è' | 'ê' | 'ë' => 'e',
                    'î' | 'ï' | 'í' | 'ì' => 'i',
                    'ô' | 'ö' | 'ó' | 'ò' | 'õ' => 'o',
                    'ù' | 'û' | 'ü' | 'ú' => 'u',
                    'ç' => 'c',
                    'ñ' => 'n',
                    c => c,
                };
                let mut b = [0; 2];
                out.extend_from_slice(c.encode_utf16(&mut b));
            }
            i += 1;
        }
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sort {
    Name,
    Date,
    Size,
    Kind,
}
pub fn compare(a: &Entry, b: &Entry, s: Sort, desc: bool) -> Ordering {
    // Dossiers d'abord : l'habitude de Windows, et ce que propose aussi le Finder.
    b.is_dir.cmp(&a.is_dir).then_with(|| {
        let o = match s {
            Sort::Name => Ordering::Equal,
            Sort::Date => b.mtime.cmp(&a.mtime),
            Sort::Size => b.size.cmp(&a.size),
            Sort::Kind => kind_label(a.kind, &a.ext).cmp(&kind_label(b.kind, &b.ext)),
        };
        let o = o.then_with(|| a.key.cmp(&b.key));
        if desc {
            o.reverse()
        } else {
            o
        }
    })
}
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Loc {
    Dir(String),
    Computer,
    Recents,
    Apps,
    Trash,
    Search(String, String),
}
impl Loc {
    pub fn title(&self) -> String {
        match self {
            Loc::Dir(p) => {
                if p.len() <= 3 {
                    drive_label(p)
                } else {
                    crate::app::nice(p).unwrap_or_else(|| base(p))
                }
            }
            Loc::Computer => "Ordinateur".into(),
            Loc::Recents => "Récents".into(),
            Loc::Apps => "Applications".into(),
            Loc::Trash => "Corbeille".into(),
            Loc::Search(..) => "Recherche".into(),
        }
    }
    pub fn dir(&self) -> Option<&str> {
        match self {
            Loc::Dir(p) => Some(p),
            _ => None,
        }
    }
    pub fn parse(s: &str) -> Loc {
        match s {
            "::ordinateur" => Loc::Computer,
            "::recents" => Loc::Recents,
            "::apps" => Loc::Apps,
            "::corbeille" => Loc::Trash,
            p => Loc::Dir(norm(p)),
        }
    }
    pub fn id(&self) -> String {
        match self {
            Loc::Dir(p) => p.clone(),
            Loc::Computer => "::ordinateur".into(),
            Loc::Recents => "::recents".into(),
            Loc::Apps => "::apps".into(),
            Loc::Trash => "::corbeille".into(),
            Loc::Search(..) => "::recherche".into(),
        }
    }
}
/// Normalise un chemin saisi ou reçu en ligne de commande.
pub fn norm(p: &str) -> String {
    let mut p = p.trim().trim_matches('"').replace('/', "\\");
    if p.contains('%') {
        unsafe {
            let mut b = [0u16; 1024];
            let n = windows::Win32::System::Environment::ExpandEnvironmentStringsW(&HSTRING::from(&p), Some(&mut b));
            if n > 0 && n <= 1024 {
                p = from_wide(&b);
            }
        }
    }
    if let Some(r) = p.strip_prefix(r"\\?\") {
        p = r.to_string();
    }
    let b = p.as_bytes();
    if b.len() == 2 && b[1] == b':' {
        return p + "\\";
    }
    if b.len() > 3 {
        while p.len() > 3 && p.ends_with('\\') {
            p.pop();
        }
    }
    p
}

pub fn known(id: &GUID) -> Option<String> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KNOWN_FOLDER_FLAG(0), None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s
    }
}

pub fn drive_label(root: &str) -> String {
    unsafe {
        let mut b = [0u16; 128];
        let r = HSTRING::from(root);
        let letter = &root[..root.len().min(2)];
        let _ = GetVolumeInformationW(&r, Some(&mut b), None, None, None, None);
        let n = from_wide(&b);
        if n.is_empty() {
            match GetDriveTypeW(&r) {
                2 => format!("Disque amovible ({letter})"),
                4 => format!("Lecteur réseau ({letter})"),
                5 => format!("Lecteur optique ({letter})"),
                _ => format!("Disque local ({letter})"),
            }
        } else {
            format!("{n} ({letter})")
        }
    }
}

#[derive(Clone, Debug)]
pub struct Drive {
    pub root: String,
    pub label: String,
    pub ty: u32,
    pub free: u64,
    pub total: u64,
}
pub fn drives() -> Vec<Drive> {
    unsafe {
        let m = GetLogicalDrives();
        (0..26)
            .filter(|i| m & (1 << i) != 0)
            .filter_map(|i| {
                let root = format!("{}:\\", (b'A' + i as u8) as char);
                let h = HSTRING::from(&root);
                let ty = GetDriveTypeW(&h);
                if ty < 2 {
                    return None;
                }
                let (mut f, mut t) = (0u64, 0u64);
                let ok = GetDiskFreeSpaceExW(&h, Some(&mut f), Some(&mut t), None).is_ok();
                if !ok && (ty == 2 || ty == 5) {
                    return None; // lecteur vide
                }
                Some(Drive { label: drive_label(&root), root, ty, free: f, total: t })
            })
            .collect()
    }
}

fn ft(f: FILETIME) -> u64 {
    ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64
}

pub fn scan(dir: &str, hidden: bool, mut each: impl FnMut(Entry) -> bool) -> std::result::Result<(), String> {
    unsafe {
        let pat = HSTRING::from(join(&long(dir), "*"));
        let mut d = WIN32_FIND_DATAW::default();
        let h = match FindFirstFileExW(&pat, FindExInfoBasic, &mut d as *mut _ as _, FindExSearchNameMatch, None, FIND_FIRST_EX_LARGE_FETCH) {
            Ok(h) => h,
            Err(e) => {
                let c = e.code();
                return if c == ERROR_FILE_NOT_FOUND.to_hresult() {
                    Ok(())
                } else if c == ERROR_ACCESS_DENIED.to_hresult() {
                    Err("Vous n’avez pas l’autorisation d’ouvrir ce dossier.".into())
                } else if c == ERROR_PATH_NOT_FOUND.to_hresult() {
                    Err("Ce dossier est introuvable.".into())
                } else {
                    Err(e.message())
                };
            }
        };
        let base: Arc<str> = dir.into();
        loop {
            let n = from_wide(&d.cFileName);
            let a = d.dwFileAttributes;
            // Comme sous macOS, un nom qui commence par un point est masqué.
            let hid = a & (FILE_ATTRIBUTE_HIDDEN.0 | FILE_ATTRIBUTE_SYSTEM.0) != 0 || n.starts_with('.');
            if n != "." && n != ".." && (hidden || !hid) {
                let mut e = Entry::new(base.clone(), n, a & FILE_ATTRIBUTE_DIRECTORY.0 != 0);
                e.size = ((d.nFileSizeHigh as u64) << 32) | d.nFileSizeLow as u64;
                e.mtime = ft(d.ftLastWriteTime);
                e.ctime = ft(d.ftCreationTime);
                e.attr = a;
                if !each(e) {
                    break;
                }
            }
            if FindNextFileW(h, &mut d).is_err() {
                break;
            }
        }
        let _ = FindClose(h);
        Ok(())
    }
}

/// Informations d'un seul fichier.
pub fn stat(path: &str) -> Option<Entry> {
    unsafe {
        let mut d = WIN32_FILE_ATTRIBUTE_DATA::default();
        GetFileAttributesExW(&HSTRING::from(long(path)), GetFileExInfoStandard, &mut d as *mut _ as _).ok()?;
        let dir: Arc<str> = parent(path)?.into();
        let mut e = Entry::new(dir, base(path), d.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0);
        e.size = ((d.nFileSizeHigh as u64) << 32) | d.nFileSizeLow as u64;
        e.mtime = ft(d.ftLastWriteTime);
        e.ctime = ft(d.ftCreationTime);
        e.attr = d.dwFileAttributes;
        Some(e)
    }
}
pub fn exists(p: &str) -> bool {
    unsafe { GetFileAttributesW(&HSTRING::from(long(p))) != INVALID_FILE_ATTRIBUTES }
}
pub fn is_dir(p: &str) -> bool {
    unsafe {
        let a = GetFileAttributesW(&HSTRING::from(long(p)));
        a != INVALID_FILE_ATTRIBUTES && a & FILE_ATTRIBUTE_DIRECTORY.0 != 0
    }
}

pub fn list(loc: &Loc, hidden: bool) -> std::result::Result<Vec<Entry>, String> {
    match loc {
        Loc::Dir(p) => {
            let mut v = vec![];
            scan(p, hidden, |e| {
                v.push(e);
                true
            })?;
            Ok(v)
        }
        Loc::Computer => Ok(drives()
            .into_iter()
            .map(|d| {
                let mut e = Entry::new("".into(), d.label, true);
                e.kind = Kind::Drive;
                e.full = Some(d.root);
                e.size = d.free;
                e.total = d.total;
                e
            })
            .collect()),
        Loc::Recents => Ok(recents()),
        Loc::Apps => Ok(apps()),
        Loc::Trash => Ok(trash()),
        Loc::Search(..) => Ok(vec![]),
    }
}

pub fn com_init() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
    }
}

fn recents() -> Vec<Entry> {
    com_init();
    let Some(dir) = known(&FOLDERID_Recent) else { return vec![] };
    let mut l = vec![];
    let _ = scan(&dir, false, |e| {
        if e.ext == "lnk" {
            l.push(e)
        }
        true
    });
    l.sort_by(|a, b| b.mtime.cmp(&a.mtime));
    let mut out: Vec<Entry> = vec![];
    for e in l.iter().take(120) {
        if let Some(t) = resolve_lnk(&e.path()) {
            if t.starts_with(r"\\") {
                continue; // partages réseau : peuvent bloquer
            }
            if let Some(mut s) = stat(&t) {
                if !s.is_dir && !s.hidden() && !out.iter().any(|o| o.path().eq_ignore_ascii_case(&t)) {
                    s.mtime = e.mtime;
                    out.push(s);
                }
            }
        }
        if out.len() >= 60 {
            break;
        }
    }
    out
}

pub fn resolve_lnk(p: &str) -> Option<String> {
    unsafe {
        let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let f: IPersistFile = l.cast().ok()?;
        f.Load(&HSTRING::from(p), STGM_READ).ok()?;
        let mut b = [0u16; 1024];
        l.GetPath(&mut b, std::ptr::null_mut(), 0).ok()?;
        let s = from_wide(&b);
        (!s.is_empty()).then_some(s)
    }
}

unsafe fn disp(i: &IShellItem, k: SIGDN) -> Option<String> {
    let p = i.GetDisplayName(k).ok()?;
    let s = p.to_string().ok();
    CoTaskMemFree(Some(p.0 as _));
    s
}

unsafe fn enum_items(folder: &IShellItem, mut f: impl FnMut(IShellItem)) {
    let Ok(en) = folder.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else { return };
    loop {
        let mut it = [None];
        let mut n = 0;
        if en.Next(&mut it, Some(&mut n)).is_err() || n == 0 {
            break;
        }
        if let Some(i) = it[0].take() {
            f(i)
        }
    }
}

fn apps() -> Vec<Entry> {
    com_init();
    let mut v = vec![];
    unsafe {
        if let Ok(f) = SHCreateItemFromParsingName::<_, _, IShellItem>(w!("shell:AppsFolder"), None) {
            enum_items(&f, |i| {
                if let (Some(n), Some(id)) = (disp(&i, SIGDN_NORMALDISPLAY), disp(&i, SIGDN_PARENTRELATIVEPARSING)) {
                    let mut e = Entry::new("".into(), n, false);
                    e.ext.clear();
                    e.kind = Kind::App;
                    e.full = Some(format!("shell:AppsFolder\\{id}"));
                    v.push(e);
                }
            });
        }
    }
    if v.is_empty() {
        for k in [FOLDERID_CommonPrograms, FOLDERID_Programs] {
            let mut stack: Vec<String> = known(&k).into_iter().collect();
            while let Some(d) = stack.pop() {
                let _ = scan(&d, false, |e| {
                    if e.is_dir {
                        stack.push(e.path())
                    } else if e.ext == "lnk" {
                        v.push(e)
                    }
                    true
                });
            }
        }
    }
    v
}

const PID_DISPLACED: GUID = GUID::from_u128(0x9b174b33_40ff_11d2_a27e_00c04fc30871);
pub const PK_DELETED_FROM: PROPERTYKEY = PROPERTYKEY { fmtid: PID_DISPLACED, pid: 2 };
pub const PK_DATE_DELETED: PROPERTYKEY = PROPERTYKEY { fmtid: PID_DISPLACED, pid: 3 };

pub fn trash_folder() -> Result<IShellItem> {
    unsafe { SHGetKnownFolderItem(&FOLDERID_RecycleBinFolder, KNOWN_FOLDER_FLAG(0), None) }
}
pub fn trash_items() -> Vec<(IShellItem, Entry)> {
    let mut v = vec![];
    unsafe {
        let Ok(f) = trash_folder() else { return v };
        enum_items(&f, |i| {
            let Some(n) = disp(&i, SIGDN_NORMALDISPLAY) else { return };
            let real = disp(&i, SIGDN_FILESYSPATH).or_else(|| disp(&i, SIGDN_DESKTOPABSOLUTEPARSING)).unwrap_or_default();
            let isdir = is_dir(&real);
            // L'extension réelle est celle du fichier $R, le nom affiché peut la masquer.
            let rext = base(&real).rsplit_once('.').map(|x| x.1.to_string()).unwrap_or_default();
            let n = if !isdir && !rext.is_empty() && !n.to_lowercase().ends_with(&format!(".{}", rext.to_lowercase())) { format!("{n}.{rext}") } else { n };
            let mut e = Entry::new("".into(), n, isdir);
            if let Some(s) = stat(&real) {
                e.size = s.size;
                e.mtime = s.mtime;
                e.ctime = s.ctime;
            }
            e.full = Some(real);
            if let Ok(i2) = i.cast::<IShellItem2>() {
                if let Ok(p) = i2.GetString(&PK_DELETED_FROM) {
                    e.extra = p.to_string().unwrap_or_default();
                    CoTaskMemFree(Some(p.0 as _));
                }
                if let Ok(t) = i2.GetFileTime(&PK_DATE_DELETED) {
                    e.mtime = ft(t);
                }
            }
            v.push((i, e));
        });
    }
    v
}
fn trash() -> Vec<Entry> {
    com_init();
    trash_items().into_iter().map(|x| x.1).collect()
}

/// Recherche récursive en largeur ; les résultats arrivent par paquets.
pub fn search(root: Loc, q: &str, hidden: bool, gen: &AtomicU64, my: u64, mut emit: impl FnMut(Vec<Entry>, bool)) {
    let words: Vec<Vec<u16>> = q.split_whitespace().map(sort_key).collect();
    let hit = |e: &Entry| words.iter().all(|w| e.key.windows(w.len()).any(|x| x == &w[..]));
    let mut batch = vec![];
    let mut total = 0;
    let mut last = std::time::Instant::now();
    let Loc::Dir(root) = root else {
        let v = list(&root, hidden).unwrap_or_default().into_iter().filter(|e| hit(e)).collect();
        if gen.load(AO::Relaxed) == my {
            emit(v, true);
        }
        return;
    };
    let mut queue = std::collections::VecDeque::from([root]);
    while let Some(d) = queue.pop_front() {
        if gen.load(AO::Relaxed) != my {
            return;
        }
        let _ = scan(&d, hidden, |e| {
            if e.is_dir && e.attr & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0 {
                queue.push_back(e.path());
            }
            if hit(&e) {
                batch.push(e);
                total += 1;
            }
            total < 5000 && gen.load(AO::Relaxed) == my
        });
        if !batch.is_empty() && last.elapsed().as_millis() > 60 {
            emit(std::mem::take(&mut batch), false);
            last = std::time::Instant::now();
        }
        if total >= 5000 {
            break;
        }
    }
    if gen.load(AO::Relaxed) == my {
        emit(batch, true);
    }
}

// --- mise en forme ---
pub fn size_str(n: u64) -> String {
    const U: [&str; 5] = ["Ko", "Mo", "Go", "To", "Po"];
    if n < 1000 {
        return if n <= 1 { format!("{n} octet") } else { format!("{n} octets") };
    }
    let mut v = n as f64 / 1024.0;
    let mut i = 0;
    while v >= 999.5 && i < 4 {
        v /= 1024.0;
        i += 1;
    }
    let s = if i == 0 || v >= 100.0 { format!("{v:.0}") } else if v >= 10.0 { format!("{v:.1}") } else { format!("{v:.2}") };
    let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s };
    format!("{} {}", s.replace('.', ","), U[i])
}

const MOIS: [&str; 12] = ["janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.", "déc."];
fn local(t: u64) -> Option<SYSTEMTIME> {
    unsafe {
        let f = FILETIME { dwLowDateTime: t as u32, dwHighDateTime: (t >> 32) as u32 };
        let (mut u, mut l) = (SYSTEMTIME::default(), SYSTEMTIME::default());
        FileTimeToSystemTime(&f, &mut u).ok()?;
        SystemTimeToTzSpecificLocalTime(None, &u, &mut l).ok()?;
        Some(l)
    }
}
pub fn date_str(t: u64) -> String {
    if t == 0 {
        return "--".into();
    }
    let Some(l) = local(t) else { return "--".into() };
    let now = unsafe { ft(windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime()) };
    let same = |a: &SYSTEMTIME, b: &SYSTEMTIME| (a.wYear, a.wMonth, a.wDay) == (b.wYear, b.wMonth, b.wDay);
    let day = 864_000_000_000u64;
    if let (Some(n), Some(y)) = (local(now), local(now - day)) {
        if same(&l, &n) {
            return format!("Aujourd’hui à {:02}:{:02}", l.wHour, l.wMinute);
        }
        if same(&l, &y) {
            return format!("Hier à {:02}:{:02}", l.wHour, l.wMinute);
        }
    }
    format!("{} {} {} à {:02}:{:02}", l.wDay, MOIS[(l.wMonth as usize).clamp(1, 12) - 1], l.wYear, l.wHour, l.wMinute)
}

/// Surveille un dossier et appelle `f` (avec anti-rebond) à chaque changement.
pub struct Watch(HANDLE);
unsafe impl Send for Watch {}
impl Watch {
    pub fn new(dir: &str, f: impl Fn() + Send + 'static) -> Option<Watch> {
        use windows::Win32::System::Threading::*;
        unsafe {
            let ev = CreateEventW(None, true, false, None).ok()?;
            let h = FindFirstChangeNotificationW(&HSTRING::from(long(dir)), false, FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_SIZE | FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_ATTRIBUTES);
            let Ok(h) = h else {
                let _ = CloseHandle(ev);
                return None;
            };
            let (a, b) = (ev.0 as usize, h.0 as usize);
            let r = std::thread::Builder::new().stack_size(128 << 10).spawn(move || {
                let (ev, h) = (HANDLE(a as _), HANDLE(b as _));
                loop {
                    if WaitForMultipleObjects(&[ev, h], false, INFINITE) != WAIT_EVENT(WAIT_OBJECT_0.0 + 1) {
                        break;
                    }
                    // Regroupe les rafales (copies, extractions...).
                    let t = std::time::Instant::now();
                    loop {
                        if FindNextChangeNotification(h).is_err() {
                            break;
                        }
                        let w = WaitForMultipleObjects(&[ev, h], false, 90);
                        if w == WAIT_OBJECT_0 {
                            let _ = FindCloseChangeNotification(h);
                            let _ = CloseHandle(ev);
                            return;
                        }
                        if w == WAIT_TIMEOUT || t.elapsed().as_millis() > 600 {
                            break;
                        }
                    }
                    f();
                }
                let _ = FindCloseChangeNotification(h);
                let _ = CloseHandle(ev);
            });
            if r.is_err() {
                return None;
            }
            Some(Watch(ev))
        }
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        // Le fil de surveillance referme lui-même les poignées.
        unsafe {
            let _ = windows::Win32::System::Threading::SetEvent(self.0);
        }
    }
}
