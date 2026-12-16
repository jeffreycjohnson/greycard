//! One editor a user and profile. A launch with a path, or with none,
//! first asks whether an editor of the same user and the same
//! configuration folder is running; if one answers, the launch hands
//! it the path and ends, and the running editor opens it and comes
//! forward. Otherwise the launch becomes that editor and listens. On
//! Linux and macOS the two meet at a Unix socket in the runtime folder
//! (`XDG_RUNTIME_DIR`, when it is the user's alone), else in the cache
//! folder (`socket`); on Windows at a named pipe only the user and the
//! system may open (`pipe`). Each side checks the other is the same
//! user before a byte of the paths is trusted or sent.
//!
//! No window here: the address, the wire, the connect or bind, and a
//! listener that hands each launch to a closure. The window side opens
//! the paths (`panel::handed`).

use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

#[cfg(windows)]
mod pipe;
#[cfg(unix)]
mod socket;
#[cfg(windows)]
use pipe as sys;
#[cfg(unix)]
use socket as sys;
#[cfg(unix)]
pub use socket::socket_path;

/// What every message starts with: a stray connection, or another
/// program's, is told apart from a launch.
const MAGIC: &[u8; 8] = b"greycrd1";
/// The running editor's answer once the window has the paths,
/// followed by its process id.
const TAKEN: &[u8; 2] = b"ok";
/// More paths than any desktop sends, and longer ones than any file
/// system keeps: past these the message is not a launch's. Likewise
/// the tokens.
const MOST_PATHS: u32 = 4096;
const LONGEST: u32 = 1 << 16;
const MOST_TOKENS: u32 = 16;
const LONGEST_TOKEN: u32 = 4096;
/// How long a launch waits for the running editor to say the window
/// has its paths. The editor reads them on a thread of its own and
/// answers once the window's own thread has them, not when they are
/// only queued there; a long wait is an editor still starting (all of
/// a cold start after `panel::handed::serve` runs before the window's
/// loop does), or one hung. Long, so a slow start does not make two
/// editors of a second double-click. Past it the launch opens a window
/// of its own, beside the stuck one rather than none. Two editors at
/// once are safe for the library (SQLite waits its turn), the settings
/// (read again and changed, `Settings::change_at`), and the roots and
/// thumbnails (written through files of each process's own); the
/// export queue is not: each writes its whole queue over the other's,
/// so the last to write wins, and a set queued in both runs twice.
#[cfg(not(test))]
const ANSWER_WAIT: Duration = Duration::from_secs(25);
#[cfg(test)]
const ANSWER_WAIT: Duration = Duration::from_secs(3);
/// How long the running editor waits on a launch that has connected
/// for what it sends, and for it to hang up after the answer.
const READ_WAIT: Duration = Duration::from_secs(5);
/// How long the running editor waits for its window to take a launch
/// (`Ack::taken`), from the moment the launch connected, before it
/// lets the launch go: inside the launch's own wait, so the launch
/// hears the answer before it gives up. A window that has not taken it
/// by then is hung, or not yet running. Each launch is served on a
/// thread of its own, so one waiting does not spend the next one's.
#[cfg(not(test))]
const TAKE_WAIT: Duration = Duration::from_secs(20);
#[cfg(test)]
const TAKE_WAIT: Duration = Duration::from_millis(2000);
/// The variables a desktop sets for the launch it starts, which a
/// window would need to be let forward by the compositor (Wayland's
/// xdg-activation, X11's startup notification). Carried over; the
/// running editor only logs them, winit 0.30 having no way to
/// activate a window that is up with a token from outside.
const TOKENS: [&str; 2] = ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"];

