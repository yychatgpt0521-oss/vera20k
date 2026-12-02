//! Presentation, projection & interaction owner for the experimental C&C 3-style
//! Left Support Powers & Superweapons Sidebar (`[VERA] LeftSupportPowerBar=yes`).
//!
//! - Always compiled (no `#[cfg(feature = "phobos")]`), controlled purely at
//!   runtime via `persistence.options_profile.effective_left_sw_bar()`.
//! - **1-building-1-slot across ALL superweapons, ZERO merging**: expands every
//!   superweapon's `building_shots` into `#1..#N` independent cameos with
//!   individual clocks and readiness labels.
//! - **Layout ② (`Split`, default)** separates Tactical Support (left zone) and
//!   Large Superweapons (right zone) with a vertical divider, both expanding
//!   into unlimited columns rightward; **Layout ① (`Flow`)** fills columns
//!   continuously.
//! - **Compact 75% (default)** and **Full 100%** scales toggle live.
//! - Strictly clamps inside the safe vertical band below top-left HUD/messages
//!   and above the bottom Command Bar.
//!
//! ## Dependency rules
//! - Part of the app layer — may depend on everything.

use std::collections::HashSet;

use winit::event::MouseButton;

use crate::app::AppState;
use crate::app::frontend::state::FrontendState;
use crate::app::match_runtime::state::MatchState;
use crate::app::persistence::PersistenceState;
use crate::app::presentation::picture_hud::{PictureHud, covering};
use crate::app::presentation::sidebar_build::{
    CameoStatusLabels, READY_PAD_X, READY_PAD_Y, build_gclock_stage_instance,
    place_canvas_crop_in_slot, status_label_fit, superweapon_status_label,
};
use crate::app::presentation::text_hud::{TextHud, rgb};
use crate::app::renderer_state::RendererState;
use crate::app::state::PlatformState;
use crate::render::batch::SpriteInstance;
use crate::render::bit_font::BitFont;
use crate::render::sidebar_chrome::SidebarChromeEntry;
use crate::rules::ruleset::RuleSet;
use crate::rules::superweapon_type::{SuperWeaponKind, SuperWeaponType};
use crate::sim::intern::StringInterner;
use crate::sim::superweapon::SuperWeaponView;
use crate::ui::left_sw_bar::{
    LeftSwBarHit, LeftSwBarInputs, LeftSwBarLayout, LeftSwCategory, LeftSwLayoutMode,
    LeftSwSlotInput, compute_layout,
};
use crate::ui::main_menu_dialogs::options::{LeftSupportPowerLayout, LeftSupportPowerScale};
use crate::ui::sidebar::{Rect, SidebarTheme};

/// One expanded runtime superweapon slot on the Left Support Powers bar.
#[derive(Debug, Clone)]
pub(crate) struct LeftSwRuntimeEntry {
    pub(crate) type_id: String,
    pub(crate) display_name: String,
    pub(crate) category: LeftSwCategory,
    pub(crate) building_id: Option<u64>,
    pub(crate) silo_index: Option<usize>,
    pub(crate) rect: Rect,
    pub(crate) view: SuperWeaponView,
}

/// Retained state, layout & drawing trees for the Left Support Powers bar.
pub(crate) struct LeftSwBarState {
    pub(crate) expanded: bool,
    pub(crate) layout: LeftSwBarLayout,
    pub(crate) entries: Vec<LeftSwRuntimeEntry>,
    pub(crate) huds: LeftSwBarHuds,
}

impl Default for LeftSwBarState {
    fn default() -> Self {
        Self {
            expanded: true,
            layout: LeftSwBarLayout::default(),
            entries: Vec::new(),
            huds: LeftSwBarHuds::default(),
        }
    }
}

#[derive(Default)]
pub(crate) struct LeftSwBarHuds {
    cameo: PictureHud,
    gclock: PictureHud,
    chrome: TextHud,
    labels: TextHud,
    badges: TextHud,
}

#[derive(Default)]
pub(crate) struct LeftSwBarInstances {
    pub(crate) chrome_fill: Vec<SpriteInstance>,
    pub(crate) chrome_text: Vec<SpriteInstance>,
    pub(crate) cameo: Vec<SpriteInstance>,
    pub(crate) gclock: Vec<SpriteInstance>,
    pub(crate) overlay: Vec<SpriteInstance>,
    pub(crate) text: Vec<SpriteInstance>,
    pub(crate) badge_fill: Vec<SpriteInstance>,
    pub(crate) badge_text: Vec<SpriteInstance>,
}

