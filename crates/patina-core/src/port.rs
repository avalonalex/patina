//! Port types for R7RS I/O operations
//!
//! Ports are Scheme objects representing input/output devices.
//! R7RS distinguishes:
//! - Input vs Output ports (direction)
//! - Textual vs Binary ports (kind)
//!
//! This module provides the infrastructure for string ports, stdio ports,
//! file ports, and (in the future) bytevector ports.

use crate::heap::{ExternalBytes, FilePortCharge};
use crate::source_map::SourceCursor;
use crate::vfs::{FileSystem, ReadPort, WritePort};
use std::cell::{Cell, RefCell};
use std::io::{self, BufRead, Read, Write};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

/// A Scheme port for I/O operations. Not `Clone`: a port has one state, and
/// whatever shares it shares the `Rc` the constructors answer, as a heap's
/// `PortTable` entry does (#785).
#[derive(Debug)]
pub struct Port {
    /// The mode used to open the port (not disjoint Scheme port predicates).
    pub kind: PortKind,
    /// Byte operations are supported by every backing store except strings.
    /// Kept after closing, like the direction and opening mode.
    supports_binary: bool,
    /// Input or output
    pub direction: PortDirection,
    /// The port's data.
    pub(crate) data: RefCell<PortData>,
    /// What reading the port has left behind ([`InputState`]).
    input: InputCells,
}

// With its `Rc`'s two counts a port is allocated in 256 bytes or fewer, the
// most macOS's fast small allocator takes: past them `open-output-string`
// cost 195 instructions more (5e.7, #1057).
const _: () = assert!(size_of::<Port>() + 2 * size_of::<usize>() <= 256);

/// What a port in memory, a string's or a bytevector's, holds against the
/// collector (5e.7, #1057): the bytes its buffer has room for, which a write
/// may double, as external bytes. Nothing before the port gets its heap
/// object ([`Port::hold_memory_charge`]). The port's data holds it beside the
/// buffer, so both go together: when the port closes, or with the port.
#[derive(Debug, Default)]
struct MemoryCharge {
    account: Option<ExternalBytes>,
    held: usize,
}

impl MemoryCharge {
    /// The buffer has room for `capacity` bytes now.
    #[inline]
    fn hold(&mut self, capacity: usize) {
        if capacity != self.held {
            self.change(capacity);
        }
    }

    #[cold]
    #[inline(never)]
    fn change(&mut self, capacity: usize) {
        if let Some(account) = &self.account {
            if capacity < self.held {
                account.release(self.held - capacity);
            } else {
                account.charge(capacity - self.held);
            }
            self.held = capacity;
        }
    }
}

impl Drop for MemoryCharge {
    fn drop(&mut self) {
        self.hold(0);
    }
}

/// Position shared by datum, character and byte reads. UTF-8 decoding carries
/// across byte operations, as does CRLF across calls. Invalid binary bytes
/// count as replacement characters for subsequent textual diagnostics.
#[derive(Debug, Clone, Copy)]
pub struct InputPosition {
    /// Bytes consumed, even when the last read split a UTF-8 character.
    pub byte_offset: usize,
    /// Completed characters consumed, including a leading signature.
    pub offset: usize,
    pub cursor: SourceCursor,
    pending: [u8; 4],
    pending_len: usize,
}

impl Default for InputPosition {
    fn default() -> Self {
        Self {
            byte_offset: 0,
            offset: 0,
            cursor: SourceCursor::START,
            pending: [0; 4],
            pending_len: 0,
        }
    }
}

impl InputPosition {
    fn character(&mut self, ch: char) {
        // A leading UTF-8 signature occupies bytes, but no source column.
        if self.offset != 0 || ch != '\u{feff}' {
            self.cursor.advance(ch);
        }
        self.offset += 1;
    }

    fn consume(&mut self, bytes: &[u8]) {
        self.byte_offset += bytes.len();
        for &byte in bytes {
            if self.pending_len > 0 && byte & 0xc0 != 0x80 {
                self.character('\u{fffd}');
                self.pending_len = 0;
            }
            if self.pending_len == 0 && byte < 0x80 {
                self.character(byte as char);
            } else if self.pending_len == 0 && !(0xc2..=0xf4).contains(&byte) {
                self.character('\u{fffd}');
            } else {
                self.pending[self.pending_len] = byte;
                self.pending_len += 1;
                if self.pending_len == utf8_char_len(self.pending[0]) {
                    let ch = std::str::from_utf8(&self.pending[..self.pending_len])
                        .ok()
                        .and_then(|s| s.chars().next())
                        .unwrap_or('\u{fffd}');
                    self.character(ch);
                    self.pending_len = 0;
                }
            }
        }
    }
}

/// Text a port has read from its source and not yet handed out.
///
/// Consumed from the front by moving an offset, so taking a character or a
/// datum off a long buffer does not copy what is left, and versioned, so a
/// reader sharing the buffer can tell whether another has taken or put back
/// text since it last looked.
#[derive(Debug, Default)]
struct Unread {
    text: String,
    /// Bytes at the front of `text` already consumed.
    start: usize,
    /// Changes whenever the unread text does.
    version: u64,
}

impl Unread {
    fn as_str(&self) -> &str {
        &self.text[self.start..]
    }

    fn is_empty(&self) -> bool {
        self.start == self.text.len()
    }

    fn consume(&mut self, bytes: usize) {
        self.start += bytes;
        debug_assert!(self.text.is_char_boundary(self.start));
        // Reclaim the consumed front once it is most of the buffer, so the
        // copy is paid for by what was consumed rather than on every call.
        if self.start == self.text.len() {
            self.text.clear();
            self.start = 0;
        } else if self.start > 4096 && self.start * 2 > self.text.len() {
            self.text.drain(..self.start);
            self.start = 0;
        }
        self.version += 1;
    }

    fn take(&mut self) -> String {
        let mut text = std::mem::take(&mut self.text);
        text.drain(..self.start);
        self.start = 0;
        self.version += 1;
        text
    }

    fn replace(&mut self, text: String) {
        self.text = text;
        self.start = 0;
        self.version += 1;
    }

    fn push_str(&mut self, text: &str) {
        self.text.push_str(text);
        self.version += 1;
    }
}

/// What reading an input leaves behind, for the next read of it. An output
/// port's stays as it was made.
#[derive(Debug, Default)]
struct InputState {
    /// Program text fetched a line at a time, but not yet executed. Runtime
    /// reads consume it before the source; byte reads move it into raw carry.
    unread: RefCell<Unread>,
    /// Reader directives follow the input.
    fold_case: Cell<bool>,
    position: RefCell<InputPosition>,
}

/// A port's [`InputState`]: in the port, or shared where something else reads
/// the same input, as every standard input port does ([`Port::stdin`]) and a
/// file input port's [`WholeCharReader`]. Standard input's is a case of its
/// own, so that a read asks one word whether it may wait
/// ([`Port::may_wait`]). A program can make string ports by
/// the hundred thousand between two collections, and a collection drops the
/// dead ones inside its pause, so theirs is no allocation of its own (#1250).
#[derive(Debug)]
enum InputCells {
    Own(InputState),
    Shared(Rc<InputState>),
    Stdin(Rc<InputState>),
}

impl std::ops::Deref for InputCells {
    type Target = InputState;

    #[inline]
    fn deref(&self) -> &InputState {
        match self {
            InputCells::Own(state) => state,
            InputCells::Shared(state) | InputCells::Stdin(state) => state,
        }
    }
}

thread_local! {
    /// The state of standard input. There is one standard input however many
    /// ports read it, so they share this: text one of them reads ahead and
    /// leaves unconsumed is still there for the next. A program read from
    /// standard input depends on it, because the reader running the program
    /// and the program's own reads take their text from the one stream.
    static STDIN_INPUT: Rc<InputState> = Rc::default();

    /// Raw lookahead shared by all stdin ports. Keep the consumed offset too,
    /// so reading a long buffered line byte by byte does not copy its tail.
    static STDIN_CARRY: RefCell<StdinCarry> = const {
        RefCell::new(StdinCarry { bytes: Vec::new(), position: 0, buffered: 0 })
    };
}

/// `STDIN_CARRY`'s contents.
#[derive(Default)]
struct StdinCarry {
    bytes: Vec<u8>,
    /// Bytes of `bytes` already consumed.
    position: usize,
    /// What Rust's own buffer of standard input holds ([`StdinSource`]).
    buffered: usize,
}

/// The number the next file port takes as it opens ([`FilePortData::opened`]).
static NEXT_FILE_PORT: AtomicU64 = AtomicU64::new(0);

/// Write out what every file output port still open on this thread's heaps
/// holds in its buffer, for a program that is ending, and return each port
/// that could not be written, with the reason.
///
/// A program need not close its ports, and what it wrote to one it left open
/// is kept, as chibi and Gauche keep it (#343). The process ends with
/// `std::process::exit`, which runs no destructor, so a writer's buffer that
/// nothing flushes first is lost.
///
/// The ports are those of every live heap's `PortTable` on the thread
/// (`heap::port_table`, #786), written in the order they were opened, across
/// heaps, as chibi writes them: two ports open on one file leave the later
/// one's output over the earlier one's. A port a host kept past its object,
/// or past its interpreter, is written out too, since the drain that let go
/// of it noted it. A port a host opens and never gives an object belongs to
/// no heap, and is the host's to write out.
///
/// The process may end in the middle of a call too, where the heap is full
/// (`heap/limit.rs`): a port that call has in use is passed over.
pub fn flush_open_output_files() -> Vec<(PathBuf, io::Error)> {
    let mut failures = Vec::new();
    for port in open_output_files_in_order() {
        if let Ok(mut data) = port.data.try_borrow_mut()
            && let PortData::File(FilePortData {
                path,
                handle: FileHandle::Output(writer),
                ..
            }) = &mut *data
            && let Err(error) = writer.flush()
        {
            failures.push((path.clone(), error));
        }
    }
    failures
}

/// The open file output ports of the thread's live heaps, each once, in the
/// order they were opened.
fn open_output_files_in_order() -> Vec<Rc<Port>> {
    let mut ports: Vec<(u64, Rc<Port>)> = crate::heap::open_output_files()
        .into_iter()
        .filter_map(|port| {
            let opened = match &*port.data.try_borrow().ok()? {
                PortData::File(file) => file.opened,
                _ => return None,
            };
            Some((opened, port))
        })
        .collect();
    ports.sort_unstable_by_key(|&(opened, _)| opened);
    ports.dedup_by_key(|&mut (opened, _)| opened);
    ports.into_iter().map(|(_, port)| port).collect()
}

/// The opening mode, independent of whether the port supports both kinds of I/O.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortKind {
    Textual,
    Binary,
}

/// Whether a port is for input or output
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortDirection {
    Input,
    Output,
}

/// The underlying data for a port
pub enum PortData {
    /// String port for textual I/O (in-memory)
    String(StringPortData),
    /// Bytevector port for binary I/O (in-memory)
    Bytevector(BytevectorPortData),
    /// Standard I/O (stdin, stdout, stderr)
    Stdio(StdioKind),
    /// File port for file I/O
    File(FilePortData),
    /// Closed port - no further operations allowed
    Closed,
}

// Manual Debug impl because BufReader/BufWriter don't implement Debug well
impl std::fmt::Debug for PortData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PortData::String(s) => f.debug_tuple("String").field(s).finish(),
            PortData::Bytevector(b) => f.debug_tuple("Bytevector").field(b).finish(),
            PortData::Stdio(k) => f.debug_tuple("Stdio").field(k).finish(),
            PortData::File(fp) => f.debug_struct("File").field("path", &fp.path).finish(),
            PortData::Closed => write!(f, "Closed"),
        }
    }
}

/// Data for a string-based port
#[derive(Debug)]
pub struct StringPortData {
    /// The string content
    pub content: String,
    /// Current read position (for input ports)
    pub position: usize,
    charge: MemoryCharge,
}

/// Data for a bytevector-based port (binary I/O)
#[derive(Debug)]
pub struct BytevectorPortData {
    /// The bytevector content
    pub content: Vec<u8>,
    /// Current read position (for input ports)
    pub position: usize,
    charge: MemoryCharge,
}

/// Decode the UTF-8 character at `position` in `bytes`, returning it with
/// its encoded length, or `None` at the end.
///
/// This is what lets the textual operations read from a *binary* port. R7RS
/// calls that an error (i.e. leaves it open), and both references allow it —
/// chibi's ports are byte-based underneath, and Gauche accepts it too — with
/// real code relying on the freedom: chibi-mime parses the header section of
/// a binary message port with `read-line` before switching to `read-u8` for
/// the body. Invalid UTF-8 is an error, exactly as on the file-port path.
fn decode_utf8_at(bytes: &[u8], position: usize) -> io::Result<Option<(char, usize)>> {
    if position >= bytes.len() {
        return Ok(None);
    }
    let end = (position + utf8_char_len(bytes[position])).min(bytes.len());
    let s = std::str::from_utf8(&bytes[position..end])
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    Ok(s.chars().next().map(|c| (c, c.len_utf8())))
}

