//! Render-agnostic model and layout for the experimental ①＋② Per-Factory
//! Production Queue UI (`[General] PerFactoryQueues=yes`).
//!
//! Layout overview:
//! - Auto-hides completely whenever the active sidebar tab has `<= 1` factory.
//! - **① Compact Type-Grouped Bar**: anchored flush to the left of the right
//!   sidebar's tab row. Shows `ALL busy/total` (or battlefield-selected scope),
//!   one compact chip per factory building type (`Name ×N`), and the `<< 詳情`
//!   drawer toggle. Height stays constant whether the player owns 2 or 50+
//!   factories.
//! - **② Collapsible Left Floating Scrollable Factory Drawer**: pops out below
//!   the compact bar when toggled open, listing every matching factory with
//!   filter pills (`All` / `Busy` / `Idle`), live progress bars, queue counts,
//!   single-click focus, double-click camera jump, and mouse-wheel scrolling.
//!
//! ## Dependency rules
//! - Part of `ui/` — NEVER depends on `assets/`, `render/`, `audio/`, or `net/`.

use crate::sim::intern::InternedId;
use crate::sim::production::{PlayerFactorySlotView, ProductionCategory};
use crate::ui::sidebar::{Rect, SidebarTab};

/// Which factory subset receives newly clicked sidebar cameo orders on a tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PerFactorySelection {
    /// Load-balance across all eligible factories of this tab (or across the
    /// battlefield-selected subset when matching factories are selected).
    #[default]
    All,
    /// Load-balance across every factory of a specific building type
    /// (e.g. Allied War Factory vs captured Soviet War Factory).
    BuildingType(InternedId),
    /// Direct orders exclusively to one specific factory building.
    Single(u64),
}

/// Filter pill inside the ② Left Floating Scrollable Factory Drawer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FactoryDrawerFilter {
    #[default]
    All,
    Busy,
    Idle,
}

/// Retained client-side UI state for the ①＋② per-factory selector.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PerFactoryUiState {
    selection_by_tab: [PerFactorySelection; 6],
    pub drawer_open: bool,
    pub drawer_filter: FactoryDrawerFilter,
    pub drawer_scroll_row: usize,
    last_row_click: Option<(u64, u64)>,
}

impl Default for PerFactoryUiState {
    fn default() -> Self {
        Self {
            selection_by_tab: [PerFactorySelection::All; 6],
            drawer_open: false,
            drawer_filter: FactoryDrawerFilter::All,
            drawer_scroll_row: 0,
            last_row_click: None,
        }
    }
}

impl PerFactoryUiState {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn selection(&self, tab: SidebarTab) -> PerFactorySelection {
        self.selection_by_tab[tab_slot_index(tab)]
    }

    pub fn set_selection(&mut self, tab: SidebarTab, selection: PerFactorySelection) {
        self.selection_by_tab[tab_slot_index(tab)] = selection;
    }

    /// Reconcile saved selection against live slots: if a pinned building or
    /// building type no longer exists on this tab, fall back cleanly to `All`.
    pub fn reconcile(&mut self, tab: SidebarTab, tab_slots: &[&PlayerFactorySlotView]) {
        let idx = tab_slot_index(tab);
        match self.selection_by_tab[idx] {
            PerFactorySelection::All => {}
            PerFactorySelection::Single(bid) => {
                if !tab_slots.iter().any(|s| s.building_id == bid) {
                    self.selection_by_tab[idx] = PerFactorySelection::All;
                }
            }
            PerFactorySelection::BuildingType(tid) => {
                if !tab_slots.iter().any(|s| s.type_id == tid) {
                    self.selection_by_tab[idx] = PerFactorySelection::All;
                }
            }
        }
        if tab_slots.len() <= 1 {
            self.drawer_open = false;
            self.drawer_scroll_row = 0;
        }
    }

