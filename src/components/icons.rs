//! Drawn icons (one 24-unit grid, 2px square-capped strokes) - no text glyphs as icons.
use dioxus::prelude::*;

#[derive(Clone, Copy, PartialEq)]
pub enum Ic {
    Left,
    Right,
    Up,
    Down,
    Plus,
    Minus,
    Close,
    Zero,
    /// side rail
    Cam,
    Pad,
    Cpu,
    Logs,
    Gear,
    Grip,
}

#[component]
pub fn Icon(name: Ic) -> Element {
    let d = match name {
        Ic::Left => "M15 5 8 12l7 7",
        Ic::Right => "M9 5l7 7-7 7",
        Ic::Up => "M5 15l7-7 7 7",
        Ic::Down => "M5 9l7 7 7-7",
        Ic::Plus => "M12 5v14M5 12h14",
        Ic::Minus => "M5 12h14",
        Ic::Close => "M6 6l12 12M18 6 6 18",
        Ic::Zero => "M4 12h4M16 12h4M12 4v4M12 16v4M9 9h6v6H9z",
        Ic::Cam => "M3 7h12v10H3zM15 10l6-3v10l-6-3",
        Ic::Pad => "M7 8h10a4 4 0 0 1 4 4v1a3 3 0 0 1-5.4 1.8L14 13h-4l-1.6 1.8A3 3 0 0 1 3 13v-1a4 4 0 0 1 4-4zM7 10v3M5.5 11.5h3M15.5 11h.01M17.5 12.5h.01",
        Ic::Cpu => "M7 7h10v10H7zM10 10h4v4h-4zM9 3v4M15 3v4M9 17v4M15 17v4M3 9h4M3 15h4M17 9h4M17 15h4",
        Ic::Logs => "M5 4h14v16H5zM8 8h8M8 12h8M8 16h5",
        Ic::Gear => "M12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6zM12 2.5v3M12 18.5v3M2.5 12h3M18.5 12h3M5.3 5.3l2.1 2.1M16.6 16.6l2.1 2.1M18.7 5.3l-2.1 2.1M7.4 16.6l-2.1 2.1",
        Ic::Grip => "M9 6h.01M15 6h.01M9 12h.01M15 12h.01M9 18h.01M15 18h.01",
    };
    rsx! {
        svg { class: "ic", "viewBox": "0 0 24 24", fill: "none", "stroke-width": "2.2", "stroke-linecap": "square", "aria-hidden": "true",
            path { d: "{d}" }
        }
    }
}
