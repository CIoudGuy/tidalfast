//! Dedicated Web Workers (`new Worker(blobUrl, options)`) for Luna plugins.
//!
//! Each worker runs in its own QuickJS runtime on a low-priority OS thread with
//! the browser worker shims (`prelude.js`, `media.js` in worker mode, and
//! `ml.js` in worker mode), plus thread-local WebCodecs (`AudioDecoder`),
//! `OffscreenCanvas` / `ImageBitmap`, WebAssembly, and native depth estimation.
//!
//! * Heavy DSP, audio decoding, or synchronous loops inside a worker never
//!   block the main Luna thread, sibling plugins, or UI animation frames.
//! * `postMessage` transfers structured-cloned values and binary buffers
//!   directly over Rust channels with no hidden-window timer throttling.
//! * `worker.terminate()`, `self.close()`, plugin unload, and Luna shutdown set
//!   an atomic stop flag read by QuickJS's interrupt handler so even tight
//!   synchronous loops stop immediately.
//! * Every `fetch` and `depth.*` async op from a worker goes through the main
//!   Luna thread under the owning plugin's identity and permissions.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use rquickjs::context::EvalOptions;
use rquickjs::loader::{ImportAttributes, Loader, Resolver};
use rquickjs::module::Declared;
use rquickjs::{
    Array, ArrayBuffer, CatchResultExt, CaughtError, Context, Ctx, Exception, Function, Module,
    Object, Persistent, Runtime,
};
use serde_json::{Value, json};

use super::Msg;

/// Dedicated workers one plugin may run at once, and all plugins together.
pub const MAX_PER_PLUGIN: usize = 4;
pub const MAX_WORKERS: usize = 8;
/// Largest single message (`meta` + binary buffers) crossing thread bounds.
pub const MAX_MESSAGE_BYTES: usize = 64 << 20;
/// Maximum per-worker QuickJS heap cap (bounded when runtime limit is larger).
const MAX_WORKER_MEMORY: usize = 256 << 20;
/// Async op ids handed to the Luna thread for workers count down from here
/// (plugins count up from 1; forks count down from -1_000_000).
const FIRST_OP: f64 = -2_000_000.0;

/// Shared registry of JavaScript `blob:` modules created via `URL.createObjectURL`
/// so dedicated worker threads can `import(blobUrl)` modules created on the main
/// thread (such as transformers.js) under the same-plugin ownership check.
#[derive(Clone, Default)]
pub(super) struct BlobRegistry(Arc<Mutex<HashMap<String, BlobEntry>>>);

#[derive(Clone)]
pub(super) struct BlobEntry {
    pub owner: Option<String>,
    pub bytes: Vec<u8>,
}

impl BlobRegistry {
    pub(super) fn put(&self, url: String, owner: Option<String>, bytes: Vec<u8>) {
        let mut map = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        map.insert(url, BlobEntry { owner, bytes });
    }

    pub(super) fn remove(&self, url: &str) {
        let mut map = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        map.remove(url);
    }

    pub(super) fn sweep_plugin(&self, plugin: &str) {
        let mut map = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        map.retain(|_, entry| entry.owner.as_deref() != Some(plugin));
    }

    pub(super) fn get(&self, url: &str) -> Option<BlobEntry> {
        let map = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        map.get(url).cloned()
    }
}

/// Serialised structured-clone payload plus raw binary buffers transferred
/// across the main/worker thread boundary without base64 overhead.
pub struct WorkerPayload {
    pub meta: String,
    pub bufs: Vec<Vec<u8>>,
}

impl WorkerPayload {
    pub fn byte_len(&self) -> usize {
        self.meta.len() + self.bufs.iter().map(Vec::len).sum::<usize>()
    }
}

/// Messages sent from the main Luna thread to a dedicated worker thread.
pub enum ToWorker {
    Message(WorkerPayload),
    OpDone { id: f64, ok: bool, json: String },
    Terminate,
}

