#!/usr/bin/env bash
# tests/run.sh, in parts that run at the same time. `just test` runs this.
#
#   tests/parallel.sh      # every section, once each; exits non-zero on any failure
#
# The suite spends its time waiting on real terminals, one section after the
# other, so running the sections side by side halves it. run.sh stays the suite,
# and stays runnable in one piece, which is what CI does: this only cuts it
# between sections, gives each part run.sh's own opening lines, and adds up.
#
# A part missing something an earlier section set does not fail, it SKIPS and
# exits 0: a first version of this reported success on 322 checks of 425. So a
# run in which a section never printed its heading, or skipped for want of a
# binary that is there, is a failure here whatever the parts said.

set -u
HERE="$(cd "$(dirname "$(readlink -f "$0")")" && pwd)"
SUITE="$HERE/run.sh"
export TAIMUX_TESTS="$HERE"   # where run.sh would have found itself

# A part ends before each of these. The first holds everything up to the
# picker's keys, whose sections share their fixtures and take three seconds.
CUTS=(
  "the picker's keys:"
  "the past list by date:"
  "a child that cannot start"
  "the sweep's screen"
  "a terminal that GROWS"
)
# …and this one goes with the keys, whose row feed it copies.
MOVED="the picker's mouse:"; WITH="the picker's keys:"

OUT="$(mktemp -d "${TMPDIR:-/tmp}/taimux-par.XXXXXX")"
trap 'rm -rf "$OUT"' EXIT

mapfile -t L < "$SUITE"
starts=(); titles=()
for i in "${!L[@]}"; do
  case "${L[i]}" in
    'section "'*) starts+=("$((i-1))"); t="${L[i]#section \"}"; titles+=("${t%\"}") ;;
  esac
done
# The suite's own summary, from the last bar in the file, closes every part.
for (( end=${#L[@]}-1; end>0; end-- )); do
  case "${L[end]}" in '# ====='*) break ;; esac
done
lines() { printf '%s\n' "${L[@]:$1:$(($2-$1))}"; }

part=0; cut=0; with=""
for k in "${!titles[@]}"; do
  t="${titles[k]}"
  for c in "${CUTS[@]}"; do
    case "$t" in "$c"*) part=$((part+1)); cut=$((cut+1)) ;; esac
  done
  case "$t" in "$WITH"*) with="$part" ;; esac
  p="$part"
  case "$t" in "$MOVED"*) p="$with" ;; esac
  [ -e "$OUT/$p.sh" ] || lines 0 "${starts[0]}" > "$OUT/$p.sh"
  lines "${starts[k]}" "${starts[k+1]:-$end}" >> "$OUT/$p.sh"
done
if [ "$cut" -ne "${#CUTS[@]}" ] || [ -z "$with" ]; then
  echo "parallel: a section named in CUTS is not in run.sh any more" >&2
  exit 1
fi

for f in "$OUT"/*.sh; do
  lines "$end" "${#L[@]}" >> "$f"
  ( bash "$f" > "${f%.sh}.log" 2>&1; echo "$?" > "${f%.sh}.rc" ) &
done
wait

# In the suite's order, each part without its own total.
bad=0
for (( p=0; p<=part; p++ )); do
  sed '/^─────/,$d' "$OUT/$p.log"
  [ "$(cat "$OUT/$p.rc")" = 0 ] || bad=1
done
count() { cat "$OUT"/*.log | grep -c "$1"; }
pass="$(count $'^  \033\\[32mok')"; fail="$(count $'^  \033\\[31mFAIL')"
ran="$(count $'^\033\\[1m')"

printf '────────────────────────────\n'
if [ "$ran" -ne "${#titles[@]}" ]; then
  printf '\033[31m%d of %d sections ran\033[0m\n' "$ran" "${#titles[@]}"; bad=1
fi
if [ -x "$HERE/../target/release/taimux" ] && [ "$(count 'no taimux built')" -ne 0 ]; then
  printf '\033[31ma section skipped for want of a taimux that is built\033[0m\n'; bad=1
fi
if [ "$bad" -eq 0 ] && [ "$fail" -eq 0 ]; then
  printf '\033[32mall %d checks passed\033[0m, %d sections in %d parts\n' "$pass" "$ran" "$((part+1))"
else
  printf '\033[31m%d passed, %d FAILED\033[0m\n' "$pass" "$fail"
  exit 1
fi
