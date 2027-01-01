//! Compression for plugins: Node's `zlib` (`js/nodezlib.js`) and the web's
//! `CompressionStream` (`js/streams.js`).
//!
//! One native stream belongs to one JS object and is fed piece by piece, as
//! Node's are: its window lives as long as the object (a WebSocket keeps one
//! for all the messages of a connection), and a large archive is never held
//! whole. Each step gives at most what was asked for.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use brotli_decompressor::{BrotliDecompressStream, BrotliResult, BrotliState, HuffmanCode};
use rquickjs::{ArrayBuffer, Ctx, Exception, Function, Object, Result as JsResult, Value};
use zlib_rs::{
    Deflate, DeflateConfig, DeflateFlush, Inflate, InflateError, InflateFlush, Status, Strategy,
};

/// The most one step gives. What a stream unpacks to has no limit; what a
/// plugin wants in one piece (`gunzipSync`) has this one.
pub const MAX_OUTPUT: usize = 64 * 1024 * 1024;

/// The streams one runtime may have open. A plugin's own are freed with the
/// objects they belong to.
const MAX_OPEN: usize = 1024;

/// What one of them may weigh. All but Brotli readers weigh less than
/// 300 kB; four bytes make one of those keep a window of 16 MB, and it counts
/// as several then.
const SHARE: usize = 512 * 1024;

/// How the output of a step grows.
const PIECE: usize = 16 * 1024;

const Z_FINISH: i32 = 4;

/// Why a step failed, with Node's names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub errno: i32,
    pub code: String,
    pub message: String,
}

impl Failure {
    fn new(errno: i32, code: &str, message: &str) -> Self {
        Self {
            errno,
            code: code.to_string(),
            message: message.to_string(),
        }
    }

    fn cut_short() -> Self {
        Self::new(-5, "Z_BUF_ERROR", "unexpected end of file")
    }
}

/// What a step gave.
#[derive(Debug, Default)]
pub struct Step {
    pub out: Vec<u8>,
    /// Bytes of the input that were not read.
    pub rest: usize,
    /// The output is full: there may be more.
    pub full: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct Options {
    pub level: i32,
    /// 0: what the stream's own header says (unpacking only).
    pub window: i32,
    pub memory: i32,
    pub strategy: i32,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            level: -1,
            window: 15,
            memory: 8,
            strategy: 0,
        }
    }
}

/// What wraps the packed data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wrap {
    Raw,
    Zlib,
    Gzip,
}

struct Unpack {
    state: Inflate,
    wrap: Wrap,
    window: u8,
    dictionary: Vec<u8>,
    /// Gzip or zlib, told by the first bytes: how many of gzip's two were
    /// seen. `None`: known.
    unsure: Option<u8>,
}

struct Pack {
    state: Deflate,
    options: Options,
    wrap: Wrap,
    dictionary: Vec<u8>,
}

/// Brotli without a compressor: what is written becomes stored blocks,
/// which every Brotli reader takes.
#[derive(Default)]
struct Store {
    begun: bool,
    over: bool,
    pending: VecDeque<u8>,
}

enum Codec {
    Pack(Pack),
    Unpack(Unpack),
    Brotli(Box<BrotliState<Heap, Heap, Heap>>),
    Store(Store),
}

/// One stream, and as how many it counts while it is open.
pub struct Stream(Codec, usize);

thread_local! {
    static OPEN: Cell<usize> = const { Cell::new(0) };
}

impl Drop for Stream {
    fn drop(&mut self) {
        OPEN.with(|n| n.set(n.get().saturating_sub(self.1)));
    }
}

impl Stream {
    /// `mode`: one of Node's names (`deflate`, `inflateRaw`, `brotliDecompress`…).
    pub fn open(mode: &str, options: Options, mut dictionary: Vec<u8>) -> Result<Self, Failure> {
        if OPEN.with(Cell::get) >= MAX_OPEN {
            return Err(too_many());
        }
        let dict_cap = dict_limit(options.window);
        if dictionary.len() > dict_cap {
            dictionary.drain(..dictionary.len() - dict_cap);
            dictionary.shrink_to_fit();
        }
        let codec = match mode {
            "deflate" => Codec::Pack(Pack::new(Wrap::Zlib, options, dictionary)?),
            "deflateRaw" => Codec::Pack(Pack::new(Wrap::Raw, options, dictionary)?),
            "gzip" => Codec::Pack(Pack::new(Wrap::Gzip, options, dictionary)?),
            "inflate" => Codec::Unpack(Unpack::new(Wrap::Zlib, options, dictionary)?),
            "inflateRaw" => Codec::Unpack(Unpack::new(Wrap::Raw, options, dictionary)?),
            "gunzip" => Codec::Unpack(Unpack::new(Wrap::Gzip, options, dictionary)?),
            "unzip" => {
                let mut unpack = Unpack::new(Wrap::Zlib, options, dictionary)?;
                unpack.unsure = Some(0);
                Codec::Unpack(unpack)
            }
            "brotliDecompress" => Codec::Brotli(Box::new(BrotliState::new(Heap, Heap, Heap))),
            "brotliCompress" => Codec::Store(Store::default()),
            other => {
                return Err(Failure::new(
                    -2,
                    "Z_STREAM_ERROR",
                    &format!("{other} is not a zlib stream"),
                ));
            }
        };
        OPEN.with(|n| n.set(n.get() + 1));
        Ok(Self(codec, 1))
    }

