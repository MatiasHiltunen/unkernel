// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 The Unkernel contributors

// The SDK device modules run in QuickJS. The VM and its filesystem and
// socket operations stay in Rust. This supplies the small host API those
// protocol modules expect alongside the Streams polyfill.
globalThis.self = globalThis;
globalThis.performance = { now: __clock };
globalThis.queueMicrotask = callback => {
	Promise.resolve().then(callback).catch(error => __log(String(error)));
};
globalThis.TextEncoder = class {
	encode(input = "") { return __encode(String(input)); }
	encodeInto(input, output) {
		// The Streams polyfill does not use encodeInto. Keep only complete
		// Unicode code points when the output buffer is too small.
		let written = 0, read = 0;
		for (const character of String(input)) {
			const encoded = __encode(character);
			if (written + encoded.length > output.length) break;
			output.set(encoded, written);
			written += encoded.length;
			read += character.length;
		}
		return { read, written };
	}
};
globalThis.TextDecoder = class {
	constructor(_encoding, options = {}) { this.fatal = !!options.fatal; }
	decode(input = new Uint8Array()) {
		const bytes = ArrayBuffer.isView(input)
			? new Uint8Array(input.buffer, input.byteOffset, input.byteLength)
			: new Uint8Array(input);
		return __decode(bytes, this.fatal);
	}
};
globalThis.crypto = {
	getRandomValues(target) {
		new Uint8Array(target.buffer, target.byteOffset, target.byteLength).set(__random(target.byteLength));
		return target;
	},
};

globalThis.AbortController = class {
	constructor() {
		const listeners = new Set();
		this.signal = {
			aborted: false,
			addEventListener(type, callback) { if (type === "abort") listeners.add(callback); },
			removeEventListener(type, callback) { if (type === "abort") listeners.delete(callback); },
		};
		this.abort = () => {
			if (this.signal.aborted) return;
			this.signal.aborted = true;
			for (const callback of listeners) callback();
			listeners.clear();
		};
	}
};

const timers = new Map();
let sequence = 0;
function timer(callback, delay, repeat, args) {
	const id = ++sequence;
	const ms = Math.max(repeat ? 1 : 0, Number(delay) || 0);
	timers.set(id, { callback, args, due: __clock() + ms, interval: repeat ? ms : 0 });
	return id;
}

globalThis.setTimeout = (callback, delay, ...args) => timer(callback, delay, false, args);
globalThis.setInterval = (callback, delay, ...args) => timer(callback, delay, true, args);
globalThis.clearTimeout = globalThis.clearInterval = id => { timers.delete(id); };
globalThis.__timers = () => {
	const now = __clock();
	for (const [id, t] of [...timers]) {
		if (t.due > now || !timers.has(id)) continue;
		if (t.interval) t.due = now + t.interval;
		else timers.delete(id);
		try { t.callback(...t.args); }
		catch (error) { __log(String(error)); }
	}
	let wait = 60_000;
	for (const t of timers.values()) wait = Math.min(wait, t.due - __clock());
	return Math.max(0, Math.ceil(wait));
};