/// Messages sent from a dedicated worker thread back to the main Luna thread.
pub enum FromWorker {
    Message {
        handle: u32,
        payload: WorkerPayload,
    },
    Error {
        handle: u32,
        message: String,
    },
    Log {
        handle: u32,
        level: &'static str,
        msg: String,
    },
    Closed {
        handle: u32,
    },
    Op {
        handle: u32,
        name: String,
        arg: String,
        reply: SyncSender<String>,
    },
    OpAsync {
        handle: u32,
        name: String,
        arg: String,
        id: f64,
    },
}

/// Launch parameters for a dedicated worker thread.
pub struct Spawn {
    pub plugin: Option<String>,
    pub runtime: super::RuntimeId,
    pub url: String,
    pub name: String,
    pub is_module: bool,
    pub bytes: Vec<u8>,
    pub memory_limit: usize,
    pub wasm_watchdog: Duration,
    pub wasm_memory_limit: usize,
    pub blobs: BlobRegistry,
}

struct WorkerSlot {
    plugin: Option<String>,
    tx: Sender<ToWorker>,
    stop: Arc<AtomicBool>,
}

/// Active dedicated workers for a Luna runtime. Lives on the main Luna thread.
#[derive(Default)]
pub struct WorkerHub {
    next: u32,
    workers: HashMap<u32, WorkerSlot>,
    next_op: f64,
    /// Global async op id handed to the Luna thread -> (worker handle, local id).
    ops: HashMap<u64, (u32, f64)>,
}

fn op_key(id: f64) -> u64 {
    id.to_bits()
}

impl WorkerHub {
    pub fn start(&mut self, spawn: Spawn, luna: Sender<Msg>) -> Result<u32, String> {
        if self.workers.len() >= MAX_WORKERS {
            return Err("Too many workers are running".into());
        }
        if let Some(plugin) = spawn.plugin.as_deref()
            && self
                .workers
                .values()
                .filter(|w| w.plugin.as_deref() == Some(plugin))
                .count()
                >= MAX_PER_PLUGIN
        {
            return Err("Too many workers are running for this plugin".into());
        }
        self.next = self.next.wrapping_add(1).max(1);
        let handle = self.next;
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let plugin = spawn.plugin.clone();
        let stop_flag = stop.clone();
        std::thread::Builder::new()
            .name(format!("luna-worker-{handle}"))
            .stack_size(16 * 1024 * 1024)
            .spawn(move || worker_main(handle, spawn, rx, luna, stop_flag))
            .map_err(|e| format!("Could not start worker thread: {e}"))?;
        self.workers.insert(handle, WorkerSlot { plugin, tx, stop });
        Ok(handle)
    }

    pub fn plugin_of(&self, handle: u32) -> Option<Option<&str>> {
        self.workers.get(&handle).map(|w| w.plugin.as_deref())
    }

    pub fn send(&self, handle: u32, payload: WorkerPayload) -> Result<(), String> {
        if payload.byte_len() > MAX_MESSAGE_BYTES {
            return Err("Worker message is too large".into());
        }
        let Some(slot) = self.workers.get(&handle) else {
            return Ok(());
        };
        let _ = slot.tx.send(ToWorker::Message(payload));
        Ok(())
    }

    pub fn terminate(&mut self, handle: u32) {
        if let Some(slot) = self.workers.remove(&handle) {
            slot.stop.store(true, Ordering::Release);
            let _ = slot.tx.send(ToWorker::Terminate);
        }
        self.ops.retain(|_, (h, _)| *h != handle);
    }

    pub fn ended(&mut self, handle: u32) {
        self.workers.remove(&handle);
        self.ops.retain(|_, (h, _)| *h != handle);
    }

    pub fn op_id(&mut self, handle: u32, local_id: f64) -> f64 {
        if self.next_op == 0.0 {
            self.next_op = FIRST_OP;
        }
        let global = self.next_op;
        self.next_op -= 1.0;
        self.ops.insert(op_key(global), (handle, local_id));
        global
    }

    /// Routes a finished async op back to its worker. Returns `Some(json)` when
    /// `id` does not belong to any worker so forks or the main runtime handle it.
    pub fn op_done(&mut self, id: f64, ok: bool, json: String) -> Option<String> {
        if id > FIRST_OP {
            return Some(json);
        }
        if let Some((handle, local_id)) = self.ops.remove(&op_key(id))
            && let Some(slot) = self.workers.get(&handle)
        {
            let _ = slot.tx.send(ToWorker::OpDone {
                id: local_id,
                ok,
                json,
            });
        }
        None
    }

