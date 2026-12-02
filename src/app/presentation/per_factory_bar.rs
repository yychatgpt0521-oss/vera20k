//! Presentation & interaction owner for the experimental ①＋② Per-Factory
//! Production Queue UI (`[General] PerFactoryQueues=yes`).
//!
//! Draws the ① Compact Type-Grouped Bar and collapsible ② Left Floating
//! Scrollable Factory Drawer into screen-fixed [`TextHud`] lanes (`per_factory_fill`
//! and `per_factory_text`) right beside the right sidebar, and handles clicks,
//! double-click camera jumps, and mouse-wheel scrolling over the drawer.
//!
//! ## Dependency rules
//! - Part of the app layer — may depend on everything.

use winit::event::MouseButton;

use crate::app::AppState;
use crate::app::frontend::state::FrontendState;
use crate::app::input::commands::{preferred_command_owner, preferred_local_owner_name};
use crate::app::input::dispatch::selected_stable_ids_in_order;
use crate::app::match_runtime::state::MatchState;
use crate::app::persistence::PersistenceState;
use crate::app::presentation::picture_hud::covering;
use crate::app::presentation::sidebar_render::current_sidebar_view;
use crate::app::presentation::text_hud::TextHud;
use crate::app::renderer_state::RendererState;
use crate::app::state::PlatformState;
use crate::render::batch::SpriteInstance;
use crate::render::bit_font::BitFont;
use crate::sim::production::{self, PlayerFactorySlotView, ProductionCategory};
use crate::ui::per_factory::{
    FactoryDrawerFilter, PerFactoryBarLayout, PerFactoryHit, PerFactoryLayoutInputs,
    PerFactorySelection, PerFactoryUiState, ResolvedFactoryTarget, compute_layout,
    resolve_command_target, slots_for_tab,
};
use crate::ui::sidebar::{Rect, SidebarPart, SidebarTab, SidebarTheme};

/// Retained client state + geometry + text HUD for the ①＋② per-factory UI.
#[derive(Default)]
pub(crate) struct PerFactoryBarState {
    pub(crate) ui: PerFactoryUiState,
    pub(crate) layout: PerFactoryBarLayout,
    pub(crate) hud: TextHud,
    /// Last non-lent factory snapshot retained across frames when the frame
    /// cache is momentarily empty so the ①＋② UI never flickers.
    cached_slots: Vec<PlayerFactorySlotView>,
}

impl PerFactoryBarState {
    #[allow(dead_code, reason = "used on scenario reset")]
    pub(crate) fn reset(&mut self) {
        self.ui.reset();
        self.layout = PerFactoryBarLayout::default();
        self.cached_slots.clear();
    }
}

/// Faction-tinted palette matching Allied blue-steel, Soviet crimson-gold,
/// and Yuri dark-violet chrome.
struct BarPalette {
    bg: [f32; 3],
    bg_alpha: f32,
    border: [f32; 3],
    accent: [f32; 3],
    chip_idle: [f32; 3],
    chip_active: [f32; 3],
    row_bg: [f32; 3],
    row_focus: [f32; 3],
    progress_fill: [f32; 3],
    ready_fill: [f32; 3],
    hold_fill: [f32; 3],
    scoped_border: [f32; 3],
    text_main: [f32; 3],
    text_dim: [f32; 3],
}

