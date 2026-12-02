| routine | region | step | sectors | erase s | program s | verify s | total s | ok |
|---|---|---|---|---|---|---|---|---|
| ours | 0x08010000 | erase | 1 erased | 0.562 |  |  | 0.92 | yes |
| ours | 0x08010000 | prog | 1 program | 0.000 | 0.400 | 0.191 | 1.12 | yes |
| ours | 0x08010000 | same | 1 skip | 0.000 | 0.000 | 0.000 | 0.52 | yes |
| ours | 0x08010000 | change | 1 erase+program | 0.538 | 0.399 | 0.191 | 1.66 | yes |
| ours | 0x08010000 | verify |  |  |  |  | 0.49 | yes |
| ours | 0x08010000 | blank | 1 erase | 0.540 | 0.000 | 0.191 | 1.29 | yes |
| ours | 0x080E0000 | erase | 1 erased | 1.006 |  |  | 1.36 | yes |
| ours | 0x080E0000 | prog | 1 program | 0.000 | 0.707 | 0.379 | 1.79 | yes |
| ours | 0x080E0000 | same | 1 skip | 0.000 | 0.000 | 0.000 | 0.71 | yes |
| ours | 0x080E0000 | change | 1 erase+program | 1.022 | 0.743 | 0.379 | 2.86 | yes |
| ours | 0x080E0000 | verify |  |  |  |  | 0.69 | yes |
| ours | 0x080E0000 | blank | 1 erase | 1.022 | 0.000 | 0.380 | 2.12 | yes |
| st | 0x08010000 | erase | 1 erased | 1.007 |  |  | 1.36 | yes |
| st | 0x08010000 | prog | 1 program | 0.000 | 1.080 | 0.191 | 1.80 | yes |
| st | 0x08010000 | same | 1 skip | 0.000 | 0.000 | 0.000 | 0.52 | yes |
| st | 0x08010000 | change | 1 erase+program | 1.022 | 1.069 | 0.191 | 2.80 | yes |
| st | 0x08010000 | verify |  |  |  |  | 0.48 | yes |
| st | 0x08010000 | blank | 1 erase | 1.023 | 0.000 | 0.192 | 1.74 | yes |
| st | 0x080E0000 | erase | 1 erased | 1.961 |  |  | 2.31 | yes |
| st | 0x080E0000 | prog | 1 program | 0.000 | 2.147 | 0.379 | 3.24 | yes |
| st | 0x080E0000 | same | 1 skip | 0.000 | 0.000 | 0.000 | 0.71 | yes |
| st | 0x080E0000 | change | 1 erase+program | 1.976 | 2.128 | 0.379 | 5.20 | yes |
| st | 0x080E0000 | verify |  |  |  |  | 0.68 | yes |
| st | 0x080E0000 | blank | 1 erase | 1.974 | 0.000 | 0.378 | 3.07 | yes |
