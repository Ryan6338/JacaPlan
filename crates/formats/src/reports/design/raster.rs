use super::{BoxRect, FillPath, Mark, PageGeometry, ReportData, ReportPaint, Rgb, TextRotation};
use ab_glyph::{Font, FontRef, ScaleFont, point};
use anyhow::{Result, ensure};
use jacaplan_core::{
    Plan, Schedule,
    report::{Report, validate},
};

const SCALE: f32 = 2.0;

pub struct ReportImage {
    pub size: [usize; 2],
    pub rgba: Vec<u8>,
}

pub fn report_page_image(
    plan: &Plan,
    schedule: &Schedule,
    report: &Report,
    page: usize,
) -> Result<ReportImage> {
    validate(std::iter::once(report))?;
    ensure!(
        page < report.pages.len(),
        "This report page no longer exists."
    );
    let geometry = PageGeometry::new(report.setup);
    let size = [
        (geometry.width * SCALE) as usize,
        (geometry.height * SCALE) as usize,
    ];
    let mut image = ReportImage {
        size,
        rgba: vec![255; size[0] * size[1] * 4],
    };
    let mut fonts = [const { None }; 4];
    let mut pictures = Pictures::default();
    for mark in ReportData::new(plan, schedule).page(report, page).0 {
        match mark {
            Mark::Fill(rect, color) => image.rect(rect, color),
            Mark::Line {
                from,
                to,
                width,
                color,
            } => image.line(from, to, width, color),
            Mark::Polygon {
                points,
                fill,
                stroke,
                width,
            } => {
                image.polygon(&points, fill, stroke, width);
            }
            Mark::Slice { rim, color } => {
                for pair in rim.windows(2) {
                    let [outer, inner] = pair[0];
                    let [next_outer, next_inner] = pair[1];
                    image.polygon(
                        &[outer, next_outer, next_inner, inner],
                        Some(color),
                        color,
                        0.0,
                    );
                }
            }
            Mark::Painted { path, paint } => match paint {
                ReportPaint::Gradient(gradient) => {
                    image.paint(&path, |point| {
                        Some(gradient.gradient.color(gradient.fraction(point)))
                    });
                }
                ReportPaint::Picture {
                    rect,
                    source,
                    picture,
                } => {
                    let pixels = pictures.decode(&picture)?;
                    image.paint(&path, |point| picture_sample(pixels, rect, source, point));
                }
            },
            Mark::Picture {
                rect,
                source,
                picture,
            } => {
                image.picture(rect, source, pictures.decode(&picture)?);
            }
            Mark::Text {
                x,
                top,
                size,
                width,
                color,
                face,
                rotation,
                text,
            } => {
                let slot = &mut fonts[face as usize];
                if slot.is_none() {
                    *slot = Some(FontRef::try_from_slice(face.bytes())?);
                }
                if let Some(font) = slot {
                    image.text(font, (x, top, width, size), color, rotation, &text);
                }
            }
        }
    }
    Ok(image)
}

#[derive(Default)]
struct Pictures(std::collections::HashMap<usize, image::RgbImage>);

impl Pictures {
    fn decode(
        &mut self,
        picture: &jacaplan_core::report::ReportPicture,
    ) -> Result<&image::RgbImage> {
        use std::collections::hash_map::Entry;
        Ok(match self.0.entry(picture.jpeg.as_ptr() as usize) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(super::report_picture_pixels(picture)?),
        })
    }
}

fn picture_sample(
    image: &image::RgbImage,
    rect: BoxRect,
    source: BoxRect,
    [x, y]: [f32; 2],
) -> Option<Rgb> {
    let u = (x - rect.x) / rect.width;
    let v = (y - rect.y) / rect.height;
    if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
        return None;
    }
    let sample = |t: f32, start: f32, span: f32, pixels: u32| {
        ((start + t * span) * pixels as f32 - 0.5).clamp(0.0, (pixels - 1) as f32)
    };
    let x = sample(u, source.x, source.width, image.width());
    let y = sample(v, source.y, source.height, image.height());
    image::imageops::interpolate_bilinear(image, x, y).map(|pixel| pixel.0)
}

