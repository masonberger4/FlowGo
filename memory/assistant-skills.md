# Skills that ship with FlowGo, and the tools that do a whole plate step (PR 107)

- Skills are `crates/flowgo-app/skills/<name>/SKILL.md`, built into the program (assistant/skills.rs). An agent gets them from the tool read_skill, as MCP prompts, or as files (`assistant.skills_save`, "Save skill files…" in the Assistant's settings). The server's instructions and the direct mode's system prompt tell the model to read one first.
- The aim is that a small local model needs no choice of its own. Where a skill needed one, the choice went into a tool (assistant/steps.rs):
  - auto_gate_samples without `like` and `steps` places the usual gates by `usual_steps` (crates/flowgo-app/src/auto.rs). "Auto gate plate" has the same rule in TypeScript (`usualRows`). `crates/flowgo-app/tests/data/usual-gates.json` holds both to the same answers: add a case there when changing either.
  - results_table makes count and percent of parent of every population, and the median of every stain in the innermost ones. Without a matrix it takes labelled detectors and says so. At most 120 columns.
  - check_plate gathers what is doubtful from what is stored: the matrix's quality, the marks in the gate records (auto-gate-record.md), populations under 100 events, samples left out. It fits nothing again. A marked gate that was changed since is only counted.
- Table previews and exports take `samples` beside `group`, so a plate needs no group of its own.
- sample_parameters lists the unmixed, compensated and derived parameters too, with `calculated`. Before, an agent could not find their positions there.
- The live gate's dye is the matrix's result where there is one, not the raw detector, in the interface too.
- 100 events, 120 columns and the median are FlowGo's own choices.

## Writing a skill
- `skills_match_the_tools` checks that every tool after "Call" or "call", every argument written as `name: value` and every skill named exists. Write them that way.
- Keep the description to 60 characters: Hermes Agent's index shows no more by default (its documentation, December 2026). It loads the rest on demand.

## Not checked, not built
- A preview of a whole plate with many columns (13 columns, 96 long names: 17,000 characters) nears the 24,000 where a reply is cut in the middle. preview_table has no pages yet; export_table has no limit.
- No local model has run a skill yet, and Hermes has not loaded the files. The test runs the calls of flowgo-plate-results on a made-up plate; on one private 96-well A8 plate the same 12 calls took 9 s and gave the same file twice (release build, 4-core cloud container).
- Unmixed values that a cytometer wrote into the file count as plain detectors here.
- No skill for LEGENDplex: it has no tools yet. Nor for layouts and heat maps. qFACS: app-qfacs.md.
