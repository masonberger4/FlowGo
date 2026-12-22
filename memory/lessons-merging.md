# Lessons: merging while several branches build

- A pull request that adds a large dependency tree to Cargo.lock conflicts with every other one that adds a dependency. Land it while other merges wait. Fix a lock conflict with `git checkout --theirs Cargo.lock`, then `cargo metadata` to add the branch's packages back.
- README.md's crate table, tools/reference/README.md and adjacent `pub mod` lines conflict whenever two branches each add a line. Keep both sides, then check code fences.
- Merge main into the branch before opening the pull request. Each re-merge costs a CI run of 15 to 25 minutes.
- Two pieces of work in one crate go best with one new module each, one line each in lib.rs, and an existing type as the hand-off.
- Stacked pull requests: pull_request CI may not start while the base branches are unmerged into main (mergeable shows null or unknown). Merging main into the branch and pushing starts it.
- GitHub auto-merge is not allowed on this repository.
- Check GitHub before treating an item as merged.
