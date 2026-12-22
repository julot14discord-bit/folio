//! Remplacement de l'Explorateur : tout est écrit dans HKEY_CURRENT_USER (sans droits
//! administrateur) et entièrement réversible.
use crate::fs::known;
use std::path::PathBuf;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::*;

const DIR: &str = r"Software\Classes\Directory\shell";
const DRV: &str = r"Software\Classes\Drive\shell";
/// Commande utilisée par Windows pour Win+E.
const WINE: &str = r"Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}";
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const UNI: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Folio";
const APP: &str = r"Software\Folio";

fn set(key: &str, name: &str, v: &str) -> Result<()> {
    unsafe {
        let mut h = HKEY::default();
        RegCreateKeyExW(HKEY_CURRENT_USER, &HSTRING::from(key), 0, None, REG_OPTION_NON_VOLATILE, KEY_WRITE, None, &mut h, None).ok()?;
        let b: Vec<u8> = v.encode_utf16().chain([0]).flat_map(|c| c.to_le_bytes()).collect();
        let r = RegSetValueExW(h, &HSTRING::from(name), 0, REG_SZ, Some(&b)).ok();
        let _ = RegCloseKey(h);
        r
    }
}
pub fn get(key: &str, name: &str) -> Option<String> {
    unsafe {
        let mut b = [0u16; 1024];
        let mut n = 2048u32;
        RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name), RRF_RT_REG_SZ, None, Some(b.as_mut_ptr() as _), Some(&mut n)).ok().ok()?;
        Some(crate::fs::from_wide(&b))
    }
}
fn del_tree(key: &str) {
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(key));
    }
}
fn del_val(key: &str, name: &str) {
    unsafe {
        let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name));
    }
}

fn home() -> Option<PathBuf> {
    Some(PathBuf::from(known(&FOLDERID_LocalAppData)?).join("Programs").join("Folio"))
}
pub fn installed_exe() -> Option<PathBuf> {
    Some(home()?.join("Folio.exe"))
}

/// Folio est-il le gestionnaire de dossiers actif ?
pub fn active() -> bool {
    get(DIR, "").as_deref() == Some("folio") && installed_exe().is_some_and(|p| p.exists())
}

pub fn enable() -> std::result::Result<(), String> {
    let e = |e: Error| e.message();
    let dst = installed_exe().ok_or("Dossier d’installation introuvable.")?;
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    if !me.to_string_lossy().eq_ignore_ascii_case(&dst.to_string_lossy()) {
        std::fs::create_dir_all(dst.parent().unwrap()).map_err(|e| e.to_string())?;
        if dst.exists() {
            // Une version en cours d'exécution ne peut pas être écrasée, mais peut être renommée.
            let old = dst.with_extension("old");
            let _ = std::fs::remove_file(&old);
            let _ = std::fs::rename(&dst, &old);
        }
        std::fs::copy(&me, &dst).map_err(|e| e.to_string())?;
    }
    let exe = dst.to_string_lossy().to_string();
    // Mémorise ce qui existait (autre gestionnaire de fichiers) pour pouvoir le rétablir.
    for (k, n) in [(DIR, "dir"), (DRV, "drive")] {
        match get(k, "") {
            Some(v) if v == "folio" => {}
            Some(v) => set(APP, n, &v).map_err(e)?,
            None => del_val(APP, n),
        }
        set(&format!("{k}\\folio"), "", "Ouvrir dans Folio").map_err(e)?;
        set(&format!("{k}\\folio"), "Icon", &exe).map_err(e)?;
        set(&format!("{k}\\folio\\command"), "", &format!("\"{exe}\" \"%1\"")).map_err(e)?;
        set(k, "", "folio").map_err(e)?;
    }
    let w = format!("{WINE}\\shell\\opennewwindow\\command");
    if get(&w, "").is_none() {
        set(&w, "", &format!("\"{exe}\"")).map_err(e)?;
        set(&w, "DelegateExecute", "").map_err(e)?;
    }
    set(RUN, "Folio", &format!("\"{exe}\" --veille")).map_err(e)?;
    for (n, v) in [("DisplayName", "Folio"), ("DisplayVersion", env!("CARGO_PKG_VERSION")), ("Publisher", "Folio"), ("DisplayIcon", &exe), ("UninstallString", &format!("\"{exe}\" --desinstaller"))] {
        set(UNI, n, v).map_err(e)?;
    }
    let _ = shortcut(&exe);
    notify();
    Ok(())
}

/// Tient à jour le numéro affiché dans les paramètres de Windows.
pub fn note_version() {
    if get(UNI, "DisplayVersion").is_some_and(|v| v != env!("CARGO_PKG_VERSION")) {
        let _ = set(UNI, "DisplayVersion", env!("CARGO_PKG_VERSION"));
    }
}

/// Rend la main à l'Explorateur Windows.
pub fn disable() {
    for (k, n) in [(DIR, "dir"), (DRV, "drive")] {
        if get(k, "").as_deref() == Some("folio") {
            match get(APP, n) {
                Some(v) => {
                    let _ = set(k, "", &v);
                }
                None => del_val(k, ""),
            }
        }
        del_tree(&format!("{k}\\folio"));
    }
    if get(&format!("{WINE}\\shell\\opennewwindow\\command"), "").is_some_and(|v| v.contains("Folio.exe")) {
        del_tree(WINE);
    }
    del_val(RUN, "Folio");
    notify();
}

pub fn uninstall() {
    disable();
    del_tree(UNI);
    del_tree(APP);
    if let Some(p) = lnk() {
        let _ = std::fs::remove_file(p);
    }
    if let Some(h) = home() {
        // L'exécutable ne peut pas s'effacer lui-même : un interpréteur le fait juste après.
        use std::os::windows::process::CommandExt;
        let c = format!("/c ping -n 3 127.0.0.1 >nul & del /q \"{0}\\Folio.exe\" \"{0}\\Folio.old\" & rmdir \"{0}\"", h.display());
        let _ = std::process::Command::new("cmd.exe").raw_arg(c).creation_flags(0x08000000).spawn();
    }
}

fn lnk() -> Option<PathBuf> {
    Some(PathBuf::from(known(&FOLDERID_Programs)?).join("Folio.lnk"))
}
fn shortcut(exe: &str) -> Result<()> {
    unsafe {
        let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        l.SetPath(&HSTRING::from(exe))?;
        l.SetDescription(w!("Folio, explorateur de fichiers"))?;
        let f: IPersistFile = l.cast()?;
        f.Save(&HSTRING::from(lnk().ok_or(Error::from(E_FAIL))?.as_path()), true)
    }
}
fn notify() {
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) }
}
