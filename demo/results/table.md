# What was measured

12th Gen Intel(R) Core(TM) i5-12450H, 6 processors, Linux 7.0.0-56-generic, 10 forks, 2026-12-30.
All of it ran in a VM inside a laptop. Machines inside a VM are slower than on a server.

| Part | What | Middle or value | Worst | Runs |
|---|---|---|---|---|
| delivery | 5 given s | 0.067 | 0.129 | 5 |
| delivery | 5 taken s | 0.379 | 0.517 | 5 |
| delivery | 10 given s | 0.088 | 0.146 | 5 |
| delivery | 10 taken s | 1.6 | 2.6 | 5 |
| restart | 5 made s | 0.47 | 0.49 | 5 |
| restart | 10 made s | 1.14 | 1.242 | 5 |
| insert | insert ms | 0.49 | 9.956 | 61 |
| pause | without middle ms | 0.029 | | |
| pause | without longest ms | 3.61 | 5.25 | 5 |
| pause | without changes | 0 | | |
| pause | with middle ms | 0.032 | | |
| pause | with longest ms | 24.54 | 26.15 | 5 |
| pause | with changes | 87 | | |
| speed | before adler | 2462 | | |
| speed | before crc | 2404 | | |
| speed | before unpack | 1868 | | |
| speed | after adler | 7386 | | |
| speed | after crc | 7642 | | |
| speed | after unpack | 4500 | | |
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
| control | verdicts | 105 | | |
| control | calls | 32500 | | |
| control | old against old different | 0 | | |
| stop | middle ms | 39.845 | 51.288 | 105 |
| stop | longest ms | 218.976 | 307.946 | 105 |
| observer | without adler | 10026 | | |
| observer | without crc | 9893 | | |
| observer | without unpack | 6232 | | |
| observer | with adler | 9554 | | |
| observer | with crc | 9429 | | |
| observer | with unpack | 6074 | | |
| observer | same against same percent | 1.1 | | |
| tries | at 374dc0 by claude-opus-5-6, recorded accepted | 6 | | |
| tries | at 374dc0 by claude-opus-5-6, recorded refused | 6 | | |
| watch | rounds | 5 | | |
| watch | calls | 1000 | | |
| watch | withdrawn | 0 | | |
| scout | of the point s | 0.477 | 0.496 | 5 |
| scout | of a running relative s | 0.903 | 1.072 | 5 |
| scout | relative stood still ms | 29.35 | | |
