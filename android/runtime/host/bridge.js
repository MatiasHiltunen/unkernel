// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 The Unkernel contributors

import { NetStack, ip4 } from "./net.ts";
import { VsockHost } from "./vsock.ts";
import { guestRun, MountTable } from "./mounts.ts";
import { ERRNO, FsError } from "./fs.ts";

const log = (text) => __log(text);
let sequence = 0;
const sockets = new Map();
const lookups = new Map();

function backendSocket(kind, host, port, callbacks) {
	const id = ++sequence;
	const socket = {
		kind, callbacks, buffered: 0,
		write(data) {
			if (!sockets.has(id)) return;
			if (__socketAction(id, "write", data)) this.buffered += data.length;
			else {
				this.destroy();
				callbacks.onClose(Object.assign(new Error("socket output queue is full"), { code: "ENOBUFS" }));
			}
		},
		send(data) { if (sockets.has(id)) __socketAction(id, "write", data); },
		end() { __socketAction(id, "end"); },
		pause() { __socketAction(id, "pause"); },
		resume() { __socketAction(id, "resume"); },
		destroy() {
			sockets.delete(id);
			__socketAction(id, "destroy");
		},
		close() { this.destroy(); },
	};
	sockets.set(id, socket);
	if (!__socketOpen(id, kind, host, port)) {
		queueMicrotask(() => socketEvent(id, "close", undefined, "ENOBUFS"));
	}
	return socket;
}

function socketEvent(id, event, data, code) {
	const socket = sockets.get(id);
	if (!socket) return;
	const cb = socket.callbacks;
	switch (event) {
		case "connect": cb.onConnect(); break;
		case "data": socket.kind === "tcp" ? cb.onData(data) : cb.onMessage(data); break;
		case "end": cb.onEnd(); break;
		case "drain":
			socket.buffered = Math.max(0, socket.buffered - data);
			cb.onDrain();
			break;
		case "close":
			socket.destroy();
			cb.onClose(code ? Object.assign(new Error(code), { code }) : null);
			break;
	}
}

const network = new NetStack({
	backend: {
		connect: ({ host, port }, callbacks) => backendSocket("tcp", host, port, callbacks),
		udp: ({ host, port }, callbacks) => backendSocket("udp", host, port, callbacks),
		lookup(name) {
			return new Promise((resolve, reject) => {
				const id = ++sequence;
				if (!__lookup(id, name)) {
					reject(new Error("too many DNS queries"));
					return;
				}
				lookups.set(id, { resolve, reject });
			});
		},
	},
	hostLoopback: __hostLoopback,
	mtu: 1500,
});
// Android emulators and some Wi-Fi networks use 10.0.2.0/24 on the
// host side. Use a separate subnet so that guest traffic can reach them.
network.net = ip4("10.0.42.0");
network.gw = ip4("10.0.42.2");
network.dns = ip4("10.0.42.3");
network.guest = ip4("10.0.42.15");
network.output = frame => __receive("net", frame);

function lookupEvent(id, data, code) {
	const result = lookups.get(id);
	if (!result) return;
	lookups.delete(id);
	if (code) result.reject(Object.assign(new Error(code), { code }));
	else result.resolve(data);
}

function fs(op, args, data) {
	try {
		const request = JSON.stringify(args);
		return data === undefined ? __file(op, request) : __file(op, request, data);
	} catch (error) {
		const code = error.message;
		if (ERRNO[code]) throw new FsError(code);
		throw error;
	}
}

function attrs(result) {
	const entry = JSON.parse(result);
	if (entry.ino !== undefined) entry.ino = BigInt(entry.ino);
	return entry;
}

function fileHandle(id) {
	return {
		read: (offset, length) => fs("read", [id, offset, length]),
		write: (offset, bytes) => fs("write", [id, offset], bytes),
		getattr: () => attrs(fs("fstat", [id])),
		setattr: (attr) => fs("fattr", [id, attr]),
		fsync: () => fs("sync", [id]),
		close: () => fs("close", [id]),
	};
}

const share = {
	getattr: path => attrs(fs("stat", [path])),
	readdir: path => JSON.parse(fs("list", [path])).map(entry => ({ ...entry, ino: BigInt(entry.ino) })),
	open: (path, flags) => fileHandle(fs("open", [path, flags])),
	create: (path, mode) => fileHandle(fs("create", [path, mode])),
	mkdir: (path, mode) => fs("mkdir", [path, mode]),
	remove: (path, dir) => fs("remove", [path, dir]),
	rename: (from, to) => fs("rename", [from, to]),
	setattr: (path, attr) => fs("attr", [path, attr]),
	statfs: () => JSON.parse(fs("statfs", [])),
};

const vsock = new VsockHost({ send: packet => __receive("vsock", packet), log });
const mounts = new MountTable(vsock, log);
let ready = false;
let pendingPowerOff = false;

function powerOff() {
	if (!ready) {
		pendingPowerOff = true;
		return;
	}
	guestRun(vsock, "/usr/local/sbin/poweroff", [], Infinity).then(result => {
		if (result.exitCode !== 0) log("Run poweroff in Terminal to finish switching distributions.");
	}, () => log("Run poweroff in Terminal to finish switching distributions."));
}

globalThis.__devices = {
	powerOff,
	net: frame => network.send(frame),
	vsock: packet => vsock.receive(packet),
	vsockReady(cid, max) {
		vsock.deviceReady(cid, max);
		if (!ready) {
			ready = true;
			if (pendingPowerOff) {
				pendingPowerOff = false;
				powerOff();
				return;
			}
			// The driver is available well before userspace on a cold device.
			// Keep one mount pending until kwtty can complete it or this VM exits.
			mounts.mount("/mnt/android", share, { timeout: Infinity }).then(
				() => log("Shared files mounted at /mnt/android"),
				error => log(String(error)),
			);
		}
	},
	socketEvent,
	lookupEvent,
};
