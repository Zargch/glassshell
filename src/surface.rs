// Superficie = ventana popup del shell. Con "glass" usa el desenfoque de DWM detras del contenido;
// sin glass es una ventana "layered" con alfa por pixel (el dock).
use crate::gfx::{self, Rt};
use crate::util::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

pub const WM_APP_RENDER: u32 = WM_APP + 1; // render diferido de una superficie / menu
pub const WM_APP_ICONREADY: u32 = WM_APP + 2;
pub const WM_APP_TRAY: u32 = WM_APP + 4;
pub const WM_APP_WEATHER: u32 = WM_APP + 5;
pub const WM_APP_MEDIA: u32 = WM_APP + 6;
pub const WM_APP_VOLUME: u32 = WM_APP + 7;
pub const WM_APP_CALL: u32 = WM_APP + 9; // ejecutar una accion en el hilo de interfaz

/// Lo que una ventana del shell sabe hacer: dibujarse y atender mensajes.
pub trait View {
    fn surf(&mut self) -> &mut Surface;
    fn paint(&mut self, rt: &Rt);
    fn handle(&mut self, _m: u32, _wp: WPARAM, _lp: LPARAM) -> Option<LRESULT> {
        None
    }
}

#[derive(Default)]
pub struct Surface {
    pub hwnd: HWND,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub layered: bool,
    pub radius: f32,     // DIPs; >0 recorta la ventana con esquinas redondeadas
    pub dwm_round: bool, // esquinas redondeadas de Windows 11 (antialias y sombra)
    pending: bool,
    mem_dc: HDC,
    dib: HBITMAP,
    old_bmp: HGDIOBJ,
    dib_w: i32,
    dib_h: i32,
}

impl Surface {
    pub fn wd(&self) -> f32 {
        dip(self.w)
    }
    pub fn hd(&self) -> f32 {
        dip(self.h)
    }
    pub fn visible(&self) -> bool {
        !self.hwnd.is_invalid() && unsafe { IsWindowVisible(self.hwnd).as_bool() }
    }
    pub fn invalidate(&mut self) {
        if self.hwnd.is_invalid() {
            return;
        }
        unsafe {
            if !self.layered {
                let _ = InvalidateRect(Some(self.hwnd), None, false);
            } else if !self.pending {
                self.pending = true;
                let _ = PostMessageW(Some(self.hwnd), WM_APP_RENDER, WPARAM(0), LPARAM(0));
            }
        }
    }
    fn apply_shape(&self) {
        if self.layered || self.dwm_round {
            return;
        }
        unsafe {
            if self.radius > 0.0 {
                let r = px(self.radius * 2.0);
                let rgn = CreateRoundRectRgn(0, 0, self.w + 1, self.h + 1, r, r);
                SetWindowRgn(self.hwnd, Some(rgn), true);
            } else {
                SetWindowRgn(self.hwnd, None, true);
            }
        }
    }
}

/// Crea la ventana de una vista. La vista debe vivir para siempre (Box::leak).
pub fn create(view: &'static mut dyn View, ex: WINDOW_EX_STYLE, layered: bool, glass: bool) {
    static REG: Ui<bool> = Ui::new(false);
    unsafe {
        let inst = GetModuleHandleW(None).unwrap_or_default();
        if !*REG.get() {
            let wc = WNDCLASSW {
                lpfnWndProc: Some(proc_),
                hInstance: inst.into(),
                lpszClassName: w!("GlassShellSurface"),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                style: CS_DBLCLKS,
                ..Default::default()
            };
            RegisterClassW(&wc);
            *REG.get() = true;
        }
        view.surf().layered = layered;
        let dwm_round = view.surf().dwm_round;
        // el puntero "gordo" a la vista se guarda en el monton y la ventana guarda su direccion
        let boxed: *mut *mut dyn View = Box::into_raw(Box::new(view as *mut dyn View));
        let hwnd = CreateWindowExW(
            ex | WS_EX_TOOLWINDOW | if layered { WS_EX_LAYERED } else { WINDOW_EX_STYLE(0) },
            w!("GlassShellSurface"),
            w!("GlassShell"),
            WS_POPUP,
            0,
            0,
            10,
            10,
            None,
            None,
            Some(inst.into()),
            Some(boxed as _),
        )
        .unwrap_or_default();
        let corner: i32 = if dwm_round { 2 } else { 1 }; // 2 = redondeo de Windows 11; 1 = sin redondeo
        let _ = DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(33), &corner as *const _ as _, 4);
        let none: u32 = 0xFFFFFFFE; // sin borde de color
        let _ = DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(34), &none as *const _ as _, 4);
        if glass {
            let m = MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 };
            let _ = DwmExtendFrameIntoClientArea(hwnd, &m);
            apply_glass(hwnd, true);
        }
    }
}

fn view_of(h: HWND) -> Option<&'static mut dyn View> {
    unsafe {
        let p = GetWindowLongPtrW(h, GWLP_USERDATA) as *mut *mut dyn View;
        if p.is_null() { None } else { Some(&mut **p) }
    }
}

pub fn set_bounds(v: &mut dyn View, x: i32, y: i32, w: i32, h: i32, after: Option<HWND>) {
    let s = v.surf();
    let resized = w != s.w || h != s.h;
    s.x = x;
    s.y = y;
    s.w = w;
    s.h = h;
    if s.layered {
        render_now(v);
        return;
    }
    unsafe {
        let fl = SWP_NOACTIVATE | if after.is_some() { SET_WINDOW_POS_FLAGS(0) } else { SWP_NOZORDER };
        let _ = SetWindowPos(s.hwnd, after, x, y, w, h, fl);
    }
    if resized {
        s.apply_shape();
    }
    s.invalidate();
}

