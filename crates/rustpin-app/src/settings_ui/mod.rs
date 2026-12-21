//! 现代化自绘设置中心窗口模块。
//!
//! 职责划分：
//! - `mod.rs`：窗口生命周期、Win32 消息循环、滚动条拖拽、热键录制、定时器（提示淡出与重置二次确认）、
//!   模态文件/目录浏览与配置导入导出调度，以及单行原生 `EDIT` 子类化；
//! - [`controls`]：复选框/下拉/输入框/只读路径预览公共表单控件、吸顶标题栏、现代半透明滚动条与下拉浮层绘制；
//! - [`pages`]：8 个侧边栏分页（系统、截图与贴图、标注、保存、文字识别、快捷键、配置迁移、关于）的内容布局与绘制。

mod controls;
mod pages;

use std::cell::RefCell;
use std::path::PathBuf;
use std::process::Command;
use std::sync::mpsc::{self, Receiver};
use std::time::Instant;

use rustpin_core::{PhysicalPoint, PhysicalRect, Rgba};
use rustpin_ocr::{detect_local_ocr_paths, AiVisionOcrEngine};
use rustpin_platform::{
    format_hotkey, parse_hotkey, pick_file_dialog, pick_folder_dialog, save_file_dialog,
    PlatformError, DEFAULT_CAPTURE_HOTKEY, DEFAULT_PIN_HOTKEY, DEFAULT_QUICK_COPY_HOTKEY,
    DEFAULT_TOGGLE_PINS_HOTKEY, MAX_EXTRA_CAPTURE_HOTKEYS,
};
use tracing::{error, info};
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreateSolidBrush, DeleteObject, EndPaint, InvalidateRect, SetBkColor,
    SetTextColor, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH,
    FF_DONTCARE, FW_NORMAL, HBRUSH, HDC, HFONT, OUT_DEFAULT_PRECIS, PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::Ime::ImmGetVirtualKey;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, MapVirtualKeyW, ReleaseCapture, SetCapture, SetFocus, MAPVK_VSC_TO_VK, VK_CONTROL,
    VK_ESCAPE, VK_MENU, VK_PROCESSKEY, VK_RETURN, VK_SHIFT, VK_SNAPSHOT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, CreateWindowExW, DefWindowProcW, GetClientRect, GetParent, GetSystemMetrics,
    GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW, KillTimer, MoveWindow, PostMessageW,
    PostQuitMessage, RegisterClassW, SendMessageW, SetForegroundWindow, SetTimer,
    SetWindowLongPtrW, SetWindowTextW, ShowWindow, CS_HREDRAW, CS_VREDRAW, EN_CHANGE, EN_KILLFOCUS,
    ES_AUTOHSCROLL, GWLP_USERDATA, GWLP_WNDPROC, HTCLIENT, MINMAXINFO, SM_CXSCREEN, SM_CYSCREEN,
    SW_HIDE, SW_SHOW, WM_CHAR, WM_CLOSE, WM_COMMAND, WM_CTLCOLOREDIT, WM_DESTROY, WM_ERASEBKGND,
    WM_GETMINMAXINFO, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_PAINT, WM_SETCURSOR, WM_SETFONT, WM_SIZE, WM_SYSKEYDOWN, WM_SYSKEYUP,
    WM_TIMER, WM_USER, WNDCLASSW, WNDPROC, WS_CHILD, WS_CLIPCHILDREN, WS_OVERLAPPEDWINDOW,
    WS_VISIBLE,
};

use crate::canvas::COLOR_PALETTE;
use crate::config::{apply_auto_start, AnnotationPrefs, AppConfig, DataDirSwitchOutcome};
use crate::floating_ui::{
    apply_cursor, apply_window_app_icon, apply_window_theme, blit_surface_with_pipeline,
    draw_modern_button, mouse_point, panel_theme_for_config, rgba_to_colorref, track_mouse_leave,
    window_scale_factor, ButtonStyle, ButtonVariant, CursorKind, WM_MOUSELEAVE,
};
use crate::icons::{draw_settings_icon, SettingsIconKind};
use crate::render::Surface;
use crate::text::{FontSet, TextAlign, TextRun, TextStyle};
use crate::theme::{self, WHITE};
use crate::updater::{
    cached_available_update, check_latest_release, download_and_install,
    set_cached_available_update, sync_cached_from_check_result, DownloadProgress, ReleaseCheck,
    UpdateCheckResult, UpdateSource, UpdateSourcePref,
};

use self::controls::{draw_overlay_layer, OverlaySnapshot, PageCtx};
use self::pages::{render_active_tab, TabView};

const SETTINGS_CLASS: windows::core::PCWSTR = w!("RustPin.SettingsWindow");
const WM_AI_TEST_DONE: u32 = WM_USER + 61;
/// 设置页内检查更新导致新版本状态变化时，通知主控制器刷新托盘提示。
pub const WM_UPDATE_STATE_CHANGED: u32 = WM_USER + 142;
const TIMER_UPDATE: usize = 103;
const TIMER_ANIM: usize = 104;
const EM_SETSEL: u32 = 0x00B1;
const EM_SETPASSWORDCHAR: u32 = 0x00CC;
const EM_SETMARGINS: u32 = 0x00D3;
const EC_LEFTMARGIN: usize = 0x0001;
const EC_RIGHTMARGIN: usize = 0x0002;
const TAB_ANIM_MS: u64 = 210;
const DROPDOWN_ANIM_MS: u64 = 155;
const ANIM_TICK_MS: u32 = 10;
const TAB_PILL_DAMP_SPEED: f32 = 22.0;
const SCROLL_DAMP_SPEED: f32 = 17.5;
const TIMER_NOTICE_HIDE: usize = 101;
const TIMER_RESET_CONFIRM: usize = 102;
const NOTICE_DURATION_MS: u32 = 3500;
const RESET_CONFIRM_DURATION_MS: u32 = 3500;
const UPDATE_BADGE_RED: Rgba = Rgba::new(0xEF, 0x44, 0x44, 0xFF);

pub(super) const THEME_MODE_OPTIONS: [(&str, &str); 3] = [
    ("system", "跟随系统（推荐）"),
    ("light", "浅色"),
    ("dark", "深色"),
];

pub(super) const UPDATE_INTERVAL_OPTIONS: [(&str, &str); 3] =
    [("daily", "每天"), ("weekly", "每周"), ("manual", "仅手动")];

pub(super) const UPDATE_SOURCE_OPTIONS: [(&str, &str); 2] =
    [("cnb", "CNB 国内源"), ("github", "GitHub")];

enum UpdateEvent {
    Checked(ReleaseCheck),
    Progress(DownloadProgress),
    Installed(Result<(), String>),
}

enum PpOcrEvent {
    Progress {
        name: String,
        progress: DownloadProgress,
    },
    Finished(Result<String, String>),
}

pub(super) const AI_PROTOCOL_OPTIONS: [(&str, &str); 3] = [
    ("openai", "OpenAI 兼容协议（/chat/completions）"),
    ("ollama", "Ollama 原生协议（/api/chat）"),
    ("anthropic", "Anthropic 协议（/v1/messages）"),
];

pub(super) const HISTORY_LIMIT_OPTIONS: [(usize, &str); 4] = [
    (20, "保留 20 条"),
    (50, "保留 50 条（推荐）"),
    (100, "保留 100 条"),
    (200, "保留 200 条"),
];

pub(super) const SNAP_MODE_OPTIONS: [(bool, &str); 2] = [
    (false, "智能最小 UI 元素（推荐）"),
    (true, "仅检测顶层窗口"),
];

pub(super) const PIN_CARD_STYLE_OPTIONS: [(&str, &str); 2] = [
    ("elevated", "主题色光晕（推荐）"),
    ("minimal", "极简柔和灰影"),
];

pub(super) const PIN_DBLCLK_OPTIONS: [(&str, &str); 3] = [
    ("close", "关闭贴图（默认）"),
    ("reset", "还原 100% 原始尺寸"),
    ("none", "无动作"),
];

pub(super) const SAVE_NAME_FORMAT_OPTIONS: [(&str, &str); 2] = [
    ("datetime", "日期时间（2026-12-12_01-32-00）"),
    ("timestamp", "Unix 时间戳（1733900000）"),
];

pub(super) const ANNO_THICKNESS_OPTIONS: [(u32, &str); 5] = [
    (2, "2 px（极细）"),
    (4, "4 px（偏细）"),
    (6, "6 px（推荐）"),
    (10, "10 px（偏粗）"),
    (16, "16 px（醒目）"),
];

pub(super) const ANNO_TEXT_SIZE_OPTIONS: [(u32, &str); 5] = [
    (16, "16 px"),
    (22, "22 px"),
    (36, "36 px"),
    (50, "50 px（默认）"),
    (64, "64 px"),
];

pub(super) const ANNO_CORNER_RADIUS_OPTIONS: [(u32, &str); 4] = [
    (0, "0 px（直角）"),
    (6, "6 px（微圆角）"),
    (12, "12 px（柔圆角）"),
    (24, "24 px（大圆角）"),
];

pub(super) const WATERMARK_ANGLE_OPTIONS: [(i32, &str); 4] = [
    (-30, "-30°（推荐）"),
    (-45, "-45°"),
    (0, "0°（水平）"),
    (30, "30°"),
];

pub(super) const WATERMARK_OPACITY_OPTIONS: [(u8, &str); 4] = [
    (15, "15%（极淡）"),
    (28, "28%（推荐）"),
    (45, "45%（适中）"),
    (65, "65%（清晰）"),
];

