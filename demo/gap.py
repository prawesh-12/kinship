"""Measures how long a machine is paused. The script asks to be woken every millisecond with the highest priority, and
records how late each wake-up is. Prints the median and the five longest delays in milliseconds. Runs inside a machine.

  gap.py [seconds]
"""

import json
import os
import sys
import time

seconds = float(sys.argv[1]) if len(sys.argv) > 1 else 20
os.sched_setscheduler(0, os.SCHED_FIFO, os.sched_param(50))
late = []
end = time.monotonic() + seconds
while (asked := time.monotonic() + 0.001) < end:
    time.sleep(0.001)
    late.append((time.monotonic() - asked) * 1000)
late.sort()
print(json.dumps({"middle": round(late[len(late) // 2], 3), "largest": [round(one, 2) for one in late[-5:][::-1]]}))