/// Whether the experimental Left Support Powers bar is live for this frame.
pub(crate) fn is_active(platform: &PlatformState, persistence: &PersistenceState) -> bool {
    !platform.capture_presentation.map_picture && persistence.options_profile.effective_left_sw_bar()
}

/// Classify a superweapon as a Large Superweapon (right zone in Split mode) vs
/// Tactical Support Power (left zone in Split mode).
pub(crate) fn classify_superweapon(sw: &SuperWeaponType) -> LeftSwCategory {
    if sw.show_timer
        || matches!(
            sw.kind,
            SuperWeaponKind::MultiMissile
                | SuperWeaponKind::LightningStorm
                | SuperWeaponKind::IronCurtain
                | SuperWeaponKind::ChronoSphere
                | SuperWeaponKind::PsychicDominator
                | SuperWeaponKind::GeneticConverter
                | SuperWeaponKind::IonCannon
        )
    {
        LeftSwCategory::LargeSuperweapon
    } else {
        LeftSwCategory::TacticalSupport
    }
}

/// Expand active superweapon views into 1-building-1-slot entries with ZERO
/// merging. Each silo / provider building in `building_shots` gets its own
/// dedicated slot (`#1..#N`) with its own progress clock and Ready status.
pub(crate) fn expand_views_one_building_per_slot(
    rules: &RuleSet,
    interner: &StringInterner,
    csf: Option<&crate::assets::csf_file::CsfFile>,
    views: &[SuperWeaponView],
) -> (Vec<LeftSwSlotInput>, Vec<SuperWeaponView>) {
    let mut visible: Vec<(&SuperWeaponView, &str, &SuperWeaponType, LeftSwCategory)> = views
        .iter()
        .filter(|view| view.ares_show_cameo)
        .filter_map(|view| {
            let section = interner.resolve(view.type_id);
            let sw = rules.super_weapon(section)?;
            if !sw.sw_show_cameo {
                return None;
            }
            Some((view, section, sw, classify_superweapon(sw)))
        })
        .collect();

    visible.sort_by_key(|(_, section, _, category)| {
        (
            usize::from(*category == LeftSwCategory::LargeSuperweapon),
            rules.super_weapon_index(section).unwrap_or(usize::MAX),
        )
    });

    let mut inputs = Vec::new();
    let mut expanded_views = Vec::new();
    for (view, section, sw, category) in visible {
        let ui_name = crate::assets::csf_file::type_ui_name(sw.ui_name.as_deref(), csf);
        let display_name = if ui_name.is_empty() {
            section.to_owned()
        } else {
            ui_name
        };

        if view.building_shots.len() >= 2 {
            for (idx, shot) in view.building_shots.iter().enumerate() {
                let mut slot_view = view.clone();
                slot_view.progress = shot.progress;
                slot_view.display = shot.display;
                slot_view.is_ready = shot.is_ready;
                slot_view.can_fire = shot.is_ready && view.can_fire;
                inputs.push(LeftSwSlotInput {
                    type_id: section.to_owned(),
                    display_name: display_name.clone(),
                    category,
                    building_id: Some(shot.building_id),
                    silo_index: Some(idx + 1),
                    is_ready: shot.is_ready,
                });
                expanded_views.push(slot_view);
            }
        } else {
            let building_id = view.building_shots.first().map(|s| s.building_id);
            inputs.push(LeftSwSlotInput {
                type_id: section.to_owned(),
                display_name,
                category,
                building_id,
                silo_index: None,
                is_ready: view.is_ready,
            });
            expanded_views.push(view.clone());
        }
    }
    (inputs, expanded_views)
}

