//! Render-agnostic geometry & hit-testing for the experimental C&C 3-style
//! Left Support Powers & Superweapons Sidebar (`[VERA] LeftSupportPowerBar=yes`).
//!
//! Design highlights:
//! - **1-building-1-slot across ALL superweapons, ZERO merging**: every single
//!   silo / superweapon building gets its own slot (`#1..#N`).
//! - **Unlimited multi-column expansion**: columns grow naturally rightward
//!   with no hard column cap (handles 30+ Nuclear Silos cleanly).
//! - **Layout ② (`Split`, default)**: Left zone = Tactical Support Powers,
//!   vertical divider, Right zone = Large Superweapons — both independently
//!   overflowing into unlimited columns.
//! - **Layout ① (`Flow`, optional)**: Continuous auto-flowing columns.
//! - **Compact 75% (default) / Full 100%** cameo scale, live toggleable.
//! - **Dynamic safe vertical band**: strictly clamps below top-left HUD /
//!   messages (`safe_top_y`) and above bottom Command Bar (`safe_bottom_y`).
//! - **Collapsible edge pill**: folds down to a sleek left-edge badge showing
//!   total & ready counts (`支援/超武 N · 就緒 M >>`).
//!
//! ## Dependency rules
//! - Part of `ui/` — NEVER depends on `assets/`, `render/`, `audio/`, or `net/`.

use crate::ui::sidebar::Rect;

/// Logical zone classification for Layout ② (`Split`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeftSwCategory {
    TacticalSupport,
    LargeSuperweapon,
}

/// Column arrangement mode matching `[VERA] LeftSupportPowerLayout=`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LeftSwLayoutMode {
    /// Layout ② (default): Tactical Support zone | Divider | Large Superweapons zone.
    #[default]
    Split,
    /// Layout ①: Continuous rectangular grid filling one column at a time.
    Flow,
}

/// One expanded superweapon slot handed into the layout engine (already expanded
/// to 1-building-1-slot with zero merging).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftSwSlotInput {
    pub type_id: String,
    pub display_name: String,
    pub category: LeftSwCategory,
    pub building_id: Option<u64>,
    /// `Some(1..=N)` when this superweapon type has `>= 2` independent silos.
    pub silo_index: Option<usize>,
    pub is_ready: bool,
}

/// Inputs for one frame of Left Support Powers sidebar layout.
pub struct LeftSwBarInputs<'a> {
    pub enabled: bool,
    pub expanded: bool,
    pub layout_mode: LeftSwLayoutMode,
    /// `0.75` for Compact 75% (default), `1.0` for Full 100%.
    pub scale_factor: f32,
    /// Global UI / sidebar scale factor.
    pub ui_scale: f32,
    /// Minimum Y in screen pixels (below top-left HUD / mission messages).
    pub safe_top_y: f32,
    /// Maximum Y in screen pixels (above bottom Command Bar).
    pub safe_bottom_y: f32,
    pub screen_size: (f32, f32),
    pub slots: &'a [LeftSwSlotInput],
}

/// One placed slot on screen.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedLeftSwSlot {
    /// Index into the caller's `slots` slice.
    pub input_index: usize,
    pub type_id: String,
    pub category: LeftSwCategory,
    pub building_id: Option<u64>,
    pub silo_index: Option<usize>,
    pub column: usize,
    pub row: usize,
    pub rect: Rect,
}

/// Visual zone header in `Split` mode (`支援` or `超武`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LeftSwZoneHeader {
    pub category: LeftSwCategory,
    pub count: usize,
    pub ready_count: usize,
    pub rect: Rect,
}

/// Complete computed geometry for one frame of the Left Support Powers bar.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LeftSwBarLayout {
    pub visible: bool,
    pub expanded: bool,
    pub total_count: usize,
    pub ready_count: usize,
    pub panel_rect: Rect,
    pub zone_headers: Vec<LeftSwZoneHeader>,
    /// Optional vertical divider line rect between Support & Superweapon zones.
    pub divider_rect: Option<Rect>,
    pub placed_slots: Vec<PlacedLeftSwSlot>,
    /// Collapse tab (`<<`) when expanded, or edge pill (`支援/超武 N · 就緒 M >>`) when collapsed.
    pub toggle_rect: Rect,
}

/// Pointer hit outcome on [`LeftSwBarLayout`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeftSwBarHit {
    ToggleCollapse,
    ClickSlot { input_index: usize },
    PanelBackground,
}