/// The encoded length a UTF-8 lead byte announces. Invalid lead bytes
/// (stray continuations, ≥ 0xF8) are deliberately lumped into 4 and left
/// for `from_utf8` to reject — every caller validates the bytes it gathers.
/// The one home for this table; it used to be written out at each read site.
fn utf8_char_len(first: u8) -> usize {
    if first & 0x80 == 0 {
        1
    } else if first & 0xE0 == 0xC0 {
        2
    } else if first & 0xF0 == 0xE0 {
        3
    } else {
        4
    }
}

/// A stream reader, which can show the whole of the next character
/// without consuming any of it, wherever the chunks under it end.
///
/// `peek-char` has to look at a whole character without consuming any of it,
/// and a `BufRead` cannot always show one: `fill_buf` refills only an empty
/// buffer, so when a chunk ends inside a character the last thing in it is
/// that character's first bytes, and nothing short of consuming them brings
/// the rest. An ordinary text file over 8 KiB whose 8192nd byte falls inside a
/// character was enough to make `peek-char` fail (#410).
///
/// So the straddling character is assembled *here*, in `carry`, by
/// [`fill_char`](Self::fill_char): its buffered bytes are taken off the inner
/// reader, the rest follow, and `carry` is served ahead of the inner reader by
/// every method. That is what makes it sound. The bytes have moved, not gone,
/// and every read — of characters or of bytes — goes through this reader and
/// meets them in order. Parking the character in the port's text pushback
/// instead would have answered `peek-char` and lost the bytes to `read-u8` and
/// `read-bytevector`, which never look there: once per boundary, silently,
/// where there had been a loud error.
///
/// Datum reads use bounded character lookahead here too (#371). Unconsumed
/// bytes remain in this buffer, available to every kind of read. A program
/// arriving on stdin also returns its unread text here with [`unread`](Self::unread)
/// when its own reads switch from program text to raw bytes (#412).
///
/// Only character lookahead assembles characters. `fill_buf` hands out what
/// is buffered and waits for nothing more, as the inner reader
/// would: `peek-u8`, `u8-ready?` and `read_until` have no use for a whole
/// character, and waiting for one is a wait for bytes. On a file that costs
/// nothing; on a pipe the bytes may not be sent until what has already arrived
/// is answered, and the byte that was asked about is already there.
///
/// It is a concrete type in [`FileHandle::Input`], not one more boxed
/// `ReadPort`, so that a file input port cannot be built without it and
/// `peek-char` need not take it on trust. Stdin uses the same reader over its
/// borrowed lock, with lookahead shared between operations (#412).
pub struct WholeCharReader<R = Box<dyn ReadPort>> {
    inner: R,
    /// Characters that straddled a chunk, or unread stdin program text.
    /// Empty means every call goes to `inner`.
    carry: Vec<u8>,
    /// Bytes of `carry` already consumed.
    carry_pos: usize,
    /// The input's state, whose position every read moves.
    input: Rc<InputState>,
}

/// How many characters begin in `bytes`, if they are UTF-8.
pub fn utf8_chars(bytes: &[u8]) -> usize {
    bytes.iter().filter(|&&byte| byte & 0xC0 != 0x80).count()
}

/// The characters of `bytes` if they are `text`, or their number.
fn measure(bytes: &[u8], text: bool) -> usize {
    if text { utf8_chars(bytes) } else { bytes.len() }
}

/// The most room a reader's lookahead keeps once it is read: a large read
/// may have looked at a whole file ([`Port::ahead`]).
const LOOKAHEAD_KEPT: usize = 8 << 10;

impl<R: BufRead> WholeCharReader<R> {
    pub fn new(inner: R) -> Self {
        WholeCharReader {
            inner,
            carry: Vec::new(),
            carry_pos: 0,
            input: Rc::default(),
        }
    }

    fn carried(&self) -> &[u8] {
        &self.carry[self.carry_pos..]
    }

    /// Prepend unread bytes, for resuming stdin after reading program text.
    /// Every character and byte operation sees these bytes before the source.
    pub fn unread(&mut self, mut bytes: Vec<u8>) {
        if bytes.is_empty() {
            return;
        }
        bytes.extend_from_slice(self.carried());
        self.carry = bytes;
        self.carry_pos = 0;
    }

    /// Make at least `needed` bytes visible, stopping at EOF. Moving bytes
    /// into carry is lookahead, not consumption; every operation still sees them.
    fn fill_at_least(&mut self, needed: usize) -> io::Result<&[u8]> {
        if self.carried().is_empty() && self.inner.fill_buf()?.len() >= needed {
            return self.inner.fill_buf();
        }
        if self.carried().len() < needed && self.carry_pos > 0 {
            self.carry.drain(..self.carry_pos);
            self.carry_pos = 0;
        }
        while self.carried().len() < needed {
            let missing = needed - self.carried().len();
            let buf = match self.inner.fill_buf() {
                Ok(buf) => buf,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            };
            if buf.is_empty() {
                break;
            }
            let take = missing.min(buf.len());
            self.carry.extend_from_slice(&buf[..take]);
            self.inner.consume(take);
        }
        Ok(self.carried())
    }

    /// [`Port::ahead`], of this reader. Each character is a byte at least, so
    /// as many bytes as characters are missing are no more than a read of
    /// `count` would wait for.
    fn ahead(&mut self, count: usize, text: bool) -> io::Result<usize> {
        let (mut seen, mut found) = (0, 0);
        while found < count {
            let needed = seen + (count - found);
            let bytes = self.fill_at_least(needed)?;
            found += measure(&bytes[seen..], text);
            seen = bytes.len();
            if seen < needed {
                break;
            }
        }
        Ok(found)
    }

    /// The next whole character, without consuming its bytes.
    pub fn fill_char(&mut self) -> io::Result<&[u8]> {
        if self.carry_pos > 0 {
            return Ok(self.carried());
        }
        let needed = self
            .fill_at_least(1)?
            .first()
            .map_or(0, |&b| utf8_char_len(b));
        self.fill_at_least(needed)
    }

    /// Bounded character lookahead used by the lexer. Do not wait for a line
    /// or for characters past the requested one (a pipe may remain open).
    fn peek_char_at(&mut self, offset: usize) -> io::Result<Option<char>> {
        let mut byte = 0;
        for index in 0..=offset {
            let Some(&first) = self.fill_at_least(byte + 1)?.get(byte) else {
                return Ok(None);
            };
            let end = byte + utf8_char_len(first);
            let ch = decode_utf8_at(self.fill_at_least(end)?, byte)?;
            if index == offset {
                return Ok(ch.map(|(ch, _)| ch));
            }
            byte = end;
        }
        unreachable!()
    }
}

impl<R: BufRead> Read for WholeCharReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.carried().is_empty() {
            let n = self.inner.read(buf)?;
            self.input.position.borrow_mut().consume(&buf[..n]);
            return Ok(n);
        }
        // A short read, which `Read` allows: what is carried comes first, and
        // the caller comes back for the rest.
        let n = self.carried().len().min(buf.len());
        buf[..n].copy_from_slice(&self.carried()[..n]);
        self.consume(n);
        Ok(n)
    }
}

impl<R: BufRead> BufRead for WholeCharReader<R> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if self.carried().is_empty() {
            return self.inner.fill_buf();
        }
        Ok(self.carried())
    }

    fn consume(&mut self, amt: usize) {
        if amt == 0 {
            return;
        }
        if self.carried().is_empty() {
            if let Ok(bytes) = self.inner.fill_buf() {
                self.input
                    .position
                    .borrow_mut()
                    .consume(&bytes[..amt.min(bytes.len())]);
            }
            self.inner.consume(amt);
            return;
        }
        self.input
            .position
            .borrow_mut()
            .consume(&self.carried()[..amt.min(self.carried().len())]);
        self.carry_pos = (self.carry_pos + amt).min(self.carry.len());
        if self.carry_pos == self.carry.len() {
            self.carry.clear();
            self.carry.shrink_to(LOOKAHEAD_KEPT);
            self.carry_pos = 0;
        }
    }
}

/// Rust's standard input, with a count of the bytes its buffer holds, which
/// Rust does not tell: a read that finds some there waits for nothing
/// ([`Port::would_wait`]).
pub struct StdinSource<'a> {
    lock: io::StdinLock<'a>,
    buffered: usize,
}

impl Read for StdinSource<'_> {
    /// Always through the buffer, so that the count holds: a request larger
    /// than the buffer would go around it.
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        let bytes = self.fill_buf()?;
        let n = bytes.len().min(out.len());
        out[..n].copy_from_slice(&bytes[..n]);
        self.consume(n);
        Ok(n)
    }
}

impl BufRead for StdinSource<'_> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        let bytes = self.lock.fill_buf()?;
        self.buffered = bytes.len();
        Ok(bytes)
    }

    fn consume(&mut self, amt: usize) {
        self.lock.consume(amt);
        self.buffered = self.buffered.saturating_sub(amt);
    }
}

