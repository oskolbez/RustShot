use crate::annotations::{Tool, draw_text, measure_text_width};
use crate::canvas::Canvas;
use crate::hotkeys::HotkeyAction;
use ab_glyph::FontArc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RectI {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl RectI {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }
    pub fn right(&self) -> i32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }
    pub fn contains(&self, px: i32, py: i32) -> bool {
        px >= self.x && px < self.right() && py >= self.y && py < self.bottom()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolButton {
    Pen,
    Line,
    Arrow,
    Rect,
    Marker,
    Text,
    Color,
    Undo,
    Redo,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionButton {
    Search,
    Qr,
    Settings,
    Print,
    Copy,
    Save,
    Close,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchEngine {
    Yandex,
    GoogleLens,
    Bing,
    SauceNao,
    TraceMoe,
    Iqdb,
}

impl SearchEngine {
    pub const ALL: [SearchEngine; 6] = [
        SearchEngine::Yandex,
        SearchEngine::GoogleLens,
        SearchEngine::Bing,
        SearchEngine::SauceNao,
        SearchEngine::TraceMoe,
        SearchEngine::Iqdb,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SearchEngine::Yandex => "Яндекс.Картинки",
            SearchEngine::GoogleLens => "Google Lens",
            SearchEngine::Bing => "Bing Visual Search",
            SearchEngine::SauceNao => "SauceNAO (арт / манга)",
            SearchEngine::TraceMoe => "trace.moe (аниме)",
            SearchEngine::Iqdb => "IQDB (аниме / арт)",
        }
    }
}

pub const TOOL_BUTTONS: [ToolButton; 9] = [
    ToolButton::Pen,
    ToolButton::Line,
    ToolButton::Arrow,
    ToolButton::Rect,
    ToolButton::Marker,
    ToolButton::Text,
    ToolButton::Color,
    ToolButton::Undo,
    ToolButton::Redo,
];

pub const ACTION_BUTTONS: [ActionButton; 7] = [
    ActionButton::Search,
    ActionButton::Qr,
    ActionButton::Settings,
    ActionButton::Print,
    ActionButton::Copy,
    ActionButton::Save,
    ActionButton::Close,
];

pub const PALETTE_COLORS: [[u8; 4]; 12] = [
    [232, 33, 39, 255],   // Red
    [255, 136, 0, 255],   // Orange
    [255, 220, 0, 255],   // Yellow
    [46, 204, 64, 255],   // Green
    [0, 196, 204, 255],   // Cyan
    [30, 136, 229, 255],  // Blue
    [156, 39, 176, 255],  // Purple
    [233, 30, 99, 255],   // Pink
    [255, 255, 255, 255], // White
    [176, 176, 176, 255], // Light gray
    [72, 72, 72, 255],    // Dark gray
    [18, 18, 18, 255],    // Black
];

pub const BTN_SIZE: i32 = 32;
pub const BTN_GAP: i32 = 2;
pub const BAR_PAD: i32 = 4;
pub const BAR_MARGIN: i32 = 6;

#[derive(Debug, Clone)]
pub struct ToolbarLayout {
    /// Monitor rectangle (in capture coordinates) everything is clamped into.
    /// On multi-monitor setups this is the physical monitor containing the
    /// selection, not the whole virtual-screen bounding box (which includes
    /// dead zones between differently-sized displays).
    pub bounds: RectI,
    pub vertical_bar: RectI,
    pub tool_rects: [(ToolButton, RectI); 9],
    pub horizontal_bar: RectI,
    pub action_rects: [(ActionButton, RectI); 7],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolbarHit {
    Tool(ToolButton),
    Action(ActionButton),
    PaletteColor(usize),
    PaletteCustom,
    SearchItem(SearchEngine),
    HotkeyRow(usize),
    HotkeyClearRow(usize),
    HotkeyDefault,
}

/// One editable row in the hotkey settings popup.
pub struct SettingsRow {
    pub action: HotkeyAction,
    pub label: &'static str,
    pub value: String,
}

/// Everything `render_toolbars` needs, bundled to keep the call site readable.
pub struct ToolbarView<'a> {
    pub active_tool: Tool,
    pub current_color: [u8; 4],
    pub can_undo: bool,
    pub can_redo: bool,
    pub hovered: Option<ToolbarHit>,
    pub show_palette: bool,
    pub show_search: bool,
    pub show_settings: bool,
    pub hotkey_capture: Option<HotkeyAction>,
    pub hotkey_error: Option<&'a str>,
    pub settings_rows: &'a [SettingsRow],
    pub font: Option<&'a FontArc>,
}

impl ToolbarLayout {
    pub fn compute(sel: RectI, bounds: RectI) -> Self {
        let v_w = BTN_SIZE + BAR_PAD * 2;
        let v_h = (TOOL_BUTTONS.len() as i32) * BTN_SIZE
            + ((TOOL_BUTTONS.len() as i32) - 1) * BTN_GAP
            + BAR_PAD * 2;

        let h_w = (ACTION_BUTTONS.len() as i32) * BTN_SIZE
            + ((ACTION_BUTTONS.len() as i32) - 1) * BTN_GAP
            + BAR_PAD * 2;
        let h_h = BTN_SIZE + BAR_PAD * 2;

        let min_x = bounds.x + 4;
        let min_y = bounds.y + 4;
        let max_x = bounds.right() - 4;
        let max_y = bounds.bottom() - 4;

        let mut vx = sel.right() + BAR_MARGIN;
        if vx + v_w > max_x {
            vx = (sel.right() - v_w - BAR_MARGIN).max(min_x);
        }
        let mut vy = sel.bottom() - v_h;
        if vy < min_y {
            vy = sel.y.max(min_y);
        }
        if vy + v_h > max_y {
            vy = (max_y - v_h).max(min_y);
        }
        vx = vx.clamp(min_x, (max_x - v_w).max(min_x));
        vy = vy.clamp(min_y, (max_y - v_h).max(min_y));
        let vertical_bar = RectI::new(vx, vy, v_w, v_h);

        let mut hx = sel.right() - h_w;
        if hx < min_x {
            hx = sel.x.max(min_x);
        }
        if hx + h_w > max_x {
            hx = (max_x - h_w).max(min_x);
        }
        let mut hy = sel.bottom() + BAR_MARGIN;
        if hy + h_h > max_y {
            hy = (sel.bottom() - h_h - BAR_MARGIN).max(min_y);
        }
        hx = hx.clamp(min_x, (max_x - h_w).max(min_x));
        hy = hy.clamp(min_y, (max_y - h_h).max(min_y));
        let horizontal_bar = RectI::new(hx, hy, h_w, h_h);

        let mut tool_rects = [(ToolButton::Pen, RectI::new(0, 0, 0, 0)); 9];
        for (i, &tb) in TOOL_BUTTONS.iter().enumerate() {
            let rx = vertical_bar.x + BAR_PAD;
            let ry = vertical_bar.y + BAR_PAD + (i as i32) * (BTN_SIZE + BTN_GAP);
            tool_rects[i] = (tb, RectI::new(rx, ry, BTN_SIZE, BTN_SIZE));
        }

        let mut action_rects = [(ActionButton::Search, RectI::new(0, 0, 0, 0)); 7];
        for (i, &ab) in ACTION_BUTTONS.iter().enumerate() {
            let rx = horizontal_bar.x + BAR_PAD + (i as i32) * (BTN_SIZE + BTN_GAP);
            let ry = horizontal_bar.y + BAR_PAD;
            action_rects[i] = (ab, RectI::new(rx, ry, BTN_SIZE, BTN_SIZE));
        }

        Self {
            bounds,
            vertical_bar,
            tool_rects,
            horizontal_bar,
            action_rects,
        }
    }

    pub fn color_popup_rect(&self) -> RectI {
        let cols = 4;
        let rows = 3;
        let swatch = 24;
        let gap = 5;
        let pad = 8;
        let w = cols * swatch + (cols - 1) * gap + pad * 2;
        let h = rows * swatch + (rows - 1) * gap + pad * 2 + 28;
        let b = self.bounds;

        let color_btn = self
            .tool_rects
            .iter()
            .find(|(btn, _)| *btn == ToolButton::Color)
            .map(|(_, r)| *r)
            .unwrap_or(self.vertical_bar);

        let mut x = self.vertical_bar.x - w - 6;
        if x < b.x + 4 {
            x = (self.vertical_bar.right() + 6).min(b.right() - w - 4);
        }
        let mut y = color_btn.y;
        if y + h > b.bottom() - 4 {
            y = (b.bottom() - h - 4).max(b.y + 4);
        }
        x = x.clamp(b.x + 4, (b.right() - w - 4).max(b.x + 4));
        y = y.clamp(b.y + 4, (b.bottom() - h - 4).max(b.y + 4));
        RectI::new(x, y, w, h)
    }

    pub fn search_popup_rect(&self) -> RectI {
        let w = 186;
        let item_h = 28;
        let pad = 6;
        let h = (SearchEngine::ALL.len() as i32) * item_h + pad * 2;
        let b = self.bounds;
        let search_btn = self
            .action_rects
            .iter()
            .find(|(btn, _)| *btn == ActionButton::Search)
            .map(|(_, r)| *r)
            .unwrap_or(self.horizontal_bar);

        let mut x = search_btn.x;
        if x + w > b.right() - 4 {
            x = (b.right() - w - 4).max(b.x + 4);
        }
        let mut y = self.horizontal_bar.y - h - 6;
        if y < b.y + 4 {
            y = (self.horizontal_bar.bottom() + 6).min(b.bottom() - h - 4);
        }
        x = x.clamp(b.x + 4, (b.right() - w - 4).max(b.x + 4));
        y = y.clamp(b.y + 4, (b.bottom() - h - 4).max(b.y + 4));
        RectI::new(x, y, w, h)
    }

    pub fn settings_popup_rect(&self) -> RectI {
        let b = self.bounds;
        // Shrink to the monitor instead of keeping a 220px floor that could
        // overflow narrow displays.
        let w = 400.min((b.w - 8).max(1));
        let rows = HotkeyAction::ALL.len() as i32;
        let h = 10 + 22 + 4 + rows * 34 + 24 + 8 + 26 + 8 + 16 + 8;

        let settings_btn = self
            .action_rects
            .iter()
            .find(|(btn, _)| *btn == ActionButton::Settings)
            .map(|(_, r)| *r)
            .unwrap_or(self.horizontal_bar);

        let mut x = settings_btn.x - w / 2;
        x = x.clamp(b.x + 4, (b.right() - w - 4).max(b.x + 4));
        let mut y = self.horizontal_bar.y - h - 6;
        if y < b.y + 4 {
            y = (self.horizontal_bar.bottom() + 6).min((b.bottom() - h - 4).max(b.y + 4));
        }
        y = y.clamp(b.y + 4, (b.bottom() - h - 4).max(b.y + 4));
        RectI::new(x, y, w, h)
    }

    pub fn settings_row_rect(&self, popup: RectI, index: usize) -> RectI {
        RectI::new(
            popup.x + 8,
            popup.y + 10 + 22 + 4 + index as i32 * 34,
            popup.w - 16,
            30,
        )
    }

    /// Small "✕" clear button at the right end of a settings row.
    pub fn settings_clear_rect(&self, popup: RectI, index: usize) -> RectI {
        let row = self.settings_row_rect(popup, index);
        RectI::new(row.right() - 30, row.y + 3, 24, 24)
    }

    pub fn settings_default_button(&self, popup: RectI) -> RectI {
        RectI::new(popup.x + 10, popup.bottom() - 8 - 16 - 8 - 26, 148, 26)
    }

    pub fn hit_test(
        &self,
        px: i32,
        py: i32,
        show_palette: bool,
        show_search: bool,
        show_settings: bool,
    ) -> Option<ToolbarHit> {
        if show_settings {
            let sr = self.settings_popup_rect();
            if sr.contains(px, py) {
                for i in 0..HotkeyAction::ALL.len() {
                    if self.settings_clear_rect(sr, i).contains(px, py) {
                        return Some(ToolbarHit::HotkeyClearRow(i));
                    }
                    if self.settings_row_rect(sr, i).contains(px, py) {
                        return Some(ToolbarHit::HotkeyRow(i));
                    }
                }
                if self.settings_default_button(sr).contains(px, py) {
                    return Some(ToolbarHit::HotkeyDefault);
                }
                return None;
            }
        }

        if show_palette {
            let pr = self.color_popup_rect();
            if pr.contains(px, py) {
                let swatch = 24;
                let gap = 5;
                let pad = 8;
                for i in 0..PALETTE_COLORS.len() {
                    let col = (i % 4) as i32;
                    let row = (i / 4) as i32;
                    let sx = pr.x + pad + col * (swatch + gap);
                    let sy = pr.y + pad + row * (swatch + gap);
                    if RectI::new(sx, sy, swatch, swatch).contains(px, py) {
                        return Some(ToolbarHit::PaletteColor(i));
                    }
                }
                let custom_y = pr.y + pad + 3 * (swatch + gap) + 2;
                if RectI::new(pr.x + pad, custom_y, pr.w - pad * 2, 22).contains(px, py) {
                    return Some(ToolbarHit::PaletteCustom);
                }
                return None;
            }
        }

        if show_search {
            let sr = self.search_popup_rect();
            if sr.contains(px, py) {
                let pad = 6;
                let item_h = 28;
                for (i, &eng) in SearchEngine::ALL.iter().enumerate() {
                    let iy = sr.y + pad + (i as i32) * item_h;
                    if RectI::new(sr.x + 4, iy, sr.w - 8, item_h).contains(px, py) {
                        return Some(ToolbarHit::SearchItem(eng));
                    }
                }
                return None;
            }
        }

        for &(tb, r) in &self.tool_rects {
            if r.contains(px, py) {
                return Some(ToolbarHit::Tool(tb));
            }
        }
        for &(ab, r) in &self.action_rects {
            if r.contains(px, py) {
                return Some(ToolbarHit::Action(ab));
            }
        }
        None
    }

    pub fn contains_any(
        &self,
        px: i32,
        py: i32,
        show_palette: bool,
        show_search: bool,
        show_settings: bool,
    ) -> bool {
        if self.vertical_bar.contains(px, py) || self.horizontal_bar.contains(px, py) {
            return true;
        }
        if show_palette && self.color_popup_rect().contains(px, py) {
            return true;
        }
        if show_search && self.search_popup_rect().contains(px, py) {
            return true;
        }
        if show_settings && self.settings_popup_rect().contains(px, py) {
            return true;
        }
        false
    }
}

pub fn tooltip_for_hit(hit: ToolbarHit) -> Option<&'static str> {
    match hit {
        ToolbarHit::Tool(ToolButton::Pen) => Some("Карандаш"),
        ToolbarHit::Tool(ToolButton::Line) => Some("Линия"),
        ToolbarHit::Tool(ToolButton::Arrow) => Some("Стрелка"),
        ToolbarHit::Tool(ToolButton::Rect) => Some("Прямоугольник"),
        ToolbarHit::Tool(ToolButton::Marker) => Some("Маркер"),
        ToolbarHit::Tool(ToolButton::Text) => Some("Текст"),
        ToolbarHit::Tool(ToolButton::Color) => Some("Цвет"),
        ToolbarHit::Tool(ToolButton::Undo) => Some("Отменить (Ctrl+Z)"),
        ToolbarHit::Tool(ToolButton::Redo) => Some("Повторить (Ctrl+Y)"),
        ToolbarHit::Action(ActionButton::Search) => Some("Найти по картинке"),
        ToolbarHit::Action(ActionButton::Qr) => Some("Распознать QR (Ctrl+Q)"),
        ToolbarHit::Action(ActionButton::Settings) => Some("Горячие клавиши"),
        ToolbarHit::Action(ActionButton::Print) => Some("Печать (Ctrl+P)"),
        ToolbarHit::Action(ActionButton::Copy) => Some("Копировать (Ctrl+C)"),
        ToolbarHit::Action(ActionButton::Save) => Some("Сохранить (Ctrl+S)"),
        ToolbarHit::Action(ActionButton::Close) => Some("Закрыть (Esc)"),
        ToolbarHit::HotkeyClearRow(_) => Some("Отключить сочетание"),
        _ => None,
    }
}

pub fn render_toolbars(canvas: &mut Canvas<'_>, layout: &ToolbarLayout, view: &ToolbarView<'_>) {
    let hovered = view.hovered;

    draw_panel_bg(canvas, layout.vertical_bar);
    draw_panel_bg(canvas, layout.horizontal_bar);

    for &(tb, rect) in &layout.tool_rects {
        let is_active = matches!(
            (tb, view.active_tool),
            (ToolButton::Pen, Tool::Pen)
                | (ToolButton::Line, Tool::Line)
                | (ToolButton::Arrow, Tool::Arrow)
                | (ToolButton::Rect, Tool::Rect)
                | (ToolButton::Marker, Tool::Marker)
                | (ToolButton::Text, Tool::Text)
        ) || (tb == ToolButton::Color && view.show_palette);
        let is_hover = hovered == Some(ToolbarHit::Tool(tb));
        draw_button_bg(canvas, rect, is_active, is_hover);
        let enabled = match tb {
            ToolButton::Undo => view.can_undo,
            ToolButton::Redo => view.can_redo,
            _ => true,
        };
        let icon_color = if enabled {
            [242, 244, 248, 255]
        } else {
            [115, 120, 130, 255]
        };
        draw_tool_icon(canvas, tb, rect, icon_color, view.current_color, view.font);
    }

    for &(ab, rect) in &layout.action_rects {
        let is_active = match ab {
            ActionButton::Search => view.show_search,
            ActionButton::Settings => view.show_settings,
            _ => false,
        };
        let is_hover = hovered == Some(ToolbarHit::Action(ab));
        draw_button_bg(canvas, rect, is_active, is_hover);
        let icon_color = if ab == ActionButton::Close && is_hover {
            [255, 110, 110, 255]
        } else {
            [242, 244, 248, 255]
        };
        draw_action_icon(canvas, ab, rect, icon_color);
    }

    if view.show_palette {
        let pr = layout.color_popup_rect();
        draw_panel_bg(canvas, pr);
        let swatch = 24;
        let gap = 5;
        let pad = 8;
        for (i, &c) in PALETTE_COLORS.iter().enumerate() {
            let col = (i % 4) as i32;
            let row = (i / 4) as i32;
            let sr = RectI::new(
                pr.x + pad + col * (swatch + gap),
                pr.y + pad + row * (swatch + gap),
                swatch,
                swatch,
            );
            fill_rounded_rect(canvas, sr, 4.0, c);
            let border = if hovered == Some(ToolbarHit::PaletteColor(i)) || c == view.current_color {
                [255, 255, 255, 255]
            } else {
                [255, 255, 255, 60]
            };
            stroke_rounded_rect(
                canvas,
                sr,
                4.0,
                border,
                if c == view.current_color { 2.0 } else { 1.0 },
            );
        }
        let custom_rect = RectI::new(
            pr.x + pad,
            pr.y + pad + 3 * (swatch + gap) + 2,
            pr.w - pad * 2,
            22,
        );
        let custom_bg = if hovered == Some(ToolbarHit::PaletteCustom) {
            [70, 76, 92, 255]
        } else {
            [48, 52, 64, 255]
        };
        fill_rounded_rect(canvas, custom_rect, 4.0, custom_bg);
        if let Some(f) = view.font {
            let label = "Другой цвет...";
            let tw = measure_text_width(f, label, 13.0);
            let tx = custom_rect.x as f32 + (custom_rect.w as f32 - tw) * 0.5;
            draw_text(
                canvas,
                f,
                label,
                tx,
                custom_rect.y as f32 + 4.0,
                13.0,
                [235, 238, 245, 255],
                false,
            );
        }
    }

    if view.show_search {
        let sr = layout.search_popup_rect();
        draw_panel_bg(canvas, sr);
        let pad = 6;
        let item_h = 28;
        for (i, &eng) in SearchEngine::ALL.iter().enumerate() {
            let ir = RectI::new(sr.x + 4, sr.y + pad + (i as i32) * item_h, sr.w - 8, item_h);
            if hovered == Some(ToolbarHit::SearchItem(eng)) {
                fill_rounded_rect(canvas, ir, 4.0, [68, 122, 224, 235]);
            }
            if let Some(f) = view.font {
                draw_text(
                    canvas,
                    f,
                    eng.label(),
                    ir.x as f32 + 10.0,
                    ir.y as f32 + 6.0,
                    14.0,
                    [242, 244, 248, 255],
                    false,
                );
            }
        }
    }

    if view.show_settings {
        let sr = layout.settings_popup_rect();
        draw_panel_bg(canvas, sr);
        if let Some(f) = view.font {
            draw_text(
                canvas,
                f,
                "Горячие клавиши",
                sr.x as f32 + 12.0,
                sr.y as f32 + 10.0,
                15.0,
                [242, 244, 248, 255],
                false,
            );

            for (i, row) in view.settings_rows.iter().enumerate() {
                let rr = layout.settings_row_rect(sr, i);
                let capturing = view.hotkey_capture == Some(row.action);
                if capturing {
                    fill_rounded_rect(canvas, rr, 4.0, [68, 122, 224, 235]);
                } else if hovered == Some(ToolbarHit::HotkeyRow(i)) {
                    fill_rounded_rect(canvas, rr, 4.0, [255, 255, 255, 28]);
                }
                draw_text(
                    canvas,
                    f,
                    row.label,
                    rr.x as f32 + 8.0,
                    rr.y as f32 + 5.0,
                    13.5,
                    [235, 238, 245, 255],
                    false,
                );
                let value = if capturing {
                    "Нажмите сочетание..."
                } else {
                    row.value.as_str()
                };
                let value_color = if capturing {
                    [255, 255, 255, 255]
                } else {
                    [170, 205, 255, 255]
                };
                let tw = measure_text_width(f, value, 13.0);
                let clear_rect = layout.settings_clear_rect(sr, i);
                draw_text(
                    canvas,
                    f,
                    value,
                    clear_rect.x as f32 - 6.0 - tw,
                    rr.y as f32 + 5.0,
                    13.0,
                    value_color,
                    false,
                );
                // Clear ("✕") button at the right end of the row, drawn with
                // primitives so it does not depend on font glyph coverage.
                let clear_hover = hovered == Some(ToolbarHit::HotkeyClearRow(i));
                if clear_hover {
                    fill_rounded_rect(canvas, clear_rect, 4.0, [255, 255, 255, 36]);
                }
                let ccx = clear_rect.x as f32 + clear_rect.w as f32 * 0.5;
                let ccy = clear_rect.y as f32 + clear_rect.h as f32 * 0.5;
                let x_color = if clear_hover {
                    [255, 120, 120, 255]
                } else if capturing {
                    [200, 210, 225, 255]
                } else {
                    [165, 170, 185, 255]
                };
                canvas.stroke_segment(ccx - 4.0, ccy - 4.0, ccx + 4.0, ccy + 4.0, 1.6, x_color);
                canvas.stroke_segment(ccx + 4.0, ccy - 4.0, ccx - 4.0, ccy + 4.0, 1.6, x_color);
            }

            if let Some(err) = view.hotkey_error {
                draw_text(
                    canvas,
                    f,
                    err,
                    sr.x as f32 + 12.0,
                    sr.y as f32 + 10.0 + 22.0 + 4.0 + HotkeyAction::ALL.len() as f32 * 34.0 + 2.0,
                    12.5,
                    [255, 120, 120, 255],
                    false,
                );
            }

            let br = layout.settings_default_button(sr);
            let hover = hovered == Some(ToolbarHit::HotkeyDefault);
            fill_rounded_rect(
                canvas,
                br,
                4.0,
                if hover {
                    [70, 76, 92, 255]
                } else {
                    [48, 52, 64, 255]
                },
            );
            stroke_rounded_rect(canvas, br, 4.0, [255, 255, 255, 50], 1.0);
            let label = "По умолчанию";
            let tw = measure_text_width(f, label, 13.0);
            draw_text(
                canvas,
                f,
                label,
                br.x as f32 + (br.w as f32 - tw) * 0.5,
                br.y as f32 + 4.0,
                13.0,
                [235, 238, 245, 255],
                false,
            );

            draw_text(
                canvas,
                f,
                "Esc — отмена • Del — отключить • клик вне — закрыть",
                sr.x as f32 + 12.0,
                sr.bottom() as f32 - 20.0,
                12.0,
                [160, 166, 178, 255],
                false,
            );
        }
    }

    if let (Some(hit), Some(f)) = (hovered, view.font) {
        if let Some(tip) = tooltip_for_hit(hit) {
            let anchor = match hit {
                ToolbarHit::Tool(tb) => layout
                    .tool_rects
                    .iter()
                    .find(|(b, _)| *b == tb)
                    .map(|(_, r)| *r),
                ToolbarHit::Action(ab) => layout
                    .action_rects
                    .iter()
                    .find(|(b, _)| *b == ab)
                    .map(|(_, r)| *r),
                ToolbarHit::HotkeyClearRow(i) => {
                    let sr = layout.settings_popup_rect();
                    Some(layout.settings_clear_rect(sr, i))
                }
                _ => None,
            };
            if let Some(ar) = anchor {
                let tw = measure_text_width(f, tip, 13.0).ceil() as i32;
                let pill_w = tw + 14;
                let pill_h = 22;
                let b = layout.bounds;
                let mut tx = ar.x + (ar.w - pill_w) / 2;
                let mut ty = ar.y - pill_h - 6;
                if ty < b.y + 4 {
                    ty = ar.bottom() + 6;
                }
                tx = tx.clamp(b.x + 4, (b.right() - pill_w - 4).max(b.x + 4));
                ty = ty.clamp(b.y + 4, (b.bottom() - pill_h - 4).max(b.y + 4));
                let pill = RectI::new(tx, ty, pill_w, pill_h);
                fill_rounded_rect(canvas, pill, 4.0, [20, 22, 28, 240]);
                stroke_rounded_rect(canvas, pill, 4.0, [255, 255, 255, 45], 1.0);
                draw_text(
                    canvas,
                    f,
                    tip,
                    pill.x as f32 + 7.0,
                    pill.y as f32 + 4.0,
                    13.0,
                    [240, 242, 248, 255],
                    false,
                );
            }
        }
    }
}

fn draw_panel_bg(canvas: &mut Canvas<'_>, rect: RectI) {
    let shadow = RectI::new(rect.x + 1, rect.y + 2, rect.w, rect.h);
    fill_rounded_rect(canvas, shadow, 6.0, [0, 0, 0, 95]);
    fill_rounded_rect(canvas, rect, 6.0, [30, 33, 40, 242]);
    stroke_rounded_rect(canvas, rect, 6.0, [255, 255, 255, 38], 1.0);
}

fn draw_button_bg(canvas: &mut Canvas<'_>, rect: RectI, active: bool, hover: bool) {
    if active {
        fill_rounded_rect(canvas, rect, 4.0, [68, 122, 224, 240]);
    } else if hover {
        fill_rounded_rect(canvas, rect, 4.0, [255, 255, 255, 32]);
    }
}

pub fn fill_rounded_rect(canvas: &mut Canvas<'_>, rect: RectI, radius: f32, color: [u8; 4]) {
    canvas.fill_rounded_rect(
        rect.x as f32,
        rect.y as f32,
        rect.w as f32,
        rect.h as f32,
        radius,
        color,
    );
}

pub fn stroke_rounded_rect(
    canvas: &mut Canvas<'_>,
    rect: RectI,
    radius: f32,
    color: [u8; 4],
    width: f32,
) {
    canvas.stroke_rounded_rect(
        rect.x as f32,
        rect.y as f32,
        rect.w as f32,
        rect.h as f32,
        radius,
        width,
        color,
    );
}

fn draw_tool_icon(
    canvas: &mut Canvas<'_>,
    tb: ToolButton,
    r: RectI,
    color: [u8; 4],
    current_color: [u8; 4],
    font: Option<&FontArc>,
) {
    let cx = r.x as f32 + r.w as f32 * 0.5;
    let cy = r.y as f32 + r.h as f32 * 0.5;

    match tb {
        ToolButton::Pen => {
            let pts = [
                (cx - 7.0, cy + 7.0),
                (cx - 5.0, cy + 1.5),
                (cx + 4.5, cy - 8.0),
                (cx + 8.0, cy - 4.5),
                (cx - 1.5, cy + 5.0),
                (cx - 7.0, cy + 7.0),
            ];
            canvas.stroke_polyline(&pts, 1.7, color);
        }
        ToolButton::Line => {
            canvas.stroke_segment(cx - 7.5, cy + 7.5, cx + 7.5, cy - 7.5, 2.2, color);
        }
        ToolButton::Arrow => {
            canvas.stroke_segment(cx - 7.5, cy + 7.5, cx + 6.5, cy - 6.5, 2.0, color);
            canvas.stroke_segment(cx + 0.5, cy - 7.0, cx + 7.0, cy - 7.0, 2.0, color);
            canvas.stroke_segment(cx + 7.0, cy - 7.0, cx + 7.0, cy - 0.5, 2.0, color);
        }
        ToolButton::Rect => {
            canvas.stroke_rect_sharp(cx - 7.5, cy - 6.0, 15.0, 12.0, 2.0, color);
        }
        ToolButton::Marker => {
            canvas.stroke_segment(
                cx - 7.5,
                cy + 7.5,
                cx + 7.5,
                cy + 7.5,
                3.0,
                [255, 224, 64, 230],
            );
            let pts = [
                (cx - 4.0, cy + 4.0),
                (cx + 4.5, cy - 7.0),
                (cx + 8.0, cy - 3.5),
                (cx - 0.5, cy + 4.5),
                (cx - 4.0, cy + 4.0),
            ];
            canvas.stroke_polyline(&pts, 1.7, color);
        }
        ToolButton::Text => {
            if let Some(f) = font {
                let tw = measure_text_width(f, "T", 20.0);
                draw_text(canvas, f, "T", cx - tw * 0.5, cy - 11.0, 20.0, color, false);
            } else {
                canvas.stroke_segment(cx - 6.5, cy - 7.0, cx + 6.5, cy - 7.0, 2.2, color);
                canvas.stroke_segment(cx, cy - 7.0, cx, cy + 7.5, 2.2, color);
            }
        }
        ToolButton::Color => {
            let swatch = RectI::new(r.x + 7, r.y + 7, r.w - 14, r.h - 14);
            fill_rounded_rect(canvas, swatch, 4.0, current_color);
            stroke_rounded_rect(canvas, swatch, 4.0, [255, 255, 255, 220], 1.5);
        }
        ToolButton::Undo => {
            canvas.stroke_segment(cx - 7.0, cy - 2.0, cx - 2.5, cy - 6.5, 1.9, color);
            canvas.stroke_segment(cx - 7.0, cy - 2.0, cx - 2.5, cy + 2.5, 1.9, color);
            let pts = [
                (cx - 6.5, cy - 2.0),
                (cx + 3.0, cy - 2.0),
                (cx + 6.5, cy + 0.2),
                (cx + 6.5, cy + 4.2),
                (cx + 3.0, cy + 6.5),
                (cx - 4.0, cy + 6.5),
            ];
            canvas.stroke_polyline(&pts, 1.9, color);
        }
        ToolButton::Redo => {
            canvas.stroke_segment(cx + 7.0, cy - 2.0, cx + 2.5, cy - 6.5, 1.9, color);
            canvas.stroke_segment(cx + 7.0, cy - 2.0, cx + 2.5, cy + 2.5, 1.9, color);
            let pts = [
                (cx + 6.5, cy - 2.0),
                (cx - 3.0, cy - 2.0),
                (cx - 6.5, cy + 0.2),
                (cx - 6.5, cy + 4.2),
                (cx - 3.0, cy + 6.5),
                (cx + 4.0, cy + 6.5),
            ];
            canvas.stroke_polyline(&pts, 1.9, color);
        }
    }
}

fn draw_action_icon(canvas: &mut Canvas<'_>, ab: ActionButton, r: RectI, color: [u8; 4]) {
    let cx = r.x as f32 + r.w as f32 * 0.5;
    let cy = r.y as f32 + r.h as f32 * 0.5;

    match ab {
        ActionButton::Search => {
            canvas.stroke_circle(cx - 2.0, cy - 2.0, 5.5, 1.9, color);
            canvas.stroke_segment(cx + 2.3, cy + 2.3, cx + 7.5, cy + 7.5, 2.2, color);
        }
        ActionButton::Qr => {
            // Three finder patterns + a couple of data modules.
            for (ox, oy) in [(-7.5f32, -7.5f32), (3.5, -7.5), (-7.5, 3.5)] {
                canvas.stroke_rect_sharp(cx + ox, cy + oy, 4.5, 4.5, 1.4, color);
                canvas.fill_rect(
                    (cx + ox + 1.5) as i32,
                    (cy + oy + 1.5) as i32,
                    2,
                    2,
                    color,
                );
            }
            canvas.fill_rect((cx + 4.0) as i32, (cy + 4.0) as i32, 2, 2, color);
            canvas.fill_rect((cx + 1.0) as i32, (cy + 6.0) as i32, 2, 2, color);
            canvas.fill_rect((cx + 6.0) as i32, (cy + 1.0) as i32, 2, 2, color);
        }
        ActionButton::Settings => {
            for (i, dy) in [-6.0f32, 0.0, 6.0].iter().enumerate() {
                canvas.stroke_segment(cx - 7.5, cy + dy, cx + 7.5, cy + dy, 1.5, color);
                let knob_x = cx + if i % 2 == 0 { 3.0 } else { -3.5 };
                canvas.fill_circle(knob_x, cy + dy, 2.2, color);
            }
        }
        ActionButton::Print => {
            canvas.stroke_rect_sharp(cx - 5.0, cy - 8.0, 10.0, 5.0, 1.6, color);
            canvas.stroke_rect_sharp(cx - 8.0, cy - 3.0, 16.0, 7.0, 1.7, color);
            canvas.fill_rect((cx - 4.5) as i32, (cy + 1.5) as i32, 9, 7, [30, 33, 40, 255]);
            canvas.stroke_rect_sharp(cx - 4.5, cy + 1.5, 9.0, 6.5, 1.6, color);
        }
        ActionButton::Copy => {
            canvas.stroke_rect_sharp(cx - 3.0, cy - 7.5, 10.0, 11.0, 1.7, color);
            canvas.fill_rect((cx - 7.0) as i32, (cy - 3.5) as i32, 10, 11, [30, 33, 40, 255]);
            canvas.stroke_rect_sharp(cx - 7.0, cy - 3.5, 10.0, 11.0, 1.7, color);
        }
        ActionButton::Save => {
            let pts = [
                (cx - 7.0, cy - 7.0),
                (cx + 4.5, cy - 7.0),
                (cx + 7.0, cy - 4.5),
                (cx + 7.0, cy + 7.0),
                (cx - 7.0, cy + 7.0),
                (cx - 7.0, cy - 7.0),
            ];
            canvas.stroke_polyline(&pts, 1.7, color);
            canvas.stroke_rect_sharp(cx - 3.5, cy - 7.0, 6.0, 5.0, 1.4, color);
            canvas.stroke_rect_sharp(cx - 4.0, cy + 1.5, 8.0, 5.5, 1.4, color);
        }
        ActionButton::Close => {
            canvas.stroke_segment(cx - 6.0, cy - 6.0, cx + 6.0, cy + 6.0, 2.2, color);
            canvas.stroke_segment(cx + 6.0, cy - 6.0, cx - 6.0, cy + 6.0, 2.2, color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_inside(r: RectI, b: RectI) {
        assert!(
            r.x >= b.x && r.y >= b.y && r.right() <= b.right() && r.bottom() <= b.bottom(),
            "rect {r:?} escapes bounds {b:?}"
        );
    }

    #[test]
    fn toolbar_clamps_inside_screen_at_bottom_right_corner() {
        let sel = RectI::new(1700, 900, 220, 180);
        let bounds = RectI::new(0, 0, 1920, 1080);
        let layout = ToolbarLayout::compute(sel, bounds);
        assert_inside(layout.vertical_bar, bounds);
        assert_inside(layout.horizontal_bar, bounds);
    }

    #[test]
    fn bars_and_popups_stay_inside_chosen_monitor() {
        // A monitor living at an offset inside the virtual screen (as with
        // multi-monitor setups): nothing may spill past its edges into the
        // dead zones between displays.
        let bounds = RectI::new(3000, 869, 1920, 1080);
        for &sel_w in &[50, 300] {
            for &sel_h in &[40, 400] {
                for &dx in &[0, 137, 1920 - 320] {
                    for &dy in &[0, 211, 1080 - 450] {
                        let sel = RectI::new(bounds.x + dx, bounds.y + dy, sel_w, sel_h);
                        if sel.right() > bounds.right() || sel.bottom() > bounds.bottom() {
                            continue;
                        }
                        let layout = ToolbarLayout::compute(sel, bounds);
                        assert_inside(layout.vertical_bar, bounds);
                        assert_inside(layout.horizontal_bar, bounds);
                        assert_inside(layout.color_popup_rect(), bounds);
                        assert_inside(layout.search_popup_rect(), bounds);
                        assert_inside(layout.settings_popup_rect(), bounds);
                        for r in layout
                            .tool_rects
                            .iter()
                            .map(|&(_, r)| r)
                            .chain(layout.action_rects.iter().map(|&(_, r)| r))
                        {
                            assert_inside(r, bounds);
                        }
                    }
                }
            }
        }
        // Full-monitor selection at the monitor's own bottom-right corner.
        let sel = RectI::new(bounds.x + 1700, bounds.y + 900, 220, 180);
        let layout = ToolbarLayout::compute(sel, bounds);
        assert_inside(layout.vertical_bar, bounds);
        assert_inside(layout.horizontal_bar, bounds);
        assert_inside(layout.color_popup_rect(), bounds);
        assert_inside(layout.search_popup_rect(), bounds);
        assert_inside(layout.settings_popup_rect(), bounds);
    }

    #[test]
    fn hit_test_detects_copy_button() {
        let sel = RectI::new(200, 200, 400, 300);
        let layout = ToolbarLayout::compute(sel, RectI::new(0, 0, 1920, 1080));
        let copy_rect = layout
            .action_rects
            .iter()
            .find(|(b, _)| *b == ActionButton::Copy)
            .unwrap()
            .1;
        let hit = layout.hit_test(copy_rect.x + 10, copy_rect.y + 10, false, false, false);
        assert_eq!(hit, Some(ToolbarHit::Action(ActionButton::Copy)));
    }

    #[test]
    fn settings_popup_rows_are_hit_testable() {
        let sel = RectI::new(200, 200, 400, 300);
        let layout = ToolbarLayout::compute(sel, RectI::new(0, 0, 1920, 1080));
        let popup = layout.settings_popup_rect();
        let row = layout.settings_row_rect(popup, 1);
        assert_eq!(
            layout.hit_test(row.x + 5, row.y + 5, false, false, true),
            Some(ToolbarHit::HotkeyRow(1))
        );
        let btn = layout.settings_default_button(popup);
        assert_eq!(
            layout.hit_test(btn.x + 5, btn.y + 5, false, false, true),
            Some(ToolbarHit::HotkeyDefault)
        );
        let clear = layout.settings_clear_rect(popup, 1);
        assert_eq!(
            layout.hit_test(clear.x + 5, clear.y + 5, false, false, true),
            Some(ToolbarHit::HotkeyClearRow(1))
        );
    }
}
