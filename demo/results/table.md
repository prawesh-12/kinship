# What was measured

12th Gen Intel(R) Core(TM) i5-12450H, 6 processors, Linux 7.0.0-56-generic, 10 forks, 2026-12-29.
All of it ran in a VM inside a laptop. Machines inside a VM are slower than on a server.

| Part | What | Middle or value | Worst | Runs |
|---|---|---|---|---|
| delivery | 5 given s | 0.101 | 0.101 | 5 |
| delivery | 5 taken s | 0.166 | 0.256 | 5 |
| delivery | 10 given s | 0.101 | 0.151 | 5 |
| delivery | 10 taken s | 0.176 | 0.194 | 5 |
| restart | 5 made s | 0.455 | 2.69 | 5 |
| restart | 10 made s | 1.035 | 6.413 | 5 |
| insert | insert ms | 27.954 | 288.359 | 31 |
| pause | without middle ms | 0.028 | | |
| pause | without longest ms | 0.28 | 0.76 | 5 |
| pause | without changes | 0 | | |
| pause | with middle ms | 0.031 | | |
| pause | with longest ms | 10.25 | 13.8 | 5 |
| pause | with changes | 180 | | |
| speed | before adler | 3136 | | |
| speed | before crc | 4259 | | |
| speed | before unpack | 2407 | | |
| speed | after adler | 9996 | | |
| speed | after crc | 10118 | | |
| speed | after unpack | 6134 | | |
| memory | shared kib | 16 | | |
| memory | written into each kib | 160 | | |
| memory | machines | 10 | | |
| judge | adler32 z wrong-final first wrong call | 20.5 | 34 | 2 |
| judge | adler32 z wrong-final missed | 1 | | |
| judge | adler32 z wrong-late first wrong call | 5 | 7 | 3 |
| judge | adler32 z wrong-late missed | 0 | | |
| judge | crc32 z wrong-tail first wrong call | 2 | 2 | 3 |
| judge | crc32 z wrong-tail missed | 0 | | |
| control | verdicts | 24 | | |
| control | calls | 6740 | | |
| control | old against old different | 0 | | |
| stop | middle ms | 43.604 | 50.801 | 23 |
| stop | longest ms | 238.651 | 395.262 | 23 |
| observer | without adler | 10218 | | |
| observer | without crc | 10090 | | |
| observer | without unpack | 6181 | | |
| observer | with adler | 9828 | | |
| observer | with crc | 9746 | | |
| observer | with unpack | 6082 | | |
| tries | adler32 z by claude-opus-5-6 accepted | 3 | | |
| tries | adler32 z by claude-opus-5-6 refused | 9 | | |
| tries | adler32 z by fake accepted | 1 | | |
| tries | adler32 z by fake refused | 3 | | |
| tries | adler32 z by accepted | 0 | | |
| tries | adler32 z by refused | 1 | | |
| tries | crc32 z by claude-opus-5-6 accepted | 2 | | |
| tries | crc32 z by claude-opus-5-6 refused | 3 | | |
| watch | rounds | 4 | | |
| watch | calls | 900 | | |
| watch | withdrawn | 1 | | |
| scout | of the point s | 10.536 | 10.572 | 5 |
| scout | of a running relative s | 10.693 | 10.727 | 5 |
| scout | relative stood still ms | 20.04 | | |