fn palette_for_theme(theme: SidebarTheme) -> BarPalette {
    match theme {
        SidebarTheme::Soviet => BarPalette {
            bg: [0.11, 0.05, 0.05],
            bg_alpha: 0.90,
            border: [0.76, 0.24, 0.18],
            accent: [0.98, 0.78, 0.22],
            chip_idle: [0.22, 0.10, 0.10],
            chip_active: [0.46, 0.14, 0.12],
            row_bg: [0.16, 0.08, 0.08],
            row_focus: [0.34, 0.14, 0.12],
            progress_fill: [0.92, 0.34, 0.18],
            ready_fill: [0.24, 0.86, 0.34],
            hold_fill: [0.92, 0.74, 0.18],
            scoped_border: [0.98, 0.84, 0.25],
            text_main: [0.98, 0.94, 0.86],
            text_dim: [0.78, 0.68, 0.62],
        },
        SidebarTheme::Yuri => BarPalette {
            bg: [0.09, 0.06, 0.14],
            bg_alpha: 0.90,
            border: [0.58, 0.32, 0.78],
            accent: [0.90, 0.72, 0.98],
            chip_idle: [0.18, 0.11, 0.26],
            chip_active: [0.36, 0.18, 0.50],
            row_bg: [0.13, 0.09, 0.20],
            row_focus: [0.28, 0.16, 0.42],
            progress_fill: [0.72, 0.38, 0.96],
            ready_fill: [0.28, 0.90, 0.46],
            hold_fill: [0.92, 0.76, 0.22],
            scoped_border: [0.98, 0.84, 0.28],
            text_main: [0.95, 0.92, 0.99],
            text_dim: [0.74, 0.66, 0.84],
        },
        SidebarTheme::Allied => BarPalette {
            bg: [0.05, 0.09, 0.15],
            bg_alpha: 0.90,
            border: [0.26, 0.56, 0.86],
            accent: [0.96, 0.84, 0.32],
            chip_idle: [0.10, 0.18, 0.30],
            chip_active: [0.16, 0.34, 0.58],
            row_bg: [0.08, 0.14, 0.23],
            row_focus: [0.14, 0.28, 0.48],
            progress_fill: [0.26, 0.68, 0.98],
            ready_fill: [0.24, 0.88, 0.38],
            hold_fill: [0.95, 0.78, 0.20],
            scoped_border: [0.98, 0.84, 0.25],
            text_main: [0.94, 0.97, 1.00],
            text_dim: [0.68, 0.78, 0.88],
        },
    }
}

/// Whether the active match rules enable `[General] PerFactoryQueues=yes`.
pub(crate) fn is_enabled(frontend: &FrontendState, match_state: &MatchState) -> bool {
    crate::app::state::active_rules(frontend, match_state)
        .is_some_and(|rules| rules.general.per_factory_queues)
}

/// Live owned factory slots for the local player (empty when disabled or no sim).
///
/// Reads from the frame's captured [`SidebarSimInputs::factory_slots`] first so
/// it remains 100% populated even while [`SimHost`] has lent the live world to
/// the background simulation thread (when `presentation()` holds an entity-less
/// copy). Falls back to the live `runtime()` (never the entity-less copy) or
/// the retained `cached_slots` when no frame snapshot is present yet.
pub(crate) fn local_factory_slots(
    frontend: &FrontendState,
    match_state: &MatchState,
) -> Vec<PlayerFactorySlotView> {
    if !is_enabled(frontend, match_state) {
        return Vec::new();
    }
    if let Some(slots) = match_state
        .sim_runtime
        .frame()
        .and_then(|frame| frame.scene.ui.sidebar())
        .map(|sidebar| sidebar.factory_slots.clone())
    {
        return slots;
    }
    if !match_state.sim_runtime.is_lent()
        && let (Some(owner), Some(rt), Some(rules)) = (
            preferred_local_owner_name(match_state),
            match_state.sim_runtime.runtime(),
            crate::app::state::active_rules(frontend, match_state),
        )
    {
        return production::player_factory_slots_for_owner(&rt.simulation, rules, &owner);
    }
    match_state
        .match_presentation
        .per_factory_bar
        .cached_slots
        .clone()
}

fn current_selected_ids(frontend: &FrontendState, match_state: &MatchState) -> Vec<u64> {
    if !match_state.sim_runtime.is_lent()
        && let Some(rt) = match_state.sim_runtime.runtime()
    {
        let rules = crate::app::state::active_rules(frontend, match_state);
        return selected_stable_ids_in_order(
            Some(&rt.simulation),
            rules,
            &match_state.input.selection_order,
            match_state.input.selection_order_pending,
        );
    }
    // While the live simulation is lent to the worker thread, filter the UI
    // selection ledger against the captured PresentationFrame's live object
    // records instead of the entity-less presentation copy.
    if let Some(frame) = match_state.sim_runtime.frame() {
        return match_state
            .input
            .selection_order
            .iter()
            .copied()
            .filter(|&id| frame.object(id).is_some())
            .collect();
    }
    match_state.input.selection_order.clone()
}

/// Resolve the active `(target_building, scope_buildings)` for a sidebar cameo
/// order of `category` under `[General] PerFactoryQueues=yes`.
pub(crate) fn current_command_target(
    frontend: &FrontendState,
    match_state: &MatchState,
    persistence: &PersistenceState,
    category: ProductionCategory,
) -> ResolvedFactoryTarget {
    let slots = local_factory_slots(frontend, match_state);
    let six_tabs = persistence.options_profile.effective_six_tabs();
    let tab = tab_for_category(category, six_tabs);
    let tab_slots = slots_for_tab(&slots, tab, six_tabs);
    let selected = current_selected_ids(frontend, match_state);
    let selection = match_state
        .match_presentation
        .per_factory_bar
        .ui
        .selection(tab);
    resolve_command_target(selection, &tab_slots, &selected)
}