    /// Takes `input` in and gives up to `most` bytes. `flush` is one of
    /// zlib's (or Brotli's) kinds. Called again with what was not read and the
    /// same `flush` while the output is full.
    pub fn step(&mut self, input: &[u8], flush: i32, most: usize) -> Result<Step, Failure> {
        let most = most.clamp(1, MAX_OUTPUT);
        match &mut self.0 {
            Codec::Pack(pack) => pack.step(input, flush, most),
            Codec::Unpack(unpack) => unpack.step(input, flush, most),
            Codec::Brotli(state) => {
                let step = unbrotli(state, input, flush, most);
                let counts = 1 + state.ringbuffer_size as usize / SHARE;
                let open = OPEN
                    .with(Cell::get)
                    .saturating_sub(self.1)
                    .saturating_add(counts);
                if open > MAX_OPEN {
                    **state = BrotliState::new(Heap, Heap, Heap);
                    if self.1 > 1 {
                        let extra = self.1 - 1;
                        OPEN.with(|n| n.set(n.get().saturating_sub(extra)));
                        self.1 = 1;
                    }
                    return Err(too_many());
                }
                OPEN.with(|n| n.set(open));
                self.1 = counts;
                step
            }
            Codec::Store(store) => Ok(store.step(input, flush, most)),
        }
    }

    /// Begins anew with the same options.
    pub fn reset(&mut self) -> Result<(), Failure> {
        match &mut self.0 {
            Codec::Pack(pack) => {
                pack.state.reset();
                pack.prepare()
            }
            Codec::Unpack(unpack) => {
                unpack.renew();
                unpack.prepare()
            }
            Codec::Brotli(state) => {
                **state = BrotliState::new(Heap, Heap, Heap);
                if self.1 > 1 {
                    let extra = self.1 - 1;
                    OPEN.with(|n| n.set(n.get().saturating_sub(extra)));
                    self.1 = 1;
                }
                Ok(())
            }
            Codec::Store(store) => {
                *store = Store::default();
                Ok(())
            }
        }
    }

    /// Another level for what follows. The stream was flushed before.
    pub fn level(&mut self, level: i32) {
        if let Codec::Pack(pack) = &mut self.0 {
            pack.options.level = level;
            let _ = pack.state.set_level(level);
        }
    }
}

/// Calls `step` with room for more until it has nothing to add or `most`
/// bytes are there. `step` answers how much it wrote and whether it is done.
fn fill(
    most: usize,
    mut step: impl FnMut(&mut [u8]) -> Result<(usize, bool), Failure>,
) -> Result<(Vec<u8>, bool), Failure> {
    let mut out = Vec::new();
    loop {
        let start = out.len();
        // Doubles, so a long answer is not copied over and over.
        let room = PIECE.max(start).min(most - start);
        out.resize(start + room, 0);
        let (wrote, done) = step(&mut out[start..])?;
        out.truncate(start + wrote);
        if done || wrote < room {
            return Ok((out, false));
        }
        if out.len() >= most {
            return Ok((out, true));
        }
    }
}

impl Pack {
    fn new(wrap: Wrap, options: Options, dictionary: Vec<u8>) -> Result<Self, Failure> {
        // zlib itself makes 9 of 8.
        let window = options.window.clamp(9, 15);
        let mut pack = Self {
            state: Deflate::new_with_config(DeflateConfig {
                level: options.level.clamp(-1, 9),
                window_bits: match wrap {
                    Wrap::Raw => -window,
                    Wrap::Zlib => window,
                    Wrap::Gzip => window + 16,
                },
                mem_level: options.memory.clamp(1, 9),
                strategy: match options.strategy {
                    1 => Strategy::Filtered,
                    2 => Strategy::HuffmanOnly,
                    3 => Strategy::Rle,
                    4 => Strategy::Fixed,
                    _ => Strategy::Default,
                },
                ..DeflateConfig::default()
            }),
            options,
            wrap,
            dictionary,
        };
        pack.prepare()?;
        Ok(pack)
    }

    fn prepare(&mut self) -> Result<(), Failure> {
        if self.dictionary.is_empty() || self.wrap == Wrap::Gzip {
            return Ok(());
        }
        self.state
            .set_dictionary(&self.dictionary)
            .map(|_| ())
            .map_err(|_| Failure::new(-2, "Z_STREAM_ERROR", "Failed to set dictionary"))
    }

