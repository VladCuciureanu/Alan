const STATUS = {
	bad_request: 400,
	bad_signature: 401,
	clock: 401,
	replay: 401,
	not_allowed: 403,
	pass_needed: 403,
	not_found: 404,
	conflict: 409,
	used: 410,
	expired: 410,
	limit: 429,
	newer_format: 426,
	older_format: 426,
} as const;

const TEXT: Record<Code, string> = {
	bad_request: "The request is not valid.",
	bad_signature: "The signature is not valid.",
	clock: "The clock of this device is wrong.",
	replay: "This request was already sent.",
	not_allowed: "This device may not do that.",
	pass_needed: "This front desk lets new devices in with a pass only.",
	not_found: "Not found.",
	conflict: "There is a newer version.",
	used: "This invite was already used.",
	expired: "This has expired.",
	limit: "Too much at once. Try again later.",
	newer_format: "This front desk has to be updated.",
	older_format: "Please update Alan.",
};

export type Code = keyof typeof STATUS;

interface Detail {
	/** For `conflict`: the envelope that is stored now. */
	current?: unknown;
	/** For a refused member list: the entries that are the reason. */
	ids?: string[];
}

export class ApiError extends Error {
	constructor(
		readonly code: Code,
		readonly detail: Detail = {},
	) {
		super(code);
	}

	/** The answer in words, on a connection or before there is one. */
	body = () => ({ error: this.code, message: TEXT[this.code], ...this.detail });
	response = () => json(this.body(), STATUS[this.code]);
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
	newer_format: "newer_format",
	older_format: "older_format",
};

export const codeFor = (reason: string): Code => REASONS[reason] ?? "bad_request";

/** A document that crates/core would refuse as well, for the same reason. */
export class Refused extends ApiError {
	constructor(
		readonly reason: string,
		detail?: Detail,
	) {
		super(codeFor(reason), detail);
	}
}

/** Something that should not happen. The outside hears no detail; the owner of the account sees it with `wrangler tail`. */
export function unexpected(where: string, error: unknown): ApiError {
	console.error(`unexpected in ${where}: ${error}`);
	return new ApiError("limit");
}

export const json = (body: unknown, status = 200) =>
	Response.json(body, { status, headers: { "Cache-Control": "no-store", "X-Content-Type-Options": "nosniff" } });
