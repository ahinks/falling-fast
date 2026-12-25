# Security

Falling Fast can see your screen and, in Background and Drive mode, control your mouse and keyboard. Treat it like any tool with those powers.

## Reporting a vulnerability

Please report privately to the maintainers (open a private security advisory on the repository). Do not open a public issue for vulnerabilities. We aim to reply within 7 days.

## What the project guarantees

- **Disclosure first.** The app streams the whole screen to the model you pick by default and says so on one screen, accepted once, before any frame is sent; Private mode sends one app only. The app starts in Dry run, which clicks and types nothing.
- **Kill switch.** Super+Esc (Win+Esc on Windows) stops everything in the tray app and has no off switch. In the terminal clients it is Esc twice within 1 s. Both release held keys.
- **Confirmation for irreversible actions.** Sending a message or email, deleting, purchases and payments, entering credentials, and buttons that act in your name (book, report, leave a group) ask first (you can turn this off in Settings; quitting an app or closing a window or tab still asks).
- **Dangerous commands are refused.** Terminal commands that can wipe or break the computer are blocked by default. You can turn this off for your own requests, never for other AIs.
- **Passwords stay out.** Password and secure text field values are never read or sent to the model as text. A password shown on screen is still part of a screenshot, so close that window, or name its app in [Apps the model never sees](docs/manual.md#apps-the-model-never-sees), which lists what that does not cover.
- **No remote telemetry.** Timing logs are local JSONL files under `runs/`. Nothing is sent anywhere except the model and decision providers you configure.
- **No keys on disk.** The tray app keeps keys in your system's secret store. The command line reads them from environment variables at call time. Config files only name the variable. Logs record variable names, never values. Provider error messages are reduced to the error text.
- **Pinned dependencies.** Exact versions in `pyproject.toml`.

## What you should know

- Screenshots of your screen are sent to the model provider you choose, and to the decision provider for risk and verification checks. Use a local server (`ollama:`, `lmstudio:`) if that is not acceptable.
- `runs/*.jsonl` contains the prompts, typed text and model output. Keep it private.
