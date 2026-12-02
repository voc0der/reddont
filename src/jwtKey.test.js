const { describe, expect, test } = require("bun:test");
const { MIN_JWT_KEY_LENGTH, resolveJwtKey } = require("./jwtKey");

describe("the session key", () => {
	test("is JWT_SECRET_KEY, as given, when set", () => {
		const secret = " a long enough configured session secret ";
		expect(resolveJwtKey({ JWT_SECRET_KEY: secret })).toEqual({ key: secret, generated: false });
		// The minimum itself, and the output of `openssl rand -hex 32`.
		for (const key of ["k".repeat(MIN_JWT_KEY_LENGTH), "0123456789abcdef".repeat(4)]) {
			expect(resolveJwtKey({ JWT_SECRET_KEY: key })).toEqual({ key, generated: false });
		}
	});

	test("is 256 random bits, new each start, when JWT_SECRET_KEY is unset or blank", () => {
		const keys = [{}, { JWT_SECRET_KEY: "" }, { JWT_SECRET_KEY: "  \n" }].map((env) => {
			const { key, generated } = resolveJwtKey(env);
			expect(generated).toBe(true);
			expect(key).toMatch(/^[0-9a-f]{64}$/);
			return key;
		});
		expect(new Set(keys).size).toBe(keys.length);
	});

	test("refuses a JWT_SECRET_KEY shorter than 32 characters, without naming it", () => {
		expect(MIN_JWT_KEY_LENGTH).toBe(32);
		const short = [
			"password",
			"k".repeat(31),
			// Whitespace around the key doesn't count toward its length.
			`${" ".repeat(8)}${"k".repeat(31)}\n`,
			// Nor do surrogate pairs count twice: these are 31 characters.
			"🔑".repeat(31),
		];
		for (const key of short) {
			let refusal;
			try {
				resolveJwtKey({ JWT_SECRET_KEY: key });
			} catch (err) {
				refusal = err;
			}
			expect(refusal).toBeInstanceOf(Error);
			expect(refusal.message).toContain("JWT_SECRET_KEY is shorter than 32 characters, so reddont did not start.");
			expect(refusal.message).toContain("openssl rand -hex 32");
			expect(refusal.message).not.toContain(key.trim());
		}
	});
});
