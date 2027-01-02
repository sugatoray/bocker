//! The table that `images` prints by default, as Docker 29 lays it out.

/// One name of an image, or an image without a name. With `--tree` also one
/// of its platforms.
pub(super) struct Row {
    pub name: Option<String>,
    /// Empty for all but the last name of an image in a tree.
    pub cells: Option<Cells>,
    pub style: Style,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Style {
    Image,
    Platform,
    /// A platform that the store doesn't have.
    Missing,
    /// The empty line below the tree of an image.
    Space,
}

pub(super) struct Cells {
    pub id: String,
    pub disk_usage: String,
    pub content_size: String,
    pub in_use: bool,
}

/// The terminal that the table is for.
#[derive(Clone, Copy)]
pub(super) struct Screen {
    pub columns: usize,
    pub color: bool,
}

const UNTAGGED: &str = "<untagged>";
const GAP: &str = "   ";
/// The columns after the name, with their widths.
const COLUMNS: [(&str, usize); 4] = [
    ("ID", 12),
    ("DISK USAGE", 10),
    ("CONTENT SIZE", 12),
    ("EXTRA", 5),
];
/// A terminal that leaves less than this for the names loses columns.
const NARROWEST_NAME: usize = 12;

const HEADING: &str = "\x1b[39m\x1b[1m";
const NAME: &str = "\x1b[34m\x1b[1m";
const DIM: &str = "\x1b[39m\x1b[2m";
const CELL: &str = "\x1b[39m";
const CHIP: &str = "\x1b[38;5;0m\x1b[48;5;14m";
const RESET: &str = "\x1b[0m";

/// Lays out the table. Without a screen it has no colors and no legend, and
/// is as wide as it needs to be.
pub(super) fn table(rows: &[Row], screen: Option<Screen>) -> String {
    let color = screen.is_some_and(|screen| screen.color);
    let paint = |style: &str, text: &str| {
        if color {
            format!("{style}{text}{RESET}")
        } else {
            text.to_owned()
        }
    };
    let name_of = |row: &Row| row.name.clone().unwrap_or_else(|| UNTAGGED.to_owned());
    // Docker counts bytes here, and a tree has characters of three bytes.
    let longest = rows
        .iter()
        .filter(|row| row.style != Style::Space)
        .map(|row| name_of(row).len());
    let mut width = longest.max().unwrap_or(0).max("IMAGE".len());
    let mut shown = COLUMNS.len();
    let mut out = String::new();
    if let Some(screen) = screen {
        let mut left = screen.columns;
        for (index, (_, column)) in COLUMNS.iter().enumerate() {
            let needed = column + GAP.len();
            if left < needed + NARROWEST_NAME {
                shown = index;
                break;
            }
            left -= needed;
        }
        width = width.min(left);
        out.push_str(&legend(screen));
    }

    out.push_str(&paint(HEADING, "IMAGE"));
    out.push_str(&" ".repeat(width.saturating_sub("IMAGE".len())));
    for (index, (heading, column)) in COLUMNS[..shown].iter().enumerate() {
        out.push_str(GAP);
        out.push_str(&paint(HEADING, heading));
        if index + 1 < shown {
            out.push_str(&" ".repeat(column - heading.len()));
        }
    }
    out.push('\n');

    for row in rows {
        if row.style == Style::Space {
            out.push('\n');
            continue;
        }
        let name = name_of(row);
        let style = match row.style {
            Style::Platform => CELL,
            Style::Image if row.name.is_some() => NAME,
            _ => DIM,
        };
        out.push_str(&paint(style, &name));
        let length = name.chars().count();
        if length > width {
            // The rest of the row goes below a name that doesn't fit.
            out.push('\n');
            if shown == 0 || row.cells.is_none() {
                continue;
            }
            out.push_str(&" ".repeat(width));
        } else {
            out.push_str(&" ".repeat(width - length));
        }
        let Some(cells) = &row.cells else {
            out.push('\n');
            continue;
        };
        let style = if row.style == Style::Missing {
            DIM
        } else {
            CELL
        };
        let in_use = cells.in_use;
        let cells = [&cells.id, &cells.disk_usage, &cells.content_size];
        for (index, cell) in cells.into_iter().take(shown).enumerate() {
            let space = " ".repeat(COLUMNS[index].1.saturating_sub(cell.chars().count()));
            out.push_str(GAP);
            let cell = paint(style, cell);
            // Sizes are aligned to the right.
            out.push_str(&match index {
                0 => cell + &space,
                _ => space + &cell,
            });
        }
        if shown == COLUMNS.len() {
            out.push_str(GAP);
            out.push_str(&match (in_use, color) {
                (true, true) => format!("{CHIP} U {RESET}  "),
                (true, false) => "U    ".to_owned(),
                (false, _) => " ".repeat(5),
            });
        }
        out.push('\n');
    }
    out
}

/// What the letter in the last column means, at the right of the screen.
fn legend(screen: Screen) -> String {
    let (text, length) = if screen.color {
        let info = "\x1b[1m\x1b[106m\x1b[30mi\x1b[0m \x1b[96mInfo → \x1b[0m";
        (format!("{info} {CHIP} U {RESET} In Use"), 20)
    } else {
        ("Info ->  U In Use".to_owned(), 17)
    };
    format!(
        "{}{text}\n",
        " ".repeat(screen.columns.saturating_sub(length))
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cells(id: &str, disk_usage: &str, content_size: &str, in_use: bool) -> Cells {
        Cells {
            id: id.into(),
            disk_usage: disk_usage.into(),
            content_size: content_size.into(),
            in_use,
        }
    }

    fn rows() -> Vec<Row> {
        let row = |name: Option<&str>, in_use| Row {
            name: name.map(str::to_owned),
            cells: Some(cells("5b0da975d434", "6.77MB", "2.21MB", in_use)),
            style: Style::Image,
        };
        vec![
            row(Some("busybox:1.37"), true),
            row(Some("registry.example.com/long/name/of/an:image"), false),
            row(None, false),
        ]
    }

    fn plain(columns: usize) -> String {
        let screen = Screen {
            columns,
            color: false,
        };
        table(&rows(), Some(screen))
    }

    // The expected text is from Docker 29.10.2 for terminals of these widths.
    #[test]
    fn puts_long_names_on_a_line_of_their_own() {
        let expected = [
            &format!("{}Info ->  U In Use", " ".repeat(63)),
            "IMAGE                           ID             DISK USAGE   CONTENT SIZE   EXTRA",
            "busybox:1.37                    5b0da975d434       6.77MB         2.21MB   U    ",
            "registry.example.com/long/name/of/an:image",
            "                                5b0da975d434       6.77MB         2.21MB        ",
            "<untagged>                      5b0da975d434       6.77MB         2.21MB        ",
            "",
        ];
        assert_eq!(plain(80), expected.join("\n"));
    }

    #[test]
    fn leaves_out_columns_on_a_narrow_terminal() {
        let expected = [
            &format!("{}Info ->  U In Use", " ".repeat(33)),
            "IMAGE                    ID             DISK USAGE",
            "busybox:1.37             5b0da975d434       6.77MB",
            "registry.example.com/long/name/of/an:image",
            "                         5b0da975d434       6.77MB",
            "<untagged>               5b0da975d434       6.77MB",
            "",
        ];
        assert_eq!(plain(50), expected.join("\n"));
        let lines = plain(20);
        let lines: Vec<_> = lines.lines().map(str::trim_end).collect();
        assert_eq!(
            lines[1..],
            [
                "IMAGE",
                "busybox:1.37",
                "registry.example.com/long/name/of/an:image",
                "<untagged>"
            ]
        );
    }

    #[test]
    fn has_the_colors_of_docker() {
        let screen = Screen {
            columns: 90,
            color: true,
        };
        let text = table(&rows()[..1], Some(screen));
        let expected = [
            &format!(
                "{}\x1b[1m\x1b[106m\x1b[30mi\x1b[0m \x1b[96mInfo → \x1b[0m \x1b[38;5;0m\x1b[48;5;14m U \x1b[0m In Use",
                " ".repeat(70)
            ),
            "\x1b[39m\x1b[1mIMAGE\x1b[0m          \x1b[39m\x1b[1mID\x1b[0m             \x1b[39m\x1b[1mDISK USAGE\x1b[0m   \x1b[39m\x1b[1mCONTENT SIZE\x1b[0m   \x1b[39m\x1b[1mEXTRA\x1b[0m",
            "\x1b[34m\x1b[1mbusybox:1.37\x1b[0m   \x1b[39m5b0da975d434\x1b[0m       \x1b[39m6.77MB\x1b[0m         \x1b[39m2.21MB\x1b[0m   \x1b[38;5;0m\x1b[48;5;14m U \x1b[0m  ",
            "",
        ];
        assert_eq!(text, expected.join("\n"));
    }
    /// An image with three platforms, and one of them missing.
    fn tree() -> Vec<Row> {
        let row = |name: &str, cells, style| Row {
            name: Some(name.to_owned()),
            cells,
            style,
        };
        let used = |id, usage, size| Some(cells(id, usage, size, true));
        let missing = Some(cells("813b35d82c9a", "0B", "0B", false));
        vec![
            row("alpine:3.22", None, Style::Image),
            row(
                "zed:1",
                used("49340b346798", "26.3MB", "8.1MB"),
                Style::Image,
            ),
            row(
                "├─ linux/amd64",
                used("9db293488671", "12.8MB", "3.8MB"),
                Style::Platform,
            ),
            row(
                "├─ linux/arm64/v8",
                used("e233f2058b06", "13.3MB", "4.13MB"),
                Style::Platform,
            ),
            row("└─ linux/s390x", missing, Style::Missing),
            Row {
                name: None,
                cells: None,
                style: Style::Space,
            },
        ]
    }

    #[test]
    fn has_the_tree_of_docker() {
        let expected = [
            "IMAGE                   ID             DISK USAGE   CONTENT SIZE   EXTRA",
            "alpine:3.22          ",
            "zed:1                   49340b346798       26.3MB          8.1MB   U    ",
            "├─ linux/amd64          9db293488671       12.8MB          3.8MB   U    ",
            "├─ linux/arm64/v8       e233f2058b06       13.3MB         4.13MB   U    ",
            "└─ linux/s390x          813b35d82c9a           0B             0B        ",
            "",
            "",
        ];
        assert_eq!(table(&tree(), None), expected.join("\n"));
    }
}
