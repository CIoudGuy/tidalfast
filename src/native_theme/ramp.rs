//! A straight gradient across a box, where its colours lie too far apart to be
//! shown as one.

use egui::Color32;
use serde::{Deserialize, Serialize};

use super::resolve::{clamp_translucent_card, composite_over, contrast_ratio, relative_luminance};
use super::schema::finite_angle;

pub const STEPS: usize = 6;
/// Colours closer than this in every channel pass for one.
const NEAR: u8 = 28;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Ramp {
    /// As in CSS: 0 runs to the top, 90 to the right.
    pub angle: f32,
    /// Evenly from its start to its end.
    #[serde(with = "evenly")]
    pub colors: [Color32; STEPS],
}

impl Ramp {
    /// The colours `at` gives from 0 to 1; `None` where one would do.
    pub(super) fn sampled(angle: f32, at: impl Fn(f32) -> Color32) -> Option<Self> {
        let colors = std::array::from_fn(|i| at(i as f32 / (STEPS - 1) as f32));
        let far = |a: Color32, b: Color32| (0..4).any(|i| a[i].abs_diff(b[i]) > NEAR);
        let wide = colors.iter().any(|a| colors.iter().any(|b| far(*a, *b)));
        wide.then_some(Self { angle, colors })
    }

    pub(super) fn sanitize(&mut self) {
        self.angle = finite_angle(self.angle);
    }

    pub(super) fn each(self, of: impl Fn(Color32) -> Color32) -> Self {
        Self {
            colors: self.colors.map(of),
            ..self
        }
    }

    /// The least contrast `ink` has on it, laid over `under`.
    pub(super) fn contrast(&self, ink: Color32, under: Color32) -> f32 {
        self.colors
            .iter()
            .map(|c| {
                let shown = composite_over(*c, under);
                contrast_ratio(composite_over(ink, shown), shown)
            })
            .fold(f32::MAX, f32::min)
    }

    /// With those colours moved away from `ink` on which it cannot be read.
    pub(super) fn readable(self, ink: Color32, under: Color32, least: f32) -> Self {
        let bright = |c: Color32| relative_luminance(composite_over(c, under));
        let middle = self.colors.iter().map(|c| bright(*c)).sum::<f32>() / STEPS as f32;
        let away = if bright(ink) > middle {
            Color32::BLACK
        } else {
            Color32::WHITE
        };
        self.each(|c| clamp_translucent_card(c, ink, under, away, least))
    }
}

/// Any number of colours from two on, kept as [`STEPS`].
mod evenly {
    use serde::{Deserializer, Serializer, de};

    use super::{Color32, Deserialize, STEPS, Serialize};
    use crate::native_theme::schema::{format_hex_color, parse_hex_color};

    const MOST: usize = 64;

    pub fn serialize<S: Serializer>(colors: &[Color32; STEPS], s: S) -> Result<S::Ok, S::Error> {
        colors.map(format_hex_color).serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<[Color32; STEPS], D::Error> {
        let given = Vec::<String>::deserialize(d)?;
        let colors = given
            .iter()
            .take(MOST)
            .map(|c| {
                parse_hex_color(c).ok_or_else(|| de::Error::custom(format!("invalid hex: {c:?}")))
            })
            .collect::<Result<Vec<_>, _>>()?;
        if colors.len() < 2 {
            return Err(de::Error::custom("a gradient needs two colours or more"));
        }
        Ok(std::array::from_fn(|i| {
            let at = i as f32 / (STEPS - 1) as f32 * (colors.len() - 1) as f32;
            let from = (at.floor() as usize).min(colors.len() - 2);
            colors[from].lerp_to_gamma(colors[from + 1], at - from as f32)
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gradient_of_any_length_reads_back_as_it_was_written() {
        let read = |colors: &str| {
            let json = format!(r#"{{"angle": 135.0, "colors": [{colors}]}}"#);
            serde_json::from_str::<Ramp>(&json)
        };
        let two = read(r##""#000000", "#FF640A""##).unwrap();
        assert_eq!(two.colors[0], Color32::BLACK);
        assert_eq!(two.colors[2], Color32::from_rgb(102, 40, 4));
        assert_eq!(two.colors[5], Color32::from_rgb(255, 100, 10));
        let again: Ramp = serde_json::from_str(&serde_json::to_string(&two).unwrap()).unwrap();
        assert_eq!(again, two);
        assert!(read(r##""#000000""##).is_err());
        assert!(read(r##""#000000", "red""##).is_err());
    }

    #[test]
    fn colours_close_to_each_other_are_one() {
        let grey = |to: u8| move |t: f32| Color32::from_gray(100 + (f32::from(to) * t) as u8);
        assert!(Ramp::sampled(0.0, grey(20)).is_none());
        assert!(Ramp::sampled(0.0, grey(60)).is_some());
    }

    #[test]
    fn words_read_all_along_it() {
        let pink_to_blue = Ramp {
            angle: 0.0,
            colors: std::array::from_fn(|i| {
                Color32::from_rgb(255, 220, 240)
                    .lerp_to_gamma(Color32::from_rgb(20, 30, 120), i as f32 / 5.0)
            }),
        };
        let white = Color32::WHITE;
        assert!(pink_to_blue.contrast(white, Color32::BLACK) < 1.5);
        let moved = pink_to_blue.readable(white, Color32::BLACK, 3.0);
        assert!(moved.contrast(white, Color32::BLACK) >= 2.95);
        // Its dark end, on which they can be read, stays.
        assert_eq!(moved.colors[5], pink_to_blue.colors[5]);
    }
}
