# Combine objects in Prepare

## User workflow

Select two or more objects and choose **Combine**. The result appears as one
object in the inspector and can be selected, moved, rotated, duplicated or
removed as one. Keep each part in its current position and preserve its
filament assignment. Combine keeps the parts as separate volumes inside one
object, as a multipart 3MF does.

Place **Split** and **Combine** together in Prepare's object actions and in
the selection's context menu. Combine requires at least two objects. Confirm
the final toolbar layout, labels and narrow-window behavior against the
Claude Design proposals before integrating the controls.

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

## Validation

Cover an STL and a multicolour 3MF together, two models sharing a source colour
index with different head assignments, split pieces, mirrored and rotated
objects, and Undo/Redo. Compare the preview and slice before and after the
operation, then reopen the plate and export and reopen its 3MF. Check the
toolbar and context menu with no selection, one object and multiple objects,
including at narrow window widths.
