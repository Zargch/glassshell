// Texto: campo minimo dibujado (solo agrega/borra al final, con cursor parpadeante), portapapeles y
// un cuadro de dialogo simple para pedir un texto.
use crate::gfx::*;
use crate::i18n::t;
use crate::util::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};
use windows::Win32::Graphics::DirectWrite::IDWriteTextFormat;

#[derive(Default)]
pub struct TextInput {
    pub text: String,
    pub caret: bool,
}

impl TextInput {
    /// Devuelve true si el texto cambio.
    pub fn on_char(&mut self, c: u32) -> bool {
        let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
        if c == 127 || (c == 8 && ctrl) {
            // Ctrl+Retroceso: borra la ultima palabra
            let had = !self.text.is_empty();
            let trimmed = self.text.trim_end().to_string();
            let cut = trimmed.rfind(' ').map(|i| i + 1).unwrap_or(0);
            self.text.truncate(cut);
            return had;
        }
        if c == 8 {
            return self.text.pop().is_some();
        }
        if c < 32 {
            return false;
        }
        match char::from_u32(c) {
            Some(ch) => {
                self.text.push(ch);
                true
            }
            None => false, // mitad de un par sustituto: se ignora
        }
    }

    pub fn paste(&mut self, h: HWND) -> bool {
        match clipboard_text(h) {
            Some(s) => {
                self.text.push_str(s.lines().next().unwrap_or(""));
                true
            }
            None => false,
        }
    }

    pub fn draw(&self, rt: &Rt, r: RectF, f: &IDWriteTextFormat, placeholder: &str, c: Color, dim: Color, a: Align) {
        let fs = unsafe { f.GetFontSize() };
        let hh = fs * 0.62;
        let cy = (r.top + r.bottom) / 2.0;
        if self.text.is_empty() {
            draw_text(rt, placeholder, f, r, dim, a);
            if self.caret {
                let x = if a == Align::Center { (r.left + r.right) / 2.0 - text_width(placeholder, f) / 2.0 - 2.0 } else { r.left };
                fill_rect(rt, rect(x, cy - hh, x + 1.5, cy + hh), th().accent);
            }
            return;
        }
        draw_text(rt, &self.text, f, r, c, a);
        if self.caret {
            let tw = text_width(&self.text, f).min(r.right - r.left);
            let x = if a == Align::Center { (r.left + r.right) / 2.0 + tw / 2.0 + 1.0 } else { r.left + tw + 1.0 };
            fill_rect(rt, rect(x, cy - hh, x + 1.5, cy + hh), th().accent);
        }
    }
}

pub fn clipboard_text(h: HWND) -> Option<String> {
    unsafe {
        OpenClipboard(Some(h)).ok()?;
        let mut out = None;
        if let Ok(d) = GetClipboardData(CF_UNICODETEXT.0 as u32) {
            let g = HGLOBAL(d.0);
            let p = GlobalLock(g) as *const u16;
            if !p.is_null() {
                out = Some(pcwstr_to_string(PCWSTR(p)));
                let _ = GlobalUnlock(g);
            }
        }
        let _ = CloseClipboard();
        out
    }
}

pub fn copy_text(h: HWND, s: &str) {
    unsafe {
        if OpenClipboard(Some(h)).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        let wv = wide(s);
        if let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, wv.len() * 2) {
            let p = GlobalLock(g) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(wv.as_ptr(), p, wv.len());
                let _ = GlobalUnlock(g);
                let _ = SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(g.0)));
            }
        }
        let _ = CloseClipboard();
    }
}

// ---------------------------------------------------------------- cuadro de dialogo
struct Dlg {
    done: bool,
    ok: bool,
    result: String,
}
static DLG: Ui<Dlg> = Ui::new(Dlg { done: false, ok: false, result: String::new() });

unsafe extern "system" fn dlg_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let d = DLG.get();
        if m == WM_COMMAND {
            let id = (wp.0 & 0xFFFF) as i32;
            if id == IDOK.0 || id == IDCANCEL.0 {
                d.ok = id == IDOK.0;
                let mut b = [0u16; 512];
                let n = GetDlgItemTextW(h, 100, &mut b);
                d.result = String::from_utf16_lossy(&b[..n as usize]);
                d.done = true;
                return LRESULT(0);
            }
        }
        if m == WM_CLOSE {
            d.done = true;
            d.ok = false;
            return LRESULT(0);
        }
        DefWindowProcW(h, m, wp, lp)
    }
}

/// Pide un texto con un dialogo modal. `None` si se cancela.
pub fn input_box(title: &str, prompt: &str, def: &str) -> Option<String> {
    unsafe {
        let inst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(dlg_proc),
            hInstance: inst.into(),
            lpszClassName: w!("GlassShellInput"),
            hbrBackground: GetSysColorBrush(COLOR_WINDOW),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&wc);
        let (ww, hh) = (px(400.0), px(160.0));
        let m = monitor_rect();
        let h = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_DLGMODALFRAME,
            w!("GlassShellInput"),
            &HSTRING::from(title),
            WS_POPUP | WS_CAPTION | WS_SYSMENU,
            (m.left + m.right - ww) / 2,
            (m.top + m.bottom - hh) / 3,
            ww,
            hh,
            None,
            None,
            Some(inst.into()),
            None,
        )
        .ok()?;
        let f = CreateFontW(-px(14.0), 0, 0, 0, FW_NORMAL.0 as i32, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe UI"));
        let mk = |cls: PCWSTR, text: &str, st: WINDOW_STYLE, x: f32, y: f32, w_: f32, h_: f32, id: i32| -> HWND {
            let c = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                cls,
                &HSTRING::from(text),
                WS_CHILD | WS_VISIBLE | st,
                px(x),
                px(y),
                px(w_),
                px(h_),
                Some(h),
                Some(HMENU(id as isize as _)),
                Some(inst.into()),
                None,
            )
            .unwrap_or_default();
            SendMessageW(c, WM_SETFONT, Some(WPARAM(f.0 as usize)), Some(LPARAM(1)));
            c
        };
        mk(w!("STATIC"), prompt, WINDOW_STYLE(0), 14.0, 12.0, 370.0, 22.0, 0);
        let e = mk(w!("EDIT"), def, WS_BORDER | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32), 14.0, 40.0, 360.0, 26.0, 100);
        mk(w!("BUTTON"), t("Aceptar", "OK"), WS_TABSTOP | WINDOW_STYLE(BS_DEFPUSHBUTTON as u32), 194.0, 80.0, 86.0, 28.0, IDOK.0);
        mk(w!("BUTTON"), t("Cancelar", "Cancel"), WS_TABSTOP, 288.0, 80.0, 86.0, 28.0, IDCANCEL.0);
        let _ = ShowWindow(h, SW_SHOW);
        let _ = SetForegroundWindow(h);
        let _ = SetFocus(Some(e));
        SendMessageW(e, windows::Win32::UI::Controls::EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
        let d = DLG.get();
        d.done = false;
        d.ok = false;
        let mut msg = MSG::default();
        while !DLG.get().done && GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if !IsDialogMessageW(h, &msg).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        let _ = DestroyWindow(h);
        let _ = DeleteObject(f.into());
        let d = DLG.get();
        d.ok.then(|| d.result.clone())
    }
}
