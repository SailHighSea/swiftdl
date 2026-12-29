//! Links dragged from a browser. Slint's window backend only accepts dropped
//! files, so this replaces its drop target with one that reads text.

use crate::links::first_url;
use windows::Win32::Foundation::{HGLOBAL, HWND, POINTL};
use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, TYMED_HGLOBAL};
use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{
    CF_HDROP, CF_UNICODETEXT, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_NONE, IDropTarget,
    IDropTarget_Impl, RegisterDragDrop, ReleaseStgMedium, RevokeDragDrop,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::core::{Ref, Result, implement, w};

#[implement(IDropTarget)]
struct LinkDrop {
    /// Whether the drag now over the window carries a link.
    accepts: std::cell::Cell<bool>,
    hover: Box<dyn Fn(bool)>,
    dropped: Box<dyn Fn(String)>,
}

/// Makes `window` take dropped links. Call it on the UI thread.
pub fn attach(window: HWND, hover: impl Fn(bool) + 'static, dropped: impl Fn(String) + 'static) -> Result<()> {
    let target: IDropTarget = LinkDrop { accepts: false.into(), hover: Box::new(hover), dropped: Box::new(dropped) }.into();
    // SAFETY: a live window of this thread, on which OLE is already started.
    unsafe {
        let _ = RevokeDragDrop(window);
        RegisterDragDrop(window, &target)
    }
}

/// The link in a drag: a browser's own URL format first, then plain text.
fn link_in(data: &IDataObject) -> Option<String> {
    // SAFETY: registering a name and reading a constant.
    let url_format = unsafe { RegisterClipboardFormatW(w!("UniformResourceLocatorW")) } as u16;
    [url_format, CF_UNICODETEXT.0]
        .into_iter()
        .find_map(|format| first_url(&text_in(data, format)?).map(str::to_string))
        .or_else(|| torrent_in(data))
}

/// The first .torrent file among dragged files.
fn torrent_in(data: &IDataObject) -> Option<String> {
    let wanted = FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };
    // SAFETY: a CF_HDROP medium holds a file list; names are read into buffers
    // of the size asked for, and the medium is released once.
    unsafe {
        let mut medium = data.GetData(&wanted).ok()?;
        let files = HDROP(medium.u.hGlobal.0);
        let count = DragQueryFileW(files, u32::MAX, None);
        let found = (0..count).find_map(|i| {
            let mut name = vec![0u16; DragQueryFileW(files, i, None) as usize + 1];
            let length = DragQueryFileW(files, i, Some(&mut name)) as usize;
            let name = String::from_utf16_lossy(&name[..length]);
            name.to_ascii_lowercase().ends_with(".torrent").then_some(name)
        });
        ReleaseStgMedium(&mut medium);
        found
    }
}

fn text_in(data: &IDataObject, format: u16) -> Option<String> {
    let wanted = FORMATETC {
        cfFormat: format,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };
    // SAFETY: the memory is read only while locked and within its size, and
    // released once.
    unsafe {
        let mut medium = data.GetData(&wanted).ok()?;
        let memory: HGLOBAL = medium.u.hGlobal;
        let start = GlobalLock(memory) as *const u16;
        let text = (!start.is_null()).then(|| {
            let units = std::slice::from_raw_parts(start, GlobalSize(memory) / 2);
            let end = units.iter().position(|u| *u == 0).unwrap_or(units.len());
            String::from_utf16_lossy(&units[..end])
        });
        let _ = GlobalUnlock(memory);
        ReleaseStgMedium(&mut medium);
        text
    }
}

/// `effect` arrives holding what the source allows; browsers may offer only
/// "link" for a link, and answering with anything else refuses the drop.
fn answer(effect: *mut DROPEFFECT, accepts: bool) {
    // SAFETY: OLE passes a valid pointer for the length of the call.
    unsafe {
        let allowed = *effect;
        *effect = [DROPEFFECT_COPY, DROPEFFECT_LINK]
            .into_iter()
            .find(|e| accepts && allowed.0 & e.0 != 0)
            .unwrap_or(DROPEFFECT_NONE);
    }
}

