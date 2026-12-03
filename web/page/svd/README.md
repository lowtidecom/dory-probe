# SVDs built into the page

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

The register view (docs/152 §152.3 item 4) uses these. Only files whose licence lets them ship are here (docs/152
Q4): ST's DFP SVDs carry an Apache-2.0 header. The cmsis-svd-data copies dulse has for the F407 and F429 state no
licence, so they're NOT these. Anything else, the user picks on the page's Files tab.

Each file is the pack's SVD byte for byte, gzipped (level 9, mtime 0), so the page reads it with the browser's own
`DecompressionStream` and the repository carries 150 KB instead of 4 MB. `gzip -d` gives back the original, header
and licence included.

| File | Source | sha256 of the .svd inside | Licence | Part file |
|---|---|---|---|---|
| `STM32F429.svd.gz` | Keil pack `Keil.STM32F4xx_DFP` 3.1.1 (pack sha256 `345231106fe697df24bbe9133aeeec1b0383d7891c4adf4f47bbb8b478e9f2f0`, in `ref_docs/keil-stm32f4xx-dfp-3.1.1`), `CMSIS/SVD/STM32F429.svd`, SVD version 1.8 | `185ddfe09ebec697628850d3c262092c477924ff618d29cf3a2d6e453b44336b` | Apache-2.0 (the file's header, (c) 2024 STMicroelectronics) | `stm32f42x` |
| `STM32F407.svd.gz` | the same pack, `CMSIS/SVD/STM32F407.svd`, SVD version 1.7 | `58787085ffdbff63572371d6a4ad1e9502b2e647e4db08c6188a18a8f7119e2a` | Apache-2.0 (the file's header) | `stm32f40x` |

Neither file has a `readAction`, so the page can't learn from them which registers change when read (a USART's DR,
a FIFO). `views/registers.js` keeps its own short list of those and doesn't read them unless asked.