/// Plan the Left Support Powers bar for the current sidebar refresh, returning
/// `(layout, entries, claimed_type_sections)` so `sidebar_render` removes every
/// claimed superweapon from the right sidebar's Tab 1 (Defense) — and restores
/// them immediately when toggled off.
pub(crate) fn plan(
    platform: &PlatformState,
    renderer: &RendererState,
    frontend: &FrontendState,
    match_state: &MatchState,
    process_assets: &crate::app::process_assets::ProcessAssets,
    persistence: &PersistenceState,
    views: &[SuperWeaponView],
) -> (LeftSwBarLayout, Vec<LeftSwRuntimeEntry>, HashSet<String>) {
    if !is_active(platform, persistence) {
        return (LeftSwBarLayout::default(), Vec::new(), HashSet::new());
    }
    let (Some(rules), Some(sim)) = (
        crate::app::state::active_rules(frontend, match_state),
        match_state
            .sim_runtime
            .presentation()
            .map(|rt| &rt.simulation),
    ) else {
        return (LeftSwBarLayout::default(), Vec::new(), HashSet::new());
    };

    let (slot_inputs, expanded_views) = expand_views_one_building_per_slot(
        rules,
        sim.interner(),
        process_assets.csf.as_ref(),
        views,
    );
    if slot_inputs.is_empty() {
        return (LeftSwBarLayout::default(), Vec::new(), HashSet::new());
    }

    let claimed: HashSet<String> = slot_inputs.iter().map(|s| s.type_id.clone()).collect();
    let frame = crate::app::state::sidebar_frame(
        platform,
        persistence,
        renderer,
        &frontend.screen,
        &match_state.match_presentation.sidebar_layout_spec,
    );
    let ui_scale = frame.scale();
    let screen_w = renderer.render_width(&frontend.screen) as f32;
    let screen_h = renderer.render_height(&frontend.screen) as f32;

    // Dynamic safe vertical band: stay cleanly below top-left messages/HUD
    // and strictly above the bottom Command Bar.
    let message_rows = match_state
        .match_presentation
        .message_list
        .messages()
        .len();
    let msg_bottom = (28.0 + (message_rows.min(4) as f32) * 19.0) * ui_scale;
    let (_, tac_y, _, tac_h) = frame.tactical_rect();
    let safe_top_y = ((tac_y as f32) + 70.0 * ui_scale).max((tac_y as f32) + msg_bottom);
    let safe_bottom_y = ((tac_y + tac_h) as f32 - 8.0 * ui_scale).max(safe_top_y + 64.0);

    let layout_mode = match persistence.options_profile.left_support_power_layout {
        LeftSupportPowerLayout::Split => LeftSwLayoutMode::Split,
        LeftSupportPowerLayout::Flow => LeftSwLayoutMode::Flow,
    };
    let scale_factor = match persistence.options_profile.left_support_power_scale {
        LeftSupportPowerScale::Compact75 => 0.75,
        LeftSupportPowerScale::Full100 => 1.0,
    };

    let layout = compute_layout(&LeftSwBarInputs {
        enabled: true,
        expanded: match_state.match_presentation.left_sw_bar.expanded,
        layout_mode,
        scale_factor,
        ui_scale,
        safe_top_y,
        safe_bottom_y,
        screen_size: (screen_w, screen_h),
        slots: &slot_inputs,
    });

    let entries: Vec<LeftSwRuntimeEntry> = layout
        .placed_slots
        .iter()
        .filter_map(|placed| {
            let input = slot_inputs.get(placed.input_index)?;
            let view = expanded_views.get(placed.input_index)?;
            Some(LeftSwRuntimeEntry {
                type_id: input.type_id.clone(),
                display_name: input.display_name.clone(),
                category: input.category,
                building_id: input.building_id,
                silo_index: input.silo_index,
                rect: placed.rect,
                view: view.clone(),
            })
        })
        .collect();

    (layout, entries, claimed)
}

/// Faction-styled vector chrome palette (Allied / Soviet / Yuri).
struct SwPalette {
    panel_bg: [f32; 3],
    border: [f32; 3],
    accent: [f32; 3],
    divider: [f32; 3],
    header_bg: [f32; 3],
    pill_bg: [f32; 3],
    ready_glow: [f32; 3],
    badge_bg: [f32; 3],
    text_main: [f32; 3],
    text_header: [f32; 3],
}

