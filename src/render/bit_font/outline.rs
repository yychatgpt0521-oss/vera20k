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
    pub(super) fn ui_collections(&self) -> (Arc<[u8]>, Option<Arc<[u8]>>) {
        let extra =
            (!Arc::ptr_eq(&self.regular.bytes, &self.bold.bytes)).then(|| self.bold.bytes.clone());
        (self.regular.bytes.clone(), extra)
    }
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
pub(crate) struct RasterLine {
    pub width: u32,
    pub height: u32,
    pub origin: [i32; 2],
    pub rgba: Vec<u8>,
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
    ) -> RasterLine {
        let (advance, glyphs) = self.run(text, px, bold);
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
        let mut images = Vec::new();
        let (mut left, mut top, mut right, mut bottom) =
            (0, 0, advance.ceil() as i32 + 2, line_height as i32);
        for (id, pen_x, pen_y, ch) in glyphs {
            let fallback = (id == 0).then(|| self.faces.fallback.get(&ch)).flatten();
            let (x, y, width, height, alpha) = if let Some(g) = fallback {
                let width = (g.width as f32 * line_height as f32 / self.faces.rows as f32)
                    .round()
                    .max(1.) as u32;
                let alpha = (0..line_height * width)
                    .map(|i| {
                        let row = (i / width) * self.faces.rows / line_height;
                        let col = (i % width) * g.width / width;
                        g.rgba[((row * g.width + col) * 4 + 3) as usize]
                    })
                    .collect();
                (pen_x.round() as i32, 0, width, line_height, alpha)
            } else if let Some(image) = Render::new(&[Source::Outline])
                .offset(swash::zeno::Vector::new(pen_x - pen_x.floor(), 0.0))
                .render(&mut scaler, id)
            {
                let p = image.placement;
                (
                    pen_x.floor() as i32 + p.left,
                    (baseline - pen_y).round() as i32 - p.top,
                    p.width,
                    p.height,
                    image.data,
                )
            } else {
                continue;
            };
            left = left.min(x);
            top = top.min(y);
            right = right.max(x + width as i32);
            bottom = bottom.max(y + height as i32);
            images.push((x, y, width, height, alpha));
        }
        // The layout row's height is its advance, not the ink's clip. Noto's
        // ascenders and descenders can extend outside that row at 2K/4K.
        let width = (right - left) as u32;
        let height = (bottom - top) as u32;
        let mut rgba = vec![0; (width * height * 4) as usize];
        for (x, y, w, h, alpha) in images {
            stamp(&mut rgba, width, height, x - left, y - top, w, h, |i| {
                alpha[i]
            });
        }
        RasterLine {
            width,
            height,
            origin: [left, top],
            rgba,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loading_ink_extends_beyond_a_fixed_row_without_clipping() {
        let bytes: Arc<[u8]> = include_bytes!("../fonts/NotoSansCJKsc-Regular.otf")
            .as_slice()
            .into();
        let faces = UiFaces {
            regular: Face::select(bytes.clone(), 400).unwrap(),
            bold: Face::select(bytes, 700).unwrap(),
            fallback: HashMap::new(),
            rows: 16,
        };
        let mut font = Typesetter::new(&faces);
        let caps = font.raster("HY", 48., 61, false);
        let descenders = font.raster("gy", 48., 61, false);
        assert_eq!(caps.height, 61);
        assert!(descenders.height > 61);
        let bottom = &descenders.rgba[61 * descenders.width as usize * 4..];
        assert!(bottom.chunks_exact(4).any(|pixel| pixel[3] > 32));
    }
}