/// Borrow Rust's existing stdin buffer rather than adding a second buffer
/// that could hide future REPL input. Only our lookahead survives the lock.
fn with_stdin_reader<T>(f: impl FnOnce(&mut WholeCharReader<StdinSource<'_>>) -> T) -> T {
    STDIN_CARRY.with(|carry| {
        let StdinCarry {
            bytes,
            position,
            buffered,
        } = std::mem::take(&mut *carry.borrow_mut());
        let mut reader = WholeCharReader {
            inner: StdinSource {
                lock: io::stdin().lock(),
                buffered,
            },
            carry: bytes,
            carry_pos: position,
            input: STDIN_INPUT.with(Rc::clone),
        };
        let result = f(&mut reader);
        *carry.borrow_mut() = StdinCarry {
            bytes: reader.carry,
            position: reader.carry_pos,
            buffered: reader.inner.buffered,
        };
        result
    })
}

/// Whether standard input has nothing to read now, neither bytes nor its
/// end. A regular file always has one or the other, and what cannot be asked
/// counts as ready.
fn stdin_is_empty() -> bool {
    let mut stdin = libc::pollfd {
        fd: libc::STDIN_FILENO,
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: one `pollfd`, this frame's, which the call writes `revents`
    // of; with a timeout of 0 it returns at once, and it reads no byte.
    unsafe { libc::poll(&raw mut stdin, 1, 0) == 0 }
}

/// Fill `target` from `reader`, stopping short only where the source ends.
///
/// `Read::read` may return fewer bytes than it was given room for without
/// being at the end, and a buffered reader does: a request smaller than its
/// capacity is answered from what is left of the current chunk. Taking that
/// one count as final is what made `read-bytevector` return a short
/// bytevector in the *middle* of a file, where R7RS §6.13.2 lets a short
/// result mean only that the file ended (#414).
fn read_until_full_or_eof(reader: &mut dyn Read, target: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < target.len() {
        match reader.read(&mut target[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(filled)
}

/// Data for a file-based port
pub struct FilePortData {
    /// The file path (for display/debugging)
    pub path: PathBuf,
    /// The file handle - either a buffered reader or writer
    pub handle: FileHandle,
    /// What the port is charged while it is open: its buffer as external
    /// bytes, and its descriptor toward descriptor pressure (#607). Given to
    /// it when it gets its heap object (`Heap::alloc_port`), and dropped with
    /// the file, when the port is closed or its last `Rc` drops. Taken out
    /// earlier, by the collection that finds its object dead, when nothing
    /// else holds the port (`Port::take_file_charge`, #785). `None` for a
    /// port that never reached the heap.
    charge: Option<FilePortCharge>,
    /// The port's place among the file ports opened in the process, which
    /// exit writes the output ones out in ([`flush_open_output_files`]):
    /// a heap's table cannot tell it, since a freed entry is reused (#786).
    opened: u64,
}

impl FilePortData {
    fn new(path: &str, handle: FileHandle) -> Self {
        Self {
            path: PathBuf::from(path),
            handle,
            charge: None,
            opened: NEXT_FILE_PORT.fetch_add(1, Ordering::Relaxed),
        }
    }
}

/// Whether an open failed because descriptors ran out: `EMFILE`, this
/// process's table full, or `ENFILE`, the system's (#607). An open primitive
/// collects at its call and tries once more after either, since the
/// collection closes the file ports it finds dead. Elsewhere than Unix,
/// nothing is told apart.
pub fn out_of_descriptors(error: &io::Error) -> bool {
    #[cfg(unix)]
    {
        matches!(error.raw_os_error(), Some(libc::EMFILE | libc::ENFILE))
    }
    #[cfg(not(unix))]
    {
        let _ = error;
        false
    }
}

/// File handle - either input or output.
/// Uses trait objects so the underlying stream can come from any `FileSystem` impl;
/// the input one sits inside a [`WholeCharReader`], which `peek-char` needs.
pub enum FileHandle {
    Input(WholeCharReader),
    Output(Box<dyn WritePort>),
}

/// Which standard I/O stream
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StdioKind {
    Stdin,
    Stdout,
    Stderr,
}

impl Port {
    fn new_port(kind: PortKind, direction: PortDirection, data: PortData) -> Rc<Port> {
        let input = match &data {
            PortData::File(FilePortData {
                handle: FileHandle::Input(reader),
                ..
            }) => InputCells::Shared(Rc::clone(&reader.input)),
            _ => InputCells::Own(InputState::default()),
        };
        Rc::new(Port {
            kind,
            supports_binary: !matches!(data, PortData::String(_)),
            direction,
            data: RefCell::new(data),
            input,
        })
    }

    /// Create a new input string port
    pub fn new_input_string(content: String) -> Rc<Port> {
        Self::new_port(
            PortKind::Textual,
            PortDirection::Input,
            PortData::String(StringPortData {
                content,
                position: 0,
                charge: MemoryCharge::default(),
            }),
        )
    }

    /// Create a new output string port
    pub fn new_output_string() -> Rc<Port> {
        Self::new_port(
            PortKind::Textual,
            PortDirection::Output,
            PortData::String(StringPortData {
                content: String::new(),
                position: 0,
                charge: MemoryCharge::default(),
            }),
        )
    }

    /// Create a new input bytevector port (binary)
    pub fn new_input_bytevector(content: Vec<u8>) -> Rc<Port> {
        Self::new_port(
            PortKind::Binary,
            PortDirection::Input,
            PortData::Bytevector(BytevectorPortData {
                content,
                position: 0,
                charge: MemoryCharge::default(),
            }),
        )
    }

    /// Create a new output bytevector port (binary)
    pub fn new_output_bytevector() -> Rc<Port> {
        Self::new_port(
            PortKind::Binary,
            PortDirection::Output,
            PortData::Bytevector(BytevectorPortData {
                content: Vec::new(),
                position: 0,
                charge: MemoryCharge::default(),
            }),
        )
    }

    /// Create a stdin port. Every stdin port shares one buffer of unread
    /// text, since they all read the one stream.
    pub fn stdin() -> Rc<Port> {
        Rc::new(Port {
            kind: PortKind::Textual,
            supports_binary: true,
            direction: PortDirection::Input,
            data: RefCell::new(PortData::Stdio(StdioKind::Stdin)),
            input: InputCells::Stdin(STDIN_INPUT.with(Rc::clone)),
        })
    }

    /// Whether a read may wait for input to arrive, as one of standard input
    /// may. A pipe or a terminal opened by name counts as a file, which
    /// never does: the file system answers a reader, and no descriptor to
    /// ask.
    #[inline]
    pub fn may_wait(&self) -> bool {
        matches!(self.input, InputCells::Stdin(_))
    }

    /// Whether a read would wait now: standard input that is open, with
    /// nothing read ahead of the program and nothing arrived, its end
    /// included.
    pub fn would_wait(&self) -> bool {
        self.may_wait()
            && matches!(*self.data.borrow(), PortData::Stdio(StdioKind::Stdin))
            && self.input.unread.borrow().is_empty()
            && STDIN_CARRY.with(|carry| {
                let carry = carry.borrow();
                carry.position == carry.bytes.len() && carry.buffered == 0
            })
            && stdin_is_empty()
    }

    /// [`Port::would_wait`] of a read of a datum, which passes over the
    /// whitespace before it, as the end of the last datum's line: what has
    /// been read ahead of that goes first. It takes nothing from the system,
    /// which might be the end of a terminal's input, told only once.
    pub fn would_wait_for_datum(&self) -> bool {
        if self.may_wait() && matches!(*self.data.borrow(), PortData::Stdio(StdioKind::Stdin)) {
            self.with_stdin_reader(|reader| {
                while !reader.carried().is_empty() || reader.inner.buffered != 0 {
                    match reader.fill_buf() {
                        Ok([b' ' | b'\t' | b'\n' | b'\r', ..]) => reader.consume(1),
                        _ => break,
                    }
                }
            });
        }
        self.would_wait()
    }

    /// The consumed position, unaffected by lookahead or peeking.
    pub fn input_position(&self) -> InputPosition {
        *self.input.position.borrow()
    }

    /// Name used in diagnostics about input data, independently of the caller.
    pub fn input_name(&self) -> String {
        match &*self.data.borrow() {
            PortData::File(file) => file.path.display().to_string(),
            PortData::Stdio(StdioKind::Stdin) => "<stdin>".into(),
            PortData::String(_) => "<string port>".into(),
            PortData::Bytevector(_) => "<bytevector port>".into(),
            _ => "<port>".into(),
        }
    }

    /// Whether a preceding datum read enabled case folding on this input.
    pub fn fold_case(&self) -> bool {
        self.input.fold_case.get()
    }

    /// Save the mode at the consumed boundary, excluding unread lookahead.
    pub fn set_fold_case(&self, fold_case: bool) {
        self.input.fold_case.set(fold_case);
    }

    /// Create a stdout port
    pub fn stdout() -> Rc<Port> {
        Self::new_port(
            PortKind::Textual,
            PortDirection::Output,
            PortData::Stdio(StdioKind::Stdout),
        )
    }

    /// Create a stderr port
    pub fn stderr() -> Rc<Port> {
        Self::new_port(
            PortKind::Textual,
            PortDirection::Output,
            PortData::Stdio(StdioKind::Stderr),
        )
    }

    /// Read from stdin, including text the program reader left after its
    /// current form. The caller has checked that this is an open stdin port.
    /// Moving that text into the byte buffer makes partial UTF-8 byte reads
    /// safe and keeps datum, character and byte reads at one position (#412).
    pub fn with_stdin_reader<T>(
        &self,
        f: impl FnOnce(&mut WholeCharReader<StdinSource<'_>>) -> T,
    ) -> T {
        with_stdin_reader(|reader| {
            // Taking even an empty buffer changes its version: a datum read
            // can leave lookahead from a later line, which the program reader
            // must see when it resumes after this form.
            reader.unread(self.take_pushback().into_bytes());
            f(reader)
        })
    }

    /// Resume reading program text after Scheme code has used stdin as bytes.
    /// This conversion happens once per executed form, never per byte read.
    /// It preserves the program reader's source positions and its cached
    /// tokens when the unread bytes are the tail of a line it already saw.
    pub fn resume_stdin_text(&self) -> io::Result<()> {
        if matches!(*self.data.borrow(), PortData::Stdio(StdioKind::Stdin)) {
            STDIN_CARRY.with(|carry| -> io::Result<()> {
                let mut carry = carry.borrow_mut();
                let text = std::str::from_utf8(&carry.bytes[carry.position..])
                    .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
                if !text.is_empty() {
                    self.input.unread.borrow_mut().push_str(text);
                    carry.bytes.clear();
                    carry.position = 0;
                }
                Ok(())
            })?;
        }
        Ok(())
    }

    /// Open a file for reading via the given filesystem.
    pub fn open_input_file(path: &str, fs: &dyn FileSystem) -> io::Result<Rc<Port>> {
        let reader = fs.open_read(std::path::Path::new(path))?;
        Ok(Self::new_port(
            PortKind::Textual,
            PortDirection::Input,
            PortData::File(FilePortData::new(
                path,
                FileHandle::Input(WholeCharReader::new(reader)),
            )),
        ))
    }

    /// Open a file for writing (creates or truncates) via the given filesystem.
    pub fn open_output_file(path: &str, fs: &dyn FileSystem) -> io::Result<Rc<Port>> {
        let writer = fs.open_write(std::path::Path::new(path))?;
        Ok(Self::new_output_file(PortKind::Textual, path, writer))
    }

    /// A file output port, textual or binary.
    fn new_output_file(kind: PortKind, path: &str, writer: Box<dyn WritePort>) -> Rc<Port> {
        Self::new_port(
            kind,
            PortDirection::Output,
            PortData::File(FilePortData::new(path, FileHandle::Output(writer))),
        )
    }

    /// Open a binary file for reading via the given filesystem.
    pub fn open_binary_input_file(path: &str, fs: &dyn FileSystem) -> io::Result<Rc<Port>> {
        let reader = fs.open_read(std::path::Path::new(path))?;
        Ok(Self::new_port(
            PortKind::Binary,
            PortDirection::Input,
            PortData::File(FilePortData::new(
                path,
                FileHandle::Input(WholeCharReader::new(reader)),
            )),
        ))
    }

    /// Open a binary file for writing (creates or truncates) via the given filesystem.
    pub fn open_binary_output_file(path: &str, fs: &dyn FileSystem) -> io::Result<Rc<Port>> {
        let writer = fs.open_write(std::path::Path::new(path))?;
        Ok(Self::new_output_file(PortKind::Binary, path, writer))
    }

    /// Take the buffered pushback text, leaving the buffer empty.
    /// Used by `read` to resume from text it previously buffered.
    pub fn take_pushback(&self) -> String {
        self.input.unread.borrow_mut().take()
    }

    /// Store text that was read from the underlying source but not
    /// consumed. Textual input operations deliver it before reading
    /// from the source again.
    pub fn set_pushback(&self, text: String) {
        self.input.unread.borrow_mut().replace(text);
    }

    /// A copy of the text read from the source and not yet consumed.
    pub fn unread_text(&self) -> String {
        self.input.unread.borrow().as_str().to_owned()
    }

    /// The length in bytes of the text read from the source and not yet
    /// consumed.
    pub fn unread_len(&self) -> usize {
        self.input.unread.borrow().as_str().len()
    }

    /// Consume the first `bytes` bytes of the unread text, which must end on
    /// a character boundary.
    pub fn consume_unread(&self, bytes: usize) {
        let mut unread = self.input.unread.borrow_mut();
        self.input
            .position
            .borrow_mut()
            .consume(&unread.as_str().as_bytes()[..bytes]);
        unread.consume(bytes);
    }

    /// A number that changes whenever the unread text does, whichever port
    /// sharing it consumed, replaced or added to it.
    pub fn unread_version(&self) -> u64 {
        self.input.unread.borrow().version
    }

    /// Read the next line from the source onto the end of the unread text and
    /// return it, or `None` at the end of the source.
    ///
    /// For a reader that has to see a line before it knows how much of the
    /// line to consume, and that leaves the rest readable through the port.
    pub fn pull_line(&self) -> io::Result<Option<String>> {
        if self.direction != PortDirection::Input {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not an input port",
            ));
        }
        // Pulling program text is lookahead. Its cursor advances when the
        // program reader commits a form or the running program consumes it.
        let position = self.input_position();
        let result = self.read_line_from_source();
        *self.input.position.borrow_mut() = position;
        let line = result?;
        if let Some(line) = &line {
            self.input.unread.borrow_mut().push_str(line);
        }
        Ok(line)
    }

    /// The bytes that a write of `bytes` more makes the buffer of a port in
    /// memory grow by: it doubles, or grows to what the write needs. 0 for
    /// any other port.
    #[inline]
    pub fn growth(&self, bytes: usize) -> usize {
        let (len, capacity) = match &*self.data.borrow() {
            PortData::String(s) => (s.content.len(), s.content.capacity()),
            PortData::Bytevector(b) => (b.content.len(), b.content.capacity()),
            _ => return 0,
        };
        if bytes <= capacity - len {
            return 0;
        }
        len.saturating_add(bytes).max(capacity.saturating_mul(2)) - capacity
    }

    /// How much an input port has ahead, up to `count` or a little more, and
    /// taking none: characters if `text`, and otherwise bytes. A file's or a
    /// pipe's are read into the port's lookahead, which every later read
    /// finds first. Waits only where a read of `count` would.
    pub fn ahead(&self, count: usize, text: bool) -> io::Result<usize> {
        let mut data = self.data.borrow_mut();
        if let PortData::Stdio(StdioKind::Stdin) = &*data {
            // Whose reader takes the unread text over.
            return self.with_stdin_reader(|reader| reader.ahead(count, text));
        }
        let unread = self.input.unread.borrow();
        let unread = measure(unread.as_str().as_bytes(), text);
        let ahead = match &mut *data {
            PortData::String(s) => measure(&s.content.as_bytes()[s.position..], text),
            PortData::Bytevector(b) => measure(&b.content[b.position..], text),
            PortData::File(FilePortData {
                handle: FileHandle::Input(reader),
                ..
            }) => reader.ahead(count.saturating_sub(unread), text)?,
            _ => 0,
        };
        Ok(unread + ahead)
    }

    /// Charge a port in memory for its buffer from now on, to the account
    /// `account` answers: `Heap::alloc_port`'s. Any other port is charged
    /// nothing, and neither is one whose object has been made already.
    pub(crate) fn hold_memory_charge(&self, account: impl FnOnce() -> ExternalBytes) {
        let mut data = self.data.borrow_mut();
        let (charge, capacity) = match &mut *data {
            PortData::String(s) => (&mut s.charge, s.content.capacity()),
            PortData::Bytevector(b) => (&mut b.charge, b.content.capacity()),
            _ => return,
        };
        charge.account.get_or_insert_with(account);
        charge.hold(capacity);
    }

    /// Give an open file port the charge `charge` makes, unless it holds one
    /// already: `Heap::alloc_port`'s part of descriptor pressure (#607).
    /// `charge` is called only for an open file port without one, so a port
    /// that gets a second heap object, or any other port, is charged nothing.
    /// Answers whether the port is an open file port, whose drop flushes
    /// and closes the file, so that `alloc_port` registers its object with
    /// the `FinalRegistry` (#785).
    pub(crate) fn hold_file_charge(&self, charge: impl FnOnce() -> FilePortCharge) -> bool {
        let PortData::File(file) = &mut *self.data.borrow_mut() else {
            return false;
        };
        if file.charge.is_none() {
            file.charge = Some(charge());
        }
        true
    }

    /// Take an open file port's charge out of it, for a collection that
    /// found its object dead, before the drain closes it (#785): the port
    /// is still open, but L and descriptor pressure count it no more. `None`
    /// for any other port, or one whose data something is using.
    pub(crate) fn take_file_charge(&self) -> Option<FilePortCharge> {
        match &mut *self.data.try_borrow_mut().ok()? {
            PortData::File(file) => file.charge.take(),
            _ => None,
        }
    }

    /// Check if port is open
    pub fn is_open(&self) -> bool {
        !matches!(*self.data.borrow(), PortData::Closed)
    }

    /// Check if this is an input port
    pub fn is_input(&self) -> bool {
        self.direction == PortDirection::Input
    }

    /// Check if this is an output port
    pub fn is_output(&self) -> bool {
        self.direction == PortDirection::Output
    }

    /// Whether this port was *opened* as a textual one.
    ///
    /// Not what `textual-port?` answers: the textual operations work on a
    /// binary port too, in both directions, so to Scheme every port is
    /// textual (see `textual_port_p`). Byte support depends on the backing
    /// store instead: only string ports refuse byte operations (#412).
    pub fn is_textual(&self) -> bool {
        self.kind == PortKind::Textual
    }

    /// Whether the backing store supports bytes, including after closing.
    pub fn is_binary(&self) -> bool {
        self.supports_binary
    }

    /// Close the port. For file output ports, finalizes (flushes) the writer first.
    pub fn close(&self) {
        self.input.unread.borrow_mut().replace(String::new());
        let mut data = self.data.borrow_mut();
        // Finalize write ports before closing
        if let PortData::File(ref mut fp) = *data
            && let FileHandle::Output(ref mut writer) = fp.handle
        {
            let _ = writer.finalize();
        }
        *data = PortData::Closed;
    }

    /// Read a single character from an input port
    /// Returns None if EOF or port is closed/not readable
    pub fn read_char(&self) -> io::Result<Option<char>> {
        if self.direction != PortDirection::Input {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not an input port",
            ));
        }

        // Found once: a program can read a character at a time.
        let input: &InputState = &self.input;
        // Deliver buffered pushback text before reading the source
        if !input.unread.borrow().is_empty() {
            let mut pb = input.unread.borrow_mut();
            if let Some(ch) = pb.as_str().chars().next() {
                input
                    .position
                    .borrow_mut()
                    .consume(&pb.as_str().as_bytes()[..ch.len_utf8()]);
                pb.consume(ch.len_utf8());
                return Ok(Some(ch));
            }
        }

        let mut data = self.data.borrow_mut();
        match &mut *data {
            PortData::String(s) => {
                if s.position >= s.content.len() {
                    return Ok(None); // EOF
                }
                // Get character at position (handle UTF-8)
                let remaining = &s.content[s.position..];
                if let Some(ch) = remaining.chars().next() {
                    input
                        .position
                        .borrow_mut()
                        .consume(&remaining.as_bytes()[..ch.len_utf8()]);
                    s.position += ch.len_utf8();
                    Ok(Some(ch))
                } else {
                    Ok(None)
                }
            }
            PortData::Stdio(StdioKind::Stdin) => self.with_stdin_reader(|reader| {
                let mut buf = [0u8; 4];
                if reader.read(&mut buf[..1])? == 0 {
                    return Ok(None);
                }
                let len = utf8_char_len(buf[0]);
                reader.read_exact(&mut buf[1..len])?;
                decode_utf8_at(&buf[..len], 0).map(|ch| ch.map(|(ch, _)| ch))
            }),
            PortData::Stdio(_) => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not an input port",
            )),
            PortData::File(fp) => {
                if let FileHandle::Input(ref mut reader) = fp.handle {
                    let mut buf = [0u8; 4]; // Max UTF-8 char size
                    match reader.read(&mut buf[..1]) {
                        Ok(0) => Ok(None), // EOF
                        Ok(_) => {
                            // Determine UTF-8 character length from first byte
                            let char_len = utf8_char_len(buf[0]);
                            if char_len > 1 {
                                reader.read_exact(&mut buf[1..char_len])?;
                            }
                            let s = std::str::from_utf8(&buf[..char_len])
                                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
                            Ok(s.chars().next())
                        }
                        Err(e) => Err(e),
                    }
                } else {
                    Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "not an input file port",
                    ))
                }
            }
            // Textual reads from a binary port decode UTF-8 in place — see
            // `decode_utf8_at` for why this is allowed at all.
            PortData::Bytevector(b) => match decode_utf8_at(&b.content, b.position)? {
                Some((ch, len)) => {
                    input
                        .position
                        .borrow_mut()
                        .consume(&b.content[b.position..b.position + len]);
                    b.position += len;
                    Ok(Some(ch))
                }
                None => Ok(None),
            },
            PortData::Closed => Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "port is closed",
            )),
        }
    }

    /// Read a single byte from a binary input port
    /// Returns None if EOF or port is closed/not readable
    pub fn read_u8(&self) -> io::Result<Option<u8>> {
        if self.direction != PortDirection::Input {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not an input port",
            ));
        }

        let mut data = self.data.borrow_mut();
        match &mut *data {
            PortData::Bytevector(b) => {
                if b.position >= b.content.len() {
                    return Ok(None); // EOF
                }
                let byte = b.content[b.position];
                b.position += 1;
                self.input.position.borrow_mut().consume(&[byte]);
                Ok(Some(byte))
            }
            PortData::Stdio(StdioKind::Stdin) => self.with_stdin_reader(|reader| {
                let mut buf = [0u8; 1];
                match reader.read(&mut buf)? {
                    0 => Ok(None),
                    _ => Ok(Some(buf[0])),
                }
            }),
            PortData::Stdio(_) => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not an input port",
            )),
            PortData::File(fp) => {
                if let FileHandle::Input(ref mut reader) = fp.handle {
                    let mut buf = [0u8; 1];
                    match reader.read(&mut buf) {
                        Ok(0) => Ok(None), // EOF
                        Ok(_) => Ok(Some(buf[0])),
                        Err(e) => Err(e),
                    }
                } else {
                    Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "not an input file port",
                    ))
                }
            }
            PortData::String(_) => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "read-u8: not a binary port",
            )),
            PortData::Closed => Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "port is closed",
            )),
        }
    }

    /// Peek at the next byte without consuming it
    pub fn peek_u8(&self) -> io::Result<Option<u8>> {
        if self.direction != PortDirection::Input {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not an input port",
            ));
        }

        let mut data = self.data.borrow_mut();
        match &mut *data {
            PortData::Bytevector(b) => {
                if b.position >= b.content.len() {
                    return Ok(None); // EOF
                }
                Ok(Some(b.content[b.position]))
            }
            PortData::Stdio(StdioKind::Stdin) => {
                self.with_stdin_reader(|reader| Ok(reader.fill_buf()?.first().copied()))
            }
            PortData::Stdio(_) => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not an input port",
            )),
            PortData::File(fp) => {
                if let FileHandle::Input(ref mut reader) = fp.handle {
                    let buf = reader.fill_buf()?;
                    if buf.is_empty() {
                        return Ok(None);
                    }
                    Ok(Some(buf[0]))
                } else {
                    Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "not an input file port",
                    ))
                }
            }
            PortData::String(_) => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "peek-u8: not a binary port",
            )),
            PortData::Closed => Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "port is closed",
            )),
        }
    }

    /// Whether a byte read would not wait: R7RS 6.13.2 counts end of file as
    /// ready, since a read there answers the eof object at once (#741).
    pub fn u8_ready(&self) -> io::Result<bool> {
        if self.direction != PortDirection::Input {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not an input port",
            ));
        }

        let mut data = self.data.borrow_mut();
        match &mut *data {
            // A read of an in-memory port never waits.
            PortData::Bytevector(_) => Ok(true),
            PortData::Stdio(StdioKind::Stdin) => {
                // For stdin, we'd need platform-specific non-blocking check
                // For now, assume always ready (conservative)
                Ok(true)
            }
            PortData::Stdio(_) => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not an input port",
            )),
            PortData::File(fp) => {
                if let FileHandle::Input(ref mut reader) = fp.handle {
                    // The buffer comes back empty only at end of file: a read
                    // waits on neither.
                    reader.fill_buf()?;
                    Ok(true)
                } else {
                    Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "not an input file port",
                    ))
                }
            }
            PortData::String(_) => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "u8-ready?: not a binary port",
            )),
            PortData::Closed => Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "port is closed",
            )),
        }
    }

    /// Write a single byte to a binary output port
    pub fn write_u8(&self, byte: u8) -> io::Result<()> {
        if self.direction != PortDirection::Output {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not an output port",
            ));
        }

        let mut data = self.data.borrow_mut();
        match &mut *data {
            PortData::Bytevector(b) => {
                b.content.push(byte);
                b.charge.hold(b.content.capacity());
                Ok(())
            }
            PortData::Stdio(StdioKind::Stdout) => {
                io::stdout().write_all(&[byte])?;
                io::stdout().flush()
            }
            PortData::Stdio(StdioKind::Stderr) => {
                io::stderr().write_all(&[byte])?;
                io::stderr().flush()
            }
            PortData::Stdio(StdioKind::Stdin) => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not an output port",
            )),
            PortData::File(fp) => {
                if let FileHandle::Output(ref mut writer) = fp.handle {
                    writer.write_all(&[byte])
                } else {
                    Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "not an output file port",
                    ))
                }
            }
            PortData::String(_) => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "write-u8: not a binary port",
            )),
            PortData::Closed => Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "port is closed",
            )),
        }
    }

    /// Peek at the next character without consuming it
    pub fn peek_char(&self) -> io::Result<Option<char>> {
        self.peek_char_at(0)
    }

    /// Look ahead by a bounded number of characters without consuming them.
    /// The bytes remain available to character and binary operations alike.
    pub fn peek_char_at(&self, mut offset: usize) -> io::Result<Option<char>> {
        if self.direction != PortDirection::Input {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not an input port",
            ));
        }
        {
            let pb = self.input.unread.borrow();
            for ch in pb.as_str().chars() {
                if offset == 0 {
                    return Ok(Some(ch));
                }
                offset -= 1;
            }
        }
        let mut data = self.data.borrow_mut();
        match &mut *data {
            PortData::String(s) => Ok(s.content[s.position..].chars().nth(offset)),
            // Pushback was already accounted for above; don't move it again.
            PortData::Stdio(StdioKind::Stdin) => with_stdin_reader(|r| r.peek_char_at(offset)),
            PortData::File(FilePortData {
                handle: FileHandle::Input(r),
                ..
            }) => r.peek_char_at(offset),
            PortData::Bytevector(b) => {
                let mut byte = b.position;
                for index in 0..=offset {
                    let Some((ch, len)) = decode_utf8_at(&b.content, byte)? else {
                        return Ok(None);
                    };
                    if index == offset {
                        return Ok(Some(ch));
                    }
                    byte += len;
                }
                unreachable!()
            }
            PortData::Closed => Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "port is closed",
            )),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not an input port",
            )),
        }
    }

    /// Whether a character read would not wait: R7RS 6.13.2 counts end of
    /// file as ready, since a read there answers the eof object at once
    /// (#741).
    pub fn char_ready(&self) -> io::Result<bool> {
        if self.direction != PortDirection::Input {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not an input port",
            ));
        }

        if !self.input.unread.borrow().is_empty() {
            return Ok(true);
        }

        let mut data = self.data.borrow_mut();
        match &mut *data {
            // A read of an in-memory port never waits.
            PortData::String(_) => Ok(true),
            PortData::Stdio(StdioKind::Stdin) => {
                // For stdin, we'd need platform-specific non-blocking check
                // For now, assume always ready (conservative)
                Ok(true)
            }
            PortData::Stdio(_) => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not an input port",
            )),
            PortData::File(fp) => {
                if let FileHandle::Input(ref mut reader) = fp.handle {
                    // The buffer comes back empty only at end of file: a read
                    // waits on neither.
                    reader.fill_buf()?;
                    Ok(true)
                } else {
                    Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "not an input file port",
                    ))
                }
            }
            PortData::Bytevector(_) => Ok(true),
            PortData::Closed => Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "port is closed",
            )),
        }
    }

    /// Write a string to an output port
    pub fn write_string(&self, s: &str) -> io::Result<()> {
        if self.direction != PortDirection::Output {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not an output port",
            ));
        }

        let mut data = self.data.borrow_mut();
        match &mut *data {
            PortData::String(port_data) => {
                port_data.content.push_str(s);
                port_data.charge.hold(port_data.content.capacity());
                Ok(())
            }
            PortData::Stdio(StdioKind::Stdout) => {
                print!("{}", s);
                io::stdout().flush()
            }
            PortData::Stdio(StdioKind::Stderr) => {
                eprint!("{}", s);
                io::stderr().flush()
            }
            PortData::Stdio(StdioKind::Stdin) => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not an output port",
            )),
            PortData::File(fp) => {
                if let FileHandle::Output(ref mut writer) = fp.handle {
                    writer.write_all(s.as_bytes())
                } else {
                    Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "not an output file port",
                    ))
                }
            }
            // Text goes into a binary port as the UTF-8 it is read back out
            // of one as (`decode_utf8_at`) — the same freedom, in the other
            // direction, and both references take it too. Refusing here while
            // the reads were allowed was half a decision: chibi-binary-record
            // writes its string and character fields to a bytevector port
            // with `write-string` and `write-char`, between `write-u8`s, and
            // everything built on it (chibi-tar) stopped at this arm (#404).
            // A binary *file* port never refused: the `File` arm above writes
            // bytes whatever kind the port was opened as.
            PortData::Bytevector(port_data) => {
                port_data.content.extend_from_slice(s.as_bytes());
                port_data.charge.hold(port_data.content.capacity());
                Ok(())
            }
            PortData::Closed => Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "port is closed",
            )),
        }
    }

    /// Write a single character to an output port
    pub fn write_char(&self, c: char) -> io::Result<()> {
        let mut buf = [0u8; 4];
        let s = c.encode_utf8(&mut buf);
        self.write_string(s)
    }

    /// Flush output port buffer
    pub fn flush(&self) -> io::Result<()> {
        if self.direction != PortDirection::Output {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not an output port",
            ));
        }

        let mut data = self.data.borrow_mut();
        match &mut *data {
            PortData::String(_) => Ok(()),     // String ports don't need flushing
            PortData::Bytevector(_) => Ok(()), // Bytevector ports don't need flushing
            PortData::Stdio(StdioKind::Stdout) => io::stdout().flush(),
            PortData::Stdio(StdioKind::Stderr) => io::stderr().flush(),
            PortData::Stdio(StdioKind::Stdin) => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not an output port",
            )),
            PortData::File(fp) => {
                if let FileHandle::Output(ref mut writer) = fp.handle {
                    writer.flush()
                } else {
                    Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "not an output file port",
                    ))
                }
            }
            PortData::Closed => Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "port is closed",
            )),
        }
    }

    /// Get the accumulated string from an output string port
    pub fn get_output_string(&self) -> io::Result<String> {
        if self.direction != PortDirection::Output {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not an output port",
            ));
        }

        let data = self.data.borrow();
        match &*data {
            PortData::String(s) => Ok(s.content.clone()),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not a string port",
            )),
        }
    }

    /// Get the accumulated bytevector from an output bytevector port
    pub fn get_output_bytevector(&self) -> io::Result<Vec<u8>> {
        if self.direction != PortDirection::Output {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not an output port",
            ));
        }

        let data = self.data.borrow();
        match &*data {
            PortData::Bytevector(b) => Ok(b.content.clone()),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not a bytevector port",
            )),
        }
    }

    /// Read up to k bytes from a binary input port
    /// Returns a Vec<u8> of up to k bytes, or None if EOF before reading any
    pub fn read_bytevector(&self, k: usize) -> io::Result<Option<Vec<u8>>> {
        if self.direction != PortDirection::Input {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not an input port",
            ));
        }

        if k == 0 {
            return Ok(Some(Vec::new()));
        }

        let mut data = self.data.borrow_mut();
        match &mut *data {
            PortData::Bytevector(b) => {
                if b.position >= b.content.len() {
                    return Ok(None); // EOF
                }
                let available = b.content.len() - b.position;
                let to_read = std::cmp::min(k, available);
                let result = b.content[b.position..b.position + to_read].to_vec();
                b.position += to_read;
                self.input.position.borrow_mut().consume(&result);
                Ok(Some(result))
            }
            PortData::Stdio(StdioKind::Stdin) => self.with_stdin_reader(|reader| {
                let mut buf = Vec::new();
                match reader.take(k as u64).read_to_end(&mut buf)? {
                    0 => Ok(None),
                    _ => Ok(Some(buf)),
                }
            }),
            PortData::Stdio(_) => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not an input port",
            )),
            PortData::File(fp) => {
                if let FileHandle::Input(ref mut reader) = fp.handle {
                    // k limits consumption, not allocation (#417). Grow with
                    // the bytes read, retrying short/interrupted reads until
                    // that limit or EOF, as read-bytevector! does (#414).
                    let mut buf = Vec::new();
                    match reader.take(k as u64).read_to_end(&mut buf)? {
                        0 => Ok(None), // EOF
                        _ => Ok(Some(buf)),
                    }
                } else {
                    Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "not an input file port",
                    ))
                }
            }
            PortData::String(_) => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "read-bytevector: not a binary port",
            )),
            PortData::Closed => Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "port is closed",
            )),
        }
    }

    /// Read into a bytevector at specified start position
    /// Returns number of bytes read, or None if EOF before reading any
    pub fn read_bytevector_into(
        &self,
        buf: &mut [u8],
        start: usize,
        end: usize,
    ) -> io::Result<Option<usize>> {
        if self.direction != PortDirection::Input {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not an input port",
            ));
        }

        if start >= end || start >= buf.len() {
            return Ok(Some(0));
        }

        let actual_end = std::cmp::min(end, buf.len());
        let target = &mut buf[start..actual_end];

        let mut data = self.data.borrow_mut();
        match &mut *data {
            PortData::Bytevector(b) => {
                if b.position >= b.content.len() {
                    return Ok(None); // EOF
                }
                let available = b.content.len() - b.position;
                let to_read = std::cmp::min(target.len(), available);
                target[..to_read].copy_from_slice(&b.content[b.position..b.position + to_read]);
                b.position += to_read;
                self.input.position.borrow_mut().consume(&target[..to_read]);
                Ok(Some(to_read))
            }
            PortData::Stdio(StdioKind::Stdin) => {
                self.with_stdin_reader(|reader| match read_until_full_or_eof(reader, target)? {
                    0 => Ok(None),
                    n => Ok(Some(n)),
                })
            }
            PortData::Stdio(_) => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not an input port",
            )),
            PortData::File(fp) => {
                if let FileHandle::Input(ref mut reader) = fp.handle {
                    match read_until_full_or_eof(reader, target)? {
                        0 => Ok(None), // EOF
                        n => Ok(Some(n)),
                    }
                } else {
                    Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "not an input file port",
                    ))
                }
            }
            PortData::String(_) => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "read-bytevector!: not a binary port",
            )),
            PortData::Closed => Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "port is closed",
            )),
        }
    }

    /// Write bytes from a bytevector to an output port
    pub fn write_bytevector(&self, bytes: &[u8]) -> io::Result<()> {
        if self.direction != PortDirection::Output {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not an output port",
            ));
        }

        let mut data = self.data.borrow_mut();
        match &mut *data {
            PortData::Bytevector(b) => {
                b.content.extend_from_slice(bytes);
                b.charge.hold(b.content.capacity());
                Ok(())
            }
            PortData::Stdio(StdioKind::Stdout) => {
                io::stdout().write_all(bytes)?;
                io::stdout().flush()
            }
            PortData::Stdio(StdioKind::Stderr) => {
                io::stderr().write_all(bytes)?;
                io::stderr().flush()
            }
            PortData::Stdio(StdioKind::Stdin) => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not an output port",
            )),
            PortData::File(fp) => {
                if let FileHandle::Output(ref mut writer) = fp.handle {
                    writer.write_all(bytes)
                } else {
                    Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "not an output file port",
                    ))
                }
            }
            PortData::String(_) => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "write-bytevector: not a binary port",
            )),
            PortData::Closed => Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "port is closed",
            )),
        }
    }

    /// Read a line from an input port (including newline if present)
    pub fn read_line(&self) -> io::Result<Option<String>> {
        if self.direction != PortDirection::Input {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not an input port",
            ));
        }

        // Buffered pushback text comes first. If it holds a complete line,
        // return it; otherwise it is the start of a line whose remainder
        // still has to come from the source.
        {
            let mut pb = self.input.unread.borrow_mut();
            if let Some(newline_pos) = pb.as_str().find('\n') {
                let line = pb.as_str()[..=newline_pos].to_owned();
                self.input.position.borrow_mut().consume(line.as_bytes());
                pb.consume(newline_pos + 1);
                return Ok(Some(line));
            }
        }
        let mut prefix = self.take_pushback();
        self.input.position.borrow_mut().consume(prefix.as_bytes());
        match self.read_line_from_source()? {
            Some(line) => {
                prefix.push_str(&line);
                Ok(Some(prefix))
            }
            None if prefix.is_empty() => Ok(None),
            None => Ok(Some(prefix)),
        }
    }

    /// Read a line from the underlying source, bypassing the pushback buffer
    fn read_line_from_source(&self) -> io::Result<Option<String>> {
        let mut data = self.data.borrow_mut();
        match &mut *data {
            PortData::String(s) => {
                if s.position >= s.content.len() {
                    return Ok(None); // EOF
                }
                let remaining = &s.content[s.position..];
                if let Some(newline_pos) = remaining.find('\n') {
                    let line = remaining[..=newline_pos].to_string();
                    self.input.position.borrow_mut().consume(line.as_bytes());
                    s.position += line.len();
                    Ok(Some(line))
                } else {
                    // No newline, return rest of content
                    let line = remaining.to_string();
                    self.input.position.borrow_mut().consume(line.as_bytes());
                    s.position = s.content.len();
                    Ok(Some(line))
                }
            }
            PortData::Stdio(StdioKind::Stdin) => with_stdin_reader(|reader| {
                let mut line = String::new();
                match reader.read_line(&mut line)? {
                    0 => Ok(None),
                    _ => Ok(Some(line)),
                }
            }),
            PortData::Stdio(_) => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not an input port",
            )),
            PortData::File(fp) => {
                if let FileHandle::Input(ref mut reader) = fp.handle {
                    let mut line = String::new();
                    match reader.read_line(&mut line) {
                        Ok(0) => Ok(None), // EOF
                        Ok(_) => Ok(Some(line)),
                        Err(e) => Err(e),
                    }
                } else {
                    Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "not an input file port",
                    ))
                }
            }
            PortData::Bytevector(b) => {
                if b.position >= b.content.len() {
                    return Ok(None);
                }
                let remaining = &b.content[b.position..];
                let end = remaining
                    .iter()
                    .position(|&byte| byte == b'\n')
                    .map(|i| i + 1)
                    .unwrap_or(remaining.len());
                let line = std::str::from_utf8(&remaining[..end])
                    .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?
                    .to_string();
                b.position += end;
                self.input.position.borrow_mut().consume(line.as_bytes());
                Ok(Some(line))
            }
            PortData::Closed => Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "port is closed",
            )),
        }
    }
}

