//! The Windows settings dialog (`/c`, the control panel's Settings
//! button, and `--configure`): plain Win32 controls, the same rows as the
//! macOS Options sheet. Elsewhere `--configure` logs the settings file.
//! From matrixdreams-scr (portions copyright (c) 2026 kay-dutch, MIT).

#![cfg(windows)]

use std::cell::Cell;

use anyhow::Result;
use fluoddity_core::settings::{
    FPS_CHOICES, FramingChoice, INTERVAL_CHOICES, LookChoice, PaletteChoice, Play, Settings,
    SizeChoice, SpeedChoice, fps_label,
};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, COLOR_BTNFACE, CreateFontW, DEFAULT_CHARSET,
    DEFAULT_PITCH, DeleteObject, EnumDisplayMonitors, FF_DONTCARE, FW_BOLD, FW_NORMAL,
    GetMonitorInfoW, GetSysColorBrush, HBRUSH, HDC, HFONT, HMONITOR, MONITORINFO,
    OUT_DEFAULT_PRECIS, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForSystem, GetDpiForWindow,
    SetProcessDpiAwarenessContext,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRectEx, BM_GETCHECK, BM_SETCHECK, BS_AUTOCHECKBOX, BS_DEFPUSHBUTTON, BS_PUSHBUTTON,
    CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL, CBN_SELCHANGE, CBS_DROPDOWNLIST, CreateWindowExW,
    DC_HASDEFID, DM_GETDEFID, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA,
    GetMessageW, GetSystemMetrics, GetWindowLongPtrW, HCURSOR, HMENU, IDC_ARROW, IDC_HAND,
    IDCANCEL, IDOK, IsDialogMessageW, LoadCursorW, MB_ICONERROR, MB_OK, MONITORINFOF_PRIMARY, MSG,
    MessageBoxW, PostQuitMessage, RegisterClassW, SM_CXSCREEN, SM_CYSCREEN, SW_SHOWNORMAL,
    SendMessageW, SetCursor, SetForegroundWindow, SetWindowLongPtrW, ShowWindow, TranslateMessage,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WM_COMMAND, WM_CTLCOLORSTATIC, WM_DESTROY,
    WM_SETCURSOR, WM_SETFONT, WNDCLASSW, WS_CAPTION, WS_CHILD, WS_EX_DLGMODALFRAME, WS_OVERLAPPED,
    WS_SYSMENU, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};

/// Static-control styles (`winuser.h`; windows-sys keeps them in a
/// module of their own).
const SS_LEFT: WINDOW_STYLE = 0x0000;
const SS_CENTER: WINDOW_STYLE = 0x0001;
const SS_RIGHT: WINDOW_STYLE = 0x0002;
/// A static control that reports clicks (`STN_CLICKED`, code 0).
const SS_NOTIFY: WINDOW_STYLE = 0x0100;
/// The support link's address (as in the author's other screen savers).
const PATREON: &str = "https://patreon.com/k_dutch";
/// `BST_CHECKED`.
const CHECKED: usize = 1;

/// Control identifiers.
const ID_PLAY: u16 = 100;
const ID_INTERVAL: u16 = 101;
const ID_PALETTE: u16 = 102;
const ID_FRAMING: u16 = 103;
const ID_FPS: u16 = 104;
const ID_SUBTITLES: u16 = 105;
const ID_LOOK: u16 = 106;
const ID_SPEED: u16 = 107;
const ID_SIZE: u16 = 108;
const ID_LINK: u16 = 109;
const ID_RESET: u16 = 110;
/// The screen checkboxes: `ID_SCREEN + index`.
const ID_SCREEN: u16 = 200;

/// The dialog's name for itself.
const NAME: &str = "Alien Aquarium";

/// The collections the Play list offers before the worlds: their titles
/// and their `play` values (as the macOS sheet has them).
const COLLECTIONS: [(&str, &str); 7] = [
    ("Showcase (a quick tour of all, the best first)", "showcase"),
    ("Best", "best"),
    ("Simple", "simple"),
    ("Evolution", "evolution"),
    ("Giants", "giants"),
    ("Finds", "finds"),
    ("All", "all"),
];