    /// Record a click on a drawer factory row; returns `true` if this click
    /// qualifies as a double-click (within 400 ms on the same building).
    pub fn record_row_click(&mut self, building_id: u64, now_ms: u64) -> bool {
        let is_double = self
            .last_row_click
            .is_some_and(|(prev_id, prev_ms)| prev_id == building_id && now_ms.saturating_sub(prev_ms) <= 400);
        self.last_row_click = if is_double {
            None
        } else {
            Some((building_id, now_ms))
        };
        is_double
    }
}

/// Resolved command routing target `(target_building, scope_buildings)` for
/// `Command::QueueProductionAtFactory` / `CancelProductionAtFactory` /
/// `SuspendProductionAtFactory`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ResolvedFactoryTarget {
    pub target_building: Option<u64>,
    pub scope_buildings: Vec<u64>,
}

/// Resolve the active factory target/scope for a sidebar cameo command on `tab`.
pub fn resolve_command_target(
    selection: PerFactorySelection,
    tab_slots: &[&PlayerFactorySlotView],
    battlefield_selected: &[u64],
) -> ResolvedFactoryTarget {
    match selection {
        PerFactorySelection::Single(bid)
            if tab_slots.iter().any(|slot| slot.building_id == bid) =>
        {
            ResolvedFactoryTarget {
                target_building: Some(bid),
                scope_buildings: Vec::new(),
            }
        }
        PerFactorySelection::BuildingType(tid) => {
            let matching: Vec<u64> = tab_slots
                .iter()
                .filter(|slot| slot.type_id == tid)
                .map(|slot| slot.building_id)
                .collect();
            if matching.len() == 1 {
                ResolvedFactoryTarget {
                    target_building: Some(matching[0]),
                    scope_buildings: Vec::new(),
                }
            } else {
                ResolvedFactoryTarget {
                    target_building: None,
                    scope_buildings: matching,
                }
            }
        }
        _ => {
            let scoped: Vec<u64> = tab_slots
                .iter()
                .filter(|slot| battlefield_selected.contains(&slot.building_id))
                .map(|slot| slot.building_id)
                .collect();
            if scoped.len() == 1 {
                ResolvedFactoryTarget {
                    target_building: Some(scoped[0]),
                    scope_buildings: Vec::new(),
                }
            } else {
                ResolvedFactoryTarget {
                    target_building: None,
                    scope_buildings: scoped,
                }
            }
        }
    }
}

/// Queue categories that belong to `tab` under either 4-tab or 6-tab mode.
pub fn tab_queue_categories(tab: SidebarTab, six_tabs: bool) -> &'static [ProductionCategory] {
    match tab {
        SidebarTab::Building => &[ProductionCategory::Building],
        SidebarTab::Defense => &[ProductionCategory::Defense],
        SidebarTab::Infantry => &[ProductionCategory::Infantry],
        SidebarTab::Vehicle if six_tabs => &[ProductionCategory::Vehicle],
        SidebarTab::Vehicle => &[
            ProductionCategory::Vehicle,
            ProductionCategory::Aircraft,
            ProductionCategory::Ship,
        ],
        SidebarTab::Aircraft => &[ProductionCategory::Aircraft],
        SidebarTab::Naval => &[ProductionCategory::Ship],
    }
}

/// Filter `all_slots` down to slots belonging to `tab`.
pub fn slots_for_tab<'a>(
    all_slots: &'a [PlayerFactorySlotView],
    tab: SidebarTab,
    six_tabs: bool,
) -> Vec<&'a PlayerFactorySlotView> {
    let cats = tab_queue_categories(tab, six_tabs);
    all_slots
        .iter()
        .filter(|slot| cats.contains(&slot.queue_category))
        .collect()
}

fn tab_slot_index(tab: SidebarTab) -> usize {
    match tab {
        SidebarTab::Building => 0,
        SidebarTab::Defense => 1,
        SidebarTab::Infantry => 2,
        SidebarTab::Vehicle => 3,
        SidebarTab::Aircraft => 4,
        SidebarTab::Naval => 5,
    }
}

