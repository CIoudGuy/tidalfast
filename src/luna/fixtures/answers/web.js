// The web's APIs, as a plugin's page has them. The answers in web.json are
// Microsoft Edge's. Pages of the test's own server are at BASE.
// Waits are longer the second time a case runs (run.js).
let pace = 1;
const wait = (ms = 30) => new Promise((r) => setTimeout(r, ms * pace));
const cases = {};
const enc = (s) => new TextEncoder().encode(s);
const dec = (b) => new TextDecoder().decode(b);
const hex = (b) => [...new Uint8Array(b)].map((x) => x.toString(16).padStart(2, "0")).join("");
const all = async (rs) => {
	const o = [];
	const r = rs.getReader();
	for (; ; ) {
		const { value, done } = await r.read();
		if (done) return o;
		o.push(value);
	}
};
const cat = (l) => {
	const n = l.reduce((a, b) => a + b.length, 0);
	const o = new Uint8Array(n);
	let i = 0;
	for (const c of l) {
		o.set(c, i);
		i += c.length;
	}
	return o;
};
const err = async (f) => {
	try {
		await f();
		return "no error";
	} catch (e) {
		return e?.name + (e?.code !== void 0 ? ":" + e.code : "");
	}
};
const el = (h) => {
	const d = document.createElement("div");
	d.innerHTML = h;
	return d;
};