/// The line between the collections and the worlds in the Play list (a
/// combo box has no separators; this item cannot be chosen).
const SEPARATOR: &str = "\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}";

/// The Colours list's titles, in its order.
const PALETTES: [(&str, PaletteChoice); 5] = [
    ("Animal palettes", PaletteChoice::Animal),
    ("Random palettes", PaletteChoice::Random),
    ("Less random palettes", PaletteChoice::LessRandom),
    ("Time of day", PaletteChoice::TimeOfDay),
    ("Rainbow", PaletteChoice::Rainbow),
];

/// The Framing list's titles, in its order.
const FRAMINGS: [(&str, FramingChoice); 4] = [
    ("Rising", FramingChoice::Rising),
    ("Falling", FramingChoice::Falling),
    ("Thirds", FramingChoice::Thirds),
    ("Off", FramingChoice::Off),
];

/// The Look list's titles, in its order.
const LOOKS: [(&str, LookChoice); 2] = [
    ("Glow", LookChoice::Glow),
    ("Membranes", LookChoice::Membranes),
];

/// The Speed list's titles, in its order.
const SPEEDS: [(&str, SpeedChoice); 3] = [
    ("Calm", SpeedChoice::Calm),
    ("Normal", SpeedChoice::Normal),
    ("Lively", SpeedChoice::Lively),
];

/// The Creature size list's titles, in its order.
const SIZES: [(&str, SizeChoice); 3] = [
    ("Large", SizeChoice::Large),
    ("Normal", SizeChoice::Normal),
    ("Fine", SizeChoice::Fine),
];

/// NUL-terminated UTF-16.
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// A monitor: its position on the desktop and whether it is the primary.
struct Monitor {
    x: i32,
    y: i32,
    primary: bool,
}

unsafe extern "system" fn collect_monitor(
    monitor: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    data: LPARAM,
) -> windows_sys::core::BOOL {
    let empty = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        rcMonitor: empty,
        rcWork: empty,
        dwFlags: 0,
    };
    // SAFETY: `info` is a sized MONITORINFO and `monitor` the handle the
    // enumeration passed.
    if unsafe { GetMonitorInfoW(monitor, &mut info) } != 0 {
        // SAFETY: `data` is the `&mut Vec<Monitor>` that `monitors` passed
        // to the enumeration, which outlives it.
        let list = unsafe { &mut *(data as *mut Vec<Monitor>) };
        list.push(Monitor {
            x: info.rcMonitor.left,
            y: info.rcMonitor.top,
            primary: info.dwFlags & MONITORINFOF_PRIMARY != 0,
        });
    }
    1
}

/// The monitors left to right (then top to bottom), as the saver counts
/// them (`app` sorts winit's monitors the same way).
fn monitors() -> Vec<Monitor> {
    let mut list: Vec<Monitor> = Vec::new();
    // SAFETY: the callback only touches the vector passed through `data`
    // for the duration of the call.
    unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(collect_monitor),
            &mut list as *mut Vec<Monitor> as LPARAM,
        );
    }
    list.sort_by_key(|m| (m.x, m.y));
    if list.is_empty() {
        list.push(Monitor {
            x: 0,
            y: 0,
            primary: true,
        });
    }
    list
}

/// The Play list: the collections, a separator, then every shipped world
/// by name (sorted, any case); each item's `play` value, none for the
/// separator.
fn play_items() -> Vec<(String, Option<String>)> {
    let mut items: Vec<(String, Option<String>)> = COLLECTIONS
        .iter()
        .map(|(title, value)| ((*title).to_owned(), Some((*value).to_owned())))
        .collect();
    items.push((SEPARATOR.to_owned(), None));
    let mut names: Vec<String> = fluoddity_core::preset::shipped()
        .into_iter()
        .map(|p| p.name)
        .collect();
    names.sort_by_key(|n| n.to_lowercase());
    items.extend(names.into_iter().map(|n| (n.clone(), Some(n))));
    items
}

