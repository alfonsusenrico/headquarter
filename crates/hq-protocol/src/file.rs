//! What the host takes as a file for a session (send-files-from-phone D1), so clients can
//! check before sending what the host checks again.

/// The largest file the host takes: 100 MiB.
pub const MAX_FILE_BYTES: u64 = 100 * 1024 * 1024;

/// What the owner reads when a file is larger, on the phone and from the host.
pub const FILE_TOO_LARGE: &str = "The file is larger than 100 MB";