// streams
cases.rs_basic = async () => {
	const s = new ReadableStream({ start(c) {
		c.enqueue("a");
		c.enqueue("b");
		c.close();
	} });
	return [s.locked, await all(s), s.locked];
};
cases.rs_pull_and_cancel = async () => {
	const log = [];
	let n = 0;
	const s = new ReadableStream({ pull(c) {
		log.push("pull" + ++n);
		c.enqueue(n);
	}, cancel(r2) {
		log.push("cancel " + r2);
	} }, { highWaterMark: 2 });
	await wait(5);
	const r = s.getReader();
	log.push((await r.read()).value);
	await wait(5);
	await r.cancel("why");
	log.push((await r.read()).done);
	return log;
};
cases.rs_closed_promise = async () => {
	let c;
	const s = new ReadableStream({ start(x) {
		c = x;
	} });
	const r = s.getReader();
	let done = false;
	r.closed.then(() => done = true);
	await wait(5);
	const a = done;
	c.close();
	await wait(5);
	return [a, done];
};
cases.rs_error = async () => {
	let c;
	const s = new ReadableStream({ start(x) {
		c = x;
	} });
	const r = s.getReader();
	const p = r.read();
	c.error(new RangeError("x"));
	return [await err(() => p), await err(() => r.closed), await err(() => r.read())];
};
cases.rs_async_iter = async () => {
	const log = [];
	const s = new ReadableStream({ start(c) {
		c.enqueue(1);
		c.enqueue(2);
		c.enqueue(3);
	}, cancel(r) {
		log.push("cancelled", r === void 0);
	} });
	for await (const v of s) {
		log.push(v);
		if (v === 2) break;
	}
	return log;
};
cases.rs_tee = async () => {
	const [a, b] = new ReadableStream({ start(c) {
		c.enqueue("x");
		c.enqueue("y");
		c.close();
	} }).tee();
	return [await all(a), await all(b)];
};
cases.rs_enqueue_after_close = async () => {
	let m;
	new ReadableStream({ start(c) {
		c.close();
		try {
			c.enqueue(1);
		} catch (e) {
			m = e.name;
		}
	} });
	return m;
};
cases.rs_desired_size = async () => {
	const o = [];
	new ReadableStream({ start(c) {
		o.push(c.desiredSize);
		c.enqueue("abc");
		o.push(c.desiredSize);
	} }, { highWaterMark: 5, size: (x) => x.length });
	return o;
};
cases.rs_reader_types = async () => {
	const s = new ReadableStream();
	const r = s.getReader();
	return [
		r instanceof ReadableStreamDefaultReader, Object.prototype.toString.call(s),
		Object.prototype.toString.call(r), await err(() => s.getReader()),
		await err(() => s.cancel()), (r.releaseLock(), s.locked)
	];
};
cases.rs_byob = async () => {
	const s = new ReadableStream({ type: "bytes", start(c2) {
		c2.enqueue(enc("hello world"));
		c2.close();
	} });
	const r = s.getReader({ mode: "byob" });
	const a = await r.read(new Uint8Array(5));
	const b = await r.read(new Uint8Array(20));
	const c = await r.read(new Uint8Array(4));
	return [dec(a.value), a.done, dec(b.value), b.done, c.done, c.value?.length ?? null];
};
cases.rs_byob_request = async () => {
	const s = new ReadableStream({ type: "bytes", pull(c) {
		const v = c.byobRequest?.view;
		if (!v) return;
		v[0] = 7;
		v[1] = 8;
		c.byobRequest.respond(2);
	} });
	const r = s.getReader({ mode: "byob" });
	const a = await r.read(new Uint8Array(4));
	return [[...a.value], a.done];
};
cases.pipe_through_transform = async () => {
	const t = new TransformStream({ start(c) {
		c.enqueue("s");
	}, transform(v, c) {
		c.enqueue(v + v);
	}, flush(c) {
		c.enqueue("end");
	} });
	return all(new ReadableStream({ start(c) {
		c.enqueue("a");
		c.enqueue("b");
		c.close();
	} }).pipeThrough(t));
};
cases.transform_identity = async () => {
	const t = new TransformStream();
	const w = t.writable.getWriter();
	w.write("q");
	w.close();
	return all(t.readable);
};
cases.transform_error = async () => {
	const t = new TransformStream({ transform() {
		throw new RangeError("bad");
	} });
	const w = t.writable.getWriter();
	w.write(1).catch(() => {});
	w.closed.catch(() => {});
	return err(() => t.readable.getReader().read());
};
cases.pipe_to = async () => {
	const log = [];
	await new ReadableStream({ start(c) {
		c.enqueue(1);
		c.enqueue(2);
		c.close();
	} }).pipeTo(new WritableStream({ start() {
		log.push("start");
	}, write(v) {
		log.push(v);
	}, close() {
		log.push("close");
	} }));
	return log;
};
cases.pipe_to_abort = async () => {
	const ac = new AbortController();
	const log = [];
	const p = new ReadableStream({ start(c) {
		c.enqueue(1);
	}, cancel(r) {
		log.push("cancel " + r.name);
	} }).pipeTo(new WritableStream({ write(v) {
		log.push(v);
	}, abort(r) {
		log.push("abort " + r.name);
	} }), { signal: ac.signal });
	await wait(10);
	ac.abort();
	const e = await err(() => p);
	return [e, log.sort()];
};
cases.ws_writer = async () => {
	const log = [];
	const s = new WritableStream({ async write(v) {
		await wait(5);
		log.push(v);
	}, close() {
		log.push("closed");
	} }, { highWaterMark: 1 });
	const w = s.getWriter();
	log.push(w.desiredSize);
	const p = w.write("a");
	log.push(w.desiredSize);
	await w.ready;
	w.write("b");
	await w.close();
	await w.closed;
	log.push(s.locked);
	return log;
};
cases.ws_abort = async () => {
	const log = [];
	const s = new WritableStream({ abort(r) {
		log.push("abort " + r);
	} });
	const w = s.getWriter();
	w.closed.catch(() => log.push("closed rejected"));
	await w.abort("z");
	await wait(5);
	log.push(await err(() => w.write(1)));
	return log;
};
cases.strategies = () => [
	new ByteLengthQueuingStrategy({ highWaterMark: 4 }).size(new Uint8Array(3)),
	new CountQueuingStrategy({ highWaterMark: 9 }).size("x"),
	new CountQueuingStrategy({ highWaterMark: 9 }).highWaterMark
];
cases.gzip_roundtrip = async () => {
	const z = cat(
		await all(
			new Blob(["hello ".repeat(50)]).stream().pipeThrough(new CompressionStream("gzip"))
		)
	);
	return [
		z[0], z[1], z.length < 100,
		await new Response(
			new Blob([z]).stream().pipeThrough(new DecompressionStream("gzip"))
		).text().then((s) => s.length)
	];
};
cases.deflate_raw = async () => {
	const z = cat(
		await all(
			new Blob(["abcabcabc"]).stream().pipeThrough(new CompressionStream("deflate-raw"))
		)
	);
	return new Response(
		new Blob([z]).stream().pipeThrough(new DecompressionStream("deflate-raw"))
	).text();
};
cases.deflate_bad_data = async () => err(
	() => all(new Blob(["not zlib"]).stream().pipeThrough(new DecompressionStream("deflate")))
);
cases.compression_bad_format = () => err(() => new CompressionStream("zip"));
cases.text_decoder_stream = async () => {
	const b = enc("é→😀");
	return (await all(new ReadableStream({ start(c) {
		for (const x of b) c.enqueue(new Uint8Array([x]));
		c.close();
	} }).pipeThrough(new TextDecoderStream()))).join("|");
};
cases.text_encoder_stream = async () => hex(cat(await all(new ReadableStream({ start(c) {
	c.enqueue("\uD83D");
	c.enqueue("\uDE00é");
	c.close();
} }).pipeThrough(new TextEncoderStream()))));
cases.response_of_stream = async () => {
	const mk = () => new ReadableStream({ start(c) {
		c.enqueue(enc('{"a"'));
		c.enqueue(enc(":1}"));
		c.close();
	} });
	return [
		await new Response(mk()).text(), await new Response(mk()).json(),
		(await new Response(mk()).arrayBuffer()).byteLength, (await new Response(mk()).blob()).size
	];
};
cases.request_stream_body = async () => new Request(
	BASE + "/echo", { method: "POST", body: new Blob(["bb"]) }
).text();
cases.blob_stream_chunks = async () => {
	const c = await all(new Blob(["abc", "def"]).stream());
	return [c.length, c[0] instanceof Uint8Array, dec(cat(c))];
};

