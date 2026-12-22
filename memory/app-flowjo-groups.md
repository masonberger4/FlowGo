# Sample groups through FlowJo files (PR 31)

- Rules in detail: the docs of crates/flowgo-app/src/flowjo/groups.rs.
- Import: every .wsp group but "All Samples" becomes a FlowGo group (settings, criteria, members, own gates in tree group:<id>) in the import's undo step. FlowJo's member list wins: a member the rules miss goes into included. A same-named existing group takes the members. Journal kind "flowjo.group" (GroupLink holds the record as imported).
- Save: `GroupsNow::carry` writes new, changed and removed groups; an untouched group stays byte-identical; a rename or removal updates owningGroup on sample gates. `flowgo_wsp::write_new` prepends "All Samples" when no group has that name.
- In FlowJo 10.10.1 files every Group has live="1", also hand-picked ones without criteria; foreground is #rrggbb; fontStyle is plain or bold.
- Unverified: FlowJo has not opened a FlowGo-written group. The function names written for comparisons other than Contains are guesses; a rule with an unknown function is not imported (the group comes in by hand and the rule stays in the file).
- A Group carries name, live, role, key, synchronized, foreground and fontStyle; every sample population and statistic carries owningGroup (the group's name, or empty). "Contains" is the only criterion function seen.
- Open: role and fontStyle are not in GroupRecord.
- Groups in the app: app-groups.md.