pub fn show(v: &mut dyn View, on: bool, activate: bool) {
    if v.surf().hwnd.is_invalid() {
        return;
    }
    unsafe {
        if on {
            if v.surf().layered {
                render_now(v);
            }
            let h = v.surf().hwnd;
            let _ = ShowWindow(h, if activate { SW_SHOW } else { SW_SHOWNOACTIVATE });
            if activate {
                let _ = SetForegroundWindow(h);
            }
        } else {
            let _ = ShowWindow(v.surf().hwnd, SW_HIDE);
        }
    }
}

const CLEAR: D2D1_COLOR_F = D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 };

pub fn render_now(v: &mut dyn View) {
    let (w, h, layered, hwnd) = {
        let s = v.surf();
        s.pending = false;
        (s.w, s.h, s.layered, s.hwnd)
    };
    if w <= 0 || h <= 0 {
        return;
    }
    unsafe {
        if !layered {
            let _ = InvalidateRect(Some(hwnd), None, false);
            let _ = UpdateWindow(hwnd);
            return;
        }
        let s = v.surf();
        if s.mem_dc.is_invalid() {
            s.mem_dc = CreateCompatibleDC(None);
        }
        if s.dib_w != w || s.dib_h != h {
            let bi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let nb = CreateDIBSection(Some(s.mem_dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0).unwrap_or_default();
            let prev = SelectObject(s.mem_dc, nb.into());
            if s.old_bmp.is_invalid() {
                s.old_bmp = prev;
            }
            if !s.dib.is_invalid() {
                delete_gdi(s.dib);
            }
            s.dib = nb;
            s.dib_w = w;
            s.dib_h = h;
        }
        let mem = s.mem_dc;
        let (x, y) = (s.x, s.y);
        let g = gfx::gfx();
        let rc = RECT { left: 0, top: 0, right: w, bottom: h };
        let _ = g.rt.BindDC(mem, &rc);
        g.rt.BeginDraw();
        g.rt.Clear(Some(&CLEAR));
        let rt: Rt = windows::core::Interface::cast(&g.rt).unwrap();
        v.paint(&rt);
        let _ = g.rt.EndDraw(None, None);
        let pos = POINT { x, y };
        let src = POINT { x: 0, y: 0 };
        let sz = SIZE { cx: w, cy: h };
        let bf = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
        let _ = UpdateLayeredWindow(hwnd, None, Some(&pos), Some(&sz), Some(mem), Some(&src), COLORREF(0), Some(&bf), ULW_ALPHA);
    }
}

unsafe extern "system" fn proc_(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if m == WM_NCCREATE {
            let cs = &*(lp.0 as *const CREATESTRUCTW);
            SetWindowLongPtrW(h, GWLP_USERDATA, cs.lpCreateParams as isize);
            if let Some(v) = view_of(h) {
                v.surf().hwnd = h;
            }
        }
        let Some(v) = view_of(h) else { return DefWindowProcW(h, m, wp, lp) };
        match m {
            WM_ERASEBKGND => return LRESULT(1),
            WM_APP_RENDER => {
                render_now(v);
                return LRESULT(0);
            }
            WM_WINDOWPOSCHANGED => {
                let s = v.surf();
                if s.layered {
                    let p = &*(lp.0 as *const WINDOWPOS);
                    if !p.flags.contains(SWP_NOMOVE) {
                        s.x = p.x;
                        s.y = p.y;
                    }
                }
            }
            WM_PAINT if !v.surf().layered => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(h, &mut ps);
                let (w, hh) = (v.surf().w, v.surf().h);
                let g = gfx::gfx();
                let rc = RECT { left: 0, top: 0, right: w, bottom: hh };
                let _ = g.rt.BindDC(dc, &rc);
                g.rt.BeginDraw();
                g.rt.Clear(Some(&CLEAR));
                let rt: Rt = windows::core::Interface::cast(&g.rt).unwrap();
                v.paint(&rt);
                let _ = g.rt.EndDraw(None, None);
                let _ = EndPaint(h, &ps);
                return LRESULT(0);
            }
            _ => {}
        }
        if let Some(r) = v.handle(m, wp, lp) {
            return r;
        }
        DefWindowProcW(h, m, wp, lp)
    }
}

/// Encoge el bufer del render target compartido (una pantalla completa son ~15 MB) y la RAM.
pub fn trim_memory() {
    unsafe {
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: 1,
                biHeight: -1,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let dc = CreateCompatibleDC(None);
        let mut bits = std::ptr::null_mut();
        if let Ok(b) = CreateDIBSection(Some(dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
            let old = SelectObject(dc, b.into());
            let g = gfx::gfx();
            let rc = RECT { left: 0, top: 0, right: 1, bottom: 1 };
            let _ = g.rt.BindDC(dc, &rc);
            g.rt.BeginDraw();
            let _ = g.rt.EndDraw(None, None);
            SelectObject(dc, old);
            delete_gdi(b);
        }
        let _ = DeleteDC(dc);
        use windows::Win32::System::Memory::*;
        let _ = HeapCompact(GetProcessHeap().unwrap_or_default(), HEAP_FLAGS(0));
        let _ = windows::Win32::System::Threading::SetProcessWorkingSetSize(
            windows::Win32::System::Threading::GetCurrentProcess(),
            usize::MAX,
            usize::MAX,
        );
    }
}
