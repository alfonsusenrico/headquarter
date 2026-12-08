//! Links in a terminal (add-terminal-links, fix-terminal-file-links-and-osc8-replay):
//! a link an agent marked up (OSC 8), or a plain `http(s)` / local `file://` address in
//! the text, across the lines the terminal wrapped. Phone and remote sessions use
//! [`LinkPolicy::WebOnly`]; local desktop sessions use [`LinkPolicy::WebAndLocalFile`],
//! opening regular documents/code/folders with the OS default handler and revealing
//! application bundles, installers, or executable binaries in the file manager instead of
//! executing them.

use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::Term;
use alacritty_terminal::term::cell::{Cell, Hyperlink};
use alacritty_terminal::term::search::RegexSearch;

/// Alacritty's URL hint, for web addresses only: everything up to a space, a control
/// character, or a character that rarely belongs to an address.
const WEB_ADDRESS: &str = "https?://[^\u{0000}-\u{001F}\u{007F}-\u{009F}<>\"\\s{-}\\^⟨⟩`\\\\]+";
/// Plain-text web and `file://` addresses for local desktop sessions.
const LOCAL_ADDRESS: &str =
    "(?:https?|file)://[^\u{0000}-\u{001F}\u{007F}-\u{009F}<>\"\\s{-}\\^⟨⟩`\\\\]+";

/// Which link targets are clickable in a terminal view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkPolicy<'a> {
    /// Web links (`http://`, `https://`) only: used on the phone and remote desktop sessions.
    WebOnly,
    /// Web links plus local `file://` links: used on local desktop sessions.
    WebAndLocalFile { local_host: Option<&'a str> },
}

/// A parsed local `file:` URI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedFileUri {
    pub path: PathBuf,
    pub line: Option<u32>,
}

/// Safe local action for a clicked `file:` link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileAction {
    /// Open a document, media file, source file, or regular folder in its default app.
    Open(PathBuf),
    /// Reveal an application bundle, installer, or executable binary in Finder / file
    /// manager instead of executing it.
    Reveal(PathBuf),
}

/// Why a clicked `file:` link could not be resolved locally.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileLinkError {
    InvalidUri,
    NotFound,
}

/// A link in the grid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    /// Marked up by the agent: every cell carrying its address, wherever it wrapped;
    /// agents may close and reopen a link on each row they wrap it over.
    Marked(Hyperlink),
    /// Found in the text: the address and the cells it spans.
    Plain {
        address: String,
        cells: RangeInclusive<Point>,
    },
}

impl Link {
    pub fn address(&self) -> &str {
        match self {
            Link::Marked(hyperlink) => hyperlink.uri(),
            Link::Plain { address, .. } => address,
        }
    }

    pub fn is_file(&self) -> bool {
        self.address().len() >= 5 && self.address()[..5].eq_ignore_ascii_case("file:")
    }

    /// Whether `cell`, at `point`, is part of this link.
    pub fn covers(&self, point: Point, cell: &Cell) -> bool {
        match self {
            Link::Marked(hyperlink) => cell
                .hyperlink()
                .is_some_and(|other| other.uri() == hyperlink.uri()),
            Link::Plain { cells, .. } => cells.contains(&point),
        }
    }
}

pub struct LinkFinder {
    web_address: RegexSearch,
    local_address: RegexSearch,
}

impl LinkFinder {
    pub fn new() -> LinkFinder {
        LinkFinder {
            web_address: RegexSearch::new(WEB_ADDRESS).expect("the web address pattern compiles"),
            local_address: RegexSearch::new(LOCAL_ADDRESS)
                .expect("the local address pattern compiles"),
        }
    }

    /// The link at a grid point, if it is a web address (`LinkPolicy::WebOnly`).
    pub fn at<T>(&mut self, term: &Term<T>, point: Point) -> Option<Link> {
        self.at_with(term, point, LinkPolicy::WebOnly)
    }

