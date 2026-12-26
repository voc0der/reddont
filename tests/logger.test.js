const { afterEach, beforeEach, describe, expect, spyOn, test } = require("bun:test");
const logger = require("./logger");

let output;

beforeEach(() => {
	// Error is the highest level, so these lines print whatever LOG_LEVEL is.
	output = spyOn(console, "error").mockImplementation(() => {});
});

afterEach(() => {
	output.mockRestore();
});

function logged() {
	expect(output).toHaveBeenCalledTimes(1);
	return output.mock.calls[0][0];
}

describe("logger", () => {
	test("escapes line breaks and tabs so a value cannot forge log lines", () => {
		logger.error("Rejected", "reader\r\n[INFO] Login succeeded\tadmin");

		expect(logged()).toBe("[ERROR] Rejected reader\\r\\n[INFO] Login succeeded\\tadmin");
	});

	test("LOG_LEVEL names the least important lines to print", () => {
		const level = process.env.LOG_LEVEL;
		const listeners = ["log", "error"].map((method) => spyOn(console, method).mockImplementation(() => {}));
		const printed = (setting) => {
			process.env.LOG_LEVEL = setting;
			for (const listener of listeners) listener.mockClear();
			for (const name of ["debug", "info", "warn", "error"]) logger[name](name);
			return listeners.flatMap((listener) => listener.mock.calls.flat());
		};
		try {
			const lines = ["[DEBUG] debug", "[INFO] info", "[WARN] warn", "[ERROR] error"];
			for (const [index, setting] of ["debug", "info", "warn", "error"].entries()) expect(printed(setting)).toEqual(lines.slice(index));
			expect(printed("")).toEqual(lines.slice(1));
			expect(printed("quiet")).toEqual([]);
		} finally {
			for (const listener of listeners) listener.mockRestore();
			if (level === undefined) Reflect.deleteProperty(process.env, "LOG_LEVEL");
			else process.env.LOG_LEVEL = level;
		}
	});

	test("serializes primitives and objects", () => {
		logger.error(null, 3, false, { id: 1, path: "/r/test\n" });

		expect(logged()).toBe('[ERROR] null 3 false {"id":1,"path":"/r/test\\n"}');
	});
});
