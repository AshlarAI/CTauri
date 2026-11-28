# CTauri Project Instructions

## Language

- Default to English for all code, comments, commit messages, and documentation unless the user explicitly asks for another language.

## Identity and Scope

- **CTauri** is our dedicated version of Tauri v3 + CEF powering `../bricks`, not an upstream Tauri fork. Do not add upstream PR ceremony or create Covector changelog files under `.changes/`.
- Keep all internal crate names (`tauri`, `tauri-runtime-cef`, `tauri-build`, `tauri-macros`, `tauri-bundler`, etc.), JS package names (`@tauri-apps/api`, `@tauri-apps/cli`), `#[tauri::command]`, `tauri.conf.json`, and `window.__TAURI_INTERNALS__` unchanged.
- Focus all runtime work, stabilization, and testing on **CEF (`tauri-runtime-cef`)** targeting **macOS ARM64** and **Windows**.
- Leave `tauri-runtime-wry` and existing Linux or mobile `#[cfg]` code strictly untouched unless explicitly asked. Do not introduce Linux-only runtime dependencies (such as `zbus`) in new CTauri modules.
- Built-in plugins (`dialog`, `opener`, `single-instance`, `window-state`, `notification`, `clipboard-manager`, optional `global-shortcut`, `deep-link`, `autostart`, and `updater` at the final stage) live natively inside CTauri behind Cargo features with automatic ACL permissions and TypeScript bindings in `packages/api`. Do not add dependencies on `plugins-workspace`.

## Engineering and Verification

- Run Rust tests with `cargo nextest` (for example `cargo nextest run -p tauri-runtime-cef --lib`), not bare `cargo test`, unless running doc tests separately.
- Verify affected core crates on macOS with `cargo check -p tauri -p tauri-runtime-cef -p tauri-build -p tauri-bundler` after changes.
- Keep changes tightly scoped to the request. Remove dead modules and unused code inside CTauri changes rather than leaving legacy code behind.
- For substantial code or workflow changes, run a verification pass with a subagent before concluding.
- Never run `git commit` or `git push` without explicit user approval.

## TypeScript and CLI Packages (`packages/api`, `packages/cli`)

- When modifying JS/TS bindings or CLI scripts, run `pnpm --filter @tauri-apps/api build && pnpm --filter @tauri-apps/api ts:check` (or the relevant workspace filter) before concluding.

## Documentation Style

- Write documentation and release notes in plain, direct, concise, accurate, human English.
- Organize documentation into clear sections and keep technical jargon minimal.
- Never use em dashes in documentation or release notes.
- Write release notes in the first-person singular (`I` instead of `we`) and keep verification notes brief.

## Git Commits

- Format commit titles using the bracket convention: `[Type : scope] <infinitive verb> <what was done>` (omit `: scope` only when the change is repository-wide, for example `[Docs] update README`).
- For breaking changes, prepend `!` at the start inside the brackets: `[!Type : scope] <infinitive verb> <what was done>`.
- Do not use parenthesized lowercase headers like `feat(cef): ...`.
- Allowed commit types:
  - `Feat`: add a new feature or capability (example: `[Feat : plugins] embed dialog module without fs`)
  - `Fix`: fix a bug (example: `[Fix : cef] handle Windows shutdown with child webviews`)
  - `Docs`: update documentation only (example: `[Docs] update README`)
  - `Refactor`: restructure code without changing behavior (example: `[Refactor : ipc] scope frame postMessage access`)
  - `Style`: formatting, whitespace, or indentation only (example: `[Style : cef] format request handler`)
  - `Test`: add or fix tests (example: `[Test : cef] cover custom protocol byte ranges`)
  - `Chore`: maintenance or configuration outside shipped code (example: `[Chore] add CTauri AGENTS.md`)
  - `Ci`: continuous integration workflows and scripts (example: `[Ci] cache CEF artifacts on macOS`)
  - `Build`: build tooling or dependencies (example: `[Build : deps] update cef to 156.6.0`)
  - `Perf`: improve performance (example: `[Perf : cef] avoid main-thread getter stalls`)
- Write the commit body as short, direct, effective paragraphs rather than bloated lists.