    pub fn close_plugin(&mut self, plugin: &str) {
        let handles: Vec<u32> = self
            .workers
            .iter()
            .filter(|(_, w)| w.plugin.as_deref() == Some(plugin))
            .map(|(h, _)| *h)
            .collect();
        for handle in handles {
            self.terminate(handle);
        }
    }

    pub fn stop_all(&mut self) {
        for (_, slot) in self.workers.drain() {
            slot.stop.store(true, Ordering::Release);
            let _ = slot.tx.send(ToWorker::Terminate);
        }
        self.ops.clear();
    }
}

struct WorkerState {
    handle: u32,
    plugin: Option<String>,
    runtime: super::RuntimeId,
    blobs: BlobRegistry,
    luna: Sender<Msg>,
    stop: Arc<AtomicBool>,
    memory_limit: usize,
}

impl WorkerState {
    fn stopping(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    fn log(&self, level: &'static str, msg: String) {
        let _ = self.luna.send(Msg::Worker(FromWorker::Log {
            handle: self.handle,
            level,
            msg,
        }));
    }

    fn error(&self, message: String) {
        if !self.stopping() {
            let _ = self.luna.send(Msg::Worker(FromWorker::Error {
                handle: self.handle,
                message,
            }));
        }
    }

    fn op_sync(&self, name: &str, arg: String) -> String {
        let a: Value = serde_json::from_str(&arg).unwrap_or(Value::Null);
        if let Some(r) = super::runtime::pure_op(name, &a) {
            return match r {
                Ok(v) => json!({ "ok": v }),
                Err(e) => json!({ "err": e }),
            }
            .to_string();
        }
        match name {
            "log" => {
                let level = match a.get("level").and_then(Value::as_str).unwrap_or("info") {
                    "error" => "error",
                    "warn" => "warn",
                    "debug" => "debug",
                    _ => "info",
                };
                let msg = a
                    .get("msg")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                self.log(level, msg);
                json!({ "ok": null }).to_string()
            }
            "heap.limit" => json!({ "ok": self.memory_limit }).to_string(),
            "watchdog.reset" | "env" => json!({ "ok": {} }).to_string(),
            _ => {
                if self.stopping() {
                    return json!({ "err": "Worker was terminated" }).to_string();
                }
                let (reply_tx, reply_rx) = mpsc::sync_channel(1);
                if self
                    .luna
                    .send(Msg::Worker(FromWorker::Op {
                        handle: self.handle,
                        name: name.to_string(),
                        arg,
                        reply: reply_tx,
                    }))
                    .is_err()
                {
                    return json!({ "err": "Luna runtime stopped" }).to_string();
                }
                reply_rx
                    .recv()
                    .unwrap_or_else(|_| json!({ "err": "Luna runtime stopped" }).to_string())
            }
        }
    }
}

thread_local! {
    static CURRENT: RefCell<Option<Rc<WorkerState>>> = const { RefCell::new(None) };
    static WORKER_MODULE_ENTRY: RefCell<Option<Persistent<Function<'static>>>> = const { RefCell::new(None) };
}

fn current<'js>(c: &Ctx<'js>) -> rquickjs::Result<Rc<WorkerState>> {
    CURRENT
        .with(|s| s.borrow().clone())
        .ok_or_else(|| Exception::throw_message(c, "Worker has ended"))
}

fn fetch_take<'js>(c: Ctx<'js>, token: String) -> rquickjs::Result<ArrayBuffer<'js>> {
    let state = current(&c)?;
    let bytes = super::downloads::take(state.runtime, state.plugin.as_deref(), &token)
        .map_err(|e| Exception::throw_message(&c, &e))?;
    ArrayBuffer::new(c, bytes)
}

fn fetch_drop(c: Ctx<'_>, token: String) -> rquickjs::Result<()> {
    let state = current(&c)?;
    super::downloads::release(state.runtime, state.plugin.as_deref(), &token);
    Ok(())
}

