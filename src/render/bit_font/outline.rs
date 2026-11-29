//! Optional SC OpenType faces. The regular UI atlas and final-size campaign
//! text share face selection, grayscale coverage and metrics.
use super::*;
use anyhow::{Context, Result};
use std::{path::Path, sync::Arc};
use swash::{
    CacheKey, FontDataRef, FontRef, StringId,
    scale::{Render, ScaleContext, Source},
    shape::ShapeContext,
};

struct Face {
    bytes: Arc<[u8]>,
    offset: u32,
    key: CacheKey,
    weight: f32,
}
impl Face {
    fn select(bytes: Arc<[u8]>, weight: u16) -> Result<Self> {
        let data = FontDataRef::new(&bytes).context("invalid OpenType file")?;
        let (index, font) = data
            .fonts()
            .enumerate()
            .filter(|(_, f)| {
                f.localized_strings().any(|s| {
                    matches!(s.id(), StringId::Family | StringId::TypographicFamily)
                        && matches!(s.to_string().as_str(), "Noto Sans CJK SC" | "Noto Sans SC")
                })
            })
            .min_by_key(|(_, f)| f.attributes().weight().0.abs_diff(weight))
            .context("no Noto Sans CJK SC face in font file")?;
        let offset = font.offset;
        let key = font.key;
        log::info!(
            "Experimental SC face index {index}, weight {weight}, collection faces {}",
            data.len()
        );
        Ok(Self {
            bytes,
            offset,
            key,
            weight: weight as f32,
        })
    }
    fn font(&self) -> FontRef<'_> {
        FontRef {
            data: &self.bytes,
            offset: self.offset,
            key: self.key,
        }
    }
}

pub(crate) struct UiFaces {
    regular: Face,
    bold: Face,
    fallback: HashMap<char, FntGlyph>,
    rows: u32,
}
impl UiFaces {
    pub(super) fn open(path: &Path, bold: Option<&Path>, fnt: &FntFile) -> Result<Self> {
        let bytes: Arc<[u8]> = std::fs::read(path)
            .with_context(|| path.display().to_string())?
            .into();
        let regular = Face::select(bytes.clone(), 400)?;
        let bold_bytes = match bold.filter(|p| *p != path) {
            Some(p) => std::fs::read(p)
                .with_context(|| p.display().to_string())?
                .into(),
            None => bytes,
        };
        let bold = Face::select(bold_bytes, 700)?;
        let cm = regular.font().charmap();
        let fallback = (32..u16::MAX)
            .filter_map(|cp| {
                let ch = char::from_u32(cp as u32)?;
                if cm.map(ch) != 0 {
                    return None;
                }
                fnt.glyph(cp).filter(|g| g.width > 0).map(|g| {
                    (
                        ch,
                        FntGlyph {
                            slot: g.slot,
                            width: g.width,
                            rgba: g.rgba.clone(),
                        },
                    )
                })
            })
            .collect();
        Ok(Self {
            regular,
            bold,
            fallback,
            rows: fnt.bitmap_rows.max(1),
        })
    }
    pub(super) fn regular_bytes(&self) -> Arc<[u8]> { self.regular.bytes.clone() }
}

fn stamp(
    buf: &mut [u8],
    width: u32,
    height: u32,
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    coverage: impl Fn(usize) -> u8,
) {
    for row in 0..h {
        for col in 0..w {
            let (dx, dy) = (x + col as i32, y + row as i32);
            if dx < 0 || dy < 0 || dx >= width as i32 || dy >= height as i32 {
                continue;
            }
            let i = ((dy as u32 * width + dx as u32) * 4) as usize;
            let a = coverage((row * w + col) as usize).max(buf[i + 3]);
            buf[i..i + 4].copy_from_slice(&[255, 255, 255, a]);
        }
    }
}
pub(crate) struct Typesetter<'a> {
    faces: &'a UiFaces,
    shape: ShapeContext,
    scale: ScaleContext,
}
impl<'a> Typesetter<'a> {
    pub(crate) fn new(faces: &'a UiFaces) -> Self {
        Self {
            faces,
            shape: ShapeContext::new(),
            scale: ScaleContext::new(),
        }
    }
    fn run(&mut self, text: &str, px: f32, bold: bool) -> (f32, Vec<(u16, f32, f32, char)>) {
        let face = if bold {
            &self.faces.bold
        } else {
            &self.faces.regular
        };
        let mut shaper = self
            .shape
            .builder(face.font())
            .size(px)
            .variations([("wght", face.weight)])
            .build();
        shaper.add_str(text);
        let mut pen = 0.;
        let mut glyphs = Vec::new();
        shaper.shape_with(|cluster| {
            let ch = text
                .get(cluster.source.start as usize..)
                .and_then(|s| s.chars().next())
                .unwrap_or(' ');
            for g in cluster.glyphs {
                glyphs.push((g.id, pen + g.x, g.y, ch));
                pen += if g.id == 0
                    && let Some(orig) = self.faces.fallback.get(&ch)
                {
                    orig.width as f32 * px / (self.faces.rows as f32 * 0.78)
                } else {
                    g.advance
                };
            }
        });
        (pen, glyphs)
    }
    pub(crate) fn width(&mut self, text: &str, px: f32, bold: bool) -> f32 {
        self.run(text, px, bold).0
    }
    pub(crate) fn raster(
        &mut self,
        text: &str,
        px: f32,
        line_height: u32,
        bold: bool,
    ) -> (u32, Vec<u8>) {
        let (width, glyphs) = self.run(text, px, bold);
        let width = width.ceil() as u32 + 2;
        let mut rgba = vec![0; (width * line_height * 4) as usize];
        let face = if bold {
            &self.faces.bold
        } else {
            &self.faces.regular
        };
        let font = face.font();
        let coords: Vec<_> = font
            .variations()
            .normalized_coords([("wght", face.weight)])
            .collect();
        let metrics = font.metrics(&coords).scale(px);
        let baseline =
            (line_height as f32 - metrics.ascent - metrics.descent) * 0.5 + metrics.ascent;
        let mut scaler = self
            .scale
            .builder(font)
            .size(px)
            .normalized_coords(&coords)
            .hint(true)
            .build();
        let render = Render::new(&[Source::Outline]);
        for (id, x, y, ch) in glyphs {
            if id == 0
                && let Some(g) = self.faces.fallback.get(&ch)
            {
                let w = (g.width as f32 * line_height as f32 / self.faces.rows as f32)
                    .round()
                    .max(1.) as u32;
                stamp(
                    &mut rgba,
                    width,
                    line_height,
                    x.round() as i32,
                    0,
                    w,
                    line_height,
                    |i| {
                        let row = (i as u32 / w) * self.faces.rows / line_height;
                        let col = (i as u32 % w) * g.width / w;
                        g.rgba[((row * g.width + col) * 4 + 3) as usize]
                    },
                );
            } else if let Some(im) = render.render(&mut scaler, id) {
                stamp(
                    &mut rgba,
                    width,
                    line_height,
                    x.round() as i32 + im.placement.left,
                    (baseline - y).round() as i32 - im.placement.top,
                    im.placement.width,
                    im.placement.height,
                    |i| im.data[i],
                );
            }
        }
        (width, rgba)
    }
}
