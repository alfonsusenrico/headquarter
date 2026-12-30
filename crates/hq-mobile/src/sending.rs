//! Sending what the owner picked, images or any files, to the computer for the open session
//! (add-image-upload D1, send-files-from-phone D5, D6): one after another, each on a stream
//! of its own, its path pasted into the agent's box as it arrives. A pick belongs to one
//! opening of a session, so leaving it drops the rest.

use std::sync::Arc;
use std::time::Duration;

use hq_protocol::file::{FILE_TOO_LARGE, MAX_FILE_BYTES};
use hq_protocol::{ErrorCode, Frame, PROTOCOL_VERSION, Request, Response};
use iroh::endpoint::{Connection, RecvStream, SendStream};
use tokio::sync::watch;

use crate::link::{Command, read_response};
use crate::terminal::Terminal;
use crate::{MobileError, Phone, Shared, State, failed};

/// Bytes read and sent at a time, so progress moves often over a relay.
const PIECE: u32 = 256 * 1024;
/// How long the computer has to answer each step of an upload.
const STEP_WAIT: Duration = Duration::from_secs(15);
/// How long it has to answer that a file is saved: over a slow relay the last megabytes are
/// still on their way when the phone has handed them all over.
const SAVE_WAIT: Duration = Duration::from_secs(120);
/// How long a pick waits for the link: choosing files can outlast the time after which the
/// phone disconnects in the background.
const LINK_WAIT: Duration = Duration::from_secs(15);
const LINK_POLL: Duration = Duration::from_millis(50);
/// How long the computer has to end an upload's stream before the next file asks anyway.
const END_WAIT: Duration = Duration::from_secs(1);
/// Between two tries for a stream's place.
const PLACE_POLL: Duration = Duration::from_millis(100);

const CHANGED: &str = "The file changed while it was being sent";
const OLDER_COMPUTER: &str = "Update Headquarter on the computer to send this file";

/// Something the owner picked. The app reads it piece by piece as the core asks, so a large
/// file is never whole in memory.
#[uniffi::export(with_foreign)]
pub trait PickedFile: Send + Sync {
    /// Opens it when its turn comes and says what is sent.
    fn open(&self) -> Result<PickedDetails, FileError>;
    /// The next piece, at most `max` bytes. Empty at the end.
    fn read(&self, max: u32) -> Result<Vec<u8>, FileError>;
    /// Called once it is sent or given up, also when it never opened.
    fn finished(&self);
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PickedDetails {
    /// The file's name on the phone. None for an image, which the computer names.
    pub name: Option<String>,
    pub size: u64,
}

/// Why a picked file could not be read. `reason` is for the owner.
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum FileError {
    #[error("{reason}")]
    Unreadable { reason: String },
}

impl From<uniffi::UnexpectedUniFFICallbackError> for FileError {
    fn from(_: uniffi::UnexpectedUniFFICallbackError) -> FileError {
        FileError::Unreadable {
            reason: "The file couldn't be opened".to_owned(),
        }
    }
}

/// How far a pick has got.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct Sending {
    /// The one on its way, from 1.
    pub index: u32,
    pub count: u32,
    /// How many paths are in the agent's box.
    pub arrived: u32,
    /// Its bytes sent, of `total`; both 0 until it is open.
    pub sent: u64,
    pub total: u64,
}

/// What became of a pick.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SendReport {
    pub count: u32,
    pub arrived: u32,
    /// Why the others did not arrive, when one known reason holds for all of them.
    pub reason: Option<String>,
    /// The owner cancelled, or left the session.
    pub cancelled: bool,
}

/// A pick on its way.
pub(crate) struct Pick {
    pub(crate) progress: Sending,
    stop: watch::Sender<bool>,
}

impl State {
    /// Drops what is left of a pick: the owner cancelled, or the session it was for is no
    /// longer the one on screen. Called with every change of the open terminal.
    pub(crate) fn stop_sending(&mut self) {
        if let Some(pick) = &self.pick {
            pick.stop.send_replace(true);
        }
    }

    fn shows(&self, session: &str) -> bool {
        self.open
            .as_ref()
            .is_some_and(|open| open.session == session && !open.shell)
    }
}

/// Why one file did not arrive.
enum NotSent {
    /// Only this one: the next may go.
    Skipped(String),
    /// The rest cannot go either.
    AgentExited,
    LinkLost,
}

impl From<FileError> for NotSent {
    fn from(error: FileError) -> NotSent {
        NotSent::Skipped(error.to_string())
    }
}

/// The pick leaves `State` however sending ends.
struct PickGuard(Arc<Shared>);

impl Drop for PickGuard {
    fn drop(&mut self) {
        self.0.lock().pick = None;
        self.0.changed();
    }
}