impl IDropTarget_Impl for LinkDrop_Impl {
    fn DragEnter(&self, data: Ref<IDataObject>, _: MODIFIERKEYS_FLAGS, _: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        let accepts = data.as_ref().and_then(link_in).is_some();
        self.accepts.set(accepts);
        (self.hover)(accepts);
        answer(effect, accepts);
        Ok(())
    }

    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, _: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        answer(effect, self.accepts.get());
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        (self.hover)(false);
        Ok(())
    }

    fn Drop(&self, data: Ref<IDataObject>, _: MODIFIERKEYS_FLAGS, _: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        (self.hover)(false);
        let link = data.as_ref().and_then(link_in);
        answer(effect, link.is_some());
        if let Some(link) = link {
            (self.dropped)(link);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, rc::Rc};
    use windows::Win32::System::Com::STGMEDIUM;
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc};
    use windows::Win32::System::Ole::OleInitialize;
    use windows::Win32::UI::Shell::SHCreateDataObject;

    /// Drag data as a browser would offer it: one format holding wide text.
    fn drag_of(format: u16, text: &str) -> IDataObject {
        let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
        unsafe {
            let data: IDataObject = SHCreateDataObject(None, None, None::<&IDataObject>).unwrap();
            let memory = GlobalAlloc(GMEM_MOVEABLE, units.len() * 2).unwrap();
            std::ptr::copy_nonoverlapping(units.as_ptr(), GlobalLock(memory) as *mut u16, units.len());
            let _ = GlobalUnlock(memory);
            let as_format = FORMATETC {
                cfFormat: format,
                ptd: std::ptr::null_mut(),
                dwAspect: DVASPECT_CONTENT.0,
                lindex: -1,
                tymed: TYMED_HGLOBAL.0 as u32,
            };
            let mut medium = STGMEDIUM { tymed: TYMED_HGLOBAL.0 as u32, ..Default::default() };
            medium.u.hGlobal = memory;
            data.SetData(&as_format, &medium, true).unwrap();
            data
        }
    }

    /// Dragged files: a DROPFILES header, then each name, then an empty one.
    fn drag_of_files(files: &[&str]) -> IDataObject {
        let mut units: Vec<u16> = vec![20, 0, 0, 0, 0, 0, 0, 0, 1, 0];
        for file in files {
            units.extend(file.encode_utf16().chain([0]));
        }
        units.push(0);
        unsafe {
            let data_object: IDataObject = SHCreateDataObject(None, None, None::<&IDataObject>).unwrap();
            let memory = GlobalAlloc(GMEM_MOVEABLE, units.len() * 2).unwrap();
            std::ptr::copy_nonoverlapping(units.as_ptr(), GlobalLock(memory) as *mut u16, units.len());
            let _ = GlobalUnlock(memory);
            let as_format = FORMATETC {
                cfFormat: CF_HDROP.0,
                ptd: std::ptr::null_mut(),
                dwAspect: DVASPECT_CONTENT.0,
                lindex: -1,
                tymed: TYMED_HGLOBAL.0 as u32,
            };
            let mut medium = STGMEDIUM { tymed: TYMED_HGLOBAL.0 as u32, ..Default::default() };
            medium.u.hGlobal = memory;
            data_object.SetData(&as_format, &medium, true).unwrap();
            data_object
        }
    }

    /// Drags `data` over the target and drops it; returns the effect shown and
    /// the link delivered.
    fn drop_on(data: &IDataObject, allowed: DROPEFFECT) -> (DROPEFFECT, Option<String>) {
        let got = Rc::new(RefCell::new(None));
        let seen = got.clone();
        let target: IDropTarget = LinkDrop {
            accepts: false.into(),
            hover: Box::new(|_| {}),
            dropped: Box::new(move |link| *seen.borrow_mut() = Some(link)),
        }
        .into();
        let mut effect = allowed;
        unsafe {
            target.DragEnter(data, MODIFIERKEYS_FLAGS(0), POINTL::default(), &mut effect).unwrap();
            let shown = effect;
            effect = allowed;
            target.Drop(data, MODIFIERKEYS_FLAGS(0), POINTL::default(), &mut effect).unwrap();
            let link = got.borrow().clone();
            (shown, link)
        }
    }

    #[test]
    fn takes_links_and_refuses_other_drags() {
        unsafe { OleInitialize(None).unwrap() };
        let url_format = unsafe { RegisterClipboardFormatW(w!("UniformResourceLocatorW")) } as u16;
        let link = "https://a.test/file.zip";

        // A browser's link may allow only "link".
        let (effect, got) = drop_on(&drag_of(url_format, link), DROPEFFECT_LINK);
        assert_eq!((effect, got.as_deref()), (DROPEFFECT_LINK, Some(link)));

        let (effect, got) = drop_on(&drag_of(CF_UNICODETEXT.0, "get https://a.test/file.zip now"), DROPEFFECT_COPY);
        assert_eq!((effect, got.as_deref()), (DROPEFFECT_COPY, Some(link)));

        let (effect, got) = drop_on(&drag_of(CF_UNICODETEXT.0, "no link here"), DROPEFFECT_COPY);
        assert_eq!((effect, got), (DROPEFFECT_NONE, None));

        let (effect, got) = drop_on(&drag_of_files(&["C:\\x\\a.txt", "C:\\x\\B.TORRENT"]), DROPEFFECT_COPY);
        assert_eq!((effect, got.as_deref()), (DROPEFFECT_COPY, Some("C:\\x\\B.TORRENT")));
        let (effect, got) = drop_on(&drag_of_files(&["C:\\x\\a.txt"]), DROPEFFECT_COPY);
        assert_eq!((effect, got), (DROPEFFECT_NONE, None));
    }
}
