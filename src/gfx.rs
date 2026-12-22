//! Moteur de rendu : Direct3D 11 + Direct2D + DirectWrite, une chaîne d'échange par fenêtre.
use crate::icons::{Ic, PATHS};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use windows::core::*;
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct R {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
pub const fn r(x: f32, y: f32, w: f32, h: f32) -> R {
    R { x, y, w, h }
}
impl R {
    pub fn has(&self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn inset(&self, d: f32) -> R {
        r(self.x + d, self.y + d, self.w - 2.0 * d, self.h - 2.0 * d)
    }
    pub fn hits(&self, o: &R) -> bool {
        self.x < o.right() && o.x < self.right() && self.y < o.bottom() && o.y < self.bottom()
    }
    pub fn cx(&self) -> f32 {
        self.x + self.w / 2.0
    }
    pub fn cy(&self) -> f32 {
        self.y + self.h / 2.0
    }
    fn d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F { left: self.x, top: self.y, right: self.x + self.w, bottom: self.y + self.h }
    }
    pub fn lerp(&self, o: &R, t: f32) -> R {
        let l = |a: f32, b: f32| a + (b - a) * t;
        r(l(self.x, o.x), l(self.y, o.y), l(self.w, o.w), l(self.h, o.h))
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct C {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}
pub const fn rgb(v: u32) -> C {
    rgba(v, 1.0)
}
pub const fn rgba(v: u32, a: f32) -> C {
    C { r: ((v >> 16) & 255) as f32 / 255.0, g: ((v >> 8) & 255) as f32 / 255.0, b: (v & 255) as f32 / 255.0, a }
}
impl C {
    pub fn fade(self, k: f32) -> C {
        C { a: self.a * k, ..self }
    }
    pub fn mix(self, o: C, t: f32) -> C {
        let l = |a: f32, b: f32| a + (b - a) * t;
        C { r: l(self.r, o.r), g: l(self.g, o.g), b: l(self.b, o.b), a: l(self.a, o.a) }
    }
    fn d2d(self) -> D2D1_COLOR_F {
        D2D1_COLOR_F { r: self.r, g: self.g, b: self.b, a: self.a }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum F {
    Reg,
    Med,
    Semi,
    Disp,
}
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Al {
    L,
    C,
    R,
}

#[derive(PartialEq, Eq, Hash, Clone)]
struct TKey {
    s: Box<str>,
    f: F,
    sz: u16,
    al: Al,
    w: u32,
    lines: u8,
}
pub struct Layout {
    pub l: IDWriteTextLayout,
    pub w: f32,
    pub h: f32,
    pub lines: u32,
}

#[derive(Clone)]
pub struct Bmp {
    pub b: ID2D1Bitmap1,
    pub w: f32,
    pub h: f32,
}

/// Ressources partagées entre toutes les fenêtres.
pub struct Shared {
    d3d: ID3D11Device,
    d2f: ID2D1Factory1,
    d2d: ID2D1Device,
    /// Contexte auxiliaire commun à toutes les fenêtres, et son pinceau.
    ax: (ID2D1DeviceContext, ID2D1SolidColorBrush),
    dw: IDWriteFactory5,
    fonts: Option<IDWriteFontCollection1>,
    round: ID2D1StrokeStyle1,
    formats: RefCell<HashMap<(F, u16, Al, bool), IDWriteTextFormat>>,
    texts: RefCell<HashMap<TKey, Rc<Layout>>>,
    icons: RefCell<HashMap<Ic, ID2D1PathGeometry1>>,
    paths: RefCell<HashMap<&'static str, ID2D1PathGeometry1>>,
    shadows: RefCell<HashMap<(u16, u16), Bmp>>,
}

pub struct Dev(pub ID3D11Device);
unsafe impl Send for Dev {}

/// Création du périphérique GPU ; faite dans un fil séparé au démarrage car c'est l'étape la plus lente.
pub fn create_device() -> Result<Dev> {
    unsafe {
        let mut err = Error::from_win32();
        for ty in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
            let mut d = None;
            match D3D11CreateDevice(None, ty, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut d), None, None) {
                Ok(()) => return Ok(Dev(d.unwrap())),
                Err(e) => err = e,
            }
        }
        Err(err)
    }
}

static FONTS: [&[u8]; 4] = [
    include_bytes!("../assets/Inter-Regular.ttf"),
    include_bytes!("../assets/Inter-Medium.ttf"),
    include_bytes!("../assets/Inter-SemiBold.ttf"),
    include_bytes!("../assets/InterDisplay-SemiBold.ttf"),
];

fn load_fonts(dw: &IDWriteFactory5) -> Result<IDWriteFontCollection1> {
    unsafe {
        let loader = dw.CreateInMemoryFontFileLoader()?;
        dw.RegisterFontFileLoader(&loader)?;
        let b = dw.CreateFontSetBuilder()?;
        for f in FONTS {
            let file = loader.CreateInMemoryFontFileReference(dw, f.as_ptr() as _, f.len() as u32, None)?;
            b.AddFontFile(&file)?;
        }
        let set = b.CreateFontSet()?;
        let col = dw.CreateFontCollectionFromFontSet(&set)?;
        let (mut i, mut ok) = (0u32, BOOL(0));
        col.FindFamilyName(w!("Inter"), &mut i, &mut ok)?;
        if !ok.as_bool() {
            return Err(E_FAIL.into());
        }
        Ok(col)
    }
}

impl Shared {
    pub fn new(dev: Dev) -> Result<Rc<Shared>> {
        unsafe {
            let d3d = dev.0;
            let dxgi: IDXGIDevice1 = d3d.cast()?;
            let _ = dxgi.SetMaximumFrameLatency(1);
            let d2f: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let d2d = d2f.CreateDevice(&dxgi)?;
            let ax = d2d.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            ax.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let axb = ax.CreateSolidColorBrush(&rgb(0).d2d(), None)?;
            let dw: IDWriteFactory5 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let fonts = load_fonts(&dw).ok();
            let round = d2f.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES1 {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    dashCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    miterLimit: 10.0,
                    ..Default::default()
                },
                None,
            )?;
            Ok(Rc::new(Shared {
                d3d,
                d2f,
                d2d,
                ax: (ax, axb),
                dw,
                fonts,
                round,
                formats: Default::default(),
                texts: Default::default(),
                icons: Default::default(),
                paths: Default::default(),
                shadows: Default::default(),
            }))
        }
    }

    fn format(&self, f: F, sz: u16, al: Al, wrap: bool) -> IDWriteTextFormat {
        if let Some(x) = self.formats.borrow().get(&(f, sz, al, wrap)) {
            return x.clone();
        }
        unsafe {
            let (mut fam, mut wg) = match f {
                F::Reg => (w!("Inter"), DWRITE_FONT_WEIGHT_NORMAL),
                F::Med => (w!("Inter"), DWRITE_FONT_WEIGHT_MEDIUM),
                F::Semi => (w!("Inter"), DWRITE_FONT_WEIGHT_SEMI_BOLD),
                F::Disp => (w!("Inter Display"), DWRITE_FONT_WEIGHT_SEMI_BOLD),
            };
            if self.fonts.is_none() {
                fam = w!("Segoe UI");
                if f == F::Med {
                    wg = DWRITE_FONT_WEIGHT_NORMAL;
                }
            }
            let col: Option<IDWriteFontCollection> = self.fonts.as_ref().and_then(|c| c.cast().ok());
            let t = self
                .dw
                .CreateTextFormat(fam, col.as_ref(), wg, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, sz as f32 / 10.0, w!("fr-FR"))
                .expect("CreateTextFormat");
            let _ = t.SetTextAlignment(match al {
                Al::L => DWRITE_TEXT_ALIGNMENT_LEADING,
                Al::C => DWRITE_TEXT_ALIGNMENT_CENTER,
                Al::R => DWRITE_TEXT_ALIGNMENT_TRAILING,
            });
            let _ = t.SetWordWrapping(if wrap { DWRITE_WORD_WRAPPING_WRAP } else { DWRITE_WORD_WRAPPING_NO_WRAP });
            if !wrap {
                if let Ok(sign) = self.dw.CreateEllipsisTrimmingSign(&t) {
                    let tr = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
                    let _ = t.SetTrimming(&tr, &sign);
                }
            }
            self.formats.borrow_mut().insert((f, sz, al, wrap), t.clone());
            t
        }
    }

    fn make_layout(&self, s: &str, f: F, sz: f32, al: Al, w: f32, wrap: bool) -> Layout {
        unsafe {
            let u: Vec<u16> = s.encode_utf16().collect();
            let l = self.dw.CreateTextLayout(&u, &self.format(f, (sz * 10.0) as u16, al, wrap), w.max(0.0), 100000.0).expect("CreateTextLayout");
            let mut m = DWRITE_TEXT_METRICS::default();
            let _ = l.GetMetrics(&mut m);
            Layout { l, w: m.widthIncludingTrailingWhitespace, h: m.height, lines: m.lineCount }
        }
    }

    /// Largeur d'un texte sur une ligne, espaces de fin compris.
    pub fn advance(&self, s: &str, f: F, sz: f32) -> f32 {
        self.make_layout(s, f, sz, Al::L, 20000.0, false).w
    }

    /// Mise en page mise en cache. `lines` = 1 : points de suspension à droite ;
    /// 2 : retour à la ligne avec coupe au milieu, comme sous macOS ; 0 : illimité.
    pub fn layout(&self, s: &str, f: F, sz: f32, al: Al, w: f32, lines: u8) -> Rc<Layout> {
        let key = TKey { s: s.into(), f, sz: (sz * 10.0) as u16, al, w: (w * 2.0) as u32, lines };
        if let Some(l) = self.texts.borrow().get(&key) {
            return l.clone();
        }
        let mut lay = self.make_layout(s, f, sz, al, w, lines != 1);
        if lines > 1 && lay.lines > lines as u32 {
            let ch: Vec<char> = s.chars().collect();
            let n = ch.len();
            let tail = 9.min(n / 3);
            let end: String = ch[n - tail..].iter().collect();
            let (mut lo, mut hi) = (1usize, n - tail);
            while lo < hi {
                let mid = (lo + hi + 1) / 2;
                let t: String = ch[..mid].iter().collect::<String>().trim_end().to_string() + "…" + &end;
                if self.make_layout(&t, f, sz, al, w, true).lines <= lines as u32 {
                    lo = mid
                } else {
                    hi = mid - 1
                }
            }
            let t: String = ch[..lo].iter().collect::<String>().trim_end().to_string() + "…" + &end;
            lay = self.make_layout(&t, f, sz, al, w, true);
        }
        let rc = Rc::new(lay);
        let mut m = self.texts.borrow_mut();
        if m.len() > 8000 {
            m.clear();
        }
        m.insert(key, rc.clone());
        rc
    }

    pub fn measure(&self, s: &str, f: F, sz: f32) -> f32 {
        self.layout(s, f, sz, Al::L, 4000.0, 1).w
    }

    fn path(&self, d: &str) -> ID2D1PathGeometry1 {
        unsafe {
            let g = self.d2f.CreatePathGeometry().expect("geom");
            let s = g.Open().expect("sink");
            s.SetFillMode(D2D1_FILL_MODE_WINDING);
            svg_path(d, &s);
            let _ = s.Close();
            g
        }
    }

    pub fn trim(&self) {
        self.texts.borrow_mut().clear();
    }
}

/// Interprète un chemin SVG (les arcs sont convertis en courbes de Bézier).
unsafe fn svg_path(d: &str, s: &ID2D1GeometrySink) {
    let b = d.as_bytes();
    let mut i = 0;
    let mut cmd = b'M';
    let (mut x, mut y, mut sx, mut sy) = (0f32, 0f32, 0f32, 0f32);
    let mut open = false;
    let p = |x: f32, y: f32| D2D_POINT_2F { x, y };
    fn skip(b: &[u8], i: &mut usize) {
        while *i < b.len() && (b[*i] == b' ' || b[*i] == b',' || b[*i] == b'\n') {
            *i += 1
        }
    }
    fn num(b: &[u8], i: &mut usize) -> f32 {
        skip(b, i);
        let st = *i;
        if *i < b.len() && (b[*i] == b'-' || b[*i] == b'+') {
            *i += 1
        }
        let mut dot = false;
        while *i < b.len() {
            match b[*i] {
                b'0'..=b'9' => {}
                b'.' if !dot => dot = true,
                b'e' => {
                    *i += 1;
                }
                _ => break,
            }
            *i += 1;
        }
        std::str::from_utf8(&b[st..*i]).ok().and_then(|s| s.parse().ok()).unwrap_or(0.0)
    }
    fn flag(b: &[u8], i: &mut usize) -> bool {
        skip(b, i);
        let v = b.get(*i) == Some(&b'1');
        *i += 1;
        v
    }
    loop {
        skip(b, &mut i);
        if i >= b.len() {
            break;
        }
        if b[i].is_ascii_alphabetic() {
            cmd = b[i];
            i += 1;
        }
        let rel = cmd.is_ascii_lowercase();
        let (ox, oy) = if rel { (x, y) } else { (0.0, 0.0) };
        let up = cmd.to_ascii_uppercase();
        if up == b'M' {
            if open {
                s.EndFigure(D2D1_FIGURE_END_OPEN);
            }
            x = ox + num(b, &mut i);
            y = oy + num(b, &mut i);
            sx = x;
            sy = y;
            s.BeginFigure(p(x, y), D2D1_FIGURE_BEGIN_FILLED);
            open = true;
            cmd = if rel { b'l' } else { b'L' };
            continue;
        }
        if up == b'Z' {
            if open {
                s.EndFigure(D2D1_FIGURE_END_CLOSED);
                open = false;
            }
            x = sx;
            y = sy;
            continue;
        }
        if !open {
            s.BeginFigure(p(x, y), D2D1_FIGURE_BEGIN_FILLED);
            open = true;
        }
        match up {
            b'L' => {
                x = ox + num(b, &mut i);
                y = oy + num(b, &mut i);
                s.AddLine(p(x, y));
            }
            b'H' => {
                x = ox + num(b, &mut i);
                s.AddLine(p(x, y));
            }
            b'V' => {
                y = oy + num(b, &mut i);
                s.AddLine(p(x, y));
            }
            b'C' => {
                let v: [f32; 6] = std::array::from_fn(|_| num(b, &mut i));
                s.AddBezier(&D2D1_BEZIER_SEGMENT { point1: p(ox + v[0], oy + v[1]), point2: p(ox + v[2], oy + v[3]), point3: p(ox + v[4], oy + v[5]) });
                x = ox + v[4];
                y = oy + v[5];
            }
            b'A' => {
                let (mut rx, mut ry) = (num(b, &mut i).abs(), num(b, &mut i).abs());
                let phi = num(b, &mut i).to_radians();
                let large = flag(b, &mut i);
                let sweep = flag(b, &mut i);
                let (ex, ey) = (ox + num(b, &mut i), oy + num(b, &mut i));
                let (sn, cs) = phi.sin_cos();
                let (dx, dy) = ((x - ex) / 2.0, (y - ey) / 2.0);
                let (x1, y1) = (cs * dx + sn * dy, -sn * dx + cs * dy);
                let l = (x1 * x1) / (rx * rx) + (y1 * y1) / (ry * ry);
                if l > 1.0 {
                    rx *= l.sqrt();
                    ry *= l.sqrt();
                }
                let n = rx * rx * ry * ry - rx * rx * y1 * y1 - ry * ry * x1 * x1;
                let dn = rx * rx * y1 * y1 + ry * ry * x1 * x1;
                let mut k = if dn > 0.0 { (n.max(0.0) / dn).sqrt() } else { 0.0 };
                if large == sweep {
                    k = -k
                }
                let (cxp, cyp) = (k * rx * y1 / ry, -k * ry * x1 / rx);
                let (cx, cy) = (cs * cxp - sn * cyp + (x + ex) / 2.0, sn * cxp + cs * cyp + (y + ey) / 2.0);
                let a0 = ((y1 - cyp) / ry).atan2((x1 - cxp) / rx);
                let a1 = ((-y1 - cyp) / ry).atan2((-x1 - cxp) / rx);
                let mut da = a1 - a0;
                let tau = std::f32::consts::TAU;
                if sweep && da < 0.0 {
                    da += tau
                }
                if !sweep && da > 0.0 {
                    da -= tau
                }
                let segs = (da.abs() / (tau / 4.0) - 0.001).ceil().max(1.0) as usize;
                let st = da / segs as f32;
                let t = 4.0 / 3.0 * (st / 4.0).tan();
                let pt = |ca: f32, sa: f32| p(cx + cs * rx * ca - sn * ry * sa, cy + sn * rx * ca + cs * ry * sa);
                for j in 0..segs {
                    let a = a0 + st * j as f32;
                    let e = a + st;
                    let (s0, c0) = a.sin_cos();
                    let (s1, c1) = e.sin_cos();
                    let end = if j + 1 == segs { p(ex, ey) } else { pt(c1, s1) };
                    s.AddBezier(&D2D1_BEZIER_SEGMENT { point1: pt(c0 - t * s0, s0 + t * c0), point2: pt(c1 + t * s1, s1 - t * c1), point3: end });
                }
                x = ex;
                y = ey;
            }
            _ => break,
        }
    }
    if open {
        s.EndFigure(D2D1_FIGURE_END_OPEN);
    }
}

fn props(target: bool, dpi: f32) -> D2D1_BITMAP_PROPERTIES1 {
    D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
        dpiX: dpi,
        dpiY: dpi,
        bitmapOptions: if target { D2D1_BITMAP_OPTIONS_TARGET } else { D2D1_BITMAP_OPTIONS_NONE },
        colorContext: std::mem::ManuallyDrop::new(None),
    }
}

/// Surfaces hors écran redimensionnées avec la fenêtre.
struct Surf {
    content: ID2D1Bitmap1,
    scene: ID2D1Bitmap1,
    half: ID2D1Bitmap1,
    quart: ID2D1Bitmap1,
    eighth: ID2D1Bitmap1,
    tmp: ID2D1Bitmap1,
    out: [ID2D1Bitmap1; 2],
    brush: [ID2D1BitmapBrush1; 2],
}

pub struct Gfx {
    pub sh: Rc<Shared>,
    dcs: [ID2D1DeviceContext; 2],
    /// 1 : contexte auxiliaire, pour dessiner une icône sans perturber l'image en cours.
    aux: Cell<usize>,
    /// Absente pour une fenêtre translucide, relue puis composée par Windows.
    sc: Option<IDXGISwapChain1>,
    layer: RefCell<Option<(ID3D11Texture2D, ID3D11Texture2D)>>,
    back: RefCell<Option<ID2D1Bitmap1>>,
    surf: RefCell<Option<Surf>>,
    solid: [ID2D1SolidColorBrush; 2],
    pub px: Cell<(u32, u32)>,
    pub scale: Cell<f32>,
    pub wall: RefCell<Option<(ID2D1BitmapBrush1, f32, f32)>>,
    base: Cell<Matrix3x2>,
}

pub const IDENT: Matrix3x2 = Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: 0.0, M32: 0.0 };