fn palette_for_theme(theme: SidebarTheme) -> SwPalette {
    match theme {
        SidebarTheme::Soviet => SwPalette {
            panel_bg: [0.11, 0.05, 0.05],
            border: [0.76, 0.24, 0.18],
            accent: [0.98, 0.78, 0.22],
            divider: [0.68, 0.28, 0.20],
            header_bg: [0.24, 0.09, 0.09],
            pill_bg: [0.18, 0.07, 0.07],
            ready_glow: [0.98, 0.84, 0.24],
            badge_bg: [0.06, 0.03, 0.03],
            text_main: [0.98, 0.94, 0.88],
            text_header: [0.98, 0.80, 0.34],
        },
        SidebarTheme::Yuri => SwPalette {
            panel_bg: [0.09, 0.06, 0.14],
            border: [0.58, 0.32, 0.78],
            accent: [0.90, 0.72, 0.98],
            divider: [0.52, 0.30, 0.70],
            header_bg: [0.19, 0.10, 0.28],
            pill_bg: [0.15, 0.08, 0.23],
            ready_glow: [0.36, 0.94, 0.56],
            badge_bg: [0.05, 0.03, 0.08],
            text_main: [0.95, 0.92, 0.99],
            text_header: [0.92, 0.74, 0.98],
        },
        SidebarTheme::Allied => SwPalette {
            panel_bg: [0.05, 0.09, 0.15],
            border: [0.26, 0.56, 0.86],
            accent: [0.96, 0.84, 0.32],
            divider: [0.24, 0.50, 0.78],
            header_bg: [0.09, 0.18, 0.30],
            pill_bg: [0.07, 0.14, 0.24],
            ready_glow: [0.98, 0.86, 0.28],
            badge_bg: [0.03, 0.05, 0.09],
            text_main: [0.94, 0.97, 1.00],
            text_header: [0.76, 0.90, 1.00],
        },
    }
}

const DEPTH_PANEL: f32 = 0.00048;
const DEPTH_CAMEO: f32 = 0.00045;
const DEPTH_STRIP: f32 = 0.00042;
const DEPTH_TEXT: f32 = 0.00041;
const DEPTH_CLOCK: f32 = 0.00040;
const DEPTH_BADGE: f32 = 0.00038;
const DEPTH_BADGE_TEXT: f32 = 0.00037;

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
    depth: f32,
) {
    let max_w = (rect.w - 4.0).max(6.0) as u32;
    let fit = font.fit_line(text, max_w);
    let tw = font.fitted(fit, |f| f.text_width(text)) as f32;
    let th = font.cell_height();
    let tx = (rect.x + ((rect.w - tw) * 0.5).max(1.0)).floor();
    let ty = (rect.y + ((rect.h - th) * 0.5).max(0.0)).floor();
    hud.fitted_text(
        covering(rect.x, rect.y, rect.w, rect.h),
        text,
        [tx + camera[0], ty + camera[1]],
        color,
        depth,
        fit,
    );
}

fn picture(hud: &mut PictureHud, instance: SpriteInstance) {
    let ([x, y], [w, h]) = (instance.position, instance.size);
    hud.picture(covering(x, y, w, h), instance);
}

