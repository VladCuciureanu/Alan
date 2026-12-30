/**
 * The page behind a link to this front desk. The code stands after `#`, which browsers never send, so the server does not
 * know what it is for: the page has the words for every kind, and shows those that fit.
 */

type Words = [title: string, intro: string, hint: string];
/** By the upper half of the code's first byte. */
type Kind = 0 | 2 | 3 | 4 | 5;
interface Text {
	one: string;
	two: string;
	download: string;
	soon: string;
	open: string;
	copy: string;
	copied: string;
	paste: string;
	missing: string;
	kinds: Record<Kind, Words>;
}

const TEXT: Record<"en" | "ro", Text> = {
	en: {
		one: "Get the app and install it.",
		two: "Come back to this page and open the link.",
		download: "Download Alan",
		soon: "Ask whoever sent you this link for the app.",
		open: "Open in Alan",
		copy: "Copy the code",
		copied: "Copied",
		paste: "If nothing opens, copy the code and paste it in the app.",
		missing: "This link is incomplete. Ask whoever sent it to send it again.",
		kinds: {
			0: [
				"You are invited to Alan",
				"Alan puts you and your friends on one private network, to play LAN games together.",
				"The invite works once, so do not pass it on.",
			],
			2: [
				"You have a pass for Alan",
				"Alan puts friends on one private network, to play LAN games together. With this pass, your Alan may use this front desk, where rooms are kept.",
				"The pass works for as many people as its owner has chosen, so give it only to those it is meant for.",
			],
			3: [
				"Set up your front desk",
				"This link makes you the owner of this front desk.",
				"It works once and for an hour. Give it to nobody.",
			],
			4: [
				"Backup of a room",
				"This link gives you back a room that you made, for example on a new PC.",
				"Whoever has this link controls the room. Give it to nobody, and keep it.",
			],
			5: [
				"Backup of a front desk",
				"This link makes you the owner of this front desk again, for example on a new PC.",
				"Whoever has this link controls the front desk. Give it to nobody, and keep it.",
			],
		},
	},
	ro: {
		one: "Descarcă aplicația și instaleaz-o.",
		two: "Revino la această pagină și deschide linkul.",
		download: "Descarcă Alan",
		soon: "Cere aplicația celui care ți-a trimis linkul.",
		open: "Deschide în Alan",
		copy: "Copiază codul",
		copied: "Copiat",
		paste: "Dacă nu se deschide nimic, copiază codul și lipește-l în aplicație.",
		missing: "Linkul este incomplet. Roagă-l pe cel care ți l-a trimis să-l trimită din nou.",
		kinds: {
			0: [
				"Ai o invitație în Alan",
				"Alan te pune împreună cu prietenii tăi într-o rețea privată, ca să jucați jocuri în LAN.",
				"Invitația merge o singură dată, așa că nu o da mai departe.",
			],
			2: [
				"Ai un permis pentru Alan",
				"Alan pune prietenii împreună într-o rețea privată, ca să joace jocuri în LAN. Cu acest permis, aplicația ta poate folosi această recepție, unde se țin camerele.",
				"Permisul merge pentru câte persoane a ales proprietarul, așa că dă-l doar celor pentru care este.",
			],
			3: [
				"Pregătește-ți recepția",
				"Acest link te face proprietarul acestei recepții.",
				"Merge o singură dată și timp de o oră. Nu-l da nimănui.",
			],
			4: [
				"Copia de rezervă a unei camere",
				"Acest link îți dă înapoi o cameră făcută de tine, de exemplu pe un PC nou.",
				"Cine are acest link controlează camera. Nu-l da nimănui și păstrează-l.",
			],
			5: [
				"Copia de rezervă a unei recepții",
				"Acest link te face din nou proprietarul acestei recepții, de exemplu pe un PC nou.",
				"Cine are acest link controlează recepția. Nu-l da nimănui și păstrează-l.",
			],
		},
	},
};

