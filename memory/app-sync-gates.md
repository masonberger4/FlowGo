# Synchronize Gates for sample groups (PR 41)

- Engine: SyncTree and own_populations in crates/flowgo-analysis/src/commands.rs. Runs after the edit in the same undo step; matches gates by name path (same-named siblings by id order), so matched gates keep their ids; a group gate a member no longer has is removed from the group and from the other members with its descendants; the member's scales are copied.
- Choices: a member's own gate (not in the group tree before the edit) stays on that member; a gate added while synchronized becomes the group's.
- App: `groups::sync_commands` (crates/flowgo-app/src/groups.rs), appended by gates.add, edit, rename, remove and scales.set (not with all=true). Groups panel right-click "Synchronize gates", row badge "sync". Turning sync on changes no gates until the next edit.
- FlowJo's documentation (ws-gatecopying, ws-groupdialog) says a gate change on one sample propagates to all in a synchronized group but not how gates are matched, so name-path matching is unverified.