impl LeftSwBarLayout {
    pub fn contains_point(&self, x: f32, y: f32) -> bool {
        if !self.visible {
            return false;
        }
        self.toggle_rect.contains(x, y) || (self.expanded && self.panel_rect.contains(x, y))
    }

    pub fn hit_test(&self, x: f32, y: f32) -> Option<LeftSwBarHit> {
        if !self.visible {
            return None;
        }
        if self.toggle_rect.contains(x, y) {
            return Some(LeftSwBarHit::ToggleCollapse);
        }
        if !self.expanded {
            return None;
        }
        for slot in &self.placed_slots {
            if slot.rect.contains(x, y) {
                return Some(LeftSwBarHit::ClickSlot {
                    input_index: slot.input_index,
                });
            }
        }
        if self.panel_rect.contains(x, y) {
            return Some(LeftSwBarHit::PanelBackground);
        }
        None
    }

    /// Hovered slot input index, if cursor lies over any visible slot.
    pub fn hovered_slot(&self, x: f32, y: f32) -> Option<usize> {
        if !self.visible || !self.expanded {
            return None;
        }
        self.placed_slots
            .iter()
            .find(|slot| slot.rect.contains(x, y))
            .map(|slot| slot.input_index)
    }
}

const BASE_CAMEO_W: f32 = 60.0;
const BASE_CAMEO_H: f32 = 48.0;

