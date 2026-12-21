//! 设置中心各分页内容绘制模块。
//!
//! 按侧边栏分页拆分为 7 个独立函数，仅保留必要且具备实际功能的设置项：
//! - 系统（界面主题、开机自启、历史条数、数据目录预览与切换、配置导入/导出）；
//! - 截图与贴图（快捷键提示卡、元素吸附模式、贴图光晕外观/双击行为/默认置顶）；
//! - 标注（6 格自定义快捷色板、默认线宽/字号/圆角/文字描边、默认平铺水印样式与重置）；
//! - 保存（自动保存开关、默认保存目录预览/打开、文件命名格式、前缀与示例）；
//! - 文字识别（引擎切换与就绪状态、本地自动检测、路径预览选择、AI 接口与连接测试）；
//! - 快捷键（全局热键录制与重置、内置快捷键参考表）；
//! - 关于（查看软件版本、检测更新源、自动/手动检查更新、导出诊断日志与开源/社区入口）。

use rustpin_core::{PhysicalRect, Rgba};
use rustpin_ocr::create_engine;
use rustpin_platform::MAX_EXTRA_CAPTURE_HOTKEYS;

use crate::canvas::COLOR_PALETTE;
use crate::config::{AnnotationPrefs, AppConfig};
use crate::floating_ui::{
    draw_modern_button, draw_modern_input, draw_panel_card, ButtonStyle, ButtonVariant,
};
use crate::icons::{
    draw_app_icon, draw_chat_icon, draw_external_link_icon, draw_folder_icon, draw_github_icon,
    draw_refresh_icon,
};
use crate::render::{draw_chevron, Surface};
use crate::text::{measure_text_width, TextAlign, TextRun, TextStyle};
use crate::theme::{self, DANGER, WHITE};
use crate::updater::CURRENT_VERSION;

use super::controls::{draw_mini_checkerboard, InputAccessory, PageCtx, PathAction, PathKind};
use super::{
    ActiveHotkeys, ControlId, DropdownId, HitItem, HotkeyTarget, InputId, PathField, SettingsTab,
    AI_PROTOCOL_OPTIONS, ANNO_CORNER_RADIUS_OPTIONS, ANNO_TEXT_SIZE_OPTIONS,
    ANNO_THICKNESS_OPTIONS, HISTORY_LIMIT_OPTIONS, OCR_OPTIONS, PIN_CARD_STYLE_OPTIONS,
    PIN_DBLCLK_OPTIONS, PP_OCR_MODEL_OPTIONS, SAVE_NAME_FORMAT_OPTIONS, SNAP_MODE_OPTIONS,
    THEME_MODE_OPTIONS, UPDATE_INTERVAL_OPTIONS, UPDATE_SOURCE_OPTIONS, WATERMARK_ANGLE_OPTIONS,
    WATERMARK_OPACITY_OPTIONS,
};

/// 供分页绘制只读访问的运行时状态视图（解耦对 `SettingsState` 内部可变字段的借用冲突）。
pub(super) struct TabView<'a> {
    pub config: &'a AppConfig,
    pub active_hotkeys: &'a ActiveHotkeys,
    pub recording_hotkey: Option<HotkeyTarget>,
    pub show_ai_api_key: bool,
    pub ai_testing: bool,
    pub ai_test_status: Option<&'a (bool, String)>,
    pub update_checking: bool,
    pub update_installing: bool,
    pub update_available: Option<&'a str>,
    pub download_progress: Option<crate::updater::DownloadProgress>,
    pub update_status: Option<&'a (bool, String, Option<String>)>,
    pub pp_ocr_status: Option<&'a str>,
}

/// 分发绘制当前激活的设置分页，返回内容区底部的逻辑 Y 坐标（用于计算滚动高度）。
pub(super) fn render_active_tab(
    tab: SettingsTab,
    ctx: &mut PageCtx<'_, '_>,
    view: &TabView<'_>,
    start_y: i32,
) -> i32 {
    match tab {
        SettingsTab::System => render_system_tab(ctx, view, start_y),
        SettingsTab::Capture => render_capture_tab(ctx, view, start_y),
        SettingsTab::Annotation => render_annotation_tab(ctx, view, start_y),
        SettingsTab::Save => render_save_tab(ctx, view, start_y),
        SettingsTab::Ocr => render_ocr_tab(ctx, view, start_y),
        SettingsTab::Shortcuts => render_shortcuts_tab(ctx, view, start_y),
        SettingsTab::About => render_about_tab(ctx, view, start_y),
    }
}

fn render_system_tab(ctx: &mut PageCtx<'_, '_>, view: &TabView<'_>, mut cy: i32) -> i32 {
    let pt = ctx.pt;
    let s = ctx.scale();
    let cfg = view.config;
    let path_h = ctx.path_row_height();

    // 卡片 1：常规与外观
    let card1_h = pt.card_pad_y * 2 + pt.row_h * 4;
    draw_panel_card(
        ctx.surface,
        PhysicalRect::new(ctx.content_x, cy, ctx.content_w as u32, card1_h as u32),
        pt,
    );
    let mut ry = cy + pt.card_pad_y;

    let theme_label = THEME_MODE_OPTIONS
        .iter()
        .find(|(k, _)| *k == cfg.theme_mode)
        .map(|(_, l)| *l)
        .unwrap_or("跟随系统");
    ctx.dropdown_row(ry, "界面主题", theme_label, DropdownId::ThemeMode, true);
    ry += pt.row_h;

    ctx.checkbox_row(
        ry,
        "开机后自动启动 RustPin（当前用户）",
        true,
        cfg.auto_start,
        ControlId::CheckAutoStart,
        true,
    );
    ry += pt.row_h;

    ctx.checkbox_row(
        ry,
        "启动时显示通知",
        true,
        cfg.notify_on_startup,
        ControlId::CheckStartupNotification,
        true,
    );
    ry += pt.row_h;

    let limit_label = HISTORY_LIMIT_OPTIONS
        .iter()
        .find(|(v, _)| *v == cfg.history_limit)
        .map(|(_, l)| *l)
        .unwrap_or("保留 50 条（推荐）");
    ctx.dropdown_row(
        ry,
        "截图历史保留条数",
        limit_label,
        DropdownId::HistoryLimit,
        false,
    );
    cy += card1_h;

    // 卡片 2：唯一可修改的应用数据根路径
    cy += (22.0 * s).round() as i32;
    ctx.draw_section_title(cy, "配置与数据目录");
    cy += (40.0 * s).round() as i32;

    let card2_h = pt.card_pad_y * 2 + path_h + (22.0 * s).round() as i32;
    draw_panel_card(
        ctx.surface,
        PhysicalRect::new(ctx.content_x, cy, ctx.content_w as u32, card2_h as u32),
        pt,
    );
    let mut r2 = cy + pt.card_pad_y;
    let is_custom_dir = AppConfig::is_custom_data_dir();
    let data_dir = AppConfig::app_data_dir().to_string_lossy().into_owned();
    let actions = [
        PathAction {
            label: "更改...",
            id: ControlId::BrowseDataDir,
            variant: ButtonVariant::Secondary,
            disabled: false,
            width_dp: 68.0,
        },
        PathAction {
            label: "打开",
            id: ControlId::OpenConfigDir,
            variant: ButtonVariant::Primary,
            disabled: false,
            width_dp: 58.0,
        },
        PathAction {
            label: "恢复默认",
            id: ControlId::ResetDataDir,
            variant: ButtonVariant::Secondary,
            disabled: !is_custom_dir,
            width_dp: 80.0,
        },
    ];
    r2 += ctx.path_preview_row(
        r2,
        "数据根目录（唯一路径入口）",
        PathKind::Folder,
        &data_dir,
        "",
        &actions,
        false,
    );
    ctx.texts.push(TextRun {
        x: ctx.inner_x(),
        y: r2 - (2.0 * s).round() as i32,
        width: ctx.inner_w(),
        height: (20.0 * s).round() as i32,
        text: "配置、截图历史、模型、日志及 pictures 保存目录均位于此目录下（更改将自动一并迁移）"
            .into(),
        style: TextStyle::UiCaption,
        align: TextAlign::LeftEllipsis,
        color: theme::palette().text_hint,
    });
    cy += card2_h;

    // 卡片 3：配置迁移（导出 / 导入 TOML）
    cy += (22.0 * s).round() as i32;
    ctx.draw_section_title(cy, "配置迁移");
    cy += (40.0 * s).round() as i32;

    let card3_h = pt.card_pad_y * 2 + pt.row_h * 2;
    draw_panel_card(
        ctx.surface,
        PhysicalRect::new(ctx.content_x, cy, ctx.content_w as u32, card3_h as u32),
        pt,
    );
    let mut r3 = cy + pt.card_pad_y;
    ctx.action_row(
        r3,
        "导出当前配置",
        "导出配置",
        108.0,
        ButtonVariant::Primary,
        false,
        ControlId::ExportConfig,
        true,
    );
    r3 += pt.row_h;
    ctx.action_row(
        r3,
        "导入配置文件",
        "导入配置",
        108.0,
        ButtonVariant::Secondary,
        false,
        ControlId::ImportConfig,
        false,
    );

    cy + card3_h
}

fn render_capture_tab(ctx: &mut PageCtx<'_, '_>, view: &TabView<'_>, mut cy: i32) -> i32 {
    let pt = ctx.pt;
    let s = ctx.scale();
    let cfg = view.config;

    // 卡片 1：截图检测与引导
    let card1_h = pt.card_pad_y * 2 + pt.row_h * 2;
    draw_panel_card(
        ctx.surface,
        PhysicalRect::new(ctx.content_x, cy, ctx.content_w as u32, card1_h as u32),
        pt,
    );
    let mut ry = cy + pt.card_pad_y;

    ctx.checkbox_row(
        ry,
        "唤起截图时在屏幕角落显示自动避让的全局快捷键提示卡",
        true,
        cfg.show_shortcut_guide,
        ControlId::CheckShowGuide,
        true,
    );
    ry += pt.row_h;

    let snap_label = SNAP_MODE_OPTIONS
        .iter()
        .find(|(v, _)| *v == cfg.default_window_snap)
        .map(|(_, l)| *l)
        .unwrap_or("智能最小 UI 元素（推荐）");
    ctx.dropdown_row(
        ry,
        "默认元素吸附模式",
        snap_label,
        DropdownId::SnapMode,
        false,
    );
    cy += card1_h + (24.0 * s).round() as i32;

    // 卡片 2：桌面贴图行为与光晕边框外观
    ctx.draw_section_title(cy, "桌面贴图");
    cy += (42.0 * s).round() as i32;

    let card2_h = pt.card_pad_y * 2 + pt.row_h * 3;
    draw_panel_card(
        ctx.surface,
        PhysicalRect::new(ctx.content_x, cy, ctx.content_w as u32, card2_h as u32),
        pt,
    );
    let mut ry2 = cy + pt.card_pad_y;

    let pin_style_label = PIN_CARD_STYLE_OPTIONS
        .iter()
        .find(|(k, _)| *k == cfg.pin_card_style)
        .map(|(_, l)| *l)
        .unwrap_or("主题色光晕（推荐）");
    ctx.dropdown_row(
        ry2,
        "贴图边框与光晕",
        pin_style_label,
        DropdownId::PinCardStyle,
        true,
    );
    ry2 += pt.row_h;

    let pin_dbl_label = PIN_DBLCLK_OPTIONS
        .iter()
        .find(|(k, _)| *k == cfg.pin_double_click)
        .map(|(_, l)| *l)
        .unwrap_or("关闭贴图（默认）");
    ctx.dropdown_row(
        ry2,
        "双击贴图操作",
        pin_dbl_label,
        DropdownId::PinDoubleClick,
        true,
    );
    ry2 += pt.row_h;

    ctx.checkbox_row(
        ry2,
        "新建贴图时默认窗口置顶",
        false,
        cfg.pin_default_topmost,
        ControlId::CheckPinTopmost,
        false,
    );
    cy + card2_h
}

