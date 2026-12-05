# Glossary

Domain terms for Flexdrum. Use these names in code, issues and docs.

- **Preview**: a low-resolution (take 4) scan of a whole frame, used to place crops.
- **Frame**: one opening (aperture) of a film holder, with its size in cm.
- **Crop**: a rectangle on a preview, stored as fractions (0 to 1) of the preview.
- **Scan request**: what to scan: frame, crop in cm, dpi, zoom, white target.
- **Scan plan**: the take, window and motor positions worked out for a scan request.
- **Batch plan**: the planned jobs (name, request, plan, note) built from one preview's crops.
- **Setting**: FlexColor's Image Setting, the stored correction plus orientation for a document.
- **Engine**: what renders a setting: Classic (FlexColor 4.8), Flat or Print (density-based negative).
- **Development**: turning linear scan data into a corrected, oriented image using a setting.
- **Adjustments**: the user-facing slider values for the engine in use.
- **Edit history**: one document's undo/redo stack, where one user gesture is one step.
- **Acquisition**: one finished scan's pixels plus everything known about how it was made.
- **Dark noise level** (dark std dev): the scanner's dark-signal standard deviation, which drives the classic engine's dark color filter.
