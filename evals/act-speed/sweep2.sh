#!/bin/bash
cd "$(dirname "$0")"
for r in 1 2 3 4; do for t in orders menu form; do
 python3 agent.py --bin bin/cul-base --arm qwen-base --task $t --events events.jsonl --out results/sweep2.jsonl --max-seconds 240 >/dev/null 2>&1
 python3 agent.py --bin bin/cul-new2 --arm qwen-new2 --task $t --events events.jsonl --out results/sweep2.jsonl --max-seconds 240 --env COMPUTER_USE_LINUX_ACT_OBSERVE=text --env COMPUTER_USE_LINUX_MAX_IMAGE_EDGE=1024 >/dev/null 2>&1
done; done; echo SWEEP2_DONE > results/sweep2.log
