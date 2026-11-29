//! Opt-in campaign presentation colors and a resolution-specific atlas of shaped text lines.
use crate::render::{
    batch::{BatchRenderer, BatchTexture, SpriteInstance},
    bit_font::{Typesetter, UiFaces},
    chrome_atlas::{ChromePiece, pack_chrome_atlas},
    gpu::GpuContext,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Theme {
    pub label: [u8; 3],
    pub accent: [u8; 3],
    pub dark: [u8; 3],
    pub tab: [u8; 3],
    pub edge: [u8; 3],
    pub line: [u8; 3],
}
impl Theme {
    pub fn for_side(side: i32) -> Self {
        let [label, accent, dark, tab, edge, line] = match side {
            0 => [
                [150, 206, 255],
                [46, 122, 222],
                [16, 46, 100],
                [26, 76, 156],
                [96, 166, 244],
                [44, 66, 104],
            ],
            2 => [
                [218, 178, 255],
                [152, 66, 216],
                [60, 22, 94],
                [98, 38, 142],
                [188, 116, 242],
                [80, 48, 104],
            ],
            3 => [
                [132, 240, 216],
                [26, 178, 162],
                [8, 74, 68],
                [14, 114, 106],
                [84, 222, 204],
                [38, 86, 82],
            ],
            _ => [
                [255, 170, 148],
                [178, 24, 20],
                [96, 12, 10],
                [128, 16, 14],
                [190, 40, 34],
                [92, 40, 36],
            ],
        };
        Self {
            label,
            accent,
            dark,
            tab,
            edge,
            line,
        }
    }
}
pub const UNKNOWN_LABEL: [u8; 3] = [255, 255, 0];
pub const MENU_INK: [f32; 3] = [239.0 / 255.0, 235.0 / 255.0, 239.0 / 255.0];

/// Optional per-country styles use internal names, case-insensitively.
const COUNTRY_LABELS: &[(&str, [u8; 3])] = &[];

pub(crate) fn faction_label(
    rules: &crate::rules::ruleset::RuleSet,
    country: Option<&str>,
    scenario_side: Option<i32>,
) -> [u8; 3] {
    resolve_label(country, scenario_side, |country| {
        rules.country_side_index_raw(country)
    })
}

fn resolve_label(
    country: Option<&str>,
    scenario_side: Option<i32>,
    country_side: impl FnOnce(&str) -> Option<i32>,
) -> [u8; 3] {
    let side = match country {
        Some(country) => {
            if ["Civilian", "Mutant", "Neutral", "Special", "GDI", "Nod"]
                .iter()
                .any(|name| country.eq_ignore_ascii_case(name))
            {
                return UNKNOWN_LABEL;
            }
            if let Some((_, label)) = COUNTRY_LABELS
                .iter()
                .find(|(name, _)| country.eq_ignore_ascii_case(name))
            {
                return *label;
            }
            country_side(country).or(scenario_side)
        }
        None => scenario_side,
    };
    side.filter(|side| (0..=3).contains(side))
        .map_or(UNKNOWN_LABEL, |side| Theme::for_side(side).label)
}

pub const CREAM: [u8; 3] = [240, 233, 216];
pub const PLACE: [u8; 3] = [206, 200, 188];
pub(crate) struct CampaignText {
    pub texture: BatchTexture,
    pub instances: Vec<SpriteInstance>,
    pub ready_prompt: Vec<SpriteInstance>,
}

pub(crate) fn wrap<'a>(
    text: &'a str,
    max: f32,
    mut measure: impl FnMut(&str) -> f32,
) -> Vec<&'a str> {
    let ascii = text.is_ascii();
    let mut text = text.trim();
    let mut out = Vec::new();
    while !text.is_empty() {
        let mut cut = 0;
        for (i, ch) in text.char_indices() {
            let end = i + ch.len_utf8();
            if ascii && end < text.len() && !text.as_bytes()[end].is_ascii_whitespace() {
                continue;
            }
            if measure(&text[..end]) > max && cut > 0 {
                if !ascii && "。，、；：？！）」』》〉】．,.;:?!)".contains(ch) {
                    cut = end;
                    continue;
                }
                break;
            }
            cut = end;
        }
        out.push(text[..cut].trim_end());
        text = text[cut..].trim_start();
    }
    out
}

