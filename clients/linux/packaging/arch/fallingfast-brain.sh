#!/bin/sh
# The Falling Fast brain's command line: fallingfast-brain serve | doctor | run | models | mcp | update ...
# Runs on Falling Fast's own Python under /opt/fallingfast, isolated from the user's
# site-packages. FALLINGFAST_PREFIX is for the package's own tests only.
export PYTHONNOUSERSITE=1
exec "${FALLINGFAST_PREFIX:-}/opt/fallingfast/python/bin/python3" -I -B -c \
  'import sys; from fallingfast.cli import main; sys.argv[0] = "fallingfast-brain"; sys.exit(main())' "$@"
