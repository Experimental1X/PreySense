//! `Dashboard.Window` native Direct2D view — PredatorSense V5.0+ desktop workspace:
//! - Wide obsidian/carbon shell (`1080×680` DIP default, clamped cleanly to monitor work area on HiDPI).
//! - Custom top bar: Predator emblem + `PREDATORSENSE` wordmark, live AC/Battery badge, minimize-to-tray, and close.
//! - Left vertical navigation rail: `Home`, `Scenario`, `Pulsar Lighting`, `Monitoring`, `Games`, `Settings`.
//! - Home workspace: Scenario / Operating Mode strip, live CPU & GPU Direct2D radial arc gauges,
//!   Quick Fan Control card (`Auto / Max / Custom` + live CPU & GPU 0–100% sliders),
//!   System Controls row (GPU Mode tiles + Display refresh selector), and Battery status bar.

use core::f32::consts::PI;
use std::time::Instant;

use preysense_contracts::{
    FanControlMode, GpuModeTile, PowerMode, PowerSourceKind, TemperatureUnit,
};
use preysense_core::display::{DisplayTarget, DisplayWriteBlock};
use preysense_i18n::{EM_DASH, StringKey};
use preysense_ui::controls::{
    BatteryMeterState, Button, CompactModeTile, DropdownPopup, DropdownPopupState,
    InteractionState, OdometerState, ScrollViewState, SettingSliderRow, ThemedIcon,
};
use preysense_ui::dpi::{DipPoint, DipRect, DipSize};
use preysense_ui::motion::{
    AnimatedProperty, DURATION_HOVER, DURATION_PRESS, DURATION_SELECTION, Easing, MotionEngine,
    TrackKey, client_area_animations_enabled,
};
use preysense_ui::renderer::{
    Canvas, RenderError, TextAlign, TextFormatKey, TextWeight, VerticalAlign,
};
use preysense_ui::theme::{RadiiTokens, Rgba, SpacingTokens, ThemeTokens, TypographyTokens};
use preysense_ui::window::MouseButton;

use crate::automation_ids::dashboard as ids;
use crate::dashboard_view_state::{DASHBOARD_GPU_TILE_ORDER, DASHBOARD_NAV_GRID};
use crate::formatting::{format_rpm, format_signed_watts, format_temperature};
use crate::services::display_platform::{ActiveDisplaySummary, manual_write_block};
use crate::window_specs::WindowSurfaceId;

