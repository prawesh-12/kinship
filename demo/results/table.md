# What was measured

12th Gen Intel(R) Core(TM) i5-12450H, 6 processors, Linux 7.0.0-56-generic, 10 forks, 2026-12-30.
All of it ran in a VM inside a laptop. Machines inside a VM are slower than on a server.

| Part | What | Middle or value | Worst | Runs |
|---|---|---|---|---|
| delivery | 5 given s | 0.064 | 0.067 | 5 |
| delivery | 5 taken s | 0.161 | 0.221 | 5 |
| delivery | 10 given s | 0.093 | 0.145 | 5 |
| delivery | 10 taken s | 0.276 | 0.329 | 5 |
| restart | 5 made s | 0.521 | 0.659 | 5 |
| restart | 10 made s | 0.987 | 1.164 | 5 |
| insert | insert ms | 0.399 | 5.434 | 36 |
| pause | without middle ms | 0.031 | | |
| pause | without longest ms | 2.94 | 4.55 | 5 |
| pause | without changes | 0 | | |
| pause | with middle ms | 0.032 | | |
| pause | with longest ms | 11.22 | 14.0 | 5 |
| pause | with changes | 96 | | |
| speed | before adler | 2836 | | |
| speed | before crc | 3626 | | |
| speed | before unpack | 2174 | | |
| speed | after adler | 8920 | | |
| speed | after crc | 8615 | | |
| speed | after unpack | 5392 | | |
| memory | shared kib | 20 | | |
| memory | written into each kib | 200 | | |
| memory | machines | 10 | | |
| judge | adler32 z wrong-final judgements | 30 | | |
| judge | adler32 z wrong-final calls each | 1000 | | |
| judge | adler32 z wrong-final first wrong call | 67.0 | 338 | 30 |
| judge | adler32 z wrong-final wrong calls | 149 | | |
| judge | adler32 z wrong-final missed of 100 calls | [182, 300] | | |
| judge | adler32 z wrong-final missed of 300 calls | [17, 90] | | |
| judge | adler32 z wrong-final missed of 1000 calls | [0, 30] | | |
| judge | adler32 z wrong-late judgements | 30 | | |
| judge | adler32 z wrong-late calls each | 1000 | | |
| judge | adler32 z wrong-late first wrong call | 2.0 | 12 | 30 |
| judge | adler32 z wrong-late wrong calls | 9122 | | |
| judge | adler32 z wrong-late missed of 100 calls | [0, 300] | | |
| judge | adler32 z wrong-late missed of 300 calls | [0, 90] | | |
| judge | adler32 z wrong-late missed of 1000 calls | [0, 30] | | |
| judge | crc32 z wrong-tail judgements | 10 | | |
| judge | crc32 z wrong-tail calls each | 1000 | | |
| judge | crc32 z wrong-tail first wrong call | 2.0 | 3 | 10 |
| judge | crc32 z wrong-tail wrong calls | 6273 | | |
| judge | crc32 z wrong-tail missed of 100 calls | [8, 100] | | |
| judge | crc32 z wrong-tail missed of 300 calls | [0, 30] | | |
| judge | crc32 z wrong-tail missed of 1000 calls | [0, 10] | | |
| control | verdicts | 64 | | |
| control | calls | 19000 | | |
| control | old against old different | 0 | | |
| stop | middle ms | 39.681 | 47.913 | 64 |
| stop | longest ms | 215.428 | 283.281 | 64 |
| observer | without adler | 8923 | | |
| observer | without crc | 8928 | | |
| observer | without unpack | 5762 | | |
| observer | with adler | 8536 | | |
| observer | with crc | 8392 | | |
| observer | with unpack | 5499 | | |
| observer | same against same percent | 1.1 | | |
| tries | at 374dc0 by claude-opus-5-6, recorded accepted | 6 | | |
| tries | at 374dc0 by claude-opus-5-6, recorded refused | 6 | | |
| watch | rounds | 5 | | |
| watch | calls | 1000 | | |
| watch | withdrawn | 0 | | |
| scout | of the point s | 0.365 | 0.416 | 5 |
| scout | of a running relative s | 0.919 | 0.93 | 5 |
| scout | relative stood still ms | 24.0 | | |
