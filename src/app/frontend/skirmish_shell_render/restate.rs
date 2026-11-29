//! Mission restate briefing 0x10C over the active-game shell, as Diplomacy
//! 0x73: title, Return and status line in the right-panel places, and the
//! briefing as a plain left/top static wrapped and clipped to its rect
//! (`OwnerDraw_Static` 0x006153E0).
//!
//! Return and the briefing paint from 0x10C's `vera20k-gui` nodes
//! ([`super::gui_paint`]), made current first every frame.

use super::gui_paint::GuiStyle;
use super::{SHELL_CONTROL_TEXT_DEPTH, SHELL_LABEL_TEXT_RGB};
use crate::app::frontend::state::FrontendState;
use crate::app::input::restate::DIALOG;
use crate::app::match_runtime::state::MatchState;
use crate::app::persistence::PersistenceState;
use crate::app::process_assets::ProcessAssets;
use crate::app::renderer_state::RendererState;
use crate::app::state::PlatformState;
use crate::ui::shell::restate::RestateControl;

pub(crate) fn render_restate_shell(
    platform: &mut PlatformState,
    renderer: &mut RendererState,
    frontend: &FrontendState,
    match_state: &mut MatchState,
    process_assets: &ProcessAssets,
    persistence: &PersistenceState,
    encoder: &mut wgpu::CommandEncoder,
    destination: &wgpu::Texture,
) -> anyhow::Result<()> {
    let layout =
        crate::app::input::restate::sync(platform, renderer, frontend, match_state, persistence)
            .expect("active 0x10C geometry");
    let frame = super::in_game_shell::paint_dialog(
        platform,
        renderer,
        frontend,
        match_state,
        process_assets,
        persistence,
        &DIALOG,
        |paint, ui| {
            let (ime, bit_font) = (&platform.ime, &renderer.bit_font);
            let content = RestateControl::Content.id();
            // The briefing 0x6E7 is SS_LEFT, top aligned (its node's `Align`),
            // its text the node's own (`input::restate::sync`), borrowed.
            let themed = platform
                .game_config
                .as_ref()
                .is_some_and(|c| c.graphics.faction_theme);
            let font = bit_font;
            if themed || font.outline.is_some() {
                let briefing = &match_state.match_presentation.restate_text;
                use crate::render::campaign_ui::{CREAM, wrap};
                use crate::render::shell_text::{ScissorRect, ShellTextDraw};
                let color = |rgb: [u8; 3]| rgb.map(|v| f32::from(v) / 255.);
                let label_color = if themed {
                    crate::app::presentation::sidebar_render::experimental_player_label(match_state)
                } else {
                    SHELL_LABEL_TEXT_RGB
                };
                let body_color = if themed {
                    color(CREAM)
                } else {
                    SHELL_LABEL_TEXT_RGB
                };
                let rect = layout.content;
                let line_height = font.cell_height();
                let mut y = rect.y as f32;
                let mut instances = Vec::new();
                for paragraph in briefing.lines() {
                    if paragraph.trim().is_empty() {
                        y += line_height;
                        continue;
                    }
                    let paragraph = paragraph.trim();
                    let label_end = paragraph
                        .find([':', '：'])
                        .map_or(0, |i| i + paragraph[i..].chars().next().unwrap().len_utf8());
                    for line in wrap(paragraph, rect.w as f32, |s| font.text_width(s) as f32) {
                        if y >= (rect.y + rect.h) as f32 {
                            break;
                        }
                        let offset = line.as_ptr() as usize - paragraph.as_ptr() as usize;
                        let (label, body) =
                            line.split_at(label_end.saturating_sub(offset).min(line.len()));
                        let x = rect.x as f32;
                        instances.extend(font.build_text(
                            label,
                            x,
                            y,
                            1.,
                            SHELL_CONTROL_TEXT_DEPTH,
                            label_color,
                            [0.; 2],
                        ));
                        instances.extend(font.build_text(
                            body,
                            x + font.text_width(label) as f32,
                            y,
                            1.,
                            SHELL_CONTROL_TEXT_DEPTH,
                            body_color,
                            [0.; 2],
                        ));
                        y += line_height;
                    }
                }
                if rect.w > 0 && rect.h > 0 {
                    paint.texts.push(ShellTextDraw {
                        instances,
                        scissor: ScissorRect {
                            x: rect.x.max(0) as u32,
                            y: rect.y.max(0) as u32,
                            w: rect.w as u32,
                            h: rect.h as u32,
                        },
                    });
                }
            } else {
                paint.nodes(
                    ime,
                    bit_font,
                    frontend,
                    match_state,
                    process_assets,
                    ui,
                    &[content],
                    GuiStyle::default(),
                );
            }
        },
    );
    super::in_game_shell::render_in_game_shell_frame(
        platform,
        renderer,
        frontend,
        match_state,
        persistence,
        encoder,
        destination,
        frame,
    )
}