fn render_annotation_tab(ctx: &mut PageCtx<'_, '_>, view: &TabView<'_>, mut cy: i32) -> i32 {
    let pt = ctx.pt;
    let s = ctx.scale();
    let anno = &view.config.annotation;
    let ix = ctx.inner_x();

    // 卡片 1：自定义 6 格色板与默认描边参数
    let card1_h = pt.card_pad_y * 2 + pt.row_h * 5;
    draw_panel_card(
        ctx.surface,
        PhysicalRect::new(ctx.content_x, cy, ctx.content_w as u32, card1_h as u32),
        pt,
    );
    let mut ry = cy + pt.card_pad_y;

    let left_w = (150.0 * s).round() as i32;
    ctx.texts.push(TextRun {
        x: ix,
        y: ry,
        width: left_w,
        height: pt.row_h,
        text: "自定义快捷色板".into(),
        style: TextStyle::UiBody,
        align: TextAlign::Left,
        color: theme::palette().text,
    });
    let sw_sz = (24.0 * s).round() as i32;
    let sw_gap = (8.0 * s).round() as i32;
    let sw_y = ry + (pt.row_h - sw_sz) / 2;
    for (i, &col) in anno.palette.iter().enumerate() {
        let sx = ix + left_w + i as i32 * (sw_sz + sw_gap);
        let sw_rc = PhysicalRect::new(sx, sw_y, sw_sz as u32, sw_sz as u32);
        if col.a < 255 {
            draw_mini_checkerboard(ctx.surface, sw_rc, s);
        }
        ctx.surface.fill_rounded_rect(sw_rc, 5.0 * s, col);
        ctx.surface
            .stroke_rounded_rect(sw_rc, 5.0 * s, 1.0, pt.border);
    }
    let rp_w = (112.0 * s).round() as i32;
    let rp_rc = PhysicalRect::new(
        ctx.content_x + ctx.content_w - pt.card_pad_x - rp_w,
        ry + (pt.row_h - pt.btn_h) / 2,
        rp_w as u32,
        pt.btn_h as u32,
    );
    let palette_is_default = anno.palette == COLOR_PALETTE;
    draw_modern_button(
        ctx.surface,
        rp_rc,
        "恢复默认色板",
        ButtonStyle {
            variant: ButtonVariant::Secondary,
            hovered: ctx.hovered == Some(ControlId::ResetPalette),
            disabled: palette_is_default,
        },
        pt,
        ctx.texts,
    );
    if !palette_is_default {
        ctx.hits.push(HitItem {
            id: ControlId::ResetPalette,
            rect: rp_rc,
        });
    }
    ctx.draw_row_divider(ry, pt.row_h);
    ry += pt.row_h;

    let thick_custom = format!("{} px（自定义）", anno.thickness);
    let thick_label = ANNO_THICKNESS_OPTIONS
        .iter()
        .find(|(v, _)| *v == anno.thickness)
        .map(|(_, l)| *l)
        .unwrap_or(thick_custom.as_str());
    ctx.dropdown_row(
        ry,
        "默认画笔与图形线宽",
        thick_label,
        DropdownId::AnnoThickness,
        true,
    );
    ry += pt.row_h;

    let tsize_custom = format!("{} px（自定义）", anno.text_size);
    let tsize_label = ANNO_TEXT_SIZE_OPTIONS
        .iter()
        .find(|(v, _)| *v == anno.text_size)
        .map(|(_, l)| *l)
        .unwrap_or(tsize_custom.as_str());
    ctx.dropdown_row(
        ry,
        "默认文本标注字号",
        tsize_label,
        DropdownId::AnnoTextSize,
        true,
    );
    ry += pt.row_h;

    let cr_custom = format!("{} px（自定义）", anno.shape_corner_radius);
    let cr_label = ANNO_CORNER_RADIUS_OPTIONS
        .iter()
        .find(|(v, _)| *v == anno.shape_corner_radius)
        .map(|(_, l)| *l)
        .unwrap_or(cr_custom.as_str());
    ctx.dropdown_row(
        ry,
        "矩形默认圆角半径",
        cr_label,
        DropdownId::AnnoCornerRadius,
        true,
    );
    ry += pt.row_h;

    ctx.checkbox_row(
        ry,
        "文本标注默认开启抗锯齿平滑描边",
        false,
        anno.text_outline,
        ControlId::CheckTextOutline,
        false,
    );
    cy += card1_h + (24.0 * s).round() as i32;

    // 卡片 2：斜铺水印默认设置
    ctx.draw_section_title(cy, "平铺水印默认样式");
    cy += (42.0 * s).round() as i32;

    let card2_h = pt.card_pad_y * 2 + pt.row_h * 4;
    draw_panel_card(
        ctx.surface,
        PhysicalRect::new(ctx.content_x, cy, ctx.content_w as u32, card2_h as u32),
        pt,
    );
    let mut ry2 = cy + pt.card_pad_y;

    ctx.input_row(
        ry2,
        "默认水印文案",
        &anno.watermark_text,
        "输入默认水印文字（如：仅供内部使用）",
        false,
        InputId::WatermarkText,
        InputAccessory::None,
        true,
    );
    ry2 += pt.row_h;

    let ang_custom = format!("{}°", anno.watermark_angle);
    let ang_label = WATERMARK_ANGLE_OPTIONS
        .iter()
        .find(|(v, _)| *v == anno.watermark_angle)
        .map(|(_, l)| *l)
        .unwrap_or(ang_custom.as_str());
    ctx.dropdown_row(
        ry2,
        "水印倾斜角度",
        ang_label,
        DropdownId::WatermarkAngle,
        true,
    );
    ry2 += pt.row_h;

    let op_custom = format!("{}%", anno.watermark_opacity);
    let op_label = WATERMARK_OPACITY_OPTIONS
        .iter()
        .find(|(v, _)| *v == anno.watermark_opacity)
        .map(|(_, l)| *l)
        .unwrap_or(op_custom.as_str());
    ctx.dropdown_row(
        ry2,
        "水印不透明度",
        op_label,
        DropdownId::WatermarkOpacity,
        true,
    );
    ry2 += pt.row_h;

    ctx.action_row(
        ry2,
        "恢复标注默认参数",
        "重置标注偏好",
        124.0,
        ButtonVariant::Secondary,
        *anno == AnnotationPrefs::default(),
        ControlId::ResetAnnotationPrefs,
        false,
    );
    cy + card2_h
}

fn render_save_tab(ctx: &mut PageCtx<'_, '_>, view: &TabView<'_>, cy: i32) -> i32 {
    let pt = ctx.pt;
    let s = ctx.scale();
    let cfg = view.config;
    let ix = ctx.inner_x();
    let path_h = ctx.path_row_height();

    let card1_h = pt.card_pad_y * 2 + pt.row_h * 3 + path_h + (22.0 * s).round() as i32;
    draw_panel_card(
        ctx.surface,
        PhysicalRect::new(ctx.content_x, cy, ctx.content_w as u32, card1_h as u32),
        pt,
    );
    let mut ry = cy + pt.card_pad_y;

    ctx.checkbox_row(
        ry,
        "截图复制或贴图时自动保存 PNG 到下方目录",
        true,
        cfg.auto_save,
        ControlId::CheckAutoSave,
        true,
    );
    ry += pt.row_h;

    let pictures_dir = AppConfig::pictures_dir().to_string_lossy().into_owned();
    let save_actions = [PathAction {
        label: "打开",
        id: ControlId::OpenSaveDir,
        variant: ButtonVariant::Primary,
        disabled: false,
        width_dp: 58.0,
    }];
    ry += ctx.path_preview_row(
        ry,
        "保存位置（自动跟随配置与数据目录）",
        PathKind::Folder,
        &pictures_dir,
        "未设置",
        &save_actions,
        false,
    );
    ctx.texts.push(TextRun {
        x: ix,
        y: ry - (4.0 * s).round() as i32,
        width: ctx.inner_w(),
        height: (20.0 * s).round() as i32,
        text: "如需更改位置，请前往「系统 → 配置与数据目录」".into(),
        style: TextStyle::UiCaption,
        align: TextAlign::LeftEllipsis,
        color: theme::palette().text_hint,
    });
    ry += (22.0 * s).round() as i32;
    ctx.surface
        .fill_rect(ix, ry - 1, ctx.inner_w(), 1, theme::palette().divider);

    let fmt_label = SAVE_NAME_FORMAT_OPTIONS
        .iter()
        .find(|(k, _)| *k == cfg.save_name_format)
        .map(|(_, l)| *l)
        .unwrap_or("日期时间（2026-12-12_01-32-00）");
    ctx.dropdown_row(
        ry,
        "文件命名格式",
        fmt_label,
        DropdownId::SaveNameFormat,
        true,
    );
    ry += pt.row_h;

    let lbl_w = (128.0 * s).round() as i32;
    let gap = (8.0 * s).round() as i32;
    ctx.texts.push(TextRun {
        x: ix,
        y: ry,
        width: lbl_w,
        height: pt.row_h,
        text: "文件名前缀".into(),
        style: TextStyle::UiBody,
        align: TextAlign::Left,
        color: theme::palette().text,
    });
    let prefix_w = (180.0 * s).round() as i32;
    let prefix_rect = PhysicalRect::new(
        ix + lbl_w,
        ry + (pt.row_h - pt.dropdown_h) / 2,
        prefix_w as u32,
        pt.dropdown_h as u32,
    );
    draw_modern_input(
        ctx.surface,
        prefix_rect,
        &cfg.file_prefix,
        ctx.focused_input == Some(InputId::FilePrefix),
        ctx.hovered == Some(ControlId::Input(InputId::FilePrefix)),
        pt,
        ctx.texts,
    );
    ctx.hits.push(HitItem {
        id: ControlId::Input(InputId::FilePrefix),
        rect: prefix_rect,
    });
    let sample_name = if cfg.save_name_format == "timestamp" {
        format!("{}_1733900000.png", cfg.file_prefix)
    } else {
        format!("{}_2026-12-12_01-32-00.png", cfg.file_prefix)
    };
    ctx.texts.push(TextRun {
        x: prefix_rect.right() + gap,
        y: ry,
        width: (ctx.content_x + ctx.content_w - pt.card_pad_x - prefix_rect.right() - gap).max(80),
        height: pt.row_h,
        text: format!("示例：{sample_name}"),
        style: TextStyle::UiCaption,
        align: TextAlign::LeftEllipsis,
        color: theme::palette().text_hint,
    });
    cy + card1_h
}

fn ocr_path_actions(field: PathField, is_folder: bool, has_value: bool) -> Vec<PathAction> {
    let browse_id = if is_folder {
        ControlId::BrowseFolder(field)
    } else {
        ControlId::BrowseFile(field)
    };
    let mut actions = vec![PathAction {
        label: "选择...",
        id: browse_id,
        variant: ButtonVariant::Secondary,
        disabled: false,
        width_dp: 68.0,
    }];
    if has_value {
        actions.push(PathAction {
            label: "清除",
            id: ControlId::ClearPath(field),
            variant: ButtonVariant::Secondary,
            disabled: false,
            width_dp: 56.0,
        });
    }
    actions
}