#[derive(Clone, Copy, PartialEq)]
pub enum Tgt {
    Content,
    Scene,
    Back,
}

impl Gfx {
    pub fn new(sh: Rc<Shared>, hwnd: HWND, w: u32, h: u32, scale: f32) -> Result<Gfx> {
        unsafe {
            let dc = sh.d2d.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let dxgi: IDXGIDevice1 = sh.d3d.cast()?;
            let fac: IDXGIFactory2 = dxgi.GetAdapter()?.GetParent()?;
            let mut d = DXGI_SWAP_CHAIN_DESC1 {
                Width: w.max(1),
                Height: h.max(1),
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_NONE,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                ..Default::default()
            };
            let sc = match fac.CreateSwapChainForHwnd(&sh.d3d, hwnd, &d, None, None) {
                Ok(s) => s,
                Err(_) => {
                    d.Scaling = DXGI_SCALING_STRETCH;
                    d.SwapEffect = DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL;
                    fac.CreateSwapChainForHwnd(&sh.d3d, hwnd, &d, None, None)?
                }
            };
            let _ = fac.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER | DXGI_MWA_NO_WINDOW_CHANGES);
            Gfx::build(sh, dc, Some(sc), w, h, scale)
        }
    }
    /// Surface transparente, à relire avec `read`.
    pub fn layer(sh: Rc<Shared>, w: u32, h: u32, scale: f32) -> Result<Gfx> {
        unsafe {
            let dc = sh.d2d.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            Gfx::build(sh, dc, None, w, h, scale)
        }
    }
    fn build(sh: Rc<Shared>, dc: ID2D1DeviceContext, sc: Option<IDXGISwapChain1>, w: u32, h: u32, scale: f32) -> Result<Gfx> {
        unsafe {
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let (ax, axb) = sh.ax.clone();
            let solid = [dc.CreateSolidColorBrush(&rgb(0).d2d(), None)?, axb];
            let g = Gfx {
                sh,
                dcs: [dc, ax],
                aux: Cell::new(0),
                sc,
                layer: Default::default(),
                back: Default::default(),
                surf: Default::default(),
                solid,
                px: Cell::new((w.max(1), h.max(1))),
                scale: Cell::new(scale),
                wall: Default::default(),
                base: Cell::new(IDENT),
            };
            g.make_targets()?;
            Ok(g)
        }
    }

    fn make_targets(&self) -> Result<()> {
        unsafe {
            let dpi = 96.0 * self.scale.get();
            let surf: IDXGISurface = match &self.sc {
                Some(s) => s.GetBuffer(0)?,
                None => {
                    let mut d = D3D11_TEXTURE2D_DESC {
                        Width: self.px.get().0,
                        Height: self.px.get().1,
                        MipLevels: 1,
                        ArraySize: 1,
                        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                        BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                        ..Default::default()
                    };
                    let (mut a, mut b) = (None, None);
                    self.sh.d3d.CreateTexture2D(&d, None, Some(&mut a))?;
                    d.Usage = D3D11_USAGE_STAGING;
                    d.BindFlags = 0;
                    d.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
                    self.sh.d3d.CreateTexture2D(&d, None, Some(&mut b))?;
                    let (Some(a), Some(b)) = (a, b) else { return Err(E_FAIL.into()) };
                    let s = a.cast()?;
                    *self.layer.borrow_mut() = Some((a, b));
                    s
                }
            };
            let mut p = props(true, dpi);
            p.bitmapOptions = D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW;
            if self.sc.is_some() {
                p.pixelFormat.alphaMode = D2D1_ALPHA_MODE_IGNORE;
            }
            *self.back.borrow_mut() = Some(self.dc().CreateBitmapFromDxgiSurface(&surf, Some(&p))?);
            let (w, h) = self.px.get();
            let mk = |dv: u32, dpi: f32| self.dc().CreateBitmap(D2D_SIZE_U { width: w.div_ceil(dv).max(1), height: h.div_ceil(dv).max(1) }, None, 0, &props(true, dpi));
            let out = [mk(8, 96.0)?, mk(8, 96.0)?];
            let br = |b: &ID2D1Bitmap1| {
                self.dc().CreateBitmapBrush(
                    b,
                    Some(&D2D1_BITMAP_BRUSH_PROPERTIES1 { extendModeX: D2D1_EXTEND_MODE_CLAMP, extendModeY: D2D1_EXTEND_MODE_CLAMP, interpolationMode: D2D1_INTERPOLATION_MODE_LINEAR }),
                    None,
                )
            };
            let brush = [br(&out[0])?, br(&out[1])?];
            *self.surf.borrow_mut() =
                Some(Surf { content: mk(1, dpi)?, scene: mk(1, dpi)?, half: mk(2, 96.0)?, quart: mk(4, 96.0)?, eighth: mk(8, 96.0)?, tmp: mk(8, 96.0)?, out, brush });
            Ok(())
        }
    }

    pub fn resize(&self, w: u32, h: u32, scale: f32) -> Result<()> {
        let (w, h) = (w.max(1), h.max(1));
        if self.px.get() == (w, h) && self.scale.get() == scale {
            return Ok(());
        }
        unsafe {
            self.dc().SetTarget(None);
            *self.back.borrow_mut() = None;
            *self.surf.borrow_mut() = None;
            self.px.set((w, h));
            self.scale.set(scale);
            if let Some(s) = &self.sc {
                s.ResizeBuffers(0, w, h, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))?;
            }
            self.make_targets()
        }
    }

    fn dc(&self) -> &ID2D1DeviceContext {
        &self.dcs[self.aux.get()]
    }

    pub fn begin(&self) {
        unsafe {
            self.dc().BeginDraw();
        }
    }
    pub fn target(&self, t: Tgt) {
        unsafe {
            let d = 96.0 * self.scale.get();
            self.dc().SetDpi(d, d);
            let s = self.surf.borrow();
            match t {
                Tgt::Content => self.dc().SetTarget(&s.as_ref().unwrap().content),
                Tgt::Scene => self.dc().SetTarget(&s.as_ref().unwrap().scene),
                Tgt::Back => self.dc().SetTarget(self.back.borrow().as_ref().unwrap()),
            }
            self.reset_tf();
        }
    }
    /// Termine l'image. `Err` : périphérique perdu, tout doit être recréé.
    pub fn end(&self, vsync: bool) -> Result<bool> {
        unsafe {
            self.dc().EndDraw(None, None)?;
            let Some(sc) = &self.sc else { return Ok(true) };
            let hr = sc.Present(vsync as u32, DXGI_PRESENT(0));
            if hr == DXGI_STATUS_OCCLUDED {
                return Ok(false);
            }
            hr.ok()?;
            Ok(true)
        }
    }

    /// Termine l'image d'une surface transparente et donne accès à ses pixels (adresse, octets par ligne).
    pub fn read(&self, f: impl FnOnce(*const u8, usize)) -> Result<()> {
        unsafe {
            self.dc().EndDraw(None, None)?;
            let l = self.layer.borrow();
            let Some((a, b)) = l.as_ref() else { return Err(E_FAIL.into()) };
            let c = self.sh.d3d.GetImmediateContext()?;
            c.CopyResource(b, a);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            c.Map(b, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
            f(m.pData as *const u8, m.RowPitch as usize);
            c.Unmap(b, 0);
            Ok(())
        }
    }

    pub fn clear(&self, c: C) {
        unsafe { self.dc().Clear(Some(&c.d2d())) }
    }

    fn br(&self, c: C) -> &ID2D1SolidColorBrush {
        let b = &self.solid[self.aux.get()];
        unsafe { b.SetColor(&c.d2d()) };
        b
    }

    pub fn blit(&self, t: Tgt, opacity: f32, dx: f32, dy: f32, clip: Option<R>) {
        unsafe {
            let s = self.surf.borrow();
            let s = s.as_ref().unwrap();
            let b = if t == Tgt::Content { &s.content } else { &s.scene };
            let sc = self.scale.get();
            let (w, h) = self.px.get();
            let full = r(0.0, 0.0, w as f32 / sc, h as f32 / sc);
            let c = clip.unwrap_or(full);
            let d = r(c.x + dx, c.y + dy, c.w, c.h);
            self.dc().DrawBitmap(b, Some(&d.d2d()), opacity, D2D1_INTERPOLATION_MODE_LINEAR, Some(&c.d2d()), None);
        }
    }

    /// Flou « verre dépoli » de `t`, stocké dans l'emplacement `slot`.
    /// Réductions successives puis moyenne glissante : quelques copies GPU, sans effet dépendant du pilote.
    pub fn blur(&self, t: Tgt, slot: usize, back: Tgt) {
        unsafe {
            let sb = self.surf.borrow();
            let s = sb.as_ref().unwrap();
            let src = if t == Tgt::Content { &s.content } else { &s.scene };
            let (w, h) = self.px.get();
            let (w, h) = (w as f32, h as f32);
            self.dc().SetDpi(96.0, 96.0);
            self.dc().SetTransform(&IDENT);
            let lin = D2D1_INTERPOLATION_MODE_LINEAR;
            let step = |from: &ID2D1Bitmap1, to: &ID2D1Bitmap1, k: f32| {
                self.dc().SetTarget(to);
                self.dc().DrawBitmap(from, Some(&r(0.0, 0.0, w / k, h / k).d2d()), 1.0, lin, None, None);
            };
            step(src, &s.half, 2.0);
            step(&s.half, &s.quart, 4.0);
            step(&s.quart, &s.eighth, 8.0);
            let full = r(0.0, 0.0, (w / 8.0).ceil(), (h / 8.0).ceil());
            let pass = |from: &ID2D1Bitmap1, to: &ID2D1Bitmap1, hz: bool| {
                self.dc().SetTarget(to);
                self.dc().DrawBitmap(from, Some(&full.d2d()), 1.0, lin, None, None);
                for (i, o) in [-1.5f32, 1.5, -3.5, 3.5].iter().enumerate() {
                    let q = if hz { r(*o, 0.0, full.w, full.h) } else { r(0.0, *o, full.w, full.h) };
                    self.dc().DrawBitmap(from, Some(&q.d2d()), 1.0 / (i as f32 + 2.0), lin, None, None);
                }
            };
            pass(&s.eighth, &s.tmp, true);
            pass(&s.tmp, &s.out[slot], false);
            let k = 8.0 / self.scale.get();
            s.brush[slot].SetTransform(&Matrix3x2 { M11: k, M12: 0.0, M21: 0.0, M22: k, M31: 0.0, M32: 0.0 });
            drop(sb);
            self.target(back);
        }
    }

    /// Remplit un rectangle arrondi avec l'arrière-plan flouté.
    pub fn glass(&self, q: R, rad: f32, slot: usize, tint: C, op: f32) {
        unsafe {
            let s = self.surf.borrow();
            let b = &s.as_ref().unwrap().brush[slot];
            b.SetOpacity(op);
            self.dc().FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: q.d2d(), radiusX: rad, radiusY: rad }, b);
        }
        self.rrect(q, rad, tint.fade(op));
    }

    /// Remplit avec le fond d'écran flouté, aligné sur la position de la fenêtre.
    pub fn wallpaper(&self, q: R, rad: f32, win: (f32, f32), mon: (f32, f32), op: f32) -> bool {
        let w = self.wall.borrow();
        let Some((b, bw, bh)) = w.as_ref() else { return false };
        unsafe {
            let k = (mon.0 / bw).max(mon.1 / bh);
            b.SetTransform(&Matrix3x2 { M11: k, M12: 0.0, M21: 0.0, M22: k, M31: -win.0 - (bw * k - mon.0) / 2.0, M32: -win.1 - (bh * k - mon.1) / 2.0 });
            b.SetOpacity(op);
            self.dc().FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: q.d2d(), radiusX: rad, radiusY: rad }, b);
        }
        true
    }
    pub fn set_wallpaper(&self, w: u32, h: u32, d: &[u8]) {
        if let Some(b) = self.bitmap(w, h, d) {
            unsafe {
                if let Ok(br) = self.dc().CreateBitmapBrush(
                    &b.b,
                    Some(&D2D1_BITMAP_BRUSH_PROPERTIES1 { extendModeX: D2D1_EXTEND_MODE_CLAMP, extendModeY: D2D1_EXTEND_MODE_CLAMP, interpolationMode: D2D1_INTERPOLATION_MODE_LINEAR }),
                    None,
                ) {
                    *self.wall.borrow_mut() = Some((br, w as f32, h as f32));
                }
            }
        }
    }

    pub fn rect(&self, q: R, c: C) {
        unsafe { self.dc().FillRectangle(&q.d2d(), self.br(c)) }
    }
    pub fn rrect(&self, q: R, rad: f32, c: C) {
        if c.a <= 0.001 {
            return;
        }
        let rad = rad.min(q.w / 2.0).min(q.h / 2.0);
        unsafe { self.dc().FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: q.d2d(), radiusX: rad, radiusY: rad }, self.br(c)) }
    }
    /// Contour intérieur d'un pixel physique (ou `w` unités).
    pub fn stroke(&self, q: R, rad: f32, c: C, w: f32) {
        let w = if w <= 0.0 { 1.0 / self.scale.get() } else { w };
        let q = q.inset(w / 2.0);
        let rad = (rad - w / 2.0).max(0.0).min(q.w / 2.0).min(q.h / 2.0);
        unsafe { self.dc().DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: q.d2d(), radiusX: rad, radiusY: rad }, self.br(c), w, None) }
    }
    pub fn circle(&self, x: f32, y: f32, rad: f32, c: C) {
        unsafe { self.dc().FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x, y }, radiusX: rad, radiusY: rad }, self.br(c)) }
    }
    pub fn vgrad(&self, q: R, rad: f32, a: C, b: C) {
        unsafe {
            let Ok(br) = self.lin(q.x, q.y, q.x, q.bottom(), a, b) else { return };
            self.dc().FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: q.d2d(), radiusX: rad, radiusY: rad }, &br)
        }
    }
    unsafe fn lin(&self, x0: f32, y0: f32, x1: f32, y1: f32, a: C, b: C) -> Result<ID2D1LinearGradientBrush> {
        let rt: ID2D1RenderTarget = self.dc().cast()?;
        let st = [D2D1_GRADIENT_STOP { position: 0.0, color: a.d2d() }, D2D1_GRADIENT_STOP { position: 1.0, color: b.d2d() }];
        let c = rt.CreateGradientStopCollection(&st, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
        self.dc().CreateLinearGradientBrush(&D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: D2D_POINT_2F { x: x0, y: y0 }, endPoint: D2D_POINT_2F { x: x1, y: y1 } }, None, &c)
    }

    pub fn bitmap(&self, w: u32, h: u32, d: &[u8]) -> Option<Bmp> {
        if w == 0 || h == 0 || d.len() < (w * h * 4) as usize {
            return None;
        }
        unsafe {
            let b = self.dc().CreateBitmap(D2D_SIZE_U { width: w, height: h }, Some(d.as_ptr() as _), w * 4, &props(false, 96.0)).ok()?;
            Some(Bmp { b, w: w as f32, h: h as f32 })
        }
    }
    pub fn image(&self, b: &Bmp, q: R, op: f32) {
        // Interpolation cubique seulement si l'image est réduite ou agrandie.
        let s = self.scale.get();
        let same = (q.w * s - b.w).abs() < 1.5;
        let q = if same { r((q.x * s).round() / s, (q.y * s).round() / s, b.w / s, b.h / s) } else { q };
        unsafe {
            self.dc().DrawBitmap(&b.b, Some(&q.d2d()), op, if same { D2D1_INTERPOLATION_MODE_LINEAR } else { D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC }, None, None)
        }
    }
    /// Image à coins arrondis.
    pub fn image_round(&self, b: &Bmp, q: R, rad: f32, op: f32) {
        unsafe {
            let Ok(br) = self.dc().CreateBitmapBrush(
                &b.b,
                Some(&D2D1_BITMAP_BRUSH_PROPERTIES1 { extendModeX: D2D1_EXTEND_MODE_CLAMP, extendModeY: D2D1_EXTEND_MODE_CLAMP, interpolationMode: D2D1_INTERPOLATION_MODE_LINEAR }),
                None,
            ) else {
                return;
            };
            br.SetTransform(&Matrix3x2 { M11: q.w / b.w, M12: 0.0, M21: 0.0, M22: q.h / b.h, M31: q.x, M32: q.y });
            br.SetOpacity(op);
            self.dc().FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: q.d2d(), radiusX: rad, radiusY: rad }, &br);
        }
    }

    pub fn icon(&self, ic: Ic, x: f32, y: f32, size: f32, c: C, w: f32) {
        let g = {
            let mut m = self.sh.icons.borrow_mut();
            m.entry(ic).or_insert_with(|| self.sh.path(PATHS[ic as usize])).clone()
        };
        let k = size / 24.0;
        unsafe {
            self.dc().SetTransform(&mul(Matrix3x2 { M11: k, M12: 0.0, M21: 0.0, M22: k, M31: x, M32: y }, self.base.get()));
            self.dc().DrawGeometry(&g, self.br(c), w / k, &self.sh.round);
            self.dc().SetTransform(&self.base.get());
        }
    }
    /// Icône tournée (chevrons de dépliage).
    pub fn icon_rot(&self, ic: Ic, cx: f32, cy: f32, size: f32, c: C, w: f32, ang: f32) {
        let old = self.base.get();
        let (s, k) = ang.sin_cos();
        self.set_tf(mul(Matrix3x2 { M11: k, M12: s, M21: -s, M22: k, M31: cx, M32: cy }, old));
        self.icon(ic, -size / 2.0, -size / 2.0, size, c, w);
        self.set_tf(old);
    }
    /// Remplit un chemin SVG quelconque avec un dégradé vertical.
    pub fn shape(&self, d: &'static str, x: f32, y: f32, k: f32, y0: f32, y1: f32, a: C, b: C) {
        let g = {
            let mut m = self.sh.paths.borrow_mut();
            m.entry(d).or_insert_with(|| self.sh.path(d)).clone()
        };
        unsafe {
            self.dc().SetTransform(&mul(Matrix3x2 { M11: k, M12: 0.0, M21: 0.0, M22: k, M31: x, M32: y }, self.base.get()));
            if let Ok(br) = self.lin(0.0, y0, 0.0, y1, a, b) {
                self.dc().FillGeometry(&g, &br, None);
            }
            self.dc().SetTransform(&self.base.get());
        }
    }

    pub fn text(&self, s: &str, f: F, sz: f32, q: R, al: Al, c: C) -> f32 {
        let l = self.sh.layout(s, f, sz, al, q.w, 1);
        self.layout_at(&l, q.x, q.y + (q.h - l.h) / 2.0, c);
        l.w
    }
    pub fn layout_at(&self, l: &Layout, x: f32, y: f32, c: C) {
        let s = self.scale.get();
        let y = (y * s).round() / s;
        unsafe { self.dc().DrawTextLayout(D2D_POINT_2F { x, y }, &l.l, self.br(c), D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT) }
    }

    pub fn clip(&self, q: R) {
        unsafe { self.dc().PushAxisAlignedClip(&q.d2d(), D2D1_ANTIALIAS_MODE_ALIASED) }
    }
    pub fn unclip(&self) {
        unsafe { self.dc().PopAxisAlignedClip() }
    }

    pub fn set_tf(&self, m: Matrix3x2) {
        self.base.set(m);
        unsafe { self.dc().SetTransform(&m) }
    }
    pub fn reset_tf(&self) {
        self.set_tf(IDENT)
    }
    /// Agrandissement autour d'un point.
    pub fn zoom(&self, cx: f32, cy: f32, k: f32) {
        self.set_tf(Matrix3x2 { M11: k, M12: 0.0, M21: 0.0, M22: k, M31: cx * (1.0 - k), M32: cy * (1.0 - k) })
    }

    /// Ombre portée douce (texture pré-calculée, découpée en neuf).
    pub fn shadow(&self, q: R, rad: f32, blur: f32, dy: f32, op: f32) {
        let s = self.scale.get();
        let (rp, bp) = ((rad * s).round().max(1.0) as u16, (blur * s).round().max(1.0) as u16);
        let b = self.sh.shadows.borrow().get(&(rp, bp)).cloned();
        let b = match b {
            Some(b) => b,
            None => {
                let (n, d) = shadow_tex(rp as usize, bp as usize);
                let Some(b) = self.bitmap(n as u32, n as u32, &d) else { return };
                self.sh.shadows.borrow_mut().insert((rp, bp), b.clone());
                b
            }
        };
        let e = blur; // débordement
        let c = (rad + 2.0 * blur).min(q.w / 2.0 + e).min(q.h / 2.0 + e);
        let n = b.w;
        let cp = rp as f32 + 2.0 * bp as f32; // coin dans la texture
        let (x0, y0, x3, y3) = (q.x - e, q.y - e + dy, q.right() + e, q.bottom() + e + dy);
        let xs = [x0, x0 + c, x3 - c, x3];
        let ys = [y0, y0 + c, y3 - c, y3];
        let us = [0.0, cp, n - cp, n];
        for i in 0..3 {
            for j in 0..3 {
                let d = r(xs[i], ys[j], xs[i + 1] - xs[i], ys[j + 1] - ys[j]);
                if d.w <= 0.0 || d.h <= 0.0 {
                    continue;
                }
                let sr = r(us[i], us[j], us[i + 1] - us[i], us[j + 1] - us[j]);
                unsafe { self.dc().DrawBitmap(&b.b, Some(&d.d2d()), op, D2D1_INTERPOLATION_MODE_LINEAR, Some(&sr.d2d()), None) }
            }
        }
    }

    /// Dessine dans une image carrée de `n` pixels (icônes de dossiers, documents...).
    pub fn offscreen(&self, n: u32, f: impl FnOnce(&Gfx)) -> Option<Bmp> {
        unsafe {
            let b = self.dc().CreateBitmap(D2D_SIZE_U { width: n, height: n }, None, 0, &props(true, 96.0)).ok()?;
            let old = self.base.get();
            let s = self.scale.replace(1.0);
            self.aux.set(1);
            self.dc().SetTarget(&b);
            self.dc().BeginDraw();
            self.reset_tf();
            self.dc().Clear(None);
            f(self);
            let ok = self.dc().EndDraw(None, None).is_ok();
            self.dc().SetTarget(None);
            self.aux.set(0);
            self.scale.set(s);
            self.base.set(old);
            ok.then_some(Bmp { b, w: n as f32, h: n as f32 })
        }
    }
}

