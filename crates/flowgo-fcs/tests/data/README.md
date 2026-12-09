# Test data

Only public files live here. Private lab data must never be committed; the
repository's `.gitignore` blocks `.fcs` files everywhere except `public/`.

## public/

FCS files from the test suite of [fcsparser](https://github.com/eyurtsev/fcsparser)
0.2.8 (MIT license, see `public/LICENSE-fcsparser.txt`), renamed to say what
each one exercises.

| File | Original | Why it is here |
|---|---|---|
| `facscalibur_fcs2.0_int16.fcs` | `FACSCaliburHTS/Sample_Well_A02.fcs` | FCS 2.0, 16-bit integers holding 10-bit data, backslash delimiter |
| `fortessa_fcs3.0_float_be.fcs` | `Fortessa/FCS_3.0_Fortessa_PBS_Specimen_001_A1_A01.fcs` | FCS 3.0 from BD FACSDiva, big-endian floats |
| `macsquant_fcs3.1_supplemental_text.fcs` | `MiltenyiBiotec/FCS3.1/EY_2013-07-19_PBS_FCS_3.1_Custom_Add_Well_A1.001.fcs` | FCS 3.1 with a real supplemental TEXT segment |
| `cytek_xp5_fcs3.0_int24.fcs` | `Cytek_xP5/Cytek_xP5.fcs` | 24-bit integers |
| `cyflow_cube8_fcs3.0_int16.fcs` | `cyflow_cube_8/cyflow_cube_8.fcs` | A ZIP archive where supplemental TEXT should be |
| `cytek_header_only_fcs3.1.fcs` | `cytek-nl-2000/sample_header.fcs` | HEADER and TEXT only, DATA missing |

## golden/

One digest per public file, produced by an open reference reader. See
`tools/reference/README.md` for the format and how to regenerate them.