    fn step(&mut self, input: &[u8], flush: i32, most: usize) -> Result<Step, Failure> {
        let kind = match flush {
            1 => DeflateFlush::PartialFlush,
            2 => DeflateFlush::SyncFlush,
            3 => DeflateFlush::FullFlush,
            Z_FINISH => DeflateFlush::Finish,
            5 => DeflateFlush::Block,
            _ => DeflateFlush::NoFlush,
        };
        let mut read = 0;
        let (out, full) = fill(most, |room| {
            let (before_in, before_out) = (self.state.total_in(), self.state.total_out());
            let status = self
                .state
                .compress(&input[read..], room, kind)
                .map_err(|e| Failure::new(-2, "Z_STREAM_ERROR", e.as_str()))?;
            read += (self.state.total_in() - before_in) as usize;
            Ok((
                (self.state.total_out() - before_out) as usize,
                status == Status::StreamEnd,
            ))
        })?;
        Ok(Step {
            out,
            rest: input.len() - read,
            full,
        })
    }
}

impl Unpack {
    fn new(wrap: Wrap, options: Options, dictionary: Vec<u8>) -> Result<Self, Failure> {
        let window = match options.window {
            8..=15 => options.window as u8,
            // A raw stream has no header to say it.
            _ if wrap == Wrap::Raw => 15,
            _ => 0,
        };
        let mut unpack = Self {
            state: Self::fresh(wrap, window),
            wrap,
            window,
            dictionary,
            unsure: None,
        };
        unpack.prepare()?;
        Ok(unpack)
    }

    fn fresh(wrap: Wrap, window: u8) -> Inflate {
        match wrap {
            Wrap::Raw => Inflate::new(false, window),
            Wrap::Zlib => Inflate::new(true, window),
            Wrap::Gzip => Inflate::new(true, if window == 0 { 15 } else { window } + 16),
        }
    }

    fn renew(&mut self) {
        self.state = Self::fresh(self.wrap, self.window);
    }

    /// A raw stream cannot say that it wants its dictionary.
    fn prepare(&mut self) -> Result<(), Failure> {
        if self.wrap != Wrap::Raw || self.dictionary.is_empty() {
            return Ok(());
        }
        self.state
            .set_dictionary(&self.dictionary)
            .map(|_| ())
            .map_err(|_| Failure::new(-3, "Z_DATA_ERROR", "Failed to set dictionary"))
    }

    /// Tells gzip from zlib by the first two bytes, which may come apart.
    fn recognise(&mut self, input: &[u8]) {
        let (Some(seen), Some(&first)) = (self.unsure, input.first()) else {
            return;
        };
        let (gzip, known) = match (seen, first, input.get(1)) {
            (0, 0x1f, None) => {
                self.unsure = Some(1);
                (true, false)
            }
            (0, 0x1f, Some(&second)) => (second == 0x8b, true),
            (0, ..) => (false, true),
            (_, second, _) => (second == 0x8b, true),
        };
        if known {
            self.unsure = None;
        }
        let wrap = if gzip { Wrap::Gzip } else { Wrap::Zlib };
        if self.wrap != wrap {
            self.wrap = wrap;
            self.renew();
            if seen == 1 {
                // The first byte went to the other reader.
                let _ = self
                    .state
                    .decompress(&[0x1f], &mut [], InflateFlush::NoFlush);
            }
        }
    }

    fn step(&mut self, input: &[u8], flush: i32, most: usize) -> Result<Step, Failure> {
        self.recognise(input);
        let kind = match flush {
            2 => InflateFlush::SyncFlush,
            Z_FINISH => InflateFlush::Finish,
            5 => InflateFlush::Block,
            _ => InflateFlush::NoFlush,
        };
        let mut read = 0;
        let mut ended = false;
        let (out, full) = fill(most, |room| {
            let mut wrote = 0;
            loop {
                let (before_in, before_out) = (self.state.total_in(), self.state.total_out());
                let mut answer = self
                    .state
                    .decompress(&input[read..], &mut room[wrote..], kind);
                read += (self.state.total_in() - before_in) as usize;
                if matches!(answer, Err(InflateError::NeedDict { .. })) {
                    if self.dictionary.is_empty() {
                        return Err(Failure::new(2, "Z_NEED_DICT", "Missing dictionary"));
                    }
                    if self.state.set_dictionary(&self.dictionary).is_err() {
                        return Err(Failure::new(2, "Z_NEED_DICT", "Bad dictionary"));
                    }
                    let before = self.state.total_in();
                    answer = self
                        .state
                        .decompress(&input[read..], &mut room[wrote..], kind);
                    read += (self.state.total_in() - before) as usize;
                }
                wrote += (self.state.total_out() - before_out) as usize;
                match answer {
                    Ok(Status::StreamEnd) => ended = true,
                    Ok(_) => {
                        ended = false;
                        return Ok((wrote, false));
                    }
                    Err(e) => {
                        let (errno, code) = match e {
                            InflateError::MemError => (-4, "Z_MEM_ERROR"),
                            InflateError::StreamError => (-2, "Z_STREAM_ERROR"),
                            _ => (-3, "Z_DATA_ERROR"),
                        };
                        let said = self.state.error_message().unwrap_or("Zlib error");
                        return Err(Failure::new(errno, code, said));
                    }
                }
                // More of a gzip file: another member, or zeros that fill it up.
                if self.wrap != Wrap::Gzip || input.get(read).is_none_or(|&next| next == 0) {
                    return Ok((wrote, true));
                }
                self.renew();
            }
        })?;
        if !full && !ended && flush == Z_FINISH {
            return Err(Failure::cut_short());
        }
        Ok(Step {
            out,
            rest: input.len() - read,
            full,
        })
    }
}