impl std::fmt::Display for Port {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let dir = match self.direction {
            PortDirection::Input => "input",
            PortDirection::Output => "output",
        };
        let kind = match self.kind {
            PortKind::Textual => "textual",
            PortKind::Binary => "binary",
        };
        let data = self.data.borrow();
        let source = match &*data {
            PortData::String(_) => "string".to_string(),
            PortData::Bytevector(_) => "bytevector".to_string(),
            PortData::Stdio(StdioKind::Stdin) => "stdin".to_string(),
            PortData::Stdio(StdioKind::Stdout) => "stdout".to_string(),
            PortData::Stdio(StdioKind::Stderr) => "stderr".to_string(),
            PortData::File(fp) => fp.path.display().to_string(),
            PortData::Closed => "closed".to_string(),
        };
        write!(f, "#<{}-{}-port:{}>", kind, dir, source)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_input_operation_updates_one_cursor_but_peeking_does_not() {
        let fs = crate::vfs::MemoryFs::new();
        let text = "λ\r\nαx\n  next";
        fs.add_file("/cursor", text.as_bytes().to_vec());
        for port in [
            Port::new_input_bytevector(text.as_bytes().to_vec()),
            Port::open_input_file("/cursor", &fs).unwrap(),
        ] {
            let clone = Rc::clone(&port);
            assert_eq!(port.peek_char_at(4).unwrap(), Some('x'));
            assert_eq!(port.input_position().offset, 0);
            assert_eq!(port.read_u8().unwrap(), Some(0xce));
            assert_eq!(clone.input_position().cursor.column, 1);
            let mut bytes = [0; 2];
            assert_eq!(
                clone.read_bytevector_into(&mut bytes, 0, 2).unwrap(),
                Some(2)
            );
            assert_eq!(bytes, [0xbb, b'\r']);
            assert_eq!(
                port.input_position().cursor,
                SourceCursor {
                    line: 2,
                    column: 1,
                    after_cr: true
                }
            );
            assert_eq!(port.peek_char().unwrap(), Some('\n'));
            assert_eq!(port.read_bytevector(1).unwrap(), Some(vec![b'\n']));
            assert_eq!(port.read_char().unwrap(), Some('α'));
            assert_eq!(port.input_position().cursor.column, 2);
            assert_eq!(port.read_line().unwrap().as_deref(), Some("x\n"));
            assert_eq!(
                port.input_position().cursor,
                SourceCursor {
                    line: 3,
                    column: 1,
                    after_cr: false
                }
            );
            assert_eq!(port.read_char().unwrap(), Some(' '));
            assert_eq!(clone.input_position().cursor.column, 2);
        }
    }

