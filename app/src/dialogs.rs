//! Native file pickers through comdlg32.

use std::path::PathBuf;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Controls::Dialogs::*;

const FILTER: &[u16] = &[
    b'J' as u16,
    b'S' as u16,
    b'O' as u16,
    b'N' as u16,
    0,
    b'*' as u16,
    b'.' as u16,
    b'j' as u16,
    b's' as u16,
    b'o' as u16,
    b'n' as u16,
    0,
    0,
];
const EXT: &[u16] = &[b'j' as u16, b's' as u16, b'o' as u16, b'n' as u16, 0];

fn run(owner: HWND, save: bool, suggested: &str) -> Option<PathBuf> {
    let mut file = [0u16; 1024];
    for (i, u) in suggested.encode_utf16().take(1000).enumerate() {
        file[i] = u;
    }
    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.hwndOwner = owner;
    ofn.lpstrFilter = FILTER.as_ptr();
    ofn.lpstrFile = file.as_mut_ptr();
    ofn.nMaxFile = file.len() as u32;
    ofn.lpstrDefExt = EXT.as_ptr();
    ofn.Flags = if save {
        OFN_OVERWRITEPROMPT | OFN_NOCHANGEDIR
    } else {
        OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR
    };
    let ok = unsafe {
        if save {
            GetSaveFileNameW(&mut ofn)
        } else {
            GetOpenFileNameW(&mut ofn)
        }
    };
    if ok == 0 {
        return None;
    }
    let len = file.iter().position(|&c| c == 0).unwrap_or(0);
    Some(PathBuf::from(String::from_utf16_lossy(&file[..len])))
}

pub fn save_json(owner: HWND, suggested: &str) -> Option<PathBuf> {
    run(owner, true, suggested)
}

pub fn open_json(owner: HWND) -> Option<PathBuf> {
    run(owner, false, "")
}