/// Whether this command line takes part: a path alone, or nothing,
/// with `-v` as often as it likes and the hidden flags greycard adds
/// to its own start again: `--cpu-ops` with `--after-device-loss`
/// after a lost GPU, `--after-model-loss` after a model lost it, and
/// `--gpu-retried` after Attempt to Re-Enable GPU. Any other flag is a
/// run the command line arranges (an export, a capture, a
/// measurement), which keeps its own window, or none, and never hands
/// over or listens.
pub fn plain_launch(args: &[OsString]) -> bool {
    let mut positional = 0;
    let mut flags_over = false;
    for arg in args {
        if !flags_over {
            let bytes = arg.as_encoded_bytes();
            if bytes == b"--" {
                flags_over = true;
                continue;
            }
            if bytes == b"--verbose"
                || bytes == b"--cpu-ops"
                || bytes == b"--after-model-loss"
                || bytes == b"--after-device-loss"
                || bytes == b"--gpu-retried"
                || (bytes.len() > 1 && bytes[0] == b'-' && bytes[1..].iter().all(|&b| b == b'v'))
            {
                continue;
            }
            if bytes.first() == Some(&b'-') {
                return false;
            }
        }
        positional += 1;
    }
    positional <= 1
}

/// The paths to hand over: absolute, as a running editor with another
/// working folder can open them, and otherwise as given. Not made
/// canonical: a link, a mapped drive or a `subst` stays as the user
/// named it, so the frame lands under the root it would on a cold
/// start. A path that is not there hands over nothing (`None`): the
/// launch goes on alone and says so, as the command line always has.
pub fn absolute(path: Option<&Path>) -> Option<Vec<PathBuf>> {
    match path {
        None => Some(Vec::new()),
        Some(path) => std::path::absolute(path)
            .ok()
            .filter(|p| p.exists())
            .map(|p| vec![p]),
    }
}

/// What one launch hands over: its paths, none for a launch that asks
/// only that the window come forward, and the desktop's tokens it was
/// started with.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Launch {
    pub paths: Vec<PathBuf>,
    pub tokens: Vec<(String, String)>,
}

impl Launch {
    /// These paths, with the tokens this process was started with.
    pub fn here(paths: Vec<PathBuf>) -> Self {
        let tokens = TOKENS
            .iter()
            .filter_map(|name| {
                let value = std::env::var(name).ok().filter(|v| !v.is_empty())?;
                Some(((*name).to_string(), value))
            })
            .collect();
        Self { paths, tokens }
    }
}

/// The launch, written as it is sent: the magic, a count, then each
/// path as its length and its bytes; then a count of tokens, each a
/// name and a value as length and UTF-8 bytes. On Unix a path's bytes
/// are its own, so a name that is not UTF-8 arrives as it was; on
/// Windows they are its UTF-16 units, unpaired surrogates and all.
pub fn write_launch(to: &mut impl Write, launch: &Launch) -> io::Result<()> {
    let mut message = MAGIC.to_vec();
    let counted = |n: usize, most: u32, what: &str| {
        u32::try_from(n)
            .ok()
            .filter(|&n| n <= most)
            .ok_or_else(|| invalid(what))
    };
    message.extend_from_slice(
        &counted(launch.paths.len(), MOST_PATHS, "too many paths")?.to_le_bytes(),
    );
    for path in &launch.paths {
        let bytes = path_bytes(path);
        message.extend_from_slice(&counted(bytes.len(), LONGEST, "a path too long")?.to_le_bytes());
        message.extend_from_slice(&bytes);
    }
    message.extend_from_slice(
        &counted(launch.tokens.len(), MOST_TOKENS, "too many tokens")?.to_le_bytes(),
    );
    for (name, value) in &launch.tokens {
        for text in [name, value] {
            message.extend_from_slice(
                &counted(text.len(), LONGEST_TOKEN, "a token too long")?.to_le_bytes(),
            );
            message.extend_from_slice(text.as_bytes());
        }
    }
    to.write_all(&message)?;
    to.flush()
}