/// Build all screen-fixed draw layers for the Left Support Powers bar.
pub(crate) fn build_instances(
    platform: &PlatformState,
    renderer: &RendererState,
    frontend: &FrontendState,
    match_state: &mut MatchState,
    persistence: &PersistenceState,
    shown: bool,
    ready_tint: [f32; 3],
) -> LeftSwBarInstances {
    let active = shown && is_active(platform, persistence);
    let layout = match_state.match_presentation.left_sw_bar.layout.clone();
    let entries = match_state.match_presentation.left_sw_bar.entries.clone();
    let theme = match_state.match_presentation.sidebar_layout_spec.theme;
    let cursor = (match_state.input.cursor_x, match_state.input.cursor_y);
    // Screen-fixed UI drawn with `ui_camera_bind_group()` must add back the
    // rounded world camera position that `batch_shader.wgsl` subtracts.
    let camera = [
        match_state.input.camera_x.round(),
        match_state.input.camera_y.round(),
    ];
    let status_texts = match_state.match_presentation.status_texts.clone();
    let ares_texts = match_state.match_presentation.ares_status_texts.clone();
    let labels = CameoStatusLabels {
        ready: &status_texts.ready,
        hold: &status_texts.hold,
        charging: &status_texts.charging,
        active: &status_texts.active,
        ares: ares_texts.as_ref(),
    };

    let mut huds = std::mem::take(&mut match_state.match_presentation.left_sw_bar.huds);
    huds.cameo.begin();
    huds.gclock.begin();
    huds.chrome.begin();
    huds.labels.begin();
    huds.badges.begin();

    if active && layout.visible {
        let pal = palette_for_theme(theme);
        let font = &renderer.bit_font;
        let toggle_hovered = layout.toggle_rect.contains(cursor.0, cursor.1);

        if !layout.expanded {
            // Collapsed edge pill: `支援/超武 N · 就緒 M >>`
            draw_box(
                &mut huds.chrome,
                layout.toggle_rect,
                camera,
                pal.pill_bg,
                0.92,
                DEPTH_PANEL,
            );
            let pill_border = if layout.ready_count > 0 {
                pal.ready_glow
            } else if toggle_hovered {
                pal.accent
            } else {
                pal.border
            };
            draw_border(
                &mut huds.chrome,
                layout.toggle_rect,
                camera,
                pill_border,
                1.0,
                DEPTH_BADGE,
            );
            let label = if layout.ready_count > 0 {
                format!(
                    "{} {} · {} {} >>",
                    crate::i18n::label(None, "VERA:LeftSwPill", "SW"),
                    layout.total_count,
                    crate::i18n::label(None, "VERA:LeftSwReadyShort", "RDY"),
                    layout.ready_count
                )
            } else {
                format!(
                    "{} {} >>",
                    crate::i18n::label(None, "VERA:LeftSwPill", "SW"),
                    layout.total_count
                )
            };
            draw_centered_text(
                &mut huds.chrome,
                font,
                layout.toggle_rect,
                camera,
                &label,
                if layout.ready_count > 0 { pal.ready_glow } else { pal.text_main },
                DEPTH_BADGE_TEXT,
            );
        } else {
            // Expanded faction chrome panel + zone headers + divider + collapse tab.
            draw_box(
                &mut huds.chrome,
                layout.panel_rect,
                camera,
                pal.panel_bg,
                0.90,
                DEPTH_PANEL,
            );
            draw_border(
                &mut huds.chrome,
                layout.panel_rect,
                camera,
                pal.border,
                1.0,
                DEPTH_BADGE,
            );

            for header in &layout.zone_headers {
                draw_box(
                    &mut huds.chrome,
                    header.rect,
                    camera,
                    pal.header_bg,
                    0.94,
                    DEPTH_PANEL,
                );
                let title = match header.category {
                    LeftSwCategory::TacticalSupport => format!(
                        "{} ({})",
                        crate::i18n::label(None, "VERA:LeftSwSupportZone", "Support"),
                        header.count
                    ),
                    LeftSwCategory::LargeSuperweapon => format!(
                        "{} ({})",
                        crate::i18n::label(None, "VERA:LeftSwSuperZone", "Super"),
                        header.count
                    ),
                };
                draw_centered_text(
                    &mut huds.chrome,
                    font,
                    header.rect,
                    camera,
                    &title,
                    pal.text_header,
                    DEPTH_BADGE_TEXT,
                );
            }

            if let Some(div) = layout.divider_rect {
                draw_box(&mut huds.chrome, div, camera, pal.divider, 0.85, DEPTH_BADGE);
            }

            // Collapse tab (`<<`) attached flush to the right side of the panel.
            draw_box(
                &mut huds.chrome,
                layout.toggle_rect,
                camera,
                pal.pill_bg,
                0.92,
                DEPTH_PANEL,
            );
            draw_border(
                &mut huds.chrome,
                layout.toggle_rect,
                camera,
                if toggle_hovered { pal.accent } else { pal.border },
                1.0,
                DEPTH_BADGE,
            );
            draw_centered_text(
                &mut huds.chrome,
                font,
                layout.toggle_rect,
                camera,
                "<<",
                if toggle_hovered { pal.accent } else { pal.text_main },
                DEPTH_BADGE_TEXT,
            );

            // Render every 1-building-1-slot superweapon cameo, clock, readiness & #N badge.
            let atlas = match_state.match_presentation.sidebar_cameo_atlas.as_ref();
            let chrome_atlas =
                crate::app::presentation::sidebar_render::current_sidebar_chrome(frontend, match_state);
            let gclock_frames: &[SidebarChromeEntry] = chrome_atlas
                .map(|a| a.gclock_frames.as_slice())
                .unwrap_or(&[]);

            for entry in &entries {
                let slot = entry.rect;
                let hovered = slot.contains(cursor.0, cursor.1);

                // Slot frame backdrop (visible even if a cameo lacks custom art)
                draw_box(&mut huds.chrome, slot, camera, pal.badge_bg, 0.85, DEPTH_PANEL);

                if let Some(cameo) = atlas.and_then(|a| a.superweapon(&entry.type_id))
                    && let Some(placed) = place_canvas_crop_in_slot(
                        slot,
                        cameo.canvas_size,
                        cameo.crop_origin,
                        cameo.pixel_size,
                        camera,
                    )
                {
                    let mut instance = SpriteInstance {
                        position: [placed.x, placed.y],
                        size: [placed.w, placed.h],
                        uv_origin: cameo.uv_origin,
                        uv_size: cameo.uv_size,
                        depth: DEPTH_CAMEO,
                        tint: [1.0, 1.0, 1.0],
                        alpha: 1.0,
                        ..Default::default()
                    };
                    if (entry.view.is_ready && !entry.view.can_afford)
                        || entry.view.constraints_blocked
                    {
                        instance.tint = [0.5, 0.5, 0.5];
                    }
                    picture(&mut huds.cameo, instance);
                }

                if entry.view.display.draw_progress
                    && let Some(mut clock) = build_gclock_stage_instance(
                        gclock_frames,
                        entry.view.display.stage,
                        slot,
                        camera,
                    )
                {
                    clock.depth = DEPTH_CLOCK;
                    picture(&mut huds.gclock, clock);
                }

                // Ready / Hold / Charging / Active strip across top of cameo
                let readiness = superweapon_status_label(
                    Some(&entry.view.display_name),
                    entry.view.display,
                    labels,
                )
                .or(entry.view.is_ready.then_some(labels.ready));
                if let Some(text) = readiness
                    && renderer.bit_font.darken_texture().is_some()
                {
                    let fit = status_label_fit(font, text, slot.w, None);
                    let text_w = font.fitted(fit, |f| f.text_width(text)) as f32;
                    let strip_w = (text_w + READY_PAD_X * 2.0).min(slot.w);
                    let strip_h = (font.cell_height() + READY_PAD_Y * 2.0).min(slot.h);
                    let strip_x = slot.x + (slot.w - strip_w) * 0.5;
                    let strip_y = slot.y;
                    huds.labels.fill(
                        covering(strip_x, strip_y, strip_w, strip_h),
                        [strip_x + camera[0], strip_y + camera[1]],
                        [strip_w, strip_h],
                        rgb([255; 3]),
                        DEPTH_STRIP,
                    );
                    let text_x = slot.x + (slot.w - text_w) * 0.5;
                    let text_y = slot.y + READY_PAD_Y;
                    huds.labels.fitted_text(
                        covering(text_x, text_y, text_w, font.cell_height()),
                        text,
                        [text_x + camera[0], text_y + camera[1]],
                        ready_tint,
                        DEPTH_TEXT,
                        fit,
                    );
                }

                // Multi-silo `#1..#N` badge in bottom-right corner (1-building-1-slot!)
                if let Some(silo_idx) = entry.silo_index {
                    let tag = format!("#{silo_idx}");
                    let badge_h = (font.cell_height() + 2.0).min(slot.h * 0.45);
                    let badge_w = ((font.text_width(&tag) as f32) + 6.0).clamp(18.0, slot.w * 0.65);
                    let badge_rect = Rect {
                        x: slot.x + slot.w - badge_w - 1.0,
                        y: slot.y + slot.h - badge_h - 1.0,
                        w: badge_w,
                        h: badge_h,
                    };
                    draw_box(
                        &mut huds.badges,
                        badge_rect,
                        camera,
                        pal.badge_bg,
                        0.88,
                        DEPTH_BADGE,
                    );
                    draw_centered_text(
                        &mut huds.badges,
                        font,
                        badge_rect,
                        camera,
                        &tag,
                        if entry.view.is_ready { pal.ready_glow } else { pal.text_main },
                        DEPTH_BADGE_TEXT,
                    );
                }

                // Highlight border: Ready glow / Hover accent / subtle frame
                if hovered {
                    draw_border(&mut huds.badges, slot, camera, pal.accent, 1.5, DEPTH_BADGE);
                } else if entry.view.is_ready {
                    draw_border(&mut huds.badges, slot, camera, pal.ready_glow, 1.0, DEPTH_BADGE);
                }
            }
        }
    }

    huds.chrome.finish(&renderer.bit_font);
    huds.labels.finish(&renderer.bit_font);
    huds.badges.finish(&renderer.bit_font);
    let result = LeftSwBarInstances {
        chrome_fill: huds.chrome.boxes().copied().collect(),
        chrome_text: huds.chrome.glyphs().copied().collect(),
        cameo: huds.cameo.finish().to_vec(),
        gclock: huds.gclock.finish().to_vec(),
        overlay: huds.labels.boxes().copied().collect(),
        text: huds.labels.glyphs().copied().collect(),
        badge_fill: huds.badges.boxes().copied().collect(),
        badge_text: huds.badges.glyphs().copied().collect(),
    };
    match_state.match_presentation.left_sw_bar.huds = huds;
    result
}