pub(super) const OCR_OPTIONS: [(&str, &str); 4] = [
    ("local", "本地 OCR（默认）"),
    ("windows", "Windows 原生 OCR"),
    ("pp_ocr", "PP-OCR"),
    ("ai", "AI 多模态 OCR"),
];
pub(super) const PP_OCR_MODEL_OPTIONS: [(&str, &str); 2] =
    [("small", "轻量（Small）"), ("medium", "完整（Medium）")];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NoticeKind {
    Success,
    Warning,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SettingsTab {
    System,
    Capture,
    Annotation,
    Save,
    Ocr,
    Shortcuts,
    ConfigMigration,
    About,
}

impl SettingsTab {
    const ALL: [Self; 8] = [
        Self::System,
        Self::Capture,
        Self::Annotation,
        Self::Save,
        Self::Ocr,
        Self::Shortcuts,
        Self::ConfigMigration,
        Self::About,
    ];

    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::System => "系统",
            Self::Capture => "截图与贴图",
            Self::Annotation => "标注",
            Self::Save => "保存",
            Self::Ocr => "文字识别",
            Self::Shortcuts => "快捷键",
            Self::ConfigMigration => "配置迁移",
            Self::About => "关于",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DropdownId {
    ThemeMode,
    UpdateInterval,
    UpdateSource,
    HistoryLimit,
    SnapMode,
    PinCardStyle,
    PinDoubleClick,
    SaveNameFormat,
    AnnoThickness,
    AnnoTextSize,
    AnnoCornerRadius,
    WatermarkAngle,
    WatermarkOpacity,
    OcrEngine,
    PpOcrModel,
    AiProtocol,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum InputId {
    FilePrefix,
    WatermarkText,
    AiOcrEndpoint,
    AiOcrModel,
    AiOcrApiKey,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PathField {
    SaveDir,
    LocalOcrBridge,
    LocalOcrExe,
    LocalOcrDir,
    PpOcrModels,
}

#[derive(Debug, Clone, Default)]
pub struct ActiveHotkeys {
    pub capture: String,
    pub capture_extra: Vec<Option<String>>,
    pub quick_copy: Option<String>,
    pub delayed_capture: Option<String>,
    pub pin: Option<String>,
    pub toggle_pins: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HotkeyTarget {
    Capture,
    CaptureExtra(usize),
    NewCaptureExtra,
    QuickCopy,
    DelayedCapture,
    Pin,
    TogglePins,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ControlId {
    Tab(SettingsTab),
    ResetDefaults,
    CheckAutoStart,
    CheckStartupNotification,
    CheckAutoSave,
    CheckShowGuide,
    CheckPinTopmost,
    CheckTextOutline,
    CheckOcrFallback,
    Dropdown(DropdownId),
    DropdownOption(DropdownId, usize),
    Input(InputId),
    BrowseFolder(PathField),
    BrowseFile(PathField),
    ClearPath(PathField),
    BrowseDataDir,
    ResetDataDir,
    ToggleAiKeyVisibility,
    RecordHotkey(HotkeyTarget),
    ResetHotkey(HotkeyTarget),
    AddCaptureHotkey,
    RemoveCaptureHotkey(usize),
    ResetPalette,
    ResetAnnotationPrefs,
    ExportConfig,
    ImportConfig,
    ExportLog,
    OpenConfigDir,
    OpenSaveDir,
    OpenRepository,
    OpenIssue,
    AutoDetectLocalOcr,
    TestAiOcr,
    CheckUpdate,
    DownloadPpOcr,
    ScrollbarTrack,
    ScrollbarThumb,
}

fn input_field_mut(cfg: &mut AppConfig, id: InputId) -> &mut String {
    match id {
        InputId::FilePrefix => &mut cfg.file_prefix,
        InputId::WatermarkText => &mut cfg.annotation.watermark_text,
        InputId::AiOcrEndpoint => &mut cfg.ai_ocr_endpoint,
        InputId::AiOcrModel => &mut cfg.ai_ocr_model,
        InputId::AiOcrApiKey => &mut cfg.ai_ocr_api_key,
    }
}

fn path_field_mut(cfg: &mut AppConfig, field: PathField) -> &mut String {
    match field {
        PathField::SaveDir => &mut cfg.save_dir,
        PathField::LocalOcrBridge => &mut cfg.local_ocr_bridge,
        PathField::LocalOcrExe => &mut cfg.local_ocr_exe,
        PathField::LocalOcrDir => &mut cfg.local_ocr_dir,
        PathField::PpOcrModels => &mut cfg.pp_ocr_models,
    }
}

enum ModalDialogAction {
    BrowseFolder {
        field: PathField,
        title: &'static str,
        initial: Option<PathBuf>,
    },
    BrowseFile {
        field: PathField,
        title: &'static str,
        filter: &'static str,
        initial: Option<PathBuf>,
    },
    BrowseDataDir {
        initial: Option<PathBuf>,
    },
    ResetDataDir,
    ExportConfig {
        toml: String,
    },
    ImportConfig,
    ExportLog {
        config: Box<AppConfig>,
    },
}

#[derive(Clone, Copy)]
pub(super) struct HitItem {
    pub id: ControlId,
    pub rect: PhysicalRect,
}

struct SettingsState {
    hwnd: HWND,
    inline_edit: HWND,
    inline_edit_font: HFONT,
    edit_bg_brush: HBRUSH,
    edit_bg_dark: bool,
    syncing_edit: bool,
    scale: f32,
    width: i32,
    height: i32,
    fonts: FontSet,
    bgra: Vec<u8>,
    config: AppConfig,
    active_hotkeys: ActiveHotkeys,
    recording_hotkey: Option<HotkeyTarget>,
    tab: SettingsTab,
    /// 连续浮点指示胶囊位置（阻尼追随目标分页，连点 A→B→C 绝不回跳）。
    tab_indicator_pos: f32,
    tab_anim_start: Option<Instant>,
    /// 切页前右侧内容区像素快照（含 DirectWrite 文本），用于 Crossfade 淡出过渡。
    tab_prev_snapshot: Vec<u8>,
    tab_prev_size: (i32, i32),
    /// 上一次已完成渲染的右侧内容区像素快照（随时可供下次切页零开销捕获）。
    last_content_snapshot: Vec<u8>,
    last_content_size: (i32, i32),
    scroll_y: i32,
    /// 连续浮点滚动位置与目标位置（帧率无关指数阻尼逼近，兼容触控板细粒度滚动）。
    scroll_pos: f32,
    scroll_target: f32,
    scroll_anim_active: bool,
    max_scroll: i32,
    scrollbar_track: Option<PhysicalRect>,
    scrollbar_thumb: Option<PhysicalRect>,
    dragging_scrollbar: Option<(i32, i32)>,
    hovered: Option<ControlId>,
    open_dropdown: Option<(DropdownId, PhysicalRect)>,
    dropdown_anim_start: Option<Instant>,
    anim_last_tick: Option<Instant>,
    anim_timer_active: bool,
    focused_input: Option<InputId>,
    tracking: bool,
    confirm_reset: bool,
    show_ai_api_key: bool,
    saved_notice: Option<(NoticeKind, String)>,
    ai_testing: bool,
    ai_test_status: Option<(bool, String)>,
    update_checking: bool,
    update_status: Option<(bool, String, Option<String>)>,
    update_available: Option<(String, UpdateSource)>,
    update_installing: bool,
    download_progress: Option<DownloadProgress>,
    update_events: Option<Receiver<UpdateEvent>>,
    pp_ocr_downloading: bool,
    pp_ocr_status: Option<String>,
    pp_ocr_events: Option<Receiver<PpOcrEvent>>,
    hits: Vec<HitItem>,
    on_saved: Box<dyn Fn(AppConfig) -> (ActiveHotkeys, Option<String>)>,
}

thread_local! {
    static SETTINGS_WIN: RefCell<Option<SettingsState>> = const { RefCell::new(None) };
    static CONTROLLER_HWND: RefCell<HWND> = const { RefCell::new(HWND(std::ptr::null_mut())) };
}

/// 绑定主控制器窗口句柄，用于更新状态变更后同步刷新托盘提示。
pub fn set_controller_hwnd(hwnd: HWND) {
    CONTROLLER_HWND.with(|slot| *slot.borrow_mut() = hwnd);
}

/// 当主题模式或系统深浅色变化时，若设置窗口已打开则同步标题栏、输入框画刷与界面重绘。
pub fn refresh_theme_if_open() {
    let hwnd_opt = SETTINGS_WIN.with(|slot| {
        let mut guard = slot.borrow_mut();
        let st = guard.as_mut()?;
        sync_edit_brush(st);
        Some(st.hwnd)
    });
    if let Some(hwnd) = hwnd_opt {
        apply_window_theme(hwnd);
        unsafe {
            let _ = InvalidateRect(hwnd, None, false);
        }
    }
}

fn tab_index(tab: SettingsTab) -> usize {
    SettingsTab::ALL.iter().position(|&t| t == tab).unwrap_or(0)
}

fn sync_edit_brush(st: &mut SettingsState) {
    let dark = theme::is_dark();
    if st.edit_bg_dark == dark && !st.edit_bg_brush.0.is_null() {
        return;
    }
    unsafe {
        if !st.edit_bg_brush.0.is_null() {
            let _ = DeleteObject(st.edit_bg_brush);
        }
        st.edit_bg_brush = CreateSolidBrush(COLORREF(rgba_to_colorref(theme::palette().input_bg)));
        st.edit_bg_dark = dark;
        let _ = InvalidateRect(st.inline_edit, None, true);
    }
}

fn ensure_anim_timer(st: &mut SettingsState) {
    if !st.anim_timer_active {
        st.anim_last_tick = Some(Instant::now());
        unsafe {
            if SetTimer(st.hwnd, TIMER_ANIM, ANIM_TICK_MS, None) != 0 {
                st.anim_timer_active = true;
            }
        }
    }
}

fn has_active_animation(st: &SettingsState) -> bool {
    let pill_dist = (tab_index(st.tab) as f32 - st.tab_indicator_pos).abs();
    st.tab_anim_start.is_some()
        || pill_dist > 0.004
        || st.scroll_anim_active
        || (st.open_dropdown.is_some() && st.dropdown_anim_start.is_some())
}

/// 在右侧内容视口上将上一页快照与当前帧做快速整数 Crossfade 混合（带轻微上浮视差）。
fn blend_content_crossfade(
    frame_bgra: &mut [u8],
    frame_size: (usize, usize),
    vp_origin: (usize, usize),
    prev_snapshot: &[u8],
    prev_size: (i32, i32),
    progress: f32,
    scale: f32,
) {
    let (frame_w, frame_h) = frame_size;
    let (vp_x, vp_y) = vp_origin;
    let (pw, ph) = (prev_size.0.max(0) as usize, prev_size.1.max(0) as usize);
    if pw == 0 || ph == 0 || prev_snapshot.len() < pw * ph * 4 {
        return;
    }
    let vp_w = frame_w.saturating_sub(vp_x).min(pw);
    let vp_h = frame_h.saturating_sub(vp_y).min(ph);
    if vp_w == 0 || vp_h == 0 {
        return;
    }
    let eased = theme::ease_out_quint(progress);
    // 旧页透明度随曲线平方快速衰减，避免两页文字长时间重叠发灰。
    let old_w = (((1.0 - eased) * (1.0 - eased)) * 256.0)
        .round()
        .clamp(0.0, 256.0) as u32;
    if old_w == 0 {
        return;
    }
    let new_w = 256 - old_w;
    let drift_y = (eased * 8.0 * scale).round() as usize;

    for row in 0..vp_h {
        let src_row = row + drift_y;
        if src_row >= ph {
            break;
        }
        let dst_off = ((vp_y + row) * frame_w + vp_x) * 4;
        let src_off = (src_row * pw) * 4;
        let byte_w = vp_w * 4;
        let dst_slice = &mut frame_bgra[dst_off..dst_off + byte_w];
        let src_slice = &prev_snapshot[src_off..src_off + byte_w];
        for (d, &s) in dst_slice.iter_mut().zip(src_slice.iter()) {
            *d = ((*d as u32 * new_w + s as u32 * old_w) >> 8) as u8;
        }
    }
}

/// 将当前帧右侧内容视口拷贝至缓存（供下一次切页 Crossfade 复用，包含 DirectWrite 文字）。
fn capture_content_snapshot(
    frame_bgra: &[u8],
    frame_w: usize,
    frame_h: usize,
    vp_x: usize,
    vp_y: usize,
    out_buf: &mut Vec<u8>,
    out_size: &mut (i32, i32),
) {
    let vp_w = frame_w.saturating_sub(vp_x);
    let vp_h = frame_h.saturating_sub(vp_y);
    if vp_w == 0 || vp_h == 0 {
        *out_size = (0, 0);
        return;
    }
    let need = vp_w * vp_h * 4;
    if out_buf.len() != need {
        out_buf.resize(need, 0);
    }
    let byte_w = vp_w * 4;
    for row in 0..vp_h {
        let src_off = ((vp_y + row) * frame_w + vp_x) * 4;
        let dst_off = row * byte_w;
        out_buf[dst_off..dst_off + byte_w].copy_from_slice(&frame_bgra[src_off..src_off + byte_w]);
    }
    *out_size = (vp_w as i32, vp_h as i32);
}

fn notify_controller_update_state() {
    let target = CONTROLLER_HWND.with(|slot| *slot.borrow());
    if !target.0.is_null() {
        unsafe {
            let _ = PostMessageW(target, WM_UPDATE_STATE_CHANGED, WPARAM(0), LPARAM(0));
        }
    }
}

/// 后台静默发现新版本后，若设置窗口已打开，立刻同步红点与“关于”页提示。
pub fn refresh_update_badge() {
    let cached = cached_available_update();
    let hwnd_opt = SETTINGS_WIN.with(|slot| {
        let mut guard = slot.borrow_mut();
        let st = guard.as_mut()?;
        if !st.update_checking && !st.update_installing {
            if st.config.auto_check_update {
                if let Some(info) = cached {
                    st.update_available = Some((info.latest.clone(), info.source));
                    if st.update_status.is_none() {
                        st.update_status = Some((
                            true,
                            format!(
                                "发现新版本 {}（{}），点击右侧按钮一键更新",
                                info.latest,
                                info.source.label()
                            ),
                            Some(info.url),
                        ));
                    }
                } else {
                    st.update_available = None;
                }
            } else {
                st.update_available = None;
            }
        }
        Some(st.hwnd)
    });
    if let Some(hwnd) = hwnd_opt {
        unsafe {
            let _ = InvalidateRect(hwnd, None, false);
        }
    }
}

/// 当用户在托盘菜单中忽略或关闭更新提醒时，若设置窗口已打开则同步刷新配置与红点。
pub fn sync_external_update_prefs(auto_check_update: bool, ignored_version: &str) {
    let hwnd_opt = SETTINGS_WIN.with(|slot| {
        let mut guard = slot.borrow_mut();
        let st = guard.as_mut()?;
        st.config.auto_check_update = auto_check_update;
        st.config.ignored_update_version = ignored_version.to_string();
        st.config.skipped_version = ignored_version.to_string();
        if !auto_check_update {
            st.config.update_check_interval = "manual".into();
        }
        if !st.update_checking && !st.update_installing {
            st.update_available = None;
            st.update_status = None;
        }
        Some(st.hwnd)
    });
    if let Some(hwnd) = hwnd_opt {
        unsafe {
            let _ = InvalidateRect(hwnd, None, false);
        }
    }
}

/// 由主线程同步后台检查元数据，避免设置页的旧副本覆盖新时间戳。
pub fn sync_update_metadata(config: &AppConfig) {
    SETTINGS_WIN.with(|slot| {
        if let Some(st) = slot.borrow_mut().as_mut() {
            if st.config.update_source == config.update_source {
                st.config.copy_update_metadata(config);
            }
        }
    });
}

pub fn update_is_busy() -> bool {
    SETTINGS_WIN.with(|slot| {
        slot.borrow()
            .as_ref()
            .is_some_and(|st| st.update_checking || st.update_installing)
    })
}

/// 当前设置中心窗口是否处于打开状态。
pub fn is_open() -> bool {
    SETTINGS_WIN.with(|slot| slot.borrow().is_some())
}

/// 当前设置中心是否正在录制全局快捷键。
pub fn is_recording_hotkey() -> bool {
    SETTINGS_WIN.with(|slot| {
        slot.borrow()
            .as_ref()
            .is_some_and(|st| st.recording_hotkey.is_some())
    })
}

/// 打开或前置统一主题自绘的现代化设置中心窗口。
pub fn open_settings_window(
    current: &AppConfig,
    active_hotkeys: ActiveHotkeys,
    on_saved: impl Fn(AppConfig) -> (ActiveHotkeys, Option<String>) + 'static,
) -> Result<(), PlatformError> {
    open_settings_window_inner(current, active_hotkeys, None, false, on_saved)
}

/// 打开设置中心并直接定位至“关于”页；`auto_start_update = true` 时立即开始一键下载更新。
pub fn open_settings_about(
    current: &AppConfig,
    active_hotkeys: ActiveHotkeys,
    auto_start_update: bool,
    on_saved: impl Fn(AppConfig) -> (ActiveHotkeys, Option<String>) + 'static,
) -> Result<(), PlatformError> {
    open_settings_window_inner(
        current,
        active_hotkeys,
        Some(SettingsTab::About),
        auto_start_update,
        on_saved,
    )
}

fn open_settings_window_inner(
    current: &AppConfig,
    active_hotkeys: ActiveHotkeys,
    initial_tab: Option<SettingsTab>,
    auto_start_update: bool,
    on_saved: impl Fn(AppConfig) -> (ActiveHotkeys, Option<String>) + 'static,
) -> Result<(), PlatformError> {
    let existing = SETTINGS_WIN.with(|s| s.borrow().as_ref().map(|st| st.hwnd));
    if let Some(hwnd) = existing {
        SETTINGS_WIN.with(|s| {
            if let Some(st) = s.borrow_mut().as_mut() {
                st.config = current.clone();
                st.active_hotkeys = active_hotkeys;
                st.recording_hotkey = None;
                st.confirm_reset = false;
                st.saved_notice = None;
                if let Some(tab) = initial_tab {
                    st.tab = tab;
                    st.scroll_y = 0;
                    st.open_dropdown = None;
                }
                sync_cached_update_into_state(st);
                if auto_start_update {
                    start_check_or_install_update(hwnd, st);
                }
            }
        });
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
            let _ = InvalidateRect(hwnd, None, false);
        }
        return Ok(());
    }

    let hinst = unsafe { GetModuleHandleW(None)? };
    let wc = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(settings_wnd_proc),
        hInstance: hinst.into(),
        lpszClassName: SETTINGS_CLASS,
        ..Default::default()
    };
    unsafe {
        RegisterClassW(&wc);
    }

    let sx = unsafe { GetSystemMetrics(SM_CXSCREEN) };
    let sy = unsafe { GetSystemMetrics(SM_CYSCREEN) };
    let scale = window_scale_factor(HWND::default());
    let win_w = ((900.0 * scale).round() as i32).min(sx - 64).max(720);
    let win_h = ((650.0 * scale).round() as i32).min(sy - 80).max(520);
    let x = ((sx - win_w) / 2).max(16);
    let y = ((sy - win_h) / 2).max(16);

    let hwnd = unsafe {
        CreateWindowExW(
            Default::default(),
            SETTINGS_CLASS,
            w!("RustPin 配置"),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN | WS_VISIBLE,
            x,
            y,
            win_w,
            win_h,
            None,
            None,
            hinst,
            None,
        )?
    };
    apply_window_app_icon(hwnd);
    apply_window_theme(hwnd);

    let scale = window_scale_factor(hwnd);
    let mut rc = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut rc);
    }
    let cw = (rc.right - rc.left).max(1);
    let ch = (rc.bottom - rc.top).max(1);

    let inline_edit_font = unsafe {
        CreateFontW(
            -(14.5 * scale).round() as i32,
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET.0 as u32,
            OUT_DEFAULT_PRECIS.0 as u32,
            CLIP_DEFAULT_PRECIS.0 as u32,
            CLEARTYPE_QUALITY.0 as u32,
            (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
            w!("Microsoft YaHei UI"),
        )
    };
    let inline_edit = unsafe {
        let edit_style =
            WS_CHILD | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(ES_AUTOHSCROLL as u32);
        let ed = CreateWindowExW(
            Default::default(),
            w!("EDIT"),
            w!(""),
            edit_style,
            0,
            0,
            100,
            24,
            hwnd,
            None,
            hinst,
            None,
        )?;
        SendMessageW(
            ed,
            WM_SETFONT,
            WPARAM(inline_edit_font.0 as usize),
            LPARAM(1),
        );
        let pad_px = (4.0 * scale).round().max(2.0) as usize;
        SendMessageW(
            ed,
            EM_SETMARGINS,
            WPARAM(EC_LEFTMARGIN | EC_RIGHTMARGIN),
            LPARAM(((pad_px << 16) | pad_px) as isize),
        );
        let orig_proc = SetWindowLongPtrW(ed, GWLP_WNDPROC, inline_edit_proc as *const () as isize);
        SetWindowLongPtrW(ed, GWLP_USERDATA, orig_proc);
        ed
    };
    let edit_bg_dark = theme::is_dark();
    let edit_bg_brush =
        unsafe { CreateSolidBrush(COLORREF(rgba_to_colorref(theme::palette().input_bg))) };

    SETTINGS_WIN.with(|slot| {
        *slot.borrow_mut() = Some(SettingsState {
            hwnd,
            inline_edit,
            inline_edit_font,
            edit_bg_brush,
            edit_bg_dark,
            syncing_edit: false,
            scale,
            width: cw,
            height: ch,
            fonts: FontSet::new(scale),
            bgra: vec![0u8; (cw as usize) * (ch as usize) * 4],
            config: current.clone(),
            active_hotkeys,
            recording_hotkey: None,
            tab: initial_tab.unwrap_or(SettingsTab::System),
            tab_indicator_pos: tab_index(initial_tab.unwrap_or(SettingsTab::System)) as f32,
            tab_anim_start: None,
            tab_prev_snapshot: Vec::new(),
            tab_prev_size: (0, 0),
            last_content_snapshot: Vec::new(),
            last_content_size: (0, 0),
            scroll_y: 0,
            scroll_pos: 0.0,
            scroll_target: 0.0,
            scroll_anim_active: false,
            max_scroll: 0,
            scrollbar_track: None,
            scrollbar_thumb: None,
            dragging_scrollbar: None,
            hovered: None,
            open_dropdown: None,
            dropdown_anim_start: None,
            anim_last_tick: None,
            anim_timer_active: false,
            focused_input: None,
            tracking: false,
            confirm_reset: false,
            show_ai_api_key: false,
            saved_notice: None,
            ai_testing: false,
            ai_test_status: None,
            update_checking: false,
            update_status: None,
            update_available: None,
            update_installing: false,
            download_progress: None,
            update_events: None,
            pp_ocr_downloading: false,
            pp_ocr_status: None,
            pp_ocr_events: None,
            hits: Vec::with_capacity(36),
            on_saved: Box::new(on_saved),
        });
        if let Some(st) = slot.borrow_mut().as_mut() {
            sync_cached_update_into_state(st);
            if auto_start_update {
                start_check_or_install_update(hwnd, st);
            }
        }
    });

    unsafe {
        let _ = InvalidateRect(hwnd, None, false);
    }
    Ok(())
}

fn sync_cached_update_into_state(st: &mut SettingsState) {
    if st.update_checking || st.update_installing {
        return;
    }
    if !st.config.auto_check_update {
        st.update_available = None;
        return;
    }
    if let Some(info) = cached_available_update() {
        if crate::update_schedule::should_suppress_version(&st.config.skipped_version, &info.latest)
        {
            st.update_available = None;
            return;
        }
        st.update_available = Some((info.latest.clone(), info.source));
        if st.update_status.is_none() {
            st.update_status = Some((
                true,
                format!(
                    "发现新版本 {}（{}），点击右侧按钮一键更新",
                    info.latest,
                    info.source.label()
                ),
                Some(info.url),
            ));
        }
    }
}

/// “检查更新”只呈现结果；已发现版本时，用户点击“立即更新”才下载安装。
fn start_check_or_install_update(hwnd: HWND, st: &mut SettingsState) {
    if st.update_checking || st.update_installing {
        return;
    }
    let pref = UpdateSourcePref::from_key(&st.config.update_source);
    let desired_source = match pref {
        UpdateSourcePref::Cnb => UpdateSource::Cnb,
        UpdateSourcePref::GitHub => UpdateSource::GitHub,
    };

    if let Some((tag, source)) = st.update_available.clone() {
        if source == desired_source {
            st.update_installing = true;
            st.download_progress = None;
            st.update_status = Some((
                true,
                format!("正在通过 {} 下载新版本 {tag}...", source.label()),
                None,
            ));
            let (tx, rx) = mpsc::channel();
            st.update_events = Some(rx);
            unsafe {
                let _ = SetTimer(hwnd, TIMER_UPDATE, 150, None);
            }
            std::thread::spawn(move || {
                let result = download_and_install(&tag, source, &mut |p| {
                    let _ = tx.send(UpdateEvent::Progress(p));
                });
                let _ = tx.send(UpdateEvent::Installed(result));
            });
            return;
        }
    }

    st.update_checking = true;
    st.update_installing = false;
    st.update_status = Some((true, "正在检查新版本...".into(), None));
    st.update_available = None;
    st.download_progress = None;
    let (tx, rx) = mpsc::channel();
    st.update_events = Some(rx);
    unsafe {
        let _ = SetTimer(hwnd, TIMER_UPDATE, 150, None);
    }
    std::thread::spawn(move || {
        let check = check_latest_release(pref);
        let _ = tx.send(UpdateEvent::Checked(check));
    });
}

fn start_pp_ocr_download(hwnd: HWND, st: &mut SettingsState) {
    if st.pp_ocr_downloading {
        return;
    }
    let size = if st.config.pp_ocr_model_size == "medium" {
        "medium".to_string()
    } else {
        "small".to_string()
    };
    let configured_dir = PathBuf::from(st.config.pp_ocr_models.trim());
    let should_use_default = st.config.pp_ocr_models.trim().is_empty()
        || configured_dir
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| matches!(name, "small" | "medium"));
    let model_dir = if should_use_default {
        AppConfig::default_app_data_dir()
            .join("models")
            .join("ppocr")
            .join("v6")
            .join(&size)
    } else {
        configured_dir
    };
    st.config.pp_ocr_models = model_dir.to_string_lossy().into_owned();
    persist_config(st, "PP-OCR 模型目录已设置", false);
    st.pp_ocr_downloading = true;
    st.pp_ocr_status = Some(format!("正在下载 PP-OCR {} 模型…", size));
    let (tx, rx) = mpsc::channel();
    st.pp_ocr_events = Some(rx);
    unsafe {
        let _ = SetTimer(hwnd, TIMER_UPDATE, 150, None);
    }
    std::thread::spawn(move || {
        let result = (|| {
            let parent = model_dir
                .parent()
                .ok_or_else(|| "模型目录没有有效的父目录".to_string())?
                .to_path_buf();
            std::fs::create_dir_all(&parent).map_err(|e| format!("创建模型目录失败：{e}"))?;
            let stage = parent.join(format!(".ppocr-{}-download", std::process::id()));
            if stage.exists() {
                let _ = std::fs::remove_dir_all(&stage);
            }
            std::fs::create_dir_all(&stage).map_err(|e| format!("创建临时目录失败：{e}"))?;
            for (name, url) in rustpin_ocr::model_download_urls(&size) {
                let temp = stage.join(format!("{name}.part"));
                let _ = tx.send(PpOcrEvent::Progress {
                    name: name.to_string(),
                    progress: DownloadProgress {
                        received: 0,
                        total: None,
                    },
                });
                crate::updater::download_url_to_file(
                    &url,
                    &temp,
                    512 * 1024 * 1024,
                    &mut |progress| {
                        let _ = tx.send(PpOcrEvent::Progress {
                            name: name.to_string(),
                            progress,
                        });
                    },
                )?;
                let final_name = stage.join(name);
                std::fs::rename(&temp, &final_name)
                    .map_err(|e| format!("保存模型文件 {name} 失败：{e}"))?;
            }
            let backup = parent.join(format!(".ppocr-{}-old", std::process::id()));
            if backup.exists() {
                let _ = std::fs::remove_dir_all(&backup);
            }
            if model_dir.exists() {
                std::fs::rename(&model_dir, &backup).map_err(|e| format!("替换旧模型失败：{e}"))?;
            }
            std::fs::rename(&stage, &model_dir).map_err(|e| format!("安装新模型失败：{e}"))?;
            let _ = std::fs::remove_dir_all(&backup);
            Ok(model_dir.to_string_lossy().into_owned())
        })();
        let _ = tx.send(PpOcrEvent::Finished(result));
    });
}

fn set_notice(st: &mut SettingsState, kind: NoticeKind, msg: impl Into<String>, auto_hide: bool) {
    st.saved_notice = Some((kind, msg.into()));
    unsafe {
        if auto_hide {
            let _ = SetTimer(st.hwnd, TIMER_NOTICE_HIDE, NOTICE_DURATION_MS, None);
        } else {
            let _ = KillTimer(st.hwnd, TIMER_NOTICE_HIDE);
        }
    }
}

fn clear_reset_confirm(st: &mut SettingsState) {
    if st.confirm_reset {
        st.confirm_reset = false;
        unsafe {
            let _ = KillTimer(st.hwnd, TIMER_RESET_CONFIRM);
        }
    }
}

fn persist_config(st: &mut SettingsState, notice: &str, sync_autostart: bool) {
    if let Err(err) = st.config.save() {
        error!("failed to save config: {err}");
        set_notice(
            st,
            NoticeKind::Warning,
            format!("保存配置失败：{err}"),
            true,
        );
        return;
    }
    if sync_autostart {
        if let Err(err) = apply_auto_start(st.config.auto_start) {
            error!("failed to sync auto-start registry: {err}");
        }
    }
    let (active, warning) = (st.on_saved)(st.config.clone());
    st.active_hotkeys = active;
    if let Some(warn_msg) = warning {
        set_notice(st, NoticeKind::Warning, warn_msg, true);
    } else {
        set_notice(st, NoticeKind::Success, notice, true);
    }
    info!(notice, "settings persisted");
}

fn draw_tab_icon(surface: &mut Surface<'_>, tab: SettingsTab, cx: f32, cy: f32, s: f32, c: Rgba) {
    let kind = match tab {
        SettingsTab::System => SettingsIconKind::System,
        SettingsTab::Capture => SettingsIconKind::Capture,
        SettingsTab::Annotation => SettingsIconKind::Annotation,
        SettingsTab::Save => SettingsIconKind::Save,
        SettingsTab::Ocr => SettingsIconKind::Ocr,
        SettingsTab::Shortcuts => SettingsIconKind::Shortcuts,
        SettingsTab::ConfigMigration => SettingsIconKind::ConfigMigration,
        SettingsTab::About => SettingsIconKind::About,
    };
    draw_settings_icon(surface, kind, cx, cy, s, c);
}

fn render_settings(st: &mut SettingsState, hdc: HDC) {
    let w = st.width;
    let h = st.height;
    if w <= 0 || h <= 0 {
        return;
    }
    let need_bytes = (w as usize) * (h as usize) * 4;
    if st.bgra.len() != need_bytes {
        st.bgra.resize(need_bytes, 0);
    }

    let pal = theme::palette();
    let pt = panel_theme_for_config(st.scale, &st.config);
    let s = pt.scale;
    let side_w = pt.sidebar_w;
    let header_h = (60.0 * s).round() as i32;
    let scrollbar_reserve = (12.0 * s).round() as i32;
    let content_x = side_w + pt.content_pad;
    let content_w = (w - side_w - pt.content_pad * 2 - scrollbar_reserve).max(320);

    let tab_progress = st
        .tab_anim_start
        .map(|start| theme::anim_progress(start, TAB_ANIM_MS))
        .unwrap_or(1.0);
    let tab_eased = theme::ease_out_quint(tab_progress);
    let tab_slide_y = ((1.0 - tab_eased) * 14.0 * s).round() as i32;
    let dropdown_progress = st
        .dropdown_anim_start
        .map(|start| theme::anim_progress(start, DROPDOWN_ANIM_MS))
        .unwrap_or(1.0);

    st.hits.clear();
    let mut texts = Vec::with_capacity(56);

    {
        let mut surface = Surface::new(w as usize, h as usize, &mut st.bgra);

        // 1. 左右两栏底色与分隔线
        surface.fill_rect(0, 0, side_w, h, pal.surface);
        surface.fill_rect(side_w, 0, w - side_w, h, pal.canvas);
        surface.fill_rect(side_w, 0, 1, h, pt.border);

        // 2. 左侧导航菜单项（选中胶囊随切换平滑纵向滑动）
        let nav_pad = (12.0 * s).round() as i32;
        let nav_h = (42.0 * s).round() as i32;
        let nav_gap = (6.0 * s).round() as i32;
        let nav_step = nav_h + nav_gap;
        let nav_w = (side_w - nav_pad * 2).max(60);
        let nav_start_y = (16.0 * s).round() as i32;

        let indicator_y = nav_start_y + (st.tab_indicator_pos * nav_step as f32).round() as i32;
        let indicator_rc = PhysicalRect::new(nav_pad, indicator_y, nav_w as u32, nav_h as u32);
        surface.fill_rounded_rect(indicator_rc, 8.0 * s, pt.accent);

        let mut ny = nav_start_y;
        let has_update_badge = st.config.auto_check_update
            && (st.update_available.is_some() || cached_available_update().is_some());
        for tab in SettingsTab::ALL {
            let rect = PhysicalRect::new(nav_pad, ny, nav_w as u32, nav_h as u32);
            let active = st.tab == tab;
            let hovered = st.hovered == Some(ControlId::Tab(tab));
            if !active && hovered {
                surface.fill_rounded_rect(rect, 8.0 * s, pal.hover);
            }
            let fg = if active { WHITE } else { pal.text };
            draw_tab_icon(
                &mut surface,
                tab,
                rect.x as f32 + 22.0 * s,
                rect.y as f32 + rect.height as f32 * 0.5,
                s,
                fg,
            );
            texts.push(TextRun {
                x: rect.x + (40.0 * s).round() as i32,
                y: rect.y,
                width: (nav_w - (48.0 * s).round() as i32).max(40),
                height: nav_h,
                text: tab.label().into(),
                style: if active {
                    TextStyle::UiBodySemibold
                } else {
                    TextStyle::UiBody
                },
                align: TextAlign::Left,
                color: fg,
            });
            if tab == SettingsTab::About && has_update_badge {
                let dot_cx = rect.right() as f32 - 16.0 * s;
                let dot_cy = rect.y as f32 + rect.height as f32 * 0.5;
                let dot_r = 4.2 * s;
                if active {
                    surface.fill_circle(dot_cx, dot_cy, dot_r + 1.5 * s, WHITE);
                }
                surface.fill_circle(dot_cx, dot_cy, dot_r, UPDATE_BADGE_RED);
            }
            st.hits.push(HitItem {
                id: ControlId::Tab(tab),
                rect,
            });
            ny += nav_step;
        }

        // 左下角珊瑚红「恢复所有默认设置」按钮（支持二次点击防误触确认）
        let reset_h = (38.0 * s).round() as i32;
        let reset_rect = PhysicalRect::new(
            nav_pad,
            (h - nav_pad - reset_h).max(ny + 8),
            nav_w as u32,
            reset_h as u32,
        );
        let reset_label = if st.confirm_reset {
            "再次点击确认恢复"
        } else {
            "恢复所有默认设置"
        };
        draw_modern_button(
            &mut surface,
            reset_rect,
            reset_label,
            ButtonStyle {
                variant: ButtonVariant::Danger,
                hovered: st.hovered == Some(ControlId::ResetDefaults) || st.confirm_reset,
                disabled: false,
            },
            pt,
            &mut texts,
        );
        st.hits.push(HitItem {
            id: ControlId::ResetDefaults,
            rect: reset_rect,
        });

        // 3. 右侧可滚动内容区（按分页分发渲染，切页时附带轻微上滑过渡）
        let start_y = header_h + (10.0 * s).round() as i32 - st.scroll_y + tab_slide_y;
        let content_hit_start = st.hits.len();
        let tab = st.tab;
        let view = TabView {
            config: &st.config,
            active_hotkeys: &st.active_hotkeys,
            recording_hotkey: st.recording_hotkey,
            show_ai_api_key: st.show_ai_api_key,
            ai_testing: st.ai_testing,
            ai_test_status: st.ai_test_status.as_ref(),
            update_checking: st.update_checking,
            update_installing: st.update_installing,
            update_available: st.update_available.as_ref().map(|(tag, _)| tag.as_str()),
            download_progress: st.download_progress,
            update_status: st.update_status.as_ref(),
            pp_ocr_status: st.pp_ocr_status.as_deref(),
        };
        let cy = {
            let mut ctx = PageCtx {
                surface: &mut surface,
                texts: &mut texts,
                hits: &mut st.hits,
                pt,
                content_x,
                content_w,
                hovered: st.hovered,
                open_dropdown: st.open_dropdown,
                focused_input: st.focused_input,
            };
            render_active_tab(tab, &mut ctx, &view, start_y)
        };

        let total_content_h = cy - tab_slide_y + st.scroll_y + (28.0 * s).round() as i32;
        st.max_scroll = (total_content_h - h).max(0);
        let max_f = st.max_scroll as f32;
        if st.scroll_target > max_f {
            st.scroll_target = max_f;
        }
        if st.scroll_pos > max_f {
            st.scroll_pos = max_f;
            st.scroll_y = st.max_scroll;
        }

        // 将可滚动内容区的命中矩形裁切至吸顶标题栏下方视口，防止滚出顶部的控件被误点。
        let clip_vp = PhysicalRect::new(
            side_w + 1,
            header_h,
            (w - side_w - 1).max(0) as u32,
            (h - header_h).max(0) as u32,
        );
        let mut idx = content_hit_start;
        while idx < st.hits.len() {
            if let Some(inter) = st.hits[idx].rect.intersect(&clip_vp) {
                st.hits[idx].rect = inter;
                idx += 1;
            } else {
                st.hits.remove(idx);
            }
        }

        // 计算右侧可视化自定义滚动条几何（仅当内容超出可视区时显示）。
        if st.max_scroll > 0 {
            let sb_w = (6.0 * s).round().max(5.0) as i32;
            let sb_x = w - sb_w - (5.0 * s).round() as i32;
            let sb_y = header_h + (8.0 * s).round() as i32;
            let sb_h = (h - sb_y - (10.0 * s).round() as i32).max(32);
            let viewport_h = (h - header_h).max(1) as f32;
            let total_h = (viewport_h + st.max_scroll as f32).max(viewport_h);
            let thumb_h = ((viewport_h / total_h) * sb_h as f32)
                .round()
                .clamp(32.0 * s, sb_h as f32) as i32;
            let travel = (sb_h - thumb_h).max(1);
            let frac = (st.scroll_pos / st.max_scroll.max(1) as f32).clamp(0.0, 1.0);
            let thumb_y = sb_y + (frac * travel as f32).round() as i32;
            st.scrollbar_track = Some(PhysicalRect::new(
                sb_x - 3,
                sb_y,
                (sb_w + 6) as u32,
                sb_h as u32,
            ));
            st.scrollbar_thumb = Some(PhysicalRect::new(
                sb_x,
                thumb_y,
                sb_w as u32,
                thumb_h as u32,
            ));
        } else {
            st.scrollbar_track = None;
            st.scrollbar_thumb = None;
            st.dragging_scrollbar = None;
        }
    }

    // 4. 第二阶段顶层合成：吸顶标题栏 + 可视化滚动条 + 悬浮下拉选项菜单
    let snap = OverlaySnapshot {
        width: w,
        height: h,
        side_w,
        header_h,
        content_x,
        content_w,
        scale: s,
        tab_label: st.tab.label(),
        scroll_y: st.scroll_y,
        saved_notice: st.saved_notice.clone(),
        scrollbar_track: st.scrollbar_track,
        scrollbar_thumb: st.scrollbar_thumb,
        dragging_sb: st.dragging_scrollbar.is_some(),
        open_dropdown: st.open_dropdown,
        dropdown_progress,
        hovered: st.hovered,
        config: &st.config,
    };
    let mut overlay_hits: Vec<HitItem> = Vec::new();

    let vp_x = (side_w + 1).max(0) as usize;
    let vp_y = header_h.max(0) as usize;
    let is_crossfading = st.tab_anim_start.is_some() && !st.tab_prev_snapshot.is_empty();
    let prev_snap = is_crossfading.then_some(st.tab_prev_snapshot.as_slice());
    let prev_size = st.tab_prev_size;
    let last_buf = &mut st.last_content_snapshot;
    let last_size = &mut st.last_content_size;

    blit_surface_with_pipeline(
        hdc,
        w,
        h,
        &st.bgra,
        &st.fonts,
        &texts,
        |dst| {
            if let Some(prev) = prev_snap {
                blend_content_crossfade(
                    dst,
                    (w as usize, h as usize),
                    (vp_x, vp_y),
                    prev,
                    prev_size,
                    tab_progress,
                    s,
                );
            } else {
                capture_content_snapshot(
                    dst, w as usize, h as usize, vp_x, vp_y, last_buf, last_size,
                );
            }
        },
        |overlay_surface, overlay_texts| {
            draw_overlay_layer(&snap, overlay_surface, overlay_texts, &mut overlay_hits);
        },
    );

    if is_crossfading && tab_progress >= 1.0 {
        st.tab_prev_snapshot.clear();
        st.tab_prev_size = (0, 0);
    }

    st.hits.extend(overlay_hits);
}

fn hit_control(hits: &[HitItem], pt: PhysicalPoint) -> Option<ControlId> {
    hits.iter()
        .rev()
        .find(|h| h.rect.contains(pt))
        .map(|h| h.id)
}

unsafe extern "system" fn settings_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_CTLCOLOREDIT => {
            let hdc = HDC(wparam.0 as *mut _);
            let pal = theme::palette();
            SetBkColor(hdc, COLORREF(rgba_to_colorref(pal.input_bg)));
            SetTextColor(hdc, COLORREF(rgba_to_colorref(pal.text)));
            let brush = SETTINGS_WIN.with(|slot| {
                slot.borrow_mut().as_mut().map(|st| {
                    sync_edit_brush(st);
                    st.edit_bg_brush.0 as isize
                })
            });
            if let Some(h) = brush {
                LRESULT(h)
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_COMMAND => {
            let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
            let ctrl = HWND(lparam.0 as *mut _);
            let mut hide_edit: Option<HWND> = None;
            SETTINGS_WIN.with(|slot| {
                let Ok(mut guard) = slot.try_borrow_mut() else {
                    return;
                };
                if let Some(st) = guard.as_mut() {
                    if ctrl == st.inline_edit {
                        if code == EN_CHANGE && !st.syncing_edit {
                            if let Some(inp) = st.focused_input {
                                apply_edit_text(st, inp);
                                let _ = InvalidateRect(hwnd, None, false);
                            }
                        } else if code == EN_KILLFOCUS && !st.syncing_edit {
                            if let Some(inp) = st.focused_input.take() {
                                apply_edit_text(st, inp);
                                hide_edit = Some(st.inline_edit);
                                let _ = InvalidateRect(hwnd, None, false);
                            }
                        }
                    }
                }
            });
            if let Some(ed) = hide_edit {
                let _ = ShowWindow(ed, SW_HIDE);
            }
            LRESULT(0)
        }
        WM_GETMINMAXINFO => {
            let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
            let s = SETTINGS_WIN
                .with(|slot| slot.borrow().as_ref().map(|st| st.scale))
                .unwrap_or(1.0);
            mmi.ptMinTrackSize.x = (740.0 * s).round() as i32;
            mmi.ptMinTrackSize.y = (520.0 * s).round() as i32;
            LRESULT(0)
        }
        WM_SIZE => {
            let nw = (lparam.0 & 0xFFFF) as i16 as i32;
            let nh = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut hide_edit: Option<HWND> = None;
            SETTINGS_WIN.with(|slot| {
                if let Some(st) = slot.borrow_mut().as_mut() {
                    if nw > 0 && nh > 0 {
                        st.width = nw;
                        st.height = nh;
                        st.open_dropdown = None;
                        st.dropdown_anim_start = None;
                        st.tab_prev_snapshot.clear();
                        st.tab_prev_size = (0, 0);
                        st.last_content_size = (0, 0);
                        if let Some(inp) = st.focused_input.take() {
                            apply_edit_text(st, inp);
                            hide_edit = Some(st.inline_edit);
                        }
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                }
            });
            if let Some(ed) = hide_edit {
                let _ = ShowWindow(ed, SW_HIDE);
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            SETTINGS_WIN.with(|slot| {
                if let Some(st) = slot.borrow_mut().as_mut() {
                    render_settings(st, hdc);
                }
            });
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let pt = mouse_point(lparam);
            SETTINGS_WIN.with(|slot| {
                if let Some(st) = slot.borrow_mut().as_mut() {
                    if !st.tracking {
                        track_mouse_leave(hwnd);
                        st.tracking = true;
                    }
                    if let Some((grab_y, start_scroll)) = st.dragging_scrollbar {
                        if let (Some(track), Some(thumb)) = (st.scrollbar_track, st.scrollbar_thumb)
                        {
                            let travel = (track.height as i32 - thumb.height as i32).max(1);
                            let delta_scroll = ((pt.y - grab_y) as f32 / travel as f32
                                * st.max_scroll as f32)
                                .round() as i32;
                            let next = (start_scroll + delta_scroll).clamp(0, st.max_scroll);
                            if next != st.scroll_y {
                                st.scroll_y = next;
                                st.scroll_pos = next as f32;
                                st.scroll_target = next as f32;
                                st.scroll_anim_active = false;
                                let _ = InvalidateRect(hwnd, None, false);
                            }
                        }
                        return;
                    }
                    let next = hit_control(&st.hits, pt);
                    if next != st.hovered {
                        st.hovered = next;
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let mut released = false;
            SETTINGS_WIN.with(|slot| {
                if let Some(st) = slot.borrow_mut().as_mut() {
                    if st.dragging_scrollbar.take().is_some() {
                        released = true;
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                }
            });
            if released {
                let _ = ReleaseCapture();
            }
            LRESULT(0)
        }
        WM_TIMER => {
            let timer_id = wparam.0;
            if timer_id == TIMER_UPDATE {
                return poll_update_events(hwnd);
            }
            SETTINGS_WIN.with(|slot| {
                if let Some(st) = slot.borrow_mut().as_mut() {
                    if timer_id == TIMER_ANIM {
                        let now = Instant::now();
                        let dt = st
                            .anim_last_tick
                            .replace(now)
                            .map(|prev| now.duration_since(prev).as_secs_f32())
                            .unwrap_or(0.016);
                        let mut dirty = false;

                        let pill_target = tab_index(st.tab) as f32;
                        let pill_diff = pill_target - st.tab_indicator_pos;
                        if pill_diff.abs() > 0.004 {
                            st.tab_indicator_pos +=
                                pill_diff * theme::damp_factor(TAB_PILL_DAMP_SPEED, dt);
                            if (pill_target - st.tab_indicator_pos).abs() <= 0.004 {
                                st.tab_indicator_pos = pill_target;
                            }
                            dirty = true;
                        } else if st.tab_indicator_pos != pill_target {
                            st.tab_indicator_pos = pill_target;
                        }

                        if let Some(start) = st.tab_anim_start {
                            dirty = true;
                            if theme::anim_progress(start, TAB_ANIM_MS) >= 1.0 {
                                st.tab_anim_start = None;
                                st.tab_prev_snapshot.clear();
                                st.tab_prev_size = (0, 0);
                            }
                        }
                        if let Some(start) = st.dropdown_anim_start {
                            dirty = true;
                            if theme::anim_progress(start, DROPDOWN_ANIM_MS) >= 1.0 {
                                st.dropdown_anim_start = None;
                            }
                        }
                        if st.scroll_anim_active {
                            let max_f = st.max_scroll as f32;
                            st.scroll_target = st.scroll_target.clamp(0.0, max_f);
                            let diff = st.scroll_target - st.scroll_pos;
                            if diff.abs() <= 0.35 {
                                st.scroll_pos = st.scroll_target;
                                st.scroll_y = st.scroll_pos.round() as i32;
                                st.scroll_anim_active = false;
                            } else {
                                st.scroll_pos += diff * theme::damp_factor(SCROLL_DAMP_SPEED, dt);
                                st.scroll_pos = st.scroll_pos.clamp(0.0, max_f);
                                st.scroll_y = st.scroll_pos.round() as i32;
                            }
                            dirty = true;
                        }
                        if !has_active_animation(st) {
                            let _ = KillTimer(hwnd, TIMER_ANIM);
                            st.anim_timer_active = false;
                            st.anim_last_tick = None;
                        }
                        if dirty {
                            let _ = InvalidateRect(hwnd, None, false);
                        }
                    } else if timer_id == TIMER_NOTICE_HIDE {
                        let _ = KillTimer(hwnd, TIMER_NOTICE_HIDE);
                        if st.recording_hotkey.is_none() && st.saved_notice.take().is_some() {
                            let _ = InvalidateRect(hwnd, None, false);
                        }
                    } else if timer_id == TIMER_RESET_CONFIRM {
                        let _ = KillTimer(hwnd, TIMER_RESET_CONFIRM);
                        if st.confirm_reset {
                            st.confirm_reset = false;
                            let _ = InvalidateRect(hwnd, None, false);
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            SETTINGS_WIN.with(|slot| {
                if let Some(st) = slot.borrow_mut().as_mut() {
                    st.tracking = false;
                    if st.hovered.take().is_some() {
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                }
            });
            LRESULT(0)
        }
        WM_AI_TEST_DONE => {
            if lparam.0 != 0 {
                let res = Box::from_raw(lparam.0 as *mut Result<String, String>);
                SETTINGS_WIN.with(|slot| {
                    if let Some(st) = slot.borrow_mut().as_mut() {
                        st.ai_testing = false;
                        st.ai_test_status = Some(match *res {
                            Ok(reply) => {
                                let preview: String = reply.chars().take(24).collect();
                                (true, format!("✓ 连接成功（模型响应：{preview}）"))
                            }
                            Err(err) => (false, format!("✗ {err}")),
                        });
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                });
            }
            LRESULT(0)
        }
        WM_CLOSE
            if SETTINGS_WIN.with(|slot| {
                slot.borrow()
                    .as_ref()
                    .is_some_and(|st| st.update_installing)
            }) =>
        {
            LRESULT(0)
        }
        WM_SETCURSOR => {
            let hit_test = (lparam.0 & 0xFFFF) as u32;
            if wparam.0 == hwnd.0 as usize && hit_test == HTCLIENT {
                let kind = SETTINGS_WIN.with(|slot| {
                    slot.borrow().as_ref().map(|st| match st.hovered {
                        Some(ControlId::Input(_)) => CursorKind::IBeam,
                        Some(_) => CursorKind::Hand,
                        None => CursorKind::Arrow,
                    })
                });
                if let Some(k) = kind {
                    if apply_cursor(k) {
                        return LRESULT(1);
                    }
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as i16) as i32;
            let mut hide_edit: Option<HWND> = None;
            SETTINGS_WIN.with(|slot| {
                if let Some(st) = slot.borrow_mut().as_mut() {
                    if st.open_dropdown.is_some() {
                        st.open_dropdown = None;
                        st.dropdown_anim_start = None;
                    }
                    // 按精确 delta/120 累积目标位置，兼顾传统鼠标滚轮与触控板细粒度平滑滚动。
                    let wheel_px = (delta as f32 / 120.0) * 96.0 * st.scale;
                    let max_f = st.max_scroll as f32;
                    let next_target = (st.scroll_target - wheel_px).clamp(0.0, max_f);
                    if (next_target - st.scroll_pos).abs() > 0.35
                        || (next_target - st.scroll_target).abs() > 0.01
                    {
                        if let Some(inp) = st.focused_input.take() {
                            apply_edit_text(st, inp);
                            hide_edit = Some(st.inline_edit);
                        }
                        st.scroll_target = next_target;
                        st.scroll_anim_active = true;
                        ensure_anim_timer(st);
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                }
            });
            if let Some(ed) = hide_edit {
                let _ = ShowWindow(ed, SW_HIDE);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let pt = mouse_point(lparam);
            let mut open_edit: Option<(HWND, String, PhysicalRect, f32, bool)> = None;
            let mut hide_edit: Option<HWND> = None;
            let mut modal_action: Option<ModalDialogAction> = None;
            let mut start_sb_capture = false;
            SETTINGS_WIN.with(|slot| {
                if let Some(st) = slot.borrow_mut().as_mut() {
                    let hit = st.hits.iter().rev().find(|h| h.rect.contains(pt)).copied();
                    if let Some(prev_inp) = st.focused_input.take() {
                        apply_edit_text(st, prev_inp);
                        hide_edit = Some(st.inline_edit);
                    }
                    if !matches!(
                        hit.map(|h| h.id),
                        Some(ControlId::RecordHotkey(_) | ControlId::AddCaptureHotkey)
                    ) {
                        st.recording_hotkey = None;
                    }
                    if !matches!(hit.map(|h| h.id), Some(ControlId::ResetDefaults)) {
                        clear_reset_confirm(st);
                    }

                    match hit.map(|h| (h.id, h.rect)) {
                        Some((ControlId::ScrollbarThumb, _)) => {
                            st.open_dropdown = None;
                            st.dragging_scrollbar = Some((pt.y, st.scroll_y));
                            start_sb_capture = true;
                        }
                        Some((ControlId::ScrollbarTrack, _)) => {
                            st.open_dropdown = None;
                            if let (Some(track), Some(thumb)) =
                                (st.scrollbar_track, st.scrollbar_thumb)
                            {
                                let travel = (track.height as i32 - thumb.height as i32).max(1);
                                let rel =
                                    (pt.y - track.y - thumb.height as i32 / 2).clamp(0, travel);
                                st.scroll_y = ((rel as f32 / travel as f32) * st.max_scroll as f32)
                                    .round() as i32;
                                st.scroll_pos = st.scroll_y as f32;
                                st.scroll_target = st.scroll_y as f32;
                                st.scroll_anim_active = false;
                                st.dragging_scrollbar = Some((pt.y, st.scroll_y));
                                start_sb_capture = true;
                            }
                        }
                        Some((ControlId::DropdownOption(dd_id, idx), _)) => {
                            st.open_dropdown = None;
                            st.dropdown_anim_start = None;
                            apply_dropdown_choice(st, dd_id, idx);
                        }
                        Some((ControlId::Dropdown(dd_id), rect)) => {
                            if st.open_dropdown.is_some_and(|(cur, _)| cur == dd_id) {
                                st.open_dropdown = None;
                                st.dropdown_anim_start = None;
                            } else {
                                st.open_dropdown = Some((dd_id, rect));
                                st.dropdown_anim_start = Some(Instant::now());
                                ensure_anim_timer(st);
                            }
                        }
                        Some((ControlId::Tab(tab), _)) => {
                            st.open_dropdown = None;
                            st.dropdown_anim_start = None;
                            if st.tab != tab {
                                // 复用上一帧已完成渲染的右侧快照，零额外绘制即可实现平滑 Crossfade。
                                if st.last_content_size.0 > 0 && st.last_content_size.1 > 0 {
                                    st.tab_prev_snapshot.clone_from(&st.last_content_snapshot);
                                    st.tab_prev_size = st.last_content_size;
                                }
                                st.tab_anim_start = Some(Instant::now());
                                st.tab = tab;
                                st.scroll_y = 0;
                                st.scroll_pos = 0.0;
                                st.scroll_target = 0.0;
                                st.scroll_anim_active = false;
                                ensure_anim_timer(st);
                            }
                        }
                        Some((ControlId::CheckAutoStart, _)) => {
                            st.open_dropdown = None;
                            st.config.auto_start = !st.config.auto_start;
                            persist_config(st, "设置已自动保存", true);
                        }
                        Some((ControlId::CheckStartupNotification, _)) => {
                            st.open_dropdown = None;
                            st.config.notify_on_startup = !st.config.notify_on_startup;
                            persist_config(st, "设置已自动保存", false);
                        }
                        Some((ControlId::CheckAutoSave, _)) => {
                            st.open_dropdown = None;
                            st.config.auto_save = !st.config.auto_save;
                            persist_config(st, "设置已自动保存", false);
                        }
                        Some((ControlId::CheckShowGuide, _)) => {
                            st.open_dropdown = None;
                            st.config.show_shortcut_guide = !st.config.show_shortcut_guide;
                            persist_config(st, "设置已自动保存", false);
                        }
                        Some((ControlId::CheckPinTopmost, _)) => {
                            st.open_dropdown = None;
                            st.config.pin_default_topmost = !st.config.pin_default_topmost;
                            persist_config(st, "贴图默认置顶设置已保存", false);
                        }
                        Some((ControlId::CheckTextOutline, _)) => {
                            st.open_dropdown = None;
                            st.config.annotation.text_outline = !st.config.annotation.text_outline;
                            persist_config(st, "文本描边默认设置已保存", false);
                        }
                        Some((ControlId::CheckOcrFallback, _)) => {
                            st.open_dropdown = None;
                            st.config.ocr_fallback_windows = !st.config.ocr_fallback_windows;
                            persist_config(st, "设置已自动保存", false);
                        }
                        Some((ControlId::DownloadPpOcr, _)) => {
                            st.open_dropdown = None;
                            start_pp_ocr_download(hwnd, st);
                        }
                        Some((ControlId::ToggleAiKeyVisibility, _)) => {
                            st.open_dropdown = None;
                            st.show_ai_api_key = !st.show_ai_api_key;
                        }
                        Some((ControlId::ResetPalette, _)) => {
                            st.open_dropdown = None;
                            if st.config.annotation.palette != COLOR_PALETTE {
                                st.config.annotation.palette = COLOR_PALETTE;
                                persist_config(st, "已恢复默认 6 格色板", false);
                            }
                        }
                        Some((ControlId::ResetAnnotationPrefs, _)) => {
                            st.open_dropdown = None;
                            if st.config.annotation != AnnotationPrefs::default() {
                                st.config.annotation = AnnotationPrefs::default();
                                persist_config(st, "已重置标注偏好", false);
                            }
                        }
                        Some((ControlId::BrowseFolder(field), _)) => {
                            st.open_dropdown = None;
                            let cur = path_field_mut(&mut st.config, field).trim().to_string();
                            let initial = (!cur.is_empty()).then(|| PathBuf::from(cur));
                            let title = match field {
                                PathField::SaveDir => "选择截图默认保存目录",
                                PathField::LocalOcrDir => "选择本地 OCR 运行库目录",
                                PathField::PpOcrModels => "选择 PP-OCR 模型文件目录",
                                _ => "选择文件夹",
                            };
                            modal_action = Some(ModalDialogAction::BrowseFolder {
                                field,
                                title,
                                initial,
                            });
                        }
                        Some((ControlId::BrowseFile(field), _)) => {
                            st.open_dropdown = None;
                            let cur = path_field_mut(&mut st.config, field).trim().to_string();
                            let initial = (!cur.is_empty()).then(|| PathBuf::from(cur));
                            let (title, filter) = match field {
                                PathField::LocalOcrBridge => (
                                    "选择本地 OCR 桥接程序",
                                    "可执行文件 (*.exe)\0*.exe\0所有文件 (*.*)\0*.*\0\0",
                                ),
                                PathField::LocalOcrExe => (
                                    "选择本地 OCR 组件",
                                    "OCR 组件 (*.exe;*.bin)\0*.exe;*.bin\0所有文件 (*.*)\0*.*\0\0",
                                ),
                                _ => (
                                    "选择 PP-OCR 推理子进程",
                                    "可执行文件 (*.exe)\0*.exe\0所有文件 (*.*)\0*.*\0\0",
                                ),
                            };
                            modal_action = Some(ModalDialogAction::BrowseFile {
                                field,
                                title,
                                filter,
                                initial,
                            });
                        }
                        Some((ControlId::ClearPath(field), _)) => {
                            st.open_dropdown = None;
                            let slot = path_field_mut(&mut st.config, field);
                            if !slot.is_empty() {
                                slot.clear();
                                persist_config(st, "路径已清除", false);
                            }
                        }
                        Some((ControlId::ExportConfig, _)) => {
                            st.open_dropdown = None;
                            modal_action = Some(ModalDialogAction::ExportConfig {
                                toml: st.config.to_toml_string(),
                            });
                        }
                        Some((ControlId::ImportConfig, _)) => {
                            st.open_dropdown = None;
                            modal_action = Some(ModalDialogAction::ImportConfig);
                        }
                        Some((ControlId::ExportLog, _)) => {
                            st.open_dropdown = None;
                            modal_action = Some(ModalDialogAction::ExportLog {
                                config: Box::new(st.config.clone()),
                            });
                        }
                        Some((ControlId::Input(inp), rect)) => {
                            st.open_dropdown = None;
                            st.focused_input = Some(inp);
                            st.syncing_edit = true;
                            hide_edit = None;
                            let val = input_field_mut(&mut st.config, inp).clone();
                            let mask = inp == InputId::AiOcrApiKey && !st.show_ai_api_key;
                            open_edit = Some((st.inline_edit, val, rect, st.scale, mask));
                        }
                        Some((ControlId::RecordHotkey(target), _)) => {
                            st.open_dropdown = None;
                            if st.recording_hotkey == Some(target) {
                                st.recording_hotkey = None;
                                st.saved_notice = None;
                            } else {
                                st.recording_hotkey = Some(target);
                                set_notice(
                                    st,
                                    NoticeKind::Success,
                                    "请按下新的全局快捷键（Esc 取消）",
                                    false,
                                );
                            }
                        }
                        Some((ControlId::AddCaptureHotkey, _)) => {
                            st.open_dropdown = None;
                            if st.recording_hotkey == Some(HotkeyTarget::NewCaptureExtra) {
                                st.recording_hotkey = None;
                                st.saved_notice = None;
                            } else if st.config.hotkey_capture_extra.len()
                                < MAX_EXTRA_CAPTURE_HOTKEYS
                            {
                                st.recording_hotkey = Some(HotkeyTarget::NewCaptureExtra);
                                set_notice(
                                    st,
                                    NoticeKind::Success,
                                    "请按下要添加的全局截图快捷键（Esc 取消）",
                                    false,
                                );
                            }
                        }
                        Some((ControlId::RemoveCaptureHotkey(idx), _)) => {
                            st.open_dropdown = None;
                            st.recording_hotkey = None;
                            if idx < st.config.hotkey_capture_extra.len() {
                                st.config.hotkey_capture_extra.remove(idx);
                                persist_config(st, "已移除附加截图快捷键", false);
                            }
                        }
                        Some((ControlId::ResetHotkey(target), _)) => {
                            st.open_dropdown = None;
                            st.recording_hotkey = None;
                            match target {
                                HotkeyTarget::Capture => {
                                    if !st.config.hotkey_capture.is_empty() {
                                        st.config.hotkey_capture.clear();
                                        persist_config(st, "已恢复默认快捷键", false);
                                    }
                                }
                                HotkeyTarget::DelayedCapture => {
                                    if !st.config.hotkey_delayed_capture.is_empty() {
                                        st.config.hotkey_delayed_capture.clear();
                                        persist_config(st, "已清除延迟截图快捷键", false);
                                    }
                                }
                                HotkeyTarget::QuickCopy => {
                                    if !st.config.hotkey_quick_copy.is_empty() {
                                        st.config.hotkey_quick_copy.clear();
                                        persist_config(st, "已恢复默认快捷键", false);
                                    }
                                }
                                HotkeyTarget::Pin => {
                                    if !st.config.hotkey_pin.is_empty() {
                                        st.config.hotkey_pin.clear();
                                        persist_config(st, "已恢复默认快捷键", false);
                                    }
                                }
                                HotkeyTarget::TogglePins => {
                                    if !st.config.hotkey_toggle_pins.is_empty() {
                                        st.config.hotkey_toggle_pins.clear();
                                        persist_config(st, "已恢复默认快捷键", false);
                                    }
                                }
                                HotkeyTarget::CaptureExtra(idx) => {
                                    if idx < st.config.hotkey_capture_extra.len() {
                                        st.config.hotkey_capture_extra.remove(idx);
                                        persist_config(st, "已移除附加截图快捷键", false);
                                    }
                                }
                                HotkeyTarget::NewCaptureExtra => {}
                            }
                        }
                        Some((ControlId::BrowseDataDir, _)) => {
                            st.open_dropdown = None;
                            modal_action = Some(ModalDialogAction::BrowseDataDir {
                                initial: Some(AppConfig::app_data_dir()),
                            });
                        }
                        Some((ControlId::ResetDataDir, _)) => {
                            st.open_dropdown = None;
                            if AppConfig::is_custom_data_dir() {
                                modal_action = Some(ModalDialogAction::ResetDataDir);
                            }
                        }
                        Some((ControlId::CheckUpdate, _)) => {
                            st.open_dropdown = None;
                            start_check_or_install_update(hwnd, st);
                        }
                        Some((ControlId::OpenConfigDir, _)) => {
                            st.open_dropdown = None;
                            let dir = AppConfig::app_data_dir();
                            let _ = std::fs::create_dir_all(&dir);
                            let _ = Command::new("explorer").arg(dir).spawn();
                        }
                        Some((ControlId::OpenSaveDir, _)) => {
                            st.open_dropdown = None;
                            let dir = PathBuf::from(&st.config.save_dir);
                            let _ = std::fs::create_dir_all(&dir);
                            let _ = Command::new("explorer").arg(dir).spawn();
                        }
                        Some((ControlId::OpenIssue, _)) => {
                            st.open_dropdown = None;
                            let _ = Command::new("explorer")
                                .arg("https://github.com/just4pepsi/RustPin/issues")
                                .spawn();
                        }
                        Some((ControlId::OpenRepository, _)) => {
                            st.open_dropdown = None;
                            let _ = Command::new("explorer")
                                .arg("https://github.com/just4pepsi/RustPin")
                                .spawn();
                        }
                        Some((ControlId::AutoDetectLocalOcr, _)) => {
                            st.open_dropdown = None;
                            let detected = detect_local_ocr_paths();
                            let mut found_any = false;
                            if let Some(p) = detected.bridge_exe {
                                st.config.local_ocr_bridge = p.to_string_lossy().into_owned();
                                found_any = true;
                            }
                            if let Some(p) = detected.ocr_exe_path {
                                st.config.local_ocr_exe = p.to_string_lossy().into_owned();
                                found_any = true;
                            }
                            if let Some(p) = detected.runtime_dir {
                                st.config.local_ocr_dir = p.to_string_lossy().into_owned();
                                found_any = true;
                            }
                            if found_any {
                                persist_config(st, "已自动填充检测路径", false);
                            } else {
                                set_notice(st, NoticeKind::Warning, "未检测到本地组件", true);
                            }
                        }
                        Some((ControlId::TestAiOcr, _)) => {
                            st.open_dropdown = None;
                            let ocr_cfg = st.config.to_ocr_config();
                            let engine = AiVisionOcrEngine::new(ocr_cfg.ai_vision);
                            if !st.ai_testing && rustpin_ocr::OcrEngine::is_available(&engine) {
                                st.ai_testing = true;
                                st.ai_test_status = None;
                                let hwnd_raw = hwnd.0 as isize;
                                std::thread::spawn(move || {
                                    let res = engine.test_connection().map_err(|e| e.to_string());
                                    let payload = Box::into_raw(Box::new(res));
                                    unsafe {
                                        let _ = PostMessageW(
                                            HWND(hwnd_raw as *mut _),
                                            WM_AI_TEST_DONE,
                                            WPARAM(0),
                                            LPARAM(payload as isize),
                                        );
                                    }
                                });
                            }
                        }
                        Some((ControlId::ResetDefaults, _)) => {
                            st.open_dropdown = None;
                            if st.confirm_reset {
                                clear_reset_confirm(st);
                                st.config = AppConfig::default();
                                st.ai_test_status = None;
                                persist_config(st, "已恢复全部默认设置", true);
                            } else {
                                st.confirm_reset = true;
                                let _ = SetTimer(
                                    hwnd,
                                    TIMER_RESET_CONFIRM,
                                    RESET_CONFIRM_DURATION_MS,
                                    None,
                                );
                                set_notice(
                                    st,
                                    NoticeKind::Warning,
                                    "请再次点击左下角按钮确认恢复默认",
                                    true,
                                );
                            }
                        }
                        None => {
                            st.open_dropdown = None;
                            st.dropdown_anim_start = None;
                        }
                    }
                    let _ = InvalidateRect(hwnd, None, false);
                }
            });
            if start_sb_capture {
                SetCapture(hwnd);
            }
            if let Some(ed) = hide_edit {
                let _ = ShowWindow(ed, SW_HIDE);
            }
            if let Some(action) = modal_action {
                run_modal_dialog(hwnd, action);
            }
            if let Some((ed, val, rect, scale, mask)) = open_edit {
                let pad_x = (10.0 * scale).round() as i32;
                let edit_h = (20.0 * scale).round() as i32;
                let edit_y = rect.y + ((rect.height as i32 - edit_h) / 2).max(2);
                SendMessageW(
                    ed,
                    EM_SETPASSWORDCHAR,
                    WPARAM(if mask { 0x2022 } else { 0 }),
                    LPARAM(0),
                );
                let _ = SetWindowTextW(ed, &HSTRING::from(val));
                let _ = MoveWindow(
                    ed,
                    rect.x + pad_x,
                    edit_y,
                    (rect.width as i32 - pad_x * 2).max(20),
                    edit_h,
                    true,
                );
                let _ = ShowWindow(ed, SW_SHOW);
                let _ = SetFocus(ed);
                SendMessageW(ed, EM_SETSEL, WPARAM(0), LPARAM(-1));
                SETTINGS_WIN.with(|slot| {
                    if let Some(st) = slot.borrow_mut().as_mut() {
                        st.syncing_edit = false;
                    }
                });
            }
            LRESULT(0)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let raw_vk = wparam.0 as u16;
            // 中文输入法激活时按下字母或 ~ 会收到 VK_PROCESSKEY (0xE5)，需还原真实物理虚拟键码。
            let vk = if raw_vk == VK_PROCESSKEY.0 {
                let imm_vk = ImmGetVirtualKey(hwnd);
                if imm_vk != 0 && imm_vk != VK_PROCESSKEY.0 as u32 {
                    imm_vk as u16
                } else {
                    let scan = ((lparam.0 >> 16) & 0xFF) as u32;
                    let mapped = MapVirtualKeyW(scan, MAPVK_VSC_TO_VK);
                    if mapped != 0 {
                        mapped as u16
                    } else {
                        raw_vk
                    }
                }
            } else {
                raw_vk
            };
            let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
            let alt = GetKeyState(VK_MENU.0 as i32) < 0;
            let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
            let handled = handle_settings_key(hwnd, vk, ctrl, alt, shift);
            if handled {
                LRESULT(0)
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        // Windows 下 PrintScreen (VK_SNAPSHOT) 仅触发 WM_KEYUP / WM_SYSKEYUP，不会触发 WM_KEYDOWN。
        WM_KEYUP | WM_SYSKEYUP if wparam.0 as u16 == VK_SNAPSHOT.0 => {
            let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
            let alt = GetKeyState(VK_MENU.0 as i32) < 0;
            let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
            let handled = SETTINGS_WIN.with(|slot| {
                slot.borrow()
                    .as_ref()
                    .is_some_and(|st| st.recording_hotkey.is_some())
            }) && handle_settings_key(hwnd, VK_SNAPSHOT.0, ctrl, alt, shift);
            if handled {
                LRESULT(0)
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_DESTROY => {
            let _ = KillTimer(hwnd, TIMER_UPDATE);
            let _ = KillTimer(hwnd, TIMER_ANIM);
            let _ = KillTimer(hwnd, TIMER_NOTICE_HIDE);
            let _ = KillTimer(hwnd, TIMER_RESET_CONFIRM);
            let resources = SETTINGS_WIN.with(|slot| {
                slot.borrow_mut()
                    .take()
                    .map(|st| (st.inline_edit_font, st.edit_bg_brush))
            });
            if let Some((f, br)) = resources {
                let _ = DeleteObject(f);
                if !br.0.is_null() {
                    let _ = DeleteObject(br);
                }
            }
            crate::memory::reclaim_after_transient_close();
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn handle_settings_key(hwnd: HWND, vk: u16, ctrl: bool, alt: bool, shift: bool) -> bool {
    let mut handled = false;
    SETTINGS_WIN.with(|slot| {
        if let Some(st) = slot.borrow_mut().as_mut() {
            if let Some(target) = st.recording_hotkey {
                handled = true;
                if vk == VK_ESCAPE.0 {
                    st.recording_hotkey = None;
                    st.saved_notice = None;
                } else if let Some(formatted) = format_hotkey(ctrl, alt, shift, vk) {
                    if is_hotkey_taken(&st.config, &formatted, target) {
                        set_notice(
                            st,
                            NoticeKind::Warning,
                            format!("{formatted} 已被其他全局快捷键使用，请换一个组合"),
                            true,
                        );
                    } else {
                        match target {
                            HotkeyTarget::Capture => st.config.hotkey_capture = formatted,
                            HotkeyTarget::CaptureExtra(idx) => {
                                if let Some(slot) = st.config.hotkey_capture_extra.get_mut(idx) {
                                    *slot = formatted;
                                }
                            }
                            HotkeyTarget::NewCaptureExtra => {
                                if st.config.hotkey_capture_extra.len() < MAX_EXTRA_CAPTURE_HOTKEYS
                                {
                                    st.config.hotkey_capture_extra.push(formatted);
                                }
                            }
                            HotkeyTarget::QuickCopy => st.config.hotkey_quick_copy = formatted,
                            HotkeyTarget::DelayedCapture => st.config.hotkey_delayed_capture = formatted,
                            HotkeyTarget::Pin => st.config.hotkey_pin = formatted,
                            HotkeyTarget::TogglePins => st.config.hotkey_toggle_pins = formatted,
                        }
                        st.recording_hotkey = None;
                        persist_config(st, "全局快捷键已生效", false);
                    }
                } else if !matches!(vk as u32, 0x10 | 0x11 | 0x12 | 0xA0..=0xA5 | 0x5B | 0x5C) {
                    set_notice(
                        st,
                        NoticeKind::Warning,
                        "字母/数字键需搭配 Ctrl / Alt / Shift 组合使用（单键支持 ~ / F1~F24 / PrintScreen / 小键盘）",
                        false,
                    );
                }
                unsafe {
                    let _ = InvalidateRect(hwnd, None, false);
                }
            } else if vk == VK_ESCAPE.0 {
                handled = true;
                st.open_dropdown = None;
                st.dropdown_anim_start = None;
                clear_reset_confirm(st);
                unsafe {
                    let _ = InvalidateRect(hwnd, None, false);
                }
            }
        }
    });
    handled
}

unsafe fn poll_update_events(hwnd: HWND) -> LRESULT {
    let mut installed = false;
    let mut state_changed = false;
    SETTINGS_WIN.with(|slot| {
        if let Some(st) = slot.borrow_mut().as_mut() {
            let mut finished = false;
            let mut pp_finished = false;
            if let Some(rx) = &st.update_events {
                for event in rx.try_iter() {
                    match event {
                        UpdateEvent::Checked(check) => {
                            st.config.record_update_check(&check, false);
                            sync_cached_from_check_result(&check.result);
                            if let Err(error) = st.config.save() {
                                error!(%error, "failed to save manual update check");
                            }
                            (st.active_hotkeys, _) = (st.on_saved)(st.config.clone());
                            let res = check.result;
                            finished = true;
                            state_changed = true;
                            st.update_checking = false;
                            st.update_available = None;
                            st.update_status = Some(match res {
                                UpdateCheckResult::UpToDate { current, source } => (
                                    true,
                                    format!("✓ 当前已是最新版本 (v{current} · {})", source.label()),
                                    None,
                                ),
                                UpdateCheckResult::UpdateAvailable {
                                    current,
                                    latest,
                                    url,
                                    source,
                                } => {
                                    st.update_available = Some((latest.clone(), source));
                                    (
                                        true,
                                        format!(
                                            "发现新版本 {latest}（当前 v{current} · {}）",
                                            source.label()
                                        ),
                                        Some(url),
                                    )
                                }
                                UpdateCheckResult::NoReleasePublished { current } => (
                                    true,
                                    format!("暂未发布线上 Release（当前 v{current}）"),
                                    None,
                                ),
                                UpdateCheckResult::NotModified => {
                                    (true, "检查完成，更新清单未变化".into(), None)
                                }
                                UpdateCheckResult::Failed(err) => (false, format!("✗ {err}"), None),
                            });
                        }
                        UpdateEvent::Progress(p) => {
                            st.download_progress = Some(p);
                            let tag_prefix = st
                                .update_available
                                .as_ref()
                                .map(|(tag, _)| format!("正在更新至 {tag}："))
                                .unwrap_or_else(|| "正在下载并校验：".to_string());
                            let message = match p.total {
                                Some(total) => format!(
                                    "{tag_prefix}{}%",
                                    (p.received.saturating_mul(100) / total.max(1)).min(100)
                                ),
                                None => {
                                    format!("{tag_prefix}{} MB", p.received / (1024 * 1024))
                                }
                            };
                            st.update_status = Some((
                                true,
                                message,
                                st.update_status.as_ref().and_then(|s| s.2.clone()),
                            ));
                        }
                        UpdateEvent::Installed(Ok(())) => {
                            installed = true;
                            finished = true;
                        }
                        UpdateEvent::Installed(Err(err)) => {
                            st.update_status = Some((false, format!("更新失败：{err}"), None));
                            finished = true;
                        }
                    }
                }
            }
            if let Some(rx) = &st.pp_ocr_events {
                for event in rx.try_iter() {
                    match event {
                        PpOcrEvent::Progress { name, progress } => {
                            let label = match progress.total {
                                Some(total) => format!(
                                    "正在下载 {name}：{}%",
                                    (progress.received.saturating_mul(100) / total.max(1)).min(100)
                                ),
                                None => format!(
                                    "正在下载 {name}：{} MB",
                                    progress.received / (1024 * 1024)
                                ),
                            };
                            st.pp_ocr_status = Some(label);
                        }
                        PpOcrEvent::Finished(Ok(path)) => {
                            st.pp_ocr_downloading = false;
                            st.pp_ocr_status = Some(format!("模型已安装：{path}"));
                            pp_finished = true;
                        }
                        PpOcrEvent::Finished(Err(error)) => {
                            st.pp_ocr_downloading = false;
                            st.pp_ocr_status = Some(format!("模型下载失败：{error}"));
                            pp_finished = true;
                        }
                    }
                }
            }
            if finished {
                st.update_checking = false;
                st.update_installing = false;
                st.update_events = None;
                if st.pp_ocr_events.is_none() {
                    let _ = KillTimer(hwnd, TIMER_UPDATE);
                }
            }
            if pp_finished && st.update_events.is_none() {
                st.pp_ocr_events = None;
                let _ = KillTimer(hwnd, TIMER_UPDATE);
            }
            let _ = InvalidateRect(hwnd, None, false);
        }
    });
    if state_changed {
        notify_controller_update_state();
    }
    if installed {
        PostQuitMessage(0);
    }
    LRESULT(0)
}

fn apply_dropdown_choice(st: &mut SettingsState, dd_id: DropdownId, idx: usize) {
    match dd_id {
        DropdownId::ThemeMode => {
            if let Some(&(k, _)) = THEME_MODE_OPTIONS.get(idx) {
                st.config.theme_mode = k.to_string();
                theme::apply_theme_mode(k);
                sync_edit_brush(st);
                apply_window_theme(st.hwnd);
                persist_config(st, "界面主题已切换", false);
            }
        }
        DropdownId::HistoryLimit => {
            if let Some(&(v, _)) = HISTORY_LIMIT_OPTIONS.get(idx) {
                st.config.history_limit = v;
                persist_config(st, "设置已自动保存", false);
            }
        }
        DropdownId::SnapMode => {
            if let Some(&(v, _)) = SNAP_MODE_OPTIONS.get(idx) {
                st.config.default_window_snap = v;
                persist_config(st, "设置已自动保存", false);
            }
        }
        DropdownId::PinCardStyle => {
            if let Some(&(k, _)) = PIN_CARD_STYLE_OPTIONS.get(idx) {
                st.config.pin_card_style = k.to_string();
                persist_config(st, "贴图光晕外观已实时更新", false);
            }
        }
        DropdownId::PinDoubleClick => {
            if let Some(&(k, _)) = PIN_DBLCLK_OPTIONS.get(idx) {
                st.config.pin_double_click = k.to_string();
                persist_config(st, "贴图双击操作已保存", false);
            }
        }
        DropdownId::SaveNameFormat => {
            if let Some(&(k, _)) = SAVE_NAME_FORMAT_OPTIONS.get(idx) {
                st.config.save_name_format = k.to_string();
                persist_config(st, "文件命名格式已保存", false);
            }
        }
        DropdownId::AnnoThickness => {
            if let Some(&(v, _)) = ANNO_THICKNESS_OPTIONS.get(idx) {
                st.config.annotation.thickness = v;
                persist_config(st, "默认线宽已保存", false);
            }
        }
        DropdownId::AnnoTextSize => {
            if let Some(&(v, _)) = ANNO_TEXT_SIZE_OPTIONS.get(idx) {
                st.config.annotation.text_size = v;
                persist_config(st, "默认字号已保存", false);
            }
        }
        DropdownId::AnnoCornerRadius => {
            if let Some(&(v, _)) = ANNO_CORNER_RADIUS_OPTIONS.get(idx) {
                st.config.annotation.shape_corner_radius = v;
                persist_config(st, "默认圆角已保存", false);
            }
        }
        DropdownId::WatermarkAngle => {
            if let Some(&(v, _)) = WATERMARK_ANGLE_OPTIONS.get(idx) {
                st.config.annotation.watermark_angle = v;
                persist_config(st, "水印角度已保存", false);
            }
        }
        DropdownId::WatermarkOpacity => {
            if let Some(&(v, _)) = WATERMARK_OPACITY_OPTIONS.get(idx) {
                st.config.annotation.watermark_opacity = v;
                persist_config(st, "水印不透明度已保存", false);
            }
        }
        DropdownId::OcrEngine => {
            if let Some(&(k, _)) = OCR_OPTIONS.get(idx) {
                st.config.ocr_engine = k.to_string();
                persist_config(st, "OCR 引擎已保存", false);
            }
        }
        DropdownId::PpOcrModel => {
            if let Some(&(key, _)) = PP_OCR_MODEL_OPTIONS.get(idx) {
                st.config.pp_ocr_model_size = key.to_string();
                persist_config(st, "PP-OCR 模型规格已保存", false);
            }
        }
        DropdownId::AiProtocol => {
            if let Some(&(k, _)) = AI_PROTOCOL_OPTIONS.get(idx) {
                st.config.ai_ocr_protocol = k.to_string();
                st.ai_test_status = None;
                persist_config(st, "接口协议已保存", false);
            }
        }
        DropdownId::UpdateInterval => {
            if let Some(&(key, _)) = UPDATE_INTERVAL_OPTIONS.get(idx) {
                st.config.update_check_interval = key.into();
                st.config.auto_check_update = key != "manual";
                if key == "manual" {
                    crate::toast::close_toast();
                }
                persist_config(st, "检查频率已保存", false);
                notify_controller_update_state();
            }
        }
        DropdownId::UpdateSource => {
            if st.update_checking || st.update_installing {
                return;
            }
            if let Some(&(key, _)) = UPDATE_SOURCE_OPTIONS.get(idx) {
                st.config.update_source = key.to_string();
                st.config.update_etag.clear();
                st.config.last_check_time = 0;
                st.config.update_retry_at = 0;
                st.config.update_failures = 0;
                set_cached_available_update(None);
                st.update_available = None;
                st.update_status = None;
                persist_config(st, "更新源已保存", false);
            }
        }
    }
}

/// 在释放 `SETTINGS_WIN` 借用后执行模态系统文件/目录对话框，彻底规避嵌套消息循环重入 panic。
fn run_modal_dialog(hwnd: HWND, action: ModalDialogAction) {
    match action {
        ModalDialogAction::BrowseFolder {
            field,
            title,
            initial,
        } => {
            let Some(chosen) = pick_folder_dialog(hwnd, title, initial.as_deref()) else {
                return;
            };
            let path_str = chosen.to_string_lossy().into_owned();
            SETTINGS_WIN.with(|slot| {
                if let Some(st) = slot.borrow_mut().as_mut() {
                    *path_field_mut(&mut st.config, field) = path_str;
                    persist_config(st, "目录路径已更新", false);
                    unsafe {
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                }
            });
        }
        ModalDialogAction::BrowseFile {
            field,
            title,
            filter,
            initial,
        } => {
            let Some(chosen) = pick_file_dialog(hwnd, title, filter, initial.as_deref()) else {
                return;
            };
            let path_str = chosen.to_string_lossy().into_owned();
            SETTINGS_WIN.with(|slot| {
                if let Some(st) = slot.borrow_mut().as_mut() {
                    *path_field_mut(&mut st.config, field) = path_str;
                    persist_config(st, "文件路径已更新", false);
                    unsafe {
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                }
            });
        }
        ModalDialogAction::BrowseDataDir { initial } => {
            let Some(chosen) = pick_folder_dialog(
                hwnd,
                "选择程序配置与数据目录（存放配置、截图历史与日志）",
                initial.as_deref(),
            ) else {
                return;
            };
            switch_data_dir(hwnd, Some(chosen.as_path()));
        }
        ModalDialogAction::ResetDataDir => {
            switch_data_dir(hwnd, None);
        }
        ModalDialogAction::ExportConfig { toml } => {
            let Some(dest) = save_file_dialog(
                hwnd,
                "导出配置文件",
                "TOML 配置文件 (*.toml)\0*.toml\0所有文件 (*.*)\0*.*\0\0",
                "toml",
                "RustPin_config.toml",
                Some(&AppConfig::app_data_dir()),
            ) else {
                return;
            };
            let write_res = std::fs::write(&dest, toml);
            SETTINGS_WIN.with(|slot| {
                if let Some(st) = slot.borrow_mut().as_mut() {
                    match write_res {
                        Ok(()) => set_notice(st, NoticeKind::Success, "配置文件已导出", true),
                        Err(err) => {
                            set_notice(st, NoticeKind::Warning, format!("导出失败：{err}"), true);
                        }
                    }
                    unsafe {
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                }
            });
        }
        ModalDialogAction::ImportConfig => {
            let Some(src) = pick_file_dialog(
                hwnd,
                "选择要导入的 RustPin 配置文件",
                "TOML 配置文件 (*.toml)\0*.toml\0所有文件 (*.*)\0*.*\0\0",
                Some(&AppConfig::app_data_dir()),
            ) else {
                return;
            };
            let read_res = std::fs::read_to_string(&src);
            SETTINGS_WIN.with(|slot| {
                if let Some(st) = slot.borrow_mut().as_mut() {
                    match read_res {
                        Ok(content) => {
                            st.config = AppConfig::from_toml_str(&content);
                            st.ai_test_status = None;
                            persist_config(st, "配置文件已导入并生效", true);
                        }
                        Err(err) => {
                            set_notice(st, NoticeKind::Warning, format!("读取失败：{err}"), true);
                        }
                    }
                    unsafe {
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                }
            });
        }
        ModalDialogAction::ExportLog { config } => {
            let default_name = crate::logging::default_export_log_filename();
            let initial_dir = crate::logging::default_export_log_dir();
            let Some(dest) = save_file_dialog(
                hwnd,
                "导出诊断日志",
                "日志文件 (*.log)\0*.log\0文本文件 (*.txt)\0*.txt\0所有文件 (*.*)\0*.*\0\0",
                "log",
                &default_name,
                Some(&initial_dir),
            ) else {
                return;
            };
            let report = crate::logging::build_diagnostic_log(&config);
            let write_res = std::fs::write(&dest, report);
            SETTINGS_WIN.with(|slot| {
                if let Some(st) = slot.borrow_mut().as_mut() {
                    match write_res {
                        Ok(()) => set_notice(st, NoticeKind::Success, "诊断日志已导出", true),
                        Err(err) => {
                            set_notice(
                                st,
                                NoticeKind::Warning,
                                format!("导出日志失败：{err}"),
                                true,
                            );
                        }
                    }
                    unsafe {
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                }
            });
        }
    }
}

fn canonical_hotkey_label(spec: &str, default_spec: &str) -> String {
    let trimmed = spec.trim();
    let effective = if trimmed.is_empty() {
        default_spec
    } else {
        trimmed
    };
    parse_hotkey(effective)
        .map(|p| p.label)
        .unwrap_or_else(|| effective.to_string())
}

fn is_hotkey_taken(cfg: &AppConfig, candidate: &str, exclude: HotkeyTarget) -> bool {
    if exclude != HotkeyTarget::Capture
        && canonical_hotkey_label(&cfg.hotkey_capture, DEFAULT_CAPTURE_HOTKEY)
            .eq_ignore_ascii_case(candidate)
    {
        return true;
    }
    for (idx, extra) in cfg.hotkey_capture_extra.iter().enumerate() {
        if exclude != HotkeyTarget::CaptureExtra(idx) && extra.eq_ignore_ascii_case(candidate) {
            return true;
        }
    }
    if exclude != HotkeyTarget::QuickCopy
        && canonical_hotkey_label(&cfg.hotkey_quick_copy, DEFAULT_QUICK_COPY_HOTKEY)
            .eq_ignore_ascii_case(candidate)
    {
        return true;
    }
    if exclude != HotkeyTarget::DelayedCapture
        && canonical_hotkey_label(&cfg.hotkey_delayed_capture, "").eq_ignore_ascii_case(candidate)
    {
        return true;
    }
    if exclude != HotkeyTarget::Pin
        && canonical_hotkey_label(&cfg.hotkey_pin, DEFAULT_PIN_HOTKEY)
            .eq_ignore_ascii_case(candidate)
    {
        return true;
    }
    if exclude != HotkeyTarget::TogglePins
        && canonical_hotkey_label(&cfg.hotkey_toggle_pins, DEFAULT_TOGGLE_PINS_HOTKEY)
            .eq_ignore_ascii_case(candidate)
    {
        return true;
    }
    false
}

fn switch_data_dir(hwnd: HWND, target: Option<&std::path::Path>) {
    let current = SETTINGS_WIN.with(|slot| slot.borrow().as_ref().map(|st| st.config.clone()));
    let Some(current) = current else {
        return;
    };
    let result = AppConfig::change_data_dir(&current, target);
    SETTINGS_WIN.with(|slot| {
        if let Some(st) = slot.borrow_mut().as_mut() {
            match result {
                Ok(DataDirSwitchOutcome::Unchanged) => {
                    set_notice(st, NoticeKind::Success, "当前已使用该配置目录", true);
                }
                Ok(DataDirSwitchOutcome::Migrated(loaded)) => {
                    st.config = loaded;
                    let (active, warn_msg) = (st.on_saved)(st.config.clone());
                    st.active_hotkeys = active;
                    if let Some(w) = warn_msg {
                        set_notice(st, NoticeKind::Warning, w, true);
                    } else {
                        set_notice(
                            st,
                            NoticeKind::Success,
                            "已迁移配置、截图历史与日志到新目录",
                            true,
                        );
                    }
                }
                Ok(DataDirSwitchOutcome::SwitchedExisting(loaded)) => {
                    st.config = loaded;
                    let (active, warn_msg) = (st.on_saved)(st.config.clone());
                    st.active_hotkeys = active;
                    if let Some(w) = warn_msg {
                        set_notice(st, NoticeKind::Warning, w, true);
                    } else {
                        set_notice(
                            st,
                            NoticeKind::Success,
                            "已切换至目标目录中的已有配置",
                            true,
                        );
                    }
                }
                Err(err) => {
                    set_notice(st, NoticeKind::Warning, err, true);
                }
            }
            unsafe {
                let _ = InvalidateRect(hwnd, None, false);
            }
        }
    });
}

fn read_edit_text(hwnd: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; len as usize + 1];
        let written = GetWindowTextW(hwnd, &mut buf);
        String::from_utf16_lossy(&buf[..written as usize])
    }
}

fn apply_edit_text(st: &mut SettingsState, inp: InputId) {
    let mut text = read_edit_text(st.inline_edit);
    if inp == InputId::FilePrefix {
        text.retain(|ch| !matches!(ch, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'));
    }
    let trimmed = text.trim_matches('"').to_string();
    let slot = input_field_mut(&mut st.config, inp);
    if *slot != trimmed {
        *slot = trimmed;
        if matches!(
            inp,
            InputId::AiOcrEndpoint | InputId::AiOcrModel | InputId::AiOcrApiKey
        ) {
            st.ai_test_status = None;
        }
        persist_config(st, "设置已自动保存", false);
    }
}

/// 单行原生 EDIT 子类过程：补齐 Ctrl+A 全选，并拦截 Enter/Esc 结束编辑且消除系统提示音。
unsafe extern "system" fn inline_edit_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            if vk == b'A' as u16 && GetKeyState(VK_CONTROL.0 as i32) < 0 {
                SendMessageW(hwnd, EM_SETSEL, WPARAM(0), LPARAM(-1));
                return LRESULT(0);
            }
            if vk == VK_RETURN.0 || vk == VK_ESCAPE.0 {
                if let Ok(parent) = GetParent(hwnd) {
                    let _ = SetFocus(parent);
                }
                return LRESULT(0);
            }
        }
        WM_CHAR => {
            if matches!(wparam.0, 0x01 | 0x0D | 0x1B) {
                return LRESULT(0);
            }
        }
        _ => {}
    }
    let orig_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
    let orig_proc: WNDPROC = std::mem::transmute::<isize, WNDPROC>(orig_ptr);
    CallWindowProcW(orig_proc, hwnd, msg, wparam, lparam)
}
