export const LIMITS = {
	/** Requests of one address per minute, per Worker instance. Checked before anything is computed. */
	perAddressMinute: 240,
	/** Refused attempts to register a new device, from one address per hour. */
	failedDevicesPerAddressHour: 15,
	/** Devices that one invite registers, whether they join in the end or not. */
	devicesPerInvite: 3,
	/** New devices per day, over all addresses. Refused attempts do not count. */
	devicesPerDay: 200,
	devices: 5_000,
	/** Requests of one device within the time in which its nonces are remembered. */
	perDevice: 90,
	/** A device that never was in a room gives its address back after this. */
	idleDeviceDays: 30,

	rooms: 500,
	roomsPerCreator: 20,
	roomsPerDevice: 64,
	/** Open or used but not yet settled, per room; and those of one member who is no admin. As in crates/core. */
	invites: 200,
	invitesOfMember: 16,

	sockets: 1000,
	socketsPerDevice: 2,
	socketMessage: 8 * 1024,
	socketMessagesPerMinute: 30,
	/** A socket that once sent "ping" and then nothing for this long is closed. */
	silentSeconds: 180,
	sweepSeconds: 300,
} as const;

/** Seconds that the clock of a device may be off. */
export const CLOCK = 120;

/** Counts in memory only: addresses are never written anywhere. */
export class Counter {
	private window = 0;
	private counts = new Map<string, number>();

	constructor(
		private readonly max: number,
		private readonly seconds: number,
	) {}

	/** False when `key` had its share. */
	take(key: string, now: number): boolean {
		const window = Math.floor(now / this.seconds);
		if (window !== this.window || this.counts.size > 20_000) {
			this.window = window;
			this.counts.clear();
		}
		const count = (this.counts.get(key) ?? 0) + 1;
		this.counts.set(key, count);
		return count <= this.max;
	}

	/** For what should not have counted after all. */
	giveBack(key: string) {
		const count = this.counts.get(key);
		if (count) this.counts.set(key, count - 1);
	}
}

/** IPv6 customers get a whole /64, so that is what counts as one address. */
export function addressKey(ip: string | null): string {
	if (!ip) return "unknown";
	if (!ip.includes(":")) return ip;
	const [head, tail] = ip.split("::");
	const left = head ? head.split(":") : [];
	const right = tail ? tail.split(":") : [];
	const zeros = tail === undefined ? 0 : Math.max(0, 8 - left.length - right.length);
	const groups = [...left, ...Array<string>(zeros).fill("0"), ...right];
	return groups.slice(0, 4).map((g) => g.replace(/^0+(?=.)/, "")).join(":");
}