const STYLE = `
:root{color-scheme:light dark;--fg:#1c1d21;--dim:#5b5e68;--bg:#f6f6f4;--line:#c9cad0;--on:#1f6f54}
@media(prefers-color-scheme:dark){:root{--fg:#ececee;--dim:#a2a5af;--bg:#17181b;--line:#3c3e46;--on:#2b8d6c}}
body{margin:0;background:var(--bg);color:var(--fg);font:1.0625rem/1.55 system-ui,sans-serif}
main{max-width:32rem;margin:0 auto;padding:12vh 1.25rem 3rem}
h1{font-size:1.75rem;line-height:1.2;margin:0 0 .75rem}
ol{padding-left:1.25rem;margin:2rem 0}
li{margin-bottom:1.5rem}
.button{display:inline-block;margin:.5rem .5rem 0 0;padding:.6rem 1.1rem;border:1px solid var(--line);border-radius:.5rem;
background:none;color:inherit;font:inherit;text-decoration:none;cursor:pointer}
.main{background:var(--on);border-color:var(--on);color:#fff}
.button:focus-visible{outline:3px solid var(--on);outline-offset:2px}
.dim{color:var(--dim);font-size:.9375rem}
[hidden]{display:none}`;

// Only letters, digits and dashes of the code ever reach the page or the app. The first two hold the kind, as in
// crates/core/src/code.rs.
const SCRIPT = `
const code=location.hash.slice(1),good=/^[0-9A-Za-z-]{20,1000}$/.test(code);
const digit=(i)=>"0123456789ABCDEFGHJKMNPQRSTVWXYZ".indexOf(code[i].toUpperCase().replace("O","0").replace(/[IL]/,"1"));
const kind=good?(digit(0)*8+(digit(1)>>2))>>4:-1;
const at=(id)=>document.getElementById(id),all=document.querySelectorAll("[data-kind='"+kind+"']");
if(all.length){at("steps").hidden=false;for(const e of all)e.hidden=false;
document.title=all[0].textContent;at("open").href="alan://join#"+code;
at("copy").onclick=async(e)=>{await navigator.clipboard.writeText(code);e.target.textContent=e.target.dataset.done}}
else at("missing").hidden=false;
addEventListener("hashchange",()=>location.reload());`;

const escape = (text: string) =>
	text.replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);

function language(header: string | null): keyof typeof TEXT {
	const wanted = (header ?? "")
		.split(",")
		.map((part) => {
			const [tag, ...options] = part.trim().toLowerCase().split(";");
			const q = options.find((o) => o.trim().startsWith("q="));
			return { tag: tag.split("-")[0], q: q ? Number(q.trim().slice(2)) || 0 : 1 };
		})
		.filter(({ tag, q }) => q > 0 && Object.hasOwn(TEXT, tag))
		.sort((a, b) => b.q - a.q);
	return (wanted[0]?.tag as keyof typeof TEXT) ?? "en";
}

function downloadAddress(setting: string | undefined): string | null {
	try {
		const url = new URL(setting ?? "");
		return url.protocol === "https:" ? url.href : null;
	} catch {
		return null;
	}
}

export function linkPage(request: Request, downloadUrl: string | undefined): Response {
	const lang = language(request.headers.get("Accept-Language"));
	const t = TEXT[lang];
	const download = downloadAddress(downloadUrl);
	const nonce = btoa(String.fromCharCode(...crypto.getRandomValues(new Uint8Array(16))));
	const each = (tag: string, part: 0 | 1 | 2, more = "") =>
		Object.entries(t.kinds)
			.map(([kind, words]) => `<${tag}${more} data-kind="${kind}" hidden>${words[part]}</${tag}>`)
			.join("\n");
	const html = `<!doctype html>
<html lang="${lang}">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<meta name="robots" content="noindex">
<title>Alan</title>
<style nonce="${nonce}">${STYLE}</style>
</head>
<body>
<main>
${each("h1", 0)}
${each("p", 1)}
<ol id="steps" hidden>
<li>${download ? `${t.one}<br><a class="button" href="${escape(download)}" rel="noreferrer">${t.download}</a>` : t.soon}</li>
<li>${t.two}<br>
<a class="button main" id="open">${t.open}</a><button class="button" id="copy" type="button" data-done="${t.copied}">${t.copy}</button>
<p class="dim">${t.paste}</p>
${each("p", 2, ' class="dim"')}</li>
</ol>
<p id="missing" role="alert" hidden>${t.missing}</p>
</main>
<script nonce="${nonce}">${SCRIPT}</script>
</body>
</html>`;
	return new Response(html, {
		headers: {
			"Content-Type": "text/html; charset=utf-8",
			"Content-Security-Policy": `default-src 'none'; style-src 'nonce-${nonce}'; script-src 'nonce-${nonce}'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'`,
			"Referrer-Policy": "no-referrer",
			"X-Content-Type-Options": "nosniff",
			"X-Frame-Options": "DENY",
			"Cache-Control": "no-store",
			Vary: "Accept-Language",
		},
	});
}
