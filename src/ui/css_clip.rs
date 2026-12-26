//! CSS `clip-path` basic-shape parser and mesh/shape clipper supporting
//! `inset(... [round <radius>])`, `circle()`, `ellipse()`, and convex/concave
//! `polygon()`.

use egui::{CornerRadius, Pos2, Rect, Vec2};

use super::{
    clip_mesh, clip_mesh_rounded, clip_mesh_with_aa, css, outward_feather_offsets, rounded_outline,
    strip_important,
};

/// Parsed CSS `clip-path` basic shape resolved into screen coordinates.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum ClipShape {
    /// Axis-aligned rectangle (`inset(...)` with zero corner radius).
    Rect(Rect),
    /// Rounded rectangle (`inset(... round <radius>)`).
    RoundedRect { rect: Rect, radii: CornerRadius },
    /// `circle(<radius> at <cx> <cy>)`.
    Circle { center: Pos2, radius: f32 },
    /// `ellipse(<rx> <ry> at <cx> <cy>)`.
    Ellipse { center: Pos2, rx: f32, ry: f32 },
    /// `polygon(...)` normalized to clockwise screen-space winding.
    Polygon(Vec<Pos2>),
}

impl ClipShape {
    /// Conservative axis-aligned bounding rectangle of the clip shape.
    pub(super) fn bounding_rect(&self) -> Rect {
        match self {
            Self::Rect(r) | Self::RoundedRect { rect: r, .. } => *r,
            Self::Circle { center, radius } => {
                if *radius <= 0.0 {
                    Rect::NOTHING
                } else {
                    Rect::from_center_size(*center, Vec2::splat(*radius * 2.0))
                }
            }
            Self::Ellipse { center, rx, ry } => {
                if *rx <= 0.0 || *ry <= 0.0 {
                    Rect::NOTHING
                } else {
                    Rect::from_center_size(*center, Vec2::new(*rx * 2.0, *ry * 2.0))
                }
            }
            Self::Polygon(pts) => {
                let mut r = Rect::NOTHING;
                for &p in pts {
                    r.extend_with(p);
                }
                r
            }
        }
    }

    /// Point-in-shape test used to cull shapes that cannot be tessellated into meshes.
    pub(super) fn contains(&self, p: Pos2) -> bool {
        match self {
            Self::Rect(r) => r.contains(p),
            Self::RoundedRect { rect, radii } => super::point_in_rounded_rect(p, *rect, *radii),
            Self::Circle { center, radius } => {
                *radius > 0.0 && p.distance_sq(*center) <= (*radius + 0.5) * (*radius + 0.5)
            }
            Self::Ellipse { center, rx, ry } => {
                if *rx <= 0.0 || *ry <= 0.0 {
                    return false;
                }
                let dx = (p.x - center.x) / (*rx + 0.5);
                let dy = (p.y - center.y) / (*ry + 0.5);
                dx * dx + dy * dy <= 1.0
            }
            Self::Polygon(pts) => point_in_polygon(p, pts),
        }
    }
}

/// Parses CSS `clip-path`: `inset(...)`, `circle(...)`, `ellipse(...)`, or `polygon(...)`.
pub(super) fn parse_clip_path(
    raw: &str,
    host: Rect,
    em: f32,
    viewport: [f32; 2],
) -> Option<ClipShape> {
    let clean = strip_important(raw);
    if clean.is_empty()
        || clean.eq_ignore_ascii_case("none")
        || clean.eq_ignore_ascii_case("initial")
        || clean.eq_ignore_ascii_case("unset")
    {
        return None;
    }
    if let Some((rect, corners)) = css::parse_clip_path_inset(clean, host, em, viewport) {
        return Some(match corners {
            Some(radii) if radii != CornerRadius::ZERO => ClipShape::RoundedRect { rect, radii },
            _ => ClipShape::Rect(rect),
        });
    }
    if let Some(args) = css::func_ci(clean, "circle") {
        return parse_circle(args.trim(), host, em, viewport);
    }
    if let Some(args) = css::func_ci(clean, "ellipse") {
        return parse_ellipse(args.trim(), host, em, viewport);
    }
    if let Some(args) = css::func_ci(clean, "polygon") {
        return parse_polygon(args.trim(), host, em, viewport);
    }
    None
}

