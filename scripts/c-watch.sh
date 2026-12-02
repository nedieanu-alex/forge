#!/usr/bin/env bash
# C: watch for Forge, macOS twin of c-watch.ps1 (bash 3.2 compatible, BSD stat).
#   c-watch.sh snapshot <label>   write $FORGE_ROOT/.tmp/c-watch/<label>.tsv
#   c-watch.sh diff <a> <b>       write $FORGE_ROOT/.tmp/c-watch/diff-<a>-<b>.txt; exit 1 on unexplained NEW/REMOVED/CHANGED
# Rows: root<TAB>relative-path<TAB>kind(d/f)<TAB>size<TAB>mtime UTC ISO-8601. No hashing.
# Noise file: scripts/c-watch-noise.txt (pattern<TAB>reason<TAB>owner[<TAB>mode]); only ~/ patterns apply here.
#   mode: all (default) | changed-only (explains CHANGED only; NEW and REMOVED still fail) | present-only (never explains anything)
set -u

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
FORGE_ROOT="${FORGE_ROOT:-$(cd "$SCRIPT_DIR/.." && pwd)}"
OUT_DIR="$FORGE_ROOT/.tmp/c-watch"
NOISE_FILE="$SCRIPT_DIR/c-watch-noise.txt"
TAB="$(printf '\t')"

usage() {
  sed -n '2,7p' "$0" | sed 's/^# \{0,1\}//'
}

check_label() {
  case "$1" in
    '' | *[!A-Za-z0-9._-]*) echo "invalid label '$1' (use letters, digits, . _ -)" >&2; exit 2 ;;
  esac
}

# add_tree <root> <maxdepth>: append rows for children of <root> down to <maxdepth> levels.
add_tree() {
  local root="$1" depth="$2" errs
  [ -d "$root" ] || return 0
  errs="$OUT_DIR/.errs.$$"
  find "$root" -mindepth 1 -maxdepth "$depth" -exec \
    stat -f "%N${TAB}%HT${TAB}%z${TAB}%Sm" -t '%Y-%m-%dT%H:%M:%SZ' {} + 2>>"$errs" |
    awk -F'\t' -v root="$root" 'BEGIN { OFS = "\t" }
      { rel = substr($1, length(root) + 2); k = ($2 == "Directory") ? "d" : "f"
        sz = ($2 == "Directory") ? 0 : $3; print root, rel, k, sz, $4 }' >>"$TMP_ROWS"
  if [ -s "$errs" ]; then
    DENIED=$((DENIED + $(grep -c -e 'Permission denied' -e 'Operation not permitted' "$errs")))
  fi
  rm -f "$errs"
}

snapshot() {
  local label="$1" start end
  check_label "$label"
  if [ "$(uname)" != "Darwin" ]; then echo "c-watch.sh snapshot needs macOS (BSD stat)" >&2; exit 2; fi
  mkdir -p "$OUT_DIR"
  start="$(date +%s)"
  TMP_ROWS="$OUT_DIR/.rows.$$"
  : >"$TMP_ROWS"
  DENIED=0
  export TZ=UTC

  add_tree "$HOME" 1
  add_tree "$HOME/Library" 1
  add_tree "$HOME/Library/Caches" 1
  add_tree "$HOME/Library/Application Support" 1
  add_tree "$HOME/Library/Preferences" 1
  add_tree "$HOME/.cache" 2
  add_tree "$HOME/.config" 2
  add_tree "$HOME/.local" 2

  end="$(date +%s)"
  {
    cat "$TMP_ROWS"
    echo "# denied=$DENIED rows=$(wc -l <"$TMP_ROWS" | tr -d ' ') taken=$(date -u +%Y-%m-%dT%H:%M:%SZ)"
  } >"$OUT_DIR/$label.tsv"
  rm -f "$TMP_ROWS"
  echo "snapshot '$label': $(grep -vc '^#' "$OUT_DIR/$label.tsv") rows, $DENIED denied, $((end - start))s -> $OUT_DIR/$label.tsv"
}

# Noise arrays (indexed arrays only: bash 3.2 has no associative arrays).
N_PAT=(); N_REASON=(); N_OWNER=(); N_MODE=()

