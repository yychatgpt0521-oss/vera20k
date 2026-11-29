use super::*;

const INK: [u8; 3] = [238, 230, 212];

struct Line<'a> {
    text: &'a str,
    x: f32,
    y: f32,
    size: f32,
    color: [u8; 3],
}

// Both demo missions share the same layout. Original CSF strings and the
// active mod's GAME.FNT stay authoritative. Unfittable copy uses classic.
fn lines<'a>(font: &BitFont, c: &'a CampaignLoadingPresentation) -> Option<Vec<Line<'a>>> {
    let mut out = Vec::new();
    if let Some(title) = c.title.as_deref() {
        let (name, place) = title.split_once(" - ").unwrap_or((title, ""));
        let place_x = 1050. - font.text_width(place) as f32;
        let name_w = font.text_width(name) as f32;
        let size = if 24. + 2. * name_w + 4. <= place_x {
            2.
        } else {
            1.
        };
        if 24. + size * name_w + 4. > place_x {
            return None;
        }
        out.push(Line {
            text: name,
            x: 24.,
            y: 4.,
            size,
            color: if c.theme.is_some() {
                crate::render::campaign_ui::CREAM
            } else {
                INK
            },
        });
        if !place.is_empty() {
            out.push(Line {
                text: place,
                x: place_x,
                y: 15.,
                size: 1.,
                color: c
                    .theme
                    .map(|_| crate::render::campaign_ui::PLACE)
                    .or(c.widescreen_accent)
                    .unwrap_or(INK),
            })
        }
    }
    let mut y = 63;
    for objective in c.briefing.as_deref().unwrap_or("").lines() {
        let mut body = objective.trim();
        if let Some((i, sep)) = body.char_indices().find(|(_, c)| matches!(c, ':' | '：')) {
            let (label, rest) = body.split_at(i + sep.len_utf8());
            if font.text_width(label) > 236 || y + 17 > 540 {
                return None;
            }
            out.push(Line {
                text: label,
                x: 20.,
                y: y as f32,
                size: 1.,
                color: c
                    .theme
                    .map(|t| t.label)
                    .or(c.widescreen_accent)
                    .unwrap_or(INK),
            });
            body = rest.trim_start();
            y += 22;
        }
        while !body.is_empty() {
            if y + 17 > 540 {
                return None;
            }
            let mut cut = body.len();
            if font.text_width(body) > 236 {
                let mut fitting = 0;
                let mut space = None;
                for (i, ch) in body.char_indices() {
                    if ch == ' ' {
                        space = Some(i)
                    }
                    let end = i + ch.len_utf8();
                    if font.text_width(&body[..end]) > 236 {
                        break;
                    }
                    fitting = end;
                }
                cut = if body.is_ascii() {
                    space.unwrap_or(fitting)
                } else {
                    fitting
                };
                if cut == 0 {
                    return None;
                }
            }
            out.push(Line {
                text: &body[..cut],
                x: 20.,
                y: y as f32,
                size: 1.,
                color: if c.theme.is_some() {
                    crate::render::campaign_ui::CREAM
                } else {
                    INK
                },
            });
            body = body[cut..].trim_start();
            y += 19;
        }
        y += 12;
    }
    Some(out)
}

pub(super) fn plan(
    font: &BitFont,
    c: &CampaignLoadingPresentation,
    page: LoadingScreenEntry,
    meter: LoadingScreenEntry,
    aperture: [u32; 2],
    progress: &LoadingProgressState,
    [w, h]: [u32; 2],
    outline: bool,
) -> Option<NativeLoadingFramePlan> {
    // The two playable layouts were authored for 16:9. Preserve the normal
    // layout if a save, resize, or different display selects another shape.
    if h == 0 || (w as f32 / h as f32 - 16. / 9.).abs() > 0.035 {
        return None;
    }
    let copy = if outline { Vec::new() } else { lines(font, c)? };
    let sx = w as f32 / 1067.;
    let sy = h as f32 / 600.;
    let mut instances = Vec::with_capacity(3);
    let width = page.pixel_size[0];
    let height = page.pixel_size[1];
    let bar_top = height - meter.pixel_size[1];
    let mut body = page;
    body.uv_size[1] *= bar_top / height;
    push_entry_scaled(
        &mut instances,
        body,
        [0., 0.],
        [w as f32, bar_top * sy],
        BACKGROUND_DEPTH,
        [1.; 3],
    );
    let mut dark = page;
    dark.uv_origin[1] += body.uv_size[1];
    dark.uv_size[1] *= meter.pixel_size[1] / height;
    let cut = aperture[0] as f32
        + progress.fill_width_gamemd_ftol_positive_domain(aperture[1] - aperture[0]) as f32;
    // Adjacent slices of one housing. There is no second bar over the panel.
    for (mut art, start, end) in [(meter, 0., cut), (dark, cut, width)] {
        art.uv_origin[0] += art.uv_size[0] * start / width;
        art.uv_size[0] *= (end - start) / width;
        push_entry_scaled(
            &mut instances,
            art,
            [start * sx, bar_top * sy],
            [(end - start) * sx, meter.pixel_size[1] * sy],
            BACKGROUND_DEPTH,
            [1.; 3],
        );
    }
    let mut glyphs = Vec::new();
    for line in copy {
        for (offset, color, z) in [(line.size, [0, 0, 0], 0.52), (0., line.color, 0.50)] {
            glyphs.extend(font.build_text(
                line.text,
                (line.x + offset) * sx,
                (line.y + offset) * sy,
                line.size * sy,
                z,
                color.map(|v| v as f32 / 255.),
                [0., 0.],
            ));
        }
    }
    let text = ShellTextDraw {
        instances: glyphs,
        scissor: ScissorRect { x: 0, y: 0, w, h },
    };
    Some(NativeLoadingFramePlan {
        outline,
        ready_prompt: false,
        instances,
        text_draws: vec![NativeLoadingTextDraw {
            backing: Vec::new(),
            text,
        }],
    })
}