fn split_at_keyword(args: &str) -> (&str, Option<&str>) {
    let tokens: Vec<&str> = css::words_iter(args).collect();
    let Some(pos) = tokens.iter().position(|t| t.eq_ignore_ascii_case("at")) else {
        return (args.trim(), None);
    };
    // Rebuild slices by locating the `at` token boundary in `args`.
    let mut byte_idx = 0usize;
    let mut seen = 0usize;
    let mut in_word = false;
    let mut depth = 0usize;
    for (i, ch) in args.char_indices() {
        match ch {
            '(' => {
                if !in_word {
                    in_word = true;
                }
                depth += 1;
            }
            ')' => depth = depth.saturating_sub(1),
            c if c.is_ascii_whitespace() && depth == 0 => {
                if in_word {
                    seen += 1;
                    in_word = false;
                }
            }
            _ => {
                if !in_word {
                    if seen == pos {
                        byte_idx = i;
                        break;
                    }
                    in_word = true;
                }
            }
        }
    }
    let before = args[..byte_idx].trim();
    let after = args[byte_idx..]
        .trim_start()
        .get(2..)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    (before, after)
}

fn parse_shape_position(pos_str: Option<&str>, host: Rect, em: f32, viewport: [f32; 2]) -> Pos2 {
    let Some(raw) = pos_str.map(str::trim).filter(|s| !s.is_empty()) else {
        return host.center();
    };
    let offset = super::super::plugin_slots::resolve_bg_position(
        Some(raw),
        host.size(),
        Vec2::ZERO,
        em,
        viewport,
    );
    host.min + offset
}

fn parse_circle(args: &str, host: Rect, em: f32, viewport: [f32; 2]) -> Option<ClipShape> {
    let (rad_part, pos_part) = split_at_keyword(args);
    let center = parse_shape_position(pos_part, host, em, viewport);
    let dx_near = (center.x - host.left())
        .abs()
        .min((host.right() - center.x).abs());
    let dy_near = (center.y - host.top())
        .abs()
        .min((host.bottom() - center.y).abs());
    let dx_far = (center.x - host.left())
        .abs()
        .max((host.right() - center.x).abs());
    let dy_far = (center.y - host.top())
        .abs()
        .max((host.bottom() - center.y).abs());
    let diag_ref = ((host.width().powi(2) + host.height().powi(2)) * 0.5).sqrt();
    let radius = if rad_part.is_empty() || rad_part.eq_ignore_ascii_case("closest-side") {
        dx_near.min(dy_near)
    } else if rad_part.eq_ignore_ascii_case("farthest-side") {
        dx_far.max(dy_far)
    } else {
        css::length(rad_part, em, diag_ref, viewport)?
    };
    radius.is_finite().then_some(ClipShape::Circle {
        center,
        radius: radius.max(0.0),
    })
}

fn parse_ellipse(args: &str, host: Rect, em: f32, viewport: [f32; 2]) -> Option<ClipShape> {
    let (rad_part, pos_part) = split_at_keyword(args);
    let center = parse_shape_position(pos_part, host, em, viewport);
    let dx_near = (center.x - host.left())
        .abs()
        .min((host.right() - center.x).abs());
    let dy_near = (center.y - host.top())
        .abs()
        .min((host.bottom() - center.y).abs());
    let dx_far = (center.x - host.left())
        .abs()
        .max((host.right() - center.x).abs());
    let dy_far = (center.y - host.top())
        .abs()
        .max((host.bottom() - center.y).abs());
    let toks: Vec<&str> = css::words_iter(rad_part).collect();
    let resolve_axis = |tok: &str, near: f32, far: f32, span: f32| -> Option<f32> {
        if tok.eq_ignore_ascii_case("closest-side") {
            Some(near)
        } else if tok.eq_ignore_ascii_case("farthest-side") {
            Some(far)
        } else {
            css::length(tok, em, span, viewport).filter(|v| v.is_finite())
        }
    };
    let (rx, ry) = match toks.as_slice() {
        [] => (dx_near, dy_near),
        [rx_tok, ry_tok] => (
            resolve_axis(rx_tok, dx_near, dx_far, host.width())?,
            resolve_axis(ry_tok, dy_near, dy_far, host.height())?,
        ),
        _ => return None,
    };
    Some(ClipShape::Ellipse {
        center,
        rx: rx.max(0.0),
        ry: ry.max(0.0),
    })
}

