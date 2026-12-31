export const LIMITS = {
	/** Requests of one address per minute, per Worker instance. Checked before anything is computed. */
	perAddressMinute: 240,
	/** Refused attempts of unknown devices, from one address per hour. */
	failedDevicesPerAddressHour: 20,
	/** Devices that one invite registers, whether they join in the end or not. */
	devicesPerInvite: 3,
	/**
	 * New devices per day: all together, by the invites of one device or key, into one room, and into all rooms that one
	 * device has made. Refused attempts do not count, and nothing is given back when an invite or a room is deleted.
	 */
	devicesPerDay: 200,
	devicesPerInviterDay: 20,
	devicesPerRoomDay: 40,
	devicesPerCreatorDay: 60,
	/** Ever, because a device is never forgotten. */
	devices: 20_000,
	/** Connections of one device within the time in which its nonces are remembered. */
	perDevice: 90,

	/** Passes that still let somebody in, and new ones per day. */
	passes: 100,
	passesPerDay: 200,
	/** In one answer. Those that end last come first. */
	passesListed: 500,

	rooms: 500,
	roomsPerCreator: 20,
	/** Also counts rooms that were deleted, of which the id is kept. */
	roomsPerCreatorDay: 20,
	roomsPerDevice: 64,
	/** Open or used but not yet settled, per room; and those of one member who is no admin. As in crates/core. */
	invites: 200,
	invitesOfMember: 16,

	sockets: 1000,
	socketsPerDevice: 2,
	/** In characters. Enough for a new room with a large list. */
	socketMessage: 600 * 1024,
	socketMessagesPerMinute: 60,
	/** Of all that says where a device can be reached, because it stays with the connection. */
	relays: 12 * 1024,
	/** A socket that sent no "ping" for this long is closed. They come every five minutes. */
	silentSeconds: 660,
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
