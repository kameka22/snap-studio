# Combine objects in Prepare

## User workflow

Select two or more objects and choose **Combine**. The result appears as one
object in the inspector and can be selected, moved, rotated, duplicated or
removed as one. Keep each part in its current position and preserve its
filament assignment. Combine keeps the parts as separate volumes inside one
object, as a multipart 3MF does.

Place **Split** and **Combine** together in Prepare's object actions and in
the selection's context menu. Combine requires at least two objects: the
button shows beside Split from two selected objects, and the menu offers
"Combine N Objects" for a selection of several. The final toolbar layout and
labels may still follow the Claude Design proposals.

## Implementation

- Reuse the full-resolution mesh loader and placement code in
  `src-tauri/src/plate.rs`, including piece indices, negative scale and
  painted faces. Write one build item with its component volumes using
  `write3mf.rs`. Keep the generated source in application data so a saved
  plate, or Undo followed by Redo, can load it again.
- Preserve the relative placement and resolve the result's filament mapping
  per source volume. In By Colour mode, preserve references to the plate's
  colour mappings and choices made per object. In By Height mode, keep the
  plate's height changes. Check whether a selection can be represented
  before replacing any plate objects.
- Commit the replacement as one undoable edit after generation succeeds.
  Reject stale results if the selected objects changed during generation.
  Preserve the selected originals if a model cannot be read or the generated
  model cannot be written.
- Keep generated files reachable for the current plate and undo history.
  Establish when unreferenced generated files can be removed.

## As built

- `plate::combine` (`plate_combine`) loads each source at full resolution,
  places it as the plate shows it, renumbers its volumes and painting
  through its `extruder_map` with `parts_by_head`, and writes one composite
  object (one part per source and extruder) to `combined/combined-*.3mf` in
  the app's data, its filaments in `project_settings.config`. It refuses a
  result beyond the full-resolution budget. The file is written aside and
  moved into place.
- `plCombine` (`prepare-logic.js`) decides the numbering before anything is
  written. A colour keeps its number where it can, as "By colour" maps the
  plate's colours by number. Colours of one number that print differently
  (another head chosen, another file colour, another picked head) take
  numbers no other object on the plate uses. In "By colour" mode, a picked
  head goes to the plate's mapping for its new numbers, and an uncoloured
  object without a head gets a colour of its own to map. A head picked alike
  for all is kept. Colour changes at a height are renumbered and must agree.
  More than 16 colours, or changes that differ, refuse the combination.
- `prCombine` replaces the selection as one undoable edit once the file is
  written. The result is discarded if the selection, its objects or the
  plate's mode changed meanwhile.
- At each start, `plate_combined_prune` removes generated files neither the
  plate nor a print record's plate refers to, after a day's grace. Undo's
  history does not outlive the app.

## Validation

Cover an STL and a multicolour 3MF together, two models sharing a source colour
index with different head assignments, split pieces, mirrored and rotated
objects, and Undo/Redo. Compare the preview and slice before and after the
operation, then reopen the plate and export and reopen its 3MF. Check the
toolbar and context menu with no selection, one object and multiple objects,
including at narrow window widths.
