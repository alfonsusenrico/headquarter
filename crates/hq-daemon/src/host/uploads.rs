//! Images and other files sent to a session (add-image-upload, send-files-from-phone): saved
//! under the data folder in a folder per session, readable by the owner only, and deleted
//! with the session or 7 days after they arrived. Images are checked by their first bytes.
//! The log never names an upload or its path.

use std::collections::HashSet;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

use hq_protocol::file::{FILE_TOO_LARGE, MAX_FILE_BYTES};
use hq_protocol::image::{ImageKind as Kind, MAX_IMAGE_BYTES};
use hq_protocol::{ErrorCode, Response};

use hq_signals::now_ms;

use super::{Host, OpResult, fail, lock};

/// How long an upload is kept while its session stays in the sidebar (owner, 2026-11-06).
pub const KEPT_FOR: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// How often the host deletes what is past keeping.
pub const SWEEP_EVERY: Duration = Duration::from_secs(60 * 60);
/// A partial file left by a host that stopped mid-upload is deleted after this long.
const PART_KEPT_FOR: Duration = Duration::from_secs(60 * 60);
const PART: &str = "part";

/// The longest name a sent file keeps, in bytes; file systems stop at 255.
const NAME_BYTES: usize = 200;
/// The longest ending of a name that counts as its extension, in bytes.
const EXTENSION_BYTES: usize = 20;

/// Uploads saved by this host process, so two in one millisecond get their own names.
static SAVED: AtomicU64 = AtomicU64::new(0);

/// What a client sends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    /// Read by the agents as an attachment: its format is checked.
    Image,
    /// Any other file, under its cleaned name, never opened here.
    File { name: String },
}

impl What {
    /// A file under the name its sender gave, made safe to save and to type.
    pub fn file(name: &str) -> What {
        What::File {
            name: clean_name(name),
        }
    }

    /// The word the log and the owner read.
    fn word(&self) -> &'static str {
        match self {
            What::Image => "image",
            What::File { .. } => "file",
        }
    }

    fn largest(&self) -> u64 {
        match self {
            What::Image => MAX_IMAGE_BYTES,
            What::File { .. } => MAX_FILE_BYTES,
        }
    }
}

/// A sender's file name as the host saves it: only the last path part, so it cannot leave the
/// session's folder, and nothing that acts on a terminal, since the path is typed into one
/// (send-files-from-phone D3).
fn clean_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let shown: String = last.chars().filter(|c| !acts_on_text(*c)).collect();
    let name = shown
        .trim_start_matches(|c: char| c == '.' || c.is_whitespace())
        .trim_end();
    if name.is_empty() {
        return "file".to_owned();
    }
    if name.len() <= NAME_BYTES {
        return name.to_owned();
    }
    let extension = name
        .rfind('.')
        .map(|dot| &name[dot..])
        .filter(|extension| extension.len() <= EXTENSION_BYTES)
        .unwrap_or_default();
    let mut end = NAME_BYTES - extension.len();
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{extension}", &name[..end])
}

/// Control characters, line separators, and marks that reorder the text around them.
fn acts_on_text(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{2028}' | '\u{2029}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// Why an upload was not saved. Each says what the owner can do.
#[derive(Debug)]
pub enum Refusal {
    TooLarge(What),
    NotAnImage,
    /// More bytes than announced.
    TooMuch,
    Storage(std::io::Error),
}

impl Refusal {
    pub fn message(&self) -> String {
        match self {
            Refusal::TooLarge(What::Image) => "The image is larger than 10 MB".to_owned(),
            Refusal::TooLarge(What::File { .. }) => FILE_TOO_LARGE.to_owned(),
            Refusal::NotAnImage => "Only PNG, JPEG, GIF or WebP images can be sent".to_owned(),
            Refusal::TooMuch => "More bytes arrived than were announced".to_owned(),
            Refusal::Storage(error) => format!("It could not be saved: {error}"),
        }
    }

    /// The reason as the log names it.
    pub fn reason(&self) -> &'static str {
        match self {
            Refusal::TooLarge(_) => "size",
            Refusal::NotAnImage => "kind",
            Refusal::TooMuch => "too much",
            Refusal::Storage(_) => "storage",
        }
    }
}

/// One upload arriving: written to a `.part` file, renamed once whole and checked. Dropped
/// before that, the partial file is removed (D2).
pub struct Upload {
    what: What,
    session: String,
    folder: PathBuf,
    part: PathBuf,
    file: Option<File>,
    remaining: u64,
    size: u64,
    head: Vec<u8>,
}

