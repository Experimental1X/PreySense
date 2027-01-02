//! `Settings.Window` native view (`Width=480`, `SizeToContent="Height"`, `ShowInTaskbar=true`)
//! matching `SettingsWindow.xaml` and Worker E2 requirements:
//! - Application: Run on Startup, Language selector (all 7 autonyms),
//!   Check for Updates frequency.
//! - Hardware: LCD Overdrive (capability-gated).
//!   Battery Charge Limit and USB Power-Off Charging live in `Battery.Window`.
//! - Automatic Performance Mode: AC/Battery default mode selectors.
//! - Subwindow navigation rows: Personalization, Hotkeys, Hardware Diagnostics.
//! - Inset footer: equal `Check for Updates` and `Quit` actions (no duplicate version footer).

use std::time::Instant;

use preysense_contracts::UpdateCheckFrequency;
use preysense_i18n::StringKey;
use preysense_ui::controls::{
    Button, ButtonVariant, DropdownPopup, DropdownPopupState, InteractionState, RectangularSwitch,
    ScrollViewState, SettingDropdownRow, SettingSwitchRow, ThemedIcon, WindowFooterSurface,
};
use preysense_ui::dpi::{DipPoint, DipRect, DipSize};
use preysense_ui::motion::{AnimatedProperty, MotionEngine, TrackKey, animations_allowed_for};
use preysense_ui::renderer::{
    Canvas, RenderError, TextAlign, TextFormatKey, TextWeight, VerticalAlign,
};
use preysense_ui::theme::{RadiiTokens, SpacingTokens, TypographyTokens};
use preysense_ui::window::MouseButton;

use crate::automation_ids::settings as ids;
use crate::window_specs::WindowSurfaceId;

use super::common::{
    ControlRecord, NativeView, ViewAction, ViewContext, ViewFrame, draw_scrollbar_if_needed,
    draw_title_bar, footer_rect_for_window, push_popup_item_controls, title_bar_close_record,
};

#[derive(Debug, Clone)]
pub struct SettingsSnapshot {
    pub run_on_startup: bool,
    pub can_change_run_on_startup: bool,
    pub start_minimized: bool,
    pub minimize_to_tray_on_close: bool,
    pub update_frequency: UpdateCheckFrequency,
    pub update_available: bool,

    pub lcd_overdrive_available: bool,
    pub lcd_overdrive_enabled: bool,
    pub can_change_lcd_overdrive: bool,

    pub battery_charge_limit_available: bool,
    pub battery_charge_limit_enabled: bool,
    pub can_change_battery_charge_limit: bool,

    pub debug_logging_enabled: bool,
}

impl Default for SettingsSnapshot {
    fn default() -> Self {
        Self {
            run_on_startup: false,
            can_change_run_on_startup: true,
            start_minimized: true,
            minimize_to_tray_on_close: true,
            update_frequency: UpdateCheckFrequency::Daily,
            update_available: false,
            lcd_overdrive_available: false,
            lcd_overdrive_enabled: false,
            can_change_lcd_overdrive: false,
            battery_charge_limit_available: false,
            battery_charge_limit_enabled: false,
            can_change_battery_charge_limit: false,
            debug_logging_enabled: false,
        }
    }
}

#[derive(Debug)]
struct SettingsLayout {
    scroll_viewport: DipRect,
    content_height: f32,
    footer_rect: DipRect,
    app_card: DipRect,
    run_on_startup: DipRect,
    update_freq_row: DipRect,
    hw_card: Option<DipRect>,
    lcd_overdrive_row: Option<DipRect>,
    battery_charge_limit_row: Option<DipRect>,
    links_card: Option<DipRect>,
    personalization_row: Option<DipRect>,
    hotkeys_row: Option<DipRect>,
    diagnostics_row: Option<DipRect>,
    btn_check_updates: DipRect,
    btn_quit: DipRect,
}

const SETTINGS_POPUP_NODE_BASE: u64 = 0x2100;
const SETTINGS_FOOTER_NODE_BASE: u64 = 0x2140;

fn nav_row_bg(
    st: InteractionState,
    theme: &preysense_ui::theme::ThemeTokens,
) -> preysense_ui::theme::Rgba {
    if st.pressed {
        theme.button_second
    } else if st.hovered {
        theme.button_hover
    } else {
        theme.card_bg.with_alpha(0)
    }
}

fn hash_control_id(id: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in id.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    (h & 0xFFFF_FFFF_FFFF_0000) | 0x2200
}
const POPUP_UPDATE_FREQ: usize = 1;

#[derive(Debug)]
pub struct SettingsWindowView {
    pub snapshot: SettingsSnapshot,
    pub embedded_width_dip: Option<f32>,
    scroll: ScrollViewState,
    hovered_id: Option<String>,
    pressed_id: Option<String>,
    popup: DropdownPopupState,
    motion: MotionEngine,
    initialized: bool,
    #[cfg(test)]
    ignore_os_reduced_motion: bool,
}

impl Default for SettingsWindowView {
    fn default() -> Self {
        Self::new(SettingsSnapshot::default())
    }
}

impl SettingsWindowView {
    pub fn new(snapshot: SettingsSnapshot) -> Self {
        Self {
            snapshot,
            embedded_width_dip: None,
            scroll: ScrollViewState::default(),
            hovered_id: None,
            pressed_id: None,
            popup: DropdownPopupState::default(),
            motion: MotionEngine::default(),
            initialized: false,
            #[cfg(test)]
            ignore_os_reduced_motion: false,
        }
    }

    fn sync_motion_allowed(&mut self, ctx: &ViewContext) {
        #[cfg(test)]
        let allowed = if self.ignore_os_reduced_motion {
            !ctx.reduced_motion
        } else {
            animations_allowed_for(ctx.reduced_motion)
        };
        #[cfg(not(test))]
        let allowed = animations_allowed_for(ctx.reduced_motion);
        self.motion.set_animations_allowed(allowed);
    }

    fn popup_meta(
        &self,
        _key: usize,
        l: &SettingsLayout,
        ctx: &ViewContext,
    ) -> (DipRect, f32, Vec<String>, usize) {
        let w = 155.0_f32
            .max(110.0)
            .min((l.update_freq_row.width * 0.55).max(110.0));
        let anchor = DipRect::new(
            l.update_freq_row.right() - w,
            l.update_freq_row.center_y() - SpacingTokens::DROPDOWN_HEIGHT * 0.5,
            w,
            SpacingTokens::DROPDOWN_HEIGHT,
        );
        (
            anchor,
            155.0,
            vec![
                ctx.tr(StringKey::Update_Frequency_On_Startup).to_string(),
                ctx.tr(StringKey::Update_Frequency_Daily).to_string(),
                ctx.tr(StringKey::Update_Frequency_Weekly).to_string(),
                ctx.tr(StringKey::Update_Frequency_Never).to_string(),
            ],
            Self::freq_index(self.snapshot.update_frequency),
        )
    }