/// Compute the unlimited multi-column layout strictly inside `[safe_top_y..safe_bottom_y]`.
pub fn compute_layout(inputs: &LeftSwBarInputs<'_>) -> LeftSwBarLayout {
    if !inputs.enabled || inputs.slots.is_empty() {
        return LeftSwBarLayout::default();
    }

    let ui_scale = inputs.ui_scale.clamp(0.75, 2.5);
    let scale_factor = inputs.scale_factor.clamp(0.5, 1.25);
    let total_count = inputs.slots.len();
    let ready_count = inputs.slots.iter().filter(|s| s.is_ready).count();

    let safe_top = inputs.safe_top_y.clamp(4.0, (inputs.screen_size.1 - 60.0).max(4.0));
    let safe_bottom = inputs
        .safe_bottom_y
        .clamp(safe_top + 56.0, inputs.screen_size.1.max(safe_top + 56.0));
    let safe_h = (safe_bottom - safe_top).max(56.0);

    // Collapsed edge pill on the left margin.
    if !inputs.expanded {
        let pill_w = (124.0 * ui_scale).round();
        let pill_h = (26.0 * ui_scale).round();
        let pill_y = (safe_top + (safe_h - pill_h) * 0.5)
            .clamp(safe_top, (safe_bottom - pill_h).max(safe_top));
        return LeftSwBarLayout {
            visible: true,
            expanded: false,
            total_count,
            ready_count,
            panel_rect: Rect::default(),
            zone_headers: Vec::new(),
            divider_rect: None,
            placed_slots: Vec::new(),
            toggle_rect: Rect {
                x: (4.0 * ui_scale).round(),
                y: pill_y.round(),
                w: pill_w,
                h: pill_h,
            },
        };
    }

    let slot_w = (BASE_CAMEO_W * scale_factor * ui_scale).round().max(28.0);
    let slot_h = (BASE_CAMEO_H * scale_factor * ui_scale).round().max(22.0);
    let gap_x = (4.0 * ui_scale).round();
    let gap_y = (4.0 * ui_scale).round();
    let pad = (5.0 * ui_scale).round();
    let header_h = match inputs.layout_mode {
        LeftSwLayoutMode::Split => (18.0 * ui_scale).round(),
        LeftSwLayoutMode::Flow => 0.0,
    };
    let header_gap = if header_h > 0.0 {
        (3.0 * ui_scale).round()
    } else {
        0.0
    };

    let inner_avail_h = (safe_h - pad * 2.0 - header_h - header_gap).max(slot_h);
    let rows_per_col = (((inner_avail_h + gap_y) / (slot_h + gap_y)).floor() as usize).max(1);

    let panel_x = (4.0 * ui_scale).round();
    let mut placed_slots = Vec::with_capacity(total_count);
    let mut zone_headers = Vec::new();
    let mut divider_rect = None;

    let mut max_rows_used = 0usize;
    let mut cursor_x = panel_x + pad;
    let mut col_cursor = 0usize;

    match inputs.layout_mode {
        LeftSwLayoutMode::Split => {
            let support_indices: Vec<usize> = inputs
                .slots
                .iter()
                .enumerate()
                .filter_map(|(i, s)| (s.category == LeftSwCategory::TacticalSupport).then_some(i))
                .collect();
            let large_indices: Vec<usize> = inputs
                .slots
                .iter()
                .enumerate()
                .filter_map(|(i, s)| (s.category == LeftSwCategory::LargeSuperweapon).then_some(i))
                .collect();

            let mut place_zone = |indices: &[usize],
                                  category: LeftSwCategory,
                                  cursor_x: &mut f32,
                                  col_cursor: &mut usize,
                                  max_rows_used: &mut usize|
             -> Option<(f32, f32, usize, usize)> {
                if indices.is_empty() {
                    return None;
                }
                let zone_start_x = *cursor_x;
                let cols = indices.len().div_ceil(rows_per_col);
                let rows_in_zone = indices.len().min(rows_per_col);
                *max_rows_used = (*max_rows_used).max(rows_in_zone);
                let mut zone_ready = 0usize;
                for (local_idx, &input_index) in indices.iter().enumerate() {
                    let local_col = local_idx / rows_per_col;
                    let row = local_idx % rows_per_col;
                    let s = &inputs.slots[input_index];
                    if s.is_ready {
                        zone_ready += 1;
                    }
                    let x = zone_start_x + (local_col as f32) * (slot_w + gap_x);
                    placed_slots.push(PlacedLeftSwSlot {
                        input_index,
                        type_id: s.type_id.clone(),
                        category,
                        building_id: s.building_id,
                        silo_index: s.silo_index,
                        column: *col_cursor + local_col,
                        row,
                        rect: Rect {
                            x,
                            y: 0.0, // finalized once panel_y is known
                            w: slot_w,
                            h: slot_h,
                        },
                    });
                }
                let zone_w = (cols as f32) * slot_w + (cols.saturating_sub(1) as f32) * gap_x;
                *cursor_x = zone_start_x + zone_w;
                *col_cursor += cols;
                Some((zone_start_x, zone_w, indices.len(), zone_ready))
            };

            let sup_band = place_zone(
                &support_indices,
                LeftSwCategory::TacticalSupport,
                &mut cursor_x,
                &mut col_cursor,
                &mut max_rows_used,
            );
            let divider_x = if sup_band.is_some() && !large_indices.is_empty() {
                let div_pad = (5.0 * ui_scale).round();
                let x = cursor_x + div_pad;
                cursor_x = x + (2.0 * ui_scale).round() + div_pad;
                Some(x)
            } else {
                None
            };
            let large_band = place_zone(
                &large_indices,
                LeftSwCategory::LargeSuperweapon,
                &mut cursor_x,
                &mut col_cursor,
                &mut max_rows_used,
            );

            let content_h = (max_rows_used as f32) * slot_h
                + (max_rows_used.saturating_sub(1) as f32) * gap_y;
            let panel_h = (pad * 2.0 + header_h + header_gap + content_h).min(safe_h);
            let panel_y = (safe_top + (safe_h - panel_h) * 0.5)
                .clamp(safe_top, (safe_bottom - panel_h).max(safe_top))
                .round();
            let slots_top_y = panel_y + pad + header_h + header_gap;

            for slot in &mut placed_slots {
                slot.rect.y = slots_top_y + (slot.row as f32) * (slot_h + gap_y);
            }
            if let Some((zx, zw, cnt, rdy)) = sup_band {
                zone_headers.push(LeftSwZoneHeader {
                    category: LeftSwCategory::TacticalSupport,
                    count: cnt,
                    ready_count: rdy,
                    rect: Rect {
                        x: zx,
                        y: panel_y + pad,
                        w: zw,
                        h: header_h,
                    },
                });
            }
            if let Some((zx, zw, cnt, rdy)) = large_band {
                zone_headers.push(LeftSwZoneHeader {
                    category: LeftSwCategory::LargeSuperweapon,
                    count: cnt,
                    ready_count: rdy,
                    rect: Rect {
                        x: zx,
                        y: panel_y + pad,
                        w: zw,
                        h: header_h,
                    },
                });
            }
            if let Some(dx) = divider_x {
                divider_rect = Some(Rect {
                    x: dx,
                    y: panel_y + pad,
                    w: (2.0 * ui_scale).round().max(1.0),
                    h: (panel_h - pad * 2.0).max(8.0),
                });
            }

            let panel_w = (cursor_x - panel_x) + pad;
            let panel_rect = Rect {
                x: panel_x,
                y: panel_y,
                w: panel_w,
                h: panel_h,
            };
            let toggle_w = (16.0 * ui_scale).round();
            let toggle_h = (42.0 * ui_scale).round().min(panel_h);
            let toggle_rect = Rect {
                x: panel_rect.x + panel_rect.w,
                y: (panel_rect.y + (panel_rect.h - toggle_h) * 0.5).round(),
                w: toggle_w,
                h: toggle_h,
            };
            LeftSwBarLayout {
                visible: true,
                expanded: true,
                total_count,
                ready_count,
                panel_rect,
                zone_headers,
                divider_rect,
                placed_slots,
                toggle_rect,
            }
        }
        LeftSwLayoutMode::Flow => {
            // Order Support first, then Large Superweapons, flowing column by column.
            let mut ordered: Vec<usize> = inputs
                .slots
                .iter()
                .enumerate()
                .filter_map(|(i, s)| (s.category == LeftSwCategory::TacticalSupport).then_some(i))
                .collect();
            ordered.extend(
                inputs
                    .slots
                    .iter()
                    .enumerate()
                    .filter_map(|(i, s)| {
                        (s.category == LeftSwCategory::LargeSuperweapon).then_some(i)
                    }),
            );
            let cols = ordered.len().div_ceil(rows_per_col);
            max_rows_used = ordered.len().min(rows_per_col);
            let content_h = (max_rows_used as f32) * slot_h
                + (max_rows_used.saturating_sub(1) as f32) * gap_y;
            let panel_h = (pad * 2.0 + content_h).min(safe_h);
            let panel_y = (safe_top + (safe_h - panel_h) * 0.5)
                .clamp(safe_top, (safe_bottom - panel_h).max(safe_top))
                .round();
            let slots_top_y = panel_y + pad;

            for (idx, input_index) in ordered.into_iter().enumerate() {
                let col = idx / rows_per_col;
                let row = idx % rows_per_col;
                let s = &inputs.slots[input_index];
                placed_slots.push(PlacedLeftSwSlot {
                    input_index,
                    type_id: s.type_id.clone(),
                    category: s.category,
                    building_id: s.building_id,
                    silo_index: s.silo_index,
                    column: col,
                    row,
                    rect: Rect {
                        x: panel_x + pad + (col as f32) * (slot_w + gap_x),
                        y: slots_top_y + (row as f32) * (slot_h + gap_y),
                        w: slot_w,
                        h: slot_h,
                    },
                });
            }
            let content_w = (cols as f32) * slot_w + (cols.saturating_sub(1) as f32) * gap_x;
            let panel_rect = Rect {
                x: panel_x,
                y: panel_y,
                w: pad * 2.0 + content_w,
                h: panel_h,
            };
            let toggle_w = (16.0 * ui_scale).round();
            let toggle_h = (42.0 * ui_scale).round().min(panel_h);
            let toggle_rect = Rect {
                x: panel_rect.x + panel_rect.w,
                y: (panel_rect.y + (panel_rect.h - toggle_h) * 0.5).round(),
                w: toggle_w,
                h: toggle_h,
            };
            LeftSwBarLayout {
                visible: true,
                expanded: true,
                total_count,
                ready_count,
                panel_rect,
                zone_headers: Vec::new(),
                divider_rect: None,
                placed_slots,
                toggle_rect,
            }
        }
    }
}

