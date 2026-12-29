# What was measured

12th Gen Intel(R) Core(TM) i5-12450H, 6 processors, Linux 7.0.0-56-generic, 10 forks, 2026-12-29.
All of it ran in a VM inside a laptop. Machines inside a VM are slower than on a server.

| Part | What | Middle or value | Worst | Runs |
|---|---|---|---|---|
| delivery | 5 given s | 0.051 | 0.101 | 5 |
| delivery | 5 taken s | 0.14 | 0.241 | 5 |
| delivery | 10 given s | 0.151 | 0.202 | 5 |
| delivery | 10 taken s | 0.406 | 0.457 | 5 |
| restart | 5 made s | 0.464 | 0.505 | 5 |
| restart | 10 made s | 0.852 | 0.964 | 5 |
| insert | insert ms | 24.912 | 1680.664 | 46 |
| pause | without middle ms | 0.029 | | |
| pause | without longest ms | 1.81 | 1.94 | 5 |
| pause | without changes | 0 | | |
| pause | with middle ms | 0.029 | | |
| pause | with longest ms | 11.5 | 15.64 | 5 |
| pause | with changes | 177 | | |
| speed | before adler | 3105 | | |
| speed | before crc | 4170 | | |
| speed | before unpack | 2364 | | |
| speed | after adler | 10101 | | |
| speed | after crc | 10098 | | |
| speed | after unpack | 6110 | | |
| memory | shared kib | 20 | | |
| memory | written into each kib | 200 | | |
| memory | machines | 10 | | |
| judge | adler32 z wrong-final first wrong call | 102 | 201 | 9 |
| judge | adler32 z wrong-final missed | 1 | | |
| judge | adler32 z wrong-late first wrong call | 2.0 | 8 | 10 |
| judge | adler32 z wrong-late missed | 0 | | |
| judge | crc32 z wrong-tail first wrong call | 1.0 | 2 | 10 |
| judge | crc32 z wrong-tail missed | 0 | | |
| control | verdicts | 63 | | |
| control | calls | 17660 | | |
| control | old against old different | 0 | | |
| stop | middle ms | 45.152 | 52.658 | 59 |
| stop | longest ms | 248.602 | 395.262 | 59 |
| observer | without adler | 10052 | | |
| observer | without crc | 10384 | | |
| observer | without unpack | 6144 | | |
| observer | with adler | 10132 | | |
| observer | with crc | 10034 | | |
| observer | with unpack | 6056 | | |
| tries | adler32 z by recorded accepted | 3 | | |
| tries | adler32 z by recorded refused | 9 | | |
| tries | adler32 z by claude-opus-5-6 accepted | 3 | | |
| tries | adler32 z by claude-opus-5-6 refused | 9 | | |
| tries | adler32 z by fake accepted | 1 | | |
| tries | adler32 z by fake refused | 3 | | |
| tries | adler32 z by accepted | 0 | | |
| tries | adler32 z by refused | 1 | | |
| tries | crc32 z by claude-opus-5-6 accepted | 2 | | |
| tries | crc32 z by claude-opus-5-6 refused | 3 | | |
| watch | rounds | 13 | | |
| watch | calls | 2400 | | |
| watch | withdrawn | 1 | | |
| scout | of the point s | 0.37 | 0.399 | 5 |
| scout | of a running relative s | 0.51 | 0.816 | 5 |
| scout | relative stood still ms | 26.2 | | |