/// The dialog's state, hung on the window.
struct Dialog {
    play: HWND,
    /// The `play` value of each Play item (none for the separator).
    play_values: Vec<Option<String>>,
    /// The Play item chosen last, to step over the separator in the
    /// direction the choice moved.
    play_last: Cell<usize>,
    interval: HWND,
    palette: HWND,
    framing: HWND,
    look: HWND,
    speed: HWND,
    size: HWND,
    fps: HWND,
    subtitles: HWND,
    /// One checkbox per screen, left to right.
    screens: Vec<HWND>,
    /// "Support this project on Patreon", in blue, with a hand cursor.
    link: HWND,
    hand: HCURSOR,
    fonts: Vec<HFONT>,
    /// What the dialog started from.
    settings: Settings,
    /// Whether Save wrote the file (a `Cell`: the state is only ever
    /// reached through shared references, see `dialog`).
    saved: Cell<bool>,
}

/// The selected item of a combo box of this dialog.
fn selection(combo: HWND) -> usize {
    // SAFETY: `combo` is a live combo box of this dialog.
    unsafe { SendMessageW(combo, CB_GETCURSEL, 0, 0) }.max(0) as usize
}

/// Whether a checkbox of this dialog is ticked.
fn ticked(checkbox: HWND) -> bool {
    // SAFETY: `checkbox` is a live checkbox of this dialog.
    unsafe { SendMessageW(checkbox, BM_GETCHECK, 0, 0) as usize == CHECKED }
}

impl Dialog {
    /// The settings as the controls stand.
    fn read(&self) -> Settings {
        let s = self.settings.clone();
        Settings {
            play: self
                .play_values
                .get(selection(self.play))
                .cloned()
                .flatten()
                .unwrap_or_else(|| "best".to_owned()),
            interval: INTERVAL_CHOICES
                .get(selection(self.interval))
                .copied()
                .unwrap_or(s.interval),
            palette: PALETTES
                .get(selection(self.palette))
                .map_or(s.palette, |(_, p)| *p),
            framing: FRAMINGS
                .get(selection(self.framing))
                .map_or(s.framing, |(_, f)| *f),
            look: LOOKS.get(selection(self.look)).map_or(s.look, |(_, l)| *l),
            speed: SPEEDS
                .get(selection(self.speed))
                .map_or(s.speed, |(_, v)| *v),
            size: SIZES.get(selection(self.size)).map_or(s.size, |(_, v)| *v),
            fps: FPS_CHOICES
                .get(selection(self.fps))
                .copied()
                .unwrap_or(s.fps),
            subtitles: ticked(self.subtitles),
            monitors: self.screens.iter().map(|&c| ticked(c)).collect(),
            ..s
        }
        .normalized()
    }

    /// After a change of the Play list: off the separator (to the item
    /// past it, in the direction the choice moved), then the interval
    /// only for a collection played at it (one world plays without end,
    /// the showcase's tour has its own short slots).
    /// Set every control to `settings` (Reset: the defaults; saved only by
    /// Save).
    fn show(&self, settings: &Settings) {
        let set = |combo: HWND, index: Option<usize>| {
            // SAFETY: a live combo box of this dialog.
            unsafe { SendMessageW(combo, CB_SETCURSEL, index.unwrap_or(0), 0) };
        };
        let presets = fluoddity_core::preset::shipped();
        let playing = Play::parse(&settings.play, &presets);
        let play = self
            .play_values
            .iter()
            .position(|v| v.as_deref() == Some(playing.name()));
        set(self.play, play);
        self.play_last.set(play.unwrap_or(0));
        set(
            self.interval,
            INTERVAL_CHOICES
                .iter()
                .position(|&m| m == settings.interval),
        );
        set(
            self.palette,
            PALETTES.iter().position(|(_, p)| *p == settings.palette),
        );
        set(
            self.framing,
            FRAMINGS.iter().position(|(_, f)| *f == settings.framing),
        );
        set(
            self.look,
            LOOKS.iter().position(|(_, l)| *l == settings.look),
        );
        set(
            self.speed,
            SPEEDS.iter().position(|(_, v)| *v == settings.speed),
        );
        set(
            self.size,
            SIZES.iter().position(|(_, v)| *v == settings.size),
        );
        set(
            self.fps,
            FPS_CHOICES.iter().position(|&f| f == settings.fps),
        );
        let tick = |checkbox: HWND, on: bool| {
            // SAFETY: a live checkbox of this dialog.
            unsafe { SendMessageW(checkbox, BM_SETCHECK, usize::from(on), 0) };
        };
        tick(self.subtitles, settings.subtitles);
        let on = settings.screens_on(self.screens.len().max(1));
        for (&c, &on) in self.screens.iter().zip(&on) {
            tick(c, on);
        }
        self.play_changed();
    }