// encoding
cases.td_stream = () => {
	const d = new TextDecoder();
	const b = enc("a€b");
	return [
		d.decode(b.subarray(0, 2), { stream: true }), d.decode(b.subarray(2, 3), { stream: true }),
		d.decode(b.subarray(3), { stream: true }), d.decode()
	];
};
cases.td_flush_incomplete = () => {
	const d = new TextDecoder();
	const a = d.decode(new Uint8Array([226, 130]), { stream: true });
	return [a, d.decode()];
};
cases.td_fatal = () => err(
	() => new TextDecoder("utf-8", { fatal: true }).decode(new Uint8Array([255]))
);
cases.td_bad_label = () => err(() => new TextDecoder("nope"));
cases.td_labels = () => [
	"utf8", "UTF-8", "latin1", "ascii", "utf-16", "utf-16le", "utf-16be", "windows-1252",
	"iso-8859-1", "shift_jis", "sjis", "euc-kr", "gbk", "gb2312", "big5", "euc-jp", "windows-1251",
	"koi8-r"
].map((l) => {
	try {
		return new TextDecoder(l).encoding;
	} catch (e) {
		return "!" + e.name;
	}
});
cases.td_utf16 = () => [
	new TextDecoder("utf-16le").decode(new Uint8Array([97, 0, 172, 32])),
	new TextDecoder("utf-16be").decode(new Uint8Array([0, 97, 32, 172])),
	new TextDecoder("utf-16le").decode(new Uint8Array([255, 254, 97, 0]))
];
cases.td_legacy = () => [
	new TextDecoder("windows-1252").decode(new Uint8Array([128, 153, 233])),
	new TextDecoder("latin1").decode(new Uint8Array([128, 233])),
	new TextDecoder("euc-kr").decode(new Uint8Array([199, 209, 177, 219])),
	new TextDecoder("shift_jis").decode(new Uint8Array([147, 250, 150, 123])),
	new TextDecoder("gbk").decode(new Uint8Array([214, 208, 206, 196])),
	new TextDecoder("big5").decode(new Uint8Array([164, 164, 164, 229]))
];
cases.td_bom = () => [
	new TextDecoder().decode(new Uint8Array([239, 187, 191, 97])).length,
	new TextDecoder("utf-8", { ignoreBOM: true }).decode(new Uint8Array([239, 187, 191, 97])).length
];
cases.te_into = () => {
	const b = new Uint8Array(4);
	const r = new TextEncoder().encodeInto("a€€", b);
	return [r.read, r.written, [...b]];
};
cases.te_lone_surrogate = () => hex(new TextEncoder().encode("a\uD800b"));
cases.atob_btoa = () => [btoa("aÿ"), atob(" YQ== ").length, atob("YWI").length, (() => {
	try {
		btoa("€");
	} catch (e) {
		return e.name;
	}
})(), (() => {
	try {
		atob("*");
	} catch (e) {
		return e.name;
	}
})()];