use super::common::{
    ControlRecord, NativeView, ViewAction, ViewContext, ViewFrame, draw_scrollbar_if_needed,
    draw_wrapped_text, gpu_tile_icon, gpu_tile_label_key, power_mode_icon, power_mode_label_key,
    push_popup_item_controls,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatteryCardState {
    Charging,
    Discharging,
    DischargingOnAc,
    Idle,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DashboardRailTab {
    #[default]
    Home,
    Scenario,
}

// PredatorSense V5.0+ obsidian/carbon + cyan palette.
const V5_BASE_BG: Rgba = Rgba::from_rgb(0x0B, 0x0E, 0x14);
const V5_TOPBAR_BG: Rgba = Rgba::from_rgb(0x0D, 0x11, 0x19);
const V5_RAIL_BG: Rgba = Rgba::from_rgb(0x0E, 0x13, 0x1C);
const V5_CARD_BG: Rgba = Rgba::from_rgb(0x13, 0x19, 0x26);
const V5_CARD_ELEVATED: Rgba = Rgba::from_rgb(0x18, 0x20, 0x30);
const V5_BORDER: Rgba = Rgba::from_rgb(0x1D, 0x26, 0x38);
const V5_TILE_BG: Rgba = Rgba::from_rgb(0x17, 0x1F, 0x2E);
const V5_TILE_HOVER: Rgba = Rgba::from_rgb(0x20, 0x2B, 0x3F);
const V5_TILE_PRESSED: Rgba = Rgba::from_rgb(0x0F, 0x15, 0x21);
const V5_TILE_DISABLED: Rgba = Rgba::from_rgb(0x10, 0x14, 0x1D);
const V5_CYAN: Rgba = Rgba::from_rgb(0x00, 0xD4, 0xFF);
const V5_TURBO_RED: Rgba = Rgba::from_rgb(0xFF, 0x33, 0x4B);
const V5_PERF_AMBER: Rgba = Rgba::from_rgb(0xFF, 0x9F, 0x1C);
const V5_ECO_GREEN: Rgba = Rgba::from_rgb(0x10, 0xD9, 0x8A);
const V5_QUIET_BLUE: Rgba = Rgba::from_rgb(0x38, 0xBD, 0xF8);
const V5_TEXT_PRIMARY: Rgba = Rgba::from_rgb(0xF1, 0xF5, 0xF9);
const V5_TEXT_SECONDARY: Rgba = Rgba::from_rgb(0x94, 0xA3, 0xB8);
const V5_TEXT_MUTED: Rgba = Rgba::from_rgb(0x52, 0x60, 0x76);

const TOPBAR_HEIGHT: f32 = 44.0;
const RAIL_ITEM_HOME: &str = "Dashboard.Nav.Home";
const RAIL_ITEM_SCENARIO: &str = "Dashboard.Nav.Scenario";
const TOPBAR_MINIMIZE_ID: &str = "BtnMinimize";
const TOPBAR_POWER_BADGE_ID: &str = "Dashboard.PowerBadge";
const FAN_MODE_AUTO_ID: &str = "Dashboard.Fan.Auto";
const FAN_MODE_MAX_ID: &str = "Dashboard.Fan.Max";
const FAN_MODE_CUSTOM_ID: &str = "Dashboard.Fan.Custom";
const FAN_CPU_SLIDER_ID: &str = "Dashboard.Fan.CpuBoost";
const FAN_GPU_SLIDER_ID: &str = "Dashboard.Fan.GpuBoost";
const BATTERY_DETAILS_PILL_BG_KEY: &str = "Dashboard.BatteryDetailsPill";
const TRACK_MODE_INDICATOR: u64 = 0x1001;
const TRACK_GPU_INDICATOR: u64 = 0x1002;
const DASHBOARD_POPUP_NODE_BASE: u64 = 0x1010;
const NODE_CPU_SLIDER: u64 = 0x10A1;
const NODE_GPU_SLIDER: u64 = 0x10A2;
const POPUP_KEY_REFRESH: usize = 0;
const POPUP_KEY_DISPLAY: usize = 1;

fn format_pill_temperature(celsius: Option<f64>, unit: TemperatureUnit) -> String {
    format_temperature(celsius, unit, false)
}

fn mode_accent(mode: PowerMode) -> Rgba {
    match mode {
        PowerMode::Turbo => V5_TURBO_RED,
        PowerMode::Performance => V5_PERF_AMBER,
        PowerMode::Eco => V5_ECO_GREEN,
        PowerMode::Quiet => V5_QUIET_BLUE,
        PowerMode::Balanced => V5_CYAN,
    }
}

fn v5_control_theme(base: &ThemeTokens, accent: Rgba) -> ThemeTokens {
    let mut t = base.clone();
    t.is_light = false;
    t.window_shell_bg = V5_BASE_BG;
    t.window_host_bg = V5_BASE_BG;
    t.card_bg = V5_CARD_BG;
    t.elevated_card_bg = V5_CARD_ELEVATED;
    t.text_primary = V5_TEXT_PRIMARY;
    t.text_secondary = V5_TEXT_SECONDARY;
    t.text_muted = V5_TEXT_MUTED;
    t.icon_foreground = V5_TEXT_SECONDARY;
    t.accent = accent;
    t.accent_subtle = accent.with_alpha(40);
    t.accent_muted = accent.with_alpha(120);
    t.control_focused_border = accent;
    t.control_active = accent.with_alpha(38);
    t.control_selected = V5_CARD_ELEVATED;
    t.control_selected_border = accent;
    t.button_main = V5_TILE_BG;
    t.button_second = V5_TILE_PRESSED;
    t.button_hover = V5_TILE_HOVER;
    t.disabled_control = V5_TILE_DISABLED;
    t.control_track = V5_BORDER;
    t.control_track_fill = accent;
    t.control_thumb = V5_TEXT_PRIMARY;
    t.control_thumb_hover = Rgba::WHITE;
    t.control_thumb_pressed = accent;
    t.control_thumb_border = accent;
    t.separator = V5_BORDER;
    t.border_main = V5_BORDER;
    t.border_subtle = V5_BORDER;
    t.popup_bg = V5_CARD_ELEVATED;
    t.popup_border = V5_BORDER;
    t.popup_item_hover = V5_TILE_HOVER;
    t.popup_item_selected = accent.with_alpha(48);
    t.success_text = V5_ECO_GREEN;
    t.warning_text = V5_PERF_AMBER;
    t.danger = V5_TURBO_RED;
    t
}

#[derive(Debug, Clone)]
pub struct DashboardSnapshot {
    pub active_mode: PowerMode,
    pub supported_modes: Vec<PowerMode>,
    pub available_modes: Vec<PowerMode>,
    pub cpu_temp_c: Option<f64>,
    pub cpu_power_watts: Option<f64>,
    pub cpu_rpm: Option<u32>,

    pub show_gpu_mode_section: bool,
    pub active_gpu_tile: Option<GpuModeTile>,
    pub enabled_gpu_tiles: Vec<GpuModeTile>,
    pub gpu_temp_c: Option<f64>,
    pub gpu_power_watts: Option<f64>,
    pub gpu_rpm: Option<u32>,

    pub active_adapter_name: Option<String>,
    pub displays: Vec<String>,
    /// Identified display targets parallel to `displays`.
    pub display_targets: Vec<DisplayTarget>,
    /// Selection ids parallel to `display_targets`, emitted by `ViewAction::SelectDisplay`.
    pub display_ids: Vec<String>,
    pub selected_display_index: usize,
    pub show_auto_refresh: bool,
    pub auto_refresh_enabled: bool,
    pub refresh_rates_hz: Vec<u32>,
    pub selected_refresh_rate_hz: Option<u32>,
    pub display_status: Option<String>,

    pub battery_percent: Option<u8>,
    pub battery_power_watts: Option<f64>,
    pub power_source: PowerSourceKind,
    pub usb_c_pd_active: bool,
    pub battery_state: BatteryCardState,
    pub temperature_unit: TemperatureUnit,
    pub update_available: bool,

    pub fan_mode: FanControlMode,
    pub cpu_boost_percent: u8,
    pub gpu_boost_percent: u8,
    pub fan_controls_enabled: bool,
}

impl Default for DashboardSnapshot {
    fn default() -> Self {
        Self {
            active_mode: PowerMode::Balanced,
            supported_modes: PowerMode::ALL.to_vec(),
            available_modes: PowerMode::ALL.to_vec(),
            cpu_temp_c: None,
            cpu_power_watts: None,
            cpu_rpm: None,
            show_gpu_mode_section: true,
            active_gpu_tile: Some(GpuModeTile::Optimus),
            enabled_gpu_tiles: DASHBOARD_GPU_TILE_ORDER.to_vec(),
            gpu_temp_c: None,
            gpu_power_watts: None,
            gpu_rpm: None,
            active_adapter_name: None,
            displays: Vec::new(),
            display_targets: Vec::new(),
            display_ids: Vec::new(),
            selected_display_index: 0,
            show_auto_refresh: true,
            auto_refresh_enabled: false,
            refresh_rates_hz: Vec::new(),
            selected_refresh_rate_hz: None,
            display_status: None,
            battery_percent: None,
            battery_power_watts: None,
            power_source: PowerSourceKind::Unknown,
            usb_c_pd_active: false,
            battery_state: BatteryCardState::Unavailable,
            temperature_unit: TemperatureUnit::Celsius,
            update_available: false,
            fan_mode: FanControlMode::Auto,
            cpu_boost_percent: 50,
            gpu_boost_percent: 50,
            fan_controls_enabled: true,
        }
    }
}

impl DashboardSnapshot {
    /// Fills the Display section from `summary` and returns the canonical id of the
    /// selected display. `preview_refresh_hz` is shown only when the preferred
    /// `selected_display_id` is still the selected, writable display.
    pub fn apply_display_summary(
        &mut self,
        summary: &ActiveDisplaySummary,
        selected_display_id: &str,
        preview_refresh_hz: Option<u32>,
    ) -> Option<String> {
        self.displays.clear();
        self.display_targets.clear();
        self.display_ids.clear();
        self.selected_display_index = 0;
        let selection = summary.resolve_selection(selected_display_id);
        for (i, target) in summary.targets.iter().enumerate() {
            let Some(id) = summary.display_id(i) else {
                continue;
            };
            if selection.is_some_and(|(sel, _)| sel == i) {
                self.selected_display_index = self.display_targets.len();
            }
            self.displays.push(target.name.clone().unwrap_or_default());
            self.display_targets.push(target.clone());
            self.display_ids.push(id.to_owned());
        }
        let preview = selection
            .filter(|(_, id)| id.eq_ignore_ascii_case(selected_display_id))
            .and(preview_refresh_hz);
        self.sync_selected_display(preview);
        selection.map(|(_, id)| id.to_owned())
    }

    fn selected_display_target(&self) -> Option<&DisplayTarget> {
        self.display_targets.get(self.selected_display_index)
    }

    fn sync_selected_display(&mut self, preview_refresh_hz: Option<u32>) {
        let Some(target) = self.selected_display_target() else {
            self.active_adapter_name = None;
            self.show_auto_refresh = false;
            self.refresh_rates_hz.clear();
            self.selected_refresh_rate_hz = None;
            return;
        };
        let writable = manual_write_block(target) == DisplayWriteBlock::None;
        let adapter = target.gpu_name.clone();
        let internal = target.is_internal;
        let rates = if writable {
            target.compatible_rates.clone()
        } else {
            Vec::new()
        };
        let current = (target.current_rate > 1).then_some(target.current_rate);
        let preview = preview_refresh_hz.filter(|hz| rates.contains(hz));
        self.active_adapter_name = adapter;
        self.show_auto_refresh = internal;
        self.refresh_rates_hz = rates;
        self.selected_refresh_rate_hz = preview.or(current);
    }

    fn display_label(&self, index: usize, ctx: &ViewContext) -> Option<String> {
        let label = self.displays.get(index)?;
        if label.is_empty()
            && let Some(target) = self.display_targets.get(index)
        {
            let key = if target.is_internal {
                StringKey::Display_BuiltInDisplay
            } else {
                StringKey::Display_ExternalMonitor
            };
            return Some(ctx.tr(key).to_owned());
        }
        Some(label.clone())
    }

    fn display_block_key(&self) -> Option<StringKey> {
        match manual_write_block(self.selected_display_target()?) {
            DisplayWriteBlock::None => None,
            DisplayWriteBlock::SharedSource => Some(StringKey::Display_SharedSource),
            DisplayWriteBlock::IdentityUnavailable => Some(StringKey::Display_IdentityUnavailable),
            DisplayWriteBlock::ModeUnavailable => Some(StringKey::Display_RatesUnavailable),
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct RailEntry {
    id: &'static str,
    icon: &'static str,
    rect: DipRect,
    tab: Option<DashboardRailTab>,
    opens_window: Option<WindowSurfaceId>,
}

#[derive(Debug)]
struct DashboardLayout {
    topbar_rect: DipRect,
    power_badge_rect: DipRect,
    minimize_rect: DipRect,
    close_rect: DipRect,
    rail_rect: DipRect,
    rail_items: [RailEntry; 6],
    rail_status_rect: DipRect,
    scroll_viewport: DipRect,
    content_height: f32,

    // Scenario / Operating Mode card (shared by Home and Scenario tabs)
    perf_card: DipRect,
    perf_header: DipRect,
    mode_rects: Vec<(PowerMode, DipRect)>,

    // Telemetry gauges (Home tab)
    telemetry_card: Option<DipRect>,
    telemetry_header: DipRect,
    cpu_gauge_rect: DipRect,
    gpu_gauge_rect: DipRect,

    // Quick Fan Control card (Home and Scenario tabs)
    fan_card: DipRect,
    fan_header: DipRect,
    tuning_btn_rect: Option<DipRect>,
    fan_mode_rects: [(FanControlMode, &'static str, DipRect); 3],
    cpu_slider_header: DipRect,
    cpu_slider_track: DipRect,
    gpu_slider_header: DipRect,
    gpu_slider_track: DipRect,

    // Scenario Advanced Tuning card (Scenario tab)
    scenario_tuning_card: Option<DipRect>,
    scenario_tuning_btn: Option<DipRect>,

    // GPU Mode + Display row (Home tab)
    gpu_card: Option<DipRect>,
    gpu_header: DipRect,
    gpu_rects: Vec<(GpuModeTile, DipRect)>,
    display_card: Option<DipRect>,
    display_header: DipRect,
    display_selector_rect: Option<DipRect>,
    auto_refresh_rect: Option<DipRect>,
    refresh_combo_rect: DipRect,

    // Battery bar (Home tab)
    battery_rect: Option<DipRect>,
}

fn hash_control_id(id: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in id.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

fn tile_target_bg(state: InteractionState, accent: Rgba) -> Rgba {
    if state.disabled {
        V5_TILE_DISABLED
    } else if state.pressed {
        V5_TILE_PRESSED
    } else if state.hovered {
        Rgba::lerp_transition(V5_TILE_HOVER, accent, 0.14)
    } else {
        V5_TILE_BG
    }
}

fn battery_card_target_colors(state: InteractionState) -> (Rgba, Rgba, Rgba) {
    if state.pressed {
        (
            Rgba::lerp_transition(V5_CARD_BG, V5_TILE_PRESSED, 0.55),
            V5_TILE_PRESSED,
            V5_TEXT_PRIMARY,
        )
    } else if state.hovered {
        (
            Rgba::lerp_transition(V5_CARD_BG, V5_TILE_HOVER, 0.40),
            V5_TILE_HOVER,
            V5_CYAN,
        )
    } else {
        (V5_CARD_BG, V5_TILE_BG, V5_TEXT_SECONDARY)
    }
}

fn dropdown_popup(
    anchor: DipRect,
    min_width: f32,
    item_count: usize,
    win_size: DipSize,
    scroll_y: f32,
) -> DropdownPopup {
    DropdownPopup::compute(
        anchor,
        DipRect::new(0.0, 0.0, win_size.width, win_size.height),
        TOPBAR_HEIGHT,
        min_width,
        item_count,
        scroll_y,
    )
}

#[derive(Debug)]
pub struct DashboardView {
    pub snapshot: DashboardSnapshot,
    active_tab: DashboardRailTab,
    cpu_boost_slider: SettingSliderRow,
    gpu_boost_slider: SettingSliderRow,
    dragging_slider: Option<bool>,
    scroll: ScrollViewState,
    hovered_id: Option<String>,
    pressed_id: Option<String>,
    focused_index: Option<usize>,
    refresh_dropdown_open: bool,
    display_dropdown_open: bool,
    popup: DropdownPopupState,
    motion: MotionEngine,
    last_mode: PowerMode,
    last_gpu_tile: Option<GpuModeTile>,
    prev_mode_ul_x: Option<f32>,
    prev_gpu_ul_x: Option<f32>,
    cached_mode_ul_xs: std::cell::RefCell<Vec<(PowerMode, f32)>>,
    cached_gpu_ul_xs: std::cell::RefCell<Vec<(GpuModeTile, f32)>>,
    odometer: OdometerState,
    battery_meter: BatteryMeterState,
    last_locale: preysense_i18n::Locale,
}

impl Default for DashboardView {
    fn default() -> Self {
        Self::new(DashboardSnapshot::default())
    }
}

impl DashboardView {
    pub fn new(snapshot: DashboardSnapshot) -> Self {
        let last_mode = snapshot.active_mode;
        let last_gpu_tile = snapshot.active_gpu_tile;
        let mut cpu_boost_slider =
            SettingSliderRow::new("", 0.0, 100.0, f64::from(snapshot.cpu_boost_percent));
        cpu_boost_slider.unit = "%".to_string();
        cpu_boost_slider.drag_snap_step = 1.0;
        cpu_boost_slider.small_change = 5.0;
        cpu_boost_slider.large_change = 10.0;
        cpu_boost_slider.step_increment = 5.0;
        cpu_boost_slider.automation_id = FAN_CPU_SLIDER_ID.to_string();

        let mut gpu_boost_slider =
            SettingSliderRow::new("", 0.0, 100.0, f64::from(snapshot.gpu_boost_percent));
        gpu_boost_slider.unit = "%".to_string();
        gpu_boost_slider.drag_snap_step = 1.0;
        gpu_boost_slider.small_change = 5.0;
        gpu_boost_slider.large_change = 10.0;
        gpu_boost_slider.step_increment = 5.0;
        gpu_boost_slider.automation_id = FAN_GPU_SLIDER_ID.to_string();

        Self {
            snapshot,
            active_tab: DashboardRailTab::Home,
            cpu_boost_slider,
            gpu_boost_slider,
            dragging_slider: None,
            scroll: ScrollViewState::default(),
            hovered_id: None,
            pressed_id: None,
            focused_index: None,
            refresh_dropdown_open: false,
            display_dropdown_open: false,
            popup: DropdownPopupState::default(),
            motion: MotionEngine::default(),
            last_mode,
            last_gpu_tile,
            prev_mode_ul_x: None,
            prev_gpu_ul_x: None,
            cached_mode_ul_xs: std::cell::RefCell::new(Vec::new()),
            cached_gpu_ul_xs: std::cell::RefCell::new(Vec::new()),
            odometer: OdometerState::new(client_area_animations_enabled()),
            battery_meter: BatteryMeterState::new(0x1090),
            last_locale: preysense_i18n::Locale::EnUs,
        }
    }

    pub fn set_locale(&mut self, locale: preysense_i18n::Locale) {
        if self.last_locale != locale {
            self.last_locale = locale;
            self.odometer.clear();
        }
    }

    pub fn set_active_tab(&mut self, tab: DashboardRailTab) {
        if self.active_tab != tab {
            self.active_tab = tab;
            self.scroll.scroll_y = 0.0;
            self.refresh_dropdown_open = false;
            self.display_dropdown_open = false;
            self.popup = DropdownPopupState::default();
        }
    }

    pub fn active_tab(&self) -> DashboardRailTab {
        self.active_tab
    }

    fn sync_odometer(&mut self, now: Instant) {
        const ODOM_CPU_TEMP: u64 = 1;
        const ODOM_CPU_RPM: u64 = 2;
        const ODOM_GPU_TEMP: u64 = 3;
        const ODOM_GPU_RPM: u64 = 4;
        const ODOM_BATT_PCT: u64 = 5;
        const ODOM_BATT_WATTS: u64 = 6;
        const ODOM_CPU_POWER: u64 = 7;
        const ODOM_GPU_POWER: u64 = 8;
        let cpu_temp =
            format_pill_temperature(self.snapshot.cpu_temp_c, self.snapshot.temperature_unit);
        let cpu_power_val = self
            .snapshot
            .cpu_power_watts
            .filter(|v| v.is_finite() && *v >= 0.0);
        let cpu_power = preysense_i18n::format_watts(self.last_locale, cpu_power_val);
        let cpu_rpm = format_rpm(self.snapshot.cpu_rpm);
        let gpu_temp =
            format_pill_temperature(self.snapshot.gpu_temp_c, self.snapshot.temperature_unit);
        let gpu_power_val = self
            .snapshot
            .gpu_power_watts
            .filter(|v| v.is_finite() && *v >= 0.0);
        let gpu_power = preysense_i18n::format_watts(self.last_locale, gpu_power_val);
        let gpu_rpm = format_rpm(self.snapshot.gpu_rpm);
        let batt_pct = self
            .snapshot
            .battery_percent
            .map(|p| format!("{}%", p.min(100)))
            .unwrap_or_else(|| EM_DASH.to_string());
        let batt_watts = format_signed_watts(self.last_locale, self.snapshot.battery_power_watts);
        self.odometer
            .update(ODOM_CPU_TEMP, &cpu_temp, self.snapshot.cpu_temp_c, now);
        self.odometer
            .update(ODOM_CPU_POWER, &cpu_power, cpu_power_val, now);
        self.odometer.update(
            ODOM_CPU_RPM,
            &cpu_rpm,
            self.snapshot.cpu_rpm.map(f64::from),
            now,
        );
        self.odometer
            .update(ODOM_GPU_TEMP, &gpu_temp, self.snapshot.gpu_temp_c, now);
        self.odometer
            .update(ODOM_GPU_POWER, &gpu_power, gpu_power_val, now);
        self.odometer.update(
            ODOM_GPU_RPM,
            &gpu_rpm,
            self.snapshot.gpu_rpm.map(f64::from),
            now,
        );
        self.odometer.update(
            ODOM_BATT_PCT,
            &batt_pct,
            self.snapshot.battery_percent.map(f64::from),
            now,
        );
        self.odometer.update(
            ODOM_BATT_WATTS,
            &batt_watts,
            self.snapshot.battery_power_watts,
            now,
        );
        self.battery_meter.sync_percent(
            &mut self.motion,
            self.snapshot.battery_percent.map(|p| p as f32),
            now,
        );
    }

    pub fn set_snapshot(&mut self, snapshot: DashboardSnapshot) {
        let mode_changed = snapshot.active_mode != self.last_mode;
        let gpu_changed = snapshot.active_gpu_tile != self.last_gpu_tile;
        if mode_changed {
            self.last_mode = snapshot.active_mode;
        }
        if gpu_changed {
            self.last_gpu_tile = snapshot.active_gpu_tile;
        }
        self.snapshot = snapshot;
        if self.dragging_slider.is_none() {
            self.cpu_boost_slider
                .set_value_from_code(f64::from(self.snapshot.cpu_boost_percent));
            self.gpu_boost_slider
                .set_value_from_code(f64::from(self.snapshot.gpu_boost_percent));
        }
        let now = Instant::now();
        self.sync_odometer(now);
        if let Some((_, target_x)) = self
            .cached_mode_ul_xs
            .borrow()
            .iter()
            .find(|(m, _)| *m == self.snapshot.active_mode)
            .copied()
        {
            if mode_changed && let Some(prev_x) = self.prev_mode_ul_x {
                self.motion.start_float(
                    TrackKey::new(TRACK_MODE_INDICATOR, AnimatedProperty::SelectionUnderline),
                    prev_x,
                    target_x,
                    DURATION_SELECTION,
                    Easing::EaseOut,
                    now,
                );
            }
            self.prev_mode_ul_x = Some(target_x);
        }
        if let Some(active_gpu) = self.snapshot.active_gpu_tile
            && let Some((_, target_x)) = self
                .cached_gpu_ul_xs
                .borrow()
                .iter()
                .find(|(g, _)| *g == active_gpu)
                .copied()
        {
            if gpu_changed && let Some(prev_x) = self.prev_gpu_ul_x {
                self.motion.start_float(
                    TrackKey::new(TRACK_GPU_INDICATOR, AnimatedProperty::SelectionUnderline),
                    prev_x,
                    target_x,
                    DURATION_SELECTION,
                    Easing::EaseOut,
                    now,
                );
            }
            self.prev_gpu_ul_x = Some(target_x);
        }
    }

    fn sync_motion_allowed(&mut self, ctx: &ViewContext) {
        let allowed = !ctx.reduced_motion && client_area_animations_enabled();
        self.motion.set_animations_allowed(allowed);
        self.odometer.set_animations_allowed(allowed);
        if self.last_locale != ctx.locale {
            self.last_locale = ctx.locale;
            self.odometer.clear();
        }
    }

    fn animate_control_bg(
        &mut self,
        id: &str,
        prev_state: InteractionState,
        next_state: InteractionState,
        duration: std::time::Duration,
        now: Instant,
    ) {
        if id == ids::BATTERY_DETAILS {
            let (from_card, from_strip, from_chev) = battery_card_target_colors(prev_state);
            let (to_card, to_strip, to_chev) = battery_card_target_colors(next_state);
            self.motion.start_color(
                TrackKey::new(hash_control_id(id), AnimatedProperty::Background),
                from_card,
                to_card,
                duration,
                Easing::EaseOut,
                now,
            );
            let pill_node = hash_control_id(BATTERY_DETAILS_PILL_BG_KEY);
            self.motion.start_color(
                TrackKey::new(pill_node, AnimatedProperty::Background),
                from_strip,
                to_strip,
                duration,
                Easing::EaseOut,
                now,
            );
            self.motion.start_color(
                TrackKey::new(pill_node, AnimatedProperty::Outline),
                from_chev,
                to_chev,
                duration,
                Easing::EaseOut,
                now,
            );
            return;
        }
        let accent = mode_accent(self.snapshot.active_mode);
        let from = tile_target_bg(prev_state, accent);
        let to = tile_target_bg(next_state, accent);
        self.motion.start_color(
            TrackKey::new(hash_control_id(id), AnimatedProperty::Background),
            from,
            to,
            duration,
            Easing::EaseOut,
            now,
        );
    }

    fn current_bg_override(&self, id: &str) -> Option<Rgba> {
        self.motion.current_color(TrackKey::new(
            hash_control_id(id),
            AnimatedProperty::Background,
        ))
    }

    fn select_display(&mut self, index: usize) -> Vec<ViewAction> {
        if self.snapshot.selected_display_index == index
            || index >= self.snapshot.display_targets.len()
        {
            return Vec::new();
        }
        let Some(id) = self
            .snapshot
            .display_ids
            .get(index)
            .filter(|id| !id.is_empty())
            .cloned()
        else {
            return Vec::new();
        };
        self.snapshot.selected_display_index = index;
        self.snapshot.sync_selected_display(None);
        vec![ViewAction::SelectDisplay(id)]
    }

    #[cfg(test)]
    pub(crate) fn set_refresh_dropdown_open(&mut self, open: bool) {
        self.refresh_dropdown_open = open && !self.snapshot.refresh_rates_hz.is_empty();
    }

    pub fn mode_automation_id(mode: PowerMode) -> &'static str {
        match mode {
            PowerMode::Eco => ids::MODE_ECO,
            PowerMode::Quiet => ids::MODE_QUIET,
            PowerMode::Balanced => ids::MODE_BALANCED,
            PowerMode::Performance => ids::MODE_PERFORMANCE,
            PowerMode::Turbo => ids::MODE_TURBO,
        }
    }

    pub fn gpu_automation_id(tile: GpuModeTile) -> &'static str {
        match tile {
            GpuModeTile::Auto => "BtnGpuAuto",
            GpuModeTile::Optimus => "BtnGpuOptimus",
            GpuModeTile::Dgpu => "BtnGpuDgpu",
            GpuModeTile::IgpuOnly => "BtnGpuIgpuOnly",
            GpuModeTile::DgpuOnly => "BtnGpuDgpuOnly",
        }
    }

    pub fn nav_automation_id(surface: WindowSurfaceId) -> &'static str {
        match surface {
            WindowSurfaceId::ModeSettings => ids::NAV_TUNING,
            WindowSurfaceId::Keyboard => ids::NAV_LIGHTING,
            WindowSurfaceId::Games => ids::NAV_GAMES,
            WindowSurfaceId::Metrics => ids::NAV_OVERLAY,
            WindowSurfaceId::Settings => ids::NAV_SETTINGS,
            _ => "BtnNavUnknown",
        }
    }

    fn rail_label(entry_id: &str, ctx: &ViewContext) -> String {
        match entry_id {
            RAIL_ITEM_HOME => "Home".to_string(),
            RAIL_ITEM_SCENARIO => "Scenario".to_string(),
            ids::NAV_LIGHTING => "Pulsar Lighting".to_string(),
            ids::NAV_OVERLAY => "Monitoring".to_string(),
            ids::NAV_GAMES => ctx.tr(StringKey::Games).to_string(),
            ids::NAV_SETTINGS => ctx.tr(StringKey::Settings).to_string(),
            _ => ctx.tr(StringKey::Settings).to_string(),
        }
    }

    fn state_for(&self, id: &str, enabled: bool) -> InteractionState {
        InteractionState {
            hovered: enabled && self.hovered_id.as_deref() == Some(id),
            pressed: enabled && self.pressed_id.as_deref() == Some(id),
            disabled: !enabled,
            keyboard_focused: false,
        }
    }

    fn refresh_popup(&self, layout: &DashboardLayout, win_size: DipSize) -> DropdownPopup {
        let labels: Vec<String> = self
            .snapshot
            .refresh_rates_hz
            .iter()
            .map(|hz| format!("{hz} Hz"))
            .collect();
        let min_w = layout.refresh_combo_rect.width;
        let max_w = (win_size.width - 24.0).max(min_w);
        let width = DropdownPopup::estimate_width(&labels, min_w, max_w);
        dropdown_popup(
            layout.refresh_combo_rect,
            width,
            labels.len(),
            win_size,
            self.popup.scroll_y,
        )
    }

    fn display_popup(
        &self,
        anchor: DipRect,
        win_size: DipSize,
        ctx: &ViewContext,
    ) -> DropdownPopup {
        let labels: Vec<String> = (0..self.snapshot.displays.len())
            .map(|i| self.snapshot.display_label(i, ctx).unwrap_or_default())
            .collect();
        let min_w = anchor.width.clamp(120.0, 220.0);
        let max_w = (win_size.width - 24.0).max(min_w);
        let width = DropdownPopup::estimate_width(&labels, min_w, max_w);
        dropdown_popup(anchor, width, labels.len(), win_size, self.popup.scroll_y)
    }

    fn draw_dropdown_popup(
        &self,
        canvas: &mut Canvas<'_>,
        popup: &DropdownPopup,
        items: &[(String, String, bool)],
        progress: f32,
        ctx: &ViewContext,
    ) -> Result<(), RenderError> {
        let labels: Vec<String> = items.iter().map(|(_, label, _)| label.clone()).collect();
        let selected = items.iter().position(|(_, _, sel)| *sel);
        let hovered = items
            .iter()
            .position(|(id, _, _)| self.hovered_id.as_deref() == Some(id.as_str()))
            .or(self.popup.hovered_index);
        let theme = v5_control_theme(&ctx.theme, mode_accent(self.snapshot.active_mode));
        popup.draw_animated(
            canvas,
            &theme,
            ctx.locale.code(),
            &labels,
            selected,
            hovered,
            progress,
        )
    }

    fn compute_layout(
        &self,
        ctx: &ViewContext,
        max_work_height_dip: f32,
    ) -> (DipSize, DashboardLayout) {
        let base_w = ctx.spec.width_dip as f32;
        let min_w = (ctx.spec.min_width_dip.unwrap_or(880) as f32).min(ctx.max_work_width_dip);
        let win_w = base_w.min(ctx.max_work_width_dip).max(min_w);
        let desired_h = ctx.spec.height_dip.unwrap_or(680) as f32;
        let win_h = desired_h
            .min(max_work_height_dip)
            .max(TOPBAR_HEIGHT + 160.0);
        let win_size = DipSize::new(win_w, win_h);

        let topbar_rect = DipRect::new(0.0, 0.0, win_w, TOPBAR_HEIGHT);
        let close_rect = DipRect::new(win_w - 40.0, 6.0, 32.0, 32.0);
        let minimize_rect = DipRect::new(close_rect.x - 38.0, 6.0, 32.0, 32.0);
        let power_badge_rect = DipRect::new(minimize_rect.x - 160.0, 9.0, 148.0, 26.0);

        let rail_w = if win_w < 960.0 { 168.0 } else { 192.0 };
        let rail_rect = DipRect::new(0.0, TOPBAR_HEIGHT, rail_w, (win_h - TOPBAR_HEIGHT).max(0.0));
        let rail_pad_x = 10.0;
        let rail_item_w = (rail_w - rail_pad_x * 2.0).max(0.0);
        let rail_item_h = 40.0;
        let rail_gap = 6.0;
        let rail_y0 = TOPBAR_HEIGHT + 14.0;
        let rail_defs: [(
            &'static str,
            &'static str,
            Option<DashboardRailTab>,
            Option<WindowSurfaceId>,
        ); 6] = [
            (
                RAIL_ITEM_HOME,
                "Lucide.LayoutGrid",
                Some(DashboardRailTab::Home),
                None,
            ),
            (
                RAIL_ITEM_SCENARIO,
                "Lucide.Gauge",
                Some(DashboardRailTab::Scenario),
                None,
            ),
            (
                ids::NAV_LIGHTING,
                "Lucide.Palette",
                None,
                Some(WindowSurfaceId::Keyboard),
            ),
            (
                ids::NAV_OVERLAY,
                "Lucide.Activity",
                None,
                Some(WindowSurfaceId::Metrics),
            ),
            (
                ids::NAV_GAMES,
                "Lucide.Gamepad2",
                None,
                Some(WindowSurfaceId::Games),
            ),
            (
                ids::NAV_SETTINGS,
                "Lucide.Settings",
                None,
                Some(WindowSurfaceId::Settings),
            ),
        ];
        let mut rail_items = [RailEntry {
            id: RAIL_ITEM_HOME,
            icon: "Lucide.LayoutGrid",
            rect: DipRect::ZERO,
            tab: Some(DashboardRailTab::Home),
            opens_window: None,
        }; 6];
        for (i, (id, icon, tab, win)) in rail_defs.into_iter().enumerate() {
            rail_items[i] = RailEntry {
                id,
                icon,
                rect: DipRect::new(
                    rail_pad_x,
                    rail_y0 + i as f32 * (rail_item_h + rail_gap),
                    rail_item_w,
                    rail_item_h,
                ),
                tab,
                opens_window: win,
            };
        }
        let rail_status_rect = if win_h >= 440.0 {
            DipRect::new(rail_pad_x, win_h - 68.0, rail_item_w, 54.0)
        } else {
            DipRect::ZERO
        };

        let scroll_viewport = DipRect::new(
            rail_w,
            TOPBAR_HEIGHT,
            (win_w - rail_w).max(0.0),
            (win_h - TOPBAR_HEIGHT).max(0.0),
        );

        let pad_x = 16.0;
        let gutter_r = 10.0;
        let body_x = rail_w + pad_x;
        let body_w = (scroll_viewport.width - pad_x - gutter_r - 6.0).max(200.0);
        let gap = 12.0;
        let offset_y = TOPBAR_HEIGHT - self.scroll.scroll_y;

        let modes: Vec<PowerMode> = PowerMode::ALL
            .into_iter()
            .filter(|m| self.snapshot.supported_modes.contains(m))
            .collect();
        let mode_count = modes.len().max(1);

        if self.active_tab == DashboardRailTab::Scenario {
            // Scenario workspace: large descriptive Operating Modes + Full Fan Control + Open Tuning button.
            let mut ry = 12.0_f32;
            let perf_h = 178.0;
            let perf_card = DipRect::new(body_x, offset_y + ry, body_w, perf_h);
            let perf_header =
                DipRect::new(perf_card.x + 14.0, perf_card.y + 12.0, body_w - 28.0, 22.0);
            let mode_gap = 10.0;
            let mode_inner_w = (body_w - 28.0).max(0.0);
            let mode_w =
                ((mode_inner_w - mode_gap * (mode_count - 1) as f32) / mode_count as f32).max(0.0);
            let mode_y = perf_header.bottom() + 12.0;
            let mode_rects = modes
                .into_iter()
                .enumerate()
                .map(|(i, m)| {
                    (
                        m,
                        DipRect::new(
                            perf_card.x + 14.0 + i as f32 * (mode_w + mode_gap),
                            mode_y,
                            mode_w,
                            116.0,
                        ),
                    )
                })
                .collect();
            ry += perf_h + gap;

            let fan_h = 250.0;
            let fan_card = DipRect::new(body_x, offset_y + ry, body_w, fan_h);
            let fan_header =
                DipRect::new(fan_card.x + 14.0, fan_card.y + 12.0, body_w - 28.0, 22.0);
            let toggle_y = fan_header.bottom() + 12.0;
            let fan_toggle_w = (body_w - 28.0).max(0.0);
            let f_gap = 8.0;
            let f_btn_w = ((fan_toggle_w - f_gap * 2.0) / 3.0).max(0.0);
            let fan_mode_rects = [
                (
                    FanControlMode::Auto,
                    FAN_MODE_AUTO_ID,
                    DipRect::new(fan_card.x + 14.0, toggle_y, f_btn_w, 36.0),
                ),
                (
                    FanControlMode::Max,
                    FAN_MODE_MAX_ID,
                    DipRect::new(
                        fan_card.x + 14.0 + (f_btn_w + f_gap),
                        toggle_y,
                        f_btn_w,
                        36.0,
                    ),
                ),
                (
                    FanControlMode::Custom,
                    FAN_MODE_CUSTOM_ID,
                    DipRect::new(
                        fan_card.x + 14.0 + 2.0 * (f_btn_w + f_gap),
                        toggle_y,
                        f_btn_w,
                        36.0,
                    ),
                ),
            ];
            let sliders_y = toggle_y + 36.0 + 18.0;
            let half_w = ((fan_toggle_w - 20.0) * 0.5).max(120.0);
            let cpu_slider_header = DipRect::new(fan_card.x + 14.0, sliders_y, half_w, 22.0);
            let cpu_slider_track = DipRect::new(
                fan_card.x + 14.0,
                cpu_slider_header.bottom() + 4.0,
                half_w,
                SpacingTokens::SLIDER_HIT_TARGET,
            );
            let gpu_slider_header =
                DipRect::new(fan_card.x + 14.0 + half_w + 20.0, sliders_y, half_w, 22.0);
            let gpu_slider_track = DipRect::new(
                fan_card.x + 14.0 + half_w + 20.0,
                gpu_slider_header.bottom() + 4.0,
                half_w,
                SpacingTokens::SLIDER_HIT_TARGET,
            );
            ry += fan_h + gap;

            let tune_h = 88.0;
            let tune_card = DipRect::new(body_x, offset_y + ry, body_w, tune_h);
            let tune_btn = DipRect::new(
                tune_card.right() - 204.0,
                tune_card.center_y() - 18.0,
                190.0,
                36.0,
            );
            ry += tune_h + 12.0;

            return (
                win_size,
                DashboardLayout {
                    topbar_rect,
                    power_badge_rect,
                    minimize_rect,
                    close_rect,
                    rail_rect,
                    rail_items,
                    rail_status_rect,
                    scroll_viewport,
                    content_height: ry,
                    perf_card,
                    perf_header,
                    mode_rects,
                    telemetry_card: None,
                    telemetry_header: DipRect::ZERO,
                    cpu_gauge_rect: DipRect::ZERO,
                    gpu_gauge_rect: DipRect::ZERO,
                    fan_card,
                    fan_header,
                    tuning_btn_rect: None,
                    fan_mode_rects,
                    cpu_slider_header,
                    cpu_slider_track,
                    gpu_slider_header,
                    gpu_slider_track,
                    scenario_tuning_card: Some(tune_card),
                    scenario_tuning_btn: Some(tune_btn),
                    gpu_card: None,
                    gpu_header: DipRect::ZERO,
                    gpu_rects: Vec::new(),
                    display_card: None,
                    display_header: DipRect::ZERO,
                    display_selector_rect: None,
                    auto_refresh_rect: None,
                    refresh_combo_rect: DipRect::ZERO,
                    battery_rect: None,
                },
            );
        }

        // Home workspace
        let mut ry = 12.0_f32;

        // 1. Scenario / Operating Mode Strip
        let perf_h = 104.0;
        let perf_card = DipRect::new(body_x, offset_y + ry, body_w, perf_h);
        let perf_header = DipRect::new(perf_card.x + 14.0, perf_card.y + 10.0, body_w - 28.0, 22.0);
        let mode_inner_w = (body_w - 28.0).max(0.0);
        let mode_gap = 8.0;
        let mode_w =
            ((mode_inner_w - mode_gap * (mode_count - 1) as f32) / mode_count as f32).max(0.0);
        let mode_y = perf_header.bottom() + 8.0;
        let mode_rects: Vec<(PowerMode, DipRect)> = modes
            .into_iter()
            .enumerate()
            .map(|(i, m)| {
                (
                    m,
                    DipRect::new(
                        perf_card.x + 14.0 + i as f32 * (mode_w + mode_gap),
                        mode_y,
                        mode_w,
                        52.0,
                    ),
                )
            })
            .collect();
        ry += perf_h + gap;

        // 2. Telemetry Radial Gauges (left) + Quick Fan Control (right)
        let left_w = ((body_w - gap) * 0.57).round();
        let right_w = (body_w - gap - left_w).max(200.0);
        let mid_h = 248.0;
        let telemetry_card = DipRect::new(body_x, offset_y + ry, left_w, mid_h);
        let telemetry_header = DipRect::new(
            telemetry_card.x + 14.0,
            telemetry_card.y + 10.0,
            left_w - 28.0,
            22.0,
        );
        let gauge_gap = 12.0;
        let gauge_w = ((left_w - 28.0 - gauge_gap) * 0.5).max(80.0);
        let gauge_y = telemetry_header.bottom() + 8.0;
        let gauge_h = mid_h - 48.0;
        let cpu_gauge_rect = DipRect::new(telemetry_card.x + 14.0, gauge_y, gauge_w, gauge_h);
        let gpu_gauge_rect = DipRect::new(
            cpu_gauge_rect.right() + gauge_gap,
            gauge_y,
            gauge_w,
            gauge_h,
        );

        let fan_card = DipRect::new(telemetry_card.right() + gap, offset_y + ry, right_w, mid_h);
        let fan_inner_w = (right_w - 28.0).max(0.0);
        let tuning_btn_w = 88.0;
        let fan_header = DipRect::new(
            fan_card.x + 14.0,
            fan_card.y + 10.0,
            (fan_inner_w - tuning_btn_w - 8.0).max(80.0),
            22.0,
        );
        let tuning_btn_rect = DipRect::new(
            fan_card.right() - 14.0 - tuning_btn_w,
            fan_card.y + 9.0,
            tuning_btn_w,
            24.0,
        );
        let f_gap = 6.0;
        let f_btn_w = ((fan_inner_w - f_gap * 2.0) / 3.0).max(0.0);
        let f_toggle_y = fan_header.bottom() + 12.0;
        let fan_mode_rects = [
            (
                FanControlMode::Auto,
                FAN_MODE_AUTO_ID,
                DipRect::new(fan_card.x + 14.0, f_toggle_y, f_btn_w, 34.0),
            ),
            (
                FanControlMode::Max,
                FAN_MODE_MAX_ID,
                DipRect::new(
                    fan_card.x + 14.0 + (f_btn_w + f_gap),
                    f_toggle_y,
                    f_btn_w,
                    34.0,
                ),
            ),
            (
                FanControlMode::Custom,
                FAN_MODE_CUSTOM_ID,
                DipRect::new(
                    fan_card.x + 14.0 + 2.0 * (f_btn_w + f_gap),
                    f_toggle_y,
                    f_btn_w,
                    34.0,
                ),
            ),
        ];
        let s1_y = f_toggle_y + 34.0 + 14.0;
        let cpu_slider_header = DipRect::new(fan_card.x + 14.0, s1_y, fan_inner_w, 20.0);
        let cpu_slider_track = DipRect::new(
            fan_card.x + 14.0,
            cpu_slider_header.bottom() + 2.0,
            fan_inner_w,
            SpacingTokens::SLIDER_HIT_TARGET,
        );
        let gpu_slider_header = DipRect::new(
            fan_card.x + 14.0,
            cpu_slider_track.bottom() + 8.0,
            fan_inner_w,
            20.0,
        );
        let gpu_slider_track = DipRect::new(
            fan_card.x + 14.0,
            gpu_slider_header.bottom() + 2.0,
            fan_inner_w,
            SpacingTokens::SLIDER_HIT_TARGET,
        );
        ry += mid_h + gap;

        // 3. System Controls Row: GPU Mode (left) + Display (right)
        let sys_h = 136.0;
        let (gpu_card, gpu_header, gpu_rects, display_x, display_w) =
            if self.snapshot.show_gpu_mode_section {
                let gc = DipRect::new(body_x, offset_y + ry, left_w, sys_h);
                let gh = DipRect::new(gc.x + 14.0, gc.y + 10.0, left_w - 28.0, 22.0);
                let gcount = DASHBOARD_GPU_TILE_ORDER.len();
                let g_gap = 6.0;
                let gw = ((left_w - 28.0 - g_gap * (gcount - 1) as f32) / gcount as f32).max(0.0);
                let gy = gh.bottom() + 10.0;
                let grects = DASHBOARD_GPU_TILE_ORDER
                    .into_iter()
                    .enumerate()
                    .map(|(i, t)| {
                        (
                            t,
                            DipRect::new(gc.x + 14.0 + i as f32 * (gw + g_gap), gy, gw, 56.0),
                        )
                    })
                    .collect();
                (Some(gc), gh, grects, gc.right() + gap, right_w)
            } else {
                (None, DipRect::ZERO, Vec::new(), body_x, body_w)
            };

        let display_card = DipRect::new(display_x, offset_y + ry, display_w, sys_h);
        let disp_inner_w = (display_w - 28.0).max(0.0);
        let display_header = DipRect::new(
            display_card.x + 14.0,
            display_card.y + 10.0,
            disp_inner_w,
            22.0,
        );
        let mut dy = display_header.bottom() + 10.0;
        let show_display_selector = self.snapshot.displays.len() > 1;
        let ctrl_h = if show_display_selector { 30.0 } else { 36.0 };
        let display_selector_rect = if show_display_selector {
            let r = DipRect::new(display_card.x + 14.0, dy, disp_inner_w, ctrl_h);
            dy += ctrl_h + 6.0;
            Some(r)
        } else {
            None
        };
        let (auto_refresh_rect, refresh_combo_rect) = if self.snapshot.show_auto_refresh {
            let auto_w = ((disp_inner_w - 8.0) * 0.34).round().max(84.0);
            let ar = DipRect::new(display_card.x + 14.0, dy, auto_w, ctrl_h);
            let cr = DipRect::new(
                ar.right() + 8.0,
                dy,
                (disp_inner_w - auto_w - 8.0).max(80.0),
                ctrl_h,
            );
            (Some(ar), cr)
        } else {
            (
                None,
                DipRect::new(display_card.x + 14.0, dy, disp_inner_w, ctrl_h),
            )
        };
        ry += sys_h + gap;

        // 4. Battery Status Bar
        let batt_h = 68.0;
        let battery_rect = DipRect::new(body_x, offset_y + ry, body_w, batt_h);
        ry += batt_h + 12.0;

        {
            let mut m = self.cached_mode_ul_xs.borrow_mut();
            m.clear();
            m.extend(
                mode_rects
                    .iter()
                    .map(|(mode, rect)| (*mode, rect.x + rect.width * 0.2)),
            );
            let mut g = self.cached_gpu_ul_xs.borrow_mut();
            g.clear();
            g.extend(
                gpu_rects
                    .iter()
                    .map(|(tile, rect)| (*tile, rect.x + rect.width * 0.2)),
            );
        }

        (
            win_size,
            DashboardLayout {
                topbar_rect,
                power_badge_rect,
                minimize_rect,
                close_rect,
                rail_rect,
                rail_items,
                rail_status_rect,
                scroll_viewport,
                content_height: ry,
                perf_card,
                perf_header,
                mode_rects,
                telemetry_card: Some(telemetry_card),
                telemetry_header,
                cpu_gauge_rect,
                gpu_gauge_rect,
                fan_card,
                fan_header,
                tuning_btn_rect: Some(tuning_btn_rect),
                fan_mode_rects,
                cpu_slider_header,
                cpu_slider_track,
                gpu_slider_header,
                gpu_slider_track,
                scenario_tuning_card: None,
                scenario_tuning_btn: None,
                gpu_card,
                gpu_header,
                gpu_rects,
                display_card: Some(display_card),
                display_header,
                display_selector_rect,
                auto_refresh_rect,
                refresh_combo_rect,
                battery_rect: Some(battery_rect),
            },
        )
    }

    fn battery_icon_and_color(&self) -> (&'static str, Rgba) {
        let icon = if self.snapshot.power_source == PowerSourceKind::Ac {
            "Lucide.BatteryCharging"
        } else {
            "Lucide.Battery"
        };
        let color = match self.snapshot.battery_state {
            BatteryCardState::Charging => V5_ECO_GREEN,
            BatteryCardState::DischargingOnAc => V5_PERF_AMBER,
            BatteryCardState::Unavailable => V5_TEXT_MUTED,
            BatteryCardState::Discharging | BatteryCardState::Idle => V5_CYAN,
        };
        (icon, color)
    }

    fn power_badge_label(&self, ctx: &ViewContext) -> String {
        match self.snapshot.power_source {
            PowerSourceKind::Ac if self.snapshot.usb_c_pd_active => {
                ctx.tr(StringKey::Power_Source_UsbC).to_uppercase()
            }
            PowerSourceKind::Ac => "AC POWER".to_string(),
            PowerSourceKind::Battery => {
                let pct = self
                    .snapshot
                    .battery_percent
                    .map(|p| format!("{}%", p.min(100)))
                    .unwrap_or_else(|| EM_DASH.to_string());
                format!("BATTERY · {pct}")
            }
            PowerSourceKind::Unknown => "POWER · —".to_string(),
        }
    }

    fn draw_v5_card(
        canvas: &mut Canvas<'_>,
        rect: DipRect,
        border: Rgba,
        top_accent: Option<Rgba>,
    ) -> Result<(), RenderError> {
        canvas.fill_rounded_rect(rect, 4.0, V5_CARD_BG)?;
        // Crisp 1.0 DIP chamfered outline (angled top-right and bottom-left corners).
        let c = 8.0_f32.min(rect.width * 0.15).min(rect.height * 0.15);
        let pts = [
            DipPoint::new(rect.x, rect.y + 4.0),
            DipPoint::new(rect.x + 4.0, rect.y),
            DipPoint::new(rect.right() - c, rect.y),
            DipPoint::new(rect.right(), rect.y + c),
            DipPoint::new(rect.right(), rect.bottom() - 4.0),
            DipPoint::new(rect.right() - 4.0, rect.bottom()),
            DipPoint::new(rect.x + c, rect.bottom()),
            DipPoint::new(rect.x, rect.bottom() - c),
            DipPoint::new(rect.x, rect.y + 4.0),
        ];
        canvas.draw_polyline(&pts, border, 1.0, false)?;
        if let Some(acc) = top_accent {
            canvas.fill_rect(
                DipRect::new(rect.x + 14.0, rect.y, 44.0.min(rect.width * 0.35), 2.5),
                acc,
            )?;
        }
        Ok(())
    }

    fn draw_v5_header(
        canvas: &mut Canvas<'_>,
        rect: DipRect,
        icon_key: &'static str,
        title: &str,
        right_tag: Option<&str>,
        accent: Rgba,
        ctx: &ViewContext,
    ) -> Result<(), RenderError> {
        let icon_rect = DipRect::new(rect.x, rect.center_y() - 7.5, 15.0, 15.0);
        ThemedIcon::stroke(icon_key).draw(canvas, icon_rect, accent)?;
        let title_fmt = TextFormatKey::new(
            TypographyTokens::FONT_FAMILY,
            12.0,
            TextWeight::Bold,
            ctx.locale.code(),
        )
        .with_align(TextAlign::Leading, VerticalAlign::Center)
        .with_ellipsis(true);
        let tag_reserve = if right_tag.is_some() { 118.0 } else { 0.0 };
        canvas.draw_text(
            title,
            DipRect::new(
                rect.x + 22.0,
                rect.y,
                (rect.width - 22.0 - tag_reserve).max(0.0),
                rect.height,
            ),
            &title_fmt,
            V5_TEXT_PRIMARY,
            None,
        )?;
        if let Some(tag) = right_tag.filter(|s| !s.trim().is_empty()) {
            let tag_rect = DipRect::new(rect.right() - 114.0, rect.center_y() - 10.0, 114.0, 20.0);
            canvas.fill_rounded_rect(tag_rect, 4.0, V5_CARD_ELEVATED)?;
            canvas.stroke_rounded_rect(tag_rect, 4.0, V5_BORDER, 1.0)?;
            let tag_fmt = TextFormatKey::new(
                TypographyTokens::FONT_FAMILY,
                10.5,
                TextWeight::SemiBold,
                ctx.locale.code(),
            )
            .with_align(TextAlign::Center, VerticalAlign::Center)
            .with_ellipsis(true);
            canvas.draw_text(
                tag,
                DipRect::new(
                    tag_rect.x + 6.0,
                    tag_rect.y,
                    tag_rect.width - 12.0,
                    tag_rect.height,
                ),
                &tag_fmt,
                V5_TEXT_SECONDARY,
                None,
            )?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_v5_mode_tile(
        &self,
        canvas: &mut Canvas<'_>,
        rect: DipRect,
        icon_key: &'static str,
        label: &str,
        subtitle: Option<&str>,
        selected: bool,
        state: InteractionState,
        accent: Rgba,
        ctx: &ViewContext,
        id: &str,
    ) -> Result<(), RenderError> {
        let effective = state.effective();
        let bg = if effective.disabled {
            V5_TILE_DISABLED
        } else if selected {
            Rgba::lerp_transition(V5_TILE_BG, accent, 0.16)
        } else {
            self.current_bg_override(id)
                .unwrap_or_else(|| tile_target_bg(effective, accent))
        };
        let border = if effective.disabled {
            V5_BORDER.with_alpha(120)
        } else if selected {
            accent
        } else if effective.hovered {
            accent.with_alpha(130)
        } else {
            V5_BORDER
        };
        canvas.fill_rounded_rect(rect, 4.0, bg)?;
        canvas.stroke_rounded_rect(rect, 4.0, border, if selected { 1.4 } else { 1.0 })?;

        let fg = if effective.disabled {
            V5_TEXT_MUTED
        } else if selected {
            V5_TEXT_PRIMARY
        } else {
            V5_TEXT_SECONDARY
        };
        let icon_fg = if effective.disabled {
            V5_TEXT_MUTED
        } else if selected {
            accent
        } else {
            V5_TEXT_SECONDARY
        };

        if let Some(sub) = subtitle {
            let icon_rect = DipRect::new(rect.x + 12.0, rect.y + 14.0, 20.0, 20.0);
            ThemedIcon::stroke(icon_key).draw(canvas, icon_rect, icon_fg)?;
            let name_fmt = TextFormatKey::new(
                TypographyTokens::FONT_FAMILY,
                13.5,
                TextWeight::Bold,
                ctx.locale.code(),
            )
            .with_align(TextAlign::Leading, VerticalAlign::Center)
            .with_ellipsis(true);
            canvas.draw_text(
                label,
                DipRect::new(rect.x + 12.0, rect.y + 42.0, rect.width - 24.0, 20.0),
                &name_fmt,
                fg,
                None,
            )?;
            let sub_fmt = TextFormatKey::new(
                TypographyTokens::FONT_FAMILY,
                11.0,
                TextWeight::Normal,
                ctx.locale.code(),
            )
            .with_wrap(true)
            .with_align(TextAlign::Leading, VerticalAlign::Top);
            canvas.draw_text(
                sub,
                DipRect::new(rect.x + 12.0, rect.y + 66.0, rect.width - 24.0, 34.0),
                &sub_fmt,
                if effective.disabled {
                    V5_TEXT_MUTED
                } else {
                    V5_TEXT_SECONDARY
                },
                None,
            )?;
        } else {
            let icon_rect = DipRect::new(rect.center_x() - 8.5, rect.y + 9.0, 17.0, 17.0);
            ThemedIcon::stroke(icon_key).draw(canvas, icon_rect, icon_fg)?;
            let label_fmt = TextFormatKey::new(
                TypographyTokens::FONT_FAMILY,
                11.5,
                if selected {
                    TextWeight::Bold
                } else {
                    TextWeight::Medium
                },
                ctx.locale.code(),
            )
            .with_align(TextAlign::Center, VerticalAlign::Center)
            .with_ellipsis(true);
            canvas.draw_text(
                label,
                DipRect::new(
                    rect.x + 4.0,
                    rect.y + 28.0,
                    (rect.width - 8.0).max(0.0),
                    18.0,
                ),
                &label_fmt,
                fg,
                None,
            )?;
        }
        if selected {
            let bar_w = (rect.width * 0.42).max(20.0);
            canvas.fill_rounded_rect(
                DipRect::new(
                    rect.center_x() - bar_w * 0.5,
                    rect.bottom() - 3.5,
                    bar_w,
                    2.5,
                ),
                1.0,
                accent,
            )?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_radial_gauge(
        &self,
        canvas: &mut Canvas<'_>,
        rect: DipRect,
        title: &str,
        icon_key: &'static str,
        temp_c: Option<f64>,
        watts: Option<f64>,
        rpm: Option<u32>,
        odom_temp_slot: u64,
        odom_power_slot: u64,
        odom_rpm_slot: u64,
        ctx: &ViewContext,
        now: Instant,
    ) -> Result<(), RenderError> {
        canvas.fill_rounded_rect(rect, 4.0, V5_CARD_ELEVATED)?;
        canvas.stroke_rounded_rect(rect, 4.0, V5_BORDER, 1.0)?;

        let radius = (rect.width.min(rect.height - 34.0) * 0.38).clamp(40.0, 58.0);
        let center = DipPoint::new(rect.center_x(), rect.y + radius + 16.0);
        let start_deg = 150.0_f32;
        let sweep_deg = 240.0_f32;
        let segments = 40usize;

        // Background track arc (240 deg)
        let mut bg_pts = Vec::with_capacity(segments + 1);
        for i in 0..=segments {
            let angle = (start_deg + sweep_deg * (i as f32 / segments as f32)) * (PI / 180.0);
            bg_pts.push(DipPoint::new(
                center.x + radius * angle.cos(),
                center.y + radius * angle.sin(),
            ));
        }
        canvas.draw_polyline(&bg_pts, V5_BORDER, 7.5, false)?;

        // Subtle outer scale tick dots
        for tick in 0..=8 {
            let frac = tick as f32 / 8.0;
            let angle = (start_deg + sweep_deg * frac) * (PI / 180.0);
            let p0 = DipPoint::new(
                center.x + (radius + 7.0) * angle.cos(),
                center.y + (radius + 7.0) * angle.sin(),
            );
            let p1 = DipPoint::new(
                center.x + (radius + 10.0) * angle.cos(),
                center.y + (radius + 10.0) * angle.sin(),
            );
            canvas.draw_line(p0, p1, V5_TEXT_MUTED.with_alpha(150), 1.2, false)?;
        }

        // Value arc (25°C..=100°C mapped to 0.0..=1.0)
        if let Some(tc) = temp_c.filter(|v| v.is_finite()) {
            let norm = ((tc as f32 - 25.0) / 75.0).clamp(0.05, 1.0);
            let arc_color = if tc >= 85.0 {
                V5_TURBO_RED
            } else if tc >= 70.0 {
                V5_PERF_AMBER
            } else if self.snapshot.active_mode == PowerMode::Turbo {
                V5_TURBO_RED
            } else {
                V5_CYAN
            };
            let fill_segs = ((segments as f32 * norm).round() as usize).max(2);
            let mut val_pts = Vec::with_capacity(fill_segs + 1);
            for i in 0..=fill_segs {
                let angle =
                    (start_deg + sweep_deg * norm * (i as f32 / fill_segs as f32)) * (PI / 180.0);
                val_pts.push(DipPoint::new(
                    center.x + radius * angle.cos(),
                    center.y + radius * angle.sin(),
                ));
            }
            canvas.draw_polyline(&val_pts, arc_color.with_alpha(52), 12.0, false)?;
            canvas.draw_polyline(&val_pts, arc_color, 7.5, false)?;
        }

        // Center icon + title + temperature odometer readout
        ThemedIcon::stroke(icon_key).draw(
            canvas,
            DipRect::new(center.x - 7.0, center.y - 30.0, 14.0, 14.0),
            V5_TEXT_SECONDARY,
        )?;
        let temp_str = format_pill_temperature(temp_c, self.snapshot.temperature_unit);
        let temp_fmt = TextFormatKey::new(
            TypographyTokens::DISPLAY_FONT_FAMILY,
            21.0,
            TextWeight::Bold,
            ctx.locale.code(),
        )
        .with_tabular(true)
        .with_align(TextAlign::Center, VerticalAlign::Center);
        self.odometer.draw_text(
            canvas,
            DipRect::new(center.x - 46.0, center.y - 11.0, 92.0, 26.0),
            &temp_str,
            &temp_fmt,
            V5_TEXT_PRIMARY,
            odom_temp_slot,
            now,
        )?;
        let sub_fmt = TextFormatKey::new(
            TypographyTokens::FONT_FAMILY,
            10.5,
            TextWeight::Bold,
            ctx.locale.code(),
        )
        .with_align(TextAlign::Center, VerticalAlign::Center);
        canvas.draw_text(
            title,
            DipRect::new(center.x - 36.0, center.y + 17.0, 72.0, 15.0),
            &sub_fmt,
            V5_CYAN,
            None,
        )?;

        // Bottom metrics row: Power (left) | Fan RPM (right)
        let footer_y = rect.bottom() - 32.0;
        let half_w = ((rect.width - 20.0) * 0.5).max(30.0);
        let metric_fmt = TextFormatKey::new(
            TypographyTokens::FONT_FAMILY,
            11.5,
            TextWeight::SemiBold,
            ctx.locale.code(),
        )
        .with_tabular(true)
        .with_align(TextAlign::Center, VerticalAlign::Center);

        let power_val = watts.filter(|v| v.is_finite() && *v >= 0.0);
        let power_str = preysense_i18n::format_watts(ctx.locale, power_val);
        let rpm_str = format_rpm(rpm);
        let p_rect = DipRect::new(rect.x + 8.0, footer_y, half_w, 22.0);
        let r_rect = DipRect::new(rect.x + 12.0 + half_w, footer_y, half_w, 22.0);
        canvas.fill_rounded_rect(p_rect, 3.0, V5_CARD_BG)?;
        canvas.fill_rounded_rect(r_rect, 3.0, V5_CARD_BG)?;
        self.odometer.draw_text(
            canvas,
            p_rect,
            &power_str,
            &metric_fmt,
            V5_TEXT_PRIMARY,
            odom_power_slot,
            now,
        )?;
        self.odometer.draw_text(
            canvas,
            r_rect,
            &rpm_str,
            &metric_fmt,
            V5_TEXT_SECONDARY,
            odom_rpm_slot,
            now,
        )?;
        Ok(())
    }

    fn draw_fan_card(
        &self,
        canvas: &mut Canvas<'_>,
        layout: &DashboardLayout,
        v5_theme: &ThemeTokens,
        ctx: &ViewContext,
        now: Instant,
    ) -> Result<(), RenderError> {
        let accent = mode_accent(self.snapshot.active_mode);
        Self::draw_v5_card(canvas, layout.fan_card, V5_BORDER, Some(V5_CYAN))?;
        Self::draw_v5_header(
            canvas,
            layout.fan_header,
            "Lucide.Fan",
            &ctx.tr(StringKey::Fan_Control).to_uppercase(),
            None,
            V5_CYAN,
            ctx,
        )?;
        if let Some(tbtn) = layout.tuning_btn_rect {
            let st = self.state_for(ids::NAV_TUNING, true);
            let bg = if st.pressed {
                V5_TILE_PRESSED
            } else if st.hovered {
                V5_TILE_HOVER
            } else {
                V5_CARD_ELEVATED
            };
            canvas.fill_rounded_rect(tbtn, 4.0, bg)?;
            canvas.stroke_rounded_rect(tbtn, 4.0, V5_CYAN.with_alpha(120), 1.0)?;
            let fmt = TextFormatKey::new(
                TypographyTokens::FONT_FAMILY,
                11.0,
                TextWeight::SemiBold,
                ctx.locale.code(),
            )
            .with_align(TextAlign::Center, VerticalAlign::Center)
            .with_ellipsis(true);
            canvas.draw_text(
                ctx.tr(StringKey::Tuning),
                DipRect::new(tbtn.x + 6.0, tbtn.y, tbtn.width - 12.0, tbtn.height),
                &fmt,
                V5_CYAN,
                None,
            )?;
        }

        // 3-way Fan Control Mode selector (Auto / Max / Custom)
        for (fmode, id, rect) in &layout.fan_mode_rects {
            let selected = self.snapshot.fan_mode == *fmode;
            let enabled = self.snapshot.fan_controls_enabled;
            let st = self.state_for(id, enabled);
            let bg = if !enabled {
                V5_TILE_DISABLED
            } else if selected {
                Rgba::lerp_transition(V5_TILE_BG, V5_CYAN, 0.22)
            } else {
                self.current_bg_override(id)
                    .unwrap_or_else(|| tile_target_bg(st, V5_CYAN))
            };
            let border = if !enabled {
                V5_BORDER
            } else if selected {
                V5_CYAN
            } else if st.hovered {
                V5_CYAN.with_alpha(120)
            } else {
                V5_BORDER
            };
            canvas.fill_rounded_rect(*rect, 4.0, bg)?;
            canvas.stroke_rounded_rect(*rect, 4.0, border, if selected { 1.3 } else { 1.0 })?;
            let label = match fmode {
                FanControlMode::Auto => ctx.tr(StringKey::Auto),
                FanControlMode::Max => ctx.tr(StringKey::Max),
                FanControlMode::Custom => ctx.tr(StringKey::Custom),
            };
            let fmt = TextFormatKey::new(
                TypographyTokens::FONT_FAMILY,
                12.0,
                if selected {
                    TextWeight::Bold
                } else {
                    TextWeight::Medium
                },
                ctx.locale.code(),
            )
            .with_align(TextAlign::Center, VerticalAlign::Center)
            .with_ellipsis(true);
            canvas.draw_text(
                label,
                *rect,
                &fmt,
                if !enabled {
                    V5_TEXT_MUTED
                } else if selected {
                    V5_TEXT_PRIMARY
                } else {
                    V5_TEXT_SECONDARY
                },
                None,
            )?;
        }

        // Body: direct CPU & GPU 0–100% sliders when Custom is active (always shown in Scenario)
        let show_sliders = self.snapshot.fan_mode == FanControlMode::Custom
            || self.active_tab == DashboardRailTab::Scenario;
        if show_sliders {
            let mut cpu_s = self.cpu_boost_slider.clone();
            cpu_s.title = ctx.tr(StringKey::CPU_Fan).to_string();
            cpu_s.state = self.state_for(FAN_CPU_SLIDER_ID, self.snapshot.fan_controls_enabled);
            cpu_s.state.pressed = self.dragging_slider == Some(false);
            cpu_s.draw_with_motion(
                canvas,
                layout.cpu_slider_header,
                layout.cpu_slider_track,
                v5_theme,
                ctx.locale.code(),
                &self.motion,
                NODE_CPU_SLIDER,
            )?;

            let mut gpu_s = self.gpu_boost_slider.clone();
            gpu_s.title = ctx.tr(StringKey::GPU_Fan).to_string();
            gpu_s.state = self.state_for(FAN_GPU_SLIDER_ID, self.snapshot.fan_controls_enabled);
            gpu_s.state.pressed = self.dragging_slider == Some(true);
            gpu_s.draw_with_motion(
                canvas,
                layout.gpu_slider_header,
                layout.gpu_slider_track,
                v5_theme,
                ctx.locale.code(),
                &self.motion,
                NODE_GPU_SLIDER,
            )?;
        } else {
            let summary_y = layout.cpu_slider_header.y + 4.0;
            let summary_w = layout.cpu_slider_header.width;
            let box_w = ((summary_w - 10.0) * 0.5).max(80.0);
            let cpu_box = DipRect::new(layout.cpu_slider_header.x, summary_y, box_w, 72.0);
            let gpu_box = DipRect::new(cpu_box.right() + 10.0, summary_y, box_w, 72.0);
            for (box_rect, label, rpm, slot) in [
                (
                    cpu_box,
                    ctx.tr(StringKey::CPU_Fan),
                    self.snapshot.cpu_rpm,
                    2u64,
                ),
                (
                    gpu_box,
                    ctx.tr(StringKey::GPU_Fan),
                    self.snapshot.gpu_rpm,
                    4u64,
                ),
            ] {
                canvas.fill_rounded_rect(box_rect, 4.0, V5_CARD_ELEVATED)?;
                canvas.stroke_rounded_rect(box_rect, 4.0, V5_BORDER, 1.0)?;
                let lbl_fmt = TextFormatKey::new(
                    TypographyTokens::FONT_FAMILY,
                    11.0,
                    TextWeight::SemiBold,
                    ctx.locale.code(),
                )
                .with_align(TextAlign::Center, VerticalAlign::Center);
                canvas.draw_text(
                    label,
                    DipRect::new(
                        box_rect.x + 6.0,
                        box_rect.y + 10.0,
                        box_rect.width - 12.0,
                        18.0,
                    ),
                    &lbl_fmt,
                    V5_TEXT_SECONDARY,
                    None,
                )?;
                let rpm_fmt = TextFormatKey::new(
                    TypographyTokens::DISPLAY_FONT_FAMILY,
                    15.5,
                    TextWeight::Bold,
                    ctx.locale.code(),
                )
                .with_tabular(true)
                .with_align(TextAlign::Center, VerticalAlign::Center);
                self.odometer.draw_text(
                    canvas,
                    DipRect::new(
                        box_rect.x + 6.0,
                        box_rect.y + 32.0,
                        box_rect.width - 12.0,
                        26.0,
                    ),
                    &format_rpm(rpm),
                    &rpm_fmt,
                    if self.snapshot.fan_mode == FanControlMode::Max {
                        accent
                    } else {
                        V5_TEXT_PRIMARY
                    },
                    slot,
                    now,
                )?;
            }
            let hint = if !self.snapshot.fan_controls_enabled {
                "Fans managed automatically in Turbo mode"
            } else if self.snapshot.fan_mode == FanControlMode::Max {
                "Maximum cooling speed active"
            } else {
                "Select Custom for 0–100% manual fan sliders"
            };
            let hint_fmt = TextFormatKey::new(
                TypographyTokens::FONT_FAMILY,
                11.0,
                TextWeight::Normal,
                ctx.locale.code(),
            )
            .with_align(TextAlign::Center, VerticalAlign::Center)
            .with_ellipsis(true);
            canvas.draw_text(
                hint,
                DipRect::new(
                    layout.cpu_slider_header.x,
                    cpu_box.bottom() + 14.0,
                    summary_w,
                    20.0,
                ),
                &hint_fmt,
                V5_TEXT_MUTED,
                None,
            )?;
        }
        Ok(())
    }

    fn slider_rect_for_id(&self, id: &str, layout: &DashboardLayout) -> Option<DipRect> {
        match id {
            FAN_CPU_SLIDER_ID => Some(layout.cpu_slider_track),
            FAN_GPU_SLIDER_ID => Some(layout.gpu_slider_track),
            _ => None,
        }
    }

    fn commit_fan_sliders_action(&self) -> Vec<ViewAction> {
        vec![ViewAction::SetFanBoostPercent {
            cpu: self.cpu_boost_slider.draft_value.round().clamp(0.0, 100.0) as u8,
            gpu: self.gpu_boost_slider.draft_value.round().clamp(0.0, 100.0) as u8,
        }]
    }
}

impl NativeView for DashboardView {
    fn surface_id(&self) -> WindowSurfaceId {
        WindowSurfaceId::Dashboard
    }

    fn title(&self, _ctx: &ViewContext) -> String {
        "PredatorSense".to_string()
    }

    fn build_frame(&self, ctx: &ViewContext, max_work_height_dip: f32) -> ViewFrame {
        let (win_size, layout) = self.compute_layout(ctx, max_work_height_dip);
        let mut frame = ViewFrame::empty(win_size, "PredatorSense");
        frame.title_bar_rect = layout.topbar_rect;
        frame.scroll_viewport = Some(layout.scroll_viewport);
        frame.content_height = layout.content_height;

        let mut next_id = 10u64;

        // 1. Scrollable body controls first so clip_content_controls clips only workspace body.
        for (mode, rect) in &layout.mode_rects {
            let enabled = self.snapshot.available_modes.contains(mode);
            let mut rec = ControlRecord::button(
                next_id,
                Self::mode_automation_id(*mode),
                ctx.tr(power_mode_label_key(*mode)),
                *rect,
                enabled,
            )
            .with_selected(self.snapshot.active_mode == *mode);
            if !enabled && mode.requires_ac() {
                rec = rec.with_help(ctx.tr(StringKey::Mode_Requires_Ac_Power));
            }
            frame.controls.push(rec);
            next_id += 1;
        }

        if layout.telemetry_card.is_some() {
            let cpu_temp =
                format_pill_temperature(self.snapshot.cpu_temp_c, self.snapshot.temperature_unit);
            let cpu_power = preysense_i18n::format_watts(
                ctx.locale,
                self.snapshot
                    .cpu_power_watts
                    .filter(|v| v.is_finite() && *v >= 0.0),
            );
            let cpu_rpm = format_rpm(self.snapshot.cpu_rpm);
            frame.controls.push(ControlRecord::text(
                next_id,
                "Dashboard.CpuTelemetry",
                ctx.tr(StringKey::Performance_Mode),
                layout.cpu_gauge_rect,
                Some(format!("CPU: {cpu_temp} • {cpu_power} • {cpu_rpm}")),
            ));
            next_id += 1;

            let gpu_temp =
                format_pill_temperature(self.snapshot.gpu_temp_c, self.snapshot.temperature_unit);
            let gpu_power = preysense_i18n::format_watts(
                ctx.locale,
                self.snapshot
                    .gpu_power_watts
                    .filter(|v| v.is_finite() && *v >= 0.0),
            );
            let gpu_rpm = format_rpm(self.snapshot.gpu_rpm);
            frame.controls.push(ControlRecord::text(
                next_id,
                "Dashboard.GpuTelemetry",
                ctx.tr(StringKey::GPU_Mode),
                layout.gpu_gauge_rect,
                Some(format!("GPU: {gpu_temp} • {gpu_power} • {gpu_rpm}")),
            ));
            next_id += 1;
        }

        if let Some(tbtn) = layout.tuning_btn_rect {
            frame.controls.push(ControlRecord::button(
                next_id,
                ids::NAV_TUNING,
                ctx.tr(StringKey::Tuning),
                tbtn,
                true,
            ));
            next_id += 1;
        }

        for (fmode, id, rect) in &layout.fan_mode_rects {
            let label = match fmode {
                FanControlMode::Auto => ctx.tr(StringKey::Auto),
                FanControlMode::Max => ctx.tr(StringKey::Max),
                FanControlMode::Custom => ctx.tr(StringKey::Custom),
            };
            frame.controls.push(
                ControlRecord::button(
                    next_id,
                    *id,
                    label,
                    *rect,
                    self.snapshot.fan_controls_enabled,
                )
                .with_selected(self.snapshot.fan_mode == *fmode),
            );
            next_id += 1;
        }

        if self.snapshot.fan_mode == FanControlMode::Custom
            || self.active_tab == DashboardRailTab::Scenario
        {
            frame.controls.push(ControlRecord::slider(
                next_id,
                FAN_CPU_SLIDER_ID,
                ctx.tr(StringKey::CPU_Fan),
                layout.cpu_slider_track,
                preysense_ui::uia::UiaRangeState {
                    value: self.cpu_boost_slider.draft_value,
                    min: 0.0,
                    max: 100.0,
                    small_change: 5.0,
                    large_change: 10.0,
                },
                self.snapshot.fan_controls_enabled,
            ));
            next_id += 1;
            frame.controls.push(ControlRecord::slider(
                next_id,
                FAN_GPU_SLIDER_ID,
                ctx.tr(StringKey::GPU_Fan),
                layout.gpu_slider_track,
                preysense_ui::uia::UiaRangeState {
                    value: self.gpu_boost_slider.draft_value,
                    min: 0.0,
                    max: 100.0,
                    small_change: 5.0,
                    large_change: 10.0,
                },
                self.snapshot.fan_controls_enabled,
            ));
            next_id += 1;
        }

        if let Some(tune_btn) = layout.scenario_tuning_btn {
            frame.controls.push(ControlRecord::button(
                next_id,
                ids::NAV_TUNING,
                ctx.tr(StringKey::Tuning),
                tune_btn,
                true,
            ));
            next_id += 1;
        }

        if layout.gpu_card.is_some() {
            for (tile, rect) in &layout.gpu_rects {
                let enabled = self.snapshot.enabled_gpu_tiles.contains(tile);
                frame.controls.push(
                    ControlRecord::button(
                        next_id,
                        Self::gpu_automation_id(*tile),
                        ctx.tr(gpu_tile_label_key(*tile)),
                        *rect,
                        enabled,
                    )
                    .with_selected(self.snapshot.active_gpu_tile == Some(*tile)),
                );
                next_id += 1;
            }
        }

        if layout.display_card.is_some() {
            let adapter_label = self
                .snapshot
                .active_adapter_name
                .as_deref()
                .unwrap_or(EM_DASH);
            frame.controls.push(ControlRecord::text(
                next_id,
                "Dashboard.ActiveAdapter",
                ctx.tr(StringKey::Display),
                layout.display_header,
                Some(adapter_label.to_string()),
            ));
            next_id += 1;

            if let Some(dsr) = layout.display_selector_rect {
                let cur = self
                    .snapshot
                    .display_label(self.snapshot.selected_display_index, ctx)
                    .unwrap_or_default();
                frame.controls.push(ControlRecord::combo(
                    next_id,
                    "Dashboard.DisplaySelector",
                    ctx.tr(StringKey::Display),
                    dsr,
                    cur,
                    !self.snapshot.displays.is_empty(),
                ));
                next_id += 1;
            }

            if let Some(ar) = layout.auto_refresh_rect {
                frame.controls.push(ControlRecord::toggle(
                    next_id,
                    "Dashboard.AutoRefresh",
                    ctx.tr(StringKey::Auto),
                    ar,
                    self.snapshot.auto_refresh_enabled,
                    true,
                ));
                next_id += 1;
            }

            let rate_text = self
                .snapshot
                .selected_refresh_rate_hz
                .map(|hz| format!("{hz} Hz"))
                .unwrap_or_else(|| EM_DASH.to_string());
            frame.controls.push(ControlRecord::combo(
                next_id,
                "Dashboard.RefreshRate",
                ctx.tr(StringKey::Diag_DisplayRefresh),
                layout.refresh_combo_rect,
                rate_text,
                !self.snapshot.refresh_rates_hz.is_empty(),
            ));
            next_id += 1;
        }

        if let Some(br) = layout.battery_rect {
            let power_text = format_signed_watts(ctx.locale, self.snapshot.battery_power_watts);
            frame.controls.push(ControlRecord::text(
                next_id,
                ids::BATTERY_POWER_VALUE,
                ctx.tr(StringKey::Battery_Power),
                DipRect::new(br.right() - 210.0, br.y + 10.0, 120.0, 22.0),
                Some(power_text),
            ));
            next_id += 1;

            frame.controls.push(ControlRecord::progress(
                next_id,
                ids::BATTERY_LEVEL_BAR,
                ctx.tr(StringKey::Battery),
                DipRect::new(
                    br.x + 14.0,
                    br.bottom() - 17.0,
                    (br.width - 28.0).max(0.0),
                    5.0,
                ),
                self.snapshot.battery_percent.unwrap_or(0) as f64,
                100.0,
            ));
            next_id += 1;

            frame.controls.push(ControlRecord::button(
                next_id,
                ids::BATTERY_DETAILS,
                ctx.tr(StringKey::Battery_Information),
                br,
                true,
            ));
            next_id += 1;
        }

        frame.clip_content_controls(layout.scroll_viewport);

        // 2. Pinned Shell Controls (Top Bar + Left Navigation Rail)
        frame.controls.push(ControlRecord::text(
            next_id,
            TOPBAR_POWER_BADGE_ID,
            ctx.tr(StringKey::Battery),
            layout.power_badge_rect,
            Some(self.power_badge_label(ctx)),
        ));
        next_id += 1;

        frame.controls.push(ControlRecord::button(
            next_id,
            TOPBAR_MINIMIZE_ID,
            "Minimize to tray",
            layout.minimize_rect,
            true,
        ));
        next_id += 1;

        frame.controls.push(ControlRecord::button(
            next_id,
            "BtnClose",
            ctx.tr(StringKey::Close),
            layout.close_rect,
            true,
        ));
        next_id += 1;

        for entry in &layout.rail_items {
            let selected = entry.tab == Some(self.active_tab);
            frame.controls.push(
                ControlRecord::button(
                    next_id,
                    entry.id,
                    Self::rail_label(entry.id, ctx),
                    entry.rect,
                    true,
                )
                .with_selected(selected),
            );
            next_id += 1;
        }

        // 3. Dropdown popups on top of everything
        if self.refresh_dropdown_open && !self.snapshot.refresh_rates_hz.is_empty() {
            let popup = self.refresh_popup(&layout, win_size);
            let labels: Vec<String> = self
                .snapshot
                .refresh_rates_hz
                .iter()
                .map(|hz| format!("{hz} Hz"))
                .collect();
            push_popup_item_controls(
                &mut frame,
                &mut next_id,
                "Dashboard.RefreshRate",
                &popup,
                &labels,
            );
        } else if self.display_dropdown_open
            && let Some(dsr) = layout.display_selector_rect
            && self.snapshot.displays.len() > 1
        {
            let popup = self.display_popup(dsr, win_size, ctx);
            let labels: Vec<String> = (0..self.snapshot.displays.len())
                .map(|i| self.snapshot.display_label(i, ctx).unwrap_or_default())
                .collect();
            push_popup_item_controls(
                &mut frame,
                &mut next_id,
                "Dashboard.DisplaySelector",
                &popup,
                &labels,
            );
        }

        if let Some(idx) = self.focused_index
            && let Some(ctrl) = frame.controls.get_mut(idx)
        {
            ctrl.has_keyboard_focus =
                ctrl.is_keyboard_focusable && ctrl.is_enabled && !ctrl.is_offscreen;
        }

        frame
    }

    fn paint(
        &self,
        canvas: &mut Canvas<'_>,
        frame: &ViewFrame,
        ctx: &ViewContext,
    ) -> Result<(), RenderError> {
        let (_, layout) = self.compute_layout(ctx, frame.window_size.height);
        let now = Instant::now();
        let active_accent = mode_accent(self.snapshot.active_mode);
        let v5_theme = v5_control_theme(&ctx.theme, active_accent);

        // Full Obsidian base background
        canvas.fill_rect(
            DipRect::new(0.0, 0.0, frame.window_size.width, frame.window_size.height),
            V5_BASE_BG,
        )?;

        // Top Bar
        canvas.fill_rect(layout.topbar_rect, V5_TOPBAR_BG)?;
        canvas.draw_line(
            DipPoint::new(0.0, layout.topbar_rect.bottom()),
            DipPoint::new(frame.window_size.width, layout.topbar_rect.bottom()),
            V5_BORDER,
            1.0,
            false,
        )?;
        canvas.fill_rect(DipRect::new(0.0, 0.0, 220.0, 2.5), active_accent)?;

        let logo_rect = DipRect::new(16.0, 11.0, 22.0, 22.0);
        ThemedIcon::filled("Brand.PredatorLogo").draw(canvas, logo_rect, active_accent)?;

        let brand_fmt = TextFormatKey::new(
            TypographyTokens::DISPLAY_FONT_FAMILY,
            14.5,
            TextWeight::Bold,
            ctx.locale.code(),
        )
        .with_align(TextAlign::Leading, VerticalAlign::Center);
        canvas.draw_text(
            "PREDATORSENSE",
            DipRect::new(46.0, 0.0, 152.0, TOPBAR_HEIGHT),
            &brand_fmt,
            V5_TEXT_PRIMARY,
            None,
        )?;
        let ver_fmt = TextFormatKey::new(
            TypographyTokens::FONT_FAMILY,
            10.5,
            TextWeight::SemiBold,
            ctx.locale.code(),
        )
        .with_align(TextAlign::Leading, VerticalAlign::Center);
        canvas.draw_text(
            "V5.0+",
            DipRect::new(172.0, 1.0, 64.0, TOPBAR_HEIGHT),
            &ver_fmt,
            V5_CYAN,
            None,
        )?;

        // Top bar AC/Battery Badge
        let badge_rect = layout.power_badge_rect;
        canvas.fill_rounded_rect(badge_rect, 4.0, V5_CARD_ELEVATED)?;
        canvas.stroke_rounded_rect(badge_rect, 4.0, V5_BORDER, 1.0)?;
        let (p_icon, p_color) = if self.snapshot.power_source == PowerSourceKind::Ac {
            ("Lucide.Zap", V5_CYAN)
        } else {
            self.battery_icon_and_color()
        };
        ThemedIcon::stroke(p_icon).draw(
            canvas,
            DipRect::new(badge_rect.x + 10.0, badge_rect.center_y() - 6.5, 13.0, 13.0),
            p_color,
        )?;
        let badge_fmt = TextFormatKey::new(
            TypographyTokens::FONT_FAMILY,
            11.0,
            TextWeight::SemiBold,
            ctx.locale.code(),
        )
        .with_align(TextAlign::Leading, VerticalAlign::Center)
        .with_ellipsis(true);
        canvas.draw_text(
            &self.power_badge_label(ctx),
            DipRect::new(
                badge_rect.x + 28.0,
                badge_rect.y,
                (badge_rect.width - 36.0).max(0.0),
                badge_rect.height,
            ),
            &badge_fmt,
            V5_TEXT_PRIMARY,
            None,
        )?;

        // Minimize-to-tray button & Close button
        for (rect, id, icon, hover_bg, press_bg) in [
            (
                layout.minimize_rect,
                TOPBAR_MINIMIZE_ID,
                "Lucide.Minus",
                V5_TILE_HOVER,
                V5_TILE_PRESSED,
            ),
            (
                layout.close_rect,
                "BtnClose",
                "Lucide.X",
                V5_TURBO_RED,
                Rgba::from_rgb(0xC8, 0x1E, 0x35),
            ),
        ] {
            let st = self.state_for(id, true);
            let bg = if st.pressed {
                press_bg
            } else if st.hovered {
                hover_bg
            } else {
                Rgba::TRANSPARENT
            };
            if bg.a > 0 {
                canvas.fill_rounded_rect(rect, 4.0, bg)?;
            }
            let fg = if st.hovered && id == "BtnClose" {
                Rgba::WHITE
            } else {
                V5_TEXT_SECONDARY
            };
            ThemedIcon::stroke(icon).draw(
                canvas,
                DipRect::new(rect.center_x() - 7.5, rect.center_y() - 7.5, 15.0, 15.0),
                fg,
            )?;
        }

        // Left Navigation Rail
        canvas.fill_rect(layout.rail_rect, V5_RAIL_BG)?;
        canvas.draw_line(
            DipPoint::new(layout.rail_rect.right(), layout.rail_rect.y),
            DipPoint::new(layout.rail_rect.right(), layout.rail_rect.bottom()),
            V5_BORDER,
            1.0,
            false,
        )?;
        for entry in &layout.rail_items {
            let selected = entry.tab == Some(self.active_tab);
            let st = self.state_for(entry.id, true);
            let bg = if selected {
                Rgba::lerp_transition(V5_RAIL_BG, V5_CYAN, 0.14)
            } else if st.pressed {
                V5_TILE_PRESSED
            } else if st.hovered {
                V5_TILE_HOVER
            } else {
                Rgba::TRANSPARENT
            };
            if bg.a > 0 {
                canvas.fill_rounded_rect(entry.rect, 4.0, bg)?;
            }
            if selected {
                canvas.fill_rounded_rect(
                    DipRect::new(
                        entry.rect.x,
                        entry.rect.y + 6.0,
                        3.0,
                        entry.rect.height - 12.0,
                    ),
                    1.5,
                    V5_CYAN,
                )?;
            }
            let icon_fg = if selected {
                V5_CYAN
            } else if st.hovered {
                V5_TEXT_PRIMARY
            } else {
                V5_TEXT_SECONDARY
            };
            ThemedIcon::stroke(entry.icon).draw(
                canvas,
                DipRect::new(entry.rect.x + 14.0, entry.rect.center_y() - 8.0, 16.0, 16.0),
                icon_fg,
            )?;
            let label_fmt = TextFormatKey::new(
                TypographyTokens::FONT_FAMILY,
                12.5,
                if selected {
                    TextWeight::Bold
                } else {
                    TextWeight::Medium
                },
                ctx.locale.code(),
            )
            .with_align(TextAlign::Leading, VerticalAlign::Center)
            .with_ellipsis(true);
            canvas.draw_text(
                &Self::rail_label(entry.id, ctx),
                DipRect::new(
                    entry.rect.x + 38.0,
                    entry.rect.y,
                    (entry.rect.width - 46.0).max(0.0),
                    entry.rect.height,
                ),
                &label_fmt,
                if selected || st.hovered {
                    V5_TEXT_PRIMARY
                } else {
                    V5_TEXT_SECONDARY
                },
                None,
            )?;
            if entry.id == ids::NAV_SETTINGS && self.snapshot.update_available {
                canvas.fill_ellipse(
                    DipPoint::new(entry.rect.right() - 12.0, entry.rect.center_y()),
                    3.5,
                    3.5,
                    V5_CYAN,
                )?;
            }
        }

        if !layout.rail_status_rect.is_empty() {
            let sr = layout.rail_status_rect;
            canvas.fill_rounded_rect(sr, 4.0, V5_CARD_BG)?;
            canvas.stroke_rounded_rect(sr, 4.0, active_accent.with_alpha(120), 1.0)?;
            let cap_fmt = TextFormatKey::new(
                TypographyTokens::FONT_FAMILY,
                10.0,
                TextWeight::SemiBold,
                ctx.locale.code(),
            )
            .with_align(TextAlign::Leading, VerticalAlign::Center);
            canvas.draw_text(
                "ACTIVE PROFILE",
                DipRect::new(sr.x + 10.0, sr.y + 8.0, sr.width - 20.0, 14.0),
                &cap_fmt,
                V5_TEXT_MUTED,
                None,
            )?;
            let val_fmt = TextFormatKey::new(
                TypographyTokens::FONT_FAMILY,
                13.0,
                TextWeight::Bold,
                ctx.locale.code(),
            )
            .with_align(TextAlign::Leading, VerticalAlign::Center)
            .with_ellipsis(true);
            canvas.draw_text(
                ctx.tr(power_mode_label_key(self.snapshot.active_mode)),
                DipRect::new(sr.x + 10.0, sr.y + 24.0, sr.width - 20.0, 20.0),
                &val_fmt,
                active_accent,
                None,
            )?;
        }

        // Scrollable Right Workspace
        canvas.push_clip(layout.scroll_viewport);

        // 1. Scenario / Operating Mode Card
        Self::draw_v5_card(canvas, layout.perf_card, V5_BORDER, Some(active_accent))?;
        let ac_tag = if self.snapshot.available_modes.contains(&PowerMode::Turbo) {
            None
        } else {
            Some("AC Required for Turbo")
        };
        Self::draw_v5_header(
            canvas,
            layout.perf_header,
            "Lucide.Gauge",
            "SCENARIO / OPERATING MODE",
            ac_tag,
            active_accent,
            ctx,
        )?;
        for (mode, rect) in &layout.mode_rects {
            let id = Self::mode_automation_id(*mode);
            let enabled = self.snapshot.available_modes.contains(mode);
            let selected = self.snapshot.active_mode == *mode;
            let desc = if self.active_tab == DashboardRailTab::Scenario {
                Some(match mode {
                    PowerMode::Eco => "Maximum battery life & minimal acoustic profile",
                    PowerMode::Quiet => "Low fan noise for study or media playback",
                    PowerMode::Balanced => "Adaptive daily power & thermal balance",
                    PowerMode::Performance => "Extreme GPU overclock & sustained clocks",
                    PowerMode::Turbo => "Full GPU OC, Turbo boost & max cooling (AC)",
                })
            } else {
                None
            };
            self.draw_v5_mode_tile(
                canvas,
                *rect,
                power_mode_icon(*mode),
                ctx.tr(power_mode_label_key(*mode)),
                desc,
                selected,
                self.state_for(id, enabled),
                mode_accent(*mode),
                ctx,
                id,
            )?;
        }

        // 2. Telemetry Radial Arc Gauges Card (Home tab)
        if let Some(tel_card) = layout.telemetry_card {
            Self::draw_v5_card(canvas, tel_card, V5_BORDER, Some(V5_CYAN))?;
            Self::draw_v5_header(
                canvas,
                layout.telemetry_header,
                "Lucide.Activity",
                "SYSTEM MONITORING",
                None,
                V5_CYAN,
                ctx,
            )?;
            self.draw_radial_gauge(
                canvas,
                layout.cpu_gauge_rect,
                "CPU",
                "Lucide.Cpu",
                self.snapshot.cpu_temp_c,
                self.snapshot.cpu_power_watts,
                self.snapshot.cpu_rpm,
                1,
                7,
                2,
                ctx,
                now,
            )?;
            self.draw_radial_gauge(
                canvas,
                layout.gpu_gauge_rect,
                "GPU",
                "Lucide.CircuitBoard",
                self.snapshot.gpu_temp_c,
                self.snapshot.gpu_power_watts,
                self.snapshot.gpu_rpm,
                3,
                8,
                4,
                ctx,
                now,
            )?;
        }

        // 3. Fan Control Card (Home & Scenario)
        self.draw_fan_card(canvas, &layout, &v5_theme, ctx, now)?;

        // 4. Scenario Full Tuning Card
        if let (Some(sc_card), Some(sc_btn)) =
            (layout.scenario_tuning_card, layout.scenario_tuning_btn)
        {
            Self::draw_v5_card(canvas, sc_card, V5_BORDER, Some(V5_CYAN))?;
            let title_fmt = TextFormatKey::new(
                TypographyTokens::FONT_FAMILY,
                13.0,
                TextWeight::Bold,
                ctx.locale.code(),
            )
            .with_align(TextAlign::Leading, VerticalAlign::Center);
            canvas.draw_text(
                "ADVANCED COOLING & CPU / GPU TUNING",
                DipRect::new(
                    sc_card.x + 16.0,
                    sc_card.y + 16.0,
                    sc_card.width - 240.0,
                    22.0,
                ),
                &title_fmt,
                V5_TEXT_PRIMARY,
                None,
            )?;
            let sub_fmt = TextFormatKey::new(
                TypographyTokens::FONT_FAMILY,
                11.5,
                TextWeight::Normal,
                ctx.locale.code(),
            )
            .with_align(TextAlign::Leading, VerticalAlign::Center)
            .with_ellipsis(true);
            canvas.draw_text(
                "Multi-point fan curves, CPU PL1 / PL2 limits, thermal PROCHOT, and GPU cap",
                DipRect::new(
                    sc_card.x + 16.0,
                    sc_card.y + 42.0,
                    sc_card.width - 240.0,
                    20.0,
                ),
                &sub_fmt,
                V5_TEXT_SECONDARY,
                None,
            )?;
            let st = self.state_for(ids::NAV_TUNING, true);
            let mut b = Button::primary("Open Tuning Workspace");
            b.state = st;
            b.automation_id = ids::NAV_TUNING.to_string();
            b.draw_with_motion(
                canvas,
                sc_btn,
                &v5_theme,
                ctx.locale.code(),
                &self.motion,
                hash_control_id(ids::NAV_TUNING),
            )?;
        }

        // 5. GPU Mode Card (Home)
        if let Some(gpu_card) = layout.gpu_card {
            Self::draw_v5_card(canvas, gpu_card, V5_BORDER, Some(V5_CYAN))?;
            Self::draw_v5_header(
                canvas,
                layout.gpu_header,
                "Lucide.CircuitBoard",
                &ctx.tr(StringKey::GPU_Mode).to_uppercase(),
                self.snapshot
                    .active_gpu_tile
                    .map(|t| ctx.tr(gpu_tile_label_key(t))),
                V5_CYAN,
                ctx,
            )?;
            for (tile_kind, rect) in &layout.gpu_rects {
                let id = Self::gpu_automation_id(*tile_kind);
                let enabled = self.snapshot.enabled_gpu_tiles.contains(tile_kind);
                let selected = self.snapshot.active_gpu_tile == Some(*tile_kind);
                self.draw_v5_mode_tile(
                    canvas,
                    *rect,
                    gpu_tile_icon(*tile_kind),
                    ctx.tr(gpu_tile_label_key(*tile_kind)),
                    None,
                    selected,
                    self.state_for(id, enabled),
                    V5_CYAN,
                    ctx,
                    id,
                )?;
            }
            let gpu_hint = if !self
                .snapshot
                .enabled_gpu_tiles
                .contains(&GpuModeTile::DgpuOnly)
            {
                "Fixed-Optimus global GPU preference active (NVAPI DRS) · dGPU Only requires MUX"
            } else {
                "Hardware MUX / Advanced Optimus routing"
            };
            let hint_fmt = TextFormatKey::new(
                TypographyTokens::FONT_FAMILY,
                10.5,
                TextWeight::Normal,
                ctx.locale.code(),
            )
            .with_align(TextAlign::Leading, VerticalAlign::Center)
            .with_ellipsis(true);
            canvas.draw_text(
                gpu_hint,
                DipRect::new(
                    gpu_card.x + 14.0,
                    gpu_card.bottom() - 26.0,
                    gpu_card.width - 28.0,
                    18.0,
                ),
                &hint_fmt,
                V5_TEXT_MUTED,
                None,
            )?;
        }

        // 6. Display Card (Home)
        if let Some(disp_card) = layout.display_card {
            Self::draw_v5_card(canvas, disp_card, V5_BORDER, Some(V5_CYAN))?;
            let adapter_label = self
                .snapshot
                .active_adapter_name
                .as_deref()
                .filter(|s| !s.trim().is_empty());
            Self::draw_v5_header(
                canvas,
                layout.display_header,
                "Lucide.Monitor",
                &ctx.tr(StringKey::Display).to_uppercase(),
                adapter_label,
                V5_CYAN,
                ctx,
            )?;
            if let Some(dsr) = layout.display_selector_rect {
                let label = self
                    .snapshot
                    .display_label(self.snapshot.selected_display_index, ctx)
                    .unwrap_or_else(|| ctx.tr(StringKey::Display_BuiltInDisplay).to_owned());
                let tile = CompactModeTile {
                    label,
                    selected: false,
                    state: self.state_for("Dashboard.DisplaySelector", true),
                    automation_id: "Dashboard.DisplaySelector".to_string(),
                };
                tile.draw_with_motion(
                    canvas,
                    dsr,
                    &v5_theme,
                    ctx.locale.code(),
                    &self.motion,
                    hash_control_id("Dashboard.DisplaySelector"),
                    false,
                )?;
                ThemedIcon::stroke("Lucide.ChevronDown").draw(
                    canvas,
                    DipRect::new(dsr.right() - 16.0, dsr.center_y() - 5.0, 10.0, 10.0),
                    V5_TEXT_SECONDARY,
                )?;
            }
            if let Some(ar) = layout.auto_refresh_rect {
                let tile = CompactModeTile {
                    label: ctx.tr(StringKey::Auto).to_string(),
                    selected: self.snapshot.auto_refresh_enabled,
                    state: self.state_for("Dashboard.AutoRefresh", true),
                    automation_id: "Dashboard.AutoRefresh".to_string(),
                };
                tile.draw_with_motion(
                    canvas,
                    ar,
                    &v5_theme,
                    ctx.locale.code(),
                    &self.motion,
                    hash_control_id("Dashboard.AutoRefresh"),
                    self.snapshot.auto_refresh_enabled,
                )?;
            }
            let refresh_enabled = !self.snapshot.refresh_rates_hz.is_empty();
            let rate_label = self
                .snapshot
                .selected_refresh_rate_hz
                .map(|hz| format!("{hz} Hz"))
                .unwrap_or_else(|| EM_DASH.to_string());
            let combo_bg = if !refresh_enabled {
                V5_TILE_DISABLED
            } else {
                self.current_bg_override("Dashboard.RefreshRate")
                    .unwrap_or_else(|| {
                        if self.hovered_id.as_deref() == Some("Dashboard.RefreshRate") {
                            V5_TILE_HOVER
                        } else {
                            V5_TILE_BG
                        }
                    })
            };
            canvas.fill_rounded_rect(layout.refresh_combo_rect, 4.0, combo_bg)?;
            canvas.stroke_rounded_rect(layout.refresh_combo_rect, 4.0, V5_BORDER, 1.0)?;
            let rate_fmt = TextFormatKey::new(
                TypographyTokens::FONT_FAMILY,
                TypographyTokens::FONT_SIZE_TILE,
                TextWeight::SemiBold,
                ctx.locale.code(),
            )
            .with_tabular(true)
            .with_align(TextAlign::Center, VerticalAlign::Center);
            canvas.draw_text(
                &rate_label,
                DipRect::new(
                    layout.refresh_combo_rect.x + 6.0,
                    layout.refresh_combo_rect.y,
                    (layout.refresh_combo_rect.width - 22.0).max(0.0),
                    layout.refresh_combo_rect.height,
                ),
                &rate_fmt,
                if refresh_enabled {
                    V5_TEXT_PRIMARY
                } else {
                    V5_TEXT_MUTED
                },
                None,
            )?;
            ThemedIcon::stroke(if self.refresh_dropdown_open && refresh_enabled {
                "Lucide.ChevronUp"
            } else {
                "Lucide.ChevronDown"
            })
            .draw(
                canvas,
                DipRect::new(
                    layout.refresh_combo_rect.right() - 20.0,
                    layout.refresh_combo_rect.center_y() - 6.0,
                    12.0,
                    12.0,
                ),
                if refresh_enabled {
                    V5_TEXT_SECONDARY
                } else {
                    V5_TEXT_MUTED
                },
            )?;
            let display_status = self
                .snapshot
                .display_status
                .as_deref()
                .or_else(|| self.snapshot.display_block_key().map(|key| ctx.tr(key)));
            if let Some(status) = display_status {
                let sr = DipRect::new(
                    disp_card.x + 14.0,
                    layout.refresh_combo_rect.bottom() + 6.0,
                    disp_card.width - 28.0,
                    18.0,
                );
                draw_wrapped_text(
                    canvas,
                    sr,
                    status,
                    10.5,
                    TextWeight::Normal,
                    V5_TEXT_SECONDARY,
                    ctx,
                )?;
            }
        }

        // 7. Battery Status Bar (Home)
        if let Some(br) = layout.battery_rect {
            let batt_state = self.state_for(ids::BATTERY_DETAILS, true);
            let (card_rest, pill_rest, chev_rest) = battery_card_target_colors(batt_state);
            let card_bg = self
                .current_bg_override(ids::BATTERY_DETAILS)
                .unwrap_or(card_rest);
            let details_pill_bg = self
                .current_bg_override(BATTERY_DETAILS_PILL_BG_KEY)
                .unwrap_or(pill_rest);
            let chev_color = self
                .motion
                .current_color(TrackKey::new(
                    hash_control_id(BATTERY_DETAILS_PILL_BG_KEY),
                    AnimatedProperty::Outline,
                ))
                .unwrap_or(chev_rest);
            canvas.fill_rounded_rect(br, 4.0, card_bg)?;
            canvas.stroke_rounded_rect(
                br,
                4.0,
                if batt_state.hovered {
                    V5_CYAN.with_alpha(120)
                } else {
                    V5_BORDER
                },
                1.0,
            )?;
            let (b_icon, b_color) = self.battery_icon_and_color();
            let top_y = br.y + 12.0;
            ThemedIcon::stroke(b_icon).draw(
                canvas,
                DipRect::new(br.x + 14.0, top_y + 3.0, 16.0, 16.0),
                b_color,
            )?;
            let pct_str = self
                .snapshot
                .battery_percent
                .map(|p| format!("{}%", p.min(100)))
                .unwrap_or_else(|| EM_DASH.to_string());
            let batt_prefix = format!("{} · ", ctx.tr(StringKey::Battery));
            let title_fmt = TextFormatKey::new(
                TypographyTokens::FONT_FAMILY,
                13.0,
                TextWeight::SemiBold,
                ctx.locale.code(),
            )
            .with_tabular(true)
            .with_align(TextAlign::Leading, VerticalAlign::Center);
            let pipe_w = canvas
                .text_cache_mut()
                .measure_text("|", &title_fmt, 180.0, 22.0, None)?
                .width;
            let prefix_w = (canvas
                .text_cache_mut()
                .measure_text(&format!("{batt_prefix}|"), &title_fmt, 180.0, 22.0, None)?
                .width
                - pipe_w)
                .max(0.0);
            canvas.draw_text(
                &batt_prefix,
                DipRect::new(br.x + 38.0, top_y + 0.5, prefix_w + 4.0, 22.0),
                &title_fmt,
                V5_TEXT_PRIMARY,
                None,
            )?;
            self.odometer.draw_text(
                canvas,
                DipRect::new(
                    br.x + 38.0 + prefix_w,
                    top_y + 0.5,
                    (180.0 - prefix_w).max(20.0),
                    22.0,
                ),
                &pct_str,
                &title_fmt,
                V5_TEXT_PRIMARY,
                5,
                now,
            )?;
            let gear_pill_size = 24.0;
            let details_pill_rect = DipRect::new(
                br.right() - 14.0 - gear_pill_size,
                top_y,
                gear_pill_size,
                gear_pill_size,
            );
            canvas.fill_rounded_rect(details_pill_rect, 4.0, details_pill_bg)?;
            ThemedIcon::stroke("Lucide.ChevronRight").draw(
                canvas,
                DipRect::new(
                    details_pill_rect.center_x() - 6.5,
                    details_pill_rect.center_y() - 6.5,
                    13.0,
                    13.0,
                ),
                chev_color,
            )?;

            let src_label = match self.snapshot.power_source {
                PowerSourceKind::Ac if self.snapshot.usb_c_pd_active => {
                    ctx.tr(StringKey::Power_Source_UsbC)
                }
                PowerSourceKind::Ac => ctx.tr(StringKey::Battery_AC),
                PowerSourceKind::Battery => ctx.tr(StringKey::Battery),
                PowerSourceKind::Unknown => EM_DASH,
            };
            let watts_label = format_signed_watts(ctx.locale, self.snapshot.battery_power_watts);
            let tel_fmt = TextFormatKey::new(
                TypographyTokens::FONT_FAMILY,
                TypographyTokens::FONT_SIZE_CONTROL,
                TextWeight::Medium,
                ctx.locale.code(),
            )
            .with_tabular(true)
            .with_align(TextAlign::Leading, VerticalAlign::Center);
            let tel_pipe_w = canvas
                .text_cache_mut()
                .measure_text("|", &tel_fmt, 120.0, 22.0, None)?
                .width;
            let watts_w = (canvas
                .text_cache_mut()
                .measure_text(&format!("{watts_label}|"), &tel_fmt, 120.0, 22.0, None)?
                .width
                - tel_pipe_w)
                .max(0.0);
            let src_prefix = format!("{src_label} • ");
            let src_w = (canvas
                .text_cache_mut()
                .measure_text(&format!("{src_prefix}|"), &tel_fmt, 160.0, 22.0, None)?
                .width
                - tel_pipe_w)
                .max(0.0);
            let tel_right = details_pill_rect.x - 10.0;
            let watts_x = tel_right - watts_w;
            canvas.draw_text(
                &src_prefix,
                DipRect::new(watts_x - src_w, top_y, src_w + 2.0, 22.0),
                &tel_fmt,
                V5_TEXT_SECONDARY,
                None,
            )?;
            self.odometer.draw_text(
                canvas,
                DipRect::new(watts_x, top_y, watts_w + 2.0, 22.0),
                &watts_label,
                &tel_fmt,
                V5_TEXT_SECONDARY,
                6,
                now,
            )?;

            let meter_rect = DipRect::new(
                br.x + 14.0,
                br.bottom() - 17.0,
                (br.width - 28.0).max(0.0),
                5.0,
            );
            let meter_fill = match self.snapshot.battery_state {
                BatteryCardState::Charging => V5_ECO_GREEN,
                BatteryCardState::DischargingOnAc => V5_PERF_AMBER,
                _ => V5_CYAN,
            };
            self.battery_meter.draw(
                canvas,
                meter_rect,
                self.snapshot.battery_percent.map(|p| p as f32),
                meter_fill,
                &v5_theme,
                &self.motion,
            )?;
        }

        canvas.pop_clip();
        let mut scroll_state = self.scroll;
        scroll_state.viewport_height = layout.scroll_viewport.height;
        scroll_state.content_height = layout.content_height;
        draw_scrollbar_if_needed(canvas, layout.scroll_viewport, scroll_state, ctx)?;

        // Dropdown Popups
        if let Some((key, progress, _)) = self
            .popup
            .render_target(&self.motion, DASHBOARD_POPUP_NODE_BASE)
        {
            if key == POPUP_KEY_REFRESH && !self.snapshot.refresh_rates_hz.is_empty() {
                let popup = self.refresh_popup(&layout, frame.window_size);
                let items: Vec<(String, String, bool)> = self
                    .snapshot
                    .refresh_rates_hz
                    .iter()
                    .enumerate()
                    .map(|(i, &hz)| {
                        (
                            format!("Dashboard.RefreshRate.Item.{i}"),
                            format!("{hz} Hz"),
                            self.snapshot.selected_refresh_rate_hz == Some(hz),
                        )
                    })
                    .collect();
                self.draw_dropdown_popup(canvas, &popup, &items, progress, ctx)?;
            } else if key == POPUP_KEY_DISPLAY
                && let Some(dsr) = layout.display_selector_rect
                && self.snapshot.displays.len() > 1
            {
                let popup = self.display_popup(dsr, frame.window_size, ctx);
                let items: Vec<(String, String, bool)> = (0..self.snapshot.displays.len())
                    .map(|i| {
                        (
                            format!("Dashboard.DisplaySelector.Item.{i}"),
                            self.snapshot.display_label(i, ctx).unwrap_or_default(),
                            self.snapshot.selected_display_index == i,
                        )
                    })
                    .collect();
                self.draw_dropdown_popup(canvas, &popup, &items, progress, ctx)?;
            }
        }

        Ok(())
    }

    fn set_motion_allowed(&mut self, allowed: bool) {
        self.motion.set_animations_allowed(allowed);
        self.odometer.set_animations_allowed(allowed);
        if !allowed {
            self.battery_meter.clear(&mut self.motion);
        }
    }

    fn has_open_popup(&self) -> bool {
        self.refresh_dropdown_open || self.display_dropdown_open || self.popup.open_key().is_some()
    }

    fn is_popup_item_hovered(&self) -> bool {
        self.popup.hovered_index.is_some()
    }

    fn cancel_pointer(&mut self) {
        self.hovered_id = None;
        self.pressed_id = None;
        if self.dragging_slider.take().is_some() {
            self.cpu_boost_slider.cancel_drag();
            self.gpu_boost_slider.cancel_drag();
        }
        self.refresh_dropdown_open = false;
        self.display_dropdown_open = false;
        self.popup = DropdownPopupState::default();
    }

    fn on_hidden(&mut self) -> Vec<ViewAction> {
        self.cancel_pointer();
        self.motion.clear_all();
        self.odometer.clear();
        self.battery_meter = BatteryMeterState::new(0x1090);
        Vec::new()
    }

    fn handle_pointer_move(&mut self, pt: DipPoint, ctx: &ViewContext) -> bool {
        self.sync_motion_allowed(ctx);
        if let Some(is_gpu) = self.dragging_slider {
            let (_, layout) = self.compute_layout(ctx, ctx.max_work_height_dip);
            let now = Instant::now();
            if is_gpu {
                self.gpu_boost_slider
                    .drag_to_x(layout.gpu_slider_track, pt.x, now);
            } else {
                self.cpu_boost_slider
                    .drag_to_x(layout.cpu_slider_track, pt.x, now);
            }
            return true;
        }
        if self.has_open_popup() {
            let (window_size, layout) = self.compute_layout(ctx, ctx.max_work_height_dip);
            let hovered = if self.refresh_dropdown_open {
                self.refresh_popup(&layout, window_size).hit(pt)
            } else if self.display_dropdown_open {
                let anchor = layout
                    .display_selector_rect
                    .unwrap_or(layout.refresh_combo_rect);
                self.display_popup(anchor, window_size, ctx).hit(pt)
            } else {
                None
            };
            let changed = self.popup.hovered_index != hovered;
            self.popup.hovered_index = hovered;
            return changed;
        }
        let frame = self.build_frame(ctx, ctx.max_work_height_dip);
        let next = frame
            .hit_control(pt)
            .filter(|c| c.is_enabled)
            .map(|c| c.automation_id.clone());
        if next != self.hovered_id {
            let now = Instant::now();
            let prev = self.hovered_id.clone();
            self.hovered_id = next.clone();
            if let Some(ref prev_id) = prev {
                let prev_state = InteractionState {
                    hovered: true,
                    pressed: self.pressed_id.as_deref() == Some(prev_id.as_str()),
                    ..Default::default()
                };
                let next_state = self.state_for(prev_id, true);
                self.animate_control_bg(prev_id, prev_state, next_state, DURATION_HOVER, now);
            }
            if let Some(ref new_id) = next {
                let prev_state = InteractionState {
                    hovered: false,
                    pressed: self.pressed_id.as_deref() == Some(new_id.as_str()),
                    ..Default::default()
                };
                let next_state = self.state_for(new_id, true);
                self.animate_control_bg(new_id, prev_state, next_state, DURATION_HOVER, now);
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
        let frame = self.build_frame(ctx, ctx.max_work_height_dip);
        let hit_id = frame
            .hit_control(pt)
            .filter(|c| c.is_enabled)
            .map(|c| c.automation_id.clone());
        if let Some(ref id) = hit_id {
            if id == FAN_CPU_SLIDER_ID || id == FAN_GPU_SLIDER_ID {
                let (_, layout) = self.compute_layout(ctx, ctx.max_work_height_dip);
                if let Some(track) = self.slider_rect_for_id(id, &layout) {
                    let is_gpu = id == FAN_GPU_SLIDER_ID;
                    let now = Instant::now();
                    if is_gpu {
                        self.gpu_boost_slider.state.disabled = !self.snapshot.fan_controls_enabled;
                        self.gpu_boost_slider.drag_to_x(track, pt.x, now);
                    } else {
                        self.cpu_boost_slider.state.disabled = !self.snapshot.fan_controls_enabled;
                        self.cpu_boost_slider.drag_to_x(track, pt.x, now);
                    }
                    self.dragging_slider = Some(is_gpu);
                    self.pressed_id = hit_id;
                    return Vec::new();
                }
            }
            let prev_state = self.state_for(id, true);
            let next_state = InteractionState {
                pressed: true,
                ..prev_state
            };
            self.animate_control_bg(id, prev_state, next_state, DURATION_PRESS, Instant::now());
        }
        self.pressed_id = hit_id;
        Vec::new()
    }

    fn handle_pointer_up(
        &mut self,
        pt: DipPoint,
        button: MouseButton,
        ctx: &ViewContext,
    ) -> Vec<ViewAction> {
        self.sync_motion_allowed(ctx);
        if let Some(is_gpu) = self.dragging_slider.take() {
            self.pressed_id = None;
            let (_, layout) = self.compute_layout(ctx, ctx.max_work_height_dip);
            let now = Instant::now();
            if is_gpu {
                self.gpu_boost_slider
                    .drag_to_x(layout.gpu_slider_track, pt.x, now);
                let _ = self.gpu_boost_slider.end_drag();
            } else {
                self.cpu_boost_slider
                    .drag_to_x(layout.cpu_slider_track, pt.x, now);
                let _ = self.cpu_boost_slider.end_drag();
            }
            if button == MouseButton::Left && self.snapshot.fan_controls_enabled {
                return self.commit_fan_sliders_action();
            }
            return Vec::new();
        }

        let pressed = self.pressed_id.take();
        if let Some(ref id) = pressed {
            let prev_state = InteractionState {
                pressed: true,
                ..self.state_for(id, true)
            };
            let next_state = self.state_for(id, true);
            self.animate_control_bg(id, prev_state, next_state, DURATION_PRESS, Instant::now());
        }
        if button != MouseButton::Left {
            return Vec::new();
        }
        let frame = self.build_frame(ctx, ctx.max_work_height_dip);
        let Some(hit) = frame.hit_control(pt) else {
            self.refresh_dropdown_open = false;
            self.display_dropdown_open = false;
            self.popup
                .dismiss(&mut self.motion, DASHBOARD_POPUP_NODE_BASE, Instant::now());
            return Vec::new();
        };
        if pressed.as_deref() != Some(hit.automation_id.as_str()) || !hit.is_enabled {
            self.refresh_dropdown_open = false;
            self.display_dropdown_open = false;
            self.popup
                .dismiss(&mut self.motion, DASHBOARD_POPUP_NODE_BASE, Instant::now());
            return Vec::new();
        }

        let id = hit.automation_id.as_str();
        if let Some(idx_str) = id.strip_prefix("Dashboard.RefreshRate.Item.") {
            self.refresh_dropdown_open = false;
            self.popup
                .dismiss(&mut self.motion, DASHBOARD_POPUP_NODE_BASE, Instant::now());
            if let Ok(idx) = idx_str.parse::<usize>()
                && let Some(&hz) = self.snapshot.refresh_rates_hz.get(idx)
                && self.snapshot.selected_refresh_rate_hz != Some(hz)
            {
                return vec![ViewAction::SelectRefreshRateHz(hz)];
            }
            return Vec::new();
        }
        if let Some(idx_str) = id.strip_prefix("Dashboard.DisplaySelector.Item.") {
            self.display_dropdown_open = false;
            self.popup
                .dismiss(&mut self.motion, DASHBOARD_POPUP_NODE_BASE, Instant::now());
            return idx_str
                .parse::<usize>()
                .map(|idx| self.select_display(idx))
                .unwrap_or_default();
        }
        if id == "Dashboard.RefreshRate" {
            self.display_dropdown_open = false;
            if !self.snapshot.refresh_rates_hz.is_empty() {
                self.refresh_dropdown_open = !self.refresh_dropdown_open;
                self.popup.set_open(
                    &mut self.motion,
                    DASHBOARD_POPUP_NODE_BASE,
                    self.refresh_dropdown_open.then_some(POPUP_KEY_REFRESH),
                    Instant::now(),
                );
            }
            return Vec::new();
        }
        if id == "Dashboard.DisplaySelector" {
            self.refresh_dropdown_open = false;
            if self.snapshot.displays.len() > 1 {
                self.display_dropdown_open = !self.display_dropdown_open;
                self.popup.set_open(
                    &mut self.motion,
                    DASHBOARD_POPUP_NODE_BASE,
                    self.display_dropdown_open.then_some(POPUP_KEY_DISPLAY),
                    Instant::now(),
                );
            }
            return Vec::new();
        }
        if self.refresh_dropdown_open || self.display_dropdown_open {
            self.refresh_dropdown_open = false;
            self.display_dropdown_open = false;
            self.popup
                .dismiss(&mut self.motion, DASHBOARD_POPUP_NODE_BASE, Instant::now());
            return Vec::new();
        }
        if id == "BtnClose" {
            return vec![ViewAction::CloseWindow(WindowSurfaceId::Dashboard)];
        }
        if id == TOPBAR_MINIMIZE_ID {
            return vec![ViewAction::MinimizeWindow(WindowSurfaceId::Dashboard)];
        }
        if id == RAIL_ITEM_HOME {
            self.set_active_tab(DashboardRailTab::Home);
            return Vec::new();
        }
        if id == RAIL_ITEM_SCENARIO {
            self.set_active_tab(DashboardRailTab::Scenario);
            return Vec::new();
        }
        if id == FAN_MODE_AUTO_ID {
            return vec![ViewAction::SetFanControlMode(FanControlMode::Auto)];
        }
        if id == FAN_MODE_MAX_ID {
            return vec![ViewAction::SetFanControlMode(FanControlMode::Max)];
        }
        if id == FAN_MODE_CUSTOM_ID {
            return vec![ViewAction::SetFanControlMode(FanControlMode::Custom)];
        }
        if id == ids::BATTERY_DETAILS {
            return vec![ViewAction::OpenWindow(WindowSurfaceId::Battery)];
        }
        if id == "Dashboard.AutoRefresh" {
            return vec![ViewAction::SetAutoRefreshRate(
                !self.snapshot.auto_refresh_enabled,
            )];
        }
        for mode in PowerMode::ALL {
            if id == Self::mode_automation_id(mode) {
                return vec![ViewAction::SetPowerMode(mode)];
            }
        }
        for tile in DASHBOARD_GPU_TILE_ORDER {
            if id == Self::gpu_automation_id(tile) {
                return vec![ViewAction::SetGpuMuxMode(tile)];
            }
        }
        for (surface, _) in DASHBOARD_NAV_GRID {
            if id == Self::nav_automation_id(surface) {
                return vec![ViewAction::OpenWindow(surface)];
            }
        }
        Vec::new()
    }

    fn handle_mouse_wheel(&mut self, pt: DipPoint, delta_notches: f32, ctx: &ViewContext) -> bool {
        if self.refresh_dropdown_open && !self.snapshot.refresh_rates_hz.is_empty() {
            let (win_size, layout) = self.compute_layout(ctx, ctx.max_work_height_dip);
            let popup = self.refresh_popup(&layout, win_size);
            if popup.rect.contains(pt) && popup.max_scroll() > 0.5 {
                return self.popup.scroll_by(&popup, delta_notches);
            }
            self.sync_motion_allowed(ctx);
            self.refresh_dropdown_open = false;
            self.popup
                .dismiss(&mut self.motion, DASHBOARD_POPUP_NODE_BASE, Instant::now());
            return true;
        }
        if self.display_dropdown_open && self.snapshot.displays.len() > 1 {
            let (win_size, layout) = self.compute_layout(ctx, ctx.max_work_height_dip);
            if let Some(dsr) = layout.display_selector_rect {
                let popup = self.display_popup(dsr, win_size, ctx);
                if popup.rect.contains(pt) && popup.max_scroll() > 0.5 {
                    return self.popup.scroll_by(&popup, delta_notches);
                }
            }
            self.sync_motion_allowed(ctx);
            self.display_dropdown_open = false;
            self.popup
                .dismiss(&mut self.motion, DASHBOARD_POPUP_NODE_BASE, Instant::now());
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
        let _ = self.odometer.tick(now);
        self.popup
            .clear_settled(&self.motion, DASHBOARD_POPUP_NODE_BASE);
        Vec::new()
    }

    fn next_deadline(&self) -> Option<Instant> {
        let now = Instant::now();
        match (
            self.motion.next_deadline(now),
            self.odometer.next_deadline(now),
        ) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::common::vk;
    use preysense_i18n::Locale;
    use preysense_ui::theme::ThemeTokens;

    #[test]
    fn dashboard_frame_exposes_all_mode_gpu_battery_and_nav_automation_ids() {
        let ctx = ViewContext::new(
            WindowSurfaceId::Dashboard,
            ThemeTokens::default(),
            Locale::EnUs,
        );
        let view = DashboardView::new(DashboardSnapshot {
            battery_percent: Some(72),
            battery_power_watts: Some(-14.3),
            power_source: PowerSourceKind::Battery,
            battery_state: BatteryCardState::Discharging,
            fan_mode: FanControlMode::Custom,
            update_available: true,
            ..Default::default()
        });
        let frame = view.build_frame(&ctx, 900.0);
        assert_eq!(ctx.spec.width_dip, 1080);
        assert_eq!(ctx.spec.height_dip, Some(680));
        assert!(ctx.spec.show_in_taskbar);
        assert_eq!(ctx.spec.automation_id, "Dashboard.Window");
        assert_eq!(frame.window_size.width, 1080.0);
        assert_eq!(frame.window_size.height, 680.0);

        for expected in [
            ids::MODE_ECO,
            ids::MODE_QUIET,
            ids::MODE_BALANCED,
            ids::MODE_PERFORMANCE,
            ids::MODE_TURBO,
            ids::BATTERY_DETAILS,
            ids::BATTERY_POWER_VALUE,
            ids::BATTERY_LEVEL_BAR,
            ids::NAV_TUNING,
            ids::NAV_LIGHTING,
            ids::NAV_GAMES,
            ids::NAV_OVERLAY,
            ids::NAV_SETTINGS,
            RAIL_ITEM_HOME,
            RAIL_ITEM_SCENARIO,
            FAN_MODE_AUTO_ID,
            FAN_MODE_MAX_ID,
            FAN_MODE_CUSTOM_ID,
            FAN_CPU_SLIDER_ID,
            FAN_GPU_SLIDER_ID,
            TOPBAR_MINIMIZE_ID,
            "BtnClose",
        ] {
            assert!(frame.find_control(expected).is_some(), "missing {expected}");
        }
        assert!(frame.find_control(ids::NAV_FANS).is_none());
        assert_eq!(frame.find_control(ids::NAV_TUNING).unwrap().name, "Tuning");
    }

    #[test]
    fn clicking_mode_tile_nav_button_fan_and_close_emits_typed_actions() {
        let ctx = ViewContext::new(
            WindowSurfaceId::Dashboard,
            ThemeTokens::default(),
            Locale::EnUs,
        );
        let mut view = DashboardView::default();
        let frame = view.build_frame(&ctx, 900.0);

        let turbo = frame.find_control(ids::MODE_TURBO).unwrap().rect;
        let pt = DipPoint::new(turbo.center_x(), turbo.center_y());
        let _ = view.handle_pointer_down(pt, MouseButton::Left, &ctx);
        assert_eq!(
            view.handle_pointer_up(pt, MouseButton::Left, &ctx),
            vec![ViewAction::SetPowerMode(PowerMode::Turbo)]
        );

        let fan_max = frame.find_control(FAN_MODE_MAX_ID).unwrap().rect;
        let fp = DipPoint::new(fan_max.center_x(), fan_max.center_y());
        let _ = view.handle_pointer_down(fp, MouseButton::Left, &ctx);
        assert_eq!(
            view.handle_pointer_up(fp, MouseButton::Left, &ctx),
            vec![ViewAction::SetFanControlMode(FanControlMode::Max)]
        );

        let tuning = frame.find_control(ids::NAV_TUNING).unwrap().rect;
        let tp = DipPoint::new(tuning.center_x(), tuning.center_y());
        let _ = view.handle_pointer_down(tp, MouseButton::Left, &ctx);
        assert_eq!(
            view.handle_pointer_up(tp, MouseButton::Left, &ctx),
            vec![ViewAction::OpenWindow(WindowSurfaceId::ModeSettings)]
        );

        let settings = frame.find_control(ids::NAV_SETTINGS).unwrap().rect;
        let sp = DipPoint::new(settings.center_x(), settings.center_y());
        let _ = view.handle_pointer_down(sp, MouseButton::Left, &ctx);
        assert_eq!(
            view.handle_pointer_up(sp, MouseButton::Left, &ctx),
            vec![ViewAction::OpenWindow(WindowSurfaceId::Settings)]
        );

        let min_btn = frame.find_control(TOPBAR_MINIMIZE_ID).unwrap().rect;
        let mp = DipPoint::new(min_btn.center_x(), min_btn.center_y());
        let _ = view.handle_pointer_down(mp, MouseButton::Left, &ctx);
        assert_eq!(
            view.handle_pointer_up(mp, MouseButton::Left, &ctx),
            vec![ViewAction::MinimizeWindow(WindowSurfaceId::Dashboard)]
        );

        let close = frame.find_control("BtnClose").unwrap().rect;
        let cp = DipPoint::new(close.center_x(), close.center_y());
        let _ = view.handle_pointer_down(cp, MouseButton::Left, &ctx);
        assert_eq!(
            view.handle_pointer_up(cp, MouseButton::Left, &ctx),
            vec![ViewAction::CloseWindow(WindowSurfaceId::Dashboard)]
        );

        // Positive charging power must be explicitly signed (`+12.5 W`).
        let charging = DashboardView::new(DashboardSnapshot {
            battery_percent: Some(65),
            battery_power_watts: Some(12.5),
            power_source: PowerSourceKind::Ac,
            battery_state: BatteryCardState::Charging,
            ..Default::default()
        });
        assert_eq!(
            charging
                .build_frame(&ctx, 900.0)
                .find_control(ids::BATTERY_POWER_VALUE)
                .unwrap()
                .value
                .as_deref(),
            Some("+12.5 W")
        );
    }

    #[test]
    fn custom_fan_sliders_drag_and_commit_percentage_and_scenario_tab_switches() {
        let ctx = ViewContext::new(
            WindowSurfaceId::Dashboard,
            ThemeTokens::default(),
            Locale::EnUs,
        );
        let mut view = DashboardView::new(DashboardSnapshot {
            fan_mode: FanControlMode::Custom,
            cpu_boost_percent: 40,
            gpu_boost_percent: 60,
            ..Default::default()
        });
        let frame = view.build_frame(&ctx, 900.0);
        let cpu_track = frame.find_control(FAN_CPU_SLIDER_ID).unwrap().rect;
        let right_pt = DipPoint::new(cpu_track.right() - 15.0, cpu_track.center_y());
        let _ = view.handle_pointer_down(right_pt, MouseButton::Left, &ctx);
        assert!(view.handle_pointer_move(right_pt, &ctx));
        assert_eq!(
            view.handle_pointer_up(right_pt, MouseButton::Left, &ctx),
            vec![ViewAction::SetFanBoostPercent { cpu: 100, gpu: 60 }]
        );

        // Switching to Scenario rail tab shows Scenario controls and keeps Tuning shortcut.
        let scenario = frame.find_control(RAIL_ITEM_SCENARIO).unwrap().rect;
        let sp = DipPoint::new(scenario.center_x(), scenario.center_y());
        let _ = view.handle_pointer_down(sp, MouseButton::Left, &ctx);
        assert!(
            view.handle_pointer_up(sp, MouseButton::Left, &ctx)
                .is_empty()
        );
        assert_eq!(view.active_tab(), DashboardRailTab::Scenario);

        let scenario_frame = view.build_frame(&ctx, 900.0);
        assert!(scenario_frame.find_control(ids::NAV_TUNING).is_some());
        assert!(scenario_frame.find_control(FAN_GPU_SLIDER_ID).is_some());
    }

    #[test]
    fn hidpi_work_area_clamps_dashboard_dimensions_cleanly() {
        let mut ctx = ViewContext::new(
            WindowSurfaceId::Dashboard,
            ThemeTokens::default(),
            Locale::EnUs,
        );
        ctx.max_work_width_dip = 944.0;
        let view = DashboardView::default();
        let frame = view.build_frame(&ctx, 500.0);
        assert_eq!(frame.window_size.width, 944.0);
        assert_eq!(frame.window_size.height, 500.0);
    }

    #[test]
    fn refresh_rate_dropdown_opens_selects_and_closes_without_inline_confirm() {
        let ctx = ViewContext::new(
            WindowSurfaceId::Dashboard,
            ThemeTokens::default(),
            Locale::EnUs,
        );
        let mut view = DashboardView::new(DashboardSnapshot {
            refresh_rates_hz: vec![60, 120, 144, 165, 200, 240, 300],
            selected_refresh_rate_hz: Some(240),
            ..Default::default()
        });
        let frame = view.build_frame(&ctx, 900.0);
        assert!(frame.find_control("Dashboard.KeepRefresh").is_none());
        assert!(frame.find_control("Dashboard.RevertRefresh").is_none());

        let combo = frame.find_control("Dashboard.RefreshRate").unwrap().rect;
        let cp = DipPoint::new(combo.center_x(), combo.center_y());
        let _ = view.handle_pointer_down(cp, MouseButton::Left, &ctx);
        assert!(
            view.handle_pointer_up(cp, MouseButton::Left, &ctx)
                .is_empty()
        );
        assert!(view.refresh_dropdown_open);

        let (win_size, layout) = view.compute_layout(&ctx, 900.0);
        let popup = view.refresh_popup(&layout, win_size);
        assert!(popup.rect.right() <= win_size.width);
        assert!(popup.rect.bottom() <= win_size.height);

        // Escape is a no-op across the app; clicking outside dismisses the dropdown.
        assert!(view.handle_key_down(vk::ESCAPE, &ctx).is_empty());
        assert!(view.refresh_dropdown_open);
        let outside = DipPoint::new(10.0, 10.0);
        let _ = view.handle_pointer_down(outside, MouseButton::Left, &ctx);
        let _ = view.handle_pointer_up(outside, MouseButton::Left, &ctx);
        assert!(!view.refresh_dropdown_open);

        // Reopen and pick 60 Hz (index 0).
        let _ = view.handle_pointer_down(cp, MouseButton::Left, &ctx);
        assert!(
            view.handle_pointer_up(cp, MouseButton::Left, &ctx)
                .is_empty()
        );
        let open_frame = view.build_frame(&ctx, 900.0);
        let item0 = open_frame
            .find_control("Dashboard.RefreshRate.Item.0")
            .expect("60 Hz popup item")
            .rect;
        let ip = DipPoint::new(item0.center_x(), item0.center_y());
        let _ = view.handle_pointer_down(ip, MouseButton::Left, &ctx);
        assert_eq!(
            view.handle_pointer_up(ip, MouseButton::Left, &ctx),
            vec![ViewAction::SelectRefreshRateHz(60)]
        );
        assert!(!view.refresh_dropdown_open);
    }

    fn display_target(path: &str, internal: bool, hz: u32) -> DisplayTarget {
        let mode = preysense_core::display::DisplayMode {
            width: 2560,
            height: 1600,
            bits_per_pel: 32,
            display_frequency: hz,
            ..Default::default()
        };
        DisplayTarget {
            binding: Some(preysense_core::display::DisplayRouteBinding {
                monitor_path: path.into(),
                source_adapter: 1,
                source_id: u32::from(internal),
                source_name: format!(r"\\.\DISPLAY{}", u32::from(internal) + 1),
                target_adapter: 1,
                target_id: u32::from(internal),
                mode: Some(mode),
            }),
            name: None,
            is_internal: internal,
            gpu_name: Some(if internal { "iGPU" } else { "dGPU" }.into()),
            is_primary: !internal,
            current_rate: hz,
            compatible_rates: vec![60, hz],
            write_block: DisplayWriteBlock::None,
        }
    }

    #[test]
    fn display_selector_defaults_to_internal_and_emits_external_identity() {
        let ctx = ViewContext::new(
            WindowSurfaceId::Dashboard,
            ThemeTokens::default(),
            Locale::EnUs,
        );
        let ext_path = r"\\?\DISPLAY#EXT#1#{g}";
        let summary = ActiveDisplaySummary::from_targets(vec![
            display_target(ext_path, false, 144),
            display_target(r"\\?\DISPLAY#INT#2#{g}", true, 240),
        ]);
        let mut snapshot = DashboardSnapshot::default();
        assert_eq!(
            snapshot
                .apply_display_summary(&summary, "internal", None)
                .as_deref(),
            Some("internal")
        );
        assert_eq!(snapshot.selected_display_index, 1);
        assert_eq!(snapshot.active_adapter_name.as_deref(), Some("iGPU"));
        assert_eq!(snapshot.refresh_rates_hz, vec![60, 240]);
        assert_eq!(snapshot.selected_refresh_rate_hz, Some(240));
        assert!(snapshot.show_auto_refresh);

        let mut view = DashboardView::new(snapshot.clone());
        let frame = view.build_frame(&ctx, 900.0);
        let selector = frame.find_control("Dashboard.DisplaySelector").unwrap();
        assert_eq!(
            selector.value.as_deref(),
            Some(ctx.tr(StringKey::Display_BuiltInDisplay))
        );
        let sp = DipPoint::new(selector.rect.center_x(), selector.rect.center_y());
        let _ = view.handle_pointer_down(sp, MouseButton::Left, &ctx);
        let _ = view.handle_pointer_up(sp, MouseButton::Left, &ctx);
        let open = view.build_frame(&ctx, 900.0);
        let item = open
            .find_control("Dashboard.DisplaySelector.Item.0")
            .unwrap();
        assert_eq!(item.name, ctx.tr(StringKey::Display_ExternalMonitor));
        let ip = DipPoint::new(item.rect.center_x(), item.rect.center_y());
        let _ = view.handle_pointer_down(ip, MouseButton::Left, &ctx);
        assert_eq!(
            view.handle_pointer_up(ip, MouseButton::Left, &ctx),
            vec![ViewAction::SelectDisplay(ext_path.into())]
        );
        assert_eq!(view.snapshot.refresh_rates_hz, vec![60, 144]);
        assert_eq!(view.snapshot.selected_refresh_rate_hz, Some(144));
        assert!(!view.snapshot.show_auto_refresh);

        view.display_dropdown_open = true;
        assert!(view.handle_key_down(vk::DOWN, &ctx).is_empty());
        assert!(view.handle_key_down(vk::RETURN, &ctx).is_empty());
        assert!(view.handle_key_down(vk::ESCAPE, &ctx).is_empty());
        assert!(view.display_dropdown_open);

        assert_eq!(
            snapshot
                .apply_display_summary(&summary, ext_path, Some(60))
                .as_deref(),
            Some(ext_path)
        );
        assert_eq!(snapshot.selected_refresh_rate_hz, Some(60));
        assert_eq!(
            snapshot
                .apply_display_summary(&summary, "gone", Some(60))
                .as_deref(),
            Some("internal")
        );
        assert_eq!(snapshot.selected_refresh_rate_hz, Some(240));

        let mut shared = summary.targets.clone();
        shared[1].write_block = DisplayWriteBlock::SharedSource;
        let shared = ActiveDisplaySummary::from_targets(shared);
        let _ = snapshot.apply_display_summary(&shared, "internal", Some(60));
        assert!(snapshot.refresh_rates_hz.is_empty());
        assert_eq!(snapshot.selected_refresh_rate_hz, Some(240));
        assert_eq!(
            snapshot.display_block_key(),
            Some(StringKey::Display_SharedSource)
        );
    }

    #[test]
    fn default_dashboard_has_no_fabricated_refresh_rates_and_disabled_controls_ignore_input() {
        let ctx = ViewContext::new(
            WindowSurfaceId::Dashboard,
            ThemeTokens::default(),
            Locale::EnUs,
        );
        let mut view = DashboardView::new(DashboardSnapshot {
            available_modes: vec![PowerMode::Eco, PowerMode::Quiet, PowerMode::Balanced],
            ..Default::default()
        });
        assert!(view.snapshot.refresh_rates_hz.is_empty());
        assert_eq!(view.snapshot.selected_refresh_rate_hz, None);
        let frame = view.build_frame(&ctx, 900.0);

        let rr = frame.find_control("Dashboard.RefreshRate").unwrap();
        assert!(!rr.is_enabled);
        let rpt = DipPoint::new(rr.rect.center_x(), rr.rect.center_y());
        assert!(!view.handle_pointer_move(rpt, &ctx));
        assert!(
            view.handle_pointer_down(rpt, MouseButton::Left, &ctx)
                .is_empty()
        );
        assert!(view.pressed_id.is_none());
        assert!(
            view.handle_pointer_up(rpt, MouseButton::Left, &ctx)
                .is_empty()
        );
        assert!(!view.refresh_dropdown_open);

        let turbo = frame.find_control(ids::MODE_TURBO).unwrap();
        assert!(!turbo.is_enabled);
        let tpt = DipPoint::new(turbo.rect.center_x(), turbo.rect.center_y());
        assert!(!view.handle_pointer_move(tpt, &ctx));
        assert!(
            view.handle_pointer_down(tpt, MouseButton::Left, &ctx)
                .is_empty()
        );
        assert!(view.pressed_id.is_none());
        assert!(
            view.handle_pointer_up(tpt, MouseButton::Left, &ctx)
                .is_empty()
        );
    }

    #[test]
    fn dashboard_unavailable_readings_show_em_dash_and_localizes_all_7_locales() {
        let view = DashboardView::default();
        for locale in Locale::ALL {
            let ctx = ViewContext::new(WindowSurfaceId::Dashboard, ThemeTokens::default(), locale);
            let frame = view.build_frame(&ctx, 900.0);
            let power = frame.find_control(ids::BATTERY_POWER_VALUE).unwrap();
            assert_eq!(power.value.as_deref(), Some(EM_DASH));
            assert!(
                !frame
                    .find_control(ids::NAV_SETTINGS)
                    .unwrap()
                    .name
                    .is_empty()
            );
            let combined = frame.find_control(ids::NAV_TUNING).unwrap();
            assert_eq!(combined.name, ctx.tr(StringKey::Tuning));
        }
    }

    #[test]
    fn left_navigation_rail_has_non_overlapping_items_and_correct_routing() {
        let ctx = ViewContext::new(
            WindowSurfaceId::Dashboard,
            ThemeTokens::default(),
            Locale::EnUs,
        );
        let view = DashboardView::default();
        let (_, layout) = view.compute_layout(&ctx, 900.0);
        assert_eq!(layout.rail_items.len(), 6);
        for w in layout.rail_items.windows(2) {
            assert!(w[0].rect.bottom() < w[1].rect.y);
            assert!((w[0].rect.width - w[1].rect.width).abs() < 0.01);
        }
        let frame = view.build_frame(&ctx, 900.0);
        for entry in &layout.rail_items {
            assert!(
                frame.find_control(entry.id).is_some(),
                "missing {}",
                entry.id
            );
        }
    }

    #[test]
    fn cpu_and_gpu_pills_display_live_power_with_em_dash_when_unavailable() {
        let ctx = ViewContext::new(
            WindowSurfaceId::Dashboard,
            ThemeTokens::default(),
            Locale::EnUs,
        );
        let view = DashboardView::new(DashboardSnapshot {
            cpu_temp_c: Some(52.0),
            cpu_power_watts: Some(18.4),
            cpu_rpm: Some(1810),
            gpu_temp_c: None,
            gpu_power_watts: None,
            gpu_rpm: Some(1855),
            ..Default::default()
        });
        let frame = view.build_frame(&ctx, 900.0);
        assert_eq!(
            frame
                .find_control("Dashboard.CpuTelemetry")
                .and_then(|c| c.value.as_deref()),
            Some("CPU: 52 °C • 18.4 W • 1810 RPM")
        );
        assert_eq!(
            frame
                .find_control("Dashboard.GpuTelemetry")
                .and_then(|c| c.value.as_deref()),
            Some("GPU: — • — • 1855 RPM")
        );
    }

    #[test]
    fn battery_card_details_pill_is_whole_card_clickable_with_hand_cursor() {
        let mut ctx = ViewContext::new(
            WindowSurfaceId::Dashboard,
            ThemeTokens::default(),
            Locale::EnUs,
        );
        ctx.reduced_motion = true;
        let mut view = DashboardView::new(DashboardSnapshot {
            battery_percent: Some(80),
            battery_power_watts: Some(0.0),
            power_source: PowerSourceKind::Ac,
            ..Default::default()
        });
        let frame = view.build_frame(&ctx, 900.0);
        let card = frame.find_control(ids::BATTERY_DETAILS).unwrap();
        assert_eq!(card.kind, preysense_ui::uia::UiaControlKind::Button);
        let bar = frame.find_control(ids::BATTERY_LEVEL_BAR).unwrap();
        assert!(bar.rect.right() <= card.rect.right());
        assert_eq!(
            crate::views::common::cursor_for_control(card.kind, card.is_enabled),
            preysense_ui::window::CursorKind::Hand
        );

        let main_pt = DipPoint::new(card.rect.x + 24.0, card.rect.center_y());
        assert!(view.handle_pointer_move(main_pt, &ctx));
        let (hov_card, hov_pill, _) =
            battery_card_target_colors(view.state_for(ids::BATTERY_DETAILS, true));
        assert_ne!(hov_card, V5_CYAN);
        assert_ne!(hov_pill, V5_CYAN);
        let pill_pt = DipPoint::new(card.rect.right() - 28.0, card.rect.center_y());
        let _ = view.handle_pointer_down(main_pt, MouseButton::Left, &ctx);
        assert_eq!(
            view.handle_pointer_up(main_pt, MouseButton::Left, &ctx),
            vec![ViewAction::OpenWindow(WindowSurfaceId::Battery)]
        );
        let _ = view.handle_pointer_down(pill_pt, MouseButton::Left, &ctx);
        assert_eq!(
            view.handle_pointer_up(pill_pt, MouseButton::Left, &ctx),
            vec![ViewAction::OpenWindow(WindowSurfaceId::Battery)]
        );
    }
}
