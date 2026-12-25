#!/bin/bash
# turn.sh DIR N   : waits for request N and prints it (or END when the run is over)
# turn.sh DIR N -r : sends stdin as the reply to request N, then waits for and prints request N+1
d=$1; n=$2
if [ "$3" = -r ]; then cat > "$d/$n.r"; mv "$d/$n.r" "$d/$n.reply"; n=$((n+1)); fi
for i in $(seq 1 1100); do
  [ -f "$d/$n.txt" ] && { echo "REQUEST $n"; cat "$d/$n.txt"; exit; }
  [ -f "$d/END" ] && { echo END; exit; }
  sleep 0.1; done; echo "nothing yet: run turn.sh $d $n again"