/// Memory for the Brotli reader.
struct Heap;

struct Cells<T>(Box<[T]>);

impl<T> Default for Cells<T> {
    fn default() -> Self {
        Self(Box::default())
    }
}

impl<T> brotli_decompressor::SliceWrapper<T> for Cells<T> {
    fn slice(&self) -> &[T] {
        &self.0
    }
}

impl<T> brotli_decompressor::SliceWrapperMut<T> for Cells<T> {
    fn slice_mut(&mut self) -> &mut [T] {
        &mut self.0
    }
}

impl<T: Clone + Default> brotli_decompressor::Allocator<T> for Heap {
    type AllocatedMemory = Cells<T>;

    fn alloc_cell(&mut self, len: usize) -> Cells<T> {
        Cells(vec![T::default(); len].into_boxed_slice())
    }

    fn free_cell(&mut self, _cells: Cells<T>) {}
}

fn too_many() -> Failure {
    Failure::new(-4, "Z_MEM_ERROR", "too many zlib streams are open")
}

/// Brotli's kinds of flush: 0 more follows, 1 flush, 2 the end.
fn unbrotli<A, B, C>(
    state: &mut BrotliState<A, B, C>,
    input: &[u8],
    flush: i32,
    most: usize,
) -> Result<Step, Failure>
where
    A: brotli_decompressor::Allocator<u8>,
    B: brotli_decompressor::Allocator<u32>,
    C: brotli_decompressor::Allocator<HuffmanCode>,
{
    let mut left = input.len();
    let mut read = 0;
    let mut total = 0;
    let mut hungry = false;
    let (out, full) = fill(most, |room| {
        let mut space = room.len();
        let mut wrote = 0;
        let result = BrotliDecompressStream(
            &mut left, &mut read, input, &mut space, &mut wrote, room, &mut total, state,
        );
        hungry = matches!(result, BrotliResult::NeedsMoreInput);
        if matches!(result, BrotliResult::ResultFailure) {
            let named = format!("{:?}", state.error_code);
            return Err(Failure {
                errno: state.error_code as i32,
                code: format!("ERR_{}", named.trim_start_matches("BROTLI_DECODER")),
                message: "Decompression failed".into(),
            });
        }
        Ok((wrote, !matches!(result, BrotliResult::NeedsMoreOutput)))
    })?;
    if hungry && flush == 2 {
        return Err(Failure::cut_short());
    }
    Ok(Step {
        out,
        rest: left,
        full,
    })
}

impl Store {
    fn step(&mut self, input: &[u8], flush: i32, most: usize) -> Step {
        let mut out = Vec::new();
        let take_pending = self.pending.len().min(most);
        if take_pending > 0 {
            out.extend(self.pending.drain(..take_pending));
        }
        let mut read = 0;
        if !self.over {
            while read < input.len() && out.len() < most {
                let take = (input.len() - read).min(65_536);
                let block = &input[read..read + take];
                // The stream's first bits are its window's size (one bit,
                // 64 KiB), before the first block's own: not the last, four
                // nibbles of length, stored.
                let len = (block.len() - 1) as u32;
                let head = if self.begun {
                    (len << 3) | (1 << 19)
                } else {
                    (len << 4) | (1 << 20)
                };
                self.begun = true;
                let header = &head.to_le_bytes()[..3];
                let space = most - out.len();
                if header.len() + block.len() <= space {
                    out.extend_from_slice(header);
                    out.extend_from_slice(block);
                } else {
                    let h = header.len().min(space);
                    out.extend_from_slice(&header[..h]);
                    self.pending.extend(&header[h..]);
                    let b = (space - h).min(block.len());
                    out.extend_from_slice(&block[..b]);
                    self.pending.extend(&block[b..]);
                }
                read += take;
            }
            if flush == 2 && read == input.len() {
                self.over = true;
                let end = if self.begun { 0x03 } else { 0x06 };
                if out.len() < most {
                    out.push(end);
                } else {
                    self.pending.push_back(end);
                }
            }
        }
        let rest = input.len() - read;
        let full = !self.pending.is_empty() || (!self.over && rest > 0);
        Step { out, rest, full }
    }
}

/// zlib only ever uses the trailing `1 << windowBits` bytes (at most 32 KiB)
/// of a preset dictionary.
fn dict_limit(window: i32) -> usize {
    let bits = if (8..=15).contains(&window) {
        window as u32
    } else {
        15
    };
    1usize << bits
}