impl ReportImage {
    fn picture(&mut self, rect: BoxRect, source: BoxRect, picture: &image::RgbImage) {
        let x = (rect.x * SCALE).round().max(0.0) as usize;
        let y = (rect.y * SCALE).round().max(0.0) as usize;
        let width = ((rect.width * SCALE).round() as usize).min(self.size[0].saturating_sub(x));
        let height = ((rect.height * SCALE).round() as usize).min(self.size[1].saturating_sub(y));
        if width == 0 || height == 0 {
            return;
        }
        let pixels = |start: f32, span: f32, length: u32| {
            let lower = (start * length as f32).round() as u32;
            let upper = ((start + span) * length as f32).round() as u32;
            let lower = lower.min(length - 1);
            (lower, upper.clamp(lower + 1, length) - lower)
        };
        let (left, source_width) = pixels(source.x, source.width, picture.width());
        let (top, source_height) = pixels(source.y, source.height, picture.height());
        let cropped = image::imageops::crop_imm(picture, left, top, source_width, source_height);
        let image = image::imageops::resize(
            &*cropped,
            width as u32,
            height as u32,
            image::imageops::FilterType::Triangle,
        );
        for (dx, dy, pixel) in image.enumerate_pixels() {
            let offset = ((y + dy as usize) * self.size[0] + x + dx as usize) * 4;
            self.rgba[offset..offset + 3].copy_from_slice(&pixel.0);
        }
    }

    fn paint(&mut self, path: &FillPath, mut sample: impl FnMut([f32; 2]) -> Option<Rgb>) {
        let contour = path.contour();
        let bounds = path.bounds();
        let top = (bounds.y * SCALE).floor().max(0.0) as usize;
        let bottom = (((bounds.y + bounds.height) * SCALE).ceil() as usize).min(self.size[1]);
        let mut crossings = Vec::new();
        for row in top..bottom {
            let y = (row as f32 + 0.5) / SCALE;
            crossings.clear();
            for (&[x1, y1], &[x2, y2]) in contour.iter().zip(contour.iter().cycle().skip(1)) {
                if y >= y1.min(y2) && y < y1.max(y2) {
                    crossings.push(x1 + (x2 - x1) * (y - y1) / (y2 - y1));
                }
            }
            crossings.sort_unstable_by(f32::total_cmp);
            for &[left, right] in crossings.as_chunks::<2>().0 {
                let left = (left * SCALE).round().max(0.0) as usize;
                let right = ((right * SCALE).round() as usize).min(self.size[0]);
                for column in left..right {
                    let x = (column as f32 + 0.5) / SCALE;
                    if let Some(color) = sample([x, y]) {
                        let offset = (row * self.size[0] + column) * 4;
                        self.rgba[offset..offset + 3].copy_from_slice(&color);
                    }
                }
            }
        }
    }

    fn polygon(&mut self, points: &[[f32; 2]], fill: Option<Rgb>, stroke: Rgb, width: f32) {
        let edges = points
            .iter()
            .copied()
            .zip(points.iter().copied().cycle().skip(1));
        if let Some(fill) = fill {
            let first = points
                .iter()
                .map(|point| (point[1] * SCALE).floor() as i32)
                .min()
                .unwrap_or(0);
            let last = points
                .iter()
                .map(|point| (point[1] * SCALE).ceil() as i32)
                .max()
                .unwrap_or(0);
            for row in first..last {
                let y = (row as f32 + 0.5) / SCALE;
                let mut left = f32::INFINITY;
                let mut right = f32::NEG_INFINITY;
                for ([x1, y1], [x2, y2]) in edges.clone() {
                    if y >= y1.min(y2) && y < y1.max(y2) {
                        let pixel = x1 + (x2 - x1) * ((y - y1) / (y2 - y1));
                        left = left.min(pixel);
                        right = right.max(pixel);
                    }
                }
                if left < right {
                    self.rect(
                        BoxRect {
                            x: left,
                            y: row as f32 / SCALE,
                            width: right - left,
                            height: 1.0 / SCALE,
                        },
                        fill,
                    );
                }
            }
        }
        if width > 0.0 {
            for (from, to) in edges {
                self.line(from, to, width, stroke);
            }
        }
    }

