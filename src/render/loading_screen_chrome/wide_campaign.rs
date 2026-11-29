//! Optional 16:9 test artwork derived from the mission's decoded stock pieces.
use super::{
    CAMPAIGN_BACKGROUND_LABEL, CAMPAIGN_BAR_BACKGROUND_LABEL, CAMPAIGN_PROGRESS_LABEL, ChromePiece,
};

pub(super) const PAGE: &str = "__wide_campaign_page";
pub(super) const METER: &str = "__wide_campaign_meter";
use crate::render::campaign_ui::Theme;
const W: usize = 1067;
fn rgba([r, g, b]: [u8; 3]) -> [u8; 4] {
    [r, g, b, 255]
}

fn pixel(piece: &ChromePiece, x: usize, y: usize) -> [u8; 4] {
    let i = (y * piece.width as usize + x) * 4;
    piece.rgba[i..i + 4].try_into().expect("one RGBA pixel")
}

fn opaque(p: [u8; 4]) -> [u8; 4] {
    if p[3] == 0 { [0, 0, 0, 255] } else { p }
}

// Keep both cable ends and caps. Insert eleven complete 23-pixel cells at
// the same seam in the housing and fill. Right-hand ribs end on source x735.
fn housing_column(x: usize) -> usize {
    match x {
        0..66 => x,
        66..159 => 66 + (x - 66) % 72,
        159..404 => x - 7,
        404..657 => 374 + (x - 404) % 23,
        657..908 => x - 260,
        908..1003 => 656 + (x - 908 + 65) % 80,
        _ => x - 267,
    }
}

fn panel_grid(x: usize, y: usize, grid: Option<[u8; 3]>) -> [u8; 4] {
    let vertical = [14, 177, 339, 502, 664, 827, 989]
        .iter()
        .any(|&line| x == line || x == line + 1);
    let horizontal = [109, 239, 373, 503]
        .iter()
        .any(|&line| y == line || y == line + 1);
    let base = if let Some(g) = grid {
        let gain = if vertical || horizontal { 1. } else { 0.16 };
        g.map(|v| v as f32 * gain)
    } else if vertical || horizontal {
        [84., 14., 10.]
    } else {
        [9., 3., 3.]
    };
    let gain = 0.45 + 0.55 * (x as f32 / 277.).min(1.);
    let [r, g, b] = base.map(|v| (v * gain) as u8);
    [r, g, b, 255]
}

fn page_pixel(
    x: usize,
    y: usize,
    body: &ChromePiece,
    theme: Theme,
    grid: Option<[u8; 3]>,
) -> [u8; 4] {
    if y < 45 {
        if y == 44 {
            return rgba(theme.accent);
        }
        if y == 43 {
            return rgba(theme.dark);
        }
        let edge = 12 - ((y.saturating_sub(27) * 10 + 7) / 15);
        if x == edge {
            return rgba(theme.edge);
        }
        if x < edge {
            return rgba(theme.tab);
        }
        return [16, 14, 15, 255];
    }
    if (276..=1061).contains(&x) && (46..=553).contains(&y) {
        if x == 276 || x == 1061 || y == 46 || y == 553 {
            return rgba(theme.line);
        }
        return opaque(pixel(body, x - 268, y - 38));
    }
    let mut p = panel_grid(x, y, grid);
    if (47..=552).contains(&y) {
        let end = 268 - 57usize.saturating_sub(y) - y.saturating_sub(542);
        if (8..=end).contains(&x) {
            if (9..=256).contains(&x) && (48..=50).contains(&y) {
                return rgba(theme.accent);
            }
            if x == 8 || x == end || y == 47 || y == 552 {
                return rgba(theme.line);
            }
            let (panel, alpha) = if grid.is_some() {
                ([18u16, 17, 18], 228)
            } else {
                ([20, 18, 19], 225)
            };
            for (channel, tint) in p[..3].iter_mut().zip(panel) {
                *channel = ((u16::from(*channel) * (255 - alpha) + tint * alpha + 127) / 255) as u8;
            }
        }
    }
    p
}