/// zlib's CRC-32 of `data`, going on from `so_far`.
pub fn crc32(so_far: u32, data: &[u8]) -> u32 {
    zlib_rs::crc32::crc32(so_far, data)
}

/// `[message, errno, code]`, which the shim throws as Node's error.
fn refusal<'js>(c: &Ctx<'js>, failure: Failure) -> JsResult<Value<'js>> {
    let list = rquickjs::Array::new(c.clone())?;
    list.set(0, failure.message)?;
    list.set(1, failure.errno)?;
    list.set(2, failure.code)?;
    Ok(list.into_value())
}

/// `open(mode, level, window, memory, strategy, dictionary)`: the stream as
/// `{ step, reset, level, close }`, or a refusal.
/// `step(buffer, offset, length, flush, most)` answers `[bytes, unread, full]`.
fn open<'js>(
    c: Ctx<'js>,
    mode: String,
    level: i32,
    window: i32,
    memory: i32,
    strategy: i32,
    dictionary: Option<ArrayBuffer<'js>>,
) -> JsResult<Value<'js>> {
    let options = Options {
        level,
        window,
        memory,
        strategy,
    };
    let dict_cap = dict_limit(window);
    let dictionary = if matches!(
        mode.as_str(),
        "gzip" | "gunzip" | "brotliCompress" | "brotliDecompress"
    ) {
        Vec::new()
    } else {
        dictionary
            .and_then(|d| {
                let len = d.len();
                let start = len.saturating_sub(dict_cap);
                with_part(&d, start as f64, (len - start) as f64, <[u8]>::to_vec)
            })
            .unwrap_or_default()
    };
    let stream = match Stream::open(&mode, options, dictionary) {
        Ok(stream) => Rc::new(RefCell::new(Some(stream))),
        Err(failure) => return refusal(&c, failure),
    };
    let handle = Object::new(c.clone())?;
    let own = stream.clone();
    handle.set(
        "step",
        Function::new(
            c.clone(),
            move |c: Ctx<'js>,
                  buffer: ArrayBuffer<'js>,
                  offset: f64,
                  length: f64,
                  flush: i32,
                  most: f64|
                  -> JsResult<Value<'js>> {
                let mut guard = own.borrow_mut();
                let Some(stream) = guard.as_mut() else {
                    return refusal(
                        &c,
                        Failure::new(-2, "Z_STREAM_ERROR", "zlib binding closed"),
                    );
                };
                let step = with_part(&buffer, offset, length, |input| {
                    stream.step(input, flush, most as usize)
                })
                .ok_or_else(|| Exception::throw_type(&c, GONE))?;
                let step = match step {
                    Ok(step) => step,
                    Err(failure) => return refusal(&c, failure),
                };
                let list = rquickjs::Array::new(c.clone())?;
                list.set(0, super::runtime::give(c.clone(), step.out)?)?;
                list.set(1, step.rest as f64)?;
                list.set(2, step.full)?;
                Ok(list.into_value())
            },
        )?,
    )?;
    let own = stream.clone();
    handle.set(
        "reset",
        Function::new(c.clone(), move |c: Ctx<'js>| -> JsResult<Value<'js>> {
            let mut guard = own.borrow_mut();
            let Some(stream) = guard.as_mut() else {
                return refusal(
                    &c,
                    Failure::new(-2, "Z_STREAM_ERROR", "zlib binding closed"),
                );
            };
            match stream.reset() {
                Ok(()) => Ok(Value::new_null(c)),
                Err(failure) => refusal(&c, failure),
            }
        })?,
    )?;
    let own = stream.clone();
    handle.set(
        "level",
        Function::new(c.clone(), move |level: i32| {
            if let Some(stream) = own.borrow_mut().as_mut() {
                stream.level(level);
            }
        })?,
    )?;
    handle.set(
        "close",
        Function::new(c, move || {
            stream.borrow_mut().take();
        })?,
    )?;
    Ok(handle.into_value())
}

const GONE: &str = "the input is no longer there";

/// What `read` makes of `length` bytes of the buffer, or nothing when they
/// are not there. `read` gets no context, so no script runs meanwhile.
fn with_part<T>(
    buffer: &ArrayBuffer<'_>,
    offset: f64,
    length: f64,
    read: impl FnOnce(&[u8]) -> T,
) -> Option<T> {
    // SAFETY: the engine's memory is only read here, and nothing runs in the
    // engine before `read` is done.
    let bytes = unsafe { buffer.as_bytes() }?;
    Some(read(bytes.get(offset as usize..)?.get(..length as usize)?))
}