    fn rect(&mut self, rect: BoxRect, color: Rgb) {
        let left = (rect.x * SCALE).round().max(0.0) as usize;
        let top = (rect.y * SCALE).round().max(0.0) as usize;
        let right = (((rect.x + rect.width) * SCALE).round() as usize).min(self.size[0]);
        let bottom = (((rect.y + rect.height) * SCALE).round() as usize).min(self.size[1]);
        if left >= right || top >= bottom {
            return;
        }
        let pixel = [color[0], color[1], color[2], 255];
        let stride = self.size[0] * 4;
        for y in top..bottom {
            let start = y * stride + left * 4;
            let end = y * stride + right * 4;
            for target in self.rgba[start..end].as_chunks_mut::<4>().0 {
                *target = pixel;
            }
        }
    }

    fn line(&mut self, from: [f32; 2], to: [f32; 2], width: f32, color: Rgb) {
        let [dx, dy] = [to[0] - from[0], to[1] - from[1]];
        let steps = (dx.abs().max(dy.abs()) * SCALE).ceil().max(1.0) as u32;
        for step in 0..=steps {
            let fraction = step as f32 / steps as f32;
            self.rect(
                BoxRect {
                    x: from[0] + dx * fraction - width * 0.5,
                    y: from[1] + dy * fraction - width * 0.5,
                    width,
                    height: width,
                },
                color,
            );
        }
    }

    fn text(
        &mut self,
        font: &FontRef<'_>,
        (x, top, width, size): (f32, f32, f32, f32),
        color: Rgb,
        rotation: TextRotation,
        text: &str,
    ) {
        let scale = size * SCALE * font.height_unscaled() / font.units_per_em().unwrap_or(1000.0);
        let font = font.as_scaled(scale);
        let limit = width * SCALE;
        let chars: Vec<_> = text
            .chars()
            .map(|ch| if ch.is_control() { ' ' } else { ch })
            .map(|ch| {
                let id = font.glyph_id(ch);
                if id.0 == 0 { font.glyph_id('?') } else { id }
            })
            .collect();
        let ellipsis = font.glyph_id('…');
        let clipped = chars.iter().map(|&id| font.h_advance(id)).sum::<f32>() > limit;
        let reserve = if clipped {
            font.h_advance(ellipsis)
        } else {
            0.0
        };
        let mut offset = 0.0;
        let origin = [(x * SCALE).round() as i32, (top * SCALE).round() as i32];
        let (x, top) = if rotation == TextRotation::None {
            (x, top)
        } else {
            (0.0, 0.0)
        };
        let line = (top + size) * SCALE;
        let to_draw = if clipped {
            let mut used = 0.0;
            chars
                .into_iter()
                .take_while(|&glyph| {
                    used += font.h_advance(glyph);
                    used + reserve <= limit
                })
                .chain((reserve <= limit).then_some(ellipsis))
                .collect()
        } else {
            chars
        };
        for id in to_draw {
            if let Some(glyph) = font
                .outline_glyph(id.with_scale_and_position(scale, point(x * SCALE + offset, line)))
            {
                let bounds = glyph.px_bounds();
                let left = bounds.min.x as i32;
                let top = bounds.min.y as i32;
                glyph.draw(|dx, dy, coverage| {
                    let (local_x, local_y) = (left + dx as i32, top + dy as i32);
                    let (x, y) = match rotation {
                        TextRotation::None => (local_x, local_y),
                        TextRotation::Counterclockwise => {
                            (origin[0] + local_y, origin[1] - local_x)
                        }
                        TextRotation::Clockwise => (origin[0] - local_y, origin[1] + local_x),
                    };
                    if x >= 0
                        && y >= 0
                        && (x as usize) < self.size[0]
                        && (y as usize) < self.size[1]
                    {
                        let offset = (y as usize * self.size[0] + x as usize) * 4;
                        for (channel, foreground) in
                            self.rgba[offset..offset + 3].iter_mut().zip(color)
                        {
                            *channel = (f32::from(*channel) * (1.0 - coverage)
                                + f32::from(foreground) * coverage)
                                .round() as u8;
                        }
                    }
                });
            }
            offset += font.h_advance(id);
        }
    }
}
