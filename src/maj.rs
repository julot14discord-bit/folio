//! Mises à jour : compare la version en ligne sur GitHub et remplace l'exécutable à la demande.
use crate::bus::*;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering::SeqCst};
use std::sync::Mutex;
use std::time::Duration;
use windows::core::*;
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::Security::Cryptography::*;

/// `version.txt` contient le numéro de version puis l'empreinte SHA-256 de `Folio.exe`.
/// L'adresse ne peut être changée qu'à la compilation (pour les essais).
const BASE: &str = match option_env!("FOLIO_MAJ") {
    Some(u) => u,
    None => "https://raw.githubusercontent.com/julot14discord-bit/folio/main/dist",
};
const ICI: &str = env!("CARGO_PKG_VERSION");

const RIEN: u8 = 0;
const DISPO: u8 = 1;
const CHARGE: u8 = 2;
static ETAT: AtomicU8 = AtomicU8::new(RIEN);
static PCT: AtomicU8 = AtomicU8::new(0);
/// Déjà mise en place, en attente du redémarrage.
static PRET: Mutex<Option<PathBuf>> = Mutex::new(None);
static INFO: Mutex<Option<(String, String)>> = Mutex::new(None);

/// Version proposée, s'il y en a une plus récente.
pub fn version() -> Option<String> {
    (ETAT.load(SeqCst) != RIEN).then(|| INFO.lock().unwrap().as_ref().map(|i| i.0.clone())).flatten()
}
/// Avancement du téléchargement en cours.
pub fn progress() -> Option<u8> {
    (ETAT.load(SeqCst) == CHARGE).then(|| PCT.load(SeqCst))
}

fn num(v: &str) -> Option<(u32, u32, u32)> {
    let mut i = v.trim().split('.').map(|x| x.parse().ok());
    let r = (i.next()??, i.next()??, i.next()??);
    i.next().is_none().then_some(r)
}

/// Vérifie peu après le démarrage, puis toutes les trois heures.
pub fn start() {
    spawn(|| {
        std::thread::sleep(Duration::from_secs(3));
        loop {
            check(false);
            std::thread::sleep(Duration::from_secs(3 * 3600));
        }
    });
}
/// Vérification demandée depuis le menu.
pub fn ask() {
    spawn(|| check(true));
}
fn check(asked: bool) {
    if ETAT.load(SeqCst) == CHARGE {
        return;
    }
    let say = |s: &str| {
        if asked {
            post(Msg::MajSay(s.into()))
        }
    };
    let Ok(b) = get(&format!("{BASE}/version.txt"), 4096, |_| {}) else {
        return say("Impossible de vérifier les mises à jour");
    };
    let t = String::from_utf8_lossy(&b).to_string();
    let mut l = t.lines().map(|x| x.trim().to_string());
    let (v, sha) = (l.next().unwrap_or_default(), l.next().unwrap_or_default().to_lowercase());
    let Some(n) = num(&v).filter(|_| sha.len() == 64) else {
        return say("Impossible de vérifier les mises à jour");
    };
    if Some(n) <= num(ICI) {
        return say("Folio est à jour");
    }
    let new = INFO.lock().unwrap().replace((v.clone(), sha)).map(|i| i.0) != Some(v.clone());
    let _ = ETAT.compare_exchange(RIEN, DISPO, SeqCst, SeqCst);
    if new || asked {
        post(Msg::MajSay(format!("Folio {v} est disponible")));
    }
}

