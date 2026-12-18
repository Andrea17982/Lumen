# Screen reader acceptance checklist (NVDA and Narrator)

Status: **ready for the owner's run; results not yet recorded.** Automated accessibility checks (Axe on the gallery and UI surfaces, keyboard tests, 150% text, high contrast) pass in CI, but they do not replace a real screen reader session. Fill in the result tables below after testing the installed **1.0.0-beta.2** Windows app.

## Before you start

- Windows 11 with the latest **NVDA** (2026 release) and built-in **Narrator**; Microsoft Edge / WebView2 runtime updated.
- Test each run in **Ink, light theme** and at **150% text size** (Settings › General or Windows display scaling). Also check **Italian** once.
- Use a disposable or backed-up data folder and a fixture or harmless project; no secrets in prompts.
- Turn off verbosity extensions that hide roles or live regions while testing this checklist.
- One pass per screen reader. Mark a row **Pass**, **Fail** (open an issue with the build, step, what was announced and expected) or **N/A**. "Pass" means a keyboard and screen-reader user can complete the step without sight.

## Keyboard and focus

| # | Step | Expected | NVDA | Narrator |
| --- | --- | --- | --- | --- |
| K1 | Launch the app; press Tab from the top | Landmarks/skip target announced; focus ring visible on every control | ☐ | ☐ |
| K2 | Navigate sidebar, composer and conversation with Tab/Shift+Tab | Logical order; no keyboard trap; project and conversation names announced | ☐ | ☐ |
| K3 | Open and close the model picker, Settings and a confirmation dialog | Dialog role/name announced; Escape closes; focus returns to the trigger | ☐ | ☐ |
| K4 | Send a message; press Ctrl+Enter while running; press Stop | Status changes announced; Stop gives focus back to the composer | ☐ | ☐ |
| K5 | Reach More actions, rename, pin, delete, Export conversation | Menu items named; destructive dialog names the conversation | ☐ | ☐ |

## Conversation, attention and recovery

| # | Step | Expected | NVDA | Narrator |
| --- | --- | --- | --- | --- |
| C1 | Watch a streaming reply in an existing conversation | New text is readable without losing the current position; the stream is not announced character by character in a way that drowns navigation | ☐ | ☐ |
| C2 | Approval request (command or file change) arrives | Request announced; tool/command summary, reason and Approve/Reject names are clear; decision confirmation announced | ☐ | ☐ |
| C3 | Native question with options, including a secret answer | Question and options grouped; required/optional state heard; secret answer never echoed in the transcript | ☐ | ☐ |
| C4 | Quota stop and **Continue with another model** choice | Quota stop named; partial reply still readable; choice buttons and provider/reset wording announced | ☐ | ☐ |
| C5 | Stop a running turn; then rewind a writing turn | Interrupted/stopped state announced; Rewind dialog names files and returns the prompt to the composer | ☐ | ☐ |
| C6 | Crash or force-restart the service mid-turn, then reconnect | Reconnecting/Connected status announced; interrupted reply appears once with the explanation | ☐ | ☐ |
| C7 | Task branch bar: Publish PR, Undo changes, Ready to merge | Branch and status announced; confirmations name the branch/PR and focus order is clear | ☐ | ☐ |

## Settings, Pro, Maintenance and extensions

| # | Step | Expected | NVDA | Narrator |
| --- | --- | --- | --- | --- |
| S1 | Open each Settings section: Accounts, General, Extensions, Maintenance, Pro | Tabs/radios named with current selection; headings and descriptions read in order | ☐ | ☐ |
| S2 | Add an account and run the guided sign-in (Claude Code / Codex / OpenCode) | Masked key field says it is masked and never reads the value; progress and cancellation announced | ☐ | ☐ |
| S3 | Settings › Pro: activate an invalid key or use **Check now** | Beta "not on sale yet" note is read; status changes (Free/Pro/Expired/Not active/Not verified) announced; no purchase button appears in beta | ☐ | ☐ |
| S4 | Settings › Maintenance: Repair Lumen, backup, update banner | Check results announced in order; progress/errors have role alert/status; update buttons order is understandable | ☐ | ☐ |
| S5 | Install/toggle a plugin panel; open its panel | Permission disclosure read before install; panel iframe has an accessible name; focus does not escape the panel unexpectedly | ☐ | ☐ |
| S6 | Appearance: Ink/Satin, light/dark, language switch to Italiano | Radio groups named; language change announces/updates the document language | ☐ | ☐ |

## Results

Record one table per screen reader. Add screenshots/issues numbers only when a row fails.

### NVDA

- Build / commit: `1.0.0-beta.2` (tag `v1.0.0-beta.2`)
- NVDA version:
- Windows version / WebView2 version:
- Date / tester:
- Theme and scale tested:
- Overall result: ☐ Pass ☐ Fail — issues:
- Notes:

### Windows Narrator

- Build / commit: `1.0.0-beta.2` (tag `v1.0.0-beta.2`)
- Narrator version / Windows version:
- Date / tester:
- Theme and scale tested:
- Overall result: ☐ Pass ☐ Fail — issues:
- Notes:

## What counts as a release blocker

- Any step where focus is lost, a control has no accessible name, or the screen reader announces a value the field is supposed to mask (secret answer, API key, licence key).
- Any dialog or approval that cannot be decided with the keyboard or whose decision is not announced.
- Any live status (connected/reconnecting, quota stop, interrupted reply, repair result) that changes silently with no announcement and no focus change.

## Technical reference

- Automated accessibility checks live in `tests/ui/gallery.spec.ts` (Axe in every gallery view/style/theme, Italian, high contrast, 150% text, keyboard) and `tests/ui/pro.spec.ts` / `tests/ui/attention.spec.ts` (Axe on settings surfaces).
- The 5,000-message Playwright test checks the DOM budget; Windows UI Automation reaches the first and last fixture messages (`tests/app/transcript-uia.mjs`). As documented in [Validation](validation.md), text inside a virtualized off-screen message may be absent from the accessibility tree until scrolled into view.