// fetch, body
cases.fetch_formdata = async () => {
	const f = new FormData();
	f.append("a", "1");
	f.append("f", new File(["xy"], "n.txt", { type: "text/plain" }));
	return (await fetch(BASE + "/echo", { method: "POST", body: f })).json();
};
cases.fetch_urlencoded = async () => (
	await fetch(BASE + "/echo", { method: "POST", body: new URLSearchParams({ a: "1 2", b: "é" }) })
).json();
cases.fetch_blob_type = async () => (await fetch(
	BASE + "/echo", { method: "POST", body: new Blob(["{}"], { type: "application/json" }) }
)).json();
cases.fetch_bytes = async () => (
	await fetch(BASE + "/echo", { method: "PUT", body: new Uint8Array([97, 98]) })
).json();
cases.fetch_buffer_and_headers = async () => (await fetch(
	new Request(
		BASE + "/echo", { method: "POST", headers: { "X-Test": "t" }, body: enc("zz").buffer }
	)
)).json();
cases.fetch_string = async () => (
	await fetch(BASE + "/echo", { method: "post", body: "s" })
).json();
cases.fetch_response_headers = async () => {
	const r = await fetch(BASE + "/echo");
	return [
		r.headers.get("X-Reply"), r.headers.get("x-two"), r.ok, r.status, r.statusText, r.type,
		r.redirected, r.url.endsWith("/echo"), r.bodyUsed
	];
};
cases.fetch_404 = async () => {
	const r = await fetch(BASE + "/status/404");
	return [r.ok, r.status, r.statusText, await r.text()];
};
cases.fetch_redirect_follow = async () => {
	const r = await fetch(BASE + "/redirect");
	return [r.redirected, r.url.endsWith("/json"), (await r.json()).a];
};
cases.fetch_redirect_manual = async () => {
	const r = await fetch(BASE + "/redirect", { redirect: "manual" });
	return [r.type, r.status, r.ok];
};
cases.fetch_redirect_error = () => err(() => fetch(BASE + "/redirect", { redirect: "error" }));
cases.fetch_gzip = async () => (await fetch(BASE + "/gzip")).text();
cases.fetch_abort = async () => {
	const ac = new AbortController();
	const p = fetch(BASE + "/slow?ms=700", { signal: ac.signal });
	setTimeout(() => ac.abort(), 20);
	return err(() => p);
};
cases.fetch_abort_reason = async () => {
	const ac = new AbortController();
	ac.abort("mine");
	try {
		await fetch(BASE + "/json", { signal: ac.signal });
	} catch (e) {
		return e;
	}
};
cases.fetch_timeout_signal = () => err(
	() => fetch(BASE + "/slow?ms=700", { signal: AbortSignal.timeout(30) })
);
cases.fetch_refused = () => err(() => fetch("http://127.0.0.1:9/"));
cases.fetch_body_reader = async () => {
	const r = await fetch(BASE + "/bytes");
	let n = 0;
	const rd = r.body.getReader();
	for (; ; ) {
		const { value, done } = await rd.read();
		if (done) break;
		n += value.length;
	}
	return [n, r.bodyUsed];
};
cases.fetch_twice_body = async () => {
	const r = await fetch(BASE + "/json");
	await r.text();
	return err(() => r.json());
};
cases.fetch_clone = async () => {
	const r = await fetch(BASE + "/json");
	const c = r.clone();
	return [await r.text(), (await c.json()).b];
};
cases.fetch_json_error = async () => err(async () => (await fetch(BASE + "/status/200")).json());
cases.fetch_data_url = async () => {
	const r = await fetch("data:text/plain;base64,aGk=");
	return [r.status, r.headers.get("content-type"), await r.text()];
};
cases.fetch_blob_url = async () => {
	const u = URL.createObjectURL(new Blob(["blobby"], { type: "text/x" }));
	const r = await fetch(u);
	const t = [r.status, r.headers.get("content-type"), await r.text()];
	URL.revokeObjectURL(u);
	return [...t, await err(() => fetch(u))];
};
cases.fetch_head = async () => {
	const r = await fetch(BASE + "/json", { method: "HEAD" });
	return [r.status, await r.text()];
};
cases.fetch_get_with_body = () => err(() => fetch(BASE + "/echo", { method: "GET", body: "x" }));
cases.response_formdata = async () => {
	const f = await new Response(new URLSearchParams("a=1&b=2")).formData();
	const g = new FormData();
	g.append("k", "v");
	g.append("f", new File(["abc"], "a.bin", { type: "x/y" }));
	const m = await new Response(g).formData();
	return [
		[...f.entries()], m.get("k"), m.get("f").name, m.get("f").size, m.get("f").type,
		new Response(new URLSearchParams("a=1")).headers.get("content-type"),
		new Response(g).headers.get("content-type").replace(/boundary=.*/, "boundary=B")
	];
};
cases.response_statics = async () => {
	const r = Response.json({ a: 1 }, { status: 201 });
	return [
		r.status, r.headers.get("content-type"), await r.text(), Response.error().type,
		Response.redirect("/x", 301).status
	];
};
cases.response_blob_type = async () => {
	const b = await new Response(new Blob(["x"], { type: "image/png" })).blob();
	return [
		b.type, new Response("s").headers.get("content-type"),
		new Response(new Blob(["x"], { type: "image/png" })).headers.get("content-type")
	];
};
cases.headers_api = () => {
	const h = new Headers([["B", "2"], ["a", "1"], ["b", "3"]]);
	h.append("set-cookie", "x");
	return [[...h], h.get("b"), h.has("A"), h.get("zz"), [...h.keys()], (() => {
		try {
			new Headers({ "bad name": "1" });
		} catch (e) {
			return e.name;
		}
	})()];
};
cases.request_api = () => {
	const r = new Request(
		"/p?q#h", { method: "post", body: "x", headers: { a: "b" }, credentials: "include" }
	);
	const c = new Request(r, { method: "PUT" });
	return [
		r.method, r.url.replace(/^https?:\/\/[^/]+/, ""), r.headers.get("content-type"),
		r.credentials, r.mode, r.redirect, c.method, c.headers.get("a"), r.bodyUsed
	];
};
cases.formdata_api = () => {
	const f = new FormData();
	f.append("a", 1);
	f.append("a", "2");
	f.set("b", new Blob(["x"]));
	f.delete("zz");
	return [
		f.getAll("a"), f.get("b").name, f.has("a"), [...f.keys()], f.get("none"),
		(f.set("a", "9"), [...f.entries()].map((e) => e[0] + typeof e[1])),
		Object.prototype.toString.call(f)
	];
};
cases.formdata_of_form = () => {
	const d = el(
		"<form><input name=a value=1><input type=checkbox name=c checked><input type=checkbox name=d><select name=s><option value=x>X<option selected>Y</select><textarea name=t>tt</textarea><input name=n disabled value=z><button name=b value=v>B</button></form>"
	);
	return [...new FormData(d.firstChild)];
};
cases.file_api = () => {
	const f = new File(["abc"], "n.txt", { type: "Text/Plain", lastModified: 123 });
	return [
		f.name, f.size, f.type, f.lastModified, f instanceof Blob,
		Object.prototype.toString.call(f), f.slice(1).size, f.slice(-2, -1, "a/b").type
	];
};
cases.blob_api = async () => {
	const b = new Blob(["a", new Uint8Array([98]), new Blob(["c"])], { type: "X/Y" });
	return [
		b.size, b.type, await b.text(), await b.slice(1, 2).text(), hex(await b.arrayBuffer()),
		Object.prototype.toString.call(b)
	];
};
cases.filereader = async () => {
	const go = (m, b, ...a) => new Promise((r) => {
		const f = new FileReader();
		const ev = [];
		for (
			const t of ["loadstart", "progress", "load", "loadend"]
		) f.addEventListener(t, () => ev.push(t));
		f.onloadend = () => setTimeout(
			() => r([f.result instanceof ArrayBuffer ? hex(f.result) : f.result, ev, f.readyState]),
			0
		);
		f[m](b, ...a);
	});
	return [
		await go("readAsText", new Blob(["é"])),
		await go("readAsDataURL", new Blob(["a"], { type: "text/plain" })),
		await go("readAsArrayBuffer", new Blob(["ab"])),
		(await go("readAsBinaryString", new Blob([new Uint8Array([255])])))[0].length
	];
};