#[cfg(all(test, tests_ui))]
mod tests {
    use super::*;

    fn make_slot(
        name: &str,
        category: LeftSwCategory,
        silo: Option<usize>,
        ready: bool,
    ) -> LeftSwSlotInput {
        LeftSwSlotInput {
            type_id: name.to_owned(),
            display_name: name.to_owned(),
            category,
            building_id: silo.map(|i| 100 + i as u64),
            silo_index: silo,
            is_ready: ready,
        }
    }

    #[test]
    fn split_layout_separates_support_and_30_nuclear_silos_with_unlimited_columns() {
        let mut slots = vec![
            make_slot("SpyPlaneSpecial", LeftSwCategory::TacticalSupport, None, true),
            make_slot("ParaDropSpecial", LeftSwCategory::TacticalSupport, None, false),
            make_slot("ForceShieldSpecial", LeftSwCategory::TacticalSupport, None, true),
        ];
        for i in 1..=30 {
            slots.push(make_slot(
                "NukeSpecial",
                LeftSwCategory::LargeSuperweapon,
                Some(i),
                i <= 5,
            ));
        }

        let layout = compute_layout(&LeftSwBarInputs {
            enabled: true,
            expanded: true,
            layout_mode: LeftSwLayoutMode::Split,
            scale_factor: 0.75,
            ui_scale: 1.0,
            safe_top_y: 80.0,
            safe_bottom_y: 660.0,
            screen_size: (1280.0, 720.0),
            slots: &slots,
        });

        assert!(layout.visible);
        assert_eq!(layout.total_count, 33);
        assert_eq!(layout.ready_count, 7);
        assert_eq!(
            layout.placed_slots.len(),
            33,
            "ZERO slots dropped even with 30 nuclear silos + 3 support powers"
        );
        assert_eq!(layout.zone_headers.len(), 2);
        assert!(layout.divider_rect.is_some());

        // Every support slot lies strictly left of the divider, every nuke strictly right.
        let div_x = layout.divider_rect.unwrap().x;
        for placed in &layout.placed_slots {
            if placed.category == LeftSwCategory::TacticalSupport {
                assert!(placed.rect.x + placed.rect.w < div_x);
            } else {
                assert!(placed.rect.x > div_x);
            }
            // Strictly within safe vertical band [80..660].
            assert!(placed.rect.y >= 80.0);
            assert!(placed.rect.y + placed.rect.h <= 660.0);
        }
        assert!(layout.panel_rect.y >= 80.0);
        assert!(layout.panel_rect.y + layout.panel_rect.h <= 660.0);
    }