fn render_ocr_tab(ctx: &mut PageCtx<'_, '_>, view: &TabView<'_>, mut cy: i32) -> i32 {
    let pt = ctx.pt;
    let s = ctx.scale();
    let cfg = view.config;
    let ix = ctx.inner_x();
    let path_h = ctx.path_row_height();

    // 卡片 1：默认 OCR 引擎与实时就绪状态
    let card1_h = pt.card_pad_y * 2 + pt.row_h * 3;
    draw_panel_card(
        ctx.surface,
        PhysicalRect::new(ctx.content_x, cy, ctx.content_w as u32, card1_h as u32),
        pt,
    );
    let mut ry = cy + pt.card_pad_y;

    let ocr_label = OCR_OPTIONS
        .iter()
        .find(|(k, _)| *k == cfg.ocr_engine)
        .map(|(_, l)| *l)
        .unwrap_or("本地 OCR（默认）");
    ctx.dropdown_row(
        ry,
        "默认文字识别引擎",
        ocr_label,
        DropdownId::OcrEngine,
        true,
    );
    ry += pt.row_h;

    ctx.checkbox_row(
        ry,
        "首选引擎未配置或不可用时，自动回退至 Windows 原生 OCR",
        false,
        cfg.ocr_fallback_windows,
        ControlId::CheckOcrFallback,
        true,
    );
    ry += pt.row_h;

    let ocr_cfg = cfg.to_ocr_config();
    let engine_ready = create_engine(&ocr_cfg).is_available();
    let is_native_direct = cfg.ocr_engine == "local"
        && cfg.local_ocr_bridge.trim().is_empty()
        && rustpin_ocr::LocalOcrEngine::new(ocr_cfg.local.clone())
            .native_launch_spec()
            .is_some();
    let pill_text = if is_native_direct {
        "● 已就绪（内置直连模式）"
    } else if engine_ready {
        "● 已就绪"
    } else if cfg.ocr_fallback_windows {
        "○ 待配置（回退 Windows OCR）"
    } else {
        "○ 待配置"
    };
    let pill_text_w = measure_text_width(pill_text, TextStyle::UiCaption, s).ceil() as i32;
    let pill_w = (pill_text_w + (24.0 * s).round() as i32).max((96.0 * s).round() as i32);
    let pill_h = (28.0 * s).round() as i32;
    let pill_x = ctx.content_x + ctx.content_w - pt.card_pad_x - pill_w;
    let pill_rc = PhysicalRect::new(
        pill_x,
        ry + (pt.row_h - pill_h) / 2,
        pill_w as u32,
        pill_h as u32,
    );
    ctx.texts.push(TextRun {
        x: ix,
        y: ry,
        width: (pill_x - ix - (12.0 * s).round() as i32).max(80),
        height: pt.row_h,
        text: "当前引擎状态".into(),
        style: TextStyle::UiBody,
        align: TextAlign::Left,
        color: theme::palette().text,
    });
    ctx.surface.fill_rounded_rect(
        pill_rc,
        pill_h as f32 * 0.5,
        if engine_ready {
            theme::palette().success_soft
        } else {
            theme::palette().hover
        },
    );
    ctx.texts.push(TextRun {
        x: pill_rc.x,
        y: pill_rc.y,
        width: pill_w,
        height: pill_h,
        text: pill_text.into(),
        style: TextStyle::UiCaption,
        align: TextAlign::Center,
        color: if engine_ready {
            theme::palette().success_text
        } else {
            theme::palette().text_hint
        },
    });
    cy += card1_h;

    if !matches!(cfg.ocr_engine.as_str(), "local" | "pp_ocr" | "ai") {
        return cy;
    }

    // 卡片 2：当前引擎专属参数配置（Windows 原生 OCR 无需参数，不展示空说明卡片）
    cy += (22.0 * s).round() as i32;
    ctx.draw_section_title(cy, "引擎参数配置");
    cy += (40.0 * s).round() as i32;

    match cfg.ocr_engine.as_str() {
        "local" => {
            let c2_h = pt.card_pad_y * 2 + pt.row_h + path_h * 3;
            draw_panel_card(
                ctx.surface,
                PhysicalRect::new(ctx.content_x, cy, ctx.content_w as u32, c2_h as u32),
                pt,
            );
            let mut r2 = cy + pt.card_pad_y;

            ctx.action_row(
                r2,
                "扫描本机 OCR 组件与运行库",
                "自动检测路径",
                124.0,
                ButtonVariant::Primary,
                false,
                ControlId::AutoDetectLocalOcr,
                true,
            );
            r2 += pt.row_h;

            let bridge_actions = ocr_path_actions(
                PathField::Bridge,
                false,
                !cfg.local_ocr_bridge.trim().is_empty(),
            );
            r2 += ctx.path_preview_row(
                r2,
                "桥接程序路径",
                PathKind::File,
                &cfg.local_ocr_bridge,
                "未设置（可选）",
                &bridge_actions,
                true,
            );

            let exe_actions =
                ocr_path_actions(PathField::Exe, false, !cfg.local_ocr_exe.trim().is_empty());
            r2 += ctx.path_preview_row(
                r2,
                "OCR 组件路径",
                PathKind::File,
                &cfg.local_ocr_exe,
                "未设置",
                &exe_actions,
                true,
            );

            let dir_actions =
                ocr_path_actions(PathField::Dir, true, !cfg.local_ocr_dir.trim().is_empty());
            ctx.path_preview_row(
                r2,
                "运行库目录",
                PathKind::Folder,
                &cfg.local_ocr_dir,
                "未设置（可选）",
                &dir_actions,
                false,
            );
            cy + c2_h
        }
        "pp_ocr" => {
            let c2_h = pt.card_pad_y * 2 + pt.row_h + path_h + (22.0 * s).round() as i32;
            draw_panel_card(
                ctx.surface,
                PhysicalRect::new(ctx.content_x, cy, ctx.content_w as u32, c2_h as u32),
                pt,
            );
            let mut r2 = cy + pt.card_pad_y;

            let model_label = PP_OCR_MODEL_OPTIONS
                .iter()
                .find(|(key, _)| *key == cfg.pp_ocr_model_size)
                .map(|(_, label)| *label)
                .unwrap_or("轻量（Small）");
            ctx.dropdown_row(r2, "模型规格", model_label, DropdownId::PpOcrModel, true);
            r2 += pt.row_h;
            ctx.texts.push(TextRun {
                x: ctx.inner_x(),
                y: r2 - (6.0 * s).round() as i32,
                width: (ctx.content_w - pt.card_pad_x * 2).max(120),
                height: (20.0 * s).round() as i32,
                text: "ModelScope 优先 · PP-OCRv6 · 可检查模型更新".into(),
                style: TextStyle::UiCaption,
                align: TextAlign::Left,
                color: theme::palette().text_hint,
            });

            let model_dir_str = AppConfig::pp_ocr_models_dir(&cfg.pp_ocr_model_size)
                .to_string_lossy()
                .into_owned();
            let models_actions = [
                PathAction {
                    label: "下载模型",
                    id: ControlId::DownloadPpOcr,
                    variant: ButtonVariant::Primary,
                    disabled: false,
                    width_dp: 76.0,
                },
                PathAction {
                    label: "打开",
                    id: ControlId::OpenPpOcrModelsDir,
                    variant: ButtonVariant::Secondary,
                    disabled: false,
                    width_dp: 58.0,
                },
            ];
            ctx.path_preview_row(
                r2,
                "模型目录（自动跟随配置与数据目录）",
                PathKind::Folder,
                &model_dir_str,
                "未下载",
                &models_actions,
                false,
            );
            r2 += path_h;
            ctx.texts.push(TextRun {
                x: ctx.inner_x(),
                y: r2 - (4.0 * s).round() as i32,
                width: (ctx.content_w - pt.card_pad_x * 2).max(120),
                height: (20.0 * s).round() as i32,
                text: view.pp_ocr_status.map(str::to_owned).unwrap_or_else(|| {
                    "首次识别时加载模型；目录需包含 det.onnx、rec.onnx 和字典文件".into()
                }),
                style: TextStyle::UiCaption,
                align: TextAlign::Left,
                color: theme::palette().text_hint,
            });
            cy + c2_h
        }
        "ai" => {
            let c2_h = pt.card_pad_y * 2 + pt.row_h * 5;
            draw_panel_card(
                ctx.surface,
                PhysicalRect::new(ctx.content_x, cy, ctx.content_w as u32, c2_h as u32),
                pt,
            );
            let mut r2 = cy + pt.card_pad_y;

            let proto_label = AI_PROTOCOL_OPTIONS
                .iter()
                .find(|(k, _)| *k == cfg.ai_ocr_protocol)
                .map(|(_, l)| *l)
                .unwrap_or("OpenAI 兼容协议（/chat/completions）");
            ctx.dropdown_row(r2, "接口协议", proto_label, DropdownId::AiProtocol, true);
            r2 += pt.row_h;

            let (ep_hint, model_hint, key_hint) = match cfg.ai_ocr_protocol.as_str() {
                "ollama" => (
                    "例如 http://127.0.0.1:11434（支持填基础地址或 /api/chat）",
                    "填写本机视觉模型名称（如 qwen2.5vl / llava）",
                    "本地 Ollama 通常可留空",
                ),
                "anthropic" => (
                    "填写兼容 Anthropic Messages 协议的地址（如 .../v1/messages）",
                    "填写支持视觉输入的模型名称",
                    "点击输入或粘贴 API Key",
                ),
                _ => (
                    "填写 OpenAI 兼容地址（支持填 /v1 或 /v1/chat/completions）",
                    "填写支持视觉输入的模型名称",
                    "点击输入或粘贴 API Key（本地接口可留空）",
                ),
            };

            ctx.input_row(
                r2,
                "API Endpoint",
                &cfg.ai_ocr_endpoint,
                ep_hint,
                false,
                InputId::AiOcrEndpoint,
                InputAccessory::None,
                true,
            );
            r2 += pt.row_h;
            ctx.input_row(
                r2,
                "视觉模型名称",
                &cfg.ai_ocr_model,
                model_hint,
                false,
                InputId::AiOcrModel,
                InputAccessory::None,
                true,
            );
            r2 += pt.row_h;
            ctx.input_row(
                r2,
                "API Key",
                &cfg.ai_ocr_api_key,
                key_hint,
                !view.show_ai_api_key,
                InputId::AiOcrApiKey,
                InputAccessory::EyeToggle {
                    visible: view.show_ai_api_key,
                    id: ControlId::ToggleAiKeyVisibility,
                },
                true,
            );
            r2 += pt.row_h;

            let test_w = (120.0 * s).round() as i32;
            let test_rc = PhysicalRect::new(
                ctx.content_x + ctx.content_w - pt.card_pad_x - test_w,
                r2 + (pt.row_h - pt.btn_h) / 2,
                test_w as u32,
                pt.btn_h as u32,
            );
            let test_disabled = view.ai_testing || !engine_ready;
            let test_label = if view.ai_testing {
                "正在测试..."
            } else {
                "测试 AI 连接"
            };
            let lbl_w = (88.0 * s).round() as i32;
            ctx.texts.push(TextRun {
                x: ix,
                y: r2,
                width: lbl_w,
                height: pt.row_h,
                text: "连接测试".into(),
                style: TextStyle::UiBody,
                align: TextAlign::Left,
                color: theme::palette().text,
            });
            if view.ai_testing {
                let status_x = ix + lbl_w + (8.0 * s).round() as i32;
                ctx.texts.push(TextRun {
                    x: status_x,
                    y: r2,
                    width: (test_rc.x - status_x - (12.0 * s).round() as i32).max(60),
                    height: pt.row_h,
                    text: "正在发送握手测试...".into(),
                    style: TextStyle::UiCaption,
                    align: TextAlign::LeftEllipsis,
                    color: theme::palette().text_hint,
                });
            } else if let Some((ok, msg)) = view.ai_test_status {
                let status_x = ix + lbl_w + (8.0 * s).round() as i32;
                ctx.texts.push(TextRun {
                    x: status_x,
                    y: r2,
                    width: (test_rc.x - status_x - (12.0 * s).round() as i32).max(60),
                    height: pt.row_h,
                    text: msg.clone(),
                    style: TextStyle::UiCaption,
                    align: TextAlign::LeftEllipsis,
                    color: if *ok {
                        theme::palette().success_text
                    } else {
                        DANGER
                    },
                });
            }
            draw_modern_button(
                ctx.surface,
                test_rc,
                test_label,
                ButtonStyle {
                    variant: ButtonVariant::Primary,
                    hovered: ctx.hovered == Some(ControlId::TestAiOcr),
                    disabled: test_disabled,
                },
                pt,
                ctx.texts,
            );
            if !test_disabled {
                ctx.hits.push(HitItem {
                    id: ControlId::TestAiOcr,
                    rect: test_rc,
                });
            }
            cy + c2_h
        }
        _ => cy,
    }
}

