//! Miniatures, aperçus et fond d'écran, décodés hors du fil d'interface.
use crate::bus::*;
use crate::fs::*;
use std::collections::VecDeque;
use std::sync::{Condvar, Mutex};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub struct Req {
    pub path: String,
    pub px: u16,
    pub icon: bool,
    pub wic: bool,
}
static Q: Mutex<VecDeque<Req>> = Mutex::new(VecDeque::new());
static CV: Condvar = Condvar::new();

/// Les dernières demandes (éléments visibles) passent en premier.
pub fn request(q: Req) -> Option<Req> {
    let mut l = Q.lock().unwrap();
    l.push_front(q);
    let old = if l.len() > 500 { l.pop_back() } else { None };
    drop(l);
    CV.notify_one();
    old
}
pub fn start_workers() {
    let n = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(2, 6);
    for _ in 0..n {
        spawn(|| {
            com_init();
            loop {
                let q = {
                    let mut l = Q.lock().unwrap();
                    loop {
                        if let Some(q) = l.pop_front() {
                            break q;
                        }
                        l = CV.wait(l).unwrap();
                    }
                };
                let img = shell_image(&q.path, q.px as i32, q.icon).or_else(|| if q.wic { decode(&q.path, q.px as u32).map(|x| x.0) } else { None });
                post(Msg::Thumb { path: q.path, px: q.px, img });
            }
        });
    }
}

pub fn shell_image(path: &str, px: i32, icon: bool) -> Option<Img> {
    unsafe {
        let f: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
        let fl = if icon { SIIGBF_ICONONLY } else { SIIGBF_THUMBNAILONLY };
        let b = f.GetImage(SIZE { cx: px, cy: px }, fl | SIIGBF_BIGGERSIZEOK).ok()?;
        let r = hbitmap(b);
        let _ = DeleteObject(b);
        let mut i = r?;
        // Résultats vides ou minuscules : mieux vaut notre propre icône.
        if (i.w < 16 && i.h < 16) || i.d.chunks_exact(4).all(|p| p[..3] == [0, 0, 0]) {
            return None;
        }
        // Réduit si le système a renvoyé beaucoup plus grand.
        while i.w as i32 >= px * 2 && i.h >= 2 {
            i = halve(i);
        }
        Some(i)
    }
}
fn halve(i: Img) -> Img {
    let (w, h) = (i.w / 2, i.h / 2);
    let mut d = vec![0u8; (w * h * 4) as usize];
    let s = i.w as usize * 4;
    for y in 0..h as usize {
        for x in 0..w as usize {
            for c in 0..4 {
                let p = y * 2 * s + x * 8 + c;
                let v = i.d[p] as u32 + i.d[p + 4] as u32 + i.d[p + s] as u32 + i.d[p + s + 4] as u32;
                d[(y * w as usize + x) * 4 + c] = ((v + 2) / 4) as u8;
            }
        }
    }
    Img { w, h, d }
}

unsafe fn hbitmap(b: HBITMAP) -> Option<Img> {
    let mut bm = BITMAP::default();
    if GetObjectW(b, std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as _)) == 0 {
        return None;
    }
    let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
    let mut bi = BITMAPINFO::default();
    bi.bmiHeader = BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() };
    let mut d = vec![0u8; (w * h * 4) as usize];
    let dc = GetDC(None);
    let n = GetDIBits(dc, b, 0, h as u32, Some(d.as_mut_ptr() as _), &mut bi, DIB_RGB_COLORS);
    ReleaseDC(None, dc);
    if n == 0 {
        return None;
    }
    if d.chunks_exact(4).all(|p| p[3] == 0) {
        d.chunks_exact_mut(4).for_each(|p| p[3] = 255);
    } else if d.chunks_exact(4).any(|p| p[0] > p[3] || p[1] > p[3] || p[2] > p[3]) {
        // Alpha non prémultiplié.
        for p in d.chunks_exact_mut(4) {
            for c in 0..3 {
                p[c] = (p[c] as u32 * p[3] as u32 / 255) as u8;
            }
        }
    }
    Some(Img { w: w as u32, h: h as u32, d })
}

