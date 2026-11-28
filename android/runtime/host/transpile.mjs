// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 The Unkernel contributors

import { readFileSync, writeFileSync } from "node:fs";
import { stripTypeScriptTypes } from "node:module";
import { join } from "node:path";

const [root, output, ...modules] = process.argv.slice(2);
for (const name of modules) {
	const file = name + ".ts";
	const source = readFileSync(join(root, "js", "core", file), "utf8");
	writeFileSync(join(output, file), stripTypeScriptTypes(source, { mode: "strip" }));
}