/// One type-grouped summary chip in ① Compact Bar (e.g. `WarFactory ×12`).
#[derive(Debug, Clone, PartialEq)]
pub struct FactoryTypeGroupChip {
    pub type_id: InternedId,
    pub short_name: String,
    pub total_count: usize,
    pub busy_count: usize,
    pub ready_count: usize,
    pub active: bool,
    pub rect: Rect,
}

/// One visible factory row inside ② Left Floating Scrollable Factory Drawer.
#[derive(Debug, Clone, PartialEq)]
pub struct FactoryDrawerRow {
    pub building_id: u64,
    pub display_label: String,
    pub active_item_label: Option<String>,
    pub is_primary: bool,
    pub progress: f32,
    pub is_ready: bool,
    pub is_on_hold: bool,
    pub queued_count: usize,
    pub focused: bool,
    pub in_battlefield_scope: bool,
    pub world_cell: (u16, u16),
    pub rect: Rect,
}

/// Filter pill hit region in ② Drawer header.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct FactoryFilterPill {
    pub filter: FactoryDrawerFilter,
    pub count: usize,
    pub active: bool,
    pub rect: Rect,
}

/// Complete computed geometry & contents for one frame of ①＋② UI.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PerFactoryBarLayout {
    pub visible: bool,
    pub total_factories: usize,
    pub busy_factories: usize,
    pub idle_factories: usize,
    pub battlefield_scoped_count: usize,
    pub all_active: bool,
    pub bar_rect: Rect,
    pub all_chip_rect: Rect,
    pub type_chips: Vec<FactoryTypeGroupChip>,
    pub details_toggle_rect: Rect,
    pub drawer_open: bool,
    pub drawer_rect: Rect,
    pub filter_pills: [FactoryFilterPill; 3],
    pub visible_rows: Vec<FactoryDrawerRow>,
    pub total_filtered_rows: usize,
    pub scroll_row: usize,
    pub max_scroll_row: usize,
}

/// Hit-test outcome for a pointer click inside [`PerFactoryBarLayout`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PerFactoryHit {
    SelectAll,
    SelectBuildingType(InternedId),
    ToggleDrawer,
    SetFilter(FactoryDrawerFilter),
    SelectFactoryRow {
        building_id: u64,
        world_cell: (u16, u16),
    },
    /// Click landed on the panel background (consume so battlefield does not react).
    PanelBackground,
}

impl PerFactoryBarLayout {
    pub fn contains_point(&self, x: f32, y: f32) -> bool {
        if !self.visible {
            return false;
        }
        self.bar_rect.contains(x, y) || (self.drawer_open && self.drawer_rect.contains(x, y))
    }

    pub fn drawer_contains(&self, x: f32, y: f32) -> bool {
        self.visible && self.drawer_open && self.drawer_rect.contains(x, y)
    }

    pub fn hit_test(&self, x: f32, y: f32) -> Option<PerFactoryHit> {
        if !self.visible {
            return None;
        }
        if self.all_chip_rect.contains(x, y) {
            return Some(PerFactoryHit::SelectAll);
        }
        if self.details_toggle_rect.contains(x, y) {
            return Some(PerFactoryHit::ToggleDrawer);
        }
        for chip in &self.type_chips {
            if chip.rect.contains(x, y) {
                return Some(PerFactoryHit::SelectBuildingType(chip.type_id));
            }
        }
        if self.drawer_open && self.drawer_rect.contains(x, y) {
            for pill in &self.filter_pills {
                if pill.rect.contains(x, y) {
                    return Some(PerFactoryHit::SetFilter(pill.filter));
                }
            }
            for row in &self.visible_rows {
                if row.rect.contains(x, y) {
                    return Some(PerFactoryHit::SelectFactoryRow {
                        building_id: row.building_id,
                        world_cell: row.world_cell,
                    });
                }
            }
            return Some(PerFactoryHit::PanelBackground);
        }
        if self.bar_rect.contains(x, y) {
            return Some(PerFactoryHit::PanelBackground);
        }
        None
    }
}