#[uniffi::export]
impl Phone {
    /// Sends what the owner picked for the open session, in order, and pastes each path as it
    /// arrives, as a drop of a file pastes it. One that cannot be read or is refused is
    /// skipped. A lost link, [`Phone::cancel_sending`], or leaving the session drops the rest.
    pub fn send_files(
        &self,
        session: String,
        files: Vec<Arc<dyn PickedFile>>,
    ) -> Result<SendReport, MobileError> {
        let count = files.len() as u32;
        let (stop, mut stopped) = watch::channel(false);
        {
            let mut state = self.shared.lock();
            if state.pick.is_some() {
                return Err(failed("Other files are still being sent"));
            }
            if !state.shows(&session) {
                return Err(failed("The session is not open"));
            }
            state.pick = Some(Pick {
                progress: Sending {
                    index: 1,
                    count,
                    arrived: 0,
                    sent: 0,
                    total: 0,
                },
                stop,
            });
        }
        self.shared.changed();
        let _guard = PickGuard(Arc::clone(&self.shared));

        let mut arrived = 0;
        let mut reasons: Vec<Option<String>> = Vec::new();
        let mut cancelled = false;
        for (index, file) in files.iter().enumerate() {
            self.shared.progress(|progress| {
                progress.index = index as u32 + 1;
                (progress.sent, progress.total) = (0, 0);
            });
            let sent = self.runtime.block_on(async {
                tokio::select! {
                    biased;
                    _ = stopped.wait_for(|stopped| *stopped) => None,
                    sent = send_one(&self.shared, &session, file) => Some(sent),
                }
            });
            // Not waited for: a cancelled read may still be on its way from the cloud.
            let file = Arc::clone(file);
            self.runtime.spawn_blocking(move || file.finished());
            match sent {
                Some(Ok(path)) if self.paste_path(&session, &path) => {
                    arrived += 1;
                    self.shared.progress(|progress| progress.arrived = arrived);
                }
                Some(Err(NotSent::Skipped(reason))) => reasons.push(Some(reason)),
                Some(Err(NotSent::AgentExited)) => {
                    reasons.push(Some("The agent exited".to_owned()));
                    break;
                }
                Some(Err(NotSent::LinkLost)) => {
                    reasons.push(None);
                    break;
                }
                // The link went before the path could be typed.
                Some(Ok(_)) if !*stopped.borrow() => {
                    reasons.push(None);
                    break;
                }
                // Stopped, before or just after the file arrived.
                None | Some(Ok(_)) => {
                    cancelled = true;
                    break;
                }
            }
        }
        let reason = match reasons.split_first() {
            Some((first, others)) if others.iter().all(|other| other == first) => first.clone(),
            _ => None,
        };
        Ok(SendReport {
            count,
            arrived,
            reason: reason.filter(|_| !cancelled),
            cancelled,
        })
    }

    /// Stops the pick on its way. What arrived stays in the agent's box.
    pub fn cancel_sending(&self) {
        self.shared.lock().stop_sending();
    }

    /// How far the pick being sent has got; none while nothing is sent.
    pub fn sending(&self) -> Option<Sending> {
        self.shared.lock().pick.as_ref().map(|pick| pick.progress)
    }
}

impl Phone {
    /// Types a saved file's path into the agent's box, unless the pick was stopped. Checked
    /// and queued under one lock, so a path never follows the owner into another session.
    fn paste_path(&self, session: &str, path: &str) -> bool {
        self.follow_output();
        let Ok(tx) = self.link_tx() else {
            return false;
        };
        let state = self.shared.lock();
        let stopped = state.pick.as_ref().is_none_or(|pick| *pick.stop.borrow());
        if stopped || !state.shows(session) {
            return false;
        }
        let bracketed = state
            .terminal
            .as_ref()
            .is_some_and(Terminal::bracketed_paste);
        let typed = hq_protocol::paste::typed_paths(&[path]);
        tx.send(Command::Input(hq_protocol::paste::paste(&typed, bracketed)))
            .is_ok()
    }
}

impl Shared {
    fn progress(&self, change: impl FnOnce(&mut Sending)) {
        if let Some(pick) = self.lock().pick.as_mut() {
            change(&mut pick.progress);
        }
        self.changed();
    }
}