/// What `Upload::write` leaves to do.
#[derive(Debug, PartialEq, Eq)]
pub enum Progress {
    More,
    Whole,
}

impl Upload {
    /// Starts an upload of `size` bytes for the session with index id `session` (never a
    /// client's own reference: the id names the folder).
    pub fn start(
        root: &Path,
        session: &str,
        what: What,
        size: u64,
        now_ms: u64,
    ) -> Result<Upload, Refusal> {
        if size > what.largest() {
            return Err(Refusal::TooLarge(what));
        }
        if size == 0 && what == What::Image {
            return Err(Refusal::NotAnImage);
        }
        let folder = root.join(session);
        private_folder(root).map_err(Refusal::Storage)?;
        private_folder(&folder).map_err(Refusal::Storage)?;
        let count = SAVED.fetch_add(1, Ordering::Relaxed);
        let part = folder.join(format!("{now_ms}-{count}.{PART}"));
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&part)
            .map_err(Refusal::Storage)?;
        Ok(Upload {
            what,
            session: session.to_owned(),
            folder,
            part,
            file: Some(file),
            remaining: size,
            size,
            head: Vec::with_capacity(12),
        })
    }

    /// The index id of the session the upload is for.
    pub fn session(&self) -> &str {
        &self.session
    }

    /// Writes the next bytes; `Whole` once the announced size has arrived.
    pub fn write(&mut self, bytes: &[u8]) -> Result<Progress, Refusal> {
        let length = bytes.len() as u64;
        if length > self.remaining {
            return Err(Refusal::TooMuch);
        }
        if self.head.len() < 12 {
            let wanted = (12 - self.head.len()).min(bytes.len());
            self.head.extend_from_slice(&bytes[..wanted]);
        }
        let Some(file) = self.file.as_mut() else {
            return Err(Refusal::TooMuch);
        };
        file.write_all(bytes).map_err(Refusal::Storage)?;
        self.remaining -= length;
        Ok(if self.remaining == 0 {
            Progress::Whole
        } else {
            Progress::More
        })
    }

    /// Checks a whole image's format, and gives the upload its final name.
    pub fn finish(mut self) -> Result<Saved, Refusal> {
        let Some(stem) = self.part.file_stem().map(PathBuf::from) else {
            return Err(Refusal::TooMuch);
        };
        let (path, kind) = match &self.what {
            What::Image => {
                let kind = Kind::of(&self.head).ok_or(Refusal::NotAnImage)?;
                let name = stem.with_extension(kind.extension());
                (self.folder.join(name), Some(kind))
            }
            // A folder of its own keeps the name the owner knows, and two of one name apart.
            What::File { name } => {
                let own = self.folder.join(stem);
                private_folder(&own).map_err(Refusal::Storage)?;
                (own.join(name), None)
            }
        };
        let Some(file) = self.file.take() else {
            return Err(Refusal::TooMuch);
        };
        file.sync_all().map_err(Refusal::Storage)?;
        drop(file);
        std::fs::rename(&self.part, &path).map_err(Refusal::Storage)?;
        Ok(Saved {
            path,
            kind,
            bytes: self.size,
        })
    }
}

impl Drop for Upload {
    fn drop(&mut self) {
        // Renamed when finished; otherwise the partial file goes.
        let _ = std::fs::remove_file(&self.part);
    }
}

/// An upload the host saved.
#[derive(Debug)]
pub struct Saved {
    pub path: PathBuf,
    /// An image's format; a file's is not looked at.
    pub kind: Option<Kind>,
    pub bytes: u64,
}

impl Host {
    pub(super) fn images_root(&self) -> PathBuf {
        self.paths.dir.join("images")
    }

    pub(super) fn files_root(&self) -> PathBuf {
        self.paths.dir.join("files")
    }

    /// Starts an upload for a session in the sidebar, on a connection attached to nothing (D1, D3).
    pub(super) fn start_upload(
        &self,
        reference: &str,
        what: What,
        size: u64,
        attached: bool,
    ) -> OpResult<Upload> {
        if attached {
            return Err(fail(
                ErrorCode::BadRequest,
                "An upload is sent on a connection of its own",
            ));
        }
        let row = self
            .resolve(reference)
            .ok()
            .filter(|row| row.sidebar_added_at.is_some())
            .ok_or_else(|| fail(ErrorCode::NotFound, "The session is no longer there"))?;
        let root = match what {
            What::Image => self.images_root(),
            What::File { .. } => self.files_root(),
        };
        let word = what.word();
        Upload::start(&root, &row.id, what, size, now_ms())
            .map_err(|refusal| self.refused(word, &row.id, &refusal))
    }

