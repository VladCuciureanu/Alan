declare namespace Cloudflare {
	interface GlobalProps {
		mainModule: typeof import("../src/index");
	}
	interface Env extends Record<never, never> {
		CONTROL: DurableObjectNamespace<import("../src/control").Control>;
	}
}
