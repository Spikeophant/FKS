//! Draws text for the screen of the IF68. The live page in page.rs is made with it.
use cosmic_text::{Attrs, Buffer, Color, FontSystem, Metrics, Shaping, SwashCache, Weight};
use gk68::screen::Size;
use gk68::theme::Rgb;

pub const MARGIN: i32 = 12;
// CyberPastel: purple-main, and the background color for the text.
pub const PURPLE: Rgb = [0x78, 0x50, 0xdc];
pub const INK: Rgb = [0x1a, 0x1a, 0x2e];

#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub app: String,
    pub title: String,
    pub body: String,
}

/// Keeps a long message from taking long to lay out. The screen holds less.
pub fn tidy(text: &str) -> String {
    let clean = |c: char| if c.is_control() && c != '\n' { ' ' } else { c };
    text.trim().chars().take(600).map(clean).collect()
}

/// The installed fonts, but not the color emoji font. Its format cannot be drawn
/// here, and emoji would be left blank. Without it, a font in one color is used,
/// such as Noto Emoji.
pub fn fonts() -> FontSystem {
    let mut fonts = FontSystem::new();
    let color: Vec<_> = fonts
        .db()
        .faces()
        .filter(|face| {
            face.families
                .iter()
                .any(|(name, _)| name == "Noto Color Emoji")
        })
        .map(|face| face.id)
        .collect();
    color
        .into_iter()
        .for_each(|id| fonts.db_mut().remove_face(id));
    fonts
}

pub struct Canvas {
    pub size: Size,
    pub pixels: Vec<Rgb>,
}

impl Canvas {
    /// Mixes a color in. Anything outside the margins is left out.
    pub fn dot(&mut self, x: i32, y: i32, color: Rgb, alpha: u8) {
        let (width, height) = (i32::from(self.size.width), i32::from(self.size.height));
        if !(MARGIN..width - MARGIN).contains(&x) || !(MARGIN..height - MARGIN).contains(&y) {
            return;
        }
        let old = &mut self.pixels[(y * width + x) as usize];
        let mix = |old: u8, new: u8| {
            ((u32::from(old) * u32::from(255 - alpha) + u32::from(new) * u32::from(alpha)) / 255)
                as u8
        };
        *old = std::array::from_fn(|i| mix(old[i], color[i]));
    }

    /// Returns where the text ends.
    pub fn text(
        &mut self,
        fonts: &mut FontSystem,
        text: &str,
        top: i32,
        size: f32,
        bold: bool,
        color: Rgb,
    ) -> i32 {
        if text.is_empty() {
            return top;
        }
        let metrics = Metrics::new(size, (size * 1.25).round());
        let mut buffer = Buffer::new(fonts, metrics);
        let width = i32::from(self.size.width) - 2 * MARGIN;
        let room = i32::from(self.size.height) - MARGIN - top;
        buffer.set_size(fonts, Some(width as f32), Some(room.max(0) as f32));
        let weight = if bold { Weight::BOLD } else { Weight::NORMAL };
        buffer.set_text(
            fonts,
            text,
            &Attrs::new().weight(weight),
            Shaping::Advanced,
            None,
        );
        buffer.shape_until_scroll(fonts, false);
        // Whole lines only.
        let line = metrics.line_height as i32;
        let end = top + (room / line).max(0) * line;
        let [r, g, b] = color;
        buffer.draw(
            fonts,
            &mut SwashCache::new(),
            Color::rgb(r, g, b),
            |x, y, w, h, color| {
                for (dx, dy) in (0..h as i32).flat_map(|dy| (0..w as i32).map(move |dx| (dx, dy))) {
                    if top + y + dy < end {
                        let [r, g, b, a] = color.as_rgba();
                        self.dot(MARGIN + x + dx, top + y + dy, [r, g, b], a);
                    }
                }
            },
        );
        top + buffer.layout_runs().count() as i32 * line
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: Size = Size {
        width: 200,
        height: 480,
    };

    /// The pixels that are not background, and where the text ends.
    fn inked(fonts: &mut FontSystem, text: &str) -> (Vec<usize>, i32) {
        let mut canvas = Canvas {
            size: SIZE,
            pixels: vec![INK; 200 * 480],
        };
        let end = canvas.text(fonts, text, MARGIN, 22.0, false, PURPLE);
        (
            (0..200 * 480)
                .filter(|&i| canvas.pixels[i] != INK)
                .collect(),
            end,
        )
    }

    #[test]
    fn text_stays_inside_the_margins() {
        let mut fonts = fonts();
        for text in ["Hello", &"word ".repeat(400)] {
            let (ink, end) = inked(&mut fonts, text);
            assert!(ink.len() > 50);
            for (x, y) in ink.into_iter().map(|i| (i % 200, i / 200)) {
                assert!(
                    (12..188).contains(&x) && (12..468).contains(&y) && (y as i32) < end,
                    "{x} {y}"
                );
            }
        }
        assert_eq!(inked(&mut fonts, ""), (vec![], MARGIN));
    }

    #[test]
    fn emoji_are_drawn() {
        let mut fonts = fonts();
        // Only a computer with such a font can tell.
        if !fonts
            .db()
            .faces()
            .any(|face| face.families.iter().any(|(name, _)| name == "Noto Emoji"))
        {
            return;
        }
        assert!(inked(&mut fonts, "🔊").0.len() > 50);
    }

    #[test]
    fn control_characters_are_dropped() {
        assert_eq!(tidy("  a\tb\u{1b}[31m\nc "), "a b [31m\nc");
        assert_eq!(tidy(&"x".repeat(5000)).len(), 600);
    }
}
