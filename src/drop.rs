//! Réception des fichiers déposés dans une fenêtre (OLE).
use crate::ops;
use std::cell::{Cell, RefCell};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Ole::*;
use windows::Win32::System::SystemServices::*;
use windows::Win32::UI::Shell::*;

#[implement(IDropTarget)]
struct Target {
    h: HWND,
    help: Option<IDropTargetHelper>,
    last: Cell<u32>,
    data: RefCell<Option<IDataObject>>,
}

pub fn register(h: HWND) {
    unsafe {
        let help = CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER).ok();
        let t: IDropTarget = Target { h, help, last: Cell::new(0), data: Default::default() }.into();
        let _ = RegisterDragDrop(h, &t);
    }
}
fn eff(v: u32) -> DROPEFFECT {
    match v {
        1 => DROPEFFECT_COPY,
        2 => DROPEFFECT_MOVE,
        _ => DROPEFFECT_NONE,
    }
}
impl Target {
    fn at(&self, k: MODIFIERKEYS_FLAGS, p: &POINTL, out: *mut DROPEFFECT) -> u32 {
        let mut v = crate::drag_at(self.h, p.x, p.y, k.0 & MK_CONTROL.0 != 0, k.0 & MK_SHIFT.0 != 0);
        unsafe {
            // La source peut n'autoriser que la copie.
            if v == 2 && (*out).0 & DROPEFFECT_MOVE.0 == 0 {
                v = 1
            }
            if v == 1 && (*out).0 & DROPEFFECT_COPY.0 == 0 {
                v = 0
            }
            *out = eff(v);
        }
        self.last.set(v);
        v
    }
}
#[allow(non_snake_case)]
impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, d: Option<&IDataObject>, k: MODIFIERKEYS_FLAGS, p: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
        crate::drag_enter(self.h, d.map(ops::data_paths).unwrap_or_default());
        *self.data.borrow_mut() = d.cloned();
        let v = self.at(k, p, e);
        if let (Some(h), Some(d)) = (&self.help, d) {
            unsafe {
                let _ = h.DragEnter(self.h, d, &POINT { x: p.x, y: p.y }, eff(v));
            }
        }
        Ok(())
    }
    fn DragOver(&self, k: MODIFIERKEYS_FLAGS, p: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
        let v = self.at(k, p, e);
        if let Some(h) = &self.help {
            unsafe {
                let _ = h.DragOver(&POINT { x: p.x, y: p.y }, eff(v));
            }
        }
        Ok(())
    }
    fn DragLeave(&self) -> Result<()> {
        if let Some(h) = &self.help {
            unsafe {
                let _ = h.DragLeave();
            }
        }
        *self.data.borrow_mut() = None;
        crate::drag_end(self.h, None);
        Ok(())
    }
    fn Drop(&self, d: Option<&IDataObject>, k: MODIFIERKEYS_FLAGS, p: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
        let v = self.at(k, p, e);
        if let (Some(h), Some(d)) = (&self.help, d) {
            unsafe {
                let _ = h.Drop(d, &POINT { x: p.x, y: p.y }, eff(v));
            }
        }
        *self.data.borrow_mut() = None;
        crate::drag_end(self.h, Some(v));
        // Folio déplace lui-même les fichiers : annoncer « déplacement » ferait
        // supprimer les originaux une seconde fois par l'application source.
        unsafe { *e = if v == 1 { DROPEFFECT_COPY } else { DROPEFFECT_NONE } };
        Ok(())
    }
}