/// Inputs for computing one frame's [`PerFactoryBarLayout`].
pub struct PerFactoryLayoutInputs<'a> {
    pub tab: SidebarTab,
    pub six_tabs: bool,
    pub all_slots: &'a [PlayerFactorySlotView],
    pub battlefield_selected: &'a [u64],
    pub state: &'a PerFactoryUiState,
    /// Right sidebar top-left X coordinate in screen pixels.
    pub sidebar_left_x: f32,
    /// Anchor Y coordinate in screen pixels (top of tab strip / cameo area).
    pub anchor_top_y: f32,
    pub screen_size: (f32, f32),
    pub scale: f32,
}

/// Compute screen-space layout for the ① Compact Type-Grouped Bar and optional
/// ② Left Floating Scrollable Factory Drawer.
pub fn compute_layout(inputs: &PerFactoryLayoutInputs<'_>) -> PerFactoryBarLayout {
    let tab_slots = slots_for_tab(inputs.all_slots, inputs.tab, inputs.six_tabs);
    // Auto-hide whenever the active tab has 0 or 1 factory (zero clutter!).
    if tab_slots.len() <= 1 {
        return PerFactoryBarLayout::default();
    }

    let scale = inputs.scale.clamp(0.75, 2.5);
    let pad = (4.0 * scale).round();
    let gap = (3.0 * scale).round();
    let bar_h = (26.0 * scale).round();
    let chip_h = bar_h - pad * 2.0;

    let total_factories = tab_slots.len();
    let busy_factories = tab_slots
        .iter()
        .filter(|s| s.active_type_id.is_some() || s.queued_count > 0)
        .count();
    let idle_factories = total_factories.saturating_sub(busy_factories);
    let battlefield_scoped_count = tab_slots
        .iter()
        .filter(|s| inputs.battlefield_selected.contains(&s.building_id))
        .count();

    let selection = inputs.state.selection(inputs.tab);
    let all_active = matches!(selection, PerFactorySelection::All);

    // Group factories by building type preserving first-seen order.
    let mut grouped: Vec<(InternedId, String, usize, usize, usize)> = Vec::new();
    for slot in &tab_slots {
        let is_busy = slot.active_type_id.is_some() || slot.queued_count > 0;
        if let Some(entry) = grouped.iter_mut().find(|g| g.0 == slot.type_id) {
            entry.2 += 1;
            if is_busy {
                entry.3 += 1;
            }
            if slot.is_ready {
                entry.4 += 1;
            }
        } else {
            grouped.push((
                slot.type_id,
                abbreviate_factory_name(&slot.display_name, 8),
                1,
                usize::from(is_busy),
                usize::from(slot.is_ready),
            ));
        }
    }

    // Build ① Compact Bar horizontally, anchored flush left of the right sidebar.
    let all_w = (74.0 * scale).round();
    let toggle_w = (58.0 * scale).round();
    let max_chips = grouped.len().min(3);
    let chip_w = (68.0 * scale).round();
    let bar_w = pad * 2.0
        + all_w
        + gap
        + (max_chips as f32) * (chip_w + gap)
        + toggle_w;
    let max_bar_w = (inputs.sidebar_left_x - 8.0 * scale).max(all_w + toggle_w + pad * 2.0 + gap);
    let bar_w = bar_w.min(max_bar_w);
    let bar_x = (inputs.sidebar_left_x - bar_w - 4.0 * scale).max(4.0);
    let bar_y = inputs
        .anchor_top_y
        .clamp(4.0, (inputs.screen_size.1 - bar_h - 8.0).max(4.0));

    let bar_rect = Rect {
        x: bar_x,
        y: bar_y,
        w: bar_w,
        h: bar_h,
    };

    let mut cursor_x = bar_x + pad;
    let all_chip_rect = Rect {
        x: cursor_x,
        y: bar_y + pad,
        w: all_w,
        h: chip_h,
    };
    cursor_x += all_w + gap;

    let details_toggle_rect = Rect {
        x: bar_x + bar_w - pad - toggle_w,
        y: bar_y + pad,
        w: toggle_w,
        h: chip_h,
    };

    let mut type_chips = Vec::with_capacity(max_chips);
    for (type_id, short_name, total_count, busy_count, ready_count) in
        grouped.into_iter().take(max_chips)
    {
        if cursor_x + chip_w + gap > details_toggle_rect.x {
            break;
        }
        let rect = Rect {
            x: cursor_x,
            y: bar_y + pad,
            w: chip_w,
            h: chip_h,
        };
        cursor_x += chip_w + gap;
        type_chips.push(FactoryTypeGroupChip {
            type_id,
            short_name,
            total_count,
            busy_count,
            ready_count,
            active: selection == PerFactorySelection::BuildingType(type_id),
            rect,
        });
    }

    // Build ② Collapsible Left Floating Scrollable Factory Drawer when open.
    let drawer_open = inputs.state.drawer_open;
    let mut drawer_rect = Rect::default();
    let mut filter_pills = [
        FactoryFilterPill {
            filter: FactoryDrawerFilter::All,
            count: total_factories,
            active: inputs.state.drawer_filter == FactoryDrawerFilter::All,
            rect: Rect::default(),
        },
        FactoryFilterPill {
            filter: FactoryDrawerFilter::Busy,
            count: busy_factories,
            active: inputs.state.drawer_filter == FactoryDrawerFilter::Busy,
            rect: Rect::default(),
        },
        FactoryFilterPill {
            filter: FactoryDrawerFilter::Idle,
            count: idle_factories,
            active: inputs.state.drawer_filter == FactoryDrawerFilter::Idle,
            rect: Rect::default(),
        },
    ];
    let mut visible_rows = Vec::new();
    let mut total_filtered_rows = 0usize;
    let mut scroll_row = 0usize;
    let mut max_scroll_row = 0usize;

    if drawer_open {
        // Assign per-type #1..#N indices in stable building order.
        let mut type_ordinals: Vec<(InternedId, usize)> = Vec::new();
        let indexed_slots: Vec<(&PlayerFactorySlotView, usize)> = tab_slots
            .iter()
            .map(|slot| {
                let ord = if let Some(entry) = type_ordinals.iter_mut().find(|e| e.0 == slot.type_id)
                {
                    entry.1 += 1;
                    entry.1
                } else {
                    type_ordinals.push((slot.type_id, 1));
                    1
                };
                (*slot, ord)
            })
            .collect();

        let filtered: Vec<(&PlayerFactorySlotView, usize)> = indexed_slots
            .into_iter()
            .filter(|(slot, _)| {
                let is_busy = slot.active_type_id.is_some() || slot.queued_count > 0;
                match inputs.state.drawer_filter {
                    FactoryDrawerFilter::All => true,
                    FactoryDrawerFilter::Busy => is_busy,
                    FactoryDrawerFilter::Idle => !is_busy,
                }
            })
            .collect();
        total_filtered_rows = filtered.len();

        let drawer_w = bar_w.max((226.0 * scale).round()).min(max_bar_w);
        let drawer_x = (inputs.sidebar_left_x - drawer_w - 4.0 * scale).max(4.0);
        let drawer_y = bar_y + bar_h + gap;
        let header_h = (22.0 * scale).round();
        let row_h = (28.0 * scale).round();
        let row_gap = (2.0 * scale).round();
        let avail_h = (inputs.screen_size.1 - drawer_y - 12.0 * scale).max(header_h + row_h + pad * 2.0);
        let max_rows_fit = (((avail_h - header_h - pad * 2.0) / (row_h + row_gap)).floor() as usize)
            .clamp(1, 14);
        let rows_shown = total_filtered_rows.clamp(1, max_rows_fit);
        max_scroll_row = total_filtered_rows.saturating_sub(max_rows_fit);
        scroll_row = inputs.state.drawer_scroll_row.min(max_scroll_row);

        let drawer_h = pad * 2.0 + header_h + gap + (rows_shown as f32) * (row_h + row_gap);
        drawer_rect = Rect {
            x: drawer_x,
            y: drawer_y,
            w: drawer_w,
            h: drawer_h.min(avail_h),
        };

        // 3 equal filter pills across the drawer header.
        let pill_w = ((drawer_w - pad * 2.0 - gap * 2.0) / 3.0).floor();
        for (idx, pill) in filter_pills.iter_mut().enumerate() {
            pill.rect = Rect {
                x: drawer_x + pad + (idx as f32) * (pill_w + gap),
                y: drawer_y + pad,
                w: pill_w,
                h: header_h - 2.0,
            };
        }

        let mut row_y = drawer_y + pad + header_h + gap;
        for (slot, ordinal) in filtered.into_iter().skip(scroll_row).take(max_rows_fit) {
            let display_label = format!(
                "{} #{}",
                abbreviate_factory_name(&slot.display_name, 14),
                ordinal
            );
            visible_rows.push(FactoryDrawerRow {
                building_id: slot.building_id,
                display_label,
                active_item_label: slot
                    .active_display_name
                    .as_deref()
                    .map(|n| abbreviate_factory_name(n, 14)),
                is_primary: slot.is_primary,
                progress: slot.progress,
                is_ready: slot.is_ready,
                is_on_hold: slot.is_on_hold,
                queued_count: slot.queued_count,
                focused: selection == PerFactorySelection::Single(slot.building_id),
                in_battlefield_scope: inputs.battlefield_selected.contains(&slot.building_id),
                world_cell: slot.world_cell,
                rect: Rect {
                    x: drawer_x + pad,
                    y: row_y,
                    w: drawer_w - pad * 2.0,
                    h: row_h,
                },
            });
            row_y += row_h + row_gap;
        }
    }

    PerFactoryBarLayout {
        visible: true,
        total_factories,
        busy_factories,
        idle_factories,
        battlefield_scoped_count,
        all_active,
        bar_rect,
        all_chip_rect,
        type_chips,
        details_toggle_rect,
        drawer_open,
        drawer_rect,
        filter_pills,
        visible_rows,
        total_filtered_rows,
        scroll_row,
        max_scroll_row,
    }
}