/// Sends one file and returns where the computer saved it, ready to be pasted.
async fn send_one(
    shared: &Shared,
    session: &str,
    file: &Arc<dyn PickedFile>,
) -> Result<String, NotSent> {
    let details = off_thread(file, |file| file.open()).await?;
    if details.name.is_some() && details.size > MAX_FILE_BYTES {
        return Err(NotSent::Skipped(FILE_TOO_LARGE.to_owned()));
    }
    let size = details.size;
    shared.progress(|progress| progress.total = size);
    let connection = ready(shared, session).await?;
    let session_id = session.to_owned();
    let request = match details.name {
        Some(name) => Request::UploadFile {
            session: session_id,
            name,
            size,
        },
        None => Request::Upload {
            session: session_id,
            size,
        },
    };
    let pieces = Pieces {
        file: Arc::clone(file),
        left: size,
    };
    let path = upload(&connection, &request, pieces, |sent| {
        shared.progress(|progress| progress.sent = sent);
    })
    .await?;
    // After a reconnect the terminal is new: whether the agent takes a paste is known once
    // the computer has drawn it.
    ready(shared, session).await?;
    Ok(path)
}

/// Waits until the computer is connected and has drawn the session.
async fn ready(shared: &Shared, session: &str) -> Result<Connection, NotSent> {
    let connected = async {
        loop {
            {
                let state = shared.lock();
                if state.ended {
                    return Err(NotSent::AgentExited);
                }
                if state.drawn
                    && state.shows(session)
                    && let Some(connection) = &state.connection
                {
                    return Ok(connection.clone());
                }
            }
            tokio::time::sleep(LINK_POLL).await;
        }
    };
    tokio::time::timeout(LINK_WAIT, connected)
        .await
        .unwrap_or(Err(NotSent::LinkLost))
}

/// A picked file's bytes, exactly as many as were announced.
struct Pieces {
    file: Arc<dyn PickedFile>,
    left: u64,
}

impl Pieces {
    /// The next piece, or none after the last. The end is checked before the last piece is
    /// given out: with it the computer has the whole file and saves it.
    async fn next(&mut self) -> Result<Option<Vec<u8>>, NotSent> {
        if self.left == 0 {
            return Ok(None);
        }
        let piece = off_thread(&self.file, |file| file.read(PIECE)).await?;
        let length = piece.len() as u64;
        let ends = length == self.left;
        if piece.is_empty()
            || length > self.left
            || length > u64::from(PIECE)
            || (ends
                && !off_thread(&self.file, |file| file.read(1))
                    .await?
                    .is_empty())
        {
            return Err(NotSent::Skipped(CHANGED.to_owned()));
        }
        self.left -= length;
        Ok(Some(piece))
    }
}

/// Reads on a thread that may block: a file can still be on its way from the cloud, and
/// cancelling must not wait for it.
async fn off_thread<T: Send + 'static>(
    file: &Arc<dyn PickedFile>,
    read: impl FnOnce(&dyn PickedFile) -> Result<T, FileError> + Send + 'static,
) -> Result<T, NotSent> {
    let file = Arc::clone(file);
    match tokio::task::spawn_blocking(move || read(file.as_ref())).await {
        Ok(result) => Ok(result?),
        Err(_) => Err(NotSent::Skipped("The file couldn't be read".to_owned())),
    }
}

/// Sends a file on a new stream of `connection` (the gateway lets a phone have one beside its
/// own, add-image-upload D9) and returns where the computer saved it. Dropped midway, the
/// stream ends and the computer keeps nothing.
async fn upload(
    connection: &Connection,
    request: &Request,
    pieces: Pieces,
    sent: impl FnMut(u64),
) -> Result<String, NotSent> {
    let (mut send, mut recv) = greeted_stream(connection).await?;
    let saved = transfer(&mut send, &mut recv, request, pieces, sent).await;
    let _ = send.finish();
    if !matches!(saved, Err(NotSent::LinkLost)) {
        // The next file needs this stream's place: wait for the computer to end it.
        let ended = async { while read_response(&mut recv).await.is_some() {} };
        let _ = tokio::time::timeout(END_WAIT, ended).await;
    }
    saved
}

/// A new stream the host has greeted. The gateway frees a stream's place just after it ends,
/// so right after another file, or a cancelled one, it may refuse at first.
async fn greeted_stream(connection: &Connection) -> Result<(SendStream, RecvStream), NotSent> {
    let hello = Frame::request(&Request::Hello {
        protocol: PROTOCOL_VERSION,
    });
    let greeted = async {
        loop {
            let (mut send, mut recv) = step(connection.open_bi()).await?;
            step(hq_remote::write_frame(&mut send, &hello)).await?;
            match answer(&mut recv).await? {
                Response::Welcome { .. } => return Ok((send, recv)),
                Response::Error {
                    code: ErrorCode::NotAllowed,
                    ..
                } => tokio::time::sleep(PLACE_POLL).await,
                _ => return Err(NotSent::LinkLost),
            }
        }
    };
    tokio::time::timeout(STEP_WAIT, greeted)
        .await
        .unwrap_or(Err(NotSent::LinkLost))
}

