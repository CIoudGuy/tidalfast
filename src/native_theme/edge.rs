//! The line round a region, on all of its sides or some.

use std::f32::consts::{FRAC_PI_2, PI};

use egui::{CornerRadius, Pos2, Rect, Shape, Stroke, StrokeKind, vec2};

use super::resolve::{ALL_SIDES, ResolvedBorder};

/// What a theme says about the line round a region.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RegionEdge {
    /// Nothing: a hairline the app has there itself stays.
    Unsaid,
    /// There is none.
    Bare,
    Line(ResolvedBorder),
}

impl RegionEdge {
    /// The line where the app draws it itself, `own` being the app's.
    pub fn stroke(self, own: Stroke) -> Stroke {
        match self {
            Self::Unsaid => own,
            Self::Bare => Stroke::NONE,
            Self::Line(b) => Stroke::new(b.width, b.color),
        }
    }

    /// Whether the app's own hairline would only lie over what [`Self::paint`]
    /// draws.
    pub fn is_said(self) -> bool {
        self != Self::Unsaid
    }

    pub fn paint(self, painter: &egui::Painter, rect: Rect, corners: CornerRadius) {
        if let Self::Line(border) = self {
            painter.add(edge_shape(rect, corners, border));
        }
    }

    pub fn faded(self, opacity: f32) -> Self {
        match self {
            Self::Line(b) => Self::Line(ResolvedBorder {
                color: b.color.gamma_multiply(opacity),
                ..b
            }),
            edge => edge,
        }
    }
}

/// A line round a box on the sides that have one. Between two of them it
/// follows the corner; towards a side without one it runs out along it, as
/// a browser draws such a border.
pub fn edge_shape(rect: Rect, corners: CornerRadius, border: ResolvedBorder) -> Shape {
    let stroke = Stroke::new(border.width, border.color);
    if border.sides == ALL_SIDES {
        return Shape::rect_stroke(rect, corners, stroke, StrokeKind::Inside);
    }
    let middle = rect.shrink(border.width * 0.5);
    let has = |side: usize| border.sides & (1 << (side % 4)) != 0;
    let mut shapes = Vec::new();
    for first in (0..4).filter(|&side| has(side) && !has(side + 3)) {
        let start = arc(middle, corners, first);
        let mut line = vec![start[start.len() - 1]];
        let mut last = first;
        let end = loop {
            last += 1;
            let corner = arc(middle, corners, last);
            if !has(last) {
                break corner;
            }
            line.extend(corner);
        };
        line.push(end[0]);
        shapes.push(match line[..] {
            [a, b] => Shape::line_segment([a, b], stroke),
            _ => Shape::line(line, stroke),
        });
        let back: Vec<Pos2> = start.into_iter().rev().collect();
        for corner in [back, end] {
            let parts = corner.len() as f32 - 1.0;
            shapes.extend(corner.windows(2).enumerate().map(|(i, ends)| {
                let width = border.width * (1.0 - (i as f32 + 0.5) / parts);
                Shape::line_segment([ends[0], ends[1]], Stroke::new(width, border.color))
            }));
        }
    }
    Shape::Vec(shapes)
}

/// The points of a corner, clockwise. Corner 0 is the top left one, where
/// the top side begins.
fn arc(r: Rect, corners: CornerRadius, corner: usize) -> Vec<Pos2> {
    let (at, inwards, radius) = [
        (r.left_top(), vec2(1.0, 1.0), corners.nw),
        (r.right_top(), vec2(-1.0, 1.0), corners.ne),
        (r.right_bottom(), vec2(-1.0, -1.0), corners.se),
        (r.left_bottom(), vec2(1.0, -1.0), corners.sw),
    ][corner % 4];
    let radius = f32::from(radius).min(r.width().min(r.height()) * 0.5);
    if radius < 1.0 {
        return vec![at];
    }
    let center = at + inwards * radius;
    let steps = (radius * 0.75).ceil().clamp(4.0, 32.0);
    let begin = PI + FRAC_PI_2 * (corner % 4) as f32;
    (0..=steps as usize)
        .map(|i| {
            let angle = begin + FRAC_PI_2 * i as f32 / steps;
            center + vec2(angle.cos(), angle.sin()) * radius
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Color32, pos2};

    /// The line's pieces round a box from 0 to 100, 200: both ends and how
    /// wide each is.
    fn pieces(sides: u8, corners: CornerRadius) -> Vec<([Pos2; 2], f32)> {
        let border = ResolvedBorder {
            width: 2.0,
            color: Color32::RED,
            sides,
        };
        let rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 200.0));
        let Shape::Vec(shapes) = edge_shape(rect, corners, border) else {
            panic!("a line all round");
        };
        let pairs = |points: &[Pos2], width: f32| {
            let pairs = points.windows(2).map(|p| ([p[0], p[1]], width));
            pairs.collect::<Vec<_>>()
        };
        shapes
            .iter()
            .flat_map(|s| match s {
                Shape::LineSegment { points, stroke } => pairs(points, stroke.width),
                Shape::Path(p) => pairs(&p.points, p.stroke.width),
                other => panic!("{other:?}"),
            })
            .collect()
    }

    /// A sidebar's border on all but its left side, with round corners on
    /// the right: it stays inside them.
    #[test]
    fn a_line_on_three_sides_follows_the_round_corners() {
        let corners = CornerRadius {
            ne: 20,
            se: 20,
            ..CornerRadius::ZERO
        };
        let got = pieces(7, corners);
        for ([a, b], width) in &got {
            assert_eq!(*width, 2.0, "it runs out nowhere");
            for p in [a, b] {
                let (x, y) = (p.x - 80.0, (p.y - 100.0).abs() - 80.0);
                let out = if x > 0.0 && y > 0.0 {
                    vec2(x, y).length() - 20.0
                } else {
                    p.x - 100.0
                };
                assert!(out <= 0.1, "{p:?} is outside the corner");
            }
        }
        let first = got[0].0[0];
        let last = got[got.len() - 1].0[1];
        assert_eq!((first, last), (pos2(1.0, 1.0), pos2(1.0, 199.0)));
    }

    #[test]
    fn a_line_on_one_side_runs_out_along_its_corners() {
        let got = pieces(2, CornerRadius::same(20));
        let ([a, b], width) = got[0];
        assert_eq!((a.x, b.x, width), (99.0, 99.0, 2.0));
        assert!(a.y >= 20.0 && b.y <= 180.0, "{a:?} {b:?}");
        let ends = got[1..].iter().filter(|(_, w)| *w < 0.1);
        let tops: Vec<f32> = ends.map(|([_, end], _)| end.y).collect();
        assert_eq!(tops, [1.0, 199.0]);
        assert_eq!(pieces(2, CornerRadius::ZERO).len(), 1);
        assert_eq!(pieces(5, CornerRadius::ZERO).len(), 2, "above and below");
    }
}