fn eval_as<'js>(
    ctx: Ctx<'js>,
    code: String,
    filename: String,
) -> rquickjs::Result<rquickjs::Value<'js>> {
    let mut opts = EvalOptions::default();
    opts.strict = false;
    opts.filename = Some(filename);
    let value = ctx.eval_with_options(code, opts)?;
    super::runtime::drop_stale_exception(&ctx);
    Ok(value)
}

struct WorkerResolver {
    plugin: Option<String>,
    entry_url: String,
    blobs: BlobRegistry,
}

impl Resolver for WorkerResolver {
    fn resolve<'js>(
        &mut self,
        _ctx: &Ctx<'js>,
        base: &str,
        name: &str,
        _attributes: Option<ImportAttributes<'js>>,
    ) -> rquickjs::Result<String> {
        let clean = name.split('#').next().unwrap_or(name);
        if clean == self.entry_url {
            return Ok(format!(
                "plugin:{}@{}",
                urlencoding::encode(self.plugin.as_deref().unwrap_or("worker")),
                clean
            ));
        }
        if clean.starts_with("blob:") {
            let Some(entry) = self.blobs.get(clean) else {
                return Err(rquickjs::Error::new_resolving_message(
                    base,
                    name,
                    "Only blob: URLs of JavaScript the plugin made can be imported",
                ));
            };
            if entry.owner != self.plugin {
                return Err(rquickjs::Error::new_resolving_message(
                    base,
                    name,
                    "A worker can only import blob: URLs its own plugin made",
                ));
            }
            return Ok(format!(
                "plugin:{}@{}",
                urlencoding::encode(self.plugin.as_deref().unwrap_or("worker")),
                clean
            ));
        }
        Err(rquickjs::Error::new_resolving_message(
            base,
            name,
            "Luna workers can only import blob: URLs of JavaScript the plugin made",
        ))
    }
}

struct WorkerLoader {
    entry_url: String,
    entry_bytes: Vec<u8>,
    blobs: BlobRegistry,
}

impl Loader for WorkerLoader {
    fn load<'js>(
        &mut self,
        ctx: &Ctx<'js>,
        name: &str,
        _attributes: Option<ImportAttributes<'js>>,
    ) -> rquickjs::Result<Module<'js, Declared>> {
        let Some((_, rest)) = name.split_once("@blob:") else {
            return Err(rquickjs::Error::new_loading(name));
        };
        let url = format!("blob:{rest}");
        let bytes = if url == self.entry_url {
            self.entry_bytes.clone()
        } else {
            self.blobs
                .get(&url)
                .map(|e| e.bytes)
                .ok_or_else(|| rquickjs::Error::new_loading_message(name, "the blob is gone"))?
        };
        let raw_src = String::from_utf8_lossy(&bytes).into_owned();
        let transformed = WORKER_MODULE_ENTRY
            .with(|slot| -> rquickjs::Result<Option<String>> {
                let Some(func) = slot.borrow().as_ref().cloned() else {
                    return Ok(None);
                };
                let f = func.restore(ctx)?;
                let out: rquickjs::Value<'js> = f.call((url.clone(), raw_src.clone()))?;
                out.as_string().map(rquickjs::String::to_string).transpose()
            })?
            .unwrap_or(raw_src);
        let module = Module::declare(ctx.clone(), name, transformed)?;
        super::runtime::drop_stale_exception(ctx);
        Ok(module)
    }
}

const ENTRIES: &[&str] = &[
    "__luna_tick",
    "__luna_resolve",
    "__worker_start",
    "__worker_message",
];

const LOCKDOWN: &str = r#"for (const k of ["__op", "__op_async", "__caller", "__eval", "__utf8_enc", "__utf8_dec", "__b64_enc", "__b64_dec", "__fetch_take", "__fetch_drop", "__gc_maybe", "__blob_put", "__blob_del", "__canvas", "__wasm", "__depth", "__webcodecs", "__worker", "__luna_module", "__lunaInternal", "__lunaWorker", "__luna_tick", "__luna_resolve", "__worker_start", "__worker_message"]) delete globalThis[k];"#;

struct Entries(HashMap<&'static str, Persistent<Function<'static>>>);