fn parse_polygon(args: &str, host: Rect, em: f32, viewport: [f32; 2]) -> Option<ClipShape> {
    let parts = css::split_top(args, ',');
    let mut start = 0usize;
    if let Some(first) = parts.first() {
        let f = first.trim();
        if f.eq_ignore_ascii_case("nonzero") || f.eq_ignore_ascii_case("evenodd") {
            start = 1;
        }
    }
    let mut pts = Vec::with_capacity(parts.len().saturating_sub(start));
    for part in &parts[start..] {
        let toks: Vec<&str> = css::words_iter(part.trim()).collect();
        let [tx, ty] = toks.as_slice() else {
            return None;
        };
        let x = css::length(tx, em, host.width(), viewport)?;
        let y = css::length(ty, em, host.height(), viewport)?;
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        pts.push(Pos2::new(host.left() + x, host.top() + y));
    }
    // Remove consecutive duplicate vertices.
    pts.dedup_by(|a, b| a.distance_sq(*b) < 1e-4);
    if pts.len() >= 2 && pts.first().unwrap().distance_sq(*pts.last().unwrap()) < 1e-4 {
        pts.pop();
    }
    if pts.len() < 3 {
        return None;
    }
    // Normalize winding to clockwise in screen space (+x right, +y down).
    if signed_area_2x(&pts) < 0.0 {
        pts.reverse();
    }
    Some(ClipShape::Polygon(pts))
}

/// Twice the signed area in screen space (+x right, +y down): positive for clockwise.
fn signed_area_2x(pts: &[Pos2]) -> f32 {
    let n = pts.len();
    let mut sum = 0.0f32;
    for i in 0..n {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        sum += a.x * b.y - b.x * a.y;
    }
    sum
}

fn is_convex_cw(pts: &[Pos2]) -> bool {
    let n = pts.len();
    if n < 3 {
        return false;
    }
    for i in 0..n {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        let c = pts[(i + 2) % n];
        let cross = (b.x - a.x) * (c.y - b.y) - (b.y - a.y) * (c.x - b.x);
        if cross < -1e-3 {
            return false;
        }
    }
    true
}

fn point_in_triangle_cw(p: Pos2, a: Pos2, b: Pos2, c: Pos2) -> bool {
    let side = |u: Pos2, v: Pos2| (v.x - u.x) * (p.y - u.y) - (v.y - u.y) * (p.x - u.x);
    side(a, b) >= -1e-4 && side(b, c) >= -1e-4 && side(c, a) >= -1e-4
}

fn point_in_polygon(p: Pos2, pts: &[Pos2]) -> bool {
    let mut inside = false;
    let n = pts.len();
    for i in 0..n {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        if ((a.y > p.y) != (b.y > p.y)) && (p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x) {
            inside = !inside;
        }
    }
    inside
}

/// Ear-clipping triangulation of a simple clockwise screen-space polygon.
fn triangulate_cw(pts: &[Pos2]) -> Vec<[Pos2; 3]> {
    let mut rem: Vec<Pos2> = pts.to_vec();
    let mut tris = Vec::with_capacity(pts.len().saturating_sub(2));
    let mut guard = rem.len() * rem.len() + 8;
    while rem.len() > 3 && guard > 0 {
        guard -= 1;
        let n = rem.len();
        let mut clipped = false;
        for i in 0..n {
            let prev = rem[(i + n - 1) % n];
            let cur = rem[i];
            let next = rem[(i + 1) % n];
            let cross = (cur.x - prev.x) * (next.y - cur.y) - (cur.y - prev.y) * (next.x - cur.x);
            if cross <= 1e-4 {
                continue;
            }
            let has_inside = (0..n).any(|j| {
                if j == i || j == (i + n - 1) % n || j == (i + 1) % n {
                    return false;
                }
                point_in_triangle_cw(rem[j], prev, cur, next)
            });
            if !has_inside {
                tris.push([prev, cur, next]);
                rem.remove(i);
                clipped = true;
                break;
            }
        }
        if !clipped {
            break;
        }
    }
    if rem.len() == 3 {
        tris.push([rem[0], rem[1], rem[2]]);
    }
    tris
}