/// Décode une image en la limitant à `max` pixels. Renvoie aussi la taille d'origine.
pub fn decode(path: &str, max: u32) -> Option<(Img, u32, u32)> {
    unsafe {
        let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let dec = f.CreateDecoderFromFilename(&HSTRING::from(path), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).ok()?;
        let fr = dec.GetFrame(0).ok()?;
        let (mut w, mut h) = (0, 0);
        fr.GetSize(&mut w, &mut h).ok()?;
        if w == 0 || h == 0 {
            return None;
        }
        let mut src: IWICBitmapSource = fr.cast().ok()?;
        // Orientation EXIF des photos.
        let mut rot = WICBitmapTransformRotate0;
        if let Ok(m) = fr.GetMetadataQueryReader() {
            let mut v = windows::core::PROPVARIANT::default();
            if m.GetMetadataByName(w!("/app1/ifd/{ushort=274}"), &mut v).is_ok() {
                rot = match u16::try_from(&v).unwrap_or(1) {
                    3 => WICBitmapTransformRotate180,
                    6 => WICBitmapTransformRotate90,
                    8 => WICBitmapTransformRotate270,
                    _ => rot,
                };
            }
        }
        let k = (max as f32 / w.max(h) as f32).min(1.0);
        let (mut tw, mut th) = (((w as f32 * k).round() as u32).max(1), ((h as f32 * k).round() as u32).max(1));
        if k < 1.0 {
            let s = f.CreateBitmapScaler().ok()?;
            s.Initialize(&src, tw, th, WICBitmapInterpolationModeFant).ok()?;
            src = s.cast().ok()?;
        }
        let c = f.CreateFormatConverter().ok()?;
        c.Initialize(&src, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        src = c.cast().ok()?;
        if rot != WICBitmapTransformRotate0 {
            // Le retournement lit dans le désordre : on matérialise d'abord l'image.
            let bmp = f.CreateBitmapFromSource(&src, WICBitmapCacheOnLoad).ok()?;
            let r = f.CreateBitmapFlipRotator().ok()?;
            r.Initialize(&bmp, rot).ok()?;
            src = r.cast().ok()?;
            if rot != WICBitmapTransformRotate180 {
                std::mem::swap(&mut tw, &mut th);
                std::mem::swap(&mut w, &mut h);
            }
        }
        let mut d = vec![0u8; (tw * th * 4) as usize];
        src.CopyPixels(std::ptr::null(), tw * 4, &mut d).ok()?;
        Some((Img { w: tw, h: th, d }, w, h))
    }
}

/// Aperçu grande taille pour Coup d'œil et la vue Galerie.
pub fn load_preview(path: String, kind: Kind) {
    spawn(move || {
        com_init();
        let data = (|| {
            match kind {
                Kind::Image => {
                    if let Some((i, w, h)) = decode(&path, 2200) {
                        return Preview::Image(i, w, h);
                    }
                }
                Kind::Text | Kind::Code => {
                    use std::io::Read;
                    if let Ok(f) = std::fs::File::open(long(&path)) {
                        let mut b = vec![];
                        let _ = f.take(48 << 10).read_to_end(&mut b);
                        let s = if b.starts_with(&[0xFF, 0xFE]) {
                            String::from_utf16_lossy(&b[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())
                        } else {
                            let b = b.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(&b);
                            match std::str::from_utf8(b) {
                                Ok(s) => s.to_string(),
                                // Coupure au milieu d'un caractère UTF-8, sinon Latin-1.
                                Err(e) if e.valid_up_to() + 4 > b.len() => String::from_utf8_lossy(&b[..e.valid_up_to()]).into(),
                                Err(_) => b.iter().map(|c| *c as char).collect(),
                            }
                        };
                        let t: String = s.lines().take(400).map(|l| l.chars().take(400).collect::<String>() + "\n").collect();
                        return Preview::Text(t.replace('\t', "    "));
                    }
                }
                _ => {}
            }
            let thumb = matches!(kind, Kind::Image | Kind::Video | Kind::Pdf | Kind::Doc | Kind::Sheet | Kind::Slides | Kind::Font | Kind::Audio | Kind::Other);
            if thumb {
                if let Some(i) = shell_image(&path, 1024, false) {
                    let (w, h) = (i.w, i.h);
                    return Preview::Image(i, w, h);
                }
            }
            Preview::None
        })();
        post(Msg::Preview { path, data });
    });
}

/// Fond d'écran réduit et flouté, pour la translucidité de la barre latérale.
pub fn load_wallpaper() {
    spawn(|| unsafe {
        com_init();
        let mut b = [0u16; 1024];
        let _ = SystemParametersInfoW(SPI_GETDESKWALLPAPER, b.len() as u32, Some(b.as_mut_ptr() as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        let p = from_wide(&b);
        let img = if p.is_empty() { None } else { decode(&p, 160).map(|x| x.0) };
        let mut i = img.unwrap_or_else(|| {
            let c = GetSysColor(COLOR_DESKTOP);
            Img { w: 16, h: 9, d: [(c >> 16) as u8, (c >> 8) as u8, c as u8, 255].repeat(16 * 9) }
        });
        let (w, h) = (i.w as usize, i.h as usize);
        for _ in 0..3 {
            for hz in [true, false] {
                let src = i.d.clone();
                let k = 5isize;
                for y in 0..h as isize {
                    for x in 0..w as isize {
                        for c in 0..3 {
                            let mut s = 0u32;
                            for o in -k..=k {
                                let (px, py) = if hz { ((x + o).clamp(0, w as isize - 1), y) } else { (x, (y + o).clamp(0, h as isize - 1)) };
                                s += src[(py as usize * w + px as usize) * 4 + c] as u32;
                            }
                            i.d[(y as usize * w + x as usize) * 4 + c] = (s / (2 * k as u32 + 1)) as u8;
                        }
                    }
                }
            }
        }
        // Saturation légèrement renforcée, comme la « vibrancy » de macOS.
        for p in i.d.chunks_exact_mut(4) {
            let l = (p[0] as f32 * 0.11 + p[1] as f32 * 0.59 + p[2] as f32 * 0.3).round();
            for c in 0..3 {
                p[c] = (l + (p[c] as f32 - l) * 1.5).clamp(0.0, 255.0) as u8;
            }
            p[3] = 255;
        }
        post(Msg::Wall(i));
    });
}