fn failure<'js>(ctx: &Ctx<'js>, e: CaughtError<'js>) -> String {
    match e {
        CaughtError::Exception(e) => {
            let msg = e.message().unwrap_or_else(|| "Error".into());
            match e.stack() {
                Some(s) if !s.is_empty() => format!("{msg}\n{s}"),
                _ => msg,
            }
        }
        CaughtError::Value(v) => ctx
            .json_stringify(v)
            .ok()
            .flatten()
            .and_then(|s| s.to_string().ok())
            .unwrap_or_else(|| "Error".into()),
        CaughtError::Error(e) => e.to_string(),
    }
}

pub(super) fn extract_buffers(bufs: Vec<ArrayBuffer<'_>>) -> Result<Vec<Vec<u8>>, String> {
    let mut out = Vec::with_capacity(bufs.len());
    let mut total = 0usize;
    for b in bufs {
        let slice = super::runtime::bytes_of(&b, 0.0, b.len() as f64);
        total = total.saturating_add(slice.len());
        if total > MAX_MESSAGE_BYTES {
            return Err("Worker message is too large".into());
        }
        out.push(slice);
    }
    Ok(out)
}

pub(super) fn make_js_buffers<'js>(
    ctx: &Ctx<'js>,
    bufs: Vec<Vec<u8>>,
) -> rquickjs::Result<Array<'js>> {
    let arr = Array::new(ctx.clone())?;
    for (idx, bytes) in bufs.into_iter().enumerate() {
        arr.set(idx, ArrayBuffer::new(ctx.clone(), bytes)?)?;
    }
    Ok(arr)
}

fn worker_main(
    handle: u32,
    spawn: Spawn,
    rx: Receiver<ToWorker>,
    luna: Sender<Msg>,
    stop: Arc<AtomicBool>,
) {
    super::video::step_back();
    let memory_limit = if spawn.memory_limit == 0 {
        0
    } else {
        spawn.memory_limit.min(MAX_WORKER_MEMORY)
    };
    let state = Rc::new(WorkerState {
        handle,
        plugin: spawn.plugin.clone(),
        runtime: spawn.runtime,
        blobs: spawn.blobs.clone(),
        luna: luna.clone(),
        stop,
        memory_limit,
    });
    let ran = std::panic::catch_unwind(AssertUnwindSafe(|| run(&spawn, &state, &rx)));
    if let Err(err) = match ran {
        Ok(r) => r,
        Err(_) => Err("Worker panicked".into()),
    } && !state.stopping()
    {
        state.error(err);
    }
    let _ = luna.send(Msg::Worker(FromWorker::Closed { handle }));
}

fn run(spawn: &Spawn, state: &Rc<WorkerState>, rx: &Receiver<ToWorker>) -> Result<(), String> {
    let rt = Runtime::new().map_err(|e| e.to_string())?;
    rt.set_memory_limit(state.memory_limit);
    rt.set_max_stack_size(8 * 1024 * 1024);
    let gc = super::runtime::GcCap::new(state.memory_limit);
    {
        let stop = state.stop.clone();
        let gc = gc.clone();
        rt.set_interrupt_handler(Some(Box::new(move || {
            gc.check();
            stop.load(Ordering::Acquire)
        })));
    }
    rt.set_loader(
        WorkerResolver {
            plugin: spawn.plugin.clone(),
            entry_url: spawn.url.clone(),
            blobs: spawn.blobs.clone(),
        },
        WorkerLoader {
            entry_url: spawn.url.clone(),
            entry_bytes: spawn.bytes.clone(),
            blobs: spawn.blobs.clone(),
        },
    );
    let ctx = Context::full(&rt).map_err(|e| e.to_string())?;
    gc.attach(&ctx);
    let res = match install(&ctx, spawn, state) {
        Ok(entries) => {
            let r = drive(spawn, state, rx, &rt, &ctx, &entries);
            drop(entries);
            r
        }
        Err(e) => Err(e),
    };
    WORKER_MODULE_ENTRY.with(|e| e.borrow_mut().take());
    ctx.with(|c| super::wasm::teardown(&c));
    super::canvas::shutdown();
    super::webcodecs::shutdown();
    CURRENT.with(|c| c.borrow_mut().take());
    drop(ctx);
    drop(rt);
    res
}