fn abbreviate_factory_name(name: &str, max_chars: usize) -> String {
    let trimmed = name.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_owned();
    }
    let mut out: String = trimmed.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('.');
    out
}

#[cfg(all(test, tests_ui))]
mod tests {
    use super::*;
    use crate::sim::intern::StringInterner;

    fn make_slot(
        interner: &mut StringInterner,
        building_id: u64,
        type_name: &str,
        display_name: &str,
        queue_category: ProductionCategory,
        active: Option<&str>,
        queued_count: usize,
    ) -> PlayerFactorySlotView {
        let type_id = interner.intern(type_name);
        let active_type_id = active.map(|a| interner.intern(a));
        PlayerFactorySlotView {
            building_id,
            type_id,
            display_name: display_name.to_owned(),
            factory_category: queue_category,
            queue_category,
            is_primary: building_id == 1,
            active_type_id,
            active_display_name: active.map(ToOwned::to_owned),
            progress: if active.is_some() { 0.5 } else { 0.0 },
            is_ready: false,
            is_on_hold: false,
            queued_count,
            world_cell: (10 + building_id as u16, 20),
        }
    }

    #[test]
    fn auto_hides_with_zero_or_one_factory() {
        let mut interner = StringInterner::new();
        let single = vec![make_slot(
            &mut interner,
            1,
            "GAWEAP",
            "War Factory",
            ProductionCategory::Vehicle,
            None,
            0,
        )];
        let state = PerFactoryUiState::default();
        let layout = compute_layout(&PerFactoryLayoutInputs {
            tab: SidebarTab::Vehicle,
            six_tabs: true,
            all_slots: &single,
            battlefield_selected: &[],
            state: &state,
            sidebar_left_x: 1100.0,
            anchor_top_y: 200.0,
            screen_size: (1280.0, 720.0),
            scale: 1.0,
        });
        assert!(!layout.visible);
    }