fn ellipse_outline_cw(center: Pos2, rx: f32, ry: f32, segments: usize) -> Vec<Pos2> {
    let mut out = Vec::with_capacity(segments);
    for i in 0..segments {
        let a = i as f32 / segments as f32 * std::f32::consts::TAU;
        out.push(Pos2::new(center.x + a.cos() * rx, center.y + a.sin() * ry));
    }
    out
}

fn clip_mesh_by_shape(mesh: &egui::Mesh, clip: &ClipShape) -> egui::Mesh {
    match clip {
        ClipShape::Rect(r) => {
            let outline = [
                r.left_top(),
                r.right_top(),
                r.right_bottom(),
                r.left_bottom(),
            ];
            clip_mesh(mesh, &outline)
        }
        ClipShape::RoundedRect { rect, radii } => clip_mesh_rounded(mesh, *rect, *radii),
        ClipShape::Circle { center, radius } => {
            if *radius <= 0.5 {
                return egui::Mesh::with_texture(mesh.texture_id);
            }
            let inner = ellipse_outline_cw(
                *center,
                (*radius - 0.5).max(0.1),
                (*radius - 0.5).max(0.1),
                48,
            );
            let offsets = outward_feather_offsets(&inner, 1.0);
            clip_mesh_with_aa(mesh, &inner, &offsets)
        }
        ClipShape::Ellipse { center, rx, ry } => {
            if *rx <= 0.5 || *ry <= 0.5 {
                return egui::Mesh::with_texture(mesh.texture_id);
            }
            let inner = ellipse_outline_cw(*center, (*rx - 0.5).max(0.1), (*ry - 0.5).max(0.1), 48);
            let offsets = outward_feather_offsets(&inner, 1.0);
            clip_mesh_with_aa(mesh, &inner, &offsets)
        }
        ClipShape::Polygon(pts) => {
            if pts.len() < 3 {
                return egui::Mesh::with_texture(mesh.texture_id);
            }
            if is_convex_cw(pts) {
                let offsets = outward_feather_offsets(pts, 0.75);
                return clip_mesh_with_aa(mesh, pts, &offsets);
            }
            let tris = triangulate_cw(pts);
            let mut merged = egui::Mesh::with_texture(mesh.texture_id);
            for tri in tris {
                let part = clip_mesh(mesh, &tri);
                if part.vertices.is_empty() {
                    continue;
                }
                let base = merged.vertices.len() as u32;
                merged.vertices.extend_from_slice(&part.vertices);
                for idx in part.indices.as_chunks::<3>().0 {
                    let a = part.vertices[idx[0] as usize].pos;
                    let b = part.vertices[idx[1] as usize].pos;
                    let c = part.vertices[idx[2] as usize].pos;
                    let area2 = ((b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)).abs();
                    if area2 > 1e-3 {
                        merged.indices.push(base + idx[0]);
                        merged.indices.push(base + idx[1]);
                        merged.indices.push(base + idx[2]);
                    }
                }
            }
            merged
        }
    }
}

fn rect_shape_to_mesh(rs: &egui::epaint::RectShape) -> Option<egui::Mesh> {
    if rs.fill.a() == 0 || rs.brush.is_some() || !rs.rect.is_positive() {
        return None;
    }
    let mut mesh = egui::Mesh::default();
    if rs.corner_radius == CornerRadius::ZERO {
        mesh.add_colored_rect(rs.rect, rs.fill);
        return Some(mesh);
    }
    let outline = rounded_outline(rs.rect, rs.corner_radius);
    if outline.len() < 3 {
        return None;
    }
    let center = rs.rect.center();
    mesh.colored_vertex(center, rs.fill);
    for &p in &outline {
        mesh.colored_vertex(p, rs.fill);
    }
    let n = outline.len() as u32;
    for i in 0..n {
        mesh.add_triangle(0, 1 + i, 1 + ((i + 1) % n));
    }
    Some(mesh)
}