fn install(ctx: &Context, spawn: &Spawn, state: &Rc<WorkerState>) -> Result<Entries, String> {
    ctx.with(|ctx| -> Result<Entries, String> {
        let g = ctx.globals();
        let js = |e: rquickjs::Error| e.to_string();
        CURRENT.with(|c| *c.borrow_mut() = Some(state.clone()));

        let s = state.clone();
        g.set(
            "__op",
            Function::new(
                ctx.clone(),
                move |name: String, arg: String, _claimed: Option<String>| -> String {
                    s.op_sync(&name, arg)
                },
            )
            .map_err(js)?,
        )
        .map_err(js)?;

        let s = state.clone();
        g.set(
            "__op_async",
            Function::new(
                ctx.clone(),
                move |name: String, arg: String, id: f64, _claimed: Option<String>| {
                    let _ = s.luna.send(Msg::Worker(FromWorker::OpAsync {
                        handle: s.handle,
                        name,
                        arg,
                        id,
                    }));
                },
            )
            .map_err(js)?,
        )
        .map_err(js)?;

        let plugin = state.plugin.clone();
        g.set(
            "__caller",
            Function::new(ctx.clone(), move || -> Option<String> { plugin.clone() }).map_err(js)?,
        )
        .map_err(js)?;

        g.set("__eval", Function::new(ctx.clone(), eval_as).map_err(js)?)
            .map_err(js)?;
        g.set(
            "__utf8_enc",
            Function::new(ctx.clone(), super::runtime::utf8_enc).map_err(js)?,
        )
        .map_err(js)?;
        g.set(
            "__utf8_dec",
            Function::new(ctx.clone(), super::runtime::utf8_dec).map_err(js)?,
        )
        .map_err(js)?;
        g.set(
            "__b64_enc",
            Function::new(ctx.clone(), super::runtime::b64_enc).map_err(js)?,
        )
        .map_err(js)?;
        g.set(
            "__b64_dec",
            Function::new(ctx.clone(), super::runtime::b64_dec).map_err(js)?,
        )
        .map_err(js)?;
        g.set(
            "__fetch_take",
            Function::new(ctx.clone(), fetch_take).map_err(js)?,
        )
        .map_err(js)?;
        g.set(
            "__fetch_drop",
            Function::new(ctx.clone(), fetch_drop).map_err(js)?,
        )
        .map_err(js)?;

        let limit = state.memory_limit;
        g.set(
            "__gc_maybe",
            Function::new(ctx.clone(), move |c: Ctx<'_>| {
                if limit == 0 {
                    return;
                }
                // SAFETY: `c` is active on this worker thread; we read memory stats
                // and run GC only at a safe JS->Rust boundary.
                let rt = unsafe { rquickjs::qjs::JS_GetRuntime(c.as_raw().as_ptr()) };
                let mut usage = std::mem::MaybeUninit::<rquickjs::qjs::JSMemoryUsage>::zeroed();
                let used = unsafe {
                    rquickjs::qjs::JS_ComputeMemoryUsage(rt, usage.as_mut_ptr());
                    usage.assume_init().malloc_size as usize
                };
                if used >= limit / 2 {
                    unsafe { rquickjs::qjs::JS_RunGC(rt) };
                }
            })
            .map_err(js)?,
        )
        .map_err(js)?;

        let blobs = state.blobs.clone();
        let owner = state.plugin.clone();
        g.set(
            "__blob_put",
            Function::new(
                ctx.clone(),
                move |url: String,
                      buf: ArrayBuffer<'_>,
                      off: f64,
                      len: f64,
                      _claimed_owner: Option<String>| {
                    let bytes = super::runtime::bytes_of(&buf, off, len);
                    blobs.put(url, owner.clone(), bytes);
                },
            )
            .map_err(js)?,
        )
        .map_err(js)?;
        let blobs = state.blobs.clone();
        g.set(
            "__blob_del",
            Function::new(ctx.clone(), move |url: String| {
                blobs.remove(&url);
            })
            .map_err(js)?,
        )
        .map_err(js)?;

        super::canvas::install(&ctx, Arc::new(|| {})).map_err(js)?;
        super::depth::install(&ctx).map_err(js)?;
        super::webcodecs::install(&ctx).map_err(js)?;
        super::wasm::install(
            &ctx,
            Rc::new(Cell::new(None)),
            spawn.wasm_watchdog,
            spawn.wasm_memory_limit,
        )
        .map_err(js)?;

        let natives = Object::new(ctx.clone()).map_err(js)?;
        let s = state.clone();
        natives
            .set(
                "post",
                Function::new(
                    ctx.clone(),
                    move |c: Ctx<'_>, meta: String, bufs: Vec<ArrayBuffer<'_>>| -> rquickjs::Result<()> {
                        if s.stopping() {
                            return Ok(());
                        }
                        let bufs = extract_buffers(bufs)
                            .map_err(|e| Exception::throw_message(&c, &e))?;
                        let payload = WorkerPayload { meta, bufs };
                        if payload.byte_len() > MAX_MESSAGE_BYTES {
                            return Err(Exception::throw_message(&c, "Worker message is too large"));
                        }
                        let _ = s.luna.send(Msg::Worker(FromWorker::Message {
                            handle: s.handle,
                            payload,
                        }));
                        Ok(())
                    },
                )
                .map_err(js)?,
            )
            .map_err(js)?;
        let s = state.clone();
        natives
            .set(
                "close",
                Function::new(ctx.clone(), move || {
                    s.stop.store(true, Ordering::Release);
                })
                .map_err(js)?,
            )
            .map_err(js)?;
        let s = state.clone();
        natives
            .set(
                "error",
                Function::new(ctx.clone(), move |message: String| {
                    s.error(message);
                })
                .map_err(js)?,
            )
            .map_err(js)?;
        g.set("__worker", natives).map_err(js)?;

        let eval = |src: &str, file: &str| -> Result<(), String> {
            let mut opts = EvalOptions::default();
            opts.strict = false;
            opts.filename = Some(format!("luna:{file}"));
            ctx.eval_with_options::<(), _>(src, opts)
                .catch(&ctx)
                .map_err(|e| format!("{file}: {}", failure(&ctx, e)))
        };
        let worker_cfg = json!({
            "name": spawn.name,
            "plugin": spawn.plugin,
            "url": spawn.url,
            "isModule": spawn.is_module,
        });
        eval(
            &format!(
                "globalThis.__lunaVersions = Object.freeze({}); globalThis.__lunaStatsOn = false; globalThis.__lunaWorker = {worker_cfg};",
                super::versions::js_object()
            ),
            "versions.js",
        )?;
        for (file, src) in super::runtime::shims_for_worker() {
            eval(src, file)?;
        }
        let mod_entry: Function = g
            .get("__luna_module")
            .map_err(|e| format!("__luna_module missing: {e}"))?;
        WORKER_MODULE_ENTRY.with(|slot| *slot.borrow_mut() = Some(Persistent::save(&ctx, mod_entry)));

        let mut entries = HashMap::new();
        for name in ENTRIES {
            let f: Function = g.get(*name).map_err(|e| format!("{name} missing: {e}"))?;
            entries.insert(*name, Persistent::save(&ctx, f));
        }
        eval(LOCKDOWN, "lockdown.js")?;
        Ok(Entries(entries))
    })
}