// XHR, EventSource
cases.xhr_get = async () => new Promise((r) => {
	const log = [];
	const x = new XMLHttpRequest();
	x.onreadystatechange = () => log.push("rs" + x.readyState);
	for (const t of ["loadstart", "load", "loadend"]) x.addEventListener(
		t, (e) => log.push(t + (t === "load" ? e.loaded : ""))
	);
	x.addEventListener(
		"loadend",
		() => r([
			log, x.status, x.statusText, x.responseText.slice(0, 5), x.response === x.responseText,
			x.getResponseHeader("Content-Type"),
			/x-reply: yes\r\n/.test(
				x.getAllResponseHeaders()
			) || x.getAllResponseHeaders().includes("content-type"),
			x.responseURL.endsWith("/json")
		])
	);
	x.open("GET", BASE + "/json");
	x.send();
});
cases.xhr_json = async () => new Promise((r) => {
	const x = new XMLHttpRequest();
	x.open("GET", BASE + "/json");
	x.responseType = "json";
	x.onload = () => r([x.response, (() => {
		try {
			return x.responseText;
		} catch (e) {
			return e.name;
		}
	})()]);
	x.send();
});
cases.xhr_binary = async () => new Promise((r) => {
	const x = new XMLHttpRequest();
	x.open("GET", BASE + "/bytes", true);
	x.responseType = "arraybuffer";
	x.onload = function() {
		r([this === x, x.response.byteLength, new Uint8Array(x.response)[200], this.status]);
	};
	x.send(null);
});
cases.xhr_blob = async () => new Promise((r) => {
	const x = new XMLHttpRequest();
	x.open("GET", BASE + "/png");
	x.responseType = "blob";
	x.onload = () => r([x.response.type, x.response.size]);
	x.send();
});
cases.xhr_post = async () => new Promise((r) => {
	const x = new XMLHttpRequest();
	x.open("POST", BASE + "/echo");
	x.setRequestHeader("X-Test", "h");
	x.setRequestHeader("Content-Type", "application/json");
	x.onload = () => r(JSON.parse(x.responseText));
	x.send('{"a":1}');
});
cases.xhr_formdata = async () => new Promise((r) => {
	const x = new XMLHttpRequest();
	x.open("POST", BASE + "/echo");
	const f = new FormData();
	f.append("k", "v");
	const up = [];
	x.upload.onprogress = (e) => up.push(e.loaded > 0);
	x.upload.onload = () => up.push("load");
	x.onload = () => r([JSON.parse(x.responseText), up.includes("load")]);
	x.send(f);
});
cases.xhr_error = async () => new Promise((r) => {
	const log = [];
	const x = new XMLHttpRequest();
	x.open("GET", "http://127.0.0.1:9/");
	x.onerror = (e) => log.push("error " + e.type);
	x.onload = () => log.push("load");
	x.onloadend = () => r([log, x.status, x.readyState]);
	x.send();
});
cases.xhr_404 = async () => new Promise((r) => {
	const x = new XMLHttpRequest();
	x.open("GET", BASE + "/status/404");
	x.onload = () => r([x.status, x.responseText]);
	x.onerror = () => r("error");
	x.send();
});
cases.xhr_abort = async () => new Promise((r) => {
	const log = [];
	const x = new XMLHttpRequest();
	x.open("GET", BASE + "/slow?ms=600");
	for (const t of ["abort", "error", "load", "loadend"]) x.addEventListener(t, () => log.push(t));
	x.send();
	setTimeout(() => {
		x.abort();
		setTimeout(() => r([log, x.readyState, x.status]), 20);
	}, 30);
});
cases.xhr_timeout = async () => new Promise((r) => {
	const x = new XMLHttpRequest();
	x.open("GET", BASE + "/slow?ms=600");
	x.timeout = 40;
	x.ontimeout = (e) => r([e.type, x.readyState]);
	x.onload = () => r("load");
	x.send();
});
cases.xhr_state_errors = () => {
	const x = new XMLHttpRequest();
	const t = (f) => {
		try {
			f();
			return "ok";
		} catch (e) {
			return e.name;
		}
	};
	return [
		t(() => x.send()), t(() => x.setRequestHeader("a", "b")), x.readyState, XMLHttpRequest.DONE,
		x.UNSENT, x instanceof EventTarget, x.upload instanceof EventTarget, x.withCredentials,
		x.responseType, x.getResponseHeader("a")
	];
};
cases.xhr_override_mime = async () => new Promise((r) => {
	const x = new XMLHttpRequest();
	x.open("GET", BASE + "/bytes");
	x.overrideMimeType("text/plain; charset=x-user-defined");
	x.onload = () => r([x.responseText.length, x.responseText.charCodeAt(200) & 255]);
	x.send();
});
cases.event_source = async () => new Promise((r) => {
	const log = [];
	const s = new EventSource(BASE + "/sse");
	log.push(s.readyState);
	s.onopen = () => log.push("open" + s.readyState);
	s.onmessage = (e) => {
		log.push(e.data);
		if (e.data === "three") {
			s.close();
			r([log, s.readyState, e.lastEventId]);
		}
	};
	s.addEventListener("named", (e) => log.push("named:" + e.data + ":" + e.lastEventId));
});
cases.event_source_404 = async () => new Promise((r) => {
	const s = new EventSource(BASE + "/status/404");
	s.onerror = () => r(["error", s.readyState]);
});

