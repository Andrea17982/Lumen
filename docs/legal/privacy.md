# Lumen — Privacy Notice

Last updated: 22 December 2026 · [Italiano](privacy.it.md)

Lumen is a local desktop application. It has no Lumen cloud, no analytics, no telemetry and no user tracking. This notice explains what stays on your device and the limited network requests Lumen itself makes.

## 1. Data controller and contact

Controller: Andrea17982, independent developer of Lumen. Contact: andreanastrobusiness1999@gmail.com or the [public issue tracker](https://github.com/Andrea17982/Lumen/issues) (do not post secrets there). For purchases, Polar is the Merchant of Record for payment and billing data; see Polar's privacy notice for how it processes purchase and invoice data.

## 2. What Lumen keeps on your computer

Lumen stores data only in its local data directory (and in the folders you add as projects):

- projects, conversations, messages, tool output, check results, task worktree metadata and backups (`lumen.db`, event journal, `backups/`, `audit/`, `worktrees/`, `workstate/`);
- account metadata and settings, quota snapshots and usage history, and per-account credential storage managed by the official CLIs (Lumen never copies their credentials); direct API keys and Claude Code's one-year sign-in go in the operating-system keychain;
- for Pro: the licence record (`license.json`, no key) and the licence key in the OS keychain; optional encrypted/plain Moli profiles and screenshots under `.lumen/`;
- diagnostic files such as `service.log`, `logins.log` and update markers in the data folder.

Lumen Intelligence keeps a local registry of model IDs, request categories, difficulty, reasoning effort, durations, outcome indicators, estimated costs when available, synthetic scores and routing decisions. These records exclude prompt text, replies and project files. Resetting Intelligence clears its registry. The separate metadata cache and daily benchmark counters remain in the data folder.

These files stay on your device and are not uploaded by Lumen. They may contain personal data you put into prompts, files, screenshots or CLI output. Keep your OS account and disk secure, redact before sharing, and delete conversations/accounts or the data folder when you no longer need them. Removing an account also removes its Lumen-managed keychain entries where supported.

## 3. Network requests Lumen itself makes

Lumen has no inference proxy and no Lumen-operated server. The application itself contacts only:

1. **Licence verification (Pro).** When you activate a key or when Pro is checked (daily, or hourly after no answer), Lumen calls Polar's public customer-portal licence endpoints at `api.polar.sh`: activation/deactivation/validation with the licence key, organisation and benefit identifiers, activation identifier, a label containing the OS and a random instance identifier. The reply records the licence state and dates. This is required to provide Pro; the legal basis is performance of the licence contract. A lost connection never revokes Pro immediately (14-day offline grace). Payment card/bank data is entered on Polar's checkout and is not seen or stored by Lumen.
2. **Update check.** Release builds check the project's GitHub Releases (`github.com/Andrea17982/Lumen`) at startup and every six hours for a newer signed version. GitHub receives the usual connection data (IP address, user agent, time). Nothing is downloaded until you ask to install; downloads and update manifests come from GitHub Releases. The legal basis is our legitimate interest in delivering secure updates (or consent where required).
3. **Web browsing through Moli.** If an agent uses Moli's browser/search tools (DuckDuckGo, then Brave) or navigates a URL, Moli fetches those pages and searches directly from your device. Those sites receive normal request data and cookies/profiles in the app's isolated Moli profile. This is initiated by your task; do not browse pages you do not trust.
4. **Your configured agents and API providers.** Claude Code, Codex, Antigravity, OpenCode, Cursor CLI, Factory Droid, Ollama and any API account you add connect to their own providers under their own accounts, terms and privacy notices, directly from your device. Lumen does not receive those requests. API requests go to fixed HTTPS endpoints without proxies or redirects.

5. **Optional Intelligence updates.** If you enable online updates, Lumen downloads model specifications and prices from `models.dev`. If you also supply `ARTIFICIAL_ANALYSIS_API_KEY` in the daemon environment, Lumen sends that key to `artificialanalysis.ai` to retrieve benchmark scores. Both services receive ordinary connection data such as IP address and time. Lumen requests whole catalogs without sending account lists, local model selections, project data, prompts or usage history.
6. **Optional synthetic tests.** Setting a positive daily test limit allows background requests using a fixed exercise through Claude Code, Codex or local Ollama. Tests can consume subscription quota independently of the online updates switch. Lumen supplies no conversation or project content with the exercise. Set the limit to zero to stop scheduling tests.
7. **Issue import, on request.** When you preview an issue, Lumen asks `api.github.com` for it through your signed-in GitHub CLI, or `api.linear.app` with the personal API key you type. The request contains the issue reference and your credentials for that service. Lumen uses the Linear key for that one request and does not store it. The preview you add to a draft is saved in the data folder and goes to the agent you choose when you send the message.

A local loopback MCP/browser broker is used inside your computer (random capability in memory; not exposed on a network interface). Remote Control, when you enable it, starts a TLS listener only for a project you choose on a private LAN/VPN; the phone talks only to that daemon endpoint, with device pairing and session keys, and the audit log keeps actions without prompt text or keys.

## 4. Purposes, legal bases and retention

We process the limited data above to provide and secure the app, honour licence purchases, comply with law and respond to support requests. Legal bases are contract (licence and Pro), legitimate interests (security, updates, preventing abuse) and, where required, consent. Local data stays until you delete it; the app has deletion controls and Repair/backup management. Purchase and invoice records are kept by Polar as Merchant of Record for the periods required by tax and accounting law. Support correspondence is kept only as long as needed. We do not sell personal data and do not use it for advertising or behavioural profiling.

## 5. Recipients and international transfers

Recipients are Polar (Merchant of Record and licence validation), GitHub (release hosting and update checks), and the providers/websites you choose to use. They may process data outside the European Economic Area under their own safeguards (for example standard contractual clauses where applicable). Lumen itself does not run a server or transfer your local project data to us.

## 6. Your rights

Under the GDPR and applicable law you can request access, rectification, erasure, restriction, portability, objection to processing based on legitimate interests, and withdraw consent at any time. Most data is on your own device, so you can exercise these rights directly by deleting it; for licence records contact Polar's customer portal and for anything else contact us at the email above. You may lodge a complaint with the Italian Garante per la protezione dei dati personali or your local supervisory authority. We respond within the periods required by law.

## 7. Children and changes

Lumen is a developer tool not directed to children under 16. We may update this notice as the product or law changes; the updated date and this page apply, and material changes will be noted in release notes or in-app where appropriate. If a future feature adds a new network destination, we will update this notice before or with that feature; today the list in section 3 is complete.
