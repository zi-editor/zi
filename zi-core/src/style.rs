use std::fmt;
use std::str::FromStr;

use stdx::merge::Merge;

/// A set of style attributes to lay over another style. Fields left unset take their value from
/// the style underneath, so the theme's default style should be the bottom layer.
#[derive(Clone, Debug, Copy, PartialEq, Eq, Default)]
pub struct Style {
    pub fg: Option<Color>,
    pub bg: Option<Color>,
    pub modifier: Modifier,
}

impl fmt::Display for Style {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut components = vec![];

        if let Some(fg) = self.fg {
            components.push(format!("fg={fg}"));
        }

        if let Some(bg) = self.bg {
            components.push(format!("bg={bg}"));
        }

        components.extend(
            MODIFIER_NAMES
                .iter()
                .filter(|(modifier, _)| self.modifier.contains(*modifier))
                .map(|(_, name)| name.to_string()),
        );

        write!(f, "{}", components.join(" "))
    }
}

impl FromStr for Style {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let mut style = Style::none();
        for part in s.split_whitespace() {
            let Some((key, value)) = part.split_once('=') else {
                let (modifier, _) = MODIFIER_NAMES
                    .iter()
                    .find(|(_, name)| *name == part)
                    .ok_or_else(|| anyhow::anyhow!("invalid style part: {part}"))?;
                style.modifier |= *modifier;
                continue;
            };

            style = match key {
                "fg" => style.with_fg(value.parse()?),
                "bg" => style.with_bg(value.parse()?),
                _ => return Err(anyhow::anyhow!("invalid style field: {part}")),
            };
        }

        Ok(style)
    }
}

impl Style {
    pub const fn none() -> Self {
        Self { fg: None, bg: None, modifier: Modifier::empty() }
    }

    pub fn with_fg(mut self, fg: Color) -> Self {
        self.fg = Some(fg);
        self
    }

    pub fn with_bg(mut self, bg: Color) -> Self {
        self.bg = Some(bg);
        self
    }

    pub fn with_modifier(mut self, modifier: Modifier) -> Self {
        self.modifier = modifier;
        self
    }
}

bitflags::bitflags! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct Modifier: u16 {
        const BOLD = 1 << 0;
        const DIM = 1 << 1;
        const ITALIC = 1 << 2;
        const UNDERLINED = 1 << 3;
        const SLOW_BLINK = 1 << 4;
        const RAPID_BLINK = 1 << 5;
        const REVERSED = 1 << 6;
        const HIDDEN = 1 << 7;
        const CROSSED_OUT = 1 << 8;
    }
}

/// The names of the modifiers in a style's text form, the same as in the `style!` macro.
const MODIFIER_NAMES: [(Modifier, &str); 9] = [
    (Modifier::BOLD, "bold"),
    (Modifier::DIM, "dim"),
    (Modifier::ITALIC, "italic"),
    (Modifier::UNDERLINED, "underline"),
    (Modifier::SLOW_BLINK, "slow_blink"),
    (Modifier::RAPID_BLINK, "rapid_blink"),
    (Modifier::REVERSED, "reverse"),
    (Modifier::HIDDEN, "hidden"),
    (Modifier::CROSSED_OUT, "crossed_out"),
];

impl Merge for Style {
    #[inline]
    fn merge(self, other: Self) -> Self {
        Self {
            fg: other.fg.or(self.fg),
            bg: other.bg.or(self.bg),
            modifier: self.modifier.union(other.modifier),
        }
    }
}

#[derive(Clone, Debug, Copy, PartialEq, Eq)]
pub enum Color {
    Rgb(u8, u8, u8),
}

impl FromStr for Color {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if s.len() != 7 || !s.starts_with('#') {
            anyhow::bail!("invalid color: {s}");
        }

        let r = u8::from_str_radix(&s[1..3], 16)?;
        let g = u8::from_str_radix(&s[3..5], 16)?;
        let b = u8::from_str_radix(&s[5..7], 16)?;
        Ok(Color::Rgb(r, g, b))
    }
}

impl fmt::Display for Color {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Color::Rgb(r, g, b) => write!(f, "#{r:02x}{g:02x}{b:02x}"),
        }
    }
}

impl Color {
    pub fn rgba(hex: u32) -> Self {
        let r = (hex >> 24) & 0xFF;
        let g = (hex >> 16) & 0xFF;
        let b = (hex >> 8) & 0xFF;
        let a = hex & 0xFF;
        assert_eq!(a, 0, "alpha channel not supported");
        Color::Rgb(r as u8, g as u8, b as u8)
    }
}