// URL
cases.url_parse = () => [
	"https://U:p@Ex.com:443/a/../b%20c?x=1 2#f g", "//h/p", "?q", "../z", "HTTP://EXAMPLE.com:80",
	"https://münchen.de/ü?ü", "file:///C:/a b", "mailto:a@b", "https://a.b/%zz",
	"https://[::1]:80/", "https://1.2.3/"
].map((u) => {
	try {
		const x = new URL(u, "https://desktop.tidal.com/a/b?c");
		return [x.href, x.origin, x.host, x.pathname, x.search, x.hash, x.username];
	} catch (e) {
		return e.name;
	}
});
cases.url_setters = () => {
	const u = new URL("https://a.com/x?y#z");
	u.port = "8080";
	u.pathname = "p q";
	u.search = "a=b c";
	u.hash = "";
	u.protocol = "http";
	u.searchParams.append("k", "v&w");
	u.hostname = "b.org";
	return [u.href, u.port, String(u), JSON.stringify(u)];
};
cases.url_statics = () => [
	URL.canParse("nope"), URL.canParse("/a", "https://b"), URL.parse?.("nope") ?? null,
	URL.parse?.("https://a/b")?.pathname ?? null
];
cases.url_params = () => {
	const p = new URLSearchParams("?a=1&a=2&b=%20x+y&c");
	p.sort();
	p.append("é", "1&2");
	return [
		p.toString(), p.getAll("a"), p.get("b"), p.has("c"), p.has("a", "9"), p.size,
		[...new URLSearchParams([["q", "1"]])], new URLSearchParams({ z: 1 }).toString()
	];
};