fn render_shortcuts_tab(ctx: &mut PageCtx<'_, '_>, view: &TabView<'_>, mut cy: i32) -> i32 {
    let pt = ctx.pt;
    let s = ctx.scale();
    let cfg = view.config;
    let ix = ctx.inner_x();

    // 1. 全局快捷键自定义录制卡片
    ctx.texts.push(TextRun {
        x: ctx.content_x,
        y: cy,
        width: ctx.content_w,
        height: (28.0 * s).round() as i32,
        text: "全局快捷键（点击按键框录制，支持 ~ / F1~F24 / PrintScreen / 小键盘，或搭配 Ctrl / Alt / Shift 组合）".into(),
        style: TextStyle::UiBodySemibold,
        align: TextAlign::Left,
        color: theme::palette().text,
    });
    cy += (34.0 * s).round() as i32;

    enum ShortcutRowKind {
        Hotkey {
            target: HotkeyTarget,
            label: String,
            display: String,
            action_id: ControlId,
            action_label: &'static str,
            action_enabled: bool,
        },
        AddExtra,
    }

    let mut hk_rows = Vec::with_capacity(4 + cfg.hotkey_capture_extra.len());
    hk_rows.push(ShortcutRowKind::Hotkey {
        target: HotkeyTarget::Capture,
        label: "全局唤起截图（主）".into(),
        display: if cfg.hotkey_capture.is_empty() {
            format!("默认 ({})", view.active_hotkeys.capture)
        } else {
            view.active_hotkeys.capture.clone()
        },
        action_id: ControlId::ResetHotkey(HotkeyTarget::Capture),
        action_label: "默认",
        action_enabled: !cfg.hotkey_capture.is_empty(),
    });
    for (i, spec) in cfg.hotkey_capture_extra.iter().enumerate() {
        let display = match view.active_hotkeys.capture_extra.get(i) {
            Some(Some(bound)) => bound.clone(),
            _ => format!("{spec} (被占用)"),
        };
        hk_rows.push(ShortcutRowKind::Hotkey {
            target: HotkeyTarget::CaptureExtra(i),
            label: format!("附加截图快捷键 {}", i + 1),
            display,
            action_id: ControlId::RemoveCaptureHotkey(i),
            action_label: "删除",
            action_enabled: true,
        });
    }
    if cfg.hotkey_capture_extra.len() < MAX_EXTRA_CAPTURE_HOTKEYS
        || view.recording_hotkey == Some(HotkeyTarget::NewCaptureExtra)
    {
        hk_rows.push(ShortcutRowKind::AddExtra);
    }
    hk_rows.push(ShortcutRowKind::Hotkey {
        target: HotkeyTarget::QuickCopy,
        label: "一键框选复制到剪贴板".into(),
        display: if cfg.hotkey_quick_copy.is_empty() {
            format!(
                "默认 ({})",
                view.active_hotkeys
                    .quick_copy
                    .as_deref()
                    .unwrap_or("未绑定")
            )
        } else {
            view.active_hotkeys
                .quick_copy
                .clone()
                .unwrap_or_else(|| format!("{} (被占用)", cfg.hotkey_quick_copy))
        },
        action_id: ControlId::ResetHotkey(HotkeyTarget::QuickCopy),
        action_label: "默认",
        action_enabled: !cfg.hotkey_quick_copy.is_empty(),
    });
    hk_rows.push(ShortcutRowKind::Hotkey {
        target: HotkeyTarget::DelayedCapture,
        label: format!(
            "延迟截图（{} 秒）",
            rustpin_platform::CAPTURE_DELAY_SECONDS[0]
        ),
        display: if cfg.hotkey_delayed_capture.is_empty() {
            "未绑定".into()
        } else {
            view.active_hotkeys
                .delayed_capture
                .clone()
                .unwrap_or_else(|| format!("{} (被占用)", cfg.hotkey_delayed_capture))
        },
        action_id: ControlId::ResetHotkey(HotkeyTarget::DelayedCapture),
        action_label: "清除",
        action_enabled: !cfg.hotkey_delayed_capture.is_empty(),
    });
    hk_rows.push(ShortcutRowKind::Hotkey {
        target: HotkeyTarget::Pin,
        label: "剪贴板一键贴图".into(),
        display: if cfg.hotkey_pin.is_empty() {
            format!(
                "默认 ({})",
                view.active_hotkeys.pin.as_deref().unwrap_or("未绑定")
            )
        } else {
            view.active_hotkeys
                .pin
                .clone()
                .unwrap_or_else(|| cfg.hotkey_pin.clone())
        },
        action_id: ControlId::ResetHotkey(HotkeyTarget::Pin),
        action_label: "默认",
        action_enabled: !cfg.hotkey_pin.is_empty(),
    });
    hk_rows.push(ShortcutRowKind::Hotkey {
        target: HotkeyTarget::TogglePins,
        label: "隐藏 / 显示全部贴图".into(),
        display: if cfg.hotkey_toggle_pins.is_empty() {
            format!(
                "默认 ({})",
                view.active_hotkeys
                    .toggle_pins
                    .as_deref()
                    .unwrap_or("未绑定")
            )
        } else {
            view.active_hotkeys
                .toggle_pins
                .clone()
                .unwrap_or_else(|| cfg.hotkey_toggle_pins.clone())
        },
        action_id: ControlId::ResetHotkey(HotkeyTarget::TogglePins),
        action_label: "默认",
        action_enabled: !cfg.hotkey_toggle_pins.is_empty(),
    });

    let hk_card_h = pt.card_pad_y * 2 + pt.row_h * hk_rows.len() as i32;
    draw_panel_card(
        ctx.surface,
        PhysicalRect::new(ctx.content_x, cy, ctx.content_w as u32, hk_card_h as u32),
        pt,
    );
    let mut hky = cy + pt.card_pad_y;
    let reset_w = (68.0 * s).round() as i32;
    let rec_w = (210.0 * s).round() as i32;
    let gap = (10.0 * s).round() as i32;

    for (idx, row) in hk_rows.iter().enumerate() {
        let reset_rc = PhysicalRect::new(
            ctx.content_x + ctx.content_w - pt.card_pad_x - reset_w,
            hky + (pt.row_h - pt.btn_h) / 2,
            reset_w as u32,
            pt.btn_h as u32,
        );
        let rec_rc = PhysicalRect::new(
            reset_rc.x - gap - rec_w,
            reset_rc.y,
            rec_w as u32,
            pt.btn_h as u32,
        );
        match row {
            ShortcutRowKind::Hotkey {
                target,
                label,
                display,
                action_id,
                action_label,
                action_enabled,
            } => {
                ctx.texts.push(TextRun {
                    x: ix,
                    y: hky,
                    width: (rec_rc.x - ix - gap).max(100),
                    height: pt.row_h,
                    text: label.clone(),
                    style: TextStyle::UiBody,
                    align: TextAlign::Left,
                    color: theme::palette().text,
                });

                let is_recording = view.recording_hotkey == Some(*target);
                let rec_text = if is_recording {
                    "请按下新快捷键 (Esc 取消)"
                } else {
                    display.as_str()
                };
                draw_modern_button(
                    ctx.surface,
                    rec_rc,
                    rec_text,
                    ButtonStyle {
                        variant: if is_recording {
                            ButtonVariant::Primary
                        } else {
                            ButtonVariant::Secondary
                        },
                        hovered: ctx.hovered == Some(ControlId::RecordHotkey(*target)),
                        disabled: false,
                    },
                    pt,
                    ctx.texts,
                );
                ctx.hits.push(HitItem {
                    id: ControlId::RecordHotkey(*target),
                    rect: rec_rc,
                });

                draw_modern_button(
                    ctx.surface,
                    reset_rc,
                    action_label,
                    ButtonStyle {
                        variant: ButtonVariant::Secondary,
                        hovered: ctx.hovered == Some(*action_id),
                        disabled: !*action_enabled,
                    },
                    pt,
                    ctx.texts,
                );
                if *action_enabled {
                    ctx.hits.push(HitItem {
                        id: *action_id,
                        rect: reset_rc,
                    });
                }
            }
            ShortcutRowKind::AddExtra => {
                ctx.texts.push(TextRun {
                    x: ix,
                    y: hky,
                    width: (rec_rc.x - ix - gap).max(100),
                    height: pt.row_h,
                    text: format!(
                        "添加自定义截图快捷键（最多 {} 个附加）",
                        MAX_EXTRA_CAPTURE_HOTKEYS
                    ),
                    style: TextStyle::UiCaption,
                    align: TextAlign::Left,
                    color: theme::palette().text_hint,
                });
                let is_recording = view.recording_hotkey == Some(HotkeyTarget::NewCaptureExtra);
                let add_label = if is_recording {
                    "请按下新快捷键 (Esc 取消)"
                } else {
                    "+ 添加截图快捷键"
                };
                let add_rc = PhysicalRect::new(
                    rec_rc.x,
                    rec_rc.y,
                    (reset_rc.right() - rec_rc.x) as u32,
                    pt.btn_h as u32,
                );
                draw_modern_button(
                    ctx.surface,
                    add_rc,
                    add_label,
                    ButtonStyle {
                        variant: if is_recording {
                            ButtonVariant::Primary
                        } else {
                            ButtonVariant::Secondary
                        },
                        hovered: ctx.hovered == Some(ControlId::AddCaptureHotkey),
                        disabled: false,
                    },
                    pt,
                    ctx.texts,
                );
                ctx.hits.push(HitItem {
                    id: ControlId::AddCaptureHotkey,
                    rect: add_rc,
                });
            }
        }

        if idx + 1 < hk_rows.len() {
            ctx.draw_row_divider(hky, pt.row_h);
        }
        hky += pt.row_h;
    }
    cy += hk_card_h + (22.0 * s).round() as i32;

    // 2. 内置快捷键参考表
    ctx.texts.push(TextRun {
        x: ctx.content_x,
        y: cy,
        width: ctx.content_w,
        height: (28.0 * s).round() as i32,
        text: "截图蒙层、矢量标注与贴图内置快捷键".into(),
        style: TextStyle::UiBodySemibold,
        align: TextAlign::Left,
        color: theme::palette().text,
    });
    cy += (34.0 * s).round() as i32;

    let items: [(&str, &str); 14] = [
        (
            "W / A / S / D",
            "逐像素（1px）微调鼠标光标位置，精准对齐与取色",
        ),
        (
            "鼠标滚轮",
            "未框选时切换父/子 UI 吸附；标注时调粗细/圆角/不透明度",
        ),
        ("Tab", "切换「窗口内 UI 元素」与「仅顶层窗口」吸附模式"),
        (
            "方向键",
            "1px 移动选区（Shift 调大小 / Ctrl 10px 快速步进）",
        ),
        ("M", "开关屏幕像素标尺与全屏十字测距参考线"),
        (
            "Shift+2 / 3",
            "快速切换「折线」（支持连续点选与 45° 吸附）/「箭头」",
        ),
        ("Shift+8 / -", "快速切换「文本标注」/「斜铺防截屏水印」工具"),
        (
            "Ctrl+Z / Y",
            "撤销或重做矢量标注（点击已选色块可弹出自定义调色板）",
        ),
        ("R / Shift+R", "恢复上次截图选区 / 立即重复复制上次选区"),
        (", / .", "打开截图历史中心查看并复用历史截图"),
        (
            "Shift / C",
            "切换 HEX / RGB 色值格式 / 复制色值（记录最近 10 个）",
        ),
        ("L / G", "对选区或悬停区域启动长截图 / 区域 MP4·GIF 录屏"),
        (
            "T / E / F2",
            "OCR 识别翻译 / 贴图二次标注 / 将选区贴图到桌面",
        ),
        (
            "Ctrl+S / Enter",
            "保存为 PNG / 复制到剪贴板（Esc 或右键退出）",
        ),
    ];
    let row_h = (42.0 * s).round() as i32;
    let card_h = pt.card_pad_y * 2 + row_h * items.len() as i32;
    draw_panel_card(
        ctx.surface,
        PhysicalRect::new(ctx.content_x, cy, ctx.content_w as u32, card_h as u32),
        pt,
    );
    let mut ry = cy + pt.card_pad_y;
    let key_w = (146.0 * s).round() as i32;
    let pill_h = (28.0 * s).round() as i32;
    for (idx, &(k, d)) in items.iter().enumerate() {
        let pill = PhysicalRect::new(ix, ry + (row_h - pill_h) / 2, key_w as u32, pill_h as u32);
        ctx.surface
            .fill_rounded_rect(pill, 6.0 * s, theme::palette().key_bg);
        ctx.texts.push(TextRun {
            x: pill.x,
            y: pill.y,
            width: key_w,
            height: pill_h,
            text: k.into(),
            style: TextStyle::UiSemibold,
            align: TextAlign::Center,
            color: theme::palette().text,
        });
        ctx.texts.push(TextRun {
            x: pill.right() + (16.0 * s).round() as i32,
            y: ry,
            width: (ctx.inner_w() - key_w - (16.0 * s).round() as i32).max(100),
            height: row_h,
            text: d.into(),
            style: TextStyle::UiBody,
            align: TextAlign::LeftEllipsis,
            color: theme::palette().text,
        });
        if idx + 1 < items.len() {
            ctx.surface.fill_rect(
                ix,
                ry + row_h - 1,
                ctx.inner_w(),
                1,
                theme::palette().divider,
            );
        }
        ry += row_h;
    }
    cy + card_h
}

