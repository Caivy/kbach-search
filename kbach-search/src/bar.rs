//! Platform-independent logic for the Explorer bar: list geometry, search request routing
//! between the launcher and the bar, and Explorer folder URLs.

/// The box row's height, including its 1 px border top and bottom (logical px).
pub const BOX_HEIGHT: f32 = 38.0;
pub const ROW_HEIGHT: f32 = 32.0;
pub const HEADER_HEIGHT: f32 = 24.0;
/// The selected row's folder path over the rows, with its 1 px divider.
pub const CRUMBS_HEIGHT: f32 = 33.0;
/// Up to 8 result rows.
pub const MAX_ROWS: usize = 8;

/// Which window a search answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Surface {
    Launcher,
    Bar,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SearchRequest {
    pub surface: Surface,
    pub query: String,
    /// The bar asks for keyword (file name) results only.
    pub meaning: bool,
}

/// Returns the dropdown height in logical pixels.
pub fn list_height(rows: usize, headers: usize, hint: bool) -> f32 {
    if rows > 0 {
        1.0 + CRUMBS_HEIGHT + 8.0 + rows as f32 * ROW_HEIGHT + headers as f32 * HEADER_HEIGHT
    } else if hint {
        1.0 + 8.0 + ROW_HEIGHT
    } else {
        0.0
    }
}

/// Returns the full bar window height in logical pixels.
pub fn window_height(rows: usize, headers: usize, hint: bool, open: bool) -> f32 {
    if open {
        BOX_HEIGHT + list_height(rows, headers, hint)
    } else {
        BOX_HEIGHT
    }
}

/// The search row's top edge: just under the docked window's bottom edge when the collapsed bar
/// fits above the work area's bottom, otherwise 8 px inside that edge. It stays there while the
/// list opens and closes. Physical pixels.
pub fn row_y(target_bottom: i32, row_height: i32, work_top: i32, work_bottom: i32) -> i32 {
    if target_bottom + row_height <= work_bottom {
        target_bottom
    } else {
        (target_bottom - row_height - 8).max(work_top)
    }
}

/// Which side of the search row the list opens on, and the window's top edge (physical px).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ListSide {
    pub above: bool,
    pub y: i32,
}

/// Opens the list below the search row at `row_y` when the whole window fits above the work
/// area's bottom, otherwise above the row, so the row itself never moves. When neither side has
/// room, the list takes the roomier side and the window is clamped into the work area.
pub fn list_side(
    row_y: i32,
    row_height: i32,
    list_height: i32,
    work_top: i32,
    work_bottom: i32,
) -> ListSide {
    let height = row_height + list_height;
    let fits_below = row_y + height <= work_bottom;
    let fits_above = row_y - list_height >= work_top;
    let roomier_above = row_y - work_top > work_bottom - (row_y + row_height);
    let above = !fits_below && (fits_above || roomier_above);
    let y = if above { row_y - list_height } else { row_y };
    ListSide {
        above,
        y: y.min(work_bottom - height).max(work_top),
    }
}

/// The bar window's width (logical px).
pub const WIDTH: f32 = 520.0;
/// A row's name and folder font sizes (logical px), as bar.slint sets them.
pub const NAME_SIZE: f32 = 15.0;
pub const DETAIL_SIZE: f32 = 13.0;

/// Roughly how wide `text` sets in Inter at `size` px: narrow, wide and capital letters apart.
pub fn text_width(text: &str, size: f32) -> f32 {
    let em: f32 = text
        .chars()
        .map(|c| match c {
            'i' | 'j' | 'l' | 'I' | '.' | ',' | ':' | ';' | '\'' | '|' | '!' | ' ' | '\\' | '/' => 0.3,
            'f' | 't' | 'r' | '(' | ')' | '[' | ']' | '-' => 0.38,
            'm' | 'w' | 'M' | 'W' => 0.86,
            'A'..='Z' | '0'..='9' | '_' => 0.66,
            c if c.is_ascii() => 0.55,
            _ => 0.7,
        })
        .sum();
    em * size
}

/// The strip's font size (logical px) and the room each `›` takes with its gaps.
const CRUMB_SIZE: f32 = 14.0;
const CRUMB_SEPARATOR: f32 = 20.0;

fn crumbs_width(parts: &[String]) -> f32 {
    let text: f32 = parts.iter().map(|p| text_width(p, CRUMB_SIZE)).sum();
    // The last folder is bold, about 6% wider.
    let bold = parts.last().map_or(0.0, |p| text_width(p, CRUMB_SIZE) * 0.06);
    text + bold + CRUMB_SEPARATOR * parts.len().saturating_sub(1) as f32
}