fn mul(a: Matrix3x2, b: Matrix3x2) -> Matrix3x2 {
    Matrix3x2 {
        M11: a.M11 * b.M11 + a.M12 * b.M21,
        M12: a.M11 * b.M12 + a.M12 * b.M22,
        M21: a.M21 * b.M11 + a.M22 * b.M21,
        M22: a.M21 * b.M12 + a.M22 * b.M22,
        M31: a.M31 * b.M11 + a.M32 * b.M21 + b.M31,
        M32: a.M31 * b.M12 + a.M32 * b.M22 + b.M32,
    }
}

/// Texture d'ombre : rectangle arrondi flouté par trois moyennes successives (quasi gaussien).
fn shadow_tex(rad: usize, blur: usize) -> (usize, Vec<u8>) {
    let n = 2 * (rad + 2 * blur) + 2;
    let mut a = vec![0f32; n * n];
    let (lo, hi) = (blur as f32, (n - blur) as f32);
    let rf = rad as f32;
    for y in 0..n {
        for x in 0..n {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let dx = (lo + rf - px).max(px - (hi - rf)).max(0.0);
            let dy = (lo + rf - py).max(py - (hi - rf)).max(0.0);
            a[y * n + x] = (rf - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0);
        }
    }
    let k = (blur / 3).max(1) as isize;
    let mut t = vec![0f32; n * n];
    for _ in 0..3 {
        for hz in [true, false] {
            for i in 0..n {
                let at = |j: isize| -> f32 {
                    if j < 0 || j >= n as isize {
                        0.0
                    } else if hz {
                        a[i * n + j as usize]
                    } else {
                        a[j as usize * n + i]
                    }
                };
                let mut sum: f32 = (-k..=k).map(at).sum();
                for j in 0..n as isize {
                    let v = sum / (2 * k + 1) as f32;
                    if hz {
                        t[i * n + j as usize] = v
                    } else {
                        t[j as usize * n + i] = v
                    }
                    sum += at(j + k + 1) - at(j - k);
                }
            }
            std::mem::swap(&mut a, &mut t);
        }
    }
    let mut d = vec![0u8; n * n * 4];
    for (i, v) in a.iter().enumerate() {
        d[i * 4 + 3] = (v * 255.0) as u8;
    }
    (n, d)
}
