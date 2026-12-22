# FlowGo

A desktop app for flow cytometry that reads and writes FlowJo's files. Rust engine in `crates/`, Tauri shell in `app/src-tauri`, React interface in `app/src`.

## Find what is already known

- `memory/` holds the technical notes: how each part works, what was measured about FlowJo, unverified points and lessons. Index: `memory/README.md`.
- Opening a file in an area loads a rule from `.claude/rules/` that names the notes for that area. Read the ones that bear on your task.
- For anything else, search: `grep -rilE "word|other word" memory/`, then open only the notes that match.
- A note says what was true when it was written. Check the code before relying on it.

## Read and print little

- Search, then read only the functions you touch.
- Run commands with quiet output and read logs only when something fails.
- Inspect data files with scripts that print short summaries, never headers, XML or tables.

## Commands

- Rust, one crate: `cargo test -q -p CRATE 2>&1 | tail -30`. Lint: `cargo clippy --workspace --all-targets -- -D warnings`. Format: `cargo fmt --all`.
- Interface, in `app/`: `npm ci`, `npm run build`, `npm test`, `npm run e2e` (build first: the browser tests serve `app/dist`).
- More: `memory/repository.md`, `README.md`, `app/README.md`. Building a change from start to merge: the skill `flowgo-build`.

## Rules

- This repository is public. Never commit lab files, or put people, quotes, sample, stain or file names, results from lab files, user paths, private links or message ids in code, notes, commits or pull requests.
- A claim about how FlowJo behaves needs a source (its documentation, or a check against its own output). Otherwise mark it "unverified".
- A change that makes a note wrong, or teaches something the next person needs, updates the note in the same pull request.