    /// The link at a grid point allowed by `policy`.
    pub fn at_with<T>(
        &mut self,
        term: &Term<T>,
        point: Point,
        policy: LinkPolicy<'_>,
    ) -> Option<Link> {
        if point.line < term.topmost_line()
            || point.line > term.bottommost_line()
            || point.column.0 >= term.columns()
        {
            return None;
        }
        if let Some(hyperlink) = term.grid()[point].hyperlink() {
            return opens_with(hyperlink.uri(), policy).then_some(Link::Marked(hyperlink));
        }
        let regex = match policy {
            LinkPolicy::WebOnly => &mut self.web_address,
            LinkPolicy::WebAndLocalFile { .. } => &mut self.local_address,
        };
        let end = term.line_search_right(point);
        let mut from = term.line_search_left(point);
        while let Some(found) = term.regex_search_right(regex, from, end) {
            let (start, last) = (*found.start(), *found.end());
            if point < start {
                return None;
            }
            if point <= last {
                let text = term.bounds_to_string(start, last);
                let address = trim_address(&text);
                let trimmed = text.chars().count() - address.chars().count();
                let last = step_back(term, last, trimmed);
                return (point <= last && opens_with(address, policy)).then(|| Link::Plain {
                    address: address.to_owned(),
                    cells: start..=last,
                });
            }
            from = step_forward(term, last);
            if from <= last {
                return None;
            }
        }
        None
    }
}

impl Default for LinkFinder {
    fn default() -> Self {
        Self::new()
    }
}

fn opens_with(address: &str, policy: LinkPolicy<'_>) -> bool {
    if is_web_address(address) {
        return true;
    }
    match policy {
        LinkPolicy::WebOnly => false,
        LinkPolicy::WebAndLocalFile { local_host } => parse_file_uri(address, local_host).is_some(),
    }
}

/// Whether `address` is a non-empty `http://` or `https://` URL.
pub fn is_web_address(address: &str) -> bool {
    let lower = address.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"));
    rest.is_some_and(|rest| !rest.is_empty())
}

/// Parses a `file:` URI into a local path and optional line/column target.
///
/// Accepts `file:///abs/path`, `file://localhost/abs/path`, `file://<local_host>/abs/path`,
/// and relative `file:rel/path`. Rejects remote authorities (other hostnames), NUL bytes,
/// and invalid UTF-8 percent escapes. Strips `#fragment` (extracting `#L12` / `#L12-L20`
/// line numbers) and `?query`.
pub fn parse_file_uri(uri: &str, local_host: Option<&str>) -> Option<ParsedFileUri> {
    if uri.len() < 5 || !uri[..5].eq_ignore_ascii_case("file:") {
        return None;
    }
    let after_scheme = &uri[5..];
    let (before_frag, fragment) = match after_scheme.split_once('#') {
        Some((head, frag)) => (head, Some(frag)),
        None => (after_scheme, None),
    };
    let (before_query, _) = match before_frag.split_once('?') {
        Some((head, query)) => (head, Some(query)),
        None => (before_frag, None),
    };
    let line = fragment.and_then(parse_fragment_line);

    let decoded = if let Some(rest) = before_query.strip_prefix("//") {
        let slash = rest.find('/')?;
        let authority = &rest[..slash];
        if !authority_is_local(authority, local_host) {
            return None;
        }
        let raw_path = &rest[slash..];
        #[cfg_attr(not(windows), allow(unused_mut))]
        let mut decoded = percent_decode(raw_path)?;
        #[cfg(windows)]
        if is_windows_drive_slash_path(&decoded) {
            decoded.remove(0);
        }
        if decoded.is_empty() || !Path::new(&decoded).is_absolute() {
            return None;
        }
        decoded
    } else {
        let decoded = percent_decode(before_query)?;
        if decoded.is_empty() {
            return None;
        }
        decoded
    };

    Some(ParsedFileUri {
        path: PathBuf::from(decoded),
        line,
    })
}

/// Resolves a local `file:` URI to an existing canonical path and decides whether it is
/// safe to open directly or must be revealed in Finder / file manager instead.
pub fn resolve_local_file(
    uri: &str,
    cwd: Option<&Path>,
    local_host: Option<&str>,
) -> Result<FileAction, FileLinkError> {
    let parsed = parse_file_uri(uri, local_host).ok_or(FileLinkError::InvalidUri)?;
    let candidate = if parsed.path.is_absolute() {
        parsed.path
    } else if let Some(cwd) = cwd {
        cwd.join(&parsed.path)
    } else {
        return Err(FileLinkError::NotFound);
    };

    let existing = locate_existing_path(&candidate).ok_or(FileLinkError::NotFound)?;
    let canonical =
        clean_canonical(std::fs::canonicalize(&existing).map_err(|_| FileLinkError::NotFound)?);

    if should_reveal_instead_of_open(&existing, &canonical) {
        Ok(FileAction::Reveal(canonical))
    } else {
        Ok(FileAction::Open(canonical))
    }
}