impl CampaignText {
    pub(crate) fn build(
        gpu: &GpuContext,
        batch: &BatchRenderer,
        faces: &UiFaces,
        title: &str,
        brief: &str,
        label: [u8; 3],
        themed: bool,
        [w, h]: [u32; 2],
    ) -> Option<Self> {
        if h == 0 || (w as f32 / h as f32 - 16. / 9.).abs() > 0.035 {
            return None;
        }
        let s = h as f32 / 600.;
        let sx = w as f32 / 1067.;
        let body_px = (17. * 0.78 * s).round().max(1.);
        let mut font = Typesetter::new(faces);
        let mut lines = Vec::new();
        let (name, place) = title.split_once(" - ").unwrap_or((title, ""));
        let place_x = w as f32 - 16. * sx - font.width(place, body_px, false);
        let mut title_scale = 2.;
        let mut title_px = (17. * 0.78 * s * title_scale).round().max(1.);
        if font.width(name, title_px, true) + 28. * sx > place_x {
            title_scale = 1.;
            title_px = body_px;
            if font.width(name, title_px, true) + 28. * sx > place_x {
                return None;
            }
        }
        let ink = if themed { CREAM } else { [238, 230, 212] };
        if !name.is_empty() {
            lines.push((
                name,
                24. * sx,
                (43. - 17. * title_scale) * s / 2. + s,
                title_scale,
                title_px,
                true,
                ink,
            ));
        }
        if !place.is_empty() {
            lines.push((
                place,
                place_x,
                15. * s,
                1.,
                body_px,
                false,
                if themed { PLACE } else { label },
            ));
        }
        let mut y = 63.;
        for obj in brief.lines().map(str::trim).filter(|s| !s.is_empty()) {
            let body =
                if let Some((i, ch)) = obj.char_indices().find(|(_, c)| matches!(c, ':' | '：')) {
                    let (key, body) = obj.split_at(i + ch.len_utf8());
                    if y + 17. > 550. || font.width(key, body_px, false) > 246. * sx {
                        return None;
                    }
                    lines.push((key, 20. * sx, y * s, 1., body_px, false, label));
                    y += 22.;
                    body
                } else {
                    obj
                };
            for line in wrap(body, 236. * sx, |t| font.width(t, body_px, false)) {
                if y + 17. > 550. {
                    return None;
                }
                lines.push((line, 20. * sx, y * s, 1., body_px, false, ink));
                y += 19.;
            }
            y += 12.;
        }
        let prompt = "Press any key to start";
        let prompt_width = font.width(prompt, body_px, true);
        lines.push((
            prompt,
            (w as f32 - prompt_width) / 2.,
            535. * s,
            1.,
            body_px,
            true,
            CREAM,
        ));
        let mut pieces = Vec::new();
        let mut draws = Vec::new();
        for (line, x, y, k, px, bold, color) in lines {
            let height = (17. * s * k).round().max(1.) as u32;
            if font.width(line, px, bold) > gpu.device.limits().max_texture_dimension_2d as f32 - 2.
            {
                return None;
            }
            let line = font.raster(line, px, height, bold);
            if line.width > gpu.device.limits().max_texture_dimension_2d {
                return None;
            }
            pieces.push(ChromePiece {
                label: pieces.len().to_string(),
                width: line.width,
                height: line.height,
                rgba: line.rgba,
            });
            draws.push((
                [
                    x.round() + line.origin[0] as f32,
                    y.round() + line.origin[1] as f32,
                ],
                (s * k * 0.55).round().max(1.),
                color,
            ));
        }
        let (texture, entries) = pack_chrome_atlas(gpu, batch, "Campaign outline text", &pieces)?;
        let mut instances = Vec::new();
        for ((xy, offset, color), g) in draws.into_iter().zip(entries) {
            for (off, tint, alpha, depth) in [
                (offset, [0.; 3], 0.85, 0.52),
                (0., color.map(|v| v as f32 / 255.), 1., 0.50),
            ] {
                instances.push(SpriteInstance {
                    position: [xy[0] + off, xy[1] + off],
                    size: g.pixel_size,
                    uv_origin: g.uv_origin,
                    uv_size: g.uv_size,
                    tint,
                    alpha,
                    depth,
                    ..Default::default()
                });
            }
        }
        log::info!(
            "Campaign outline text rasterized for {w}x{h}: regular {body_px}px, title {title_px}px"
        );
        let ready_prompt = instances.split_off(instances.len() - 2);
        Some(Self {
            texture,
            instances,
            ready_prompt,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Theme, UNKNOWN_LABEL, resolve_label, wrap};

    #[test]
    fn player_country_wins_and_non_player_countries_stay_yellow() {
        let find = |name: &str| name.eq_ignore_ascii_case("Headquaters").then_some(2);
        assert_eq!(
            resolve_label(Some("HEADQUATERS"), Some(1), find),
            Theme::for_side(2).label
        );
        assert_eq!(resolve_label(None, Some(3), find), Theme::for_side(3).label);
        assert_eq!(
            resolve_label(Some("Missing"), Some(0), find),
            Theme::for_side(0).label
        );
        assert_eq!(
            resolve_label(Some("Gdi"), Some(0), |_| Some(0)),
            UNKNOWN_LABEL
        );
        assert_eq!(
            resolve_label(Some("Civilian"), Some(1), find),
            UNKNOWN_LABEL
        );
        assert_eq!(resolve_label(None, None, find), UNKNOWN_LABEL);
    }

    #[test]
    fn briefing_wrap_preserves_ascii_words_and_hangs_closing_punctuation() {
        let measure = |s: &str| s.chars().count() as f32;
        assert_eq!(wrap("Longword to go", 5., measure), ["Longword", "to go"]);
        assert_eq!(
            wrap("攻佔基地，返回。", 4., measure),
            ["攻佔基地，", "返回。"]
        );
    }
}