    fn compute_popup(
        &self,
        key: usize,
        l: &SettingsLayout,
        win_size: DipSize,
        ctx: &ViewContext,
        scroll_y: f32,
    ) -> (DropdownPopup, Vec<String>, usize) {
        let (anchor, min_w, items, sel) = self.popup_meta(key, l, ctx);
        let popup = DropdownPopup::compute(
            anchor,
            DipRect::new(0.0, 0.0, win_size.width, win_size.height),
            SpacingTokens::TITLE_BAR_HEIGHT,
            min_w,
            items.len(),
            scroll_y,
        );
        (popup, items, sel)
    }

    fn apply_popup_selection(&mut self, key: usize, idx: usize) -> Option<ViewAction> {
        match key {
            POPUP_UPDATE_FREQ => {
                let next = Self::freq_from_index(idx);
                if self.snapshot.update_frequency != next {
                    self.snapshot.update_frequency = next;
                    Some(ViewAction::SetUpdateCheckFrequency(next))
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    pub fn set_snapshot(&mut self, snapshot: SettingsSnapshot) {
        let now = Instant::now();
        let animate = self.initialized;
        self.initialized = true;
        for (id, prev, next, enabled) in [
            (
                "Settings.RunOnStartup",
                self.snapshot.run_on_startup,
                snapshot.run_on_startup,
                snapshot.can_change_run_on_startup,
            ),
            (
                "Settings.LcdOverdrive",
                self.snapshot.lcd_overdrive_enabled,
                snapshot.lcd_overdrive_enabled,
                snapshot.can_change_lcd_overdrive,
            ),
        ] {
            if animate && prev != next && enabled {
                self.motion
                    .trigger_switch_progress(hash_control_id(id), prev, next, now);
            }
        }
        self.snapshot = snapshot;
    }

    fn state_for(&self, id: &str, enabled: bool) -> InteractionState {
        InteractionState {
            hovered: enabled && self.hovered_id.as_deref() == Some(id),
            pressed: enabled && self.pressed_id.as_deref() == Some(id),
            disabled: !enabled,
            keyboard_focused: false,
        }
    }

    fn freq_index(freq: UpdateCheckFrequency) -> usize {
        match freq {
            UpdateCheckFrequency::OnStartup => 0,
            UpdateCheckFrequency::Daily => 1,
            UpdateCheckFrequency::Weekly => 2,
            UpdateCheckFrequency::Never => 3,
        }
    }

    fn freq_from_index(idx: usize) -> UpdateCheckFrequency {
        match idx % 4 {
            0 => UpdateCheckFrequency::OnStartup,
            1 => UpdateCheckFrequency::Daily,
            2 => UpdateCheckFrequency::Weekly,
            _ => UpdateCheckFrequency::Never,
        }
    }

    fn compute_layout(
        &self,
        ctx: &ViewContext,
        max_work_height_dip: f32,
    ) -> (DipSize, SettingsLayout) {
        let embedded = self.embedded_width_dip.is_some();
        let win_w = self.embedded_width_dip.unwrap_or(ctx.spec.width_dip as f32);
        let title_h = if embedded {
            0.0
        } else {
            SpacingTokens::TITLE_BAR_HEIGHT
        };
        let pad_x = 14.0_f32;
        let card_w = win_w - pad_x * 2.0;
        let cp = SpacingTokens::CARD_PADDING;
        let gap = SpacingTokens::MAIN_SECTION_MARGIN;
        let row_h = 34.0_f32;
        let row_gap = SpacingTokens::STANDARD_ROW_MARGIN_V;
        let inner_w = card_w - cp * 2.0;

        let mut y = 8.0_f32;

        // Card 1: Application (2 rows)
        let app_h = cp * 2.0 + row_h * 2.0 + row_gap;
        let app_rel = DipRect::new(pad_x, y, card_w, app_h);
        y += app_h + gap;

        // Card 2: Hardware (LCD Overdrive & Battery 80% Charge Limit, capability-gated)
        let hw_rows = usize::from(self.snapshot.lcd_overdrive_available)
            + usize::from(self.snapshot.battery_charge_limit_available);
        let hw_rel = if hw_rows > 0 {
            let hw_h =
                cp * 2.0 + row_h * hw_rows as f32 + row_gap * hw_rows.saturating_sub(1) as f32;
            let r = DipRect::new(pad_x, y, card_w, hw_h);
            y += hw_h + gap;
            Some(r)
        } else {
            None
        };

        // Card 3: Navigation rows (standalone window only; V5 top bar hosts these tabs)
        let links_rel = if embedded {
            None
        } else {
            let nav_pad = SpacingTokens::STANDARD_ROW_MARGIN_V;
            let links_h = nav_pad * 2.0 + row_h * 3.0 + row_gap * 2.0;
            let r = DipRect::new(pad_x, y, card_w, links_h);
            y += links_h;
            Some(r)
        };

        let content_height = y;
        let footer_h = WindowFooterSurface::desired_height();
        let footer_margin_v = SpacingTokens::WINDOW_FOOTER_MARGIN.vertical();
        let total_desired = title_h + content_height + footer_h + footer_margin_v;
        let win_size = if embedded {
            DipSize::new(win_w, max_work_height_dip)
        } else {
            ctx.clamp_content_size(win_w, total_desired, max_work_height_dip)
        };
        let footer_rect = footer_rect_for_window(win_size);
        let scroll_h = (footer_rect.y - SpacingTokens::WINDOW_FOOTER_MARGIN.top - title_h).max(0.0);
        let scroll_viewport = DipRect::new(0.0, title_h, win_w, scroll_h);

        let oy = title_h - self.scroll.scroll_y;
        let shift = |r: DipRect| DipRect::new(r.x, r.y + oy, r.width, r.height);

        let app_card = shift(app_rel);
        let mut ay = app_card.y + cp;
        let run_on_startup = DipRect::new(app_card.x + cp, ay, inner_w, row_h);
        ay += row_h + row_gap;
        let update_freq_row = DipRect::new(app_card.x + cp, ay, inner_w, row_h);

        let (hw_card, lcd_overdrive_row, battery_charge_limit_row) = if let Some(hr) = hw_rel {
            let hc = shift(hr);
            let mut hy = hc.y + cp;
            let lr = if self.snapshot.lcd_overdrive_available {
                let r = DipRect::new(hc.x + cp, hy, inner_w, row_h);
                hy += row_h + row_gap;
                Some(r)
            } else {
                None
            };
            let br = if self.snapshot.battery_charge_limit_available {
                Some(DipRect::new(hc.x + cp, hy, inner_w, row_h))
            } else {
                None
            };
            (Some(hc), lr, br)
        } else {
            (None, None, None)
        };

        let (links_card, personalization_row, hotkeys_row, diagnostics_row) =
            if let Some(lr) = links_rel {
                let lc = shift(lr);
                let nav_pad = SpacingTokens::STANDARD_ROW_MARGIN_V;
                let nav_w = card_w - nav_pad * 2.0;
                let p_row = DipRect::new(lc.x + nav_pad, lc.y + nav_pad, nav_w, row_h);
                let h_row = DipRect::new(lc.x + nav_pad, p_row.bottom() + row_gap, nav_w, row_h);
                let d_row = DipRect::new(lc.x + nav_pad, h_row.bottom() + row_gap, nav_w, row_h);
                (Some(lc), Some(p_row), Some(h_row), Some(d_row))
            } else {
                (None, None, None, None)
            };

        let footer = WindowFooterSurface {
            buttons: vec![
                Button::new("", ButtonVariant::Standard),
                Button::new("", ButtonVariant::SubtleDanger),
            ],
        };
        let f_rects = footer.action_rects(footer_rect);

        (
            win_size,
            SettingsLayout {
                scroll_viewport,
                content_height,
                footer_rect,
                app_card,
                run_on_startup,
                update_freq_row,
                hw_card,
                lcd_overdrive_row,
                battery_charge_limit_row,
                links_card,
                personalization_row,
                hotkeys_row,
                diagnostics_row,
                btn_check_updates: f_rects[0],
                btn_quit: f_rects[1],
            },
        )
    }
}

impl NativeView for SettingsWindowView {
    fn surface_id(&self) -> WindowSurfaceId {
        WindowSurfaceId::Settings
    }

    fn title(&self, ctx: &ViewContext) -> String {
        ctx.tr(StringKey::AppTitle_Settings).to_string()
    }

    fn build_frame(&self, ctx: &ViewContext, max_work_height_dip: f32) -> ViewFrame {
        let (win_size, l) = self.compute_layout(ctx, max_work_height_dip);
        let mut frame = ViewFrame::empty(win_size, ctx.tr(StringKey::Settings));
        frame.scroll_viewport = Some(l.scroll_viewport);
        frame.content_height = l.content_height;
        frame.footer_rect = Some(l.footer_rect);

        let mut id = 10u64;
        if self.embedded_width_dip.is_none() {
            frame
                .controls
                .push(title_bar_close_record(id, frame.title_bar_rect, ctx));
            id += 1;
        } else {
            frame.title_bar_rect = DipRect::ZERO;
        }

        frame.controls.push(ControlRecord::toggle(
            id,
            "Settings.RunOnStartup",
            ctx.tr(StringKey::Run_on_Startup),
            l.run_on_startup,
            self.snapshot.run_on_startup,
            self.snapshot.can_change_run_on_startup,
        ));
        id += 1;
        let freq_text = match self.snapshot.update_frequency {
            UpdateCheckFrequency::OnStartup => ctx.tr(StringKey::Update_Frequency_On_Startup),
            UpdateCheckFrequency::Daily => ctx.tr(StringKey::Update_Frequency_Daily),
            UpdateCheckFrequency::Weekly => ctx.tr(StringKey::Update_Frequency_Weekly),
            UpdateCheckFrequency::Never => ctx.tr(StringKey::Update_Frequency_Never),
        };
        frame.controls.push(ControlRecord::combo(
            id,
            ids::UPDATE_FREQUENCY,
            ctx.tr(StringKey::Check_for_Updates),
            l.update_freq_row,
            freq_text,
            true,
        ));
        id += 1;

        if let Some(lcd_r) = l.lcd_overdrive_row {
            frame.controls.push(ControlRecord::toggle(
                id,
                "Settings.LcdOverdrive",
                ctx.tr(StringKey::LCD_Overdrive),
                lcd_r,
                self.snapshot.lcd_overdrive_enabled,
                self.snapshot.can_change_lcd_overdrive,
            ));
            id += 1;
        }
        if let Some(bat_r) = l.battery_charge_limit_row {
            frame.controls.push(ControlRecord::toggle(
                id,
                "Settings.BatteryChargeLimit",
                ctx.tr(StringKey::Battery_Charge_Limit),
                bat_r,
                self.snapshot.battery_charge_limit_enabled,
                self.snapshot.can_change_battery_charge_limit,
            ));
            id += 1;
        }

        if let (Some(p_row), Some(h_row), Some(d_row)) =
            (l.personalization_row, l.hotkeys_row, l.diagnostics_row)
        {
            frame.controls.push(ControlRecord::button(
                id,
                ids::PERSONALIZATION,
                ctx.tr(StringKey::Personalization),
                p_row,
                true,
            ));
            id += 1;
            frame.controls.push(ControlRecord::button(
                id,
                ids::HOTKEYS,
                ctx.tr(StringKey::Hotkeys),
                h_row,
                true,
            ));
            id += 1;
            frame.controls.push(ControlRecord::button(
                id,
                ids::HARDWARE_DIAGNOSTICS,
                ctx.tr(StringKey::Hardware_Diagnostics),
                d_row,
                true,
            ));
            id += 1;
        }
        frame.clip_content_controls(l.scroll_viewport);

        let check_label = if self.snapshot.update_available {
            ctx.tr(StringKey::Update_Available)
        } else {
            ctx.tr(StringKey::Check_for_Updates)
        };
        frame.controls.push(ControlRecord::button(
            id,
            ids::CHECK_UPDATES,
            check_label,
            l.btn_check_updates,
            true,
        ));
        id += 1;
        frame.controls.push(ControlRecord::button(
            id,
            ids::QUIT,
            ctx.tr(StringKey::Quit),
            l.btn_quit,
            true,
        ));
        id += 1;
        if let Some(key) = self.popup.open_key() {
            let (popup, items, _) = self.compute_popup(key, &l, win_size, ctx, self.popup.scroll_y);
            push_popup_item_controls(&mut frame, &mut id, ids::UPDATE_FREQUENCY, &popup, &items);
        }

        frame
    }

    fn paint(
        &self,
        canvas: &mut Canvas<'_>,
        frame: &ViewFrame,
        ctx: &ViewContext,
    ) -> Result<(), RenderError> {
        let (_, l) = self.compute_layout(ctx, frame.window_size.height);
        if self.embedded_width_dip.is_none() {
            draw_title_bar(
                canvas,
                frame.title_bar_rect,
                ctx.tr(StringKey::Settings),
                "",
                self.state_for("BtnClose", true),
                ctx,
            )?;
        }

        canvas.push_clip(l.scroll_viewport);

        // Card 1: Application
        preysense_ui::controls::draw_card_surface(canvas, l.app_card, &ctx.theme)?;
        SettingSwitchRow {
            title: ctx.tr(StringKey::Run_on_Startup).to_string(),
            icon_key: None,
            warning_tooltip: None,
            switch: RectangularSwitch {
                checked: self.snapshot.run_on_startup,
                on_text: None,
                off_text: None,
                state: self.state_for(
                    "Settings.RunOnStartup",
                    self.snapshot.can_change_run_on_startup,
                ),
                automation_id: "Settings.RunOnStartup".to_string(),
            },
        }
        .draw_with_motion(
            canvas,
            l.run_on_startup,
            &ctx.theme,
            ctx.locale.code(),
            &self.motion,
            hash_control_id("Settings.RunOnStartup"),
        )?;
        SettingDropdownRow {
            title: ctx.tr(StringKey::Check_for_Updates).to_string(),
            state_text: String::new(),
            is_overridden: false,
            items: vec![
                ctx.tr(StringKey::Update_Frequency_On_Startup).to_string(),
                ctx.tr(StringKey::Update_Frequency_Daily).to_string(),
                ctx.tr(StringKey::Update_Frequency_Weekly).to_string(),
                ctx.tr(StringKey::Update_Frequency_Never).to_string(),
            ],
            selected_index: Self::freq_index(self.snapshot.update_frequency),
            min_dropdown_width: 155.0,
            popup_open: self.popup.is_open(POPUP_UPDATE_FREQ),
            can_reset: false,
            state: self.state_for(ids::UPDATE_FREQUENCY, true),
            automation_id: ids::UPDATE_FREQUENCY.to_string(),
        }
        .draw_with_motion(
            canvas,
            l.update_freq_row,
            &ctx.theme,
            ctx.locale.code(),
            &self.motion,
            hash_control_id(ids::UPDATE_FREQUENCY),
        )?;

        // Card 2: Hardware
        if let Some(hc) = l.hw_card {
            preysense_ui::controls::draw_card_surface(canvas, hc, &ctx.theme)?;
            if let Some(lcd_r) = l.lcd_overdrive_row {
                SettingSwitchRow {
                    title: ctx.tr(StringKey::LCD_Overdrive).to_string(),
                    icon_key: None,
                    warning_tooltip: None,
                    switch: RectangularSwitch {
                        checked: self.snapshot.lcd_overdrive_enabled,
                        on_text: None,
                        off_text: None,
                        state: self.state_for(
                            "Settings.LcdOverdrive",
                            self.snapshot.can_change_lcd_overdrive,
                        ),
                        automation_id: "Settings.LcdOverdrive".to_string(),
                    },
                }
                .draw_with_motion(
                    canvas,
                    lcd_r,
                    &ctx.theme,
                    ctx.locale.code(),
                    &self.motion,
                    hash_control_id("Settings.LcdOverdrive"),
                )?;
            }
            if let Some(bat_r) = l.battery_charge_limit_row {
                SettingSwitchRow {
                    title: ctx.tr(StringKey::Battery_Charge_Limit).to_string(),
                    icon_key: None,
                    warning_tooltip: None,
                    switch: RectangularSwitch {
                        checked: self.snapshot.battery_charge_limit_enabled,
                        on_text: Some("80%".to_string()),
                        off_text: Some("100%".to_string()),
                        state: self.state_for(
                            "Settings.BatteryChargeLimit",
                            self.snapshot.can_change_battery_charge_limit,
                        ),
                        automation_id: "Settings.BatteryChargeLimit".to_string(),
                    },
                }
                .draw_with_motion(
                    canvas,
                    bat_r,
                    &ctx.theme,
                    ctx.locale.code(),
                    &self.motion,
                    hash_control_id("Settings.BatteryChargeLimit"),
                )?;
            }
        }

        // Card 3: Navigation rows (leading icon, title, right chevron, subtle separators)
        if let (Some(lc), Some(p_row), Some(h_row), Some(d_row)) = (
            l.links_card,
            l.personalization_row,
            l.hotkeys_row,
            l.diagnostics_row,
        ) {
            preysense_ui::controls::draw_card_surface(canvas, lc, &ctx.theme)?;
            let nav_fmt = TextFormatKey::new(
                TypographyTokens::FONT_FAMILY,
                TypographyTokens::FONT_SIZE_BODY,
                TextWeight::Medium,
                ctx.locale.code(),
            )
            .with_align(TextAlign::Leading, VerticalAlign::Center)
            .with_ellipsis(true);
            let nav_rows = [
                (
                    p_row,
                    "Lucide.Palette",
                    StringKey::Personalization,
                    ids::PERSONALIZATION,
                ),
                (h_row, "Lucide.Keyboard", StringKey::Hotkeys, ids::HOTKEYS),
                (
                    d_row,
                    "Lucide.Activity",
                    StringKey::Hardware_Diagnostics,
                    ids::HARDWARE_DIAGNOSTICS,
                ),
            ];
            for (idx, (rect, icon_key, title_key, id)) in nav_rows.into_iter().enumerate() {
                let st = self.state_for(id, true);
                let node_id = hash_control_id(id);
                let default_bg = nav_row_bg(st, &ctx.theme);
                let bg = self
                    .motion
                    .current_color(TrackKey::new(node_id, AnimatedProperty::Background))
                    .unwrap_or(default_bg);
                if bg.a > 0 {
                    canvas.fill_rounded_rect(rect, RadiiTokens::CONTROL, bg)?;
                }
                let icon_color = if st.hovered || st.pressed {
                    ctx.theme.text_primary
                } else {
                    ctx.theme.text_secondary
                };
                let chevron_color = if st.hovered || st.pressed {
                    ctx.theme.text_secondary
                } else {
                    ctx.theme.text_muted
                };
                let cp = SpacingTokens::CARD_PADDING;
                let row_gap = SpacingTokens::STANDARD_ROW_MARGIN_V;
                let icon_rect = DipRect::new(lc.x + cp, rect.center_y() - 8.0, 16.0, 16.0);
                ThemedIcon::stroke(icon_key).draw(canvas, icon_rect, icon_color)?;
                let chevron_rect =
                    DipRect::new(lc.right() - cp - 14.0, rect.center_y() - 7.0, 14.0, 14.0);
                ThemedIcon::stroke("Lucide.ChevronRight").draw(
                    canvas,
                    chevron_rect,
                    chevron_color,
                )?;
                let text_x = icon_rect.right() + 8.0;
                let text_w = (chevron_rect.x - text_x - 8.0).max(0.0);
                canvas.draw_text(
                    ctx.tr(title_key),
                    DipRect::new(text_x, rect.y, text_w, rect.height),
                    &nav_fmt,
                    ctx.theme.text_primary,
                    None,
                )?;
                if idx < 2 {
                    canvas.fill_rect(
                        DipRect::new(
                            lc.x + cp,
                            rect.bottom() + (row_gap - 1.0) * 0.5,
                            (lc.width - cp * 2.0).max(0.0),
                            1.0,
                        ),
                        ctx.theme.separator,
                    )?;
                }
            }
        }

        canvas.pop_clip();
        let mut sc = self.scroll;
        sc.viewport_height = l.scroll_viewport.height;
        sc.content_height = l.content_height;
        draw_scrollbar_if_needed(canvas, l.scroll_viewport, sc, ctx)?;

        // Pinned footer: Check for Updates + Quit (no duplicate version footer!)
        let mut check_btn = Button::new(
            if self.snapshot.update_available {
                ctx.tr(StringKey::Update_Available)
            } else {
                ctx.tr(StringKey::Check_for_Updates)
            },
            if self.snapshot.update_available {
                ButtonVariant::Primary
            } else {
                ButtonVariant::Standard
            },
        );
        check_btn.icon_key = Some("Lucide.RefreshCw");
        check_btn.state = self.state_for(ids::CHECK_UPDATES, true);
        let mut quit_btn = Button::subtle_danger(ctx.tr(StringKey::Quit));
        quit_btn.icon_key = Some("Lucide.Power");
        quit_btn.state = self.state_for(ids::QUIT, true);
        let footer = WindowFooterSurface {
            buttons: vec![check_btn, quit_btn],
        };
        footer.draw_with_motion(
            canvas,
            l.footer_rect,
            &ctx.theme,
            ctx.locale.code(),
            &self.motion,
            SETTINGS_FOOTER_NODE_BASE,
        )?;

        if let Some((key, progress, _)) = self
            .popup
            .render_target(&self.motion, SETTINGS_POPUP_NODE_BASE)
        {
            let (popup, items, sel) =
                self.compute_popup(key, &l, frame.window_size, ctx, self.popup.scroll_y);
            popup.draw_animated(
                canvas,
                &ctx.theme,
                ctx.locale.code(),
                &items,
                Some(sel),
                self.popup.hovered_index,
                progress,
            )?;
        }
        Ok(())
    }

    fn set_motion_allowed(&mut self, allowed: bool) {
        self.motion.set_animations_allowed(allowed);
    }

    fn has_open_popup(&self) -> bool {
        self.popup.open_key().is_some()
    }

    fn is_popup_item_hovered(&self) -> bool {
        self.popup.hovered_index.is_some()
    }

    fn cancel_pointer(&mut self) {
        self.hovered_id = None;
        self.pressed_id = None;
        self.popup = DropdownPopupState::default();
        for id in [
            ids::PERSONALIZATION,
            ids::HOTKEYS,
            ids::HARDWARE_DIAGNOSTICS,
        ] {
            self.motion.cancel_node(hash_control_id(id));
        }
    }

    fn on_hidden(&mut self) -> Vec<ViewAction> {
        self.cancel_pointer();
        self.motion.clear_all();
        Vec::new()
    }

    fn handle_pointer_move(&mut self, pt: DipPoint, ctx: &ViewContext) -> bool {
        self.sync_motion_allowed(ctx);
        if let Some(key) = self.popup.open_key() {
            let (win_size, l) = self.compute_layout(ctx, ctx.max_work_height_dip);
            let (popup, _, _) = self.compute_popup(key, &l, win_size, ctx, self.popup.scroll_y);
            let next_h = popup.hit(pt);
            if next_h != self.popup.hovered_index {
                self.popup.hovered_index = next_h;
                return true;
            }
            return false;
        }
        let frame = self.build_frame(ctx, ctx.max_work_height_dip);
        let next = frame
            .hit_control(pt)
            .filter(|c| c.is_enabled)
            .map(|c| c.automation_id.clone());
        if next != self.hovered_id {
            let prev = std::mem::replace(&mut self.hovered_id, next.clone());
            let now = Instant::now();
            for id in [prev, next].into_iter().flatten() {
                let prev_st = InteractionState {
                    hovered: self.hovered_id.as_deref() != Some(id.as_str()),
                    pressed: self.pressed_id.as_deref() == Some(id.as_str()),
                    disabled: false,
                    keyboard_focused: false,
                };
                let next_st = self.state_for(&id, true);
                let node_id = hash_control_id(&id);
                match id.as_str() {
                    "Settings.RunOnStartup" => {
                        let checked = self.snapshot.run_on_startup;
                        let sw = RectangularSwitch {
                            checked,
                            on_text: None,
                            off_text: None,
                            state: next_st,
                            automation_id: id,
                        };
                        sw.animate_interaction(
                            &mut self.motion,
                            node_id,
                            checked,
                            prev_st,
                            &ctx.theme,
                            now,
                        );
                    }
                    "Settings.LcdOverdrive" => {
                        let checked = self.snapshot.lcd_overdrive_enabled;
                        let sw = RectangularSwitch {
                            checked,
                            on_text: None,
                            off_text: None,
                            state: next_st,
                            automation_id: id,
                        };
                        sw.animate_interaction(
                            &mut self.motion,
                            node_id,
                            checked,
                            prev_st,
                            &ctx.theme,
                            now,
                        );
                    }
                    "Settings.BatteryChargeLimit" => {
                        let checked = self.snapshot.battery_charge_limit_enabled;
                        let sw = RectangularSwitch {
                            checked,
                            on_text: Some("80%".to_string()),
                            off_text: Some("100%".to_string()),
                            state: next_st,
                            automation_id: id,
                        };
                        sw.animate_interaction(
                            &mut self.motion,
                            node_id,
                            checked,
                            prev_st,
                            &ctx.theme,
                            now,
                        );
                    }
                    ids::UPDATE_FREQUENCY => {
                        let dd = SettingDropdownRow {
                            title: String::new(),
                            state_text: String::new(),
                            is_overridden: false,
                            items: Vec::new(),
                            selected_index: 0,
                            min_dropdown_width: 0.0,
                            popup_open: false,
                            can_reset: false,
                            state: next_st,
                            automation_id: id,
                        };
                        dd.animate_interaction(&mut self.motion, node_id, prev_st, &ctx.theme, now);
                    }
                    ids::PERSONALIZATION | ids::HOTKEYS | ids::HARDWARE_DIAGNOSTICS => {
                        let from_bg = nav_row_bg(prev_st, &ctx.theme);
                        let to_bg = nav_row_bg(next_st, &ctx.theme);
                        if from_bg != to_bg {
                            self.motion
                                .trigger_hover_color(node_id, from_bg, to_bg, now);
                        }
                    }
                    ids::CHECK_UPDATES => {
                        let mut btn = Button::new(
                            "",
                            if self.snapshot.update_available {
                                ButtonVariant::Primary
                            } else {
                                ButtonVariant::Standard
                            },
                        );
                        btn.state = next_st;
                        btn.animate_interaction(
                            &mut self.motion,
                            preysense_ui::motion::control_child_node_id(
                                SETTINGS_FOOTER_NODE_BASE,
                                0,
                            ),
                            prev_st,
                            &ctx.theme,
                            now,
                        );
                    }
                    ids::QUIT => {
                        let mut btn = Button::subtle_danger("");
                        btn.state = next_st;
                        btn.animate_interaction(
                            &mut self.motion,
                            preysense_ui::motion::control_child_node_id(
                                SETTINGS_FOOTER_NODE_BASE,
                                1,
                            ),
                            prev_st,
                            &ctx.theme,
                            now,
                        );
                    }
                    _ => {}
                }
            }
            true
        } else {
            false
        }
    }

    fn handle_pointer_down(
        &mut self,
        pt: DipPoint,
        button: MouseButton,
        ctx: &ViewContext,
    ) -> Vec<ViewAction> {
        self.sync_motion_allowed(ctx);
        if button != MouseButton::Left {
            return Vec::new();
        }
        let (win_size, l) = self.compute_layout(ctx, ctx.max_work_height_dip);
        if let Some(key) = self.popup.open_key() {
            let (popup, _, _) = self.compute_popup(key, &l, win_size, ctx, self.popup.scroll_y);
            let now = Instant::now();
            self.popup.last_popup = Some((key, popup));
            if let Some(idx) = popup.hit(pt) {
                self.popup
                    .dismiss(&mut self.motion, SETTINGS_POPUP_NODE_BASE, now);
                return self.apply_popup_selection(key, idx).into_iter().collect();
            }
            self.popup
                .dismiss(&mut self.motion, SETTINGS_POPUP_NODE_BASE, now);
            return Vec::new();
        }
        let frame = self.build_frame(ctx, ctx.max_work_height_dip);
        let next_pressed = frame
            .hit_control(pt)
            .filter(|c| c.is_enabled)
            .map(|c| c.automation_id.clone());
        let prev_pressed = std::mem::replace(&mut self.pressed_id, next_pressed.clone());
        if prev_pressed != next_pressed {
            let now = Instant::now();
            for id in [prev_pressed, next_pressed].into_iter().flatten() {
                let is_pressed = self.pressed_id.as_deref() == Some(id.as_str());
                let prev_st = InteractionState {
                    hovered: self.hovered_id.as_deref() == Some(id.as_str()),
                    pressed: !is_pressed,
                    disabled: false,
                    keyboard_focused: false,
                };
                let next_st = self.state_for(&id, true);
                match id.as_str() {
                    ids::PERSONALIZATION | ids::HOTKEYS | ids::HARDWARE_DIAGNOSTICS => {
                        let from_bg = nav_row_bg(prev_st, &ctx.theme);
                        let to_bg = nav_row_bg(next_st, &ctx.theme);
                        if from_bg != to_bg {
                            self.motion.trigger_hover_color(
                                hash_control_id(&id),
                                from_bg,
                                to_bg,
                                now,
                            );
                        }
                    }
                    ids::CHECK_UPDATES => {
                        let mut btn = Button::new(
                            "",
                            if self.snapshot.update_available {
                                ButtonVariant::Primary
                            } else {
                                ButtonVariant::Standard
                            },
                        );
                        btn.state = next_st;
                        btn.animate_interaction(
                            &mut self.motion,
                            preysense_ui::motion::control_child_node_id(
                                SETTINGS_FOOTER_NODE_BASE,
                                0,
                            ),
                            prev_st,
                            &ctx.theme,
                            now,
                        );
                    }
                    ids::QUIT => {
                        let mut btn = Button::subtle_danger("");
                        btn.state = next_st;
                        btn.animate_interaction(
                            &mut self.motion,
                            preysense_ui::motion::control_child_node_id(
                                SETTINGS_FOOTER_NODE_BASE,
                                1,
                            ),
                            prev_st,
                            &ctx.theme,
                            now,
                        );
                    }
                    _ => {}
                }
            }
        }
        Vec::new()
    }

    fn handle_pointer_up(
        &mut self,
        pt: DipPoint,
        button: MouseButton,
        ctx: &ViewContext,
    ) -> Vec<ViewAction> {
        self.sync_motion_allowed(ctx);
        if button != MouseButton::Left {
            return Vec::new();
        }
        let pressed = self.pressed_id.take();
        let now = Instant::now();
        if let Some(ref pid) = pressed {
            let prev_st = InteractionState {
                hovered: self.hovered_id.as_deref() == Some(pid.as_str()),
                pressed: true,
                disabled: false,
                keyboard_focused: false,
            };
            let next_st = self.state_for(pid, true);
            match pid.as_str() {
                ids::PERSONALIZATION | ids::HOTKEYS | ids::HARDWARE_DIAGNOSTICS => {
                    let from_bg = nav_row_bg(prev_st, &ctx.theme);
                    let to_bg = nav_row_bg(next_st, &ctx.theme);
                    if from_bg != to_bg {
                        self.motion
                            .trigger_hover_color(hash_control_id(pid), from_bg, to_bg, now);
                    }
                }
                ids::CHECK_UPDATES => {
                    let mut btn = Button::new(
                        "",
                        if self.snapshot.update_available {
                            ButtonVariant::Primary
                        } else {
                            ButtonVariant::Standard
                        },
                    );
                    btn.state = next_st;
                    btn.animate_interaction(
                        &mut self.motion,
                        preysense_ui::motion::control_child_node_id(SETTINGS_FOOTER_NODE_BASE, 0),
                        prev_st,
                        &ctx.theme,
                        now,
                    );
                }
                ids::QUIT => {
                    let mut btn = Button::subtle_danger("");
                    btn.state = next_st;
                    btn.animate_interaction(
                        &mut self.motion,
                        preysense_ui::motion::control_child_node_id(SETTINGS_FOOTER_NODE_BASE, 1),
                        prev_st,
                        &ctx.theme,
                        now,
                    );
                }
                _ => {}
            }
        }
        let frame = self.build_frame(ctx, ctx.max_work_height_dip);
        let Some(hit) = frame.hit_control(pt) else {
            return Vec::new();
        };
        if pressed.as_deref() != Some(hit.automation_id.as_str()) || !hit.is_enabled {
            return Vec::new();
        }
        match hit.automation_id.as_str() {
            "BtnClose" => vec![ViewAction::CloseWindow(WindowSurfaceId::Settings)],
            "Settings.RunOnStartup" => {
                self.initialized = true;
                let prev = self.snapshot.run_on_startup;
                let next = !prev;
                self.snapshot.run_on_startup = next;
                let st = self.state_for("Settings.RunOnStartup", true);
                let sw = RectangularSwitch {
                    checked: next,
                    on_text: None,
                    off_text: None,
                    state: st,
                    automation_id: "Settings.RunOnStartup".to_string(),
                };
                sw.animate_interaction(
                    &mut self.motion,
                    hash_control_id("Settings.RunOnStartup"),
                    prev,
                    st,
                    &ctx.theme,
                    now,
                );
                vec![ViewAction::SetRunOnStartup(next)]
            }
            ids::UPDATE_FREQUENCY => {
                self.popup.toggle(
                    &mut self.motion,
                    SETTINGS_POPUP_NODE_BASE,
                    POPUP_UPDATE_FREQ,
                    now,
                );
                Vec::new()
            }
            "Settings.LcdOverdrive" => {
                self.initialized = true;
                let prev = self.snapshot.lcd_overdrive_enabled;
                let next = !prev;
                self.snapshot.lcd_overdrive_enabled = next;
                let st = self.state_for("Settings.LcdOverdrive", true);
                let sw = RectangularSwitch {
                    checked: next,
                    on_text: None,
                    off_text: None,
                    state: st,
                    automation_id: "Settings.LcdOverdrive".to_string(),
                };
                sw.animate_interaction(
                    &mut self.motion,
                    hash_control_id("Settings.LcdOverdrive"),
                    prev,
                    st,
                    &ctx.theme,
                    now,
                );
                vec![ViewAction::SetLcdOverdrive(next)]
            }
            "Settings.BatteryChargeLimit" => {
                self.initialized = true;
                let prev = self.snapshot.battery_charge_limit_enabled;
                let next = !prev;
                self.snapshot.battery_charge_limit_enabled = next;
                let st = self.state_for("Settings.BatteryChargeLimit", true);
                let sw = RectangularSwitch {
                    checked: next,
                    on_text: Some("80%".to_string()),
                    off_text: Some("100%".to_string()),
                    state: st,
                    automation_id: "Settings.BatteryChargeLimit".to_string(),
                };
                sw.animate_interaction(
                    &mut self.motion,
                    hash_control_id("Settings.BatteryChargeLimit"),
                    prev,
                    st,
                    &ctx.theme,
                    now,
                );
                vec![ViewAction::SetBatteryChargeLimit(next)]
            }
            ids::PERSONALIZATION => {
                if self.embedded_width_dip.is_some() {
                    vec![ViewAction::SelectSettingsSubTab(
                        crate::views::dashboard::SettingsSubTab::Personalization,
                    )]
                } else {
                    vec![ViewAction::OpenWindow(WindowSurfaceId::Personalization)]
                }
            }
            ids::HOTKEYS => {
                if self.embedded_width_dip.is_some() {
                    vec![ViewAction::SelectSettingsSubTab(
                        crate::views::dashboard::SettingsSubTab::Hotkeys,
                    )]
                } else {
                    vec![ViewAction::OpenWindow(WindowSurfaceId::Hotkeys)]
                }
            }
            ids::HARDWARE_DIAGNOSTICS => {
                if self.embedded_width_dip.is_some() {
                    vec![ViewAction::SelectSettingsSubTab(
                        crate::views::dashboard::SettingsSubTab::Diagnostics,
                    )]
                } else {
                    vec![ViewAction::OpenWindow(WindowSurfaceId::Diagnostics)]
                }
            }
            ids::CHECK_UPDATES => vec![ViewAction::CheckForUpdates],
            ids::QUIT => vec![ViewAction::QuitApplication],
            _ => Vec::new(),
        }
    }

    fn handle_mouse_wheel(&mut self, pt: DipPoint, delta_notches: f32, ctx: &ViewContext) -> bool {
        if let Some(key) = self.popup.open_key() {
            let (win_size, l) = self.compute_layout(ctx, ctx.max_work_height_dip);
            let (popup, _, _) = self.compute_popup(key, &l, win_size, ctx, self.popup.scroll_y);
            if popup.rect.contains(pt) && popup.max_scroll() > 0.5 {
                return self.popup.scroll_by(&popup, delta_notches);
            }
            self.sync_motion_allowed(ctx);
            self.popup
                .dismiss(&mut self.motion, SETTINGS_POPUP_NODE_BASE, Instant::now());
            return true;
        }
        let frame = self.build_frame(ctx, ctx.max_work_height_dip);
        frame.scroll_by_wheel(&mut self.scroll, pt, delta_notches)
    }

    fn handle_key_down(&mut self, _key: u16, _ctx: &ViewContext) -> Vec<ViewAction> {
        Vec::new()
    }

    fn poll_pending(&mut self, now: Instant) -> Vec<ViewAction> {
        let _ = self.motion.tick(now);
        self.popup
            .clear_settled(&self.motion, SETTINGS_POPUP_NODE_BASE);
        Vec::new()
    }

    fn next_deadline(&self) -> Option<Instant> {
        self.motion.next_deadline(Instant::now())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use preysense_i18n::Locale;
    use preysense_ui::theme::ThemeTokens;

    #[test]
    fn settings_window_matches_spec_and_emits_toggle_slider_and_footer_actions() {
        let ctx = ViewContext::new(
            WindowSurfaceId::Settings,
            ThemeTokens::default(),
            Locale::EnUs,
        );
        assert_eq!(ctx.spec.width_dip, 480);
        assert!(ctx.spec.show_in_taskbar);
        assert_eq!(ctx.spec.automation_id, "Settings.Window");

        let mut view = SettingsWindowView::default();
        let frame = view.build_frame(&ctx, 1000.0);
        for aid in [
            "Settings.RunOnStartup",
            ids::UPDATE_FREQUENCY,
            ids::PERSONALIZATION,
            ids::HOTKEYS,
            ids::HARDWARE_DIAGNOSTICS,
            ids::CHECK_UPDATES,
            ids::QUIT,
        ] {
            assert!(frame.find_control(aid).is_some(), "missing {aid}");
        }
        for removed in [
            "Settings.StartMinimized",
            "Settings.MinimizeToTray",
            "Settings.BatteryAutoRefresh",
            "Settings.AcAutoRefresh",
            "Settings.DebugLogging",
            "Settings.ExportConfig",
            "Settings.ResetConfig",
            "Settings.BatteryChargeLimit",
            ids::USB_CHARGING_SLIDER,
        ] {
            assert!(
                frame.find_control(removed).is_none(),
                "removed control still present: {removed}"
            );
        }

        // Toggle Run on Startup.
        let run_rect = frame.find_control("Settings.RunOnStartup").unwrap().rect;
        let pt = DipPoint::new(run_rect.center_x(), run_rect.center_y());
        let _ = view.handle_pointer_down(pt, MouseButton::Left, &ctx);
        assert_eq!(
            view.handle_pointer_up(pt, MouseButton::Left, &ctx),
            vec![ViewAction::SetRunOnStartup(true)]
        );

        // Click Quit footer button.
        let q = frame.find_control(ids::QUIT).unwrap().rect;
        let qp = DipPoint::new(q.center_x(), q.center_y());
        let _ = view.handle_pointer_down(qp, MouseButton::Left, &ctx);
        assert_eq!(
            view.handle_pointer_up(qp, MouseButton::Left, &ctx),
            vec![ViewAction::QuitApplication]
        );

        // Entire navigation row (not just the right chevron) is clickable and matches STANDARD_ACTION_HEIGHT.
        view.ignore_os_reduced_motion = true;
        for (aid, target) in [
            (ids::PERSONALIZATION, WindowSurfaceId::Personalization),
            (ids::HOTKEYS, WindowSurfaceId::Hotkeys),
            (ids::HARDWARE_DIAGNOSTICS, WindowSurfaceId::Diagnostics),
        ] {
            let r = frame.find_control(aid).unwrap().rect;
            assert_eq!(r.height, SpacingTokens::STANDARD_ACTION_HEIGHT);
            let left_pt = DipPoint::new(r.x + 20.0, r.center_y());
            assert!(view.handle_pointer_move(left_pt, &ctx));
            let background = TrackKey::new(hash_control_id(aid), AnimatedProperty::Background);
            assert!(view.motion.current_color(background).is_some());
            view.cancel_pointer();
            assert!(view.motion.current_color(background).is_none());
            let _ = view.handle_pointer_down(left_pt, MouseButton::Left, &ctx);
            assert_eq!(
                view.handle_pointer_up(left_pt, MouseButton::Left, &ctx),
                vec![ViewAction::OpenWindow(target)]
            );
        }

        // At clamped work-area height (shorter than full natural height), footer hit-testing matches clamped frame.
        let mut clamped_ctx = ctx.clone();
        clamped_ctx.max_work_height_dip = 300.0;
        let clamped_frame = view.build_frame(&clamped_ctx, clamped_ctx.max_work_height_dip);
        assert_eq!(clamped_frame.window_size.height, 300.0);
        let cq = clamped_frame.find_control(ids::QUIT).unwrap().rect;
        let cqp = DipPoint::new(cq.center_x(), cq.center_y());
        assert!(!view.handle_mouse_wheel(cqp, -1.0, &clamped_ctx));
        let _ = view.handle_pointer_down(cqp, MouseButton::Left, &clamped_ctx);
        assert_eq!(
            view.handle_pointer_up(cqp, MouseButton::Left, &clamped_ctx),
            vec![ViewAction::QuitApplication]
        );

        // Language lives exclusively in Personalization, not Settings.
        assert!(
            frame
                .find_control(crate::automation_ids::personalization::LANGUAGE)
                .is_none()
        );
    }

    #[test]
    fn settings_has_single_auto_refresh_contract_and_disabled_controls_reject_input() {
        let ctx = ViewContext::new(
            WindowSurfaceId::Settings,
            ThemeTokens::default(),
            Locale::EnUs,
        );
        let default_snap = SettingsSnapshot::default();
        let mut view = SettingsWindowView::new(SettingsSnapshot {
            can_change_run_on_startup: false,
            lcd_overdrive_available: true,
            can_change_lcd_overdrive: false,
            ..default_snap
        });
        let frame = view.build_frame(&ctx, 1000.0);
        assert!(frame.find_control("Settings.BatteryAutoRefresh").is_none());
        assert!(frame.find_control("Settings.AcAutoRefresh").is_none());

        for disabled_id in ["Settings.RunOnStartup", "Settings.LcdOverdrive"] {
            let ctrl = frame.find_control(disabled_id).unwrap();
            assert!(!ctrl.is_enabled, "{disabled_id} should be disabled");
            let pt = DipPoint::new(ctrl.rect.center_x(), ctrl.rect.center_y());
            assert!(!view.handle_pointer_move(pt, &ctx));
            assert!(
                view.handle_pointer_down(pt, MouseButton::Left, &ctx)
                    .is_empty()
            );
            assert!(view.pressed_id.is_none());
            assert!(
                view.handle_pointer_up(pt, MouseButton::Left, &ctx)
                    .is_empty()
            );
        }
    }

    #[test]
    fn settings_switch_click_and_rollback_immediately_drive_switch_spring() {
        let ctx = ViewContext::new(
            WindowSurfaceId::Settings,
            ThemeTokens::default(),
            Locale::EnUs,
        );
        let mut view = SettingsWindowView {
            ignore_os_reduced_motion: true,
            ..Default::default()
        };
        view.motion.set_animations_allowed(true);
        let frame = view.build_frame(&ctx, 1000.0);
        let run_rect = frame.find_control("Settings.RunOnStartup").unwrap().rect;
        let pt = DipPoint::new(run_rect.center_x(), run_rect.center_y());
        let nid = hash_control_id("Settings.RunOnStartup");

        // Hover seeds an inactive spring at checked=false (0.0).
        let _ = view.handle_pointer_move(pt, &ctx);
        assert_eq!(view.motion.switch_visual(nid, false, false, false).pos, 0.0);

        // Click immediately redirects the live spring toward checked=true (1.0).
        let _ = view.handle_pointer_down(pt, MouseButton::Left, &ctx);
        let actions = view.handle_pointer_up(pt, MouseButton::Left, &ctx);
        assert_eq!(actions, vec![ViewAction::SetRunOnStartup(true)]);
        assert_eq!(
            view.motion.switch_visual(nid, true, false, false).target,
            1.0
        );
        assert!(view.motion.has_active());

        // Rollback via set_snapshot redirects back toward 0.0.
        view.set_snapshot(SettingsSnapshot {
            run_on_startup: false,
            ..Default::default()
        });
        assert_eq!(
            view.motion.switch_visual(nid, false, false, false).target,
            0.0
        );
    }

    #[test]
    fn embedded_settings_hides_nav_links_and_exposes_battery_charge_limit() {
        let ctx = ViewContext::new(
            WindowSurfaceId::Settings,
            ThemeTokens::default(),
            Locale::EnUs,
        );
        let mut view = SettingsWindowView::new(SettingsSnapshot {
            battery_charge_limit_available: true,
            battery_charge_limit_enabled: false,
            can_change_battery_charge_limit: true,
            ..Default::default()
        });
        view.embedded_width_dip = Some(880.0);
        let frame = view.build_frame(&ctx, 640.0);
        assert!(frame.find_control(ids::PERSONALIZATION).is_none());
        assert!(frame.find_control(ids::HOTKEYS).is_none());
        assert!(frame.find_control(ids::HARDWARE_DIAGNOSTICS).is_none());

        let limit_rect = frame
            .find_control("Settings.BatteryChargeLimit")
            .expect("80% Charge Limit toggle")
            .rect;
        let pt = DipPoint::new(limit_rect.center_x(), limit_rect.center_y());
        let _ = view.handle_pointer_down(pt, MouseButton::Left, &ctx);
        assert_eq!(
            view.handle_pointer_up(pt, MouseButton::Left, &ctx),
            vec![ViewAction::SetBatteryChargeLimit(true)]
        );
        // Clicking 100% while 80% is active must dispatch SetBatteryChargeLimit(false).
        let _ = view.handle_pointer_down(pt, MouseButton::Left, &ctx);
        assert_eq!(
            view.handle_pointer_up(pt, MouseButton::Left, &ctx),
            vec![ViewAction::SetBatteryChargeLimit(false)]
        );
    }
}