// events
cases.event_target = () => {
	const log = [];
	const t = new EventTarget();
	const h = { handleEvent(e) {
		log.push("obj " + (this === h) + e.type);
	} };
	t.addEventListener("x", h);
	t.addEventListener("x", h);
	t.addEventListener("x", () => log.push("once"), { once: true });
	const ac = new AbortController();
	t.addEventListener("x", () => log.push("sig"), { signal: ac.signal });
	t.dispatchEvent(new Event("x"));
	ac.abort();
	const r = t.dispatchEvent(new CustomEvent("x", { detail: 1, cancelable: true }));
	t.addEventListener("y", (e) => e.preventDefault());
	return [
		log, r, t.dispatchEvent(new Event("y", { cancelable: true })),
		t.dispatchEvent(new Event("y"))
	];
};
cases.event_flow = () => {
	const log = [];
	const d = el("<p><b></b></p>");
	document.body.append(d);
	const p = d.firstChild, b = p.firstChild;
	d.addEventListener("click", (e) => log.push("d cap " + e.eventPhase), true);
	p.addEventListener(
		"click", (e) => log.push("p " + e.eventPhase + (e.currentTarget === p) + (e.target === b))
	);
	b.addEventListener("click", () => log.push("b"));
	b.addEventListener("click", () => log.push("b cap"), true);
	b.click();
	log.push(new Event("a").bubbles, new Event("a", { bubbles: true }).composed);
	let path;
	p.addEventListener("z", (e) => path = e.composedPath().length);
	b.dispatchEvent(new Event("z", { bubbles: true }));
	d.remove();
	return [log, path >= 5];
};
cases.event_stop = () => {
	const log = [];
	const d = el("<b></b>");
	const b = d.firstChild;
	b.addEventListener("q", (e) => {
		log.push(1);
		e.stopImmediatePropagation();
	});
	b.addEventListener("q", () => log.push(2));
	d.addEventListener("q", () => log.push(3));
	b.dispatchEvent(new Event("q", { bubbles: true }));
	return log;
};
cases.event_props = () => {
	const k = new KeyboardEvent(
		"keydown", { key: "a", code: "KeyA", ctrlKey: true, bubbles: true }
	);
	const m = new MouseEvent("click", { clientX: 3, clientY: 4, button: 1, buttons: 2 });
	const w = new WheelEvent("wheel", { deltaY: 5 });
	const p = new PointerEvent("pointerdown", { pointerId: 2, pointerType: "mouse" });
	const c = new CustomEvent("c", { detail: { a: 1 } });
	const me = new MessageEvent("message", { data: 1, origin: "o" });
	const er = new ErrorEvent("error", { message: "m", error: 5 });
	return [
		k.key, k.code, k.ctrlKey, k.getModifierState("Control"), m.clientX, m.pageX, m.button,
		m.buttons, w.deltaY, w.deltaMode, p.pointerId, p.pointerType, c.detail, me.data, me.origin,
		er.message, er.error, typeof k.timeStamp, k.isTrusted, Object.prototype.toString.call(m),
		m instanceof UIEvent
	];
};
cases.abort_api = async () => {
	const a = new AbortController();
	const log = [];
	a.signal.onabort = (e) => log.push("on " + e.type);
	a.abort();
	a.abort("again");
	const any = AbortSignal.any([a.signal, new AbortController().signal]);
	return [
		log, a.signal.aborted, a.signal.reason.name, any.aborted, AbortSignal.abort("r").reason,
		await err(() => a.signal.throwIfAborted())
	];
};

// crypto
cases.crypto_digest = async () => Promise.all(["SHA-1", "SHA-256", "SHA-384", "SHA-512"].map(
	async (a) => hex(await crypto.subtle.digest(a, enc("abc"))).slice(0, 16)
));
cases.crypto_hmac = async () => {
	const k = await crypto.subtle.importKey(
		"raw", enc("key"), { name: "HMAC", hash: "SHA-256" }, false, ["sign", "verify"]
	);
	const s = await crypto.subtle.sign("HMAC", k, enc("m"));
	return [
		hex(s).slice(0, 16), await crypto.subtle.verify("HMAC", k, s, enc("m")), k.type,
		k.extractable, k.algorithm, k.usages
	];
};
cases.crypto_misc = () => {
	const u = crypto.randomUUID();
	const a = crypto.getRandomValues(new Uint32Array(4));
	return [/^[0-9a-f]{8}-[0-9a-f]{4}-4/.test(u), a.length, a instanceof Uint32Array, (() => {
		try {
			crypto.getRandomValues(new Float32Array(2));
		} catch (e) {
			return e.name;
		}
	})(), (() => {
		try {
			crypto.getRandomValues(new Uint8Array(7e4));
		} catch (e) {
			return e.name;
		}
	})()];
};