    /// The answer once an upload's last byte arrived.
    pub(super) fn finish_upload(&self, upload: Upload) -> Response {
        let session = upload.session().to_owned();
        let word = upload.what.word();
        match upload.finish() {
            Ok(saved) => {
                let kind = saved
                    .kind
                    .map(|kind| format!(" kind={}", kind.name()))
                    .unwrap_or_default();
                self.log.line(&format!(
                    "{word} saved session={session} bytes={}{kind}",
                    saved.bytes
                ));
                Response::Uploaded {
                    path: saved.path.to_string_lossy().into_owned(),
                }
            }
            Err(refusal) => *self.refused(word, &session, &refusal),
        }
    }

    /// The answer to bytes the host does not take for `upload`.
    pub(super) fn refused_upload(&self, upload: &Upload, refusal: &Refusal) -> Box<Response> {
        self.refused(upload.what.word(), upload.session(), refusal)
    }

    fn refused(&self, word: &str, session: &str, refusal: &Refusal) -> Box<Response> {
        self.log.line(&format!(
            "{word} refused session={session} reason={}",
            refusal.reason()
        ));
        let code = match refusal {
            Refusal::TooLarge(_) => ErrorCode::TooLarge,
            Refusal::Storage(_) => ErrorCode::Storage,
            Refusal::NotAnImage | Refusal::TooMuch => ErrorCode::BadRequest,
        };
        fail(code, refusal.message())
    }

    /// The answer when another request interrupts an upload: nothing is kept.
    pub(super) fn cut_short(&self, upload: Upload) -> Response {
        let word = upload.what.word();
        self.log.line(&format!(
            "{word} refused session={} reason=cut short",
            upload.session()
        ));
        Response::error(
            ErrorCode::BadRequest,
            format!("The {word} was cut short by another request"),
        )
    }