    #[test]
    fn groups_15_factories_into_two_type_chips_and_scrolls_drawer() {
        let mut interner = StringInterner::new();
        let mut slots = Vec::new();
        for i in 1..=12 {
            let active = (i <= 9).then_some("Rhino");
            slots.push(make_slot(
                &mut interner,
                i,
                "NAWEAP",
                "Soviet War Factory",
                ProductionCategory::Vehicle,
                active,
                if active.is_some() { 2 } else { 0 },
            ));
        }
        for i in 13..=15 {
            let active = (i <= 14).then_some("Grizzly");
            slots.push(make_slot(
                &mut interner,
                i,
                "GAWEAP",
                "Allied War Factory",
                ProductionCategory::Vehicle,
                active,
                if active.is_some() { 1 } else { 0 },
            ));
        }

        let mut state = PerFactoryUiState {
            drawer_open: true,
            ..Default::default()
        };
        let layout = compute_layout(&PerFactoryLayoutInputs {
            tab: SidebarTab::Vehicle,
            six_tabs: true,
            all_slots: &slots,
            battlefield_selected: &[13, 14],
            state: &state,
            sidebar_left_x: 1112.0,
            anchor_top_y: 180.0,
            screen_size: (1280.0, 720.0),
            scale: 1.0,
        });

        assert!(layout.visible);
        assert_eq!(layout.total_factories, 15);
        assert_eq!(layout.busy_factories, 11);
        assert_eq!(layout.idle_factories, 4);
        assert_eq!(layout.battlefield_scoped_count, 2);
        assert_eq!(layout.type_chips.len(), 2);
        assert_eq!(layout.type_chips[0].total_count, 12);
        assert_eq!(layout.type_chips[1].total_count, 3);
        assert!(layout.drawer_open);
        assert_eq!(layout.total_filtered_rows, 15);
        assert!(layout.max_scroll_row > 0);
        assert!(layout.bar_rect.x + layout.bar_rect.w <= 1112.0);

        // Switching to Idle filter shows exactly the 4 idle factories.
        state.drawer_filter = FactoryDrawerFilter::Idle;
        let idle_layout = compute_layout(&PerFactoryLayoutInputs {
            tab: SidebarTab::Vehicle,
            six_tabs: true,
            all_slots: &slots,
            battlefield_selected: &[],
            state: &state,
            sidebar_left_x: 1112.0,
            anchor_top_y: 180.0,
            screen_size: (1280.0, 720.0),
            scale: 1.0,
        });
        assert_eq!(idle_layout.total_filtered_rows, 4);
        assert_eq!(idle_layout.visible_rows.len(), 4);
    }