fn pump(rt: &Runtime, state: &WorkerState) -> bool {
    loop {
        if state.stopping() {
            return false;
        }
        match rt.execute_pending_job() {
            Ok(true) => {}
            Ok(false) => return true,
            Err(ex) => {
                if state.stopping() {
                    return false;
                }
                let msg = ex.0.with(|ctx| {
                    let v = ctx.catch();
                    v.as_object()
                        .and_then(|o| o.get::<_, String>("message").ok())
                        .unwrap_or_else(|| "Unhandled error in worker".into())
                });
                state.error(msg);
            }
        }
    }
}

fn call_tick(entries: &Entries, ctx: &Context, peek: bool) -> Result<f64, String> {
    ctx.with(|ctx| {
        let f = entries
            .0
            .get("__luna_tick")
            .cloned()
            .ok_or_else(|| "__luna_tick missing".to_string())?
            .restore(&ctx)
            .map_err(|e| e.to_string())?;
        let res = if peek {
            f.call::<_, rquickjs::Value>(("peek",)).catch(&ctx)
        } else {
            f.call::<_, rquickjs::Value>(()).catch(&ctx)
        };
        match res {
            Ok(v) => Ok(v.as_number().unwrap_or(-1.0)),
            Err(e) => Err(failure(&ctx, e)),
        }
    })
}