    /// Each folder uploads are kept in, with the word the log uses for them.
    fn upload_roots(&self) -> [(&'static str, PathBuf); 2] {
        [("images", self.images_root()), ("files", self.files_root())]
    }

    /// Deletes a session's uploads as it leaves the sidebar (D4).
    pub(super) fn delete_uploads(&self, session: &str) {
        for (word, root) in self.upload_roots() {
            let count = delete_session(&root, session);
            if count > 0 {
                self.log
                    .line(&format!("{word} deleted session={session} count={count}"));
            }
        }
    }

    /// Deletes uploads past keeping and those of sessions no longer in the sidebar (D4).
    pub(super) fn sweep_uploads(&self) {
        // Without the index nothing can be told apart, so nothing is deleted.
        let Ok(rows) = lock(&self.store).list() else {
            return;
        };
        let kept: HashSet<String> = rows
            .into_iter()
            .filter(|row| row.sidebar_added_at.is_some())
            .map(|row| row.id)
            .collect();
        for (word, root) in self.upload_roots() {
            let count = sweep(&root, now_ms(), |session| kept.contains(session));
            if count > 0 {
                self.log.line(&format!("{word} deleted count={count}"));
            }
        }
    }

    pub(super) fn uploads_loop(self: Arc<Self>) {
        loop {
            thread::sleep(SWEEP_EVERY);
            if self.stopping.load(Ordering::SeqCst) {
                return;
            }
            self.sweep_uploads();
        }
    }
}

/// Deletes a session's uploads with the session (D4). Returns how many went.
pub fn delete_session(root: &Path, session: &str) -> usize {
    let folder = root.join(session);
    let count = uploads_in(&folder).len();
    if folder.is_dir() && std::fs::remove_dir_all(&folder).is_ok() {
        count
    } else {
        0
    }
}

/// Deletes uploads older than `KEPT_FOR` and the folders of sessions `kept` does not name
/// (D4). Returns how many went.
pub fn sweep(root: &Path, now_ms: u64, kept: impl Fn(&str) -> bool) -> usize {
    let Ok(entries) = std::fs::read_dir(root) else {
        return 0;
    };
    let mut deleted = 0;
    for entry in entries.flatten() {
        let folder = entry.path();
        if !folder.is_dir() {
            continue;
        }
        let session = entry.file_name().to_string_lossy().into_owned();
        if !kept(&session) {
            deleted += delete_session(root, &session);
            continue;
        }
        for upload in uploads_in(&folder) {
            if past_keeping(&upload, now_ms) && remove(&upload).is_ok() {
                deleted += 1;
            }
        }
    }
    deleted
}

/// Whether an upload (or a partial one) is older than it may be kept, by the time in its name.
/// One whose name has no time is not Headquarter's and is left alone.
fn past_keeping(upload: &Path, now_ms: u64) -> bool {
    let Some(name) = upload
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
    else {
        return false;
    };
    let Some(stamp) = name
        .split(['-', '.'])
        .next()
        .and_then(|stamp| stamp.parse::<u64>().ok())
    else {
        return false;
    };
    let kept_for = if name.ends_with(&format!(".{PART}")) {
        PART_KEPT_FOR
    } else {
        KEPT_FOR
    };
    now_ms.saturating_sub(stamp) > kept_for.as_millis() as u64
}

/// What a session's folder holds: images and partial files, or a folder for each sent file.
fn uploads_in(folder: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(folder)
        .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default()
}

fn remove(upload: &Path) -> std::io::Result<()> {
    if upload.is_dir() {
        std::fs::remove_dir_all(upload)
    } else {
        std::fs::remove_file(upload)
    }
}

fn private_folder(folder: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(folder)?;
    std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
    const NOW: u64 = 1_800_000_000_000;

    fn root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("hq-images-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        root
    }

    #[test]
    fn an_image_is_saved_private_under_its_session() {
        let root = root("saved");
        let mut image = PNG.to_vec();
        image.extend_from_slice(&[7; 100]);
        let mut upload =
            Upload::start(&root, "c4f1", What::Image, image.len() as u64, NOW).unwrap();
        assert_eq!(upload.write(&image[..10]).unwrap(), Progress::More);
        assert_eq!(upload.write(&image[10..]).unwrap(), Progress::Whole);
        let saved = upload.finish().unwrap();

        assert_eq!(saved.kind, Some(Kind::Png));
        assert_eq!(saved.path.parent().unwrap(), root.join("c4f1"));
        assert!(saved.path.to_string_lossy().ends_with(".png"));
        assert_eq!(std::fs::read(&saved.path).unwrap(), image);
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&saved.path), 0o600);
        assert_eq!(mode(&root.join("c4f1")), 0o700);
        assert_eq!(mode(&root), 0o700);
        assert_eq!(
            uploads_in(&root.join("c4f1")).len(),
            1,
            "no partial file left"
        );
    }

    #[test]
    fn more_than_ten_megabytes_is_refused_before_anything_is_written() {
        let root = root("large");
        assert!(matches!(
            Upload::start(&root, "c4f1", What::Image, MAX_IMAGE_BYTES + 1, NOW),
            Err(Refusal::TooLarge(What::Image))
        ));
        assert!(!root.join("c4f1").exists());
        assert!(Upload::start(&root, "c4f1", What::Image, MAX_IMAGE_BYTES, NOW).is_ok());
    }

    #[test]
    fn something_else_than_an_image_is_refused_and_removed() {
        let root = root("pdf");
        let pdf = b"%PDF-1.7\n%stuff";
        let mut upload = Upload::start(&root, "c4f1", What::Image, pdf.len() as u64, NOW).unwrap();
        upload.write(pdf).unwrap();
        assert!(matches!(upload.finish(), Err(Refusal::NotAnImage)));
        assert!(uploads_in(&root.join("c4f1")).is_empty());
    }

    #[test]
    fn a_cut_short_upload_leaves_nothing() {
        let root = root("cut");
        let mut upload = Upload::start(&root, "c4f1", What::Image, 100, NOW).unwrap();
        upload.write(PNG).unwrap();
        drop(upload);
        assert!(uploads_in(&root.join("c4f1")).is_empty());
    }

    #[test]
    fn more_bytes_than_announced_are_refused() {
        let root = root("much");
        let mut upload = Upload::start(&root, "c4f1", What::Image, 4, NOW).unwrap();
        assert!(matches!(upload.write(PNG), Err(Refusal::TooMuch)));
    }

    #[test]
    fn images_go_with_their_session_and_after_a_week() {
        let root = root("sweep");
        let day = 24 * 60 * 60 * 1000;
        let save = |session: &str, stamp: u64| {
            let mut upload =
                Upload::start(&root, session, What::Image, PNG.len() as u64, stamp).unwrap();
            upload.write(PNG).unwrap();
            upload.finish().unwrap().path
        };
        let old = save("kept", NOW - 8 * day);
        let fresh = save("kept", NOW - day);
        let gone = save("closed", NOW);
        let stale_part = root.join("kept").join(format!("{}-9.part", NOW - 2 * day));
        std::fs::write(&stale_part, b"x").unwrap();
        let foreign = root.join("kept").join("notes.txt");
        std::fs::write(&foreign, b"x").unwrap();

        assert_eq!(sweep(&root, NOW, |session| session == "kept"), 3);
        assert!(!old.exists());
        assert!(fresh.exists());
        assert!(!gone.exists() && !root.join("closed").exists());
        assert!(!stale_part.exists());
        assert!(foreign.exists(), "not Headquarter's file");

        assert_eq!(delete_session(&root, "kept"), 2);
        assert!(!root.join("kept").exists());
    }

    fn save_file(root: &Path, name: &str, bytes: &[u8], stamp: u64) -> PathBuf {
        let size = bytes.len() as u64;
        let mut upload = Upload::start(root, "c4f1", What::file(name), size, stamp).unwrap();
        upload.write(bytes).unwrap();
        upload.finish().unwrap().path
    }

    #[test]
    fn a_file_is_saved_private_under_its_own_name() {
        let root = root("file");
        let first = save_file(&root, "notes.txt", b"one", NOW);
        let second = save_file(&root, "notes.txt", b"two", NOW);
        assert!(first.starts_with(root.join("c4f1")) && first.ends_with("notes.txt"));
        assert_ne!(first, second, "two of one name are both kept");
        assert_eq!(std::fs::read(&first).unwrap(), b"one");
        assert_eq!(std::fs::read(&second).unwrap(), b"two");
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&first), 0o600);
        assert_eq!(mode(first.parent().unwrap()), 0o700);
        assert_eq!(
            std::fs::read(save_file(&root, "empty.txt", b"", NOW)).unwrap(),
            b""
        );
        assert!(matches!(
            Upload::start(&root, "c4f1", What::file("a.mp4"), MAX_FILE_BYTES + 1, NOW),
            Err(Refusal::TooLarge(What::File { .. }))
        ));
    }

    #[test]
    fn a_sent_files_name_cannot_leave_its_folder_or_act_on_a_terminal() {
        for (sent, saved) in [
            ("Report Q4.pdf", "Report Q4.pdf"),
            ("Résumé 日本.pdf", "Résumé 日本.pdf"),
            ("../../.zshrc", "zshrc"),
            ("/etc/passwd", "passwd"),
            ("C:\\temp\\a.txt", "a.txt"),
            ("a\nrm -rf\x1b[201~.txt", "arm -rf[201~.txt"),
            ("invoice\u{202e}fdp.exe", "invoicefdp.exe"),
            (" . .hidden ", "hidden"),
            ("..", "file"),
            ("dir/", "file"),
            ("", "file"),
        ] {
            assert_eq!(clean_name(sent), saved, "{sent:?}");
        }
        let long = clean_name(&format!("{}.pdf", "日".repeat(200)));
        assert!(
            long.len() <= NAME_BYTES && long.ends_with("日.pdf"),
            "{long}"
        );
        let no_extension = clean_name(&format!("a.{}", "b".repeat(300)));
        assert_eq!(no_extension.len(), NAME_BYTES);
    }

    #[test]
    fn files_go_with_their_session_and_after_a_week() {
        let root = root("file-sweep");
        let day = 24 * 60 * 60 * 1000;
        let old = save_file(&root, "old.pdf", b"x", NOW - 8 * day);
        // The owner's own name for it is not taken for a partial file.
        let part = save_file(&root, "x.part", b"x", NOW - day);
        let mut cut = Upload::start(&root, "c4f1", What::file("cut.pdf"), 9, NOW).unwrap();
        cut.write(b"half").unwrap();
        drop(cut);

        assert_eq!(sweep(&root, NOW, |_| true), 1);
        assert!(!old.exists() && !old.parent().unwrap().exists());
        assert!(part.exists());
        assert_eq!(delete_session(&root, "c4f1"), 1, "the cut one left nothing");
        assert!(!root.join("c4f1").exists());
    }
}
