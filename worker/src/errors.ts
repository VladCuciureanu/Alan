const STATUS = {
	bad_request: 400,
	bad_signature: 401,
	clock: 401,
	replay: 401,
	not_allowed: 403,
	not_found: 404,
	conflict: 409,
	used: 410,
	expired: 410,
	limit: 429,
} as const;

const TEXT: Record<Code, string> = {
	bad_request: "The request is not valid.",
	bad_signature: "The signature is not valid.",
	clock: "The clock of this device is wrong.",
	replay: "This request was already sent.",
	not_allowed: "This device may not do that.",
	not_found: "Not found.",
	conflict: "There is a newer version.",
	used: "This invite was already used.",
	expired: "This has expired.",
	limit: "Too much at once. Try again later.",
};

export type Code = keyof typeof STATUS;

export interface Reply {
	status: number;
	body: string | null;
}

export class ApiError extends Error {
	constructor(
		readonly code: Code,
		/** For `conflict`: the envelope that is stored now. */
		readonly current?: unknown,
		readonly status: number = STATUS[code],
	) {
		super(code);
	}

	reply(): Reply {
		const body = { error: this.code, message: TEXT[this.code], current: this.current };
		return { status: this.status, body: JSON.stringify(body) };
	}
}

/** Reasons as crates/core names them, and what the outside hears. Those not listed are a `bad_request`. */
const REASONS: Record<string, Code> = {
	bad_signature: "bad_signature",
	wrong_signer: "not_allowed",
	not_allowed: "not_allowed",
	protected: "not_allowed",
	banned: "not_allowed",
	removed: "not_allowed",
	older: "conflict",
	conflict: "conflict",
	waits_for_rules: "conflict",
	older_rules: "conflict",
	closed: "used",
	used: "used",
	expired: "expired",
	full: "limit",
};

export const codeFor = (reason: string): Code => REASONS[reason] ?? "bad_request";

/** A document that crates/core would refuse as well, for the same reason. */
export class Refused extends ApiError {
	constructor(readonly reason: string) {
		super(codeFor(reason));
	}
}

export function toResponse(reply: Reply): Response {
	const headers = new Headers({ "Cache-Control": "no-store", "X-Content-Type-Options": "nosniff" });
	if (reply.body !== null) headers.set("Content-Type", "application/json");
	return new Response(reply.body, { status: reply.status, headers });
}