/// The launch a launch sent, read as `write_launch` wrote it.
pub fn read_launch(from: &mut impl Read) -> io::Result<Launch> {
    let mut magic = [0; 8];
    from.read_exact(&mut magic)?;
    if &magic != MAGIC {
        return Err(invalid("not a launch of greycard"));
    }
    let count = read_u32(from)?;
    if count > MOST_PATHS {
        return Err(invalid("too many paths"));
    }
    let mut paths = Vec::with_capacity(count as usize);
    for _ in 0..count {
        paths.push(path_of(read_bytes(from, LONGEST)?)?);
    }
    let count = read_u32(from)?;
    if count > MOST_TOKENS {
        return Err(invalid("too many tokens"));
    }
    let mut tokens = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let text = |from: &mut _| {
            String::from_utf8(read_bytes(from, LONGEST_TOKEN)?)
                .map_err(|_| invalid("a token not UTF-8"))
        };
        tokens.push((text(from)?, text(from)?));
    }
    Ok(Launch { paths, tokens })
}

fn read_u32(from: &mut impl Read) -> io::Result<u32> {
    let mut four = [0; 4];
    from.read_exact(&mut four)?;
    Ok(u32::from_le_bytes(four))
}

fn read_bytes(from: &mut impl Read, most: u32) -> io::Result<Vec<u8>> {
    let len = read_u32(from)?;
    if len > most {
        return Err(invalid("a field too long"));
    }
    let mut bytes = vec![0; len as usize];
    from.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn invalid(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.to_string())
}

#[cfg(unix)]
fn path_bytes(path: &Path) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    path.as_os_str().as_bytes().to_vec()
}

#[cfg(unix)]
fn path_of(bytes: Vec<u8>) -> io::Result<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    Ok(PathBuf::from(OsString::from_vec(bytes)))
}

#[cfg(windows)]
fn path_bytes(path: &Path) -> Vec<u8> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str()
        .encode_wide()
        .flat_map(u16::to_le_bytes)
        .collect()
}

#[cfg(windows)]
fn path_of(bytes: Vec<u8>) -> io::Result<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    if !bytes.len().is_multiple_of(2) {
        return Err(invalid("a path of half a unit"));
    }
    let wide: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&c| u16::from_le_bytes(c))
        .collect();
    Ok(PathBuf::from(OsString::from_wide(&wide)))
}

/// The launch's side once connected: the launch sent, and the running
/// editor's answer waited for; its process id.
fn hand(stream: &mut (impl Read + Write), launch: &Launch) -> io::Result<u32> {
    write_launch(stream, launch)?;
    let mut answer = [0; 2];
    stream.read_exact(&mut answer).map_err(|e| match e.kind() {
        io::ErrorKind::UnexpectedEof => io::Error::new(
            io::ErrorKind::ConnectionAborted,
            "the running editor did not take the paths",
        ),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => io::Error::new(
            io::ErrorKind::TimedOut,
            "the running editor did not answer; it may be hung",
        ),
        _ => e,
    })?;
    if &answer != TAKEN {
        return Err(invalid("the running editor answered something else"));
    }
    read_u32(stream)
}

/// One launch on its way to the window: the window says `taken` when
/// it has it in hand, on its own thread, not when it is queued there;
/// a window whose loop is stuck never does, and the launch is not told
/// a stuck editor has its paths.
pub struct Ack {
    state: Arc<AtomicU8>,
    left: Arc<AtomicBool>,
    done: mpsc::SyncSender<()>,
}

const WAITING: u8 = 0;
const TOOK: u8 = 1;
const GIVEN_UP: u8 = 2;

impl Ack {
    fn new(left: Arc<AtomicBool>) -> (Self, Arc<AtomicU8>, mpsc::Receiver<()>) {
        let state = Arc::new(AtomicU8::new(WAITING));
        let (done, heard) = mpsc::sync_channel(1);
        let ack = Self {
            state: state.clone(),
            left,
            done,
        };
        (ack, state, heard)
    }