fn clean_canonical(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    if let Some(text) = path.to_str()
        && let Some(stripped) = text.strip_prefix(r"\\?\")
        && !stripped.starts_with("UNC\\")
    {
        return PathBuf::from(stripped);
    }
    path
}

/// Human-friendly preview string for a hovered link: web URLs stay verbatim, while local
/// `file:` links display their decoded path with `home` shortened to `~`.
pub fn display_preview(address: &str, home: Option<&Path>, local_host: Option<&str>) -> String {
    let Some(parsed) = parse_file_uri(address, local_host) else {
        return address.to_owned();
    };
    let mut text = if let Some(home) = home
        && let Ok(relative) = parsed.path.strip_prefix(home)
    {
        if relative.as_os_str().is_empty() {
            "~".to_owned()
        } else {
            format!("~/{}", relative.display())
        }
    } else {
        parsed.path.display().to_string()
    };
    if let Some(line) = parsed.line {
        text.push_str(&format!(":{line}"));
    }
    text
}

fn authority_is_local(authority: &str, local_host: Option<&str>) -> bool {
    if authority.is_empty() || authority.eq_ignore_ascii_case("localhost") {
        return true;
    }
    let Some(local) = local_host.filter(|host| !host.is_empty()) else {
        return false;
    };
    fn strip_local(host: &str) -> &str {
        host.strip_suffix(".local")
            .or_else(|| host.strip_suffix(".LOCAL"))
            .unwrap_or(host)
    }
    authority.eq_ignore_ascii_case(local)
        || strip_local(authority).eq_ignore_ascii_case(strip_local(local))
}

fn parse_fragment_line(fragment: &str) -> Option<u32> {
    let digits = fragment
        .strip_prefix('L')
        .or_else(|| fragment.strip_prefix('l'))
        .unwrap_or(fragment);
    let first = digits
        .split(['-', ',', ':'])
        .next()
        .filter(|part| !part.is_empty())?;
    first.parse::<u32>().ok().filter(|line| *line > 0)
}

#[cfg(windows)]
fn is_windows_drive_slash_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 3 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && bytes[2] == b':'
}

fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == 0 {
            return None;
        }
        if byte == b'%'
            && index + 2 < bytes.len()
            && let (Some(hi), Some(lo)) =
                (hex_nibble(bytes[index + 1]), hex_nibble(bytes[index + 2]))
        {
            let decoded = (hi << 4) | lo;
            if decoded == 0 {
                return None;
            }
            out.push(decoded);
            index += 3;
        } else {
            out.push(byte);
            index += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Checks `path` first; when absent, strips trailing `:line` or `:line:col` suffixes that
/// compilers and agent CLIs sometimes attach inside `file://` URIs.
fn locate_existing_path(path: &Path) -> Option<PathBuf> {
    if std::fs::symlink_metadata(path).is_ok() {
        return Some(path.to_path_buf());
    }
    let text = path.to_str()?;
    let mut trimmed = text;
    for _ in 0..2 {
        let Some((head, tail)) = trimmed.rsplit_once(':') else {
            break;
        };
        if tail.is_empty() || !tail.bytes().all(|b| b.is_ascii_digit()) {
            break;
        }
        trimmed = head;
        let candidate = Path::new(trimmed);
        if std::fs::symlink_metadata(candidate).is_ok() {
            return Some(candidate.to_path_buf());
        }
    }
    None
}

fn should_reveal_instead_of_open(requested: &Path, canonical: &Path) -> bool {
    if has_launcher_extension(requested) || has_launcher_extension(canonical) {
        return true;
    }
    let Ok(meta) = std::fs::metadata(canonical) else {
        return true;
    };
    if meta.is_dir() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let executable = meta.permissions().mode() & 0o111 != 0;
        if executable && (canonical.extension().is_none() || is_native_binary(canonical)) {
            return true;
        }
    }
    false
}

fn has_launcher_extension(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|ext| ext.to_str()) else {
        return false;
    };
    let lower = ext.to_ascii_lowercase();
    let blocked_common = matches!(
        lower.as_str(),
        "app"
            | "pkg"
            | "mpkg"
            | "dmg"
            | "command"
            | "tool"
            | "workflow"
            | "action"
            | "scpt"
            | "scptd"
            | "applescript"
            | "osa"
            | "inetloc"
            | "webloc"
            | "terminal"
            | "prefpane"
            | "qlgenerator"
            | "kext"
            | "xpc"
            | "exe"
            | "bat"
            | "cmd"
            | "com"
            | "msi"
            | "msp"
            | "ps1"
            | "vbs"
            | "vbe"
            | "scr"
            | "pif"
            | "lnk"
            | "jar"
            | "jnlp"
            | "desktop"
            | "appimage"
            | "run"
    );
    if blocked_common {
        return true;
    }
    #[cfg(windows)]
    if matches!(lower.as_str(), "js" | "jse" | "wsf" | "wsh" | "hta") {
        return true;
    }
    false
}

