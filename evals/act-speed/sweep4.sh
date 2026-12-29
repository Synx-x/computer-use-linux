#!/bin/bash
cd "$(dirname "$0")"
for r in 1 2 3 4; do for t in menu orders; do
 python3 agent.py --bin bin/cul-new4 --arm qwen-new4 --task $t --events events.jsonl --out results/new4.jsonl --max-seconds 240 --env COMPUTER_USE_LINUX_ACT_OBSERVE=text --env COMPUTER_USE_LINUX_MAX_IMAGE_EDGE=1024 >/dev/null 2>&1
done; done; echo DONE > results/new4.log
