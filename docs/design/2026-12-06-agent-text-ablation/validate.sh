#!/usr/bin/env bash
# Validate probes: red at base, green at reference fix (2 tasks in parallel).
E=C:/Users/user/AppData/Local/Temp/claude/s/032375265398/scratchpad/eval
cd "$E" || exit 1
( node "$E/grade.mjs" T2 git:6b15424e^ "$E/grades/val-T2-base.json"; node "$E/grade.mjs" T2 git:6b15424e "$E/grades/val-T2-ref.json" ) &
( node "$E/grade.mjs" T1 git:86e05e8f^ "$E/grades/val-T1-base.json"; node "$E/grade.mjs" T1 git:86e05e8f "$E/grades/val-T1-ref.json" ) &
wait