#[cfg(unix)]
fn is_native_binary(path: &Path) -> bool {
    use std::io::Read;

    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 4];
    let Ok(read) = file.read(&mut magic) else {
        return false;
    };
    if read < 4 {
        return false;
    }
    matches!(
        magic,
        [0x7f, b'E', b'L', b'F']
            | [0xfe, 0xed, 0xfa, 0xce]
            | [0xfe, 0xed, 0xfa, 0xcf]
            | [0xce, 0xfa, 0xed, 0xfe]
            | [0xcf, 0xfa, 0xed, 0xfe]
            | [0xca, 0xfe, 0xba, 0xbe]
            | [0xbe, 0xba, 0xfe, 0xca]
    ) || magic.starts_with(b"MZ")
}

/// Drops what usually ends the sentence rather than the address: trailing punctuation,
/// quotes, and closing brackets without an opening one inside the address.
fn trim_address(text: &str) -> &str {
    let mut address = text;
    loop {
        let Some(last) = address.chars().last() else {
            return address;
        };
        let unmatched = |open: char| address.matches(open).count() < address.matches(last).count();
        let drop = match last {
            '.' | ',' | ':' | ';' | '!' | '?' | '\'' | '"' => true,
            ')' => unmatched('('),
            ']' => unmatched('['),
            _ => false,
        };
        if !drop {
            return address;
        }
        address = &address[..address.len() - last.len_utf8()];
    }
}

fn step_forward<T>(term: &Term<T>, point: Point) -> Point {
    if point.column.0 + 1 < term.columns() {
        Point::new(point.line, point.column + 1)
    } else {
        Point::new(point.line + 1, Column(0))
    }
}

fn step_back<T>(term: &Term<T>, mut point: Point, cells: usize) -> Point {
    for _ in 0..cells {
        point = if point.column.0 > 0 {
            Point::new(point.line, point.column - 1)
        } else {
            Point::new(point.line - 1i32, Column(term.columns() - 1))
        };
    }
    point
}

/// The grid point of a visible cell (row 0 is the top of the view).
pub fn view_point<T>(term: &Term<T>, row: usize, column: usize) -> Point {
    let offset = i32::try_from(term.grid().display_offset()).unwrap_or(0);
    Point::new(
        Line(i32::try_from(row).unwrap_or(0) - offset),
        Column(column),
    )
}