    #[test]
    fn pulling_program_lines_does_not_advance_the_consumed_cursor() {
        let port = Port::new_input_string("λ\r\nx\n".into());
        assert_eq!(port.pull_line().unwrap().as_deref(), Some("λ\r\n"));
        assert_eq!(port.input_position().offset, 0);
        port.consume_unread(3); // λ and CR
        assert_eq!(port.input_position().cursor.line, 2);
        assert_eq!(port.read_char().unwrap(), Some('\n'));
        assert_eq!(port.read_char().unwrap(), Some('x'));
        assert_eq!(port.input_position().cursor.column, 2);
    }

    #[test]
    fn test_input_string_port() {
        let port = Port::new_input_string("hello".to_string());
        assert!(port.is_input());
        assert!(port.is_textual());
        assert!(port.is_open());

        assert_eq!(port.read_char().unwrap(), Some('h'));
        assert_eq!(port.read_char().unwrap(), Some('e'));
        assert_eq!(port.read_char().unwrap(), Some('l'));
        assert_eq!(port.read_char().unwrap(), Some('l'));
        assert_eq!(port.read_char().unwrap(), Some('o'));
        assert_eq!(port.read_char().unwrap(), None); // EOF
    }

    #[test]
    fn test_output_string_port() {
        let port = Port::new_output_string();
        assert!(port.is_output());
        assert!(port.is_textual());

        port.write_string("hello").unwrap();
        port.write_string(" world").unwrap();
        assert_eq!(port.get_output_string().unwrap(), "hello world");
    }

