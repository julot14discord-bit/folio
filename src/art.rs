//! Dessin des icônes de dossiers, documents et disques (vectoriel, mis en cache par taille).
use crate::fs::Kind;
use crate::gfx::*;
use crate::icons::Ic;

const BACK: &str = "M6 28a8 8 0 0 1 8-8H35c3 0 5.4 1 7.4 3l3 3c1.4 1.4 3 2 5 2H86a8 8 0 0 1 8 8V74H6Z";

pub fn folder(g: &Gfx, n: f32, emblem: Option<Ic>) {
    let k = n / 100.0;
    let q = |x: f32, y: f32, w: f32, h: f32| r(x * k, y * k, w * k, h * k);
    if n >= 40.0 {
        g.shadow(q(8.0, 30.0, 84.0, 54.0), 7.0 * k, 4.0 * k, 1.6 * k, 0.30);
    }
    g.shape(BACK, 0.0, 0.0, k, 20.0, 60.0, rgb(0x58B4EE), rgb(0x3A97DC));
    if n >= 40.0 {
        g.shadow(q(6.0, 35.0, 88.0, 49.0), 8.0 * k, 3.0 * k, -0.6 * k, 0.16);
    }
    g.vgrad(q(6.0, 34.0, 88.0, 50.0), 8.0 * k, rgb(0x8AD9FD), rgb(0x53B4F4));
    if n >= 28.0 {
        // Reflet sur l'arête supérieure, ombre sur l'arête inférieure.
        g.clip(q(0.0, 30.0, 100.0, 10.0));
        g.stroke(q(6.0, 34.0, 88.0, 50.0), 8.0 * k, rgba(0xFFFFFF, 0.55), (0.9 * k).max(0.7));
        g.unclip();
        g.clip(q(0.0, 78.0, 100.0, 10.0));
        g.stroke(q(6.0, 34.0, 88.0, 50.0), 8.0 * k, rgba(0x1C6FB0, 0.28), (0.9 * k).max(0.7));
        g.unclip();
    }
    if let Some(ic) = emblem {
        if n >= 28.0 {
            let s = 30.0 * k;
            let (x, y) = (50.0 * k - s / 2.0, 59.0 * k - s / 2.0);
            g.icon(ic, x, y + 0.9 * k, s, rgba(0xFFFFFF, 0.45), 2.9 * k);
            g.icon(ic, x, y, s, rgba(0x2B86C9, 0.95), 2.9 * k);
        }
    }
}

pub fn kind_style(kd: Kind) -> (Ic, C) {
    match kd {
        Kind::Image => (Ic::Image, rgb(0x34A853)),
        Kind::Video => (Ic::Film, rgb(0x7E57F2)),
        Kind::Audio => (Ic::Music, rgb(0xFA2D55)),
        Kind::Pdf => (Ic::FileText, rgb(0xE5342B)),
        Kind::Doc => (Ic::FileText, rgb(0x2B7CE9)),
        Kind::Sheet => (Ic::FileSpreadsheet, rgb(0x1E9E57)),
        Kind::Slides => (Ic::Presentation, rgb(0xF08A24)),
        Kind::Text => (Ic::FileText, rgb(0x8E8E93)),
        Kind::Code => (Ic::Code, rgb(0x3B82C4)),
        Kind::Archive => (Ic::Archive, rgb(0xB08947)),
        Kind::Exe | Kind::App => (Ic::AppWindow, rgb(0x5B6B7F)),
        Kind::Link => (Ic::Link, rgb(0x5B6B7F)),
        Kind::Font => (Ic::Type, rgb(0x3C3C43)),
        Kind::Disk => (Ic::Disc, rgb(0x6E7683)),
        _ => (Ic::File, rgb(0xA0A4AB)),
    }
}

pub fn doc(g: &Gfx, n: f32, kd: Kind, ext: &str) {
    let k = n / 100.0;
    let q = |x: f32, y: f32, w: f32, h: f32| r(x * k, y * k, w * k, h * k);
    // Deux ombres : le coin replié doit rester transparent.
    let b = (3.4 * k).max(1.2);
    g.shadow(q(17.0, 7.0, 42.0, 60.0), 6.0 * k, b, 0.6 * k, 0.24);
    g.shadow(q(17.0, 31.0, 66.0, 62.0), 6.0 * k, b, 1.2 * k, 0.32);
    const P: &str = "M23 7H61L83 29V87a6 6 0 0 1-6 6H23a6 6 0 0 1-6-6V13a6 6 0 0 1 6-6Z";
    const FOLD: &str = "M61 7L83 29H67a6 6 0 0 1-6-6Z";
    g.shape(P, 0.0, 0.0, k, 7.0, 93.0, rgb(0xFFFFFF), rgb(0xF3F4F6));
    g.shape(FOLD, 0.0, 0.0, k, 7.0, 29.0, rgb(0xE9EBEE), rgb(0xD5D9DE));
    let (ic, col) = kind_style(kd);
    if n < 30.0 {
        // Petite taille : quelques lignes teintées suffisent à reconnaître le type.
        let lw = (6.0 * k).max(1.0);
        for (i, w) in [40.0, 40.0, 26.0].iter().enumerate() {
            g.rrect(r(30.0 * k, (45.0 + 14.0 * i as f32) * k, w * k, lw), lw / 2.0, col.fade(0.85));
        }
        return;
    }
    if matches!(kd, Kind::Text | Kind::Doc) {
        for (i, w) in [32.0, 46.0, 46.0, 46.0, 28.0].iter().enumerate() {
            g.rrect(q(27.0, 27.0 + 8.6 * i as f32, *w, 3.0), 1.5 * k, if i == 0 { col.fade(0.9) } else { rgba(0x8E8E93, 0.38) });
        }
    } else {
        let s = 32.0 * k;
        g.icon(ic, 50.0 * k - s / 2.0, 48.0 * k - s / 2.0, s, col, 2.9 * k);
    }
    if !ext.is_empty() && ext.len() <= 6 {
        g.text(&ext.to_uppercase(), F::Semi, (11.0 * k * 10.0).floor() / 10.0, q(17.0, 73.0, 66.0, 14.0), Al::C, rgb(0x8A8D93));
    }
}

pub fn drive(g: &Gfx, n: f32, removable: bool) {
    let k = n / 100.0;
    let q = |x: f32, y: f32, w: f32, h: f32| r(x * k, y * k, w * k, h * k);
    g.shadow(q(14.0, 20.0, 72.0, 62.0), 9.0 * k, 4.0 * k, 2.0 * k, 0.34);
    g.vgrad(q(12.0, 17.0, 76.0, 66.0), 10.0 * k, rgb(0xF4F5F7), rgb(0xB9BEC6));
    g.stroke(q(12.0, 17.0, 76.0, 66.0), 10.0 * k, rgba(0xFFFFFF, 0.8), 1.0 * k);
    g.vgrad(q(12.0, 64.0, 76.0, 19.0), 8.0 * k, rgb(0x9DA3AD), rgb(0x80868F));
    g.circle(79.0 * k, 73.5 * k, 2.3 * k, rgb(0x63E07B));
    let s = 30.0 * k;
    g.icon(if removable { Ic::Usb } else { Ic::HardDrive }, 50.0 * k - s / 2.0, 41.0 * k - s / 2.0, s, rgb(0x7C828C), 2.4 * k);
}