fn tab_for_category(category: ProductionCategory, six_tabs: bool) -> SidebarTab {
    match category {
        ProductionCategory::Building => SidebarTab::Building,
        ProductionCategory::Defense => SidebarTab::Defense,
        ProductionCategory::Infantry => SidebarTab::Infantry,
        ProductionCategory::Vehicle => SidebarTab::Vehicle,
        ProductionCategory::Aircraft => {
            if six_tabs {
                SidebarTab::Aircraft
            } else {
                SidebarTab::Vehicle
            }
        }
        ProductionCategory::Ship => {
            if six_tabs {
                SidebarTab::Naval
            } else {
                SidebarTab::Vehicle
            }
        }
    }
}

/// Recompute screen-space geometry for ①＋② bar/drawer from the live simulation.
pub(crate) fn refresh_layout(
    platform: &PlatformState,
    renderer: &RendererState,
    frontend: &FrontendState,
    match_state: &mut MatchState,
    persistence: &PersistenceState,
) {
    if !is_enabled(frontend, match_state) {
        match_state.match_presentation.per_factory_bar.layout = PerFactoryBarLayout::default();
        match_state
            .match_presentation
            .per_factory_bar
            .cached_slots
            .clear();
        return;
    }
    let Some(view) = current_sidebar_view(&match_state.match_presentation) else {
        match_state.match_presentation.per_factory_bar.layout = PerFactoryBarLayout::default();
        match_state
            .match_presentation
            .per_factory_bar
            .cached_slots
            .clear();
        return;
    };
    match_state.sim_runtime.ensure_frame();
    let active_tab = match_state.match_presentation.active_sidebar_tab;
    let six_tabs = persistence.options_profile.effective_six_tabs();
    let frame = crate::app::state::sidebar_frame(
        platform,
        persistence,
        renderer,
        &frontend.screen,
        &match_state.match_presentation.sidebar_layout_spec,
    );
    let column = frame.column();
    let sidebar_left_x = column.0 as f32;
    let spec = match_state.match_presentation.sidebar_layout_spec;
    let tab_origin = view.layout.origin(&spec, SidebarPart::Tabs);
    let anchor_top_y = frame
        .rect_to_frame(Rect {
            x: tab_origin[0],
            y: tab_origin[1],
            w: 1.0,
            h: 1.0,
        })
        .y;
    let scale = frame.scale();
    let screen_size = (
        renderer.render_width(&frontend.screen) as f32,
        renderer.render_height(&frontend.screen) as f32,
    );

    let slots = local_factory_slots(frontend, match_state);
    match_state.match_presentation.per_factory_bar.cached_slots = slots.clone();
    let selected = current_selected_ids(frontend, match_state);
    let tab_slots = slots_for_tab(&slots, active_tab, six_tabs);
    match_state
        .match_presentation
        .per_factory_bar
        .ui
        .reconcile(active_tab, &tab_slots);
    let layout = compute_layout(&PerFactoryLayoutInputs {
        tab: active_tab,
        six_tabs,
        all_slots: &slots,
        battlefield_selected: &selected,
        state: &match_state.match_presentation.per_factory_bar.ui,
        sidebar_left_x,
        anchor_top_y,
        screen_size,
        scale,
    });
    match_state.match_presentation.per_factory_bar.layout = layout;
}

/// Build the screen-fixed `(fill_quads, text_glyphs)` for ①＋② bar & drawer.
pub(crate) fn build_instances(
    platform: &PlatformState,
    renderer: &RendererState,
    frontend: &FrontendState,
    match_state: &mut MatchState,
    persistence: &PersistenceState,
) -> (Vec<SpriteInstance>, Vec<SpriteInstance>) {
    refresh_layout(platform, renderer, frontend, match_state, persistence);
    let layout = match_state.match_presentation.per_factory_bar.layout.clone();
    let theme = match_state
        .match_presentation
        .sidebar_layout_spec
        .theme;
    let cursor = (
        match_state.input.cursor_x,
        match_state.input.cursor_y,
    );
    // Screen-fixed UI drawn with `ui_camera_bind_group()` must add back the
    // rounded world camera position that `batch_shader.wgsl` subtracts.
    let camera = [
        match_state.input.camera_x.round(),
        match_state.input.camera_y.round(),
    ];
    let hud = &mut match_state.match_presentation.per_factory_bar.hud;
    hud.begin();
    if layout.visible {
        draw_layout(hud, &renderer.bit_font, &layout, theme, cursor, camera);
    }
    hud.finish(&renderer.bit_font);
    (
        hud.boxes().copied().collect(),
        hud.glyphs().copied().collect(),
    )
}