/// The folders of the strip over a list `width` px wide, drive first, for the row at `path`:
/// the folder holding it. When they do not fit, the folders after the drive give way, from the
/// second on, to one `…`; the drive and the last folder always show.
pub fn crumbs(path: &str, width: f32) -> Vec<String> {
    let display = crate::display_path(path);
    let parent = std::path::Path::new(&display)
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let unc = parent.starts_with(r"\\");
    let mut parts: Vec<String> = parent
        .split(['\\', '/'])
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
        .collect();
    if unc {
        if let Some(server) = parts.first_mut() {
            *server = format!(r"\\{server}");
        }
    }
    // 1 px borders, 14 px padding each side, the 14 px drive glyph and its 6 px gap.
    let room = width - 2.0 - 28.0 - 20.0;
    if parts.len() > 2 && crumbs_width(&parts) > room {
        parts.insert(1, "…".into());
        while parts.len() > 3 && crumbs_width(&parts) > room {
            parts.remove(2);
        }
    }
    parts
}

/// The folder beside `name` in a row of a list `width` px wide, with or without the panel's
/// Ctrl+N column: the whole folder when it fits in the room the name leaves, else elided in the
/// middle to that room. A long name still leaves the folder a third of the row.
pub fn fit_detail(detail: &str, name: &str, width: f32, keys: bool) -> String {
    // 1 px borders, 14 px padding each side, the 16 px icon, and an 8 px gap after it and
    // after the name; the keys column with its gap is about 60 px.
    let content = width - 2.0 - 28.0 - 16.0 - 16.0 - if keys { 60.0 } else { 0.0 };
    let room = (content - text_width(name, NAME_SIZE)).max(content / 3.0);
    let full = text_width(detail, DETAIL_SIZE);
    if full <= room {
        return detail.to_owned();
    }
    let per_char = full / detail.chars().count() as f32;
    crate::elide_middle(detail, (room / per_char) as usize)
}

/// The search row's buttons, from the right end of the row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    History,
    Tools,
}

/// Which button of the collapsed bar is under this point, in logical px from the window's
/// top-left corner. Mirrors bar.slint: a 1 px border, 4 px right padding, two 28 px buttons 8 px
/// apart, centred in the 36 px row.
pub fn button_at(x: f32, y: f32) -> Option<Button> {
    const SIZE: f32 = 28.0;
    let top = 1.0 + (BOX_HEIGHT - 2.0 - SIZE) / 2.0;
    if !(top..=top + SIZE).contains(&y) {
        return None;
    }
    let tools = WIDTH - 1.0 - 4.0 - SIZE;
    let history = tools - 8.0 - SIZE;
    if (tools..=tools + SIZE).contains(&x) {
        Some(Button::Tools)
    } else if (history..=history + SIZE).contains(&x) {
        Some(Button::History)
    } else {
        None
    }
}

/// Holds the latest pending search for each surface.
#[derive(Default, Debug)]
pub struct Pending {
    bar: Option<SearchRequest>,
    launcher: Option<SearchRequest>,
}

impl Pending {
    /// Replaces the pending search for the request's surface.
    pub fn push(&mut self, request: SearchRequest) {
        match request.surface {
            Surface::Bar => self.bar = Some(request),
            Surface::Launcher => self.launcher = Some(request),
        }
    }

    /// Takes the next pending search, prioritizing the bar.
    pub fn take_next(&mut self) -> Option<SearchRequest> {
        self.bar.take().or_else(|| self.launcher.take())
    }

    /// Checks whether the surface has a pending search.
    pub fn has(&self, surface: Surface) -> bool {
        match surface {
            Surface::Bar => self.bar.is_some(),
            Surface::Launcher => self.launcher.is_some(),
        }
    }

    /// Checks whether both surfaces have no pending search.
    pub fn is_empty(&self) -> bool {
        self.bar.is_none() && self.launcher.is_none()
    }
}

/// Orders items by their window's place in `z_order` (top-level windows, topmost first), so the
/// most recently active comes first. Windows `z_order` leaves out go last, in their given order.
pub fn sort_by_z_order<T>(items: &mut [T], window: impl Fn(&T) -> isize, z_order: &[isize]) {
    items.sort_by_key(|item| {
        z_order
            .iter()
            .position(|&w| w == window(item))
            .unwrap_or(usize::MAX)
    });
}