#[macro_export]
macro_rules! modifier {
    () => {
        $crate::style::Modifier::empty()
    };
    (bold $($tt:tt)*) => {
        $crate::style::Modifier::BOLD | $crate::modifier!($($tt)*)
    };
    (dim $($tt:tt)*) => {
        $crate::style::Modifier::DIM | $crate::modifier!($($tt)*)
    };
    (italic $($tt:tt)*) => {
        $crate::style::Modifier::ITALIC | $crate::modifier!($($tt)*)
    };
    (underline $($tt:tt)*) => {
        $crate::style::Modifier::UNDERLINED | $crate::modifier!($($tt)*)
    };
    (slow_blink $($tt:tt)*) => {
        $crate::style::Modifier::SLOW_BLINK | $crate::modifier!($($tt)*)
    };
    (rapid_blink $($tt:tt)*) => {
        $crate::style::Modifier::RAPID_BLINK | $crate::modifier!($($tt)*)
    };
    (reverse $($tt:tt)*) => {
        $crate::style::Modifier::REVERSED | $crate::modifier!($($tt)*)
    };
    (hidden $($tt:tt)*) => {
        $crate::style::Modifier::HIDDEN | $crate::modifier!($($tt)*)
    };
    (crossed_out $($tt:tt)*) => {
        $crate::style::Modifier::CROSSED_OUT | $crate::modifier!($($tt)*)
    };
}

#[macro_export]
macro_rules! style {
    (fg=$fg:literal bg=$bg:literal $($tt:tt)*) => {
        $crate::style::Style::none()
            .with_fg($crate::style::Color::rgba($fg))
            .with_bg($crate::style::Color::rgba($bg))
            .with_modifier($crate::modifier!($($tt)*))
    };
    (fg=$fg:literal $($tt:tt)*) => {
        $crate::style::Style::none()
            .with_fg($crate::style::Color::rgba($fg))
            .with_modifier($crate::modifier!($($tt)*))
    };
    (bg=$bg:literal $($tt:tt)*) => {
        $crate::style::Style::none()
            .with_bg($crate::style::Color::rgba($bg))
            .with_modifier($crate::modifier!($($tt)*))
    };
    ($($tt:tt)*) => {
        $crate::style::Style::none().with_modifier($crate::modifier!($($tt)*))
    };
}

pub use modifier;
pub use style;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn style_macro() {
        assert_eq!(style!(bold), Style::none().with_modifier(Modifier::BOLD));
        assert_eq!(style!(fg = 0x11223300), Style::none().with_fg(Color::Rgb(0x11, 0x22, 0x33)));
        assert_eq!(style!(bg = 0x11223300), Style::none().with_bg(Color::Rgb(0x11, 0x22, 0x33)));
        assert_eq!(
            style!(fg=0x11223300 bg=0x44556600),
            Style::none()
                .with_fg(Color::Rgb(0x11, 0x22, 0x33))
                .with_bg(Color::Rgb(0x44, 0x55, 0x66))
        );
        assert_eq!(
            style!(fg=0x11223300 bold),
            Style::none().with_fg(Color::Rgb(0x11, 0x22, 0x33)).with_modifier(Modifier::BOLD)
        );
        assert_eq!(
            style!(fg=0x11223300 bg=0x44556600 bold),
            Style::none()
                .with_fg(Color::Rgb(0x11, 0x22, 0x33))
                .with_bg(Color::Rgb(0x44, 0x55, 0x66))
                .with_modifier(Modifier::BOLD)
        );

        assert_eq!(style!(bold dim), Style::none().with_modifier(Modifier::BOLD | Modifier::DIM));
    }

    #[test]
    fn modifier_names_cover_every_modifier() {
        let named =
            MODIFIER_NAMES.iter().fold(Modifier::empty(), |acc, (modifier, _)| acc | *modifier);
        assert_eq!(named, Modifier::all());
    }

    #[test]
    fn style_text_round_trip() {
        #[track_caller]
        fn check(style: Style, expected: &str) {
            assert_eq!(style.to_string(), expected);
            assert_eq!(expected.parse::<Style>().unwrap(), style);
        }

        check(Style::none(), "");
        check(style!(fg = 0x11223300), "fg=#112233");
        check(style!(bold), "bold");
        check(
            style!(fg=0x11223300 bg=0x44556600 underline reverse),
            "fg=#112233 bg=#445566 underline reverse",
        );
        check(
            Style::none().with_modifier(Modifier::all()),
            "bold dim italic underline slow_blink rapid_blink reverse hidden crossed_out",
        );
    }

    #[test]
    fn style_text_rejects_unknown_parts() {
        assert!("blink".parse::<Style>().is_err());
        assert!("fg".parse::<Style>().is_err());
        assert!("size=1".parse::<Style>().is_err());
    }
}
