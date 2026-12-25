# Runtime render catalog exports

These JSON files are necessary runtime exports of the editable authoring catalogs in
`docs/render-materials/`. Do not edit both copies. `python -B tools/render-library/generate.py`
copies the original bytes and updates the Rust lookup; `--check` verifies exact equality.
The application includes these asset exports, never files from the documentation tree.

The 192 texture maps and 24 HDR files are separate from this metadata and are not part of
this local Platform candidate. Discovery and uniform appearances remain available from the
metadata alone. Requests requiring missing bytes fail explicitly before document mutation;
no network is used. The negative no-pack tests are part of the default test suite.