    #[test]
    fn compact_75_fits_more_rows_per_column_than_full_100() {
        let slots: Vec<_> = (1..=20)
            .map(|i| make_slot("NukeSpecial", LeftSwCategory::LargeSuperweapon, Some(i), false))
            .collect();
        let compact = compute_layout(&LeftSwBarInputs {
            enabled: true,
            expanded: true,
            layout_mode: LeftSwLayoutMode::Flow,
            scale_factor: 0.75,
            ui_scale: 1.0,
            safe_top_y: 80.0,
            safe_bottom_y: 620.0,
            screen_size: (1280.0, 720.0),
            slots: &slots,
        });
        let full = compute_layout(&LeftSwBarInputs {
            enabled: true,
            expanded: true,
            layout_mode: LeftSwLayoutMode::Flow,
            scale_factor: 1.0,
            ui_scale: 1.0,
            safe_top_y: 80.0,
            safe_bottom_y: 620.0,
            screen_size: (1280.0, 720.0),
            slots: &slots,
        });
        let compact_cols = compact.placed_slots.iter().map(|s| s.column).max().unwrap() + 1;
        let full_cols = full.placed_slots.iter().map(|s| s.column).max().unwrap() + 1;
        assert!(
            compact_cols <= full_cols,
            "compact 75% ({compact_cols} cols) should be at least as dense as full 100% ({full_cols} cols)"
        );
        assert!(compact.placed_slots[0].rect.w < full.placed_slots[0].rect.w);
    }

    #[test]
    fn collapsed_mode_exposes_edge_pill_with_counts_and_no_slots() {
        let slots = vec![
            make_slot("SpyPlaneSpecial", LeftSwCategory::TacticalSupport, None, true),
            make_slot("NukeSpecial", LeftSwCategory::LargeSuperweapon, Some(1), true),
            make_slot("NukeSpecial", LeftSwCategory::LargeSuperweapon, Some(2), false),
        ];
        let layout = compute_layout(&LeftSwBarInputs {
            enabled: true,
            expanded: false,
            layout_mode: LeftSwLayoutMode::Split,
            scale_factor: 0.75,
            ui_scale: 1.0,
            safe_top_y: 80.0,
            safe_bottom_y: 660.0,
            screen_size: (1280.0, 720.0),
            slots: &slots,
        });
        assert!(layout.visible);
        assert!(!layout.expanded);
        assert_eq!(layout.total_count, 3);
        assert_eq!(layout.ready_count, 2);
        assert!(layout.placed_slots.is_empty());
        assert_eq!(
            layout.hit_test(layout.toggle_rect.x + 5.0, layout.toggle_rect.y + 5.0),
            Some(LeftSwBarHit::ToggleCollapse)
        );
    }
}