    fn play_changed(&self) {
        let mut index = selection(self.play);
        if self.play_values.get(index).is_some_and(Option::is_none) {
            index = if self.play_last.get() > index {
                index.saturating_sub(1)
            } else {
                (index + 1).min(self.play_values.len().saturating_sub(1))
            };
            // SAFETY: a live combo box of this dialog.
            unsafe { SendMessageW(self.play, CB_SETCURSEL, index, 0) };
        }
        self.play_last.set(index);
        let tour = COLLECTIONS.get(index).is_some_and(|c| c.1 == "showcase");
        let at_interval = index < COLLECTIONS.len() && !tour;
        // SAFETY: a live combo box of this dialog.
        unsafe { EnableWindow(self.interval, i32::from(at_interval)) };
    }
}

/// The dialog the state hangs on, if the window has one yet.
unsafe fn dialog<'a>(hwnd: HWND) -> Option<&'a Dialog> {
    // SAFETY: GWLP_USERDATA holds either 0 (the messages that come while
    // `run` builds the window and its controls) or the `Box<Dialog>`
    // pointer `run` sets once they exist, and clears before freeing it.
    let p = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const Dialog;
    // SAFETY: as above. Only shared references are handed out (the fields
    // that change are `Cell`s), so the nested calls Windows makes into the
    // window procedure while a handler runs (Save destroys the window,
    // which sends WM_DESTROY at once) may hold overlapping references; all
    // on this one thread.
    unsafe { p.as_ref() }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: a window procedure called by the system on the dialog's
    // thread with that window's handle.
    let state = unsafe { dialog(hwnd) };
    match msg {
        WM_COMMAND => {
            let id = (wparam & 0xffff) as u16;
            let code = (wparam >> 16) as u16;
            match (id, code) {
                (ID_PLAY, c) if u32::from(c) == CBN_SELCHANGE => {
                    if let Some(d) = state {
                        d.play_changed();
                    }
                }
                // The screen boxes tick and untick freely, in any order,
                // and Save always saves: with none ticked, the first screen
                // is saved on (`Settings::normalized`, in `read`).
                (id, _) if i32::from(id) == IDOK => {
                    if let Some(d) = state {
                        let settings = d.read();
                        match settings.save() {
                            Ok(()) => {
                                tracing::info!(
                                    play = settings.play,
                                    interval = settings.interval,
                                    palette = ?settings.palette,
                                    framing = ?settings.framing,
                                    fps = settings.fps,
                                    subtitles = settings.subtitles,
                                    monitors = ?settings.monitors,
                                    "settings saved from the dialog"
                                );
                                d.saved.set(true);
                                // SAFETY: our own live window.
                                unsafe { DestroyWindow(hwnd) };
                            }
                            Err(e) => {
                                tracing::error!(error = %e, "saving settings");
                                let (text, title) =
                                    (wide(&format!("Could not save: {e}")), wide(NAME));
                                // SAFETY: NUL-terminated strings.
                                unsafe {
                                    MessageBoxW(
                                        hwnd,
                                        text.as_ptr(),
                                        title.as_ptr(),
                                        MB_OK | MB_ICONERROR,
                                    );
                                }
                            }
                        }
                    }
                }
                (id, _) if i32::from(id) == IDCANCEL => {
                    // SAFETY: our own live window.
                    unsafe { DestroyWindow(hwnd) };
                }
                (ID_RESET, _) => {
                    if let Some(d) = state {
                        d.show(&Settings::default());
                        tracing::info!("options reset to the defaults (not saved yet)");
                    }
                }
                (ID_LINK, 0) => {
                    let (verb, url) = (wide("open"), wide(PATREON));
                    // SAFETY: NUL-terminated strings; null parameters are
                    // allowed.
                    unsafe {
                        ShellExecuteW(
                            hwnd,
                            verb.as_ptr(),
                            url.as_ptr(),
                            std::ptr::null(),
                            std::ptr::null(),
                            SW_SHOWNORMAL,
                        );
                    }
                    tracing::info!(url = PATREON, "support link");
                }
                _ => {}
            }
            0
        }
        WM_CTLCOLORSTATIC => {
            // The link in blue on the dialog's background.
            if state.is_some_and(|d| lparam as HWND == d.link) {
                let hdc = wparam as HDC;
                // SAFETY: `hdc` is the device context the system passes
                // for the static control being painted.
                unsafe {
                    SetTextColor(hdc, 0x00cc_6600);
                    SetBkMode(hdc, TRANSPARENT as i32);
                    return GetSysColorBrush(COLOR_BTNFACE) as LRESULT;
                }
            }
            // SAFETY: forwarding to the default procedure.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_SETCURSOR => {
            if let Some(d) = state
                && wparam as HWND == d.link
            {
                // SAFETY: a cursor handle loaded in `run`.
                unsafe { SetCursor(d.hand) };
                return 1;
            }
            // SAFETY: forwarding to the default procedure.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        DM_GETDEFID => (IDOK as LRESULT) | ((DC_HASDEFID as LRESULT) << 16),
        WM_CLOSE => {
            // SAFETY: our own live window.
            unsafe { DestroyWindow(hwnd) };
            0
        }
        WM_DESTROY => {
            // SAFETY: ends the message loop in `run`.
            unsafe { PostQuitMessage(0) };
            0
        }
        // SAFETY: forwarding to the default procedure.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Show the dialog over `parent` (the control panel's window, if the
/// host gave one) and run it to the end. Returns whether Save was
/// pressed.
pub fn run(parent: Option<isize>) -> Result<bool> {
    let settings = Settings::load();
    // SAFETY: plain calls with no pointers (a failure to set the DPI
    // mode only means a scaled window).
    let (instance, dpi) = unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        (GetModuleHandleW(std::ptr::null()), GetDpiForSystem())
    };
    let scale = |x: i32| x * dpi as i32 / 96;
    let font = |points: i32, weight: i32, underline: bool| -> HFONT {
        let face = wide("Segoe UI");
        // SAFETY: a NUL-terminated face name; the other arguments are
        // plain numbers.
        unsafe {
            CreateFontW(
                -(points * dpi as i32 / 72),
                0,
                0,
                0,
                weight,
                0,
                u32::from(underline),
                0,
                u32::from(DEFAULT_CHARSET),
                u32::from(OUT_DEFAULT_PRECIS),
                u32::from(CLIP_DEFAULT_PRECIS),
                u32::from(CLEARTYPE_QUALITY),
                u32::from(DEFAULT_PITCH | FF_DONTCARE),
                face.as_ptr(),
            )
        }
    };
    let normal = font(9, FW_NORMAL as i32, false);
    let bold = font(11, FW_BOLD as i32, false);
    let underlined = font(8, FW_NORMAL as i32, true);

    let class_name = wide("AlienAquariumConfigure");
    // SAFETY: the class name outlives the registration call; the
    // procedure is a valid `WNDPROC`; the background is a system colour
    // brush index as `winuser.h` allows.
    let class = unsafe {
        WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: std::ptr::null_mut(),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbrBackground: (COLOR_BTNFACE as usize + 1) as HBRUSH,
            lpszMenuName: std::ptr::null(),
            lpszClassName: class_name.as_ptr(),
        }
    };
    // SAFETY: a fully initialised class description.
    if unsafe { RegisterClassW(&class) } == 0 {
        anyhow::bail!("registering the dialog's window class");
    }

    // Layout in logical pixels.
    const WIDTH: i32 = 440;
    const MARGIN: i32 = 16;
    const LABEL_W: i32 = 140;
    const ROW: i32 = 34;
    let control_x = MARGIN + LABEL_W + 4;
    let control_w = WIDTH - MARGIN - control_x;
    // Play, Each world, Colours, Framing, Look, Speed, Creature size,
    // Frame rate, Subtitles, Screens.
    let rows = 10;
    let all = monitors();
    let screen_rows = (all.len() as i32 - 1) / 4;
    let height = 48 + rows * ROW + 22 * screen_rows + 64 + 26;

    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU;
    let ex_style: WINDOW_EX_STYLE = WS_EX_DLGMODALFRAME;
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: scale(WIDTH),
        bottom: scale(height),
    };
    // SAFETY: a valid rect pointer and plain styles.
    unsafe { AdjustWindowRectEx(&mut rect, style, 0, ex_style) };
    let (outer_w, outer_h) = (rect.right - rect.left, rect.bottom - rect.top);
    // SAFETY: plain queries.
    let (screen_w, screen_h) =
        unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    let heading_text = format!("{NAME} v{}", env!("CARGO_PKG_VERSION"));
    let title = wide(&heading_text);
    let owner: HWND = parent.map_or(std::ptr::null_mut(), |h| h as HWND);
    // SAFETY: the class is registered and the strings are NUL-terminated;
    // `owner` is the handle the host passed or null.
    let hwnd = unsafe {
        CreateWindowExW(
            ex_style,
            class_name.as_ptr(),
            title.as_ptr(),
            style,
            ((screen_w - outer_w) / 2).max(0),
            ((screen_h - outer_h) / 2).max(0),
            outer_w,
            outer_h,
            owner,
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        )
    };
    if hwnd.is_null() {
        anyhow::bail!("creating the dialog window");
    }

    let child = |class: &str,
                 text: &str,
                 style: WINDOW_STYLE,
                 id: u16,
                 x: i32,
                 y: i32,
                 w: i32,
                 h: i32|
     -> HWND {
        let (class, text) = (wide(class), wide(text));
        // SAFETY: `hwnd` is the live parent; strings are NUL-terminated;
        // the id travels in the menu slot as child windows require.
        let c = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                text.as_ptr(),
                WS_CHILD | WS_VISIBLE | style,
                scale(x),
                scale(y),
                scale(w),
                scale(h),
                hwnd,
                id as usize as HMENU,
                instance,
                std::ptr::null(),
            )
        };
        // SAFETY: a live child; the font handle stays valid until `run`
        // deletes it after the window is gone.
        unsafe { SendMessageW(c, WM_SETFONT, normal as usize, 1) };
        c
    };
    // A drop-down list; `shown` items fit in its open list before it
    // scrolls.
    let combo = |id: u16, y: i32, items: &[String], selected: usize, shown: i32| -> HWND {
        let c = child(
            "COMBOBOX",
            "",
            CBS_DROPDOWNLIST as WINDOW_STYLE | WS_VSCROLL | WS_TABSTOP,
            id,
            control_x,
            y,
            control_w,
            ROW + 18 * shown,
        );
        for item in items {
            let item = wide(item);
            // SAFETY: a live combo box and a NUL-terminated string.
            unsafe { SendMessageW(c, CB_ADDSTRING, 0, item.as_ptr() as LPARAM) };
        }
        // SAFETY: a live combo box.
        unsafe { SendMessageW(c, CB_SETCURSEL, selected, 0) };
        c
    };
    let label = |text: &str, y: i32| {
        child("STATIC", text, SS_LEFT, 0, MARGIN, y + 6, LABEL_W, 20);
    };

    let heading = child(
        "STATIC",
        &heading_text,
        SS_CENTER,
        0,
        MARGIN,
        12,
        WIDTH - 2 * MARGIN,
        24,
    );
    // SAFETY: a live child and a font that outlives the window.
    unsafe { SendMessageW(heading, WM_SETFONT, bold as usize, 1) };

    let mut y = 48;
    label("Play", y);
    let (play_titles, play_values): (Vec<String>, Vec<Option<String>>) =
        play_items().into_iter().unzip();
    let presets = fluoddity_core::preset::shipped();
    let playing = Play::parse(&settings.play, &presets);
    let play_selected = play_values
        .iter()
        .position(|v| v.as_deref() == Some(playing.name()))
        .unwrap_or(0);
    let play = combo(ID_PLAY, y, &play_titles, play_selected, 20);
    y += ROW;
    label("Each world", y);
    let interval_items: Vec<String> = INTERVAL_CHOICES
        .iter()
        .map(|&m| {
            if m == 1 {
                "1 minute".to_owned()
            } else {
                format!("{m} minutes")
            }
        })
        .collect();
    let interval = combo(
        ID_INTERVAL,
        y,
        &interval_items,
        INTERVAL_CHOICES
            .iter()
            .position(|&m| m == settings.interval)
            .unwrap_or(2),
        INTERVAL_CHOICES.len() as i32,
    );
    y += ROW;
    label("Colours", y);
    let palette_items: Vec<String> = PALETTES.iter().map(|(t, _)| (*t).to_owned()).collect();
    let palette = combo(
        ID_PALETTE,
        y,
        &palette_items,
        PALETTES
            .iter()
            .position(|(_, p)| *p == settings.palette)
            .unwrap_or(0),
        PALETTES.len() as i32,
    );
    y += ROW;
    label("Framing", y);
    let framing_items: Vec<String> = FRAMINGS.iter().map(|(t, _)| (*t).to_owned()).collect();
    let framing = combo(
        ID_FRAMING,
        y,
        &framing_items,
        FRAMINGS
            .iter()
            .position(|(_, f)| *f == settings.framing)
            .unwrap_or(0),
        FRAMINGS.len() as i32,
    );
    y += ROW;
    label("Look", y);
    let look_items: Vec<String> = LOOKS.iter().map(|(t, _)| (*t).to_owned()).collect();
    let look = combo(
        ID_LOOK,
        y,
        &look_items,
        LOOKS
            .iter()
            .position(|(_, l)| *l == settings.look)
            .unwrap_or(0),
        LOOKS.len() as i32,
    );
    y += ROW;
    label("Speed", y);
    let speed_items: Vec<String> = SPEEDS.iter().map(|(t, _)| (*t).to_owned()).collect();
    let speed = combo(
        ID_SPEED,
        y,
        &speed_items,
        SPEEDS
            .iter()
            .position(|(_, v)| *v == settings.speed)
            .unwrap_or(1),
        SPEEDS.len() as i32,
    );
    y += ROW;
    label("Creature size", y);
    let size_items: Vec<String> = SIZES.iter().map(|(t, _)| (*t).to_owned()).collect();
    let size = combo(
        ID_SIZE,
        y,
        &size_items,
        SIZES
            .iter()
            .position(|(_, v)| *v == settings.size)
            .unwrap_or(1),
        SIZES.len() as i32,
    );
    y += ROW;
    label("Frame rate", y);
    let fps_items: Vec<String> = FPS_CHOICES.iter().map(|&f| fps_label(f)).collect();
    let fps = combo(
        ID_FPS,
        y,
        &fps_items,
        FPS_CHOICES
            .iter()
            .position(|&f| f == settings.fps)
            .unwrap_or(0),
        FPS_CHOICES.len() as i32,
    );
    y += ROW;
    label("Subtitles", y);
    let subtitles = child(
        "BUTTON",
        "On",
        BS_AUTOCHECKBOX as WINDOW_STYLE | WS_TABSTOP,
        ID_SUBTITLES,
        control_x,
        y + 6,
        56,
        20,
    );
    // SAFETY: a live checkbox.
    unsafe { SendMessageW(subtitles, BM_SETCHECK, usize::from(settings.subtitles), 0) };
    y += ROW;
    label("Screens", y);
    // One checkbox per screen, left to right, the primary marked; four
    // to a row, each after the last by its own width: a box's click area
    // is its whole width, so "1 (main)" at a fixed spacing would cover
    // box 2 and take its clicks.
    let on = settings.screens_on(all.len());
    let mut next_x = control_x;
    let screens: Vec<HWND> = all
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let title = if m.primary {
                format!("{} (main)", i + 1)
            } else {
                (i + 1).to_string()
            };
            let (col, row) = (i % 4, i / 4);
            if col == 0 {
                next_x = control_x;
            }
            let width = if m.primary { 90 } else { 46 };
            let c = child(
                "BUTTON",
                &title,
                BS_AUTOCHECKBOX as WINDOW_STYLE | WS_TABSTOP,
                ID_SCREEN + i as u16,
                next_x,
                y + 6 + row as i32 * 22,
                width,
                20,
            );
            next_x += width + 6;
            // SAFETY: a live checkbox.
            unsafe { SendMessageW(c, BM_SETCHECK, usize::from(on[i]), 0) };
            c
        })
        .collect();
    y += ROW + 22 * screen_rows;
    let button_w = 90;
    child(
        "BUTTON",
        "Save",
        BS_DEFPUSHBUTTON as WINDOW_STYLE | WS_TABSTOP,
        IDOK as u16,
        WIDTH - MARGIN - 2 * button_w - 8,
        y + 10,
        button_w,
        28,
    );
    child(
        "BUTTON",
        "Cancel",
        BS_PUSHBUTTON as WINDOW_STYLE | WS_TABSTOP,
        IDCANCEL as u16,
        WIDTH - MARGIN - button_w,
        y + 10,
        button_w,
        28,
    );
    // Under the buttons, right-aligned: the support link.
    let link = child(
        "STATIC",
        "Support this project on Patreon",
        SS_RIGHT | SS_NOTIFY,
        ID_LINK,
        WIDTH - MARGIN - 220,
        y + 54,
        220,
        18,
    );
    // SAFETY: a live child and a font that outlives the window.
    unsafe { SendMessageW(link, WM_SETFONT, underlined as usize, 1) };
    // SAFETY: a stock cursor.
    let hand = unsafe { LoadCursorW(std::ptr::null_mut(), IDC_HAND) };

    let dialog = Box::new(Dialog {
        play,
        play_values,
        play_last: Cell::new(play_selected),
        interval,
        palette,
        framing,
        look,
        speed,
        size,
        fps,
        subtitles,
        screens,
        link,
        hand,
        fonts: vec![normal, bold, underlined],
        settings,
        saved: Cell::new(false),
    });
    let dialog = Box::into_raw(dialog);
    // SAFETY: the pointer stays valid until after the message loop, when
    // it is turned back into a box below.
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, dialog as isize);
        (*dialog).play_changed();
        ShowWindow(hwnd, SW_SHOWNORMAL);
        SetForegroundWindow(hwnd);
    }
    // SAFETY: a live window.
    let window_dpi = unsafe { GetDpiForWindow(hwnd) };
    tracing::info!(dpi, window_dpi, parent = ?parent, "settings dialog open");

    // SAFETY: `MSG` is plain data for which all zeroes is valid.
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    // SAFETY: the classic message loop; `msg` is a valid out-pointer and
    // the loop ends when `WM_DESTROY` posts the quit message.
    unsafe {
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            if IsDialogMessageW(hwnd, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
    // SAFETY: the window's pointer to the state is cleared first (harmless
    // on a destroyed window; one still alive, if the loop ended another way,
    // then finds 0), so nothing dereferences it once it is freed; the
    // pointer came from `Box::into_raw` above.
    let dialog = unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        Box::from_raw(dialog)
    };
    for font in &dialog.fonts {
        // SAFETY: fonts created above and no longer selected anywhere.
        unsafe { DeleteObject(*font) };
    }
    Ok(dialog.saved.get())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn play_list_has_collections_a_separator_and_every_world() {
        let items = play_items();
        let presets = fluoddity_core::preset::shipped();
        assert_eq!(items.len(), COLLECTIONS.len() + 1 + presets.len());
        assert_eq!(items[COLLECTIONS.len()].1, None);
        for p in &presets {
            let play = Play::parse(&p.name, &presets);
            assert!(
                items.iter().any(|(_, v)| v.as_deref() == Some(play.name())),
                "{} missing",
                p.name
            );
        }
    }
}
