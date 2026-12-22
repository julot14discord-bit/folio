//! Messages des fils de travail vers le fil d'interface.
use crate::fs::{Drive, Entry, Loc};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Mutex, OnceLock};
use windows::Win32::Foundation::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub struct Img {
    pub w: u32,
    pub h: u32,
    pub d: Vec<u8>,
}
pub enum Preview {
    Image(Img, u32, u32),
    Text(String),
    None,
}
#[derive(Clone, Debug)]
pub enum Undo {
    Rename { from: String, to: String },
    Move(Vec<(String, String)>),
    Created(Vec<String>),
    Trashed(Vec<String>),
}
pub enum Msg {
    Listed { win: isize, req: u64, loc: Loc, res: Result<Vec<Entry>, String> },
    Kids { win: isize, req: u64, path: String, items: Vec<Entry> },
    Found { win: isize, gen: u64, items: Vec<Entry>, done: bool },
    Changed { win: isize, dir: String },
    Thumb { path: String, px: u16, img: Option<Img> },
    Preview { path: String, data: Preview },
    Wall(Img),
    Drives(Vec<Drive>),
    OpDone { win: isize, select: Vec<String>, undo: Option<Undo>, err: Option<String>, rename: bool, undone: bool },
    Space { win: isize, dir: String, free: u64 },
    Spot,
    SpotTick,
    SpotFiles { gen: u64, items: Vec<Entry> },
    MajSay(String),
    MajTick,
    MajOk(std::path::PathBuf),
    MajErr(String),
}

static TX: OnceLock<Mutex<Sender<Msg>>> = OnceLock::new();
static HOST: AtomicIsize = AtomicIsize::new(0);
pub const WM_BUS: u32 = WM_APP + 1;

pub fn init() -> Receiver<Msg> {
    let (tx, rx) = channel();
    let _ = TX.set(Mutex::new(tx));
    rx
}
pub fn set_host(h: HWND) {
    HOST.store(h.0 as isize, Ordering::SeqCst);
    unsafe {
        let _ = PostMessageW(h, WM_BUS, WPARAM(0), LPARAM(0));
    }
}
pub fn host() -> HWND {
    HWND(HOST.load(Ordering::SeqCst) as _)
}
pub fn post(m: Msg) {
    if let Some(t) = TX.get() {
        let _ = t.lock().unwrap().send(m);
        let h = HOST.load(Ordering::SeqCst);
        if h != 0 {
            unsafe {
                let _ = PostMessageW(HWND(h as _), WM_BUS, WPARAM(0), LPARAM(0));
            }
        }
    }
}
pub fn spawn(f: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new().stack_size(1 << 20).spawn(f);
}