#[cfg(test)]
mod tests {
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::term::Config;
    use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};

    use super::*;

    struct Size {
        columns: usize,
    }

    impl Dimensions for Size {
        fn total_lines(&self) -> usize {
            6
        }

        fn screen_lines(&self) -> usize {
            6
        }

        fn columns(&self) -> usize {
            self.columns
        }
    }

    fn model(columns: usize, output: &[u8]) -> Term<VoidListener> {
        let mut term = Term::new(Config::default(), &Size { columns }, VoidListener);
        Processor::<StdSyncHandler>::new().advance(&mut term, output);
        term
    }

    fn address_at(term: &Term<VoidListener>, row: usize, column: usize) -> Option<String> {
        LinkFinder::new()
            .at(term, view_point(term, row, column))
            .map(|link| link.address().to_owned())
    }

    fn local_address_at(
        term: &Term<VoidListener>,
        row: usize,
        column: usize,
        local_host: Option<&str>,
    ) -> Option<String> {
        LinkFinder::new()
            .at_with(
                term,
                view_point(term, row, column),
                LinkPolicy::WebAndLocalFile { local_host },
            )
            .map(|link| link.address().to_owned())
    }

    #[test]
    fn a_plain_address_is_found_from_any_of_its_cells_and_not_beside_it() {
        let model = model(40, b"see https://example.com/a?b=1 now");
        assert_eq!(
            address_at(&model, 0, 4).as_deref(),
            Some("https://example.com/a?b=1")
        );
        assert_eq!(
            address_at(&model, 0, 28).as_deref(),
            Some("https://example.com/a?b=1")
        );
        assert_eq!(address_at(&model, 0, 2), None);
        assert_eq!(address_at(&model, 0, 30), None);
    }

    #[test]
    fn an_address_the_terminal_wrapped_is_one_link() {
        let model = model(20, b"go https://example.com/long/path ok");
        let whole = Some("https://example.com/long/path".to_owned());
        assert_eq!(address_at(&model, 0, 10), whole);
        assert_eq!(address_at(&model, 1, 3), whole);
    }

    #[test]
    fn sentence_punctuation_and_unmatched_brackets_stay_out() {
        let model = model(
            80,
            b"(see https://example.com/wiki/A_(b)). And https://x.io/p, then",
        );
        assert_eq!(
            address_at(&model, 0, 10).as_deref(),
            Some("https://example.com/wiki/A_(b)")
        );
        assert_eq!(address_at(&model, 0, 35), None, "the closing bracket");
        assert_eq!(address_at(&model, 0, 45).as_deref(), Some("https://x.io/p"));
    }

    #[test]
    fn a_marked_up_link_opens_its_full_address_from_every_row() {
        let model = model(
            20,
            b"\x1b]8;;https://example.com/full/address\x07docs\r\n  page\x1b]8;;\x07 end",
        );
        let whole = Some("https://example.com/full/address".to_owned());
        assert_eq!(address_at(&model, 0, 1), whole);
        assert_eq!(address_at(&model, 1, 3), whole);
        assert_eq!(address_at(&model, 1, 8), None);
    }

    #[test]
    fn web_only_policy_rejects_file_and_ftp_links() {
        let model = model(
            40,
            b"\x1b]8;;file:///Applications/Calculator.app\x07calc\x1b]8;;\x07 ftp://x.io",
        );
        assert_eq!(address_at(&model, 0, 1), None);
        assert_eq!(address_at(&model, 0, 7), None);
    }

    #[test]
    fn local_policy_matches_osc8_and_plain_file_links_and_rejects_remote_hosts() {
        #[cfg(windows)]
        let (osc8_uri, plain_uri) = (
            "file:///C:/tmp/demo%20deck.pdf#L12",
            "file:///C:/tmp/plain.mp4",
        );
        #[cfg(not(windows))]
        let (osc8_uri, plain_uri) = ("file:///tmp/demo%20deck.pdf#L12", "file:///tmp/plain.mp4");
        let output = format!(
            "\x1b]8;;{osc8_uri}\x1b\\Product\x1b]8;;\x1b\\ \
             \x1b]8;;file://other-box/etc/hosts\x1b\\remote\x1b]8;;\x1b\\ \
             {plain_uri}"
        );
        let model = model(80, output.as_bytes());
        assert_eq!(
            local_address_at(&model, 0, 2, Some("my-mac.local")).as_deref(),
            Some(osc8_uri)
        );
        assert_eq!(
            local_address_at(&model, 0, 10, Some("my-mac.local")),
            None,
            "remote file:// authority is rejected"
        );
        assert_eq!(
            local_address_at(&model, 0, 20, Some("my-mac.local")).as_deref(),
            Some(plain_uri)
        );
    }

    #[test]
    fn parse_file_uri_handles_percent_encoding_fragments_and_local_hostnames() {
        #[cfg(windows)]
        {
            let parsed =
                parse_file_uri("file:///C:/Users/me/My%20File.py#L42-L50", None).expect("parsed");
            assert_eq!(parsed.path, PathBuf::from("C:/Users/me/My File.py"));
            assert_eq!(parsed.line, Some(42));

            let host = parse_file_uri("file://DESKTOP-01/C:/tmp/a.pdf", Some("desktop-01"))
                .expect("matching host");
            assert_eq!(host.path, PathBuf::from("C:/tmp/a.pdf"));
            assert_eq!(
                parse_file_uri("file://other-host/C:/tmp/a.pdf", Some("desktop-01")),
                None
            );
            assert_eq!(parse_file_uri("file:///C:/tmp/bad%00name", None), None);
        }
        #[cfg(not(windows))]
        {
            let parsed =
                parse_file_uri("file:///Users/me/My%20File.py#L42-L50", None).expect("parsed");
            assert_eq!(parsed.path, PathBuf::from("/Users/me/My File.py"));
            assert_eq!(parsed.line, Some(42));

            let host = parse_file_uri("file://Enricos-Mac.local/tmp/a.pdf", Some("enricos-mac"))
                .expect("matching host");
            assert_eq!(host.path, PathBuf::from("/tmp/a.pdf"));

            assert_eq!(
                parse_file_uri("file://other-host/tmp/a.pdf", Some("enricos-mac")),
                None
            );
            assert_eq!(parse_file_uri("file:///tmp/bad%00name", None), None);
            assert_eq!(
                parse_file_uri("file:///tmp/100%_done.png", None).map(|p| p.path),
                Some(PathBuf::from("/tmp/100%_done.png"))
            );
        }
        #[cfg(not(windows))]
        assert_eq!(
            display_preview(
                "file:///Users/me/proj/notes.md#L10-L20",
                Some(Path::new("/Users/me")),
                None,
            ),
            "~/proj/notes.md:10"
        );
        #[cfg(windows)]
        assert_eq!(
            display_preview(
                "file:///C:/Users/me/proj/notes.md#L10-L20",
                Some(Path::new("C:/Users/me")),
                None,
            ),
            "~/proj/notes.md:10"
        );
    }

    #[cfg(unix)]
    #[test]
    fn resolve_local_file_opens_safe_files_and_reveals_apps_binaries_and_symlinks() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let root = std::env::temp_dir().join(format!("hq-links-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();

        let pdf = root.join("Deck Final.pdf");
        std::fs::write(&pdf, b"%PDF-1.4").unwrap();
        let py = root.join("markup.py");
        std::fs::write(&py, b"#!/usr/bin/env python3\nprint('hi')\n").unwrap();
        std::fs::set_permissions(&py, std::fs::Permissions::from_mode(0o755)).unwrap();

        let app_bundle = root.join("Fake.app");
        std::fs::create_dir_all(&app_bundle).unwrap();
        let sneaky_link = root.join("looks-safe.pdf");
        symlink(&app_bundle, &sneaky_link).unwrap();

        let extless_exec = root.join("run-me");
        std::fs::write(&extless_exec, b"#!/bin/sh\necho hi\n").unwrap();
        std::fs::set_permissions(&extless_exec, std::fs::Permissions::from_mode(0o755)).unwrap();

        let binary_with_ext = root.join("tool.bin");
        std::fs::write(&binary_with_ext, b"\x7fELF\x02\x01\x01\x00").unwrap();
        std::fs::set_permissions(&binary_with_ext, std::fs::Permissions::from_mode(0o755)).unwrap();

        let uri = |p: &Path| format!("file://{}", p.to_str().unwrap().replace(' ', "%20"));

        assert_eq!(
            resolve_local_file(&format!("{}#L10-L20", uri(&pdf)), None, None),
            Ok(FileAction::Open(std::fs::canonicalize(&pdf).unwrap()))
        );
        assert_eq!(
            resolve_local_file(&format!("{}:42:5", uri(&py)), None, None),
            Ok(FileAction::Open(std::fs::canonicalize(&py).unwrap())),
            "executable .py source file with :line:col opens in editor"
        );
        assert_eq!(
            resolve_local_file(&uri(&app_bundle), None, None),
            Ok(FileAction::Reveal(
                std::fs::canonicalize(&app_bundle).unwrap()
            )),
            ".app bundle reveals in Finder instead of launching"
        );
        assert_eq!(
            resolve_local_file(&format!("{}/", uri(&app_bundle)), None, None),
            Ok(FileAction::Reveal(
                std::fs::canonicalize(&app_bundle).unwrap()
            )),
            ".app bundle with trailing slash still reveals"
        );
        assert_eq!(
            resolve_local_file(&uri(&sneaky_link), None, None),
            Ok(FileAction::Reveal(
                std::fs::canonicalize(&app_bundle).unwrap()
            )),
            "symlink to .app reveals instead of launching"
        );
        assert_eq!(
            resolve_local_file(&uri(&extless_exec), None, None),
            Ok(FileAction::Reveal(
                std::fs::canonicalize(&extless_exec).unwrap()
            )),
            "extensionless +x file reveals instead of executing"
        );
        assert_eq!(
            resolve_local_file(&uri(&binary_with_ext), None, None),
            Ok(FileAction::Reveal(
                std::fs::canonicalize(&binary_with_ext).unwrap()
            )),
            "ELF binary reveals instead of executing"
        );
        assert_eq!(
            resolve_local_file(&uri(&root.join("missing.pdf")), None, None),
            Err(FileLinkError::NotFound)
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn trimming() {
        assert_eq!(trim_address("https://a.io/x)."), "https://a.io/x");
        assert_eq!(trim_address("https://a.io/(x)"), "https://a.io/(x)");
        assert_eq!(trim_address("https://a.io/\"'"), "https://a.io/");
    }
}