load_noise() {
  local pat reason owner mode
  [ -f "$NOISE_FILE" ] || return 0
  while IFS="$TAB" read -r pat reason owner mode; do
    case "$pat" in '' | '#'*) continue ;; esac
    case "$pat" in '~/'*) ;; *) continue ;; esac
    pat="$HOME/${pat#\~/}"
    [ -n "${mode:-}" ] || mode=all
    N_PAT+=("$pat"); N_REASON+=("$reason"); N_OWNER+=("$owner"); N_MODE+=("$mode")
  done <"$NOISE_FILE"
}

# find_noise <fullpath> <type>: prints "reason [owner]" and returns 0 if explained.
find_noise() {
  local full="$1" type="$2" i pat
  i=0
  while [ "$i" -lt "${#N_PAT[@]}" ]; do
    pat="${N_PAT[$i]}"
    # shellcheck disable=SC2254  # the pattern is a deliberate glob from the noise file
    case "$full" in
      $pat)
        case "${N_MODE[$i]}" in
          present-only) ;;
          changed-only) if [ "$type" = CHANGED ]; then echo "${N_REASON[$i]} [${N_OWNER[$i]}]"; return 0; fi ;;
          *) echo "${N_REASON[$i]} [${N_OWNER[$i]}]"; return 0 ;;
        esac
        ;;
    esac
    i=$((i + 1))
  done
  return 1
}

diff_snapshots() {
  local a="$1" b="$2" fa fb out raw type root rel det full why
  local n_new=0 n_rem=0 n_chg=0 n_exp=0
  check_label "$a"; check_label "$b"
  fa="$OUT_DIR/$a.tsv"; fb="$OUT_DIR/$b.tsv"
  [ -f "$fa" ] || { echo "snapshot not found: $fa" >&2; exit 2; }
  [ -f "$fb" ] || { echo "snapshot not found: $fb" >&2; exit 2; }
  load_noise
  out="$OUT_DIR/diff-$a-$b.txt"
  raw="$OUT_DIR/.diff.$$"
  awk -F'\t' 'BEGIN { OFS = "\t" }
    /^#/ { next }
    FNR == NR { a[$1 "\t" $2] = $3 "\t" $4 "\t" $5; next }
    { k = $1 "\t" $2; cur = $3 "\t" $4 "\t" $5
      if (!(k in a)) print "NEW", $1, $2, cur
      else { if (a[k] != cur) print "CHANGED", $1, $2, a[k] " -> " cur; seen[k] = 1 } }
    END { for (k in a) if (!(k in seen)) print "REMOVED", k, a[k] }' "$fa" "$fb" | sort >"$raw"

  local sec_new="" sec_rem="" sec_chg="" sec_exp=""
  local NL='
'
  while IFS="$TAB" read -r type root rel det; do
    full="$root/$rel"
    if why="$(find_noise "$full" "$type")"; then
      n_exp=$((n_exp + 1)); sec_exp="$sec_exp$type $full  $det  -- $why$NL"
      continue
    fi
    case "$type" in
      NEW) n_new=$((n_new + 1)); sec_new="$sec_new$full  $det$NL" ;;
      REMOVED) n_rem=$((n_rem + 1)); sec_rem="$sec_rem$full  $det$NL" ;;
      CHANGED) n_chg=$((n_chg + 1)); sec_chg="$sec_chg$full  $det$NL" ;;
    esac
  done <"$raw"
  rm -f "$raw"

  {
    echo "c-watch diff $a -> $b"; echo
    echo "== NEW ($n_new) =="; printf '%s' "$sec_new"; echo
    echo "== REMOVED ($n_rem) =="; printf '%s' "$sec_rem"; echo
    echo "== CHANGED ($n_chg) =="; printf '%s' "$sec_chg"; echo
    echo "== EXPLAINED (noise) ($n_exp) =="; printf '%s' "$sec_exp"
  } >"$out"
  echo "diff $a -> $b: NEW $n_new, REMOVED $n_rem, CHANGED $n_chg, EXPLAINED $n_exp -> $out"
  [ $((n_new + n_rem + n_chg)) -eq 0 ]
}

case "${1:-}" in
  snapshot) [ $# -eq 2 ] || { usage; exit 2; }; snapshot "$2" ;;
  diff) [ $# -eq 3 ] || { usage; exit 2; }; mkdir -p "$OUT_DIR"; diff_snapshots "$2" "$3" ;;
  -h | --help | help) usage ;;
  *) usage; exit 2 ;;
esac