/// 简化显示数据目录路径（位于 `%APPDATA%` 下时缩写为 `AppData/Roaming/...`）。
fn format_short_data_dir() -> String {
    let raw = AppConfig::app_data_dir().to_string_lossy().into_owned();
    let normalized = raw.replace('\\', "/");
    if let Some(pos) = normalized.find("/AppData/") {
        return normalized[pos + 1..].to_string();
    }
    let parts: Vec<&str> = normalized.split('/').filter(|p| !p.is_empty()).collect();
    if parts.len() > 3 {
        format!("{}/…/{}", parts[0], parts[parts.len() - 1])
    } else {
        normalized
    }
}

/// 在关于页大卡片右上角绘制柔光氛围与半透明玻璃取景框装饰（严格裁剪在圆角卡片内部）。
fn draw_about_ambient_backdrop(surface: &mut Surface<'_>, card: PhysicalRect, radius: f32, s: f32) {
    let dark = theme::is_dark();
    let cx_card = card.x as f32 + card.width as f32 * 0.5;
    let cy_card = card.y as f32 + card.height as f32 * 0.5;
    let hx_card = card.width as f32 * 0.5 - radius;
    let hy_card = card.height as f32 * 0.5 - radius;

    let card_cov = |px: f32, py: f32| -> f32 {
        let qx = (px - cx_card).abs() - hx_card;
        let qy = (py - cy_card).abs() - hy_card;
        let ox = qx.max(0.0);
        let oy = qy.max(0.0);
        let d = (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - radius;
        (0.5 - d).clamp(0.0, 1.0)
    };

    let sd_rbox = |lx: f32, ly: f32, hw: f32, hh: f32, r: f32| -> f32 {
        let qx = lx.abs() - (hw - r);
        let qy = ly.abs() - (hh - r);
        let ox = qx.max(0.0);
        let oy = qy.max(0.0);
        (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
    };

    let sd_seg = |px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32| -> f32 {
        let pax = px - ax;
        let pay = py - ay;
        let bax = bx - ax;
        let bay = by - ay;
        let h = ((pax * bax + pay * bay) / (bax * bax + bay * bay).max(1e-6)).clamp(0.0, 1.0);
        let dx = pax - bax * h;
        let dy = pay - bay * h;
        (dx * dx + dy * dy).sqrt()
    };

    // 1) 右上角柔光径向光晕（天蓝 + 暖杏），仅遍历右上区域以保持极低渲染开销。
    let blue_cx = card.right() as f32 - 110.0 * s;
    let blue_cy = card.y as f32 + 98.0 * s;
    let blue_r = 210.0 * s;
    let blue_col = if dark {
        Rgba::new(0x1E, 0x4A, 0x80, 0xFF)
    } else {
        Rgba::new(0xC8, 0xE2, 0xFF, 0xFF)
    };
    let blue_peak = if dark { 0.34 } else { 0.44 };

    let peach_cx = card.right() as f32 - 24.0 * s;
    let peach_cy = card.y as f32 + 78.0 * s;
    let peach_r = 148.0 * s;
    let peach_col = if dark {
        Rgba::new(0x6E, 0x3F, 0x2A, 0xFF)
    } else {
        Rgba::new(0xFF, 0xDE, 0xC6, 0xFF)
    };
    let peach_peak = if dark { 0.24 } else { 0.42 };

    let gx0 = (blue_cx - blue_r).floor().max(card.x as f32) as i32;
    let gy0 = card.y.max(0);
    let gx1 = card.right().min(surface.width() as i32);
    let gy1 = (blue_cy + blue_r).ceil().min(card.bottom() as f32) as i32;

    for py in gy0..gy1 {
        let fy = py as f32 + 0.5;
        let dy_b = fy - blue_cy;
        let dy_p = fy - peach_cy;
        for px in gx0..gx1 {
            let fx = px as f32 + 0.5;
            let mask = card_cov(fx, fy);
            if mask <= 0.0 {
                continue;
            }
            let db = (fx - blue_cx).hypot(dy_b);
            if db < blue_r {
                let t = 1.0 - db / blue_r;
                surface.blend_pixel(px, py, blue_col, t * t * blue_peak * mask);
            }
            let dp = (fx - peach_cx).hypot(dy_p);
            if dp < peach_r {
                let t = 1.0 - dp / peach_r;
                surface.blend_pixel(px, py, peach_col, t * t * peach_peak * mask);
            }
        }
    }

    // 卡片过窄时跳过几何玻璃卡片装饰，确保中央 Logo 与标题保持充足留白。
    if (card.width as f32) < 470.0 * s {
        return;
    }

    // 2) 辅助旋转圆角矩形绘制闭包（内部严格受卡片圆角裁剪）。
    let draw_glass_tile = |surface: &mut Surface<'_>,
                           tcx: f32,
                           tcy: f32,
                           hw: f32,
                           hh: f32,
                           r: f32,
                           angle_deg: f32,
                           fill_top: Rgba,
                           fill_bot: Rgba,
                           fill_alpha: f32,
                           border: Rgba,
                           border_alpha: f32,
                           shadow_alpha: f32| {
        let (sin_a, cos_a) = angle_deg.to_radians().sin_cos();
        let pad = hw.hypot(hh) + 16.0 * s;
        let x0 = (tcx - pad).floor().max(card.x as f32) as i32;
        let y0 = (tcy - pad).floor().max(card.y as f32) as i32;
        let x1 = (tcx + pad).ceil().min(card.right() as f32) as i32;
        let y1 = (tcy + pad).ceil().min(card.bottom() as f32) as i32;
        let shadow_col = Rgba::new(0x1B, 0x3A, 0x62, 0xFF);
        let lerp_u8 = |a: u8, b: u8, t: f32| (a as f32 + (b as f32 - a as f32) * t).round() as u8;

        for py in y0..y1 {
            let fy = py as f32 + 0.5;
            for px in x0..x1 {
                let fx = px as f32 + 0.5;
                let mask = card_cov(fx, fy);
                if mask <= 0.0 {
                    continue;
                }
                let dx = fx - tcx;
                let dy = fy - tcy;
                if shadow_alpha > 0.0 {
                    let sdx = dx - 2.0 * s;
                    let sdy = dy - 7.0 * s;
                    let slx = sdx * cos_a + sdy * sin_a;
                    let sly = -sdx * sin_a + sdy * cos_a;
                    let sd = sd_rbox(slx, sly, hw, hh, r);
                    if sd < 10.0 * s {
                        let st = (1.0 - (sd / (10.0 * s)).max(0.0)).powi(2);
                        surface.blend_pixel(px, py, shadow_col, st * shadow_alpha * mask);
                    }
                }
                let lx = dx * cos_a + dy * sin_a;
                let ly = -dx * sin_a + dy * cos_a;
                let d = sd_rbox(lx, ly, hw, hh, r);
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    let t = ((ly + hh) / (hh * 2.0).max(1.0)).clamp(0.0, 1.0);
                    let fc = Rgba::new(
                        lerp_u8(fill_top.r, fill_bot.r, t),
                        lerp_u8(fill_top.g, fill_bot.g, t),
                        lerp_u8(fill_top.b, fill_bot.b, t),
                        255,
                    );
                    surface.blend_pixel(px, py, fc, cov * fill_alpha * mask);
                }
                let border_cov = ((0.5 - d).clamp(0.0, 1.0)
                    - (0.5 - (d + 1.15 * s)).clamp(0.0, 1.0))
                .clamp(0.0, 1.0);
                if border_cov > 0.0 && border_alpha > 0.0 {
                    surface.blend_pixel(px, py, border, border_cov * border_alpha * mask);
                }
            }
        }
    };

    // 远景小图片玻璃卡（左上）
    let small_cx = card.right() as f32 - 148.0 * s;
    let small_cy = card.y as f32 + 74.0 * s;
    draw_glass_tile(
        surface,
        small_cx,
        small_cy,
        24.0 * s,
        19.0 * s,
        7.0 * s,
        -12.0,
        if dark {
            Rgba::new(0x28, 0x3A, 0x52, 0xFF)
        } else {
            Rgba::new(0xF6, 0xFA, 0xFF, 0xFF)
        },
        if dark {
            Rgba::new(0x1E, 0x2F, 0x47, 0xFF)
        } else {
            Rgba::new(0xDB, 0xEC, 0xFF, 0xFF)
        },
        if dark { 0.42 } else { 0.62 },
        if dark {
            Rgba::new(0x64, 0x95, 0xD2, 0xFF)
        } else {
            WHITE
        },
        if dark { 0.30 } else { 0.72 },
        0.0,
    );

    // 远景右侧浅蓝山峰照片卡片
    let back_cx = card.right() as f32 - 58.0 * s;
    let back_cy = card.y as f32 + 128.0 * s;
    draw_glass_tile(
        surface,
        back_cx,
        back_cy,
        34.0 * s,
        27.0 * s,
        9.0 * s,
        8.0,
        if dark {
            Rgba::new(0x27, 0x48, 0x6F, 0xFF)
        } else {
            Rgba::new(0xDA, 0xEE, 0xFF, 0xFF)
        },
        if dark {
            Rgba::new(0x1D, 0x37, 0x5A, 0xFF)
        } else {
            Rgba::new(0xB3, 0xDB, 0xFA, 0xFF)
        },
        if dark { 0.56 } else { 0.72 },
        if dark {
            Rgba::new(0x70, 0xA8, 0xE8, 0xFF)
        } else {
            WHITE
        },
        if dark { 0.28 } else { 0.76 },
        if dark { 0.14 } else { 0.05 },
    );

    // 在右侧卡片内部叠绘极简太阳与山影轮廓
    let draw_photo_glyph =
        |surface: &mut Surface<'_>, gcx: f32, gcy: f32, gs: f32, ang_deg: f32, alpha: f32| {
            let (sin_a, cos_a) = ang_deg.to_radians().sin_cos();
            let pad = 32.0 * gs;
            let x0 = (gcx - pad).floor().max(card.x as f32) as i32;
            let y0 = (gcy - pad).floor().max(card.y as f32) as i32;
            let x1 = (gcx + pad).ceil().min(card.right() as f32) as i32;
            let y1 = (gcy + pad).ceil().min(card.bottom() as f32) as i32;
            let col = if dark {
                Rgba::new(0x7F, 0xBE, 0xFF, 0xFF)
            } else {
                Rgba::new(0x5B, 0xAC, 0xF5, 0xFF)
            };
            let sun_col = if dark {
                Rgba::new(0xB4, 0xDA, 0xFF, 0xFF)
            } else {
                Rgba::new(0xF6, 0xFB, 0xFF, 0xFF)
            };
            for py in y0..y1 {
                let fy = py as f32 + 0.5;
                for px in x0..x1 {
                    let fx = px as f32 + 0.5;
                    let mask = card_cov(fx, fy);
                    if mask <= 0.0 {
                        continue;
                    }
                    let dx = fx - gcx;
                    let dy = fy - gcy;
                    let lx = (dx * cos_a + dy * sin_a) / gs;
                    let ly = (-dx * sin_a + dy * cos_a) / gs;
                    if sd_rbox(lx, ly, 26.0, 19.0, 4.0) > 0.0 {
                        continue;
                    }
                    // 小太阳
                    let d_sun = (lx - 11.0).hypot(ly + 8.0) - 4.0;
                    let cov_sun = (0.5 - d_sun * gs).clamp(0.0, 1.0);
                    if cov_sun > 0.0 {
                        surface.blend_pixel(px, py, sun_col, cov_sun * alpha * 1.15 * mask);
                    }
                    // 双层柔和山峰剪影
                    let m1_h = 18.0 - ((lx + 7.0) * 0.92).abs();
                    let m2_h = 13.0 - ((lx - 11.0) * 0.95).abs();
                    let ridge = (19.0 - m1_h).min(19.0 - m2_h);
                    if ly >= ridge {
                        let cov_m = ((ly - ridge) * gs + 0.5).clamp(0.0, 1.0);
                        surface.blend_pixel(px, py, col, cov_m * alpha * mask);
                    }
                }
            }
        };
    draw_photo_glyph(
        surface,
        back_cx,
        back_cy,
        s,
        8.0,
        if dark { 0.40 } else { 0.48 },
    );
    draw_photo_glyph(surface, small_cx, small_cy, s * 0.62, -12.0, 0.28);

    // 主前景倾斜毛玻璃取景框卡片
    let main_cx = card.right() as f32 - 102.0 * s;
    let main_cy = card.y as f32 + 100.0 * s;
    let main_ang = -11.0_f32;
    draw_glass_tile(
        surface,
        main_cx,
        main_cy,
        35.0 * s,
        35.0 * s,
        14.0 * s,
        main_ang,
        if dark {
            Rgba::new(0x2A, 0x3C, 0x55, 0xFF)
        } else {
            Rgba::new(0xFF, 0xFF, 0xFF, 0xFF)
        },
        if dark {
            Rgba::new(0x1E, 0x2B, 0x40, 0xFF)
        } else {
            Rgba::new(0xF0, 0xF7, 0xFF, 0xFF)
        },
        if dark { 0.72 } else { 0.88 },
        if dark {
            Rgba::new(0x6D, 0xA0, 0xDB, 0xFF)
        } else {
            WHITE
        },
        if dark { 0.42 } else { 0.94 },
        if dark { 0.26 } else { 0.09 },
    );

    // 主玻璃卡片内的四角取景框与中央光圈圆环（淡蓝到青色微渐变）
    let (sin_m, cos_m) = main_ang.to_radians().sin_cos();
    let pad = 42.0 * s;
    let mx0 = (main_cx - pad).floor().max(card.x as f32) as i32;
    let my0 = (main_cy - pad).floor().max(card.y as f32) as i32;
    let mx1 = (main_cx + pad).ceil().min(card.right() as f32) as i32;
    let my1 = (main_cy + pad).ceil().min(card.bottom() as f32) as i32;
    let stroke_h = 2.0 * s;
    for py in my0..my1 {
        let fy = py as f32 + 0.5;
        for px in mx0..mx1 {
            let fx = px as f32 + 0.5;
            let mask = card_cov(fx, fy);
            if mask <= 0.0 {
                continue;
            }
            let dx = fx - main_cx;
            let dy = fy - main_cy;
            let lx = (dx * cos_m + dy * sin_m) / s;
            let ly = (-dx * sin_m + dy * cos_m) / s;
            // 四角利用象限镜像简化 SDF
            let qx = lx.abs();
            let qy = ly.abs();
            let corner_r = 5.5;
            let half = 18.0;
            let arm = 9.0;
            let c_in = half - corner_r;
            let d_arc = ((qx - c_in).max(0.0).hypot((qy - c_in).max(0.0)) - corner_r).abs();
            let d_corner = if qx >= c_in && qy >= c_in {
                d_arc
            } else {
                sd_seg(qx, qy, half - arm, half, c_in, half).min(sd_seg(
                    qx,
                    qy,
                    half,
                    half - arm,
                    half,
                    c_in,
                ))
            };
            let d_ring = (lx.hypot(ly) - 7.8).abs();
            let d_px = d_corner.min(d_ring) * s - stroke_h;
            let cov = (0.5 - d_px).clamp(0.0, 1.0);
            if cov > 0.0 {
                let t = ((lx + 18.0) / 36.0).clamp(0.0, 1.0);
                let c = if dark {
                    Rgba::new(
                        (0x52 as f32 + (0x67 - 0x52) as f32 * t).round() as u8,
                        (0xA6 as f32 + (0xD2 - 0xA6) as f32 * t).round() as u8,
                        (0xFF as f32 + (0xFA - 0xFF) as f32 * t).round() as u8,
                        255,
                    )
                } else {
                    Rgba::new(
                        (0x46 as f32 + (0x6C - 0x46) as f32 * t).round() as u8,
                        (0x9C as f32 + (0xC9 - 0x9C) as f32 * t).round() as u8,
                        (0xFA as f32 + (0xF5 - 0xFA) as f32 * t).round() as u8,
                        255,
                    )
                };
                surface.blend_pixel(px, py, c, cov * (if dark { 0.85 } else { 0.78 }) * mask);
            }
        }
    }

    // 两侧漂浮的小装饰角标（左下蓝色 L，右上暖珊瑚色 ┐）
    let draw_accent_bracket =
        |surface: &mut Surface<'_>, bcx: f32, bcy: f32, ang_deg: f32, color: Rgba, alpha: f32| {
            let (sin_b, cos_b) = ang_deg.to_radians().sin_cos();
            let pad = 20.0 * s;
            let x0 = (bcx - pad).floor().max(card.x as f32) as i32;
            let y0 = (bcy - pad).floor().max(card.y as f32) as i32;
            let x1 = (bcx + pad).ceil().min(card.right() as f32) as i32;
            let y1 = (bcy + pad).ceil().min(card.bottom() as f32) as i32;
            for py in y0..y1 {
                let fy = py as f32 + 0.5;
                for px in x0..x1 {
                    let fx = px as f32 + 0.5;
                    let mask = card_cov(fx, fy);
                    if mask <= 0.0 {
                        continue;
                    }
                    let dx = fx - bcx;
                    let dy = fy - bcy;
                    let lx = (dx * cos_b + dy * sin_b) / s;
                    let ly = (-dx * sin_b + dy * cos_b) / s;
                    let d_clean = if lx <= -4.5 && ly >= 5.5 {
                        ((lx + 4.5).hypot(ly - 5.5) - 2.5).abs()
                    } else {
                        sd_seg(lx, ly, -7.0, -7.0, -7.0, 5.5)
                            .min(sd_seg(lx, ly, -4.5, 8.0, 7.0, 8.0))
                    };
                    let cov = (0.5 - (d_clean * s - 1.55 * s)).clamp(0.0, 1.0);
                    if cov > 0.0 {
                        surface.blend_pixel(px, py, color, cov * alpha * mask);
                    }
                }
            }
        };
    draw_accent_bracket(
        surface,
        card.right() as f32 - 154.0 * s,
        card.y as f32 + 150.0 * s,
        -12.0,
        if dark {
            Rgba::new(0x5B, 0x9B, 0xE8, 0xFF)
        } else {
            Rgba::new(0x69, 0xA2, 0xEA, 0xFF)
        },
        if dark { 0.65 } else { 0.72 },
    );
    draw_accent_bracket(
        surface,
        card.right() as f32 - 44.0 * s,
        card.y as f32 + 44.0 * s,
        166.0,
        if dark {
            Rgba::new(0xE8, 0x8F, 0x6A, 0xFF)
        } else {
            Rgba::new(0xF1, 0x9A, 0x76, 0xFF)
        },
        if dark { 0.65 } else { 0.74 },
    );
}