/// Puts the native part on the global, where `js/prelude.js` takes it.
pub fn install<'js>(ctx: &Ctx<'js>, global: &Object<'js>) -> JsResult<()> {
    let native = Object::new(ctx.clone())?;
    native.set("open", Function::new(ctx.clone(), open)?)?;
    native.set(
        "crc32",
        Function::new(
            ctx.clone(),
            |c: Ctx<'_>, buffer: ArrayBuffer<'_>, offset: f64, length: f64, so_far: u32| {
                with_part(&buffer, offset, length, |data| crc32(so_far, data))
                    .ok_or_else(|| Exception::throw_type(&c, GONE))
            },
        )?,
    )?;
    global.set("__zlib", native)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FINISH: i32 = Z_FINISH;
    const SYNC: i32 = 2;

    /// All of `input` through one stream, `at_once` bytes at a time.
    fn through(
        stream: &mut Stream,
        input: &[u8],
        at_once: usize,
        last: i32,
    ) -> Result<Vec<u8>, Failure> {
        let mut out = Vec::new();
        let pieces: Vec<&[u8]> = input.chunks(at_once).collect();
        let count = pieces.len().max(1);
        for n in 0..count {
            let mut piece = pieces.get(n).copied().unwrap_or_default();
            let flush = if n + 1 == count { last } else { 0 };
            loop {
                let step = stream.step(piece, flush, 1000)?;
                out.extend_from_slice(&step.out);
                piece = &piece[piece.len() - step.rest..];
                if !step.full {
                    break;
                }
            }
        }
        Ok(out)
    }

    fn one(mode: &str, input: &[u8]) -> Result<Vec<u8>, Failure> {
        let last = if mode.starts_with("brotli") {
            2
        } else {
            FINISH
        };
        through(
            &mut Stream::open(mode, Options::default(), Vec::new())?,
            input,
            usize::MAX,
            last,
        )
    }

    /// Text that packs well and does not repeat exactly.
    fn sample(len: usize) -> Vec<u8> {
        let mut seed = 7u32;
        let mut out = Vec::with_capacity(len);
        while out.len() < len {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            out.extend_from_slice(format!("{} tracks, ", (seed >> 16) % 997).as_bytes());
        }
        out.truncate(len);
        out
    }

    #[test]
    fn every_kind_gives_back_what_went_in() {
        let text = sample(90_000);
        for (pack, unpack) in [
            ("deflate", "inflate"),
            ("deflateRaw", "inflateRaw"),
            ("gzip", "gunzip"),
            ("gzip", "unzip"),
            ("deflate", "unzip"),
            ("brotliCompress", "brotliDecompress"),
        ] {
            let last = if pack.starts_with("brotli") {
                2
            } else {
                FINISH
            };
            for window in [9, 12, 15] {
                for at_once in [1, 777, usize::MAX] {
                    let options = Options {
                        window,
                        ..Options::default()
                    };
                    let mut packer = Stream::open(pack, options, Vec::new()).unwrap();
                    let packed = through(&mut packer, &text, at_once, last).unwrap();
                    let mut unpacker = Stream::open(unpack, options, Vec::new()).unwrap();
                    let back = through(&mut unpacker, &packed, at_once, last).unwrap();
                    assert!(back == text, "{pack} {unpack} {window} {at_once}");
                    if !pack.starts_with("brotli") && at_once > 1 {
                        assert!(packed.len() < text.len() / 2, "{pack} packs");
                    }
                }
            }
        }
        assert_eq!(
            one("brotliDecompress", &one("brotliCompress", b"").unwrap()),
            Ok(vec![])
        );
    }

    /// What a WebSocket does: one stream for all messages, each ended by a
    /// flush, so the second message is told by the first.
    #[test]
    fn a_window_lasts_from_message_to_message() {
        let mut packer = Stream::open("deflateRaw", Options::default(), Vec::new()).unwrap();
        let mut unpacker = Stream::open("inflateRaw", Options::default(), Vec::new()).unwrap();
        let text = sample(3000);
        let first = through(&mut packer, &text, usize::MAX, SYNC).unwrap();
        let second = through(&mut packer, &text, usize::MAX, SYNC).unwrap();
        assert!(
            second.len() * 10 < first.len(),
            "{} {}",
            first.len(),
            second.len()
        );
        assert!(second.ends_with(&[0, 0, 0xff, 0xff]));
        assert!(through(&mut unpacker, &first, usize::MAX, SYNC).unwrap() == text);
        assert!(through(&mut unpacker, &second, usize::MAX, SYNC).unwrap() == text);
        // On its own the second one is not readable.
        let mut alone = Stream::open("inflateRaw", Options::default(), Vec::new()).unwrap();
        assert_eq!(
            through(&mut alone, &second, usize::MAX, SYNC)
                .unwrap_err()
                .message,
            "invalid distance too far back"
        );
    }

    /// Written by Node's own `brotliCompressSync("Tidalfast, Tidalfast, Tidalfast!")`.
    #[test]
    fn brotli_of_others_is_read_and_errors_have_nodes_names() {
        let packed = [
            0x1b, 0x1f, 0x00, 0xf8, 0xc5, 0x6d, 0x6c, 0x5d, 0xfd, 0xbe, 0xe9, 0x38, 0x42, 0x04,
            0x41, 0xaf, 0x4a, 0x91, 0xa1, 0x22, 0x80, 0xe9, 0xa9, 0x6c, 0xe7, 0x5e, 0x40,
        ];
        for at_once in [1, 5, usize::MAX] {
            let mut stream =
                Stream::open("brotliDecompress", Options::default(), Vec::new()).unwrap();
            assert_eq!(
                through(&mut stream, &packed, at_once, 2).as_deref(),
                Ok(&b"Tidalfast, Tidalfast, Tidalfast!"[..])
            );
        }
        assert_eq!(
            one("brotliDecompress", &packed[..9]),
            Err(Failure::cut_short())
        );
        let refused = one("brotliDecompress", b"not brotli at all").unwrap_err();
        assert_eq!(refused.message, "Decompression failed");
        assert_eq!(
            (refused.code.as_str(), refused.errno),
            ("ERR__ERROR_FORMAT_PADDING_2", -15)
        );
    }

    #[test]
    fn gzip_members_follow_each_other_and_zeros_may_fill_up() {
        let mut file = one("gzip", b"abc").unwrap();
        file.extend(one("gzip", b"def").unwrap());
        assert_eq!(one("gunzip", &file).as_deref(), Ok(&b"abcdef"[..]));
        let mut padded = file.clone();
        padded.extend([0; 10]);
        assert_eq!(one("gunzip", &padded).as_deref(), Ok(&b"abcdef"[..]));
        for at_once in [1, 3] {
            let mut unzip = Stream::open("unzip", Options::default(), Vec::new()).unwrap();
            assert_eq!(
                through(&mut unzip, &file, at_once, FINISH).as_deref(),
                Ok(&b"abcdef"[..])
            );
        }
        file.extend(b"junk");
        let refused = one("gunzip", &file).unwrap_err();
        assert_eq!(
            (refused.message.as_str(), refused.errno),
            ("incorrect header check", -3)
        );
    }

    #[test]
    fn broken_data_says_what_is_wrong() {
        let whole = one("gzip", b"abcabcabcabc").unwrap();
        assert_eq!(
            one("gunzip", &whole[..whole.len() - 3]),
            Err(Failure::cut_short())
        );
        assert_eq!(one("gunzip", b""), Err(Failure::cut_short()));
        // Asked not to mind the missing end.
        let mut lenient = Stream::open("gunzip", Options::default(), Vec::new()).unwrap();
        let part = through(&mut lenient, &whole[..whole.len() - 3], usize::MAX, SYNC);
        assert_eq!(part.as_deref(), Ok(&b"abcabcabcabc"[..]));
        let mut wrong = whole.clone();
        let check = wrong.len() - 6;
        wrong[check] ^= 1;
        assert_eq!(
            one("gunzip", &wrong).unwrap_err().message,
            "incorrect data check"
        );
        assert_eq!(
            one("inflateRaw", b"garbage").unwrap_err().message,
            "invalid block type"
        );
    }

    #[test]
    fn dictionaries_are_used_and_missed() {
        let packed = {
            let mut stream =
                Stream::open("deflate", Options::default(), b"abcdef".to_vec()).unwrap();
            through(&mut stream, b"abcdefabcdef", usize::MAX, FINISH).unwrap()
        };
        let read = |dictionary: &[u8]| {
            let mut stream =
                Stream::open("inflate", Options::default(), dictionary.to_vec()).unwrap();
            through(&mut stream, &packed, usize::MAX, FINISH)
        };
        assert_eq!(read(b"abcdef").as_deref(), Ok(&b"abcdefabcdef"[..]));
        assert_eq!(read(b"").unwrap_err().message, "Missing dictionary");
        assert_eq!(read(b"other").unwrap_err().message, "Bad dictionary");
    }

    /// A small file that unpacks to a huge one is given piece by piece, never
    /// more at once than asked for.
    #[test]
    fn a_step_gives_no_more_than_was_asked_for() {
        let mut packer = Stream::open("gzip", Options::default(), Vec::new()).unwrap();
        let bomb = through(&mut packer, &vec![0; 4_000_000], usize::MAX, FINISH).unwrap();
        assert!(bomb.len() < 10_000);
        let mut stream = Stream::open("gunzip", Options::default(), Vec::new()).unwrap();
        let step = stream.step(&bomb, FINISH, 1_000_000).unwrap();
        assert_eq!((step.out.len(), step.full), (1_000_000, true));
        let mut total = step.out.len();
        let mut rest = &bomb[bomb.len() - step.rest..];
        loop {
            let step = stream.step(rest, FINISH, 1_000_000).unwrap();
            total += step.out.len();
            rest = &rest[rest.len() - step.rest..];
            if !step.full {
                break;
            }
        }
        assert_eq!(total, 4_000_000);
        assert_eq!(MAX_OUTPUT, 64 * 1024 * 1024);
    }

    #[test]
    fn streams_left_open_have_a_limit_and_closed_ones_do_not_count() {
        let open = || Stream::open("inflateRaw", Options::default(), Vec::new());
        for _ in 0..MAX_OPEN * 2 {
            drop(open().unwrap());
        }
        let held: Vec<Stream> = std::iter::from_fn(|| open().ok()).collect();
        assert_eq!(held.len(), MAX_OPEN);
        drop(held);
        assert!(open().is_ok());
    }

    /// Four bytes make a Brotli reader keep its largest window: a thousand of
    /// those would take 16 GB. Readers of less are as free as other streams.
    #[test]
    fn brotli_readers_count_by_their_window() {
        let reader = |input: &[u8]| {
            let mut s = Stream::open("brotliDecompress", Options::default(), Vec::new())?;
            s.step(input, 0, 1024).map(|_| s)
        };
        let small = one("brotliCompress", b"small").unwrap();
        let held: Vec<Stream> = (0..200).map(|_| reader(&small[..5]).unwrap()).collect();
        drop(held);
        let large = [0x8f, 0xff, 0xff, 0x61];
        let held: Vec<Stream> = (0..40).map_while(|_| reader(&large).ok()).collect();
        assert_eq!(held.len(), 31);
        drop(held);
        assert!(reader(&large).is_ok());
    }

    #[test]
    fn a_reset_stream_begins_anew() {
        for (mode, last) in [
            ("gzip", FINISH),
            ("deflateRaw", FINISH),
            ("brotliCompress", 2),
        ] {
            let mut stream = Stream::open(mode, Options::default(), Vec::new()).unwrap();
            let first = through(&mut stream, b"hello hello", usize::MAX, last).unwrap();
            stream.reset().unwrap();
            let again = through(&mut stream, b"hello hello", usize::MAX, last).unwrap();
            assert_eq!(first, again, "{mode}");
        }
        assert_eq!(crc32(crc32(0, b"hel"), b"lo"), 907_060_870);
    }

    #[test]
    fn brotli_compress_bounds_pending_and_returns_unread_rest() {
        let input = sample(512 * 1024);
        let mut packer = Stream::open("brotliCompress", Options::default(), Vec::new()).unwrap();
        let first = packer.step(&input, 0, 1).unwrap();
        assert_eq!(first.out.len(), 1);
        assert!(first.rest > 0, "must leave unread bytes in rest");
        assert!(first.full);
        if let Codec::Store(store) = &packer.0 {
            assert!(
                store.pending.len() <= 65_540,
                "pending grew to {}",
                store.pending.len()
            );
        }
        // Even repeatedly feeding a fresh large buffer with `most = 1` keeps `pending` bounded.
        for _ in 0..8 {
            let s = packer.step(&input, 0, 1).unwrap();
            assert_eq!(s.out.len(), 1);
            assert_eq!(s.rest, input.len());
            assert!(s.full);
        }
        if let Codec::Store(store) = &packer.0 {
            assert!(
                store.pending.len() <= 65_540,
                "pending grew to {}",
                store.pending.len()
            );
        }
        // Full round-trip with small output buffer (`most = 777`).
        let mut fresh = Stream::open("brotliCompress", Options::default(), Vec::new()).unwrap();
        let mut packed = Vec::new();
        let mut slice = input.as_slice();
        loop {
            let step = fresh.step(slice, 2, 777).unwrap();
            packed.extend_from_slice(&step.out);
            slice = &slice[slice.len() - step.rest..];
            if !step.full {
                break;
            }
        }
        assert!(slice.is_empty());
        assert_eq!(one("brotliDecompress", &packed).unwrap(), input);
    }

    #[test]
    fn dictionary_copy_is_capped_to_window_size() {
        let huge = vec![b'a'; 256 * 1024];
        let s9 = Stream::open(
            "deflate",
            Options {
                window: 9,
                ..Options::default()
            },
            huge.clone(),
        )
        .unwrap();
        if let Codec::Pack(pack) = &s9.0 {
            assert_eq!(pack.dictionary.len(), 1 << 9);
        } else {
            panic!("expected Pack");
        }
        let s15 = Stream::open("inflate", Options::default(), huge).unwrap();
        if let Codec::Unpack(unpack) = &s15.0 {
            assert_eq!(unpack.dictionary.len(), 1 << 15);
        } else {
            panic!("expected Unpack");
        }
    }

    #[test]
    fn brotli_reset_releases_window_slots() {
        let large = [0x8f, 0xff, 0xff, 0x61];
        let mut s = Stream::open("brotliDecompress", Options::default(), Vec::new()).unwrap();
        s.step(&large, 0, 1024).unwrap();
        assert!(s.1 > 1, "expected multi-slot window accounting: {}", s.1);
        let before = OPEN.with(Cell::get);
        s.reset().unwrap();
        assert_eq!(s.1, 1);
        let after = OPEN.with(Cell::get);
        assert!(
            after < before,
            "OPEN should drop on reset: {before} -> {after}"
        );
        drop(s);
    }
}
