| routine | region | step | sectors | erase s | program s | verify s | total s | ok |
|---|---|---|---|---|---|---|---|---|
| ours | 0x08008000 | erase | 2 erased | 0.196 + 0.196 |  |  | 0.73 | yes |
| ours | 0x08008000 | prog | 2 program | 0.000 | 0.245 | 0.099 | 0.79 | yes |
| ours | 0x08008000 | same | 2 skip | 0.000 | 0.000 | 0.000 | 0.44 | yes |
| ours | 0x08008000 | change | 2 erase+program | 0.406 | 0.245 | 0.099 | 1.18 | yes |
| ours | 0x08008000 | verify |  |  |  |  | 0.39 | yes |
| ours | 0x08008000 | blank | 2 erase | 0.407 | 0.000 | 0.100 | 0.94 | yes |
| ours | 0x080E0000 | erase | 1 erased | 0.920 |  |  | 1.27 | yes |
| ours | 0x080E0000 | prog | 1 program | 0.000 | 0.729 | 0.380 | 1.83 | yes |
| ours | 0x080E0000 | same | 1 skip | 0.000 | 0.000 | 0.000 | 0.72 | yes |
| ours | 0x080E0000 | change | 1 erase+program | 0.837 | 0.739 | 0.380 | 2.67 | yes |
| ours | 0x080E0000 | verify |  |  |  |  | 0.69 | yes |
| ours | 0x080E0000 | blank | 1 erase | 0.932 | 0.000 | 0.379 | 2.03 | yes |
| ours | 0x08100000 | erase | 1 erased | 0.212 |  |  | 0.58 | yes |
| ours | 0x08100000 | prog | 1 program | 0.000 | 0.168 | 0.050 | 0.61 | yes |
| ours | 0x08100000 | same | 1 skip | 0.000 | 0.000 | 0.000 | 0.39 | yes |
| ours | 0x08100000 | change | 1 erase+program | 0.227 | 0.165 | 0.050 | 0.85 | yes |
| ours | 0x08100000 | verify |  |  |  |  | 0.35 | yes |
| ours | 0x08100000 | blank | 1 erase | 0.227 | 0.000 | 0.050 | 0.66 | yes |
| st | 0x08008000 | erase | 2 erased | 0.338 + 0.338 |  |  | 1.04 | yes |
| st | 0x08008000 | prog | 2 program | 0.000 | 0.562 | 0.099 | 1.10 | yes |
| st | 0x08008000 | same | 2 skip | 0.000 | 0.000 | 0.000 | 0.43 | yes |
| st | 0x08008000 | change | 2 erase+program | 0.691 | 0.568 | 0.099 | 1.79 | yes |
| st | 0x08008000 | verify |  |  |  |  | 0.42 | yes |
| st | 0x08008000 | blank | 2 erase | 0.691 | 0.000 | 0.100 | 1.23 | yes |
| st | 0x080E0000 | erase | 1 erased | 1.851 |  |  | 2.21 | yes |
| st | 0x080E0000 | prog | 1 program | 0.000 | 2.198 | 0.379 | 3.29 | yes |
| st | 0x080E0000 | same | 1 skip | 0.000 | 0.000 | 0.000 | 0.71 | yes |
| st | 0x080E0000 | change | 1 erase+program | 1.986 | 2.200 | 0.380 | 5.29 | yes |
| st | 0x080E0000 | verify |  |  |  |  | 0.68 | yes |
| st | 0x080E0000 | blank | 1 erase | 1.869 | 0.000 | 0.380 | 2.98 | yes |
| st | 0x08100000 | erase | 1 erased | 0.355 |  |  | 0.72 | yes |
| st | 0x08100000 | prog | 1 program | 0.000 | 0.293 | 0.050 | 0.73 | yes |
| st | 0x08100000 | same | 1 skip | 0.000 | 0.000 | 0.000 | 0.39 | yes |
| st | 0x08100000 | change | 1 erase+program | 0.369 | 0.292 | 0.050 | 1.10 | yes |
| st | 0x08100000 | verify |  |  |  |  | 0.35 | yes |
| st | 0x08100000 | blank | 1 erase | 0.370 | 0.000 | 0.050 | 0.81 | yes |