const DEPTH_PANEL: f32 = 0.00038;
const DEPTH_CHIP: f32 = 0.00036;
const DEPTH_BAR: f32 = 0.00034;
const DEPTH_BORDER: f32 = 0.00033;
const DEPTH_TEXT: f32 = 0.00031;

fn draw_box(
    hud: &mut TextHud,
    rect: Rect,
    camera: [f32; 2],
    color: [f32; 3],
    alpha: f32,
    depth: f32,
) {
    let rgba = vera20k_gui::Rgba(
        (color[0].clamp(0.0, 1.0) * 255.0).round() as u8,
        (color[1].clamp(0.0, 1.0) * 255.0).round() as u8,
        (color[2].clamp(0.0, 1.0) * 255.0).round() as u8,
        (alpha.clamp(0.0, 1.0) * 255.0).round() as u8,
    );
    hud.fill_tinted(
        covering(rect.x, rect.y, rect.w, rect.h),
        [rect.x + camera[0], rect.y + camera[1]],
        [rect.w, rect.h],
        rgba,
        depth,
        Some(color),
    );
}

fn draw_border(
    hud: &mut TextHud,
    rect: Rect,
    camera: [f32; 2],
    color: [f32; 3],
    thickness: f32,
    depth: f32,
) {
    let edges = [
        Rect { x: rect.x, y: rect.y, w: rect.w, h: thickness },
        Rect { x: rect.x, y: rect.y + rect.h - thickness, w: rect.w, h: thickness },
        Rect { x: rect.x, y: rect.y, w: thickness, h: rect.h },
        Rect { x: rect.x + rect.w - thickness, y: rect.y, w: thickness, h: rect.h },
    ];
    for edge in edges {
        draw_box(hud, edge, camera, color, 1.0, depth);
    }
}

fn draw_centered_text(
    hud: &mut TextHud,
    font: &BitFont,
    rect: Rect,
    camera: [f32; 2],
    text: &str,
    color: [f32; 3],
) {
    let max_w = (rect.w - 4.0).max(8.0) as u32;
    let fit = font.fit_line(text, max_w);
    let tw = font.fitted(fit, |f| f.text_width(text)) as f32;
    let th = font.cell_height();
    let tx = (rect.x + ((rect.w - tw) * 0.5).max(2.0)).floor();
    let ty = (rect.y + ((rect.h - th) * 0.5).max(0.0)).floor();
    hud.fitted_text(
        covering(rect.x, rect.y, rect.w, rect.h),
        text,
        [tx + camera[0], ty + camera[1]],
        color,
        DEPTH_TEXT,
        fit,
    );
}

fn draw_left_text(
    hud: &mut TextHud,
    font: &BitFont,
    rect: Rect,
    camera: [f32; 2],
    pad_x: f32,
    text: &str,
    color: [f32; 3],
) {
    let max_w = (rect.w - pad_x * 2.0).max(8.0) as u32;
    let fit = font.fit_line(text, max_w);
    let th = font.cell_height();
    let tx = (rect.x + pad_x).floor();
    let ty = (rect.y + ((rect.h - th) * 0.5).max(0.0)).floor();
    hud.fitted_text(
        covering(rect.x, rect.y, rect.w, rect.h),
        text,
        [tx + camera[0], ty + camera[1]],
        color,
        DEPTH_TEXT,
        fit,
    );
}

fn i18n_or(key: &str, fallback: &str) -> String {
    crate::i18n::label(None, key, fallback)
}

