---
name: flowgo-plate-map
description: Set cell line, stain, dose of all wells at once.
---
# Set what the wells hold

Use this when the person has a plate map: a spreadsheet, a file or a list that says what each well holds. FlowGo stores each column as a keyword of the samples, so groups, tables and a workspace saved for FlowJo can use it.

## Rules

- Never fill in, correct or guess a value. The map is the person's. Pass a file by its path instead of copying its cells.
- If the person described the layout in words, write it as `text`, show it to them, and wait for a yes before you store it.

## Steps

1. Pick the samples: `plate: "<plate>"`, `group: <id>` or `name_contains: "<text>"`. Below, PICK stands for that argument. Leave it out only when the map is for the whole workspace.
2. Call `read_plate_map` with PICK and `path` or `text`. Nothing is changed by it.
3. If `ready` is false, tell the person each entry of `problems` and stop there until it is solved. Use `every_plate: true` only when the person says that the plates have the same layout.
4. Compare `matched` with `samples`, and read `notes`. Tell the person which wells were left out, how plates were told apart, and any value that would be replaced or cleared. Ask when it is not what they expect.
5. Call `apply_plate_map` with the same arguments. Undo takes it back in one step.
6. To check it, call `list_samples` with PICK and `fields: ["plate_map"]`.

## No map yet

Call `write_plate_list` with PICK and `path`, a full path ending in `.xlsx`. It lists every sample with empty columns. The person fills it in, renames or adds columns, and saves it. Then start at step 2 with that file.

## Do not

- Do not work out a stain or a dose from a file name unless the person asks for it and confirms the list.