/// Handle pointer button press/release over the Left Support Powers bar.
/// Returns `true` when the click was consumed.
pub(crate) fn handle_pointer(
    state: &mut AppState,
    button: MouseButton,
    pressed: bool,
) -> bool {
    if !is_active(&state.platform, &state.persistence) {
        return false;
    }
    let x = state.match_state.input.cursor_x;
    let y = state.match_state.input.cursor_y;
    let hit = state
        .match_state
        .match_presentation
        .left_sw_bar
        .layout
        .hit_test(x, y);
    let Some(hit) = hit else {
        return false;
    };
    if !pressed {
        return true;
    }
    match hit {
        LeftSwBarHit::ToggleCollapse => {
            if button == MouseButton::Left {
                state.match_state.match_presentation.left_sw_bar.expanded =
                    !state.match_state.match_presentation.left_sw_bar.expanded;
                crate::app::presentation::sidebar_render::refresh_sidebar_projection(
                    &state.platform,
                    &state.renderer,
                    &state.diag,
                    &state.frontend,
                    &mut state.match_state,
                    &state.process_assets,
                    &mut state.audio,
                    &state.persistence,
                );
            }
            true
        }
        LeftSwBarHit::ClickSlot { input_index } => {
            let section = state
                .match_state
                .match_presentation
                .left_sw_bar
                .entries
                .get(input_index)
                .map(|entry| entry.type_id.clone());
            if let Some(section) = section
                && matches!(button, MouseButton::Left | MouseButton::Right)
            {
                crate::app::input::dispatch::press_super_weapon(
                    &state.platform,
                    &state.renderer,
                    &state.diag,
                    &state.frontend,
                    &mut state.match_state,
                    &state.process_assets,
                    &mut state.audio.sfx_player,
                    &state.persistence,
                    &section,
                    button == MouseButton::Right,
                    true,
                );
            }
            true
        }
        LeftSwBarHit::PanelBackground => true,
    }
}

