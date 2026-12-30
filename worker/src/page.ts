/** The page behind an invite link. The code stands after `#`, which browsers never send. */

const TEXT = {
	en: {
		title: "You are invited to Alan",
		intro: "Alan puts you and your friends on one private network, to play LAN games together.",
		one: "Get the app and install it.",
		two: "Come back to this page and open the invite.",
		download: "Download Alan",
		soon: "Ask the friend who invited you for the app.",
		open: "Open the invite",
		copy: "Copy the code",
		copied: "Copied",
		hint: "If nothing opens, copy the code and paste it in the app. It works once, so do not pass it on.",
		missing: "This link is incomplete. Ask your friend to send it again.",
	},
	ro: {
		title: "Ai o invitație în Alan",
		intro: "Alan te pune împreună cu prietenii tăi într-o rețea privată, ca să jucați jocuri în LAN.",
		one: "Descarcă aplicația și instaleaz-o.",
		two: "Revino la această pagină și deschide invitația.",
		download: "Descarcă Alan",
		soon: "Cere aplicația prietenului care te-a invitat.",
		open: "Deschide invitația",
		copy: "Copiază codul",
		copied: "Copiat",
		hint: "Dacă nu se deschide nimic, copiază codul și lipește-l în aplicație. Merge o singură dată, așa că nu-l da mai departe.",
		missing: "Linkul este incomplet. Roagă-ți prietenul să-l trimită din nou.",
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

// Only letters, digits and dashes of the code ever reach the page or the app.
const SCRIPT = `
const code=location.hash.slice(1),good=/^[0-9A-Za-z-]{20,1000}$/.test(code);
const at=(id)=>document.getElementById(id);
if(good){at("open").href="alan://join#"+code;at("invite").hidden=false;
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

export function invitePage(request: Request, downloadUrl: string | undefined): Response {
	const lang = language(request.headers.get("Accept-Language"));
	const t = TEXT[lang];
	const download = downloadAddress(downloadUrl);
	const nonce = btoa(String.fromCharCode(...crypto.getRandomValues(new Uint8Array(16))));
	const html = `<!doctype html>
<html lang="${lang}">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<meta name="robots" content="noindex">
<title>${t.title}</title>
<style nonce="${nonce}">${STYLE}</style>
</head>
<body>
<main>
<h1>${t.title}</h1>
<p>${t.intro}</p>
<ol>
<li>${download ? `${t.one}<br><a class="button" href="${escape(download)}" rel="noreferrer">${t.download}</a>` : t.soon}</li>
<li>${t.two}
<div id="invite" hidden>
<a class="button main" id="open">${t.open}</a><button class="button" id="copy" type="button" data-done="${t.copied}">${t.copy}</button>
<p class="dim">${t.hint}</p>
</div>
<p id="missing" role="alert" hidden>${t.missing}</p></li>
</ol>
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