/// Télécharge, contrôle et met en place la nouvelle version.
pub fn install() {
    if let Some(p) = PRET.lock().unwrap().clone() {
        return post(Msg::MajOk(p));
    }
    if ETAT.compare_exchange(DISPO, CHARGE, SeqCst, SeqCst).is_err() {
        return;
    }
    PCT.store(0, SeqCst);
    spawn(|| {
        let r = fetch();
        ETAT.store(DISPO, SeqCst);
        post(match r {
            Ok(p) => Msg::MajOk(p),
            Err(e) => Msg::MajErr(e),
        });
    });
}
fn fetch() -> std::result::Result<PathBuf, String> {
    let sha = INFO.lock().unwrap().as_ref().map(|i| i.1.clone()).ok_or("Aucune mise à jour.")?;
    let b = get(&format!("{BASE}/Folio.exe"), 64 << 20, |p| {
        if PCT.swap(p, SeqCst) != p {
            post(Msg::MajTick)
        }
    })
    .map_err(|_| "Le téléchargement a échoué. Vérifiez la connexion Internet.")?;
    if !b.starts_with(b"MZ") || hash(&b).as_deref() != Some(&sha) {
        return Err("Le fichier reçu est incomplet ou pas encore à jour. Réessayez dans quelques minutes.".into());
    }
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    put(&me, &b).map_err(|e| format!("Folio n’a pas pu être remplacé : {e}"))?;
    // Copie installée par « Remplacer l'Explorateur », si on a été lancé d'ailleurs.
    if let Some(i) = crate::install::installed_exe().filter(|i| i.exists() && !i.to_string_lossy().eq_ignore_ascii_case(&me.to_string_lossy())) {
        put(&i, &b).map_err(|e| format!("Folio n’a pas pu être remplacé : {e}"))?;
    }
    *PRET.lock().unwrap() = Some(me.clone());
    Ok(me)
}
/// Un exécutable en marche ne peut pas être écrasé, mais il peut être renommé.
fn put(dst: &Path, b: &[u8]) -> std::io::Result<()> {
    let new = dst.with_extension("new");
    std::fs::write(&new, b)?;
    let old = dst.with_extension("old");
    let r = (|| {
        if old.exists() {
            std::fs::remove_file(&old)?;
        }
        std::fs::rename(dst, &old)?;
        std::fs::rename(&new, dst).inspect_err(|_| {
            let _ = std::fs::rename(&old, dst);
        })
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    r
}
/// Après redémarrage : efface l'ancienne version et note la nouvelle.
pub fn clean() {
    let me = std::env::current_exe().ok();
    for p in [me, crate::install::installed_exe()].into_iter().flatten() {
        let _ = std::fs::remove_file(p.with_extension("old"));
    }
    crate::install::note_version();
}

fn hash(b: &[u8]) -> Option<String> {
    let mut o = [0u8; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, b, &mut o).ok().ok()? };
    Some(o.iter().map(|x| format!("{x:02x}")).collect())
}

struct H(*mut core::ffi::c_void);
impl Drop for H {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}
fn h(p: *mut core::ffi::c_void) -> Result<H> {
    if p.is_null() {
        Err(Error::from_win32())
    } else {
        Ok(H(p))
    }
}
fn get(url: &str, max: usize, mut tick: impl FnMut(u8)) -> Result<Vec<u8>> {
    let bad = || Error::from_hresult(windows::Win32::Foundation::E_FAIL);
    let (tls, rest) = match url.strip_prefix("https://") {
        Some(r) => (true, r),
        None => (false, url.strip_prefix("http://").ok_or_else(bad)?),
    };
    let (host, path) = rest.split_once('/').ok_or_else(bad)?;
    let (host, port) = match host.split_once(':') {
        Some((a, p)) => (a, p.parse().map_err(|_| bad())?),
        None => (host, if tls { 443 } else { 80 }),
    };
    unsafe {
        let s = h(WinHttpOpen(w!("Folio"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, None, None, 0))?;
        WinHttpSetTimeouts(s.0, 10000, 10000, 15000, 30000)?;
        let c = h(WinHttpConnect(s.0, &HSTRING::from(host), port, 0))?;
        let r = h(WinHttpOpenRequest(c.0, w!("GET"), &HSTRING::from(format!("/{path}")), None, None, std::ptr::null(), if tls { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) }))?;
        WinHttpSendRequest(r.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(r.0, std::ptr::null_mut())?;
        let ask = |q: u32| {
            let (mut v, mut n) = (0u32, 4u32);
            WinHttpQueryHeaders(r.0, q | WINHTTP_QUERY_FLAG_NUMBER, None, Some(&mut v as *mut _ as _), &mut n, std::ptr::null_mut()).ok().map(|_| v)
        };
        if ask(WINHTTP_QUERY_STATUS_CODE) != Some(200) {
            return Err(bad());
        }
        let total = ask(WINHTTP_QUERY_CONTENT_LENGTH).unwrap_or(0) as usize;
        let mut out = Vec::with_capacity(total.min(max));
        let mut b = vec![0u8; 32768];
        loop {
            let mut n = 0;
            WinHttpReadData(r.0, b.as_mut_ptr() as _, b.len() as u32, &mut n)?;
            if n == 0 {
                break;
            }
            out.extend_from_slice(&b[..n as usize]);
            if out.len() > max {
                return Err(bad());
            }
            if total > 0 {
                tick((out.len() * 100 / total).min(100) as u8)
            }
        }
        if total > 0 && out.len() != total {
            return Err(bad());
        }
        Ok(out)
    }
}