fn call_resolve(
    entries: &Entries,
    ctx: &Context,
    id: f64,
    ok: bool,
    json: String,
) -> Result<(), String> {
    ctx.with(|ctx| {
        let f = entries
            .0
            .get("__luna_resolve")
            .cloned()
            .ok_or_else(|| "__luna_resolve missing".to_string())?
            .restore(&ctx)
            .map_err(|e| e.to_string())?;
        f.call::<_, ()>((id, ok, json))
            .catch(&ctx)
            .map_err(|e| failure(&ctx, e))
    })
}

fn call_message(entries: &Entries, ctx: &Context, payload: WorkerPayload) -> Result<(), String> {
    ctx.with(|ctx| {
        let f = entries
            .0
            .get("__worker_message")
            .cloned()
            .ok_or_else(|| "__worker_message missing".to_string())?
            .restore(&ctx)
            .map_err(|e| e.to_string())?;
        let bufs = make_js_buffers(&ctx, payload.bufs).map_err(|e| e.to_string())?;
        f.call::<_, ()>((payload.meta, bufs))
            .catch(&ctx)
            .map_err(|e| failure(&ctx, e))
    })
}

fn drive(
    spawn: &Spawn,
    state: &Rc<WorkerState>,
    rx: &Receiver<ToWorker>,
    rt: &Runtime,
    ctx: &Context,
    entries: &Entries,
) -> Result<(), String> {
    let entry_src = String::from_utf8_lossy(&spawn.bytes).into_owned();
    let filename = format!(
        "plugin:{}@{}",
        urlencoding::encode(spawn.plugin.as_deref().unwrap_or("worker")),
        spawn.url
    );
    let started = ctx.with(|ctx| {
        let f = entries
            .0
            .get("__worker_start")
            .cloned()
            .ok_or_else(|| "__worker_start missing".to_string())?
            .restore(&ctx)
            .map_err(|e| e.to_string())?;
        f.call::<_, ()>((spawn.url.clone(), entry_src, filename, spawn.is_module))
            .catch(&ctx)
            .map_err(|e| failure(&ctx, e))
    });
    if let Err(err) = started {
        if state.stopping() {
            return Ok(());
        }
        return Err(err);
    }

    loop {
        if !pump(rt, state) {
            break;
        }
        let next = match call_tick(entries, ctx, false) {
            Ok(n) => n,
            Err(e) => {
                if state.stopping() {
                    break;
                }
                state.error(e);
                -1.0
            }
        };
        if !pump(rt, state) {
            break;
        }
        let next = if next >= 0.0 {
            next
        } else {
            call_tick(entries, ctx, true).unwrap_or(-1.0)
        };
        let wait = if next >= 0.0 {
            Duration::from_millis(next.min(60_000.0) as u64)
        } else {
            Duration::from_secs(60)
        };
        let first = match rx.recv_timeout(wait) {
            Ok(m) => Some(m),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => {
                state.stop.store(true, Ordering::Release);
                break;
            }
        };
        for msg in first
            .into_iter()
            .chain(std::iter::from_fn(|| rx.try_recv().ok()))
        {
            if state.stopping() {
                break;
            }
            let res = match msg {
                ToWorker::Message(payload) => call_message(entries, ctx, payload),
                ToWorker::OpDone { id, ok, json } => call_resolve(entries, ctx, id, ok, json),
                ToWorker::Terminate => {
                    state.stop.store(true, Ordering::Release);
                    break;
                }
            };
            if let Err(e) = res {
                if state.stopping() {
                    break;
                }
                state.error(e);
            }
            if !pump(rt, state) {
                break;
            }
        }
        if state.stopping() {
            break;
        }
    }
    Ok(())
}