    /// The window has the launch: whether to open it. False when the
    /// launch was let go first, and has opened a window of its own, or
    /// when the window is closing, which would not open it.
    pub fn taken(self) -> bool {
        let to = if self.left.load(Ordering::SeqCst) {
            GIVEN_UP
        } else {
            TOOK
        };
        let took = self
            .state
            .compare_exchange(WAITING, to, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
            && to == TOOK;
        let _ = self.done.send(());
        took
    }
}

/// The window's side the launches are handed to, one at a time: each
/// launch's own thread calls it, then waits on its own.
type Take<F> = Arc<std::sync::Mutex<F>>;

/// The running editor's side of one launch, on a thread of its own:
/// read, and answered only once the window says it has it
/// (`Ack::taken`), within `TAKE_WAIT` of `since`, when the launch
/// connected. Not answered (an editor that is closing, a window gone
/// or stuck), the launch opens a window of its own. `rearm` readies
/// the stream's deadline for the answer after the wait. Whether it was
/// answered.
fn serve_one<S: Read + Write>(
    stream: &mut S,
    since: Instant,
    left: &Arc<AtomicBool>,
    take: &Take<impl Fn(Launch, Ack) -> bool>,
    rearm: impl FnOnce(&mut S),
) -> bool {
    let launch = match read_launch(stream) {
        Ok(launch) => launch,
        Err(e) => {
            tracing::warn!("another launch's paths could not be read: {e}");
            return false;
        }
    };
    if left.load(Ordering::SeqCst) {
        tracing::info!("another launch came as this editor closes; it opens its own window");
        return false;
    }
    if since.elapsed() >= TAKE_WAIT {
        // Accepted while the start was slow, and waited past the take's
        // time before the window listened: the launch may have given
        // up and opened its own window, so the window is not asked.
        tracing::warn!(
            "another launch waited {} s for the window to listen; it opens its own",
            since.elapsed().as_secs()
        );
        return false;
    }
    tracing::info!("another launch handed over {:?}", launch.paths);
    for (name, _) in &launch.tokens {
        tracing::info!("the launch carried {name}; winit cannot activate the window with it");
    }
    let (ack, state, heard) = Ack::new(left.clone());
    let sent = take.lock().map(|take| take(launch, ack)).unwrap_or(false);
    if !sent {
        tracing::warn!("the window could not take another launch's paths; it opens its own");
        return false;
    }
    // Taken in the wait, or in the moment after it, is taken; else the
    // launch is let go, and the window skips it if it comes to it.
    let wait = (since + TAKE_WAIT).saturating_duration_since(Instant::now());
    if heard.recv_timeout(wait).is_err() {
        let _ = state.compare_exchange(WAITING, GIVEN_UP, Ordering::SeqCst, Ordering::SeqCst);
    }
    if state.load(Ordering::SeqCst) != TOOK {
        tracing::warn!(
            "the window did not take another launch's paths in {} s; it opens its own",
            TAKE_WAIT.as_secs()
        );
        return false;
    }
    rearm(stream);
    let mut answer = TAKEN.to_vec();
    answer.extend_from_slice(&std::process::id().to_le_bytes());
    if let Err(e) = stream.write_all(&answer).and_then(|()| stream.flush()) {
        tracing::warn!("another launch was not answered: {e}");
        return false;
    }
    true
}

/// `work` on a thread of its own, so a launch waiting on the window
/// does not hold up the next one's wait.
fn on_own_thread(work: impl FnOnce() + Send + 'static) {
    if let Err(e) = std::thread::Builder::new()
        .name("instance-launch".into())
        .spawn(work)
    {
        tracing::warn!("no thread to serve a launch on: {e}; it opens its own window");
    }
}

/// What a launch came to.
pub enum Claim {
    /// No editor answered: this launch is the editor, and listens.
    Instance(Instance),
    /// A running editor, this process id, took the paths; this launch
    /// ends.
    Handed(u32),
    /// Neither: the address could not be had, it was another user's,
    /// or the editor at it did not answer. The launch runs a window of
    /// its own and listens for nobody.
    Alone(io::Error),
}

/// A claim, and whether a socket left by an editor that did not quit
/// cleanly was taken away first.
pub struct Claimed {
    pub claim: Claim,
    pub stale_removed: bool,
}

/// Where the user's editor listens.
#[derive(Clone, Debug)]
pub struct Address {
    #[cfg(unix)]
    socket: PathBuf,
    #[cfg(windows)]
    pipe: Vec<u16>,
    #[cfg(windows)]
    sid: String,
    shown: String,
}

impl std::fmt::Display for Address {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.shown)
    }
}