    #[test]
    fn test_peek_char() {
        let port = Port::new_input_string("ab".to_string());

        assert_eq!(port.peek_char().unwrap(), Some('a'));
        assert_eq!(port.peek_char().unwrap(), Some('a')); // Still 'a'
        assert_eq!(port.read_char().unwrap(), Some('a'));
        assert_eq!(port.peek_char().unwrap(), Some('b'));
        assert_eq!(port.read_char().unwrap(), Some('b'));
        assert_eq!(port.peek_char().unwrap(), None); // EOF
    }

    #[test]
    fn test_pushback_drained_by_read_char() {
        let port = Port::new_input_string("xyz".to_string());
        port.set_pushback("ab".to_string());

        // Pushback text is delivered before the underlying source
        assert_eq!(port.peek_char().unwrap(), Some('a'));
        assert_eq!(port.read_char().unwrap(), Some('a'));
        assert_eq!(port.read_char().unwrap(), Some('b'));
        assert_eq!(port.peek_char().unwrap(), Some('x'));
        assert_eq!(port.read_char().unwrap(), Some('x'));
    }

    #[test]
    fn test_pushback_read_line_complete_line() {
        let port = Port::new_input_string("source\n".to_string());
        port.set_pushback("40\nrest".to_string());

        // A full line inside the pushback is returned without touching
        // the source; the remainder stays buffered
        assert_eq!(port.read_line().unwrap(), Some("40\n".to_string()));
        assert_eq!(port.read_line().unwrap(), Some("restsource\n".to_string()));
    }

    #[test]
    fn test_pushback_read_line_partial_line() {
        // Pushback without a newline is the start of a line whose
        // remainder comes from the source
        let port = Port::new_input_string("tail\n".to_string());
        port.set_pushback("head ".to_string());
        assert_eq!(port.read_line().unwrap(), Some("head tail\n".to_string()));

        // At source EOF the pushback alone is the final line
        let port = Port::new_input_string(String::new());
        port.set_pushback("last".to_string());
        assert_eq!(port.read_line().unwrap(), Some("last".to_string()));
        assert_eq!(port.read_line().unwrap(), None);
    }

    #[test]
    fn test_pushback_char_ready_and_take() {
        // A string port is ready at its end (#741), with text pushed back
        // and once that text is taken.
        let port = Port::new_input_string(String::new());
        assert!(port.char_ready().unwrap());
        port.set_pushback("z".to_string());
        assert!(port.char_ready().unwrap());
        assert_eq!(port.take_pushback(), "z".to_string());
        assert_eq!(port.take_pushback(), String::new());
        assert!(port.char_ready().unwrap());
    }

    /// A port whose input nothing else reads keeps its state in itself, so a
    /// collection that drops the port frees nothing for it (#1250); a file's
    /// is its reader's, and standard input's is every such port's.
    #[test]
    fn only_a_shared_input_has_a_state_of_its_own() {
        let fs = crate::vfs::MemoryFs::new();
        fs.add_file("/in", b"ab".to_vec());
        for port in [
            Port::new_input_string("ab".into()),
            Port::new_output_string(),
            Port::new_input_bytevector(b"ab".to_vec()),
            Port::new_output_bytevector(),
            Port::open_output_file("/out", &fs).unwrap(),
            Port::stdout(),
            Port::stderr(),
        ] {
            assert!(matches!(port.input, InputCells::Own(_)), "{port}");
        }
        let shared = |port: &Port| match &port.input {
            InputCells::Shared(state) | InputCells::Stdin(state) => Rc::as_ptr(state),
            InputCells::Own(_) => panic!("{port} keeps the state of an input something else reads"),
        };
        for file in [
            Port::open_input_file("/in", &fs).unwrap(),
            Port::open_binary_input_file("/in", &fs).unwrap(),
        ] {
            let data = file.data.borrow();
            let PortData::File(FilePortData {
                handle: FileHandle::Input(reader),
                ..
            }) = &*data
            else {
                panic!("{file} is a file input port");
            };
            assert_eq!(shared(&file), Rc::as_ptr(&reader.input));
        }
        let stdin = STDIN_INPUT.with(Rc::as_ptr);
        assert_eq!(
            [Port::stdin(), Port::stdin()].map(|p| shared(&p)),
            [stdin; 2]
        );
    }

    /// Every standard input port reads the one stream, so text one of them
    /// read ahead and left unconsumed is there for the others.
    #[test]
    fn stdin_ports_share_their_unread_text() {
        let reader = Port::stdin();
        let program = Port::stdin();
        reader.set_pushback("(a) (b)\n".to_string());
        assert_eq!(program.read_char().unwrap(), Some('('));
        assert_eq!(reader.unread_text(), "a) (b)\n");
        assert_eq!(program.take_pushback(), "a) (b)\n");
    }

    #[test]
    fn stdin_ports_share_bytes_left_by_the_program_reader() {
        let reader = Port::stdin();
        let program = Port::stdin();
        reader.set_pushback("λz".to_string());
        let version = reader.unread_version();
        assert_eq!(program.peek_u8().unwrap(), Some(0xCE));
        assert_ne!(reader.unread_version(), version);
        assert_eq!(reader.read_u8().unwrap(), Some(0xCE));
        assert_eq!(program.read_u8().unwrap(), Some(0xBB));
        assert_eq!(reader.read_char().unwrap(), Some('z'));
    }

    #[test]
    fn closed_standard_ports_keep_their_binary_capability() {
        for port in [Port::stdin(), Port::stdout(), Port::stderr()] {
            assert!(port.is_binary());
            port.close();
            assert!(port.is_binary());
            assert!(!port.is_open());
        }
        for port in [
            Port::new_input_string(String::new()),
            Port::new_output_string(),
        ] {
            assert!(!port.is_binary());
            port.close();
            assert!(!port.is_binary());
        }
    }

    /// A reader that pulls lines onto the unread text and consumes it from
    /// the front can tell, by its version, whether anything else took text.
    #[test]
    fn pulled_lines_are_unread_until_consumed_and_consuming_changes_the_version() {
        let port = Port::new_input_string("one\ntwo\n".to_string());
        let before = port.unread_version();
        assert_eq!(port.pull_line().unwrap().as_deref(), Some("one\n"));
        assert_eq!(port.unread_text(), "one\n");
        port.consume_unread(2);
        assert_eq!(port.unread_text(), "e\n");
        assert_ne!(port.unread_version(), before);

        let version = port.unread_version();
        assert_eq!(port.peek_char().unwrap(), Some('e'));
        assert_eq!(port.unread_version(), version, "peeking takes nothing");
        assert_eq!(port.pull_line().unwrap().as_deref(), Some("two\n"));
        assert_eq!(port.read_line().unwrap().as_deref(), Some("e\n"));
        assert_eq!(port.unread_text(), "two\n");
        assert_eq!(port.pull_line().unwrap(), None);
    }

    #[test]
    fn test_close_clears_pushback() {
        let port = Port::new_input_string("abc".to_string());
        port.set_pushback("leftover".to_string());
        port.close();
        assert_eq!(port.take_pushback(), String::new());
        assert!(port.read_char().is_err());
    }

    #[test]
    fn test_close_port() {
        let port = Port::new_input_string("test".to_string());
        assert!(port.is_open());
        port.close();
        assert!(!port.is_open());
        assert!(port.read_char().is_err());
    }

    #[test]
    fn test_unicode_reading() {
        let port = Port::new_input_string("λ→".to_string());
        assert_eq!(port.read_char().unwrap(), Some('λ'));
        assert_eq!(port.read_char().unwrap(), Some('→'));
        assert_eq!(port.read_char().unwrap(), None);
    }

    #[test]
    fn test_file_port_write_and_read() {
        use crate::vfs::NativeFs;
        use std::fs;

        let native = NativeFs;

        // Create a temp file path
        let temp_path = std::env::temp_dir().join("patina_test_port.txt");
        let temp_path = temp_path.to_str().unwrap();

        // Write to file
        {
            let port = Port::open_output_file(temp_path, &native).unwrap();
            assert!(port.is_output());
            assert!(port.is_textual());
            port.write_string("hello\nworld").unwrap();
            port.flush().unwrap();
            // Port is dropped here, which should close the file
        }

        // Read from file
        {
            let port = Port::open_input_file(temp_path, &native).unwrap();
            assert!(port.is_input());
            assert!(port.is_textual());

            assert_eq!(port.read_char().unwrap(), Some('h'));
            assert_eq!(port.read_char().unwrap(), Some('e'));
            assert_eq!(port.read_char().unwrap(), Some('l'));
            assert_eq!(port.read_char().unwrap(), Some('l'));
            assert_eq!(port.read_char().unwrap(), Some('o'));
            assert_eq!(port.read_char().unwrap(), Some('\n'));

            // Read the rest as a line
            let line = port.read_line().unwrap();
            assert_eq!(line, Some("world".to_string()));
        }

        // Cleanup
        fs::remove_file(temp_path).unwrap();
    }