/// Converts an Explorer file URL to a Windows path.
pub fn file_url_to_path(url: &str) -> Option<String> {
    let (scheme, path) = url.split_once(':')?;
    if !scheme.eq_ignore_ascii_case("file") {
        return None;
    }

    let path = path.strip_prefix("///").unwrap_or(path);
    if path.is_empty() {
        return None;
    }

    let mut decoded = Vec::with_capacity(path.len());
    let mut bytes = path.bytes();
    while let Some(byte) = bytes.next() {
        let byte = if byte == b'%' {
            let high = char::from(bytes.next()?).to_digit(16)?;
            let low = char::from(bytes.next()?).to_digit(16)?;
            (high * 16 + low) as u8
        } else {
            byte
        };
        decoded.push(byte);
    }

    let path = String::from_utf8(decoded).ok()?;
    let path = match path.as_bytes() {
        [b'/', drive, b':', ..] if drive.is_ascii_alphabetic() => &path[1..],
        _ => &path,
    };
    Some(path.replace('/', "\\"))
}

/// Formats the folder label for the quick switch list.
pub fn quick_switch_name(location_name: &str) -> String {
    format!("{location_name} (File Explorer)")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_height_accounts_for_rows_headers_and_hint() {
        // Rows bring the folder path strip; the hint alone does not.
        assert_eq!(list_height(2, 1, false), 130.0);
        assert_eq!(list_height(2, 1, true), 130.0);
        assert_eq!(list_height(0, 1, true), 41.0);
        assert_eq!(list_height(0, 1, false), 0.0);
    }

    #[test]
    fn the_folder_path_strip_splits_the_folder_and_drops_middle_folders_to_fit() {
        assert_eq!(
            crumbs(r"C:\Users\Admin\Documents\iCare\Grand Text\SAMNANG4.jpg", WIDTH),
            ["C:", "Users", "Admin", "Documents", "iCare", "Grand Text"]
        );
        assert_eq!(crumbs(r"D:\Samnang", WIDTH), ["D:"]);
        assert_eq!(crumbs(r"\\nas\share\photos\a.png", WIDTH), [r"\\nas", "share", "photos"]);
        let deep = r"D:\Samnang\[01] Project\Chinese New Year Promotion iCareBenefit\Product png\Extra Long Folder Name Here\Final\x.png";
        let fit = crumbs(deep, WIDTH);
        assert_eq!(fit.first().map(String::as_str), Some("D:"));
        assert_eq!(fit[1], "…");
        assert_eq!(fit.last().map(String::as_str), Some("Final"));
        assert!(crumbs_width(&fit) <= WIDTH - 50.0);
        assert!(fit.len() > 3, "keeps every folder that fits: {fit:?}");
    }

    #[test]
    fn window_height_includes_the_list_only_when_open() {
        assert_eq!(window_height(1, 1, false, true), 136.0);
        assert_eq!(window_height(1, 1, false, false), BOX_HEIGHT);
        assert_eq!(window_height(0, 0, false, true), BOX_HEIGHT);
        assert_eq!(window_height(0, 0, true, true), 79.0);
    }

    #[test]
    fn the_search_row_docks_under_the_window_or_inside_its_bottom_edge() {
        assert_eq!(row_y(600, 38, 0, 1040), 600);
        assert_eq!(row_y(1002, 38, 0, 1040), 1002);
        // A maximised window reaches the taskbar: the row goes 8 px inside its bottom edge.
        assert_eq!(row_y(1040, 38, 0, 1040), 994);
        assert_eq!(row_y(20, 38, 30, 40), 30);
    }

    #[test]
    fn the_list_opens_below_the_search_row_when_it_fits() {
        assert_eq!(
            list_side(600, 38, 300, 0, 1040),
            ListSide {
                above: false,
                y: 600
            }
        );
        assert_eq!(
            list_side(994, 38, 0, 0, 1040),
            ListSide {
                above: false,
                y: 994
            }
        );
    }

    #[test]
    fn the_list_opens_above_the_search_row_when_there_is_no_room_below() {
        // The row keeps its place: the window starts the list's height above it.
        assert_eq!(
            list_side(994, 38, 300, 0, 1040),
            ListSide {
                above: true,
                y: 694
            }
        );
    }

    #[test]
    fn with_no_room_on_either_side_the_list_takes_the_roomier_one_inside_the_work_area() {
        // 400 px work area, 300 px list. Row at 150: 212 px below, 150 above.
        assert_eq!(
            list_side(150, 38, 300, 0, 400),
            ListSide {
                above: false,
                y: 62
            }
        );
        // Row at 250: 112 px below, 250 above.
        assert_eq!(
            list_side(250, 38, 300, 0, 400),
            ListSide { above: true, y: 0 }
        );
    }

    #[test]
    fn button_at_finds_the_history_and_tools_buttons_only() {
        assert_eq!(button_at(501.0, 19.0), Some(Button::Tools));
        assert_eq!(button_at(487.0, 5.0), Some(Button::Tools));
        assert_eq!(button_at(465.0, 19.0), Some(Button::History));
        assert_eq!(button_at(451.0, 33.0), Some(Button::History));
        // The search box, the gap between the buttons, the border and the row's edges.
        assert_eq!(button_at(200.0, 19.0), None);
        assert_eq!(button_at(483.0, 19.0), None);
        assert_eq!(button_at(518.0, 19.0), None);
        assert_eq!(button_at(501.0, 2.0), None);
        assert_eq!(button_at(501.0, 36.0), None);
    }

    #[test]
    fn a_folder_that_fits_shows_whole_and_a_long_one_keeps_its_ends() {
        let folder = r"C:\Users\Admin\Documents\iCare\Grand Text";
        assert_eq!(fit_detail(folder, "SAMNANG4.jpg", WIDTH, false), folder);
        let deep = r"C:\Users\Admin\Documents\Clients\iCare\2026\Promotions\Khmer New Year\Grand Text";
        let short = fit_detail(deep, "SAMNANG4.jpg", WIDTH, false);
        assert!(short.starts_with(r"C:\Users\Admin") && short.ends_with(r"...\Grand Text"));
        // The panel's keys column and a long name leave less room, never under a third.
        let panel = fit_detail(deep, "SAMNANG4.jpg", 440.0, true);
        let long = fit_detail(deep, &"empty-room-with-ample-space ".repeat(4), WIDTH, false);
        assert!(panel.chars().count() < short.chars().count());
        assert!(long.chars().count() >= 20 && long.ends_with("Grand Text"));
    }

    #[test]
    fn pending_replaces_old_requests_and_takes_the_bar_first() {
        let launcher = SearchRequest {
            surface: Surface::Launcher,
            query: "launcher".into(),
            meaning: true,
        };
        let old_bar = SearchRequest {
            surface: Surface::Bar,
            query: "old".into(),
            meaning: false,
        };
        let new_bar = SearchRequest {
            query: "new".into(),
            ..old_bar.clone()
        };

        let mut pending = Pending::default();
        assert!(pending.is_empty());
        pending.push(launcher.clone());
        assert!(!pending.has(Surface::Bar));
        pending.push(old_bar);
        pending.push(new_bar.clone());
        assert!(pending.has(Surface::Bar));
        assert!(pending.has(Surface::Launcher));
        assert!(!pending.is_empty());

        assert_eq!(pending.take_next(), Some(new_bar));
        assert!(!pending.has(Surface::Bar));
        assert_eq!(pending.take_next(), Some(launcher));
        assert!(!pending.has(Surface::Launcher));
        assert_eq!(pending.take_next(), None);
        assert!(pending.is_empty());
    }

    #[test]
    fn z_order_puts_the_most_recently_active_window_first() {
        // Created in the order 10, 20, 30, 40; 30 was used last, then 10; 40 is not listed.
        let mut folders = [(10, "a"), (20, "b"), (30, "c"), (40, "d")];
        sort_by_z_order(&mut folders, |f| f.0, &[99, 30, 7, 10, 20]);
        assert_eq!(folders.map(|f| f.1), ["c", "a", "b", "d"]);
    }

    #[test]
    fn file_urls_convert_to_windows_paths() {
        for (url, path) in [
            (
                "file:///C:/Users/A%20B/Downloads",
                r"C:\Users\A B\Downloads",
            ),
            ("file://server/share/x", r"\\server\share\x"),
            ("FILE:///C:/", "C:\\"),
            ("file:///C:/%E1%9E%80", r"C:\ក"),
        ] {
            assert_eq!(file_url_to_path(url).as_deref(), Some(path), "{url}");
        }
    }

    #[test]
    fn empty_non_file_and_invalid_utf8_urls_are_rejected() {
        for url in [
            "",
            "file:",
            "file:///",
            "https://example.com",
            "file:///C:/%FF",
        ] {
            assert_eq!(file_url_to_path(url), None, "{url}");
        }
    }

    #[test]
    fn quick_switch_name_identifies_file_explorer() {
        assert_eq!(quick_switch_name("Downloads"), "Downloads (File Explorer)");
    }
}