async fn transfer(
    send: &mut SendStream,
    recv: &mut RecvStream,
    request: &Request,
    mut pieces: Pieces,
    mut sent: impl FnMut(u64),
) -> Result<String, NotSent> {
    step(hq_remote::write_frame(send, &Frame::request(request))).await?;
    match answer(recv).await? {
        Response::UploadReady {} => {}
        // A host from before `UploadFile` cannot read the request.
        Response::Error {
            code: ErrorCode::BadRequest,
            ..
        } if matches!(request, Request::UploadFile { .. }) => {
            return Err(NotSent::Skipped(OLDER_COMPUTER.to_owned()));
        }
        Response::Error { message, .. } => return Err(NotSent::Skipped(message)),
        _ => return Err(NotSent::LinkLost),
    }
    let mut done = 0;
    while let Some(piece) = pieces.next().await? {
        done += piece.len() as u64;
        step(hq_remote::write_frame(send, &Frame::Input(piece))).await?;
        sent(done);
    }
    match answer_within(SAVE_WAIT, recv).await? {
        Response::Uploaded { path } => Ok(path),
        Response::Error { message, .. } => Err(NotSent::Skipped(message)),
        _ => Err(NotSent::LinkLost),
    }
}

/// One step of an upload, within the time the computer has for it.
async fn step<T, E>(step: impl Future<Output = Result<T, E>>) -> Result<T, NotSent> {
    match tokio::time::timeout(STEP_WAIT, step).await {
        Ok(Ok(done)) => Ok(done),
        _ => Err(NotSent::LinkLost),
    }
}

async fn answer(recv: &mut RecvStream) -> Result<Response, NotSent> {
    answer_within(STEP_WAIT, recv).await
}

async fn answer_within(wait: Duration, recv: &mut RecvStream) -> Result<Response, NotSent> {
    match tokio::time::timeout(wait, read_response(recv)).await {
        Ok(Some(response)) => Ok(response),
        _ => Err(NotSent::LinkLost),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh::endpoint::presets;
    use iroh::{Endpoint, EndpointAddr, RelayMode, TransportAddr};

    const ALPN: &[u8] = b"hq-test";

    struct Nothing;

    impl PickedFile for Nothing {
        fn open(&self) -> Result<PickedDetails, FileError> {
            unreachable!("the test gives the size itself")
        }

        fn read(&self, _max: u32) -> Result<Vec<u8>, FileError> {
            Ok(Vec::new())
        }

        fn finished(&self) {}
    }

    async fn endpoint() -> Endpoint {
        Endpoint::builder(presets::Minimal)
            .relay_mode(RelayMode::Disabled)
            .alpns(vec![ALPN.to_vec()])
            .bind()
            .await
            .unwrap()
    }

    /// A host from before `UploadFile` greets, then cannot read the request
    /// (send-files-from-phone D2).
    #[tokio::test]
    async fn an_older_computer_is_told_apart_from_a_refusal() {
        let (computer, phone) = (endpoint().await, endpoint().await);
        let port = computer
            .bound_sockets()
            .iter()
            .find(|address| address.is_ipv4())
            .unwrap()
            .port();
        let address = EndpointAddr::from_parts(
            computer.id(),
            [TransportAddr::Ip(
                (std::net::Ipv4Addr::LOCALHOST, port).into(),
            )],
        );
        let host = tokio::spawn(async move {
            let connection = computer.accept().await.unwrap().await.unwrap();
            for _ in 0..2 {
                let (mut send, mut recv) = connection.accept_bi().await.unwrap();
                hq_remote::read_frame(&mut recv).await.unwrap();
                let welcome = Response::Welcome {
                    protocol: PROTOCOL_VERSION,
                    version: "0.8.3".into(),
                };
                let unknown = Response::error(ErrorCode::BadRequest, "unknown variant");
                hq_remote::write_frame(&mut send, &Frame::response(&welcome))
                    .await
                    .unwrap();
                hq_remote::read_frame(&mut recv).await.unwrap();
                hq_remote::write_frame(&mut send, &Frame::response(&unknown))
                    .await
                    .unwrap();
                let _ = send.finish();
            }
            connection.closed().await;
        });
        let connection = phone.connect(address, ALPN).await.unwrap();
        let told = async |request: Request| {
            let pieces = Pieces {
                file: Arc::new(Nothing),
                left: 1,
            };
            match upload(&connection, &request, pieces, |_| {}).await {
                Err(NotSent::Skipped(reason)) => reason,
                _ => panic!("not refused"),
            }
        };
        let session = "s".to_owned();
        let file = Request::UploadFile {
            session: session.clone(),
            name: "a.pdf".into(),
            size: 1,
        };
        assert_eq!(told(file).await, OLDER_COMPUTER);
        let image = Request::Upload { session, size: 1 };
        assert_eq!(told(image).await, "unknown variant");
        connection.close(0u32.into(), b"done");
        host.await.unwrap();
    }
}