    #[test]
    fn resolves_single_type_and_battlefield_scope_targets() {
        let mut interner = StringInterner::new();
        let slots = vec![
            make_slot(&mut interner, 10, "NAWEAP", "Soviet WF", ProductionCategory::Vehicle, None, 0),
            make_slot(&mut interner, 11, "NAWEAP", "Soviet WF", ProductionCategory::Vehicle, None, 0),
            make_slot(&mut interner, 12, "GAWEAP", "Allied WF", ProductionCategory::Vehicle, None, 0),
        ];
        let tab_slots = slots_for_tab(&slots, SidebarTab::Vehicle, true);

        let target_single = resolve_command_target(PerFactorySelection::Single(11), &tab_slots, &[10, 12]);
        assert_eq!(target_single.target_building, Some(11));

        let sov_id = interner.get("NAWEAP").unwrap();
        let target_type = resolve_command_target(PerFactorySelection::BuildingType(sov_id), &tab_slots, &[]);
        assert_eq!(target_type.target_building, None);
        assert_eq!(target_type.scope_buildings, vec![10, 11]);

        let target_scoped = resolve_command_target(PerFactorySelection::All, &tab_slots, &[10, 12]);
        assert_eq!(target_scoped.target_building, None);
        assert_eq!(target_scoped.scope_buildings, vec![10, 12]);
    }
}
