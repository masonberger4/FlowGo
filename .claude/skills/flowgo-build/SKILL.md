---
name: flowgo-build
description: Use when building, fixing or changing FlowGo code, from finding the notes through tests, the note update, the pull request and the merge.
---

# Build a FlowGo change

1. **Find the notes.** Read the notes that the rule for your files names, and search `memory/` for the rest (see `CLAUDE.md`).
2. **Build.** Branch from the latest main. Touch only what the task needs.
3. **Test what you changed**, with quiet output: the crates you touched, and in `app/` the unit tests and the browser specs for that screen (`npx playwright test e2e/NAME.spec.ts`, after `npm run build`). CI runs everything, so don't run the whole suite again locally. After a failure, run only what failed.
4. **Before pushing:** `cargo fmt --all --check`, clippy for the crates you touched, `RUSTDOCFLAGS="-D warnings" cargo doc -q --no-deps -p CRATE` (a public doc comment must not link a private item), and `npm run build`, which type-checks the browser tests too.
5. **Update the notes in the same pull request** (below).
6. **Open the pull request** after merging main into the branch. CI takes 15 to 25 minutes, so wait for its event instead of polling. Merge when every job has passed. If it conflicts, see `memory/lessons-merging.md`.

## Writing a note

- One note per subject in `memory/`. Correct or extend the existing note; start a new one only for a new subject, and add it to `memory/README.md` and to the matching file in `.claude/rules/`.
- The title line names the subject in the words someone would search for, FlowJo's terms included.
- Write what the code can't show: why, FlowJo's measured behaviour, what is unverified, what is not built, and traps. Leave out what `git log` or the code already says.
- Keep a note under about 3 KB, and delete what is no longer true.
- A measured number says how it was measured.
- The repository is public: follow the privacy rule in `CLAUDE.md`. Private facts and the owner's decisions go to project memory instead.