fn draw_layout(
    hud: &mut TextHud,
    font: &BitFont,
    layout: &PerFactoryBarLayout,
    theme: SidebarTheme,
    cursor: (f32, f32),
    camera: [f32; 2],
) {
    let pal = palette_for_theme(theme);

    // ① Compact Type-Grouped Bar background & border.
    draw_box(hud, layout.bar_rect, camera, pal.bg, pal.bg_alpha, DEPTH_PANEL);
    draw_border(hud, layout.bar_rect, camera, pal.border, 1.0, DEPTH_BORDER);

    // ALL / Scoped chip
    let all_hovered = layout.all_chip_rect.contains(cursor.0, cursor.1);
    let all_bg = if layout.all_active {
        pal.chip_active
    } else {
        pal.chip_idle
    };
    draw_box(hud, layout.all_chip_rect, camera, all_bg, 0.96, DEPTH_CHIP);
    let all_border = if layout.battlefield_scoped_count > 0 && layout.all_active {
        pal.scoped_border
    } else if layout.all_active || all_hovered {
        pal.accent
    } else {
        pal.border
    };
    draw_border(hud, layout.all_chip_rect, camera, all_border, 1.0, DEPTH_BORDER);
    let all_label = if layout.battlefield_scoped_count > 0 && layout.all_active {
        format!(
            "{} {}",
            i18n_or("VERA:PfqScoped", "SEL"),
            layout.battlefield_scoped_count
        )
    } else {
        format!(
            "{} {}/{}",
            i18n_or("VERA:PfqAll", "ALL"),
            layout.busy_factories,
            layout.total_factories
        )
    };
    draw_centered_text(
        hud,
        font,
        layout.all_chip_rect,
        camera,
        &all_label,
        if layout.all_active { pal.accent } else { pal.text_main },
    );

    // Type-group chips (`Name ×N`)
    for chip in &layout.type_chips {
        let hovered = chip.rect.contains(cursor.0, cursor.1);
        let bg = if chip.active {
            pal.chip_active
        } else {
            pal.chip_idle
        };
        draw_box(hud, chip.rect, camera, bg, 0.96, DEPTH_CHIP);
        let border = if chip.ready_count > 0 {
            pal.ready_fill
        } else if chip.active || hovered {
            pal.accent
        } else {
            pal.border
        };
        draw_border(hud, chip.rect, camera, border, 1.0, DEPTH_BORDER);
        let label = format!("{} x{}", chip.short_name, chip.total_count);
        draw_centered_text(
            hud,
            font,
            chip.rect,
            camera,
            &label,
            if chip.active { pal.accent } else { pal.text_main },
        );
    }

    // `<< Details` / `Close >>` toggle button
    let toggle_hovered = layout.details_toggle_rect.contains(cursor.0, cursor.1);
    draw_box(
        hud,
        layout.details_toggle_rect,
        camera,
        if layout.drawer_open { pal.chip_active } else { pal.chip_idle },
        0.96,
        DEPTH_CHIP,
    );
    draw_border(
        hud,
        layout.details_toggle_rect,
        camera,
        if layout.drawer_open || toggle_hovered { pal.accent } else { pal.border },
        1.0,
        DEPTH_BORDER,
    );
    let toggle_label = if layout.drawer_open {
        format!("{} >>", i18n_or("VERA:PfqClose", "Hide"))
    } else {
        format!("<< {}", i18n_or("VERA:PfqDetails", "List"))
    };
    draw_centered_text(
        hud,
        font,
        layout.details_toggle_rect,
        camera,
        &toggle_label,
        if layout.drawer_open { pal.accent } else { pal.text_main },
    );

    // ② Collapsible Left Floating Scrollable Factory Drawer
    if !layout.drawer_open {
        return;
    }
    draw_box(hud, layout.drawer_rect, camera, pal.bg, 0.94, DEPTH_PANEL);
    draw_border(hud, layout.drawer_rect, camera, pal.border, 1.0, DEPTH_BORDER);

    // Filter pills (`All` / `Busy` / `Idle`)
    for pill in &layout.filter_pills {
        let hovered = pill.rect.contains(cursor.0, cursor.1);
        draw_box(
            hud,
            pill.rect,
            camera,
            if pill.active { pal.chip_active } else { pal.chip_idle },
            0.96,
            DEPTH_CHIP,
        );
        draw_border(
            hud,
            pill.rect,
            camera,
            if pill.active || hovered { pal.accent } else { pal.border },
            1.0,
            DEPTH_BORDER,
        );
        let key_name = match pill.filter {
            FactoryDrawerFilter::All => i18n_or("VERA:PfqFilterAll", "All"),
            FactoryDrawerFilter::Busy => i18n_or("VERA:PfqFilterBusy", "Busy"),
            FactoryDrawerFilter::Idle => i18n_or("VERA:PfqFilterIdle", "Idle"),
        };
        let label = format!("{key_name} {}", pill.count);
        draw_centered_text(
            hud,
            font,
            pill.rect,
            camera,
            &label,
            if pill.active { pal.accent } else { pal.text_dim },
        );
    }

    // Individual factory rows
    let idle_text = i18n_or("VERA:PfqIdle", "Idle");
    let ready_text = i18n_or("VERA:PfqReady", "Ready");
    let hold_text = i18n_or("VERA:PfqHold", "Hold");

    for row in &layout.visible_rows {
        let hovered = row.rect.contains(cursor.0, cursor.1);
        let bg = if row.focused {
            pal.row_focus
        } else {
            pal.row_bg
        };
        draw_box(hud, row.rect, camera, bg, 0.95, DEPTH_CHIP);
        let border = if row.focused {
            pal.accent
        } else if row.is_ready {
            pal.ready_fill
        } else if row.in_battlefield_scope {
            pal.scoped_border
        } else if hovered {
            pal.border
        } else {
            [pal.border[0] * 0.55, pal.border[1] * 0.55, pal.border[2] * 0.55]
        };
        draw_border(hud, row.rect, camera, border, 1.0, DEPTH_BORDER);

        // Progress bar across bottom 4px of row
        if row.progress > 0.0 || row.is_ready {
            let bar_h = 3.0_f32.min(row.rect.h * 0.2);
            let frac = if row.is_ready { 1.0 } else { row.progress.clamp(0.0, 1.0) };
            let fill_color = if row.is_ready {
                pal.ready_fill
            } else if row.is_on_hold {
                pal.hold_fill
            } else {
                pal.progress_fill
            };
            draw_box(
                hud,
                Rect {
                    x: row.rect.x + 1.0,
                    y: row.rect.y + row.rect.h - bar_h - 1.0,
                    w: ((row.rect.w - 2.0) * frac).max(2.0),
                    h: bar_h,
                },
                camera,
                fill_color,
                0.95,
                DEPTH_BAR,
            );
        }

        // Top half: factory name (+ '*' if primary), right side: status / queue badge
        let top_rect = Rect {
            x: row.rect.x,
            y: row.rect.y + 1.0,
            w: row.rect.w,
            h: (row.rect.h - 4.0) * 0.55,
        };
        let bot_rect = Rect {
            x: row.rect.x,
            y: top_rect.y + top_rect.h,
            w: row.rect.w,
            h: (row.rect.h - 4.0) * 0.45,
        };
        let title = if row.is_primary {
            format!("* {}", row.display_label)
        } else {
            row.display_label.clone()
        };
        draw_left_text(
            hud,
            font,
            top_rect,
            camera,
            4.0,
            &title,
            if row.focused { pal.accent } else { pal.text_main },
        );

        let status = if row.is_ready {
            match &row.active_item_label {
                Some(item) => format!("{item} [{ready_text}]"),
                None => ready_text.clone(),
            }
        } else if row.is_on_hold {
            match &row.active_item_label {
                Some(item) => format!("{item} [{hold_text}]"),
                None => hold_text.clone(),
            }
        } else if let Some(item) = &row.active_item_label {
            let pct = (row.progress * 100.0).round() as u32;
            if row.queued_count > 1 {
                format!("{item} {pct}% (x{})", row.queued_count)
            } else {
                format!("{item} {pct}%")
            }
        } else {
            idle_text.clone()
        };
        let status_color = if row.is_ready {
            pal.ready_fill
        } else if row.is_on_hold {
            pal.hold_fill
        } else if row.active_item_label.is_some() {
            pal.text_main
        } else {
            pal.text_dim
        };
        draw_left_text(hud, font, bot_rect, camera, 4.0, &status, status_color);
    }

    // Subtle scroll indicator bar on right edge of drawer when scrollable
    if layout.max_scroll_row > 0 && !layout.visible_rows.is_empty() {
        let track_top = layout.visible_rows[0].rect.y;
        let track_bot = layout
            .visible_rows
            .last()
            .map_or(track_top + 20.0, |r| r.rect.y + r.rect.h);
        let track_h = (track_bot - track_top).max(12.0);
        let ratio = (layout.visible_rows.len() as f32 / layout.total_filtered_rows.max(1) as f32)
            .clamp(0.12, 1.0);
        let thumb_h = (track_h * ratio).max(8.0);
        let scroll_t = layout.scroll_row as f32 / layout.max_scroll_row.max(1) as f32;
        let thumb_y = track_top + (track_h - thumb_h) * scroll_t;
        draw_box(
            hud,
            Rect {
                x: layout.drawer_rect.x + layout.drawer_rect.w - 3.0,
                y: thumb_y,
                w: 2.0,
                h: thumb_h,
            },
            camera,
            pal.accent,
            0.85,
            DEPTH_BORDER,
        );
    }
}