fn render_about_tab(ctx: &mut PageCtx<'_, '_>, view: &TabView<'_>, cy: i32) -> i32 {
    let pt = ctx.pt;
    let s = ctx.scale();
    let pal = theme::palette();
    let card_x = ctx.content_x + (4.0 * s).round() as i32;
    let card_w = (ctx.content_w - (8.0 * s).round() as i32).max(1);
    let inner_x = card_x + (28.0 * s).round() as i32;
    let inner_w = (card_w - (56.0 * s).round() as i32).max(1);

    let update_label = if view.update_installing {
        "正在更新..."
    } else if view.update_checking {
        "正在检查..."
    } else if view.update_available.is_some() {
        "立即更新"
    } else {
        "检查更新"
    };
    let update_disabled = view.update_checking || view.update_installing;

    let icon_sz = (15.0 * s).round() as i32;
    let btn_icon_gap = (7.0 * s).round() as i32;
    let btn_pad_x = (18.0 * s).round() as i32;
    let btn_gap = (12.0 * s).round() as i32;
    let calc_btn_w = |label: &str, min_dp: f32| -> i32 {
        let tw = measure_text_width(label, TextStyle::UiSemibold, s).ceil() as i32;
        (tw + icon_sz + btn_icon_gap + btn_pad_x * 2).max((min_dp * s).round() as i32)
    };
    let w_update = calc_btn_w(update_label, 114.0);
    let w_issue = calc_btn_w("反馈问题", 108.0);
    let w_repo = calc_btn_w("开源仓库", 108.0);
    let total_btns_w = w_update + w_issue + w_repo + btn_gap * 2;
    let compact_buttons = total_btns_w > inner_w;
    let compact_footer = inner_w < (410.0 * s).round() as i32;
    let has_update_tip = view.update_available.is_some();
    let show_progress = view.update_installing && view.download_progress.is_some();

    let mut cur_y = cy + (58.0 * s).round() as i32;
    let logo_box_y = cur_y;
    cur_y += (84.0 * s).round() as i32;
    let title_y = cur_y + (20.0 * s).round() as i32;
    cur_y = title_y + (44.0 * s).round() as i32;
    let badge_y = cur_y + (12.0 * s).round() as i32;
    let badge_h = (26.0 * s).round() as i32;
    cur_y = badge_y + badge_h;
    let slogan_y = cur_y + (16.0 * s).round() as i32;
    cur_y = slogan_y + (24.0 * s).round() as i32;
    let update_tip_y = cur_y + (4.0 * s).round() as i32;
    if has_update_tip {
        cur_y = update_tip_y + (20.0 * s).round() as i32;
    }
    let button_y = cur_y + (26.0 * s).round() as i32;
    let button_h = (38.0 * s).round() as i32;
    cur_y = if compact_buttons {
        button_y + button_h * 2 + (10.0 * s).round() as i32
    } else {
        button_y + button_h
    };
    let status_row_y = cur_y + (18.0 * s).round() as i32;
    let status_row_h = (28.0 * s).round() as i32;
    cur_y = status_row_y + status_row_h;
    let progress_y = cur_y + (8.0 * s).round() as i32;
    if show_progress {
        cur_y = progress_y + (6.0 * s).round() as i32;
    }
    let divider_y = cur_y + (40.0 * s).round() as i32;
    let config_row_y = divider_y + (14.0 * s).round() as i32;
    let footer_line_h = (26.0 * s).round() as i32;
    let config_row_h = if compact_footer {
        footer_line_h * 2 + (2.0 * s).round() as i32
    } else {
        footer_line_h
    };
    let footer_y = config_row_y + config_row_h + (4.0 * s).round() as i32;
    let footer_h = if compact_footer {
        footer_line_h * 2 + (2.0 * s).round() as i32
    } else {
        footer_line_h
    };
    let hero_h = (footer_y + footer_h + (18.0 * s).round() as i32) - cy;

    let card = PhysicalRect::new(card_x, cy, card_w as u32, hero_h as u32);
    draw_panel_card(ctx.surface, card, pt);
    draw_about_ambient_backdrop(ctx.surface, card, pt.card_radius, s);
    ctx.surface
        .stroke_rounded_rect(card, pt.card_radius, 1.0, pt.border);

    // 居中抬升圆角 Logo 容器
    let logo_box_sz = (84.0 * s).round() as u32;
    let logo_box_r = 20.0 * s;
    let logo_box = PhysicalRect::new(
        card_x + (card_w - logo_box_sz as i32) / 2,
        logo_box_y,
        logo_box_sz,
        logo_box_sz,
    );
    ctx.surface
        .draw_soft_shadow(logo_box, logo_box_r, (4.0 * s).round() as i32);
    ctx.surface.fill_rounded_rect(
        logo_box,
        logo_box_r,
        if pal.is_dark {
            Rgba::new(0x28, 0x2F, 0x3A, 0xFF)
        } else {
            WHITE
        },
    );
    ctx.surface.stroke_rounded_rect(
        logo_box,
        logo_box_r,
        1.0,
        if pal.is_dark {
            Rgba::new(0x3B, 0x45, 0x56, 0xFF)
        } else {
            Rgba::new(0xE8, 0xED, 0xF5, 0xFF)
        },
    );
    let app_icon_size = (56.0 * s).round().max(1.0) as u32;
    draw_app_icon(
        ctx.surface,
        PhysicalRect::new(
            logo_box.x + (logo_box.width as i32 - app_icon_size as i32) / 2,
            logo_box.y + (logo_box.height as i32 - app_icon_size as i32) / 2,
            app_icon_size,
            app_icon_size,
        ),
    );

    // 粗体大标题
    ctx.texts.push(TextRun {
        x: card_x,
        y: title_y,
        width: card_w,
        height: (44.0 * s).round() as i32,
        text: "RustPin".into(),
        style: TextStyle::UiHero,
        align: TextAlign::Center,
        color: pal.text,
    });

    // 版本号与平台标签胶囊
    let ver = format!("v{CURRENT_VERSION}");
    let ver_w = (measure_text_width(&ver, TextStyle::MonoSemibold, s).ceil() as i32
        + (22.0 * s).round() as i32)
        .max((66.0 * s).round() as i32);
    let tag_tw = measure_text_width("Win64 · 单文件", TextStyle::UiCaption, s).ceil() as i32;
    let tag_w = tag_tw + (22.0 * s).round() as i32;
    let badge_gap = (8.0 * s).round() as i32;
    let badges_x = card_x + (card_w - (ver_w + badge_gap + tag_w)) / 2;
    let ver_rc = PhysicalRect::new(badges_x, badge_y, ver_w as u32, badge_h as u32);
    let tag_rc = PhysicalRect::new(
        badges_x + ver_w + badge_gap,
        badge_y,
        tag_w as u32,
        badge_h as u32,
    );
    ctx.surface
        .fill_rounded_rect(ver_rc, badge_h as f32 * 0.5, pal.hover);
    ctx.surface
        .stroke_rounded_rect(ver_rc, badge_h as f32 * 0.5, 1.0, pal.border);
    ctx.texts.push(TextRun {
        x: ver_rc.x,
        y: ver_rc.y,
        width: ver_rc.width as i32,
        height: ver_rc.height as i32,
        text: ver,
        style: TextStyle::MonoSemibold,
        align: TextAlign::Center,
        color: pal.text_muted,
    });
    ctx.surface
        .fill_rounded_rect(tag_rc, badge_h as f32 * 0.5, pal.active);
    ctx.texts.push(TextRun {
        x: tag_rc.x,
        y: tag_rc.y,
        width: tag_rc.width as i32,
        height: tag_rc.height as i32,
        text: "Win64 · 单文件".into(),
        style: TextStyle::UiCaption,
        align: TextAlign::Center,
        color: pal.accent_text,
    });

    // 标语与新版本提示
    ctx.texts.push(TextRun {
        x: inner_x,
        y: slogan_y,
        width: inner_w,
        height: (24.0 * s).round() as i32,
        text: "轻巧、顺手，专注每一次屏幕表达".into(),
        style: TextStyle::UiBody,
        align: TextAlign::Center,
        color: pal.text_hint,
    });
    if let Some(latest) = view.update_available {
        ctx.texts.push(TextRun {
            x: inner_x,
            y: update_tip_y,
            width: inner_w,
            height: (20.0 * s).round() as i32,
            text: format!("新版本 {latest} 已可用"),
            style: TextStyle::UiCaption,
            align: TextAlign::Center,
            color: pal.success_text,
        });
    }

    // 三个紧凑居中图标按钮
    let actions = [
        (
            update_label,
            w_update,
            ButtonVariant::Primary,
            update_disabled,
            ControlId::CheckUpdate,
        ),
        (
            "反馈问题",
            w_issue,
            ButtonVariant::Secondary,
            false,
            ControlId::OpenIssue,
        ),
        (
            "开源仓库",
            w_repo,
            ButtonVariant::Secondary,
            false,
            ControlId::OpenRepository,
        ),
    ];
    let mut bx = card_x + (card_w - total_btns_w) / 2;
    for (index, (label, bw, variant, disabled, id)) in actions.into_iter().enumerate() {
        let rect = if compact_buttons {
            let sec_gap = (10.0 * s).round() as i32;
            let secondary_w = ((inner_w - sec_gap) / 2).max(1);
            if index == 0 {
                PhysicalRect::new(inner_x, button_y, inner_w as u32, button_h as u32)
            } else {
                PhysicalRect::new(
                    inner_x + (index - 1) as i32 * (secondary_w + sec_gap),
                    button_y + button_h + sec_gap,
                    secondary_w as u32,
                    button_h as u32,
                )
            }
        } else {
            let r = PhysicalRect::new(bx, button_y, bw as u32, button_h as u32);
            bx += bw + btn_gap;
            r
        };
        let hovered = ctx.hovered == Some(id);
        draw_modern_button(
            ctx.surface,
            rect,
            label,
            ButtonStyle {
                variant,
                hovered,
                disabled,
            },
            pt,
            ctx.texts,
        );
        // 统一将图标与文字作为一个整体在按钮内居中排布
        let icon_cx = if let Some(label_run) = ctx.texts.last_mut() {
            let text_w = measure_text_width(label, label_run.style, s).ceil() as i32;
            let group_w = icon_sz + btn_icon_gap + text_w;
            let group_x = rect.x + (rect.width as i32 - group_w) / 2;
            label_run.x = group_x + icon_sz + btn_icon_gap;
            label_run.width = text_w;
            label_run.align = TextAlign::Left;
            group_x as f32 + icon_sz as f32 * 0.5
        } else {
            rect.x as f32 + 16.0 * s
        };
        let icon_cy = rect.y as f32 + rect.height as f32 * 0.5;
        let icon_color = match (id, disabled, hovered) {
            (ControlId::CheckUpdate, true, _) => pal.text_hint,
            (ControlId::CheckUpdate, false, _) => WHITE,
            (_, _, true) => pt.accent,
            _ => pal.text,
        };
        match id {
            ControlId::CheckUpdate => {
                draw_refresh_icon(ctx.surface, icon_cx, icon_cy, icon_sz as f32, icon_color);
            }
            ControlId::OpenIssue => {
                draw_chat_icon(ctx.surface, icon_cx, icon_cy, icon_sz as f32, icon_color);
            }
            ControlId::OpenRepository => {
                draw_github_icon(ctx.surface, icon_cx, icon_cy, icon_sz as f32, icon_color);
            }
            _ => {}
        }
        if !disabled {
            ctx.hits.push(HitItem { id, rect });
        }
    }

    // 居中内联状态行：状态圆点 + 状态文本 + 无边框频率下拉 + 无边框更新源下拉
    let (status_text, status_color, dot_color) = if let Some((ok, msg, _)) = view.update_status {
        let col = if *ok { pal.success_text } else { DANGER };
        (msg.as_str(), col, col)
    } else if view.update_installing {
        ("正在下载并校验更新", pal.text_hint, pt.accent)
    } else if view.update_checking {
        ("正在检查更新", pal.text_hint, pt.accent)
    } else {
        ("尚未检查更新", pal.text_hint, pal.text_disabled)
    };
    let interval_label = UPDATE_INTERVAL_OPTIONS
        .iter()
        .find(|(key, _)| *key == view.config.update_check_interval)
        .map(|(_, label)| *label)
        .unwrap_or("每天");
    let source_label = UPDATE_SOURCE_OPTIONS
        .iter()
        .find(|(key, _)| *key == view.config.update_source)
        .map(|(_, label)| *label)
        .unwrap_or(UPDATE_SOURCE_OPTIONS[0].1);

    let dot_d = (6.0 * s).round().max(4.0);
    let dot_gap = (6.0 * s).round() as i32;
    let item_gap = (12.0 * s).round() as i32;
    let chev_space = (14.0 * s).round() as i32;
    let pill_pad_x = (8.0 * s).round() as i32;
    let status_tw = (measure_text_width(status_text, TextStyle::UiCaption, s).ceil() as i32)
        .min((inner_w / 2).max((120.0 * s).round() as i32));
    let interval_tw = measure_text_width(interval_label, TextStyle::UiCaption, s).ceil() as i32;
    let source_tw = measure_text_width(source_label, TextStyle::UiCaption, s).ceil() as i32;
    let interval_w = interval_tw + chev_space + pill_pad_x * 2;
    let source_w = source_tw + chev_space + pill_pad_x * 2;
    let total_status_w = dot_d as i32
        + dot_gap
        + status_tw
        + item_gap
        + interval_w
        + (4.0 * s).round() as i32
        + source_w;
    let sx0 = card_x + (card_w - total_status_w.min(inner_w)) / 2;

    let status_cy = status_row_y as f32 + status_row_h as f32 * 0.5;
    ctx.surface
        .fill_circle(sx0 as f32 + dot_d * 0.5, status_cy, dot_d * 0.5, dot_color);
    let text_x = sx0 + dot_d as i32 + dot_gap;
    ctx.texts.push(TextRun {
        x: text_x,
        y: status_row_y,
        width: status_tw,
        height: status_row_h,
        text: status_text.into(),
        style: TextStyle::UiCaption,
        align: TextAlign::LeftEllipsis,
        color: status_color,
    });

    let draw_inline_dropdown = |ctx: &mut PageCtx<'_, '_>,
                                dx: i32,
                                dw: i32,
                                tw: i32,
                                label: &str,
                                id: DropdownId,
                                disabled: bool| {
        let rc = PhysicalRect::new(dx, status_row_y, dw as u32, status_row_h as u32);
        let ctrl_id = ControlId::Dropdown(id);
        let hovered = !disabled && ctx.hovered == Some(ctrl_id);
        if hovered {
            ctx.surface.fill_rounded_rect(rc, 6.0 * s, pal.hover);
        }
        ctx.texts.push(TextRun {
            x: rc.x + pill_pad_x,
            y: rc.y,
            width: tw,
            height: rc.height as i32,
            text: label.into(),
            style: TextStyle::UiCaption,
            align: TextAlign::Left,
            color: if disabled {
                pal.text_disabled
            } else if hovered {
                pal.accent_text
            } else {
                pal.text_muted
            },
        });
        let chev_cx = (rc.x + pill_pad_x + tw) as f32 + (8.0 * s);
        let chev_cy = rc.y as f32 + rc.height as f32 * 0.5;
        draw_chevron(ctx.surface, chev_cx, chev_cy, s * 0.72, false);
        if !disabled {
            ctx.hits.push(HitItem {
                id: ctrl_id,
                rect: rc,
            });
        }
    };

    let interval_x = text_x + status_tw + item_gap;
    draw_inline_dropdown(
        ctx,
        interval_x,
        interval_w,
        interval_tw,
        interval_label,
        DropdownId::UpdateInterval,
        false,
    );
    let source_x = interval_x + interval_w + (4.0 * s).round() as i32;
    draw_inline_dropdown(
        ctx,
        source_x,
        source_w,
        source_tw,
        source_label,
        DropdownId::UpdateSource,
        update_disabled,
    );

    if show_progress {
        if let Some(progress) = view.download_progress {
            let bar_w = ((280.0 * s).round() as i32).min(inner_w).max(60);
            let bar_x = card_x + (card_w - bar_w) / 2;
            let bar_h = (3.0 * s).round().max(2.0) as u32;
            ctx.surface.fill_rounded_rect(
                PhysicalRect::new(bar_x, progress_y, bar_w as u32, bar_h),
                bar_h as f32 * 0.5,
                pal.divider,
            );
            if let Some(total) = progress.total {
                let filled = (bar_w as u64 * progress.received.min(total) / total.max(1)) as u32;
                if filled > 0 {
                    ctx.surface.fill_rounded_rect(
                        PhysicalRect::new(bar_x, progress_y, filled, bar_h),
                        bar_h as f32 * 0.5,
                        pt.accent,
                    );
                }
            } else {
                let moving_w = (bar_w / 4).max(18) as u32;
                let travel = (bar_w as u32 - moving_w).max(1) as u64;
                let phase = progress.received / (64 * 1024) % (travel * 2);
                let x = bar_x + phase.min(travel).min(travel * 2 - phase) as i32;
                ctx.surface.fill_rounded_rect(
                    PhysicalRect::new(x, progress_y, moving_w, bar_h),
                    bar_h as f32 * 0.5,
                    pt.accent,
                );
            }
        }
    }

    // 底部分隔线与两行 Element Plus 风格文字按钮页脚（无边框，悬停浅底高亮 + 提示气泡）
    ctx.surface
        .fill_rect(inner_x, divider_y, inner_w, 1, pal.divider);

    let line_h = footer_line_h;
    let btn_px = (6.0 * s).round() as i32;
    let sep_tw = measure_text_width("·", TextStyle::UiCaption, s).ceil() as i32;
    let sep_pad = (3.0 * s).round() as i32;
    let draw_plain_text_btn = |ctx: &mut PageCtx<'_, '_>,
                               x: i32,
                               y: i32,
                               label: &str,
                               id: ControlId,
                               base_col: Rgba|
     -> i32 {
        let tw = measure_text_width(label, TextStyle::UiCaption, s).ceil() as i32;
        let rc = PhysicalRect::new(x, y, (tw + btn_px * 2) as u32, line_h as u32);
        let hovered = ctx.hovered == Some(id);
        if hovered {
            ctx.surface.fill_rounded_rect(rc, 5.0 * s, pal.hover);
        }
        ctx.texts.push(TextRun {
            x: rc.x + btn_px,
            y: rc.y,
            width: tw,
            height: line_h,
            text: label.into(),
            style: TextStyle::UiCaption,
            align: TextAlign::Left,
            color: if hovered { pal.accent_text } else { base_col },
        });
        ctx.hits.push(HitItem { id, rect: rc });
        rc.width as i32
    };

    // 第一行：导入配置 · 导出配置 · 配置路径（点击修改）: <path> 📁
    let mut cx1 = inner_x - btn_px;
    cx1 += draw_plain_text_btn(
        ctx,
        cx1,
        config_row_y,
        "导入配置",
        ControlId::ImportConfig,
        pal.text_muted,
    );
    ctx.texts.push(TextRun {
        x: cx1 + sep_pad,
        y: config_row_y,
        width: sep_tw,
        height: line_h,
        text: "·".into(),
        style: TextStyle::UiCaption,
        align: TextAlign::Center,
        color: pal.text_disabled,
    });
    cx1 += sep_pad + sep_tw + sep_pad;
    cx1 += draw_plain_text_btn(
        ctx,
        cx1,
        config_row_y,
        "导出配置",
        ControlId::ExportConfig,
        pal.text_muted,
    );

    let short_dir = format_short_data_dir();
    let dir_label = format!("配置路径（点击修改）: {short_dir}");
    let folder_sz = (14.0 * s).round() as i32;
    let folder_gap = (5.0 * s).round() as i32;
    let dir_y = if compact_footer {
        config_row_y + line_h + (2.0 * s).round() as i32
    } else {
        ctx.texts.push(TextRun {
            x: cx1 + sep_pad,
            y: config_row_y,
            width: sep_tw,
            height: line_h,
            text: "·".into(),
            style: TextStyle::UiCaption,
            align: TextAlign::Center,
            color: pal.text_disabled,
        });
        cx1 += sep_pad + sep_tw + sep_pad;
        config_row_y
    };
    let dir_x = if compact_footer {
        inner_x - btn_px
    } else {
        cx1
    };
    let max_dir_w = (inner_x + inner_w + btn_px - dir_x).max(80);
    let raw_dir_tw = measure_text_width(&dir_label, TextStyle::UiCaption, s).ceil() as i32;
    let dir_tw = raw_dir_tw.min((max_dir_w - btn_px * 2 - folder_gap - folder_sz).max(40));
    let dir_rc = PhysicalRect::new(
        dir_x,
        dir_y,
        (dir_tw + btn_px * 2 + folder_gap + folder_sz) as u32,
        line_h as u32,
    );
    let dir_hovered = ctx.hovered == Some(ControlId::BrowseDataDir);
    if dir_hovered {
        ctx.surface.fill_rounded_rect(dir_rc, 5.0 * s, pal.hover);
    }
    let dir_color = if dir_hovered {
        pal.accent_text
    } else {
        pal.text_muted
    };
    ctx.texts.push(TextRun {
        x: dir_rc.x + btn_px,
        y: dir_rc.y,
        width: dir_tw,
        height: line_h,
        text: dir_label,
        style: TextStyle::UiCaption,
        align: TextAlign::LeftEllipsis,
        color: dir_color,
    });
    draw_folder_icon(
        ctx.surface,
        (dir_rc.x + btn_px + dir_tw + folder_gap) as f32 + folder_sz as f32 * 0.5,
        dir_rc.y as f32 + line_h as f32 * 0.5,
        s * 0.62,
        dir_color,
    );
    ctx.hits.push(HitItem {
        id: ControlId::BrowseDataDir,
        rect: dir_rc,
    });

    // 第二行：© RustPin 开源项目 · 导出日志 · 更新日志                              用户交流 ↗
    let mut lx = inner_x;
    let copyright_text = "© RustPin 开源项目";
    let copyright_w = measure_text_width(copyright_text, TextStyle::UiCaption, s).ceil() as i32;
    ctx.texts.push(TextRun {
        x: lx,
        y: footer_y,
        width: copyright_w,
        height: line_h,
        text: copyright_text.into(),
        style: TextStyle::UiCaption,
        align: TextAlign::Left,
        color: pal.text_hint,
    });
    lx += copyright_w + (2.0 * s).round() as i32;

    for (label, id) in [
        ("导出日志", ControlId::ExportLog),
        ("更新日志", ControlId::OpenReleases),
    ] {
        ctx.texts.push(TextRun {
            x: lx + sep_pad,
            y: footer_y,
            width: sep_tw,
            height: line_h,
            text: "·".into(),
            style: TextStyle::UiCaption,
            align: TextAlign::Center,
            color: pal.text_disabled,
        });
        lx += sep_pad + sep_tw + sep_pad;
        lx += draw_plain_text_btn(ctx, lx, footer_y, label, id, pal.text_hint);
    }

    // 右侧「用户交流」外链
    let comm_label = "用户交流";
    let comm_tw = measure_text_width(comm_label, TextStyle::UiCaption, s).ceil() as i32;
    let ext_icon_sz = (12.0 * s).round() as i32;
    let ext_gap = (4.0 * s).round() as i32;
    let comm_w = comm_tw + ext_gap + ext_icon_sz + btn_px * 2;
    let comm_y = if compact_footer {
        footer_y + line_h + (2.0 * s).round() as i32
    } else {
        footer_y
    };
    let comm_x = if compact_footer {
        inner_x - btn_px
    } else {
        inner_x + inner_w + btn_px - comm_w
    };
    let comm_rect = PhysicalRect::new(comm_x, comm_y, comm_w as u32, line_h as u32);
    let comm_hovered = ctx.hovered == Some(ControlId::OpenCommunity);
    if comm_hovered {
        ctx.surface.fill_rounded_rect(comm_rect, 5.0 * s, pal.hover);
    }
    let comm_color = if comm_hovered {
        pal.accent_text
    } else {
        pal.text_hint
    };
    ctx.texts.push(TextRun {
        x: comm_rect.x + btn_px,
        y: comm_rect.y,
        width: comm_tw,
        height: line_h,
        text: comm_label.into(),
        style: TextStyle::UiCaption,
        align: TextAlign::Left,
        color: comm_color,
    });
    draw_external_link_icon(
        ctx.surface,
        (comm_rect.x + btn_px + comm_tw + ext_gap) as f32 + ext_icon_sz as f32 * 0.5,
        comm_rect.y as f32 + line_h as f32 * 0.5,
        ext_icon_sz as f32,
        comm_color,
    );
    ctx.hits.push(HitItem {
        id: ControlId::OpenCommunity,
        rect: comm_rect,
    });

    card.bottom() + (20.0 * s).round() as i32
}
