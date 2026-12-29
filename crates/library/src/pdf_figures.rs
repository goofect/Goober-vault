//! Finds the figures on the pages of a PDF, and draws them as PNG pictures. Text extraction
//! never sees a drawing, so the pages are read a second time with a renderer.

use std::panic::{AssertUnwindSafe, catch_unwind};

use hayro::hayro_interpret::font::GlyphRun;
use hayro::hayro_interpret::hayro_syntax::Pdf;
use hayro::hayro_interpret::util::TransformExt;
use hayro::hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, ImageDrawProps, InterpreterCache,
    InterpreterSettings, SoftMask, interpret_page,
};
use hayro::kurbo::{Affine, BezPath, PathEl, Point, Rect, Shape};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};

/// A part of a page, in the page's own units: `y` counts up from the bottom.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Area {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
    /// Only a figure if the page captions it as one: ruled lines and boxes alone are as
    /// often a table.
    pub weak: bool,
}

/// Shapes closer than this belong to one figure.
const JOIN: f64 = 14.0;
/// Figures this close are one.
const JOIN_PARTS: f64 = 40.0;
/// A figure is drawn with at least this many curves or slanted lines, over at least this
/// much room, or holds pictures covering at least this much.
const MIN_STROKES: usize = 6;
/// A plot of one curve holds few, but is larger.
const FEW_STROKES: usize = 2;
const FEW_WIDTH: f64 = 60.0;
const FEW_HEIGHT: f64 = 40.0;
/// A drawing of lines and boxes alone, for a caption to vouch for, has at least this many.
const MIN_WEAK_SHAPES: usize = 4;
/// A strip of boxes and arrows under a caption is low.
const MIN_WEAK_HEIGHT: f64 = 10.0;
const MIN_WIDTH: f64 = 40.0;
const MIN_HEIGHT: f64 = 30.0;
const MIN_PICTURE_AREA: f64 = 1600.0;
/// A drawn shape larger than this share of the page is not part of a figure.
const MAX_SHAPE_SHARE: f64 = 0.5;
/// Pictures are drawn at this many pixels to the point.
const SCALE: f32 = 2.0;
/// A page that would take more pixels than this is not drawn.
const MAX_PIXELS: f64 = 150_000_000.0;
/// Pictures are read back from the work in one piece, up to this size.
const MAX_PNG_BYTES: usize = 32 * 1024 * 1024 - 1;

pub(crate) struct Figures {
    pdf: Pdf,
}

/// Where the shapes of a page are, split by what drew them.
#[derive(Default)]
struct Shapes {
    items: Vec<Item>,
}

struct Item {
    rect: Rect,
    strokes: usize,
    picture: f64,
    /// Plain boxes drawn in it: the bars of a chart, or the cells of a table.
    boxes: Vec<Rect>,
    /// How many shapes were joined into it.
    count: usize,
}

/// Bars that stand on one line, or start from one, and are not all the same length: a bar
/// chart. The cells of a table are as long as each other.
fn bars(boxes: &[Rect]) -> bool {
    let near = |a: f64, b: f64| (a - b).abs() < 1.0;
    let varied = |lengths: Vec<f64>| {
        let mut lengths = lengths;
        lengths.sort_by(f64::total_cmp);
        lengths.dedup_by(|a, b| (*a - *b).abs() < 3.0);
        lengths.len() >= 3
    };
    boxes.iter().any(|base| {
        let up: Vec<f64> = boxes
            .iter()
            .filter(|b| near(b.y1, base.y1))
            .map(Rect::height)
            .collect();
        let across: Vec<f64> = boxes
            .iter()
            .filter(|b| near(b.x0, base.x0))
            .map(Rect::width)
            .collect();
        (up.len() >= 4 && varied(up)) || (across.len() >= 4 && varied(across))
    })
}

impl<'a> Device<'a> for Shapes {
    fn draw_path(&mut self, path: &BezPath, props: DrawProps<'a>, _: &DrawMode) {
        let at = props.transform;
        let mut strokes = 0;
        let mut lines = 0;
        let mut last = None;
        for element in path.elements() {
            match *element {
                PathEl::MoveTo(p) => last = Some(at * p),
                PathEl::LineTo(p) => {
                    lines += 1;
                    let to = at * p;
                    if let Some(from) = last
                        && (from.x - to.x).abs() > 1.5
                        && (from.y - to.y).abs() > 1.5
                    {
                        strokes += 1;
                    }
                    last = Some(to);
                }
                PathEl::QuadTo(..) | PathEl::CurveTo(..) => strokes += 1,
                PathEl::ClosePath => {}
            }
        }
        let rect = (at * path.clone()).bounding_box();
        if rect.width().max(rect.height()) < 2.0 {
            return;
        }
        let is_box =
            strokes == 0 && (3..=5).contains(&lines) && rect.width() >= 3.0 && rect.height() >= 3.0;
        self.items.push(Item {
            rect,
            strokes,
            picture: 0.0,
            boxes: if is_box { vec![rect] } else { Vec::new() },
            count: 1,
        });
    }