    #[test]
    fn test_file_port_display() {
        use crate::vfs::NativeFs;
        use std::fs;

        let native = NativeFs;

        let temp_path = std::env::temp_dir().join("patina_test_display.txt");
        let temp_path = temp_path.to_str().unwrap();

        // Create the file
        let port = Port::open_output_file(temp_path, &native).unwrap();
        let display = format!("{}", port);
        assert!(display.contains("output"));
        assert!(display.contains("patina_test_display.txt"));

        // Cleanup
        drop(port);
        let _ = fs::remove_file(temp_path);
    }

    /// Exit writes out the file ports of every live heap on the thread, each
    /// once, in the order they were opened, across heaps (#786): `a`, opened
    /// first on the heap made second, is written before `b`, so their file
    /// reads `bbaa`, where the registry's order of heaps would write `b`
    /// first and leave `aaaa`. A port with two objects is written once, a
    /// port that a collection queued and the drain has not taken out is
    /// written, and a closed one is not. On a thread of its own, so that no
    /// other test's heaps are written out.
    #[test]
    fn exit_writes_out_every_heap_s_file_ports_in_the_order_they_were_opened() {
        use crate::vfs::NativeFs;

        std::thread::spawn(|| {
            let dir =
                std::env::temp_dir().join(format!("patina_exit_order_{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let open = |name: &str| {
                Port::open_output_file(dir.join(name).to_str().unwrap(), &NativeFs).unwrap()
            };
            let first = crate::Heap::new();
            let mut second = crate::Heap::new();
            let a = open("shared");
            second.alloc_port(Rc::clone(&a));
            let b = open("shared");
            first.alloc_port(Rc::clone(&b));
            a.write_string("aaaa").unwrap();
            b.write_string("bb").unwrap();
            let twice = open("twice");
            first.alloc_port(Rc::clone(&twice));
            first.alloc_port(Rc::clone(&twice));
            twice.write_string("twice").unwrap();
            let queued = open("queued");
            queued.write_string("queued").unwrap();
            second.alloc_port(Rc::clone(&queued));
            let closed = open("closed");
            first.alloc_port(Rc::clone(&closed));
            closed.close();
            let expected: Vec<*const Port> = [&a, &b, &twice, &queued].map(Rc::as_ptr).to_vec();
            drop((a, b, twice, queued, closed));
            crate::heap::gc::MajorGc::new().collect(&mut second, &[]);
            assert_eq!(second.port_entries(), 2, "queued, and not yet drained");

            let ports: Vec<*const Port> = open_output_files_in_order()
                .iter()
                .map(Rc::as_ptr)
                .collect();
            assert_eq!(ports, expected);
            assert!(flush_open_output_files().is_empty());
            let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap();
            assert_eq!(read("shared"), "bbaa");
            assert_eq!(read("twice"), "twice");
            assert_eq!(read("queued"), "queued");
            drop((first, second));
            std::fs::remove_dir_all(&dir).unwrap();
        })
        .join()
        .unwrap();
    }

    /// A port a host keeps past its object, or past its heap's teardown,
    /// is in no table once the drain takes its entry out, and exit still
    /// writes it out (#786): the program the host runs may call `exit`,
    /// which ends the process before the host could. One the host never gave
    /// an object belongs to no heap, and exit leaves it to the host.
    #[test]
    fn exit_writes_out_a_port_a_host_kept_past_its_object_or_its_heap() {
        use crate::vfs::NativeFs;

        std::thread::spawn(|| {
            let dir =
                std::env::temp_dir().join(format!("patina_exit_released_{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let open = |name: &str| {
                let port =
                    Port::open_output_file(dir.join(name).to_str().unwrap(), &NativeFs).unwrap();
                port.write_string(name).unwrap();
                port
            };
            let mut heap = crate::Heap::new();
            let past_object = open("object");
            heap.alloc_port(Rc::clone(&past_object));
            crate::heap::gc::MajorGc::new().collect(&mut heap, &[]);
            heap.finalize_queued();
            assert_eq!(heap.port_entries(), 0, "the drain took the entry out");
            let shared = crate::heap::new_shared_heap();
            let past_heap = open("heap");
            shared.borrow_mut().alloc_port(Rc::clone(&past_heap));
            crate::heap::teardown(&shared);
            drop(shared);
            let never = open("never");

            let ports: Vec<*const Port> = open_output_files_in_order()
                .iter()
                .map(Rc::as_ptr)
                .collect();
            assert_eq!(ports, [&past_object, &past_heap].map(Rc::as_ptr).to_vec());
            assert!(flush_open_output_files().is_empty());
            let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap();
            assert_eq!(
                (read("object"), read("heap")),
                ("object".into(), "heap".into())
            );
            assert_eq!(read("never"), "", "the host's alone");
            drop((past_object, past_heap, never));
            assert!(open_output_files_in_order().is_empty());
            drop(heap);
            std::fs::remove_dir_all(&dir).unwrap();
        })
        .join()
        .unwrap();
    }

    #[test]
    fn test_file_port_with_memory_fs() {
        use crate::vfs::MemoryFs;

        let fs = MemoryFs::new();

        // Write to memory file
        {
            let port = Port::open_output_file("/test.txt", &fs).unwrap();
            port.write_string("hello\nworld").unwrap();
            port.close();
        }

        // Read from memory file
        {
            let port = Port::open_input_file("/test.txt", &fs).unwrap();
            assert_eq!(port.read_char().unwrap(), Some('h'));
            assert_eq!(port.read_char().unwrap(), Some('e'));
            assert_eq!(port.read_char().unwrap(), Some('l'));
            assert_eq!(port.read_char().unwrap(), Some('l'));
            assert_eq!(port.read_char().unwrap(), Some('o'));
            assert_eq!(port.read_char().unwrap(), Some('\n'));

            let line = port.read_line().unwrap();
            assert_eq!(line, Some("world".to_string()));
        }
    }

    #[test]
    fn test_input_bytevector_port() {
        let port = Port::new_input_bytevector(vec![1, 2, 3, 4, 5]);
        assert!(port.is_input());
        assert!(port.is_binary());
        assert!(port.is_open());

        assert_eq!(port.read_u8().unwrap(), Some(1));
        assert_eq!(port.read_u8().unwrap(), Some(2));
        assert_eq!(port.read_u8().unwrap(), Some(3));
        assert_eq!(port.read_u8().unwrap(), Some(4));
        assert_eq!(port.read_u8().unwrap(), Some(5));
        assert_eq!(port.read_u8().unwrap(), None); // EOF
    }

    #[test]
    fn test_output_bytevector_port() {
        let port = Port::new_output_bytevector();
        assert!(port.is_output());
        assert!(port.is_binary());

        port.write_u8(10).unwrap();
        port.write_u8(20).unwrap();
        port.write_u8(30).unwrap();
        assert_eq!(port.get_output_bytevector().unwrap(), vec![10, 20, 30]);
    }

    #[test]
    fn test_peek_u8() {
        let port = Port::new_input_bytevector(vec![42, 43]);

        assert_eq!(port.peek_u8().unwrap(), Some(42));
        assert_eq!(port.peek_u8().unwrap(), Some(42)); // Still 42
        assert_eq!(port.read_u8().unwrap(), Some(42));
        assert_eq!(port.peek_u8().unwrap(), Some(43));
        assert_eq!(port.read_u8().unwrap(), Some(43));
        assert_eq!(port.peek_u8().unwrap(), None); // EOF
    }

    #[test]
    fn test_u8_ready() {
        let port = Port::new_input_bytevector(vec![1, 2]);
        assert!(port.u8_ready().unwrap());
        assert_eq!(port.read_u8().unwrap(), Some(1));
        assert!(port.u8_ready().unwrap());
        assert_eq!(port.read_u8().unwrap(), Some(2));
        // At end of file too, where a read does not wait (#741).
        assert!(port.u8_ready().unwrap());
    }

    #[test]
    fn test_binary_port_display() {
        let port = Port::new_input_bytevector(vec![1, 2, 3]);
        let display = format!("{}", port);
        assert!(display.contains("binary"));
        assert!(display.contains("input"));
        assert!(display.contains("bytevector"));
    }

    #[test]
    fn test_textual_reads_on_binary_port_decode_utf8() {
        // Textual reads on a binary port decode UTF-8 — both references
        // allow this and chibi-mime relies on it; see `decode_utf8_at`.
        let port = Port::new_input_bytevector(b"AB\nrest".to_vec());
        assert_eq!(port.peek_char().unwrap(), Some('A'));
        assert_eq!(port.read_char().unwrap(), Some('A'));
        assert_eq!(port.read_line().unwrap(), Some("B\n".to_string()));
        assert_eq!(port.read_line().unwrap(), Some("rest".to_string()));
        assert_eq!(port.read_char().unwrap(), None);
        // Ready at end of file, as R7RS 6.13.2 asks of every arm (#741).
        assert!(port.char_ready().unwrap());

        // A multi-byte character decodes whole, not byte-by-byte.
        let port = Port::new_input_bytevector("λx".as_bytes().to_vec());
        assert_eq!(port.read_char().unwrap(), Some('λ'));
        assert_eq!(port.read_char().unwrap(), Some('x'));

        // Invalid UTF-8 is an error, as on the file path.
        let port = Port::new_input_bytevector(vec![0xFF, 0xFE]);
        assert!(port.read_char().is_err());
    }

    #[test]
    fn test_textual_writes_on_binary_port_encode_utf8() {
        // The other half of the test above: text goes into a binary port as
        // UTF-8, interleaved with bytes, at one position. Both references
        // allow it and chibi-binary-record relies on it (#404).
        let port = Port::new_output_bytevector();
        port.write_u8(1).unwrap();
        port.write_string("aλ").unwrap();
        port.write_char('!').unwrap();
        port.write_u8(2).unwrap();
        assert_eq!(
            port.get_output_bytevector().unwrap(),
            vec![1, b'a', 0xCE, 0xBB, b'!', 2]
        );

        // Still an output port only, and still closable.
        assert!(
            Port::new_input_bytevector(vec![])
                .write_string("x")
                .is_err()
        );
        port.close();
        assert!(port.write_string("x").is_err());
    }

    /// A `WholeCharReader` over `bytes`, whose inner reader hands out chunks
    /// of at most `capacity` — so a chunk boundary can be put anywhere.
    fn chunked(bytes: &[u8], capacity: usize) -> WholeCharReader {
        let inner = io::BufReader::with_capacity(capacity, io::Cursor::new(bytes.to_vec()));
        WholeCharReader::new(Box::new(inner))
    }

    #[test]
    fn bounded_lookahead_preserves_bytes_across_every_chunk_boundary() {
        let text = "aλ€𝄞bλλ€";
        for capacity in 1..=9 {
            let mut reader = chunked(text.as_bytes(), capacity);
            for (index, ch) in text.chars().enumerate() {
                for (ahead, expected) in text.chars().skip(index).enumerate() {
                    assert_eq!(reader.peek_char_at(ahead).unwrap(), Some(expected));
                }
                assert_eq!(reader.input.position.borrow().offset, index);
                let mut bytes = [0; 4];
                reader.read_exact(&mut bytes[..ch.len_utf8()]).unwrap();
                assert_eq!(
                    std::str::from_utf8(&bytes[..ch.len_utf8()]).unwrap(),
                    ch.to_string()
                );
            }
            assert_eq!(reader.peek_char_at(0).unwrap(), None);
        }
    }

    #[test]
    fn test_whole_char_reader_never_begins_a_buffer_inside_a_character() {
        // One-, two-, three- and four-byte characters, and every chunk size
        // that can split them. At each character boundary `fill_char` must
        // begin with that whole character, whatever the chunking; consuming
        // a character at a time must visit every character, in order.
        let text = "aλ€𝄞bλλ€";
        for capacity in 1..=9 {
            let mut reader = chunked(text.as_bytes(), capacity);
            let mut seen = String::new();
            loop {
                let buf = reader.fill_char().unwrap();
                let Some((ch, len)) = decode_utf8_at(buf, 0).unwrap() else {
                    break;
                };
                seen.push(ch);
                reader.consume(len);
            }
            assert_eq!(seen, text, "chunks of {capacity}");
        }
    }

    #[test]
    fn test_whole_char_reader_hands_every_byte_to_every_kind_of_read() {
        // The carried character's bytes have moved, not gone: whichever
        // method reads next meets them first, in order. This is the property
        // that parking the character in a *text* pushback would not have.
        let bytes = "xλy".as_bytes(); // 78 CE BB 79
        for capacity in 1..=4 {
            // Byte by byte through `read`, peeking a character before each.
            let mut reader = chunked(bytes, capacity);
            let mut out = Vec::new();
            loop {
                let _ = reader.fill_char().unwrap();
                let mut one = [0u8; 1];
                if reader.read(&mut one).unwrap() == 0 {
                    break;
                }
                out.push(one[0]);
            }
            assert_eq!(out, bytes, "read, chunks of {capacity}");

            // All at once, after a peek has assembled a carry.
            let mut reader = chunked(bytes, capacity);
            assert_eq!(reader.fill_char().unwrap()[0], b'x');
            reader.consume(1);
            assert_eq!(reader.fill_char().unwrap()[..2], [0xCE, 0xBB]);
            let mut rest = [0u8; 3];
            assert_eq!(read_until_full_or_eof(&mut reader, &mut rest).unwrap(), 3);
            assert_eq!(rest, [0xCE, 0xBB, b'y'], "block read, chunks of {capacity}");

            // Through `read_until`, which is built on `fill_buf`/`consume`.
            let mut reader = chunked(bytes, capacity);
            let _ = reader.fill_char().unwrap();
            let mut line = Vec::new();
            reader.read_until(b'y', &mut line).unwrap();
            assert_eq!(line, bytes, "read_until, chunks of {capacity}");
        }
    }

    #[test]
    fn test_whole_char_reader_consumes_a_carry_a_byte_at_a_time() {
        let mut reader = chunked("λz".as_bytes(), 1);
        assert_eq!(reader.fill_char().unwrap(), [0xCE, 0xBB]);
        reader.consume(1);
        // What is left of it is no character's start, and is not topped up
        // as one: both views serve it as it stands.
        assert_eq!(reader.fill_buf().unwrap(), [0xBB]);
        assert_eq!(reader.fill_char().unwrap(), [0xBB]);
        reader.consume(1);
        assert_eq!(reader.fill_buf().unwrap(), [b'z']);
        reader.consume(1);
        assert!(reader.fill_buf().unwrap().is_empty());
    }

    #[test]
    fn test_whole_char_reader_at_a_source_that_ends_inside_a_character() {
        // Nothing can complete it, so what there is comes out — and decoding
        // it is the error a truncated file deserves, not an end of file.
        let mut reader = chunked(&[b'a', 0xCE], 1);
        assert_eq!(reader.fill_char().unwrap(), [b'a']);
        reader.consume(1);
        assert_eq!(reader.fill_char().unwrap(), [0xCE]);
        assert!(decode_utf8_at(reader.fill_char().unwrap(), 0).is_err());
        reader.consume(1);
        assert!(reader.fill_char().unwrap().is_empty());

        // A byte that leads no character at all is not waited on forever
        // either: it is topped up like a four-byte lead and then rejected.
        let mut reader = chunked(&[0xFF, b'a', b'b'], 1);
        assert_eq!(reader.fill_char().unwrap(), [0xFF, b'a', b'b']);
        assert!(decode_utf8_at(reader.fill_char().unwrap(), 0).is_err());
    }

    /// A source that answers each `read` with the next step of a script: some
    /// bytes, or an error. What a pipe looks like to its reader, where the
    /// next bytes are not there yet — which a `Cursor` can never show.
    struct Scripted(std::collections::VecDeque<io::Result<Vec<u8>>>);

    impl Read for Scripted {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            match self.0.pop_front() {
                None => Ok(0),
                Some(Err(e)) => Err(e),
                Some(Ok(bytes)) => {
                    buf[..bytes.len()].copy_from_slice(&bytes);
                    Ok(bytes.len())
                }
            }
        }
    }

    fn scripted(steps: Vec<io::Result<Vec<u8>>>) -> WholeCharReader {
        let inner = io::BufReader::with_capacity(8, Scripted(steps.into()));
        WholeCharReader::new(Box::new(inner))
    }

    #[test]
    fn test_whole_char_reader_waits_for_a_character_only_when_asked_for_one() {
        // The first byte of a `λ` has arrived and the second has not. A byte
        // peek is answered from what is there: going back to the source would
        // be a wait, on a pipe, for bytes its writer may not send until this
        // one is answered — and here it would be the error, which
        // `fill_buf` must therefore never meet.
        let would_block = || Err(io::ErrorKind::WouldBlock.into());
        let mut reader = scripted(vec![Ok(vec![0xCE]), would_block(), Ok(vec![0xBB, b'z'])]);
        assert_eq!(reader.fill_buf().unwrap(), [0xCE]);
        assert_eq!(reader.fill_buf().unwrap(), [0xCE]);

        // A character peek does go back for the rest, and meets the error
        // with the first byte already carried. Nothing is lost by that: the
        // byte is still next, and the next character peek finishes the
        // character rather than decoding the half of it.
        let error = reader.fill_char().unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        assert_eq!(reader.fill_buf().unwrap(), [0xCE]);
        assert_eq!(reader.fill_char().unwrap(), [0xCE, 0xBB]);
        reader.consume(2);
        assert_eq!(reader.fill_char().unwrap(), [b'z']);
    }

    #[test]
    fn test_whole_char_reader_assembles_a_character_through_an_interrupted_read() {
        let interrupted = || Err(io::ErrorKind::Interrupted.into());
        let mut reader = scripted(vec![
            Ok(vec![0xE2]),
            interrupted(),
            Ok(vec![0x82]),
            interrupted(),
            Ok(vec![0xAC]),
        ]);
        let buf = reader.fill_char().unwrap();
        assert_eq!(decode_utf8_at(buf, 0).unwrap(), Some(('€', 3)));
    }

    #[test]
    fn test_read_until_full_or_eof_outlasts_short_reads() {
        // Chunks of three, a request for seven: three reads, one result.
        let mut reader = chunked(&[1, 2, 3, 4, 5, 6, 7, 8], 3);
        let mut target = [0u8; 7];
        assert_eq!(read_until_full_or_eof(&mut reader, &mut target).unwrap(), 7);
        assert_eq!(target, [1, 2, 3, 4, 5, 6, 7]);
        // Short only at the end, and zero only when nothing is left.
        let mut target = [0u8; 7];
        assert_eq!(read_until_full_or_eof(&mut reader, &mut target).unwrap(), 1);
        assert_eq!(read_until_full_or_eof(&mut reader, &mut target).unwrap(), 0);
    }

    #[test]
    fn test_file_read_bytevector_allocates_for_the_data_not_the_limit() {
        let fs = crate::vfs::MemoryFs::new();
        let contents: Vec<u8> = (0..10000).map(|i| (i % 250) as u8).collect();
        fs.add_file("/bytes.bin", contents.clone());
        let port = Port::open_binary_input_file("/bytes.bin", &fs).unwrap();

        // A modest limit keeps the old eager allocation safe to test while
        // exposing its retained capacity. The CLI test covers an abort-sized
        // limit in a child process, where it cannot kill the test runner.
        let bytes = port.read_bytevector(1 << 20).unwrap().unwrap();
        assert_eq!(bytes, contents);
        assert!(
            bytes.capacity() <= 64 * 1024,
            "10 KB of data retained {} bytes for a 1 MB limit",
            bytes.capacity()
        );
        assert_eq!(port.read_bytevector(1 << 20).unwrap(), None);
        assert_eq!(port.read_bytevector(0).unwrap(), Some(vec![]));
    }

    #[test]
    fn test_file_read_bytevector_retries_short_and_interrupted_reads() {
        let reader = scripted(vec![
            Err(io::ErrorKind::Interrupted.into()),
            Ok(vec![1, 2]),
            Err(io::ErrorKind::Interrupted.into()),
            Ok(vec![3, 4]),
            Ok(vec![5]),
            Err(io::ErrorKind::PermissionDenied.into()),
        ]);
        let port = Port::new_port(
            PortKind::Binary,
            PortDirection::Input,
            PortData::File(FilePortData::new("scripted", FileHandle::Input(reader))),
        );
        // Neither a zero-length request nor reaching the limit may consume
        // the next byte. Only Interrupted is retried; other errors survive.
        assert_eq!(port.read_bytevector(0).unwrap(), Some(vec![]));
        assert_eq!(port.read_bytevector(4).unwrap(), Some(vec![1, 2, 3, 4]));
        assert_eq!(port.read_u8().unwrap(), Some(5));
        assert_eq!(
            port.read_bytevector(4).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
    }

    /// What is ahead is read once it is looked at, and none of it is taken:
    /// up to the count asked, over short and interrupted reads, by a port in
    /// memory and a file's alike.
    #[test]
    fn looking_ahead_takes_nothing() {
        let file = |steps| {
            let handle = FileHandle::Input(scripted(steps));
            Port::new_port(
                PortKind::Textual,
                PortDirection::Input,
                PortData::File(FilePortData::new("scripted", handle)),
            )
        };
        let steps = || {
            vec![
                Ok(b"ab".to_vec()),
                Err(io::ErrorKind::Interrupted.into()),
                Ok("\u{3bb}cd".as_bytes().to_vec()),
            ]
        };
        for port in [file(steps()), Port::new_input_string("ab\u{3bb}cd".into())] {
            assert_eq!(port.read_char().unwrap(), Some('a'));
            assert!(port.ahead(2, false).unwrap() >= 2);
            assert_eq!(port.ahead(100, false).unwrap(), 5);
            assert_eq!(port.ahead(100, true).unwrap(), 4);
            assert!((3..=4).contains(&port.ahead(3, true).unwrap()));
            let rest: Vec<char> = std::iter::from_fn(|| port.read_char().unwrap()).collect();
            assert_eq!(rest, ['b', '\u{3bb}', 'c', 'd']);
            assert_eq!(port.ahead(100, true).unwrap(), 0);
        }
        // As many characters as asked, however many bytes they are.
        let text = "\u{1f600}".repeat(5000);
        let port = file(text.as_bytes().chunks(7).map(|c| Ok(c.to_vec())).collect());
        assert!((4000..4400).contains(&port.ahead(4000, true).unwrap()));
        assert_eq!(port.ahead(9000, true).unwrap(), 5000);
        // A failure is the caller's, with nothing taken.
        let port = file(vec![
            Ok(b"ab".to_vec()),
            Err(io::ErrorKind::PermissionDenied.into()),
        ]);
        assert!(port.ahead(10, true).is_err());
        assert_eq!(port.read_char().unwrap(), Some('a'));
    }

    #[test]
    fn test_binary_operations_on_string_port_fail() {
        let port = Port::new_input_string("hello".to_string());

        // String ports remain textual-only; file and standard ports do not.
        assert!(port.read_u8().is_err());
        assert!(port.peek_u8().is_err());
        assert!(port.u8_ready().is_err());
        assert!(port.read_bytevector(1).is_err());
        assert!(port.read_bytevector_into(&mut [0], 0, 1).is_err());
        let output = Port::new_output_string();
        assert!(output.write_u8(65).is_err());
        assert!(output.write_bytevector(b"A").is_err());
    }

    #[test]
    fn test_read_bytevector() {
        let port = Port::new_input_bytevector(vec![1, 2, 3, 4, 5]);

        // Read 3 bytes
        let result = port.read_bytevector(3).unwrap();
        assert_eq!(result, Some(vec![1, 2, 3]));

        // Read more than remaining - should get partial
        let result = port.read_bytevector(10).unwrap();
        assert_eq!(result, Some(vec![4, 5]));

        // EOF
        let result = port.read_bytevector(1).unwrap();
        assert_eq!(result, None);

        // Read 0 bytes returns empty vec, not EOF
        let port2 = Port::new_input_bytevector(vec![1, 2, 3]);
        let result = port2.read_bytevector(0).unwrap();
        assert_eq!(result, Some(vec![]));
    }

    #[test]
    fn test_write_bytevector() {
        let port = Port::new_output_bytevector();

        port.write_bytevector(&[10, 20, 30]).unwrap();
        port.write_bytevector(&[40, 50]).unwrap();

        assert_eq!(
            port.get_output_bytevector().unwrap(),
            vec![10, 20, 30, 40, 50]
        );
    }

    #[test]
    fn test_read_bytevector_into() {
        let port = Port::new_input_bytevector(vec![1, 2, 3, 4, 5]);
        let mut buf = vec![0u8; 10];

        // Read into buffer starting at position 2
        let result = port.read_bytevector_into(&mut buf, 2, 7).unwrap();
        assert_eq!(result, Some(5));
        assert_eq!(buf, vec![0, 0, 1, 2, 3, 4, 5, 0, 0, 0]);

        // EOF
        let result = port.read_bytevector_into(&mut buf, 0, 5).unwrap();
        assert_eq!(result, None);
    }
}
