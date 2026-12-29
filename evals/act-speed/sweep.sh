#!/bin/bash
# Run every arm over every task, 2 rounds, appending to results/sweep.jsonl
cd "$(dirname "$0")"
OUT=results/sweep.jsonl
for round in 1 2; do
 for task in targets orders form menu; do
  for arm in qwen-base qwen-new claude-base claude-new; do
   case $arm in
    qwen-base)   python3 agent.py --bin bin/cul-base --arm $arm --task $task --events events.jsonl --out $OUT ;;
    qwen-new)    python3 agent.py --bin bin/cul-new  --arm $arm --task $task --events events.jsonl --out $OUT --env COMPUTER_USE_LINUX_ACT_OBSERVE=text --env COMPUTER_USE_LINUX_MAX_IMAGE_EDGE=1024 ;;
    claude-base) python3 claude_agent.py --bin bin/cul-base --arm $arm --task $task --events events.jsonl --out $OUT ;;
    claude-new)  python3 claude_agent.py --bin bin/cul-new  --arm $arm --task $task --events events.jsonl --out $OUT ;;
   esac
  done
 done
done
echo SWEEP_DONE >> results/sweep.log
