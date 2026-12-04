# Adds path remappings to whichever Cargo rustflags source is active.
cargo_remapped() {
  local separator=$'\x1f'
  local pairs=()
  local remaps=()
  while [[ $# -gt 0 && $1 != -- ]]; do
    pairs+=("$1")
    remaps+=("--remap-path-prefix=$1")
    shift
  done
  if [[ ${1:-} == -- ]]; then shift; fi
  if [[ ${#remaps[@]} -eq 0 ]]; then
    cargo "$@"
    return
  fi

  local encoded flag pair i
  if [[ ${CARGO_ENCODED_RUSTFLAGS+x} ]]; then
    encoded="$CARGO_ENCODED_RUSTFLAGS"
    for ((i = 0; i < ${#remaps[@]}; i++)); do
      encoded+="${encoded:+$separator}${remaps[$i]}"
    done
    CARGO_ENCODED_RUSTFLAGS="$encoded" cargo "$@"
  elif [[ ${RUSTFLAGS+x} ]]; then
    (
      set -f
      local rest="$RUSTFLAGS" piece
      encoded=""
      while [[ $rest == *" "* ]]; do
        piece="${rest%% *}"
        rest="${rest#* }"
        piece="${piece#"${piece%%[![:space:]]*}"}"
        piece="${piece%"${piece##*[![:space:]]}"}"
        if [[ -n $piece ]]; then encoded+="${encoded:+$separator}$piece"; fi
      done
      piece="$rest"
      piece="${piece#"${piece%%[![:space:]]*}"}"
      piece="${piece%"${piece##*[![:space:]]}"}"
      if [[ -n $piece ]]; then encoded+="${encoded:+$separator}$piece"; fi
      for ((i = 0; i < ${#remaps[@]}; i++)); do
        encoded+="${encoded:+$separator}${remaps[$i]}"
      done
      CARGO_ENCODED_RUSTFLAGS="$encoded" cargo "$@"
    )
  else
    local from to unmappable=""
    for ((i = 0; i < ${#pairs[@]}; i++)); do
      pair="${pairs[$i]}"
      from="${pair%%=*}"
      to="${pair#*=}"
      if [[ $from == *[[:space:]]* ]]; then
        unmappable="$from"
        break
      elif [[ $to == *[[:space:]]* ]]; then
        unmappable="$to"
        break
      fi
    done
    if [[ -n $unmappable ]]; then
      echo "warning: not remapping build paths: \"$unmappable\" contains a space, which Cargo settings cannot carry here" >&2
      cargo "$@"
    else
      local joined=""
      for ((i = 0; i < ${#remaps[@]}; i++)); do
        joined+="${joined:+ }${remaps[$i]}"
      done
      if [[ -n ${CARGO_BUILD_RUSTFLAGS:-} ]]; then joined="$CARGO_BUILD_RUSTFLAGS $joined"; fi
      CARGO_BUILD_RUSTFLAGS="$joined" cargo "$@"
    fi
  fi
}