/// Tooltip text when hovering any superweapon slot on the Left Support Powers bar.
#[allow(dead_code, reason = "wired for left-bar slot hover tooltips")]
pub(crate) fn hovered_tooltip(state: &MatchState) -> Option<String> {
    let x = state.input.cursor_x;
    let y = state.input.cursor_y;
    let bar = &state.match_presentation.left_sw_bar;
    let idx = bar.layout.hovered_slot(x, y)?;
    let entry = bar.entries.get(idx)?;
    Some(match entry.silo_index {
        Some(n) => format!("{} #{n}", entry.display_name),
        None => entry.display_name.clone(),
    })
}

#[cfg(all(test, tests_app_presentation))]
mod tests {
    use super::*;
    use crate::rules::ini_parser::IniFile;
    use crate::sim::superweapon::{SuperWeaponBuildingShot, SuperWeaponDisplay, SuperWeaponStatus};

    #[test]
    fn expands_multiple_silos_one_building_per_slot_with_zero_merging() {
        let rules = RuleSet::from_ini(&IniFile::from_str(
            "[Countries]\n0=Americans\n\
             [SuperWeaponTypes]\n0=SpyPlaneSpecial\n1=NukeSpecial\n\
             [SpyPlaneSpecial]\nType=SpyPlane\nRechargeTime=3\nShowTimer=no\n\
             [NukeSpecial]\nType=MultiMissile\nRechargeTime=10\nShowTimer=yes\n",
        ))
        .expect("rules");
        let mut interner = StringInterner::new();
        let spy_id = interner.intern("SpyPlaneSpecial");
        let nuke_id = interner.intern("NukeSpecial");

        let views = vec![
            SuperWeaponView {
                type_id: spy_id,
                use_ai_targeting: false,
                display_name: "SpyPlaneSpecial".to_owned(),
                progress: 1.0,
                display: SuperWeaponDisplay {
                    stage: 54,
                    draw_progress: false,
                    status: Some(SuperWeaponStatus::Ready),
                },
                is_ready: true,
                is_online: true,
                should_flash_tab: true,
                can_fire: true,
                can_afford: true,
                constraints_blocked: false,
                ares_refusal: None,
                ready_shots: 1,
                building_shots: Vec::new(),
                ares_show_cameo: true,
            },
            SuperWeaponView {
                type_id: nuke_id,
                use_ai_targeting: false,
                display_name: "NukeSpecial".to_owned(),
                progress: 1.0,
                display: SuperWeaponDisplay {
                    stage: 54,
                    draw_progress: false,
                    status: Some(SuperWeaponStatus::Ready),
                },
                is_ready: true,
                is_online: true,
                should_flash_tab: true,
                can_fire: true,
                can_afford: true,
                constraints_blocked: false,
                ares_refusal: None,
                ready_shots: 2,
                building_shots: vec![
                    SuperWeaponBuildingShot {
                        building_id: 101,
                        progress: 1.0,
                        display: SuperWeaponDisplay {
                            stage: 54,
                            draw_progress: false,
                            status: Some(SuperWeaponStatus::Ready),
                        },
                        is_ready: true,
                        frames_left: 0,
                    },
                    SuperWeaponBuildingShot {
                        building_id: 102,
                        progress: 1.0,
                        display: SuperWeaponDisplay {
                            stage: 54,
                            draw_progress: false,
                            status: Some(SuperWeaponStatus::Ready),
                        },
                        is_ready: true,
                        frames_left: 0,
                    },
                    SuperWeaponBuildingShot {
                        building_id: 103,
                        progress: 0.5,
                        display: SuperWeaponDisplay {
                            stage: 27,
                            draw_progress: true,
                            status: None,
                        },
                        is_ready: false,
                        frames_left: 4500,
                    },
                    SuperWeaponBuildingShot {
                        building_id: 104,
                        progress: 0.25,
                        display: SuperWeaponDisplay {
                            stage: 13,
                            draw_progress: true,
                            status: None,
                        },
                        is_ready: false,
                        frames_left: 6750,
                    },
                ],
                ares_show_cameo: true,
            },
        ];

        let (slots, expanded_views) =
            expand_views_one_building_per_slot(&rules, &interner, None, &views);
        assert_eq!(slots.len(), 5, "1 spy plane + 4 independent nuclear silos = 5 slots");
        assert_eq!(expanded_views.len(), 5);
        assert_eq!(slots[0].category, LeftSwCategory::TacticalSupport);
        assert_eq!(slots[0].silo_index, None);

        for idx in 0..4 {
            assert_eq!(slots[1 + idx].category, LeftSwCategory::LargeSuperweapon);
            assert_eq!(slots[1 + idx].silo_index, Some(idx + 1));
            assert_eq!(slots[1 + idx].building_id, Some(101 + idx as u64));
        }
        assert!(expanded_views[1].is_ready);
        assert!(expanded_views[2].is_ready);
        assert!(!expanded_views[3].is_ready);
        assert!(!expanded_views[4].is_ready);
    }

    #[test]
    fn screen_fixed_boxes_compensate_for_scrolled_ui_camera() {
        let font = crate::render::bit_font::tests::make_test_font(&[(u16::from(b'S'), 6)], 4);
        let mut hud = TextHud::default();
        let rect = Rect {
            x: 4.0,
            y: 360.0,
            w: 120.0,
            h: 180.0,
        };
        let camera = [1420.0, 985.0];
        hud.begin();
        draw_box(&mut hud, rect, camera, [0.1, 0.2, 0.3], 0.9, DEPTH_PANEL);
        draw_centered_text(&mut hud, &font, rect, camera, "S", [1.0, 1.0, 1.0], DEPTH_TEXT);
        hud.finish(&font);
        let first = hud.boxes().next().expect("panel quad");
        assert_eq!(first.position, [rect.x + camera[0], rect.y + camera[1]]);
        assert_eq!(first.size, [rect.w, rect.h]);
        let glyph = hud.glyphs().next().expect("centered text glyph");
        assert!(glyph.position[0] >= rect.x + camera[0]);
        assert!(glyph.position[1] >= rect.y + camera[1]);
    }
}