pub(super) fn prepare(
    pieces: &[ChromePiece],
    theme: Option<Theme>,
) -> Option<([ChromePiece; 2], [u32; 2])> {
    let get = |name: &str, w, h| {
        pieces
            .iter()
            .find(|p| p.label == name && p.width == w && p.height == h)
    };
    let body = get(CAMPAIGN_BACKGROUND_LABEL, 800, 520)?;
    let housing = get(CAMPAIGN_BAR_BACKGROUND_LABEL, 800, 40)?;
    let fill = get(CAMPAIGN_PROGRESS_LABEL, 456, 25)?;
    let grid = theme.map(|_| {
        // Long grid segments have repeated colors; crossings hidden by the map
        // inset or the photograph must not dominate the sample.
        let mut colors = std::collections::BTreeMap::new();
        for y in [71, 201, 335, 465] {
            for x in 8..792 {
                let [r, g, b, a] = pixel(body, x, y);
                if a > 0 && r.max(g).max(b) > 16 && r.max(g).max(b) < 120 {
                    *colors.entry([r, g, b]).or_insert(0u32) += 1;
                }
            }
        }
        colors
            .into_iter()
            .max_by_key(|(_, count)| *count)
            .map_or([52, 0, 0], |(rgb, _)| rgb)
    });
    let theme = theme.unwrap_or_else(|| Theme::for_side(1));
    let mut page = Vec::with_capacity(W * 600 * 4);
    let mut lit = Vec::with_capacity(W * 40 * 4);
    let mut aperture = [W, 0];
    for y in 0..560 {
        for x in 0..W {
            page.extend_from_slice(&page_pixel(x, y, body, theme, grid));
        }
    }
    for y in 0..40 {
        let edges = (13..=35).contains(&y).then(|| {
            // Reflection crosses the right-hand rim on these scanlines. The
            // straight sidewall continues through it with the same silhouette.
            let contour_y = if (17..=23).contains(&y) { 25 } else { y };
            [
                glass_edge(housing, contour_y, false),
                glass_edge(housing, contour_y, true),
            ]
        });
        for x in 0..W {
            // Both states sample the exact same housing column, including at the
            // repeated ribs. The aperture is authored once in stock sprite texels.
            let column = housing_column(x);
            let dark = opaque(pixel(housing, column, y));
            let coverage = edges.as_ref().map_or(0, |[left, right]| match column {
                172..=189 => left[column - 172],
                190..=610 => 255,
                611..=628 => right[628 - column],
                _ => 0,
            });
            let mut light = dark;
            if coverage > 0 {
                aperture[0] = aperture[0].min(x);
                aperture[1] = aperture[1].max(x + 1);
                // Only the straight section supplies lamp color. Neither the
                // painted bevel nor transparency of SPLDBR supplies a contour.
                let u = column.saturating_sub(172);
                let u = match u {
                    0..18 => u + 23,
                    438.. => u - 23,
                    _ => u,
                };
                let glow = pixel(fill, u, y - 12);
                for channel in 0..3 {
                    let a = u32::from(coverage);
                    light[channel] = ((u32::from(dark[channel]) * (255 - a)
                        + u32::from(glow[channel]) * a
                        + 127)
                        / 255) as u8;
                }
            }
            page.extend_from_slice(&dark);
            lit.extend_from_slice(&light);
        }
    }
    Some((
        [
            ChromePiece {
                label: PAGE.into(),
                width: W as u32,
                height: 600,
                rgba: page,
            },
            ChromePiece {
                label: METER.into(),
                width: W as u32,
                height: 40,
                rgba: lit,
            },
        ],
        [aperture[0] as u32, aperture[1] as u32],
    ))
}

// Sample from metal toward glass. The brightest rim texel belongs to the cap;
// the dark glass side of that transition is fully covered. Intermediate
// texels retain the fraction of metal present in the unlit artwork.
fn glass_edge(housing: &ChromePiece, y: usize, right: bool) -> [u8; 18] {
    let intensities: [u16; 18] = std::array::from_fn(|i| {
        let x = if right { 628 - i } else { 172 + i };
        let [r, g, b, _] = pixel(housing, x, y);
        u16::from(r) + u16::from(g) + u16::from(b)
    });
    let mut coverage = [0; 18];
    let (rim, &metal) = intensities
        .iter()
        .enumerate()
        .max_by_key(|&(_, value)| value)
        .unwrap();
    let glass = *intensities[rim..].iter().min().unwrap();
    if glass < metal {
        let range = u32::from(metal - glass);
        let mut covered = 0;
        for i in rim + 1..coverage.len() {
            let level = u32::from(metal - intensities[i]);
            covered = covered.max(((level * 255 + range / 2) / range) as u8);
            coverage[i] = covered;
        }
    }
    coverage
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn illuminated_corner_uses_glass_coverage_and_ignores_the_fill_images_cap() {
        let piece = |label: &str, width: u32, height: u32, rgba: [u8; 4]| ChromePiece {
            label: label.into(),
            width,
            height,
            rgba: rgba.repeat((width * height) as usize),
        };
        let steel = [120, 120, 120, 255];
        let glow = [240, 90, 0, 255];
        let mut housing = piece(CAMPAIGN_BAR_BACKGROUND_LABEL, 800, 40, steel);
        for (y, rim) in [(13, 175), (35, 179)] {
            for x in rim + 1..=625 {
                let level = if x == rim + 1 { 60 } else { 0 };
                let i = (y * 800 + x) * 4;
                housing.rgba[i..i + 3].fill(level);
            }
        }
        let mut lamp = piece(CAMPAIGN_PROGRESS_LABEL, 456, 25, glow);
        for row in lamp.rgba.chunks_exact_mut(456 * 4) {
            row[..16 * 4].fill(0);
        }
        let ([_, lit], _) = prepare(
            &[
                piece(CAMPAIGN_BACKGROUND_LABEL, 800, 520, steel),
                housing,
                lamp,
            ],
            None,
        )
        .unwrap();
        for (y, rim) in [(13, 175), (35, 179)] {
            let x = rim + 7; // Wide housing maps the left cap back seven columns.
            assert_eq!(pixel(&lit, x, y), steel);
            assert_eq!(pixel(&lit, x + 1, y), [150, 75, 30, 255]);
            assert_eq!(pixel(&lit, x + 2, y), glow);
        }
    }
}