/// Handle a pointer button press/release over the ①＋② per-factory UI.
/// Returns `true` if the event was consumed (preventing battlefield click-through).
pub(crate) fn handle_pointer(
    state: &mut AppState,
    button: MouseButton,
    pressed: bool,
) -> bool {
    let x = state.match_state.input.cursor_x;
    let y = state.match_state.input.cursor_y;
    let layout = &state.match_state.match_presentation.per_factory_bar.layout;
    let Some(hit) = layout.hit_test(x, y) else {
        return false;
    };
    if button != MouseButton::Left || !pressed {
        return true;
    }
    let active_tab = state.match_state.match_presentation.active_sidebar_tab;
    let now_ms = crate::app::match_runtime::frame_pacer::wall_clock_ms();
    let ui = &mut state.match_state.match_presentation.per_factory_bar.ui;
    let mut jump_to_building: Option<(u64, (u16, u16))> = None;

    match hit {
        PerFactoryHit::SelectAll => {
            ui.set_selection(active_tab, PerFactorySelection::All);
        }
        PerFactoryHit::SelectBuildingType(type_id) => {
            if ui.selection(active_tab) == PerFactorySelection::BuildingType(type_id) {
                ui.set_selection(active_tab, PerFactorySelection::All);
            } else {
                ui.set_selection(active_tab, PerFactorySelection::BuildingType(type_id));
            }
        }
        PerFactoryHit::ToggleDrawer => {
            ui.drawer_open = !ui.drawer_open;
            if !ui.drawer_open {
                ui.drawer_scroll_row = 0;
            }
        }
        PerFactoryHit::SetFilter(filter) => {
            ui.drawer_filter = filter;
            ui.drawer_scroll_row = 0;
        }
        PerFactoryHit::SelectFactoryRow {
            building_id,
            world_cell,
        } => {
            ui.set_selection(active_tab, PerFactorySelection::Single(building_id));
            if ui.record_row_click(building_id, now_ms) {
                jump_to_building = Some((building_id, world_cell));
            }
        }
        PerFactoryHit::PanelBackground => {}
    }

    if let Some((building_id, fallback_cell)) = jump_to_building {
        let coord = state
            .match_state
            .sim_runtime
            .runtime()
            .and_then(|rt| {
                let sim = &rt.simulation;
                let entity = sim.entities().get(building_id)?;
                let c = crate::sim::movement::ground_pose::object_get_coords(
                    entity,
                    sim.resolved_terrain(),
                );
                Some([c.x, c.y, c.z])
            })
            .unwrap_or([
                i32::from(fallback_cell.0) * 256 + 128,
                i32::from(fallback_cell.1) * 256 + 128,
                0,
            ]);
        crate::app::input::camera::apply_trigger_camera(
            &state.platform,
            &state.renderer,
            &state.frontend.screen,
            &mut state.match_state,
            &state.persistence,
            coord,
            None,
        );
    }

    let _ = preferred_command_owner(&state.match_state.sim_runtime);
    refresh_layout(
        &state.platform,
        &state.renderer,
        &state.frontend,
        &mut state.match_state,
        &state.persistence,
    );
    true
}

/// Handle a mouse wheel notch while hovering the open ② factory drawer.
/// Returns `true` if the drawer consumed the wheel notch.
pub(crate) fn handle_wheel(match_state: &mut MatchState, down: bool) -> bool {
    let x = match_state.input.cursor_x;
    let y = match_state.input.cursor_y;
    let bar = &mut match_state.match_presentation.per_factory_bar;
    if !bar.layout.drawer_contains(x, y) {
        return false;
    }
    if down {
        bar.ui.drawer_scroll_row = (bar.ui.drawer_scroll_row + 1).min(bar.layout.max_scroll_row);
    } else {
        bar.ui.drawer_scroll_row = bar.ui.drawer_scroll_row.saturating_sub(1);
    }
    true
}