    fn draw_image(
        &mut self,
        image: hayro::hayro_interpret::Image<'a, '_>,
        props: ImageDrawProps<'a>,
    ) {
        // The transform maps the picture's own pixels, not a unit square.
        let pixels = Rect::new(
            0.0,
            0.0,
            f64::from(image.width()),
            f64::from(image.height()),
        );
        let rect = (props.transform * pixels.to_path(0.1)).bounding_box();
        self.items.push(Item {
            rect,
            strokes: 0,
            picture: rect.area(),
            boxes: Vec::new(),
            count: 1,
        });
    }

    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(
        &mut self,
        _: f32,
        _: Option<SoftMask<'a>>,
        _: BlendMode,
        _: bool,
        _: bool,
    ) {
    }
    fn draw_glyph_run(&mut self, _: &GlyphRun<'_, 'a>, _: DrawProps<'a>, _: &DrawMode) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

fn distance(a: &Rect, b: &Rect) -> f64 {
    let dx = (a.x0.max(b.x0) - a.x1.min(b.x1)).max(0.0);
    let dy = (a.y0.max(b.y0) - a.y1.min(b.y1)).max(0.0);
    dx.hypot(dy)
}

/// The shapes that lie near each other, as one area each, and the figures among them. A
/// shape that covers most of the page is a background or a frame, not part of a figure.
fn figures_in(items: Vec<Item>, page: f64) -> Vec<(Rect, bool)> {
    let mut groups: Vec<Item> = items
        .into_iter()
        .filter(|item| item.picture > 0.0 || item.rect.area() <= page * MAX_SHAPE_SHARE)
        .collect();
    // Joined by sweeping: each pass merges everything that touches the first of a group.
    let mut at = 0;
    while at < groups.len() {
        let mut joined = false;
        let mut other = at + 1;
        while other < groups.len() {
            if distance(&groups[at].rect, &groups[other].rect) < JOIN {
                let item = groups.swap_remove(other);
                let group = &mut groups[at];
                group.rect = group.rect.union(item.rect);
                group.strokes += item.strokes;
                group.picture += item.picture;
                group.boxes.extend(item.boxes);
                group.count += item.count;
                joined = true;
            } else {
                other += 1;
            }
        }
        if !joined {
            at += 1;
        }
    }
    let (strong, rest): (Vec<Item>, Vec<Item>) = groups.into_iter().partition(|g| {
        g.picture >= MIN_PICTURE_AREA
            || ((g.strokes >= MIN_STROKES || bars(&g.boxes))
                && g.rect.width() >= MIN_WIDTH
                && g.rect.height() >= MIN_HEIGHT)
            || (g.strokes >= FEW_STROKES
                && g.rect.width() >= FEW_WIDTH
                && g.rect.height() >= FEW_HEIGHT)
    });
    let mut figures: Vec<Rect> = strong.into_iter().map(|g| g.rect).collect();
    let weak: Vec<Rect> = rest
        .into_iter()
        .filter(|g| {
            g.count >= MIN_WEAK_SHAPES
                && g.rect.width() >= MIN_WIDTH
                && g.rect.height() >= MIN_WEAK_HEIGHT
        })
        .map(|g| g.rect)
        .collect();
    // The parts of one figure, such as the columns of a diagram, are further apart than the
    // shapes in a part.
    let mut at = 0;
    while at < figures.len() {
        let mut joined = false;
        let mut other = at + 1;
        while other < figures.len() {
            if distance(&figures[at], &figures[other]) < JOIN_PARTS {
                let rect = figures.swap_remove(other);
                figures[at] = figures[at].union(rect);
                joined = true;
            } else {
                other += 1;
            }
        }
        if !joined {
            at += 1;
        }
    }
    let mut all: Vec<(Rect, bool)> = figures.into_iter().map(|r| (r, false)).collect();
    let apart: Vec<Rect> = weak
        .into_iter()
        .filter(|w| all.iter().all(|(f, _)| distance(f, w) > 0.0))
        .collect();
    all.extend(apart.into_iter().map(|r| (r, true)));
    all
}

/// The smallest area of the page's own units that holds `rect` of the drawn page, or the
/// reverse, as `map` says.
fn mapped(map: Affine, rect: Rect) -> Area {
    let corners = [
        map * Point::new(rect.x0, rect.y0),
        map * Point::new(rect.x1, rect.y0),
        map * Point::new(rect.x0, rect.y1),
        map * Point::new(rect.x1, rect.y1),
    ];
    let low = |f: fn(&Point) -> f64| corners.iter().map(f).fold(f64::MAX, f64::min);
    let high = |f: fn(&Point) -> f64| corners.iter().map(f).fold(f64::MIN, f64::max);
    Area {
        x0: low(|p| p.x),
        y0: low(|p| p.y),
        x1: high(|p| p.x),
        y1: high(|p| p.y),
        weak: false,
    }
}

impl Figures {
    pub(crate) fn open(bytes: Vec<u8>) -> Option<Self> {
        let pdf = catch_unwind(AssertUnwindSafe(|| Pdf::new(bytes)))
            .ok()?
            .ok()?;
        Some(Self { pdf })
    }

    /// The figures of every page, in the page's own units. Turned pages have none.
    pub(crate) fn find(&self) -> Vec<Vec<Area>> {
        self.pdf
            .pages()
            .iter()
            .map(|page| {
                catch_unwind(AssertUnwindSafe(|| {
                    let (width, height) = page.render_dimensions();
                    let transform = page.initial_transform(true).to_kurbo();
                    let back = transform.inverse();
                    if !back.is_finite() {
                        return None;
                    }
                    let mut context = Context::new(
                        transform,
                        Rect::new(0.0, 0.0, f64::from(width), f64::from(height)),
                        &InterpreterCache::default(),
                        page.xref(),
                        InterpreterSettings::default(),
                    );
                    let mut shapes = Shapes::default();
                    interpret_page(page, &mut context, &mut shapes);
                    Some(
                        figures_in(shapes.items, f64::from(width) * f64::from(height))
                            .into_iter()
                            .map(|(rect, weak)| Area {
                                weak,
                                ..mapped(back, rect)
                            })
                            .collect(),
                    )
                }))
                .ok()
                .flatten()
                .unwrap_or_default()
            })
            .collect()
    }

    /// Each area of the page (counted from 0) drawn as a PNG, or `None` where it could not
    /// be drawn.
    pub(crate) fn draw(&self, page: usize, areas: &[Area]) -> Vec<Option<Vec<u8>>> {
        let drawn = catch_unwind(AssertUnwindSafe(|| self.draw_page(page, areas)));
        drawn.unwrap_or_else(|_| vec![None; areas.len()])
    }

    fn draw_page(&self, page: usize, areas: &[Area]) -> Vec<Option<Vec<u8>>> {
        let none = || vec![None; areas.len()];
        let Some(page) = self.pdf.pages().get(page) else {
            return none();
        };
        let (width, height) = page.render_dimensions();
        let transform = page.initial_transform(true).to_kurbo();
        let mut scale = SCALE;
        let pixels = f64::from(width) * f64::from(height);
        while f64::from(scale).powi(2) * pixels > MAX_PIXELS {
            scale /= 2.0;
            if scale < 0.25 {
                return none();
            }
        }
        let pixmap = render(
            page,
            &RenderCache::new(),
            &InterpreterSettings::default(),
            &RenderSettings::default(),
            &PixmapSettings {
                x_scale: scale,
                y_scale: scale,
                bg_color: WHITE,
            },
        );
        let (full_width, full_height) = (pixmap.width() as usize, pixmap.height() as usize);
        let data = pixmap.data_as_u8_slice();
        let scale = f64::from(scale);
        areas
            .iter()
            .map(|area| {
                // A little room around it, as the drawing's lines have width.
                let margin = 3.0;
                let room = Rect::new(
                    area.x0 - margin,
                    area.y0 - margin,
                    area.x1 + margin,
                    area.y1 + margin,
                );
                let drawn = mapped(transform, room);
                let to_x = |x: f64| (x * scale).clamp(0.0, full_width as f64);
                let to_y = |y: f64| (y * scale).clamp(0.0, full_height as f64);
                let (x0, x1) = (
                    to_x(drawn.x0).floor() as usize,
                    to_x(drawn.x1).ceil() as usize,
                );
                let (y0, y1) = (
                    to_y(drawn.y0).floor() as usize,
                    to_y(drawn.y1).ceil() as usize,
                );
                if x1 <= x0 || y1 <= y0 {
                    return None;
                }
                let mut rgb = Vec::with_capacity((x1 - x0) * (y1 - y0) * 3);
                for y in y0..y1 {
                    let row = &data[(y * full_width + x0) * 4..(y * full_width + x1) * 4];
                    rgb.extend(
                        row.as_chunks::<4>()
                            .0
                            .iter()
                            .flat_map(|p| [p[0], p[1], p[2]]),
                    );
                }
                encode((x1 - x0) as u32, (y1 - y0) as u32, &rgb)
            })
            .collect()
    }
}

fn encode(width: u32, height: u32, rgb: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Balanced);
    encoder.write_header().ok()?.write_image_data(rgb).ok()?;
    (out.len() <= MAX_PNG_BYTES).then_some(out)
}
