use zi_core::style;

/// Converts one of zi's own types to the ratatui type that draws it.
pub trait ToTui {
    type Output;

    fn to_tui(self) -> Self::Output;
}

impl ToTui for style::Style {
    type Output = crate::Style;

    fn to_tui(self) -> crate::Style {
        let style::Style { fg, bg, modifier } = self;
        crate::Style {
            fg: fg.map(ToTui::to_tui),
            bg: bg.map(ToTui::to_tui),
            ..crate::Style::default()
        }
        .add_modifier(modifier.to_tui())
    }
}

impl ToTui for style::Color {
    type Output = crate::Color;

    fn to_tui(self) -> crate::Color {
        match self {
            style::Color::Rgb(r, g, b) => crate::Color::Rgb(r, g, b),
        }
    }
}

impl ToTui for style::Modifier {
    type Output = crate::Modifier;

    /// The modifiers are matched by name: both are bitflags with ratatui's names.
    fn to_tui(self) -> crate::Modifier {
        self.iter_names()
            .map(|(name, _)| {
                crate::Modifier::from_name(name)
                    .unwrap_or_else(|| panic!("ratatui has no `{name}` modifier"))
            })
            .fold(crate::Modifier::empty(), |acc, modifier| acc | modifier)
    }
}

impl ToTui for zi_core::Direction {
    type Output = crate::Direction;

    /// The axis a split in this direction lays its views along.
    fn to_tui(self) -> crate::Direction {
        match self {
            zi_core::Direction::Left | zi_core::Direction::Right => crate::Direction::Horizontal,
            zi_core::Direction::Up | zi_core::Direction::Down => crate::Direction::Vertical,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_modifier_converts() {
        for (name, modifier) in style::Modifier::all().iter_names() {
            assert_eq!(Some(modifier.to_tui()), crate::Modifier::from_name(name), "{name}");
        }
        assert_eq!(style::Modifier::all().to_tui(), crate::Modifier::all());
    }

    #[test]
    fn style_converts() {
        let style = zi_core::style!(fg=0x11223300 bg=0x44556600 bold underline);
        assert_eq!(
            style.to_tui(),
            crate::Style::default()
                .fg(crate::Color::Rgb(0x11, 0x22, 0x33))
                .bg(crate::Color::Rgb(0x44, 0x55, 0x66))
                .add_modifier(crate::Modifier::BOLD | crate::Modifier::UNDERLINED)
        );
    }
}
