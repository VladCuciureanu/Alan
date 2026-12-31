// What `setup.mjs` was asked to do. Apart from it, so that a test can never deploy anything.
const DOMAIN = /^([a-z0-9]([a-z0-9-]*[a-z0-9])?\.)+[a-z][a-z0-9-]*$/;
const NAME = /^[a-z0-9]([a-z0-9-]{0,52}[a-z0-9])?$/;

export const USAGE = `Usage:
  npm run setup                                     at an address of workers.dev
  npm run setup -- desk.example.com                 at a domain, in small letters
  npm run setup -- --local 8791                     on this PC only
  node scripts/setup.mjs --name alan-trial [domain]   a second one beside the first`;

/** `null` if it makes no sense. */
export function options(given, env = {}) {
	// PowerShell can swallow the "--", and then npm keeps the name for itself. The first front desk would be changed.
	if (env.npm_config_name !== undefined) return null;
	const [first, second, ...more] = given;
	if (first === "--local") {
		const port = second ?? "8791";
		return !more.length && /^\d{1,5}$/.test(port) ? { local: port } : null;
	}
	const named = first === "--name";
	const [name, domain, ...rest] = named ? [second, ...more] : [undefined, ...given];
	if (rest.length || (named && !NAME.test(name ?? "")) || (domain !== undefined && !DOMAIN.test(domain))) return null;
	return { name, domain };
}
