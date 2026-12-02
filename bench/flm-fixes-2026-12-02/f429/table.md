| routine | region | step | sectors | erase s | program s | verify s | total s | ok |
|---|---|---|---|---|---|---|---|---|
| ours | 0x08008000 | erase | 2 erased | 0.196 + 0.196 |  |  | 0.76 | yes |
| ours | 0x08008000 | prog | 2 program | 0.000 | 0.250 | 0.099 | 0.81 | yes |
| ours | 0x08008000 | same | 2 skip | 0.000 | 0.000 | 0.000 | 0.45 | yes |
| ours | 0x08008000 | change | 2 erase+program | 0.406 | 0.252 | 0.099 | 1.20 | yes |
| ours | 0x08008000 | verify |  |  |  |  | 0.42 | yes |
| ours | 0x08008000 | blank | 2 erase | 0.406 | 0.000 | 0.099 | 0.94 | yes |
| ours | 0x080E0000 | erase | 1 erased | 0.917 |  |  | 1.28 | yes |
| ours | 0x080E0000 | prog | 1 program | 0.000 | 0.750 | 0.380 | 1.89 | yes |
| ours | 0x080E0000 | same | 1 skip | 0.000 | 0.000 | 0.000 | 0.71 | yes |
| ours | 0x080E0000 | change | 1 erase+program | 0.930 | 0.755 | 0.380 | 2.81 | yes |
| ours | 0x080E0000 | verify |  |  |  |  | 0.68 | yes |
| ours | 0x080E0000 | blank | 1 erase | 0.933 | 0.000 | 0.380 | 2.05 | yes |
| ours | 0x08100000 | erase | 1 erased | 0.211 |  |  | 0.59 | yes |
| ours | 0x08100000 | prog | 1 program | 0.000 | 0.170 | 0.050 | 0.61 | yes |
| ours | 0x08100000 | same | 1 skip | 0.000 | 0.000 | 0.000 | 0.40 | yes |
| ours | 0x08100000 | change | 1 erase+program | 0.227 | 0.170 | 0.050 | 0.83 | yes |
| ours | 0x08100000 | verify |  |  |  |  | 0.38 | yes |
| ours | 0x08100000 | blank | 1 erase | 0.227 | 0.000 | 0.050 | 0.68 | yes |
| oursx8 | 0x08008000 | erase | 2 erased | 0.337 + 0.338 |  |  | 1.04 | yes |
| oursx8 | 0x08008000 | prog | 2 program | 0.000 | 0.702 | 0.099 | 1.24 | yes |
| oursx8 | 0x08008000 | same | 2 skip | 0.000 | 0.000 | 0.000 | 0.46 | yes |
| oursx8 | 0x08008000 | change | 2 erase+program | 0.690 | 0.708 | 0.100 | 1.94 | yes |
| oursx8 | 0x08008000 | verify |  |  |  |  | 0.42 | yes |
| oursx8 | 0x08008000 | blank | 2 erase | 0.691 | 0.000 | 0.100 | 1.24 | yes |
| oursx8 | 0x080E0000 | erase | 1 erased | 1.971 |  |  | 2.32 | yes |
| oursx8 | 0x080E0000 | prog | 1 program | 0.000 | 2.550 | 0.380 | 3.68 | yes |
| oursx8 | 0x080E0000 | same | 1 skip | 0.000 | 0.000 | 0.000 | 0.74 | yes |
| oursx8 | 0x080E0000 | change | 1 erase+program | 1.984 | 2.549 | 0.381 | 5.64 | yes |
| oursx8 | 0x080E0000 | verify |  |  |  |  | 0.70 | yes |
| oursx8 | 0x080E0000 | blank | 1 erase | 1.985 | 0.000 | 0.381 | 3.09 | yes |
| oursx8 | 0x08100000 | erase | 1 erased | 0.353 |  |  | 0.73 | yes |
| oursx8 | 0x08100000 | prog | 1 program | 0.000 | 0.397 | 0.050 | 0.83 | yes |
| oursx8 | 0x08100000 | same | 1 skip | 0.000 | 0.000 | 0.000 | 0.39 | yes |
| oursx8 | 0x08100000 | change | 1 erase+program | 0.369 | 0.396 | 0.049 | 1.20 | yes |
| oursx8 | 0x08100000 | verify |  |  |  |  | 0.38 | yes |
| oursx8 | 0x08100000 | blank | 1 erase | 0.368 | 0.000 | 0.050 | 0.80 | yes |
| st | 0x08008000 | erase | 2 erased | 0.337 + 0.337 |  |  | 1.03 | yes |
| st | 0x08008000 | prog | 2 program | 0.000 | 0.563 | 0.099 | 1.11 | yes |
| st | 0x08008000 | same | 2 skip | 0.000 | 0.000 | 0.000 | 0.45 | yes |
| st | 0x08008000 | change | 2 erase+program | 0.689 | 0.562 | 0.099 | 1.79 | yes |
| st | 0x08008000 | verify |  |  |  |  | 0.43 | yes |
| st | 0x08008000 | blank | 2 erase | 0.692 | 0.000 | 0.099 | 1.25 | yes |
| st | 0x080E0000 | erase | 1 erased | 1.968 |  |  | 2.33 | yes |
| st | 0x080E0000 | prog | 1 program | 0.000 | 2.184 | 0.379 | 3.29 | yes |
| st | 0x080E0000 | same | 1 skip | 0.000 | 0.000 | 0.000 | 0.72 | yes |
| st | 0x080E0000 | change | 1 erase+program | 1.982 | 2.197 | 0.380 | 5.28 | yes |
| st | 0x080E0000 | verify |  |  |  |  | 0.69 | yes |
| st | 0x080E0000 | blank | 1 erase | 1.983 | 0.000 | 0.379 | 3.08 | yes |
| st | 0x08100000 | erase | 1 erased | 0.353 |  |  | 0.71 | yes |
| st | 0x08100000 | prog | 1 program | 0.000 | 0.294 | 0.050 | 0.74 | yes |
| st | 0x08100000 | same | 1 skip | 0.000 | 0.000 | 0.000 | 0.39 | yes |
| st | 0x08100000 | change | 1 erase+program | 0.368 | 0.293 | 0.050 | 1.10 | yes |
| st | 0x08100000 | verify |  |  |  |  | 0.36 | yes |
| st | 0x08100000 | blank | 1 erase | 0.369 | 0.000 | 0.050 | 0.81 | yes |