impl Address {
    /// The user's, for the editor whose configuration folder is
    /// `config`: a run with a folder of its own (a second profile, a
    /// test's) meets only editors of that folder. On Unix a socket
    /// named by the user id; on Windows a pipe named by the user's SID
    /// and the session. None where there is nowhere to put it.
    pub fn user(config: Option<&Path>) -> Option<Self> {
        sys::user(&config_key(config))
    }

    /// Hand the launch to the editor listening here, or become it.
    pub fn claim(&self, launch: &Launch) -> Claimed {
        sys::claim(self, launch)
    }
}

/// A short name for the configuration folder: a hash that stays the
/// same from one build to the next, as std's does not promise to.
pub fn config_key(config: Option<&Path>) -> String {
    let bytes = config.map(path_bytes).unwrap_or_default();
    let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    });
    format!("{:08x}", (hash ^ (hash >> 32)) as u32)
}

/// The editor listening, not yet serving: from the claim on, a thread
/// of its own accepts each launch as it connects and stamps it with
/// that moment, so a launch's wait for the window runs from when it
/// came, however long the start takes before `serve`; the launches
/// wait in a queue until the window can take them. Dropped unserved (a
/// start that failed before its window), the socket goes as a served
/// one's does, and the launches queued are let go.
pub struct Instance {
    launches: mpsc::Receiver<(sys::Stream, Instant)>,
    address: Address,
    removal: Served,
}

impl Instance {
    pub fn address(&self) -> &Address {
        &self.address
    }

    /// Serve on a thread of its own, each launch handed to `take`
    /// there as it comes with its `Ack`; `take` says whether it sent
    /// them on, and the launch is answered once the window says
    /// `Ack::taken`. The listening stops, and the socket goes, when
    /// what this returns is dropped or left.
    pub fn serve(self, take: impl Fn(Launch, Ack) -> bool + Send + 'static) -> Served {
        let Instance {
            launches, removal, ..
        } = self;
        let left = removal.left.clone();
        let take = Arc::new(std::sync::Mutex::new(take));
        let serve = move || {
            for (stream, since) in launches {
                if left.load(Ordering::SeqCst) {
                    // Closing: the launches still waiting are let go,
                    // each to a window of its own.
                    return;
                }
                let (left, take) = (left.clone(), take.clone());
                on_own_thread(move || sys::serve_launch(stream, since, &left, &take));
            }
        };
        if let Err(e) = std::thread::Builder::new()
            .name("instance".into())
            .spawn(serve)
        {
            tracing::warn!("no thread to serve other launches on: {e}");
        }
        removal
    }
}

/// The thread that accepts launches from the claim on, each sent with
/// the moment it was accepted; none, and no launch is heard.
fn accepting(work: impl FnOnce() + Send + 'static) {
    if let Err(e) = std::thread::Builder::new()
        .name("instance-accept".into())
        .spawn(work)
    {
        tracing::warn!("no thread to listen for other launches on: {e}");
    }
}

/// The editor serving. Dropped, or left, it answers no launch more and
/// the socket goes, so the next launch finds no editor rather than a
/// closing one.
pub struct Served {
    left: Arc<AtomicBool>,
    #[cfg(unix)]
    socket: Option<(PathBuf, (u64, u64))>,
}

impl Served {
    /// From the window's last moment, before the saves that follow it.
    pub fn leave(&mut self) {
        self.left.store(true, Ordering::SeqCst);
        #[cfg(unix)]
        if let Some((path, made)) = self.socket.take() {
            socket::remove(&path, made);
        }
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        self.leave();
    }
}

#[cfg(test)]
mod tests;