fn circle_shape_to_mesh(cs: &egui::epaint::CircleShape) -> Option<egui::Mesh> {
    if cs.fill.a() == 0 || cs.radius <= 0.0 {
        return None;
    }
    let outline = ellipse_outline_cw(cs.center, cs.radius, cs.radius, 36);
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(cs.center, cs.fill);
    for &p in &outline {
        mesh.colored_vertex(p, cs.fill);
    }
    let n = outline.len() as u32;
    for i in 0..n {
        mesh.add_triangle(0, 1 + i, 1 + ((i + 1) % n));
    }
    Some(mesh)
}

/// Applies `clip` to `shape` and `clip_rect` in-place.
pub(super) fn clip_shape_in_place(shape: &mut egui::Shape, clip_rect: &mut Rect, clip: &ClipShape) {
    let bounds = clip.bounding_rect();
    *clip_rect = clip_rect.intersect(bounds);
    if !clip_rect.is_positive() {
        *shape = egui::Shape::Noop;
        return;
    }
    if matches!(clip, ClipShape::Rect(_)) {
        return;
    }
    clip_shape_geometry(shape, clip);
}

fn clip_shape_geometry(shape: &mut egui::Shape, clip: &ClipShape) {
    match shape {
        egui::Shape::Noop | egui::Shape::Callback(_) => {}
        egui::Shape::Vec(all) => {
            for s in all {
                clip_shape_geometry(s, clip);
            }
        }
        egui::Shape::Mesh(m) => {
            let clipped = clip_mesh_by_shape(m, clip);
            if clipped.vertices.is_empty() {
                *shape = egui::Shape::Noop;
            } else {
                *shape = egui::Shape::mesh(clipped);
            }
        }
        egui::Shape::Rect(rs) if rs.stroke.width <= 0.0 && rs.brush.is_none() => {
            if let Some(m) = rect_shape_to_mesh(rs) {
                let clipped = clip_mesh_by_shape(&m, clip);
                if clipped.vertices.is_empty() {
                    *shape = egui::Shape::Noop;
                } else {
                    *shape = egui::Shape::mesh(clipped);
                }
            }
        }
        egui::Shape::Circle(cs) if cs.stroke.width <= 0.0 => {
            if let Some(m) = circle_shape_to_mesh(cs) {
                let clipped = clip_mesh_by_shape(&m, clip);
                if clipped.vertices.is_empty() {
                    *shape = egui::Shape::Noop;
                } else {
                    *shape = egui::Shape::mesh(clipped);
                }
            }
        }
        other => {
            let b = other.visual_bounding_rect();
            if b.is_positive()
                && (!b.intersects(clip.bounding_rect())
                    || (b.width() <= 6.0 && b.height() <= 6.0 && !clip.contains(b.center())))
            {
                *other = egui::Shape::Noop;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Color32;

    fn mesh_covers(mesh: &egui::Mesh, p: Pos2) -> bool {
        for tri in mesh.indices.as_chunks::<3>().0 {
            let a = mesh.vertices[tri[0] as usize].pos;
            let b = mesh.vertices[tri[1] as usize].pos;
            let c = mesh.vertices[tri[2] as usize].pos;
            let area2 = ((b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)).abs();
            if area2 <= 1e-3 {
                continue;
            }
            // Check both windings since clipped quads/fans may vary on boundary strips.
            let s1 = (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
            let s2 = (c.x - b.x) * (p.y - b.y) - (c.y - b.y) * (p.x - b.x);
            let s3 = (a.x - c.x) * (p.y - c.y) - (a.y - c.y) * (p.x - c.x);
            let pos = s1 >= -1e-3 && s2 >= -1e-3 && s3 >= -1e-3;
            let neg = s1 <= 1e-3 && s2 <= 1e-3 && s3 <= 1e-3;
            if (pos || neg)
                && (mesh.vertices[tri[0] as usize].color.a() > 0
                    || mesh.vertices[tri[1] as usize].color.a() > 0
                    || mesh.vertices[tri[2] as usize].color.a() > 0)
            {
                return true;
            }
        }
        false
    }

    #[test]
    fn parses_inset_round_circle_ellipse_and_polygon() {
        let host = Rect::from_min_size(Pos2::new(10.0, 20.0), Vec2::new(100.0, 80.0));
        let vp = [1280.0, 800.0];

        let inset = parse_clip_path("inset(5px 10px round 12px)", host, 14.0, vp).unwrap();
        assert_eq!(
            inset,
            ClipShape::RoundedRect {
                rect: Rect::from_min_max(Pos2::new(20.0, 25.0), Pos2::new(100.0, 95.0)),
                radii: CornerRadius::same(12),
            }
        );

        let circle = parse_clip_path("circle(30px at 50% 50%)", host, 14.0, vp).unwrap();
        assert_eq!(
            circle,
            ClipShape::Circle {
                center: Pos2::new(60.0, 60.0),
                radius: 30.0,
            }
        );

        let ellipse = parse_clip_path("ellipse(40px 20px at left top)", host, 14.0, vp).unwrap();
        assert_eq!(
            ellipse,
            ClipShape::Ellipse {
                center: Pos2::new(10.0, 20.0),
                rx: 40.0,
                ry: 20.0,
            }
        );

        let poly = parse_clip_path("polygon(50% 0%, 100% 100%, 0% 100%)", host, 14.0, vp).unwrap();
        let ClipShape::Polygon(pts) = poly else {
            panic!("expected polygon");
        };
        assert_eq!(pts.len(), 3);
        assert!(
            signed_area_2x(&pts) > 0.0,
            "must be clockwise in screen space"
        );
    }

    #[test]
    fn circle_and_concave_polygon_clip_meshes_accurately() {
        let host = Rect::from_min_size(Pos2::ZERO, Vec2::new(100.0, 100.0));
        let vp = [1280.0, 800.0];
        let mut rect_mesh = egui::Mesh::default();
        rect_mesh.add_colored_rect(host, Color32::RED);

        // Circle centered at (50, 50) r=40: center kept, corner (5, 5) clipped.
        let circle = parse_clip_path("circle(40px at 50% 50%)", host, 14.0, vp).unwrap();
        let clipped_circle = clip_mesh_by_shape(&rect_mesh, &circle);
        assert!(mesh_covers(&clipped_circle, Pos2::new(50.0, 50.0)));
        assert!(!mesh_covers(&clipped_circle, Pos2::new(5.0, 5.0)));

        // Concave L-shape polygon: bottom-left & top-left kept, top-right notch clipped.
        let l_poly = parse_clip_path(
            "polygon(0% 0%, 40% 0%, 40% 60%, 100% 60%, 100% 100%, 0% 100%)",
            host,
            14.0,
            vp,
        )
        .unwrap();
        let clipped_l = clip_mesh_by_shape(&rect_mesh, &l_poly);
        assert!(mesh_covers(&clipped_l, Pos2::new(20.0, 20.0)));
        assert!(mesh_covers(&clipped_l, Pos2::new(80.0, 80.0)));
        assert!(!mesh_covers(&clipped_l, Pos2::new(80.0, 20.0)));

        // Rounded inset: center kept, corner (2, 2) clipped away by 24px corner radius.
        let rounded = parse_clip_path("inset(0px round 24px)", host, 14.0, vp).unwrap();
        let mut shape = egui::Shape::rect_filled(host, 0.0, Color32::BLUE);
        let mut clip_rect = host;
        clip_shape_in_place(&mut shape, &mut clip_rect, &rounded);
        let egui::Shape::Mesh(m) = shape else {
            panic!("rounded inset should tessellate rect into clipped mesh");
        };
        assert!(mesh_covers(&m, Pos2::new(50.0, 50.0)));
        assert!(!mesh_covers(&m, Pos2::new(1.0, 1.0)));
    }
}
