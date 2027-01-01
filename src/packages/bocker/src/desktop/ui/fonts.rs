//! The fonts of the themes, unchanged from npm: see THIRD_PARTY.md. The page
//! can't load them from another website, and a computer seldom has them.

pub const TYPE: &str = "font/woff2";

const FONTS: &[(&str, &[u8])] = &[
    (
        "/fonts/bricolage-grotesque.woff2",
        include_bytes!("fonts/bricolage-grotesque.woff2"),
    ),
    (
        "/fonts/ibm-plex-mono-400.woff2",
        include_bytes!("fonts/ibm-plex-mono-400.woff2"),
    ),
    (
        "/fonts/ibm-plex-mono-600.woff2",
        include_bytes!("fonts/ibm-plex-mono-600.woff2"),
    ),
    (
        "/fonts/jetbrains-mono.woff2",
        include_bytes!("fonts/jetbrains-mono.woff2"),
    ),
    (
        "/fonts/public-sans.woff2",
        include_bytes!("fonts/public-sans.woff2"),
    ),
];

/// The font at a path of the page, as WOFF2.
pub fn find(path: &str) -> Option<&'static [u8]> {
    FONTS
        .iter()
        .find(|(name, _)| *name == path)
        .map(|(_, font)| *font)
}
