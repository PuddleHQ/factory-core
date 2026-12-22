"""The verdict of the required `gates` job: green only when every job it needs succeeded.

RESULTS is the workflow's `needs` context as JSON. A skipped or cancelled job is not green,
and neither is an empty list.
"""
import json
import os
import sys

needs = json.loads(os.environ["RESULTS"])
for job, info in needs.items():
    print(f"{job}: {info['result']}")
bad = sorted(job for job, info in needs.items() if info["result"] != "success")
if bad or not needs:
    sys.exit(f"gates: not green: {', '.join(bad) or 'no jobs'}")
print("gates: green")
