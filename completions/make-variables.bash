# Completes the make variables and their values from the Makefile's
# `.complete` target, and the rest with bash-completion's make completion.

# Sets _make_variables_lines to the output of `.complete` for the command
# line's Makefile.
_make_variables_read() {
  _make_variables_lines=()
  local dir=. file i
  for ((i = 1; i < cword; i++)); do
    case ${words[i]} in
      -C | --directory) dir=${words[++i]} ;;
      -C*) dir=${words[i]#-C} ;;
      --directory=*) dir=${words[i]#*=} ;;
      -f | --file | --makefile) file=${words[++i]} ;;
      -f*) file=${words[i]#-f} ;;
      --file=* | --makefile=*) file=${words[i]#*=} ;;
    esac
  done
  if [[ -z $file ]]; then
    for i in GNUmakefile makefile Makefile; do
      [[ -f $dir/$i ]] && { file=$i; break; }
    done
  fi
  local makefile=$file
  [[ $file == /* ]] || makefile=$dir/$file
  # A Makefile without the target could run a catch-all rule for it.
  [[ -f $makefile ]] && command grep -q '^\.complete:' "$makefile" || return
  mapfile -t _make_variables_lines < <(command make -C "$dir" -f "$file" -s \
    --no-print-directory .complete 2>/dev/null)
}

_make_variables() {
  local cur prev words cword line found=
  local -a _make_variables_lines
  # `=` is a word break, which splits <name>=<value> into three words.
  if declare -F _comp_get_words >/dev/null; then
    _comp_get_words -n = cur prev words cword
  elif declare -F _get_comp_words_by_ref >/dev/null; then
    _get_comp_words_by_ref -n = cur prev words cword
  else
    return
  fi

  if [[ $cur == *=* ]]; then
    local name=${cur%%=*} value=${cur#*=}
    _make_variables_read
    for line in "${_make_variables_lines[@]}"; do
      [[ $line == "$name="?* ]] || continue
      found=1
      # Bash completes the word after the `=`.
      [[ ${line#*=} == "$value"* ]] && COMPREPLY+=("${line#*=}")
    done
    # A variable without values, such as SIGNING_KEY, completes file names.
    [[ $found ]] || "$_make_variables_make" "$@"
    return
  fi

  "$_make_variables_make" "$@"
  [[ $cur == -* ]] && return
  case $prev in
    -C | -f | -I | -o | -W | --directory | --file | --makefile) return ;;
  esac
  _make_variables_read
  for line in "${_make_variables_lines[@]}"; do
    [[ $line == *= && $line == "$cur"* ]] && COMPREPLY+=("$line") && found=1
  done
  [[ $found && ${#COMPREPLY[@]} == 1 ]] && compopt -o nospace
}

# _comp_load is bash-completion 2.12's name for __load_completion.
if declare -F _comp_load >/dev/null; then
  _comp_load make
elif declare -F __load_completion >/dev/null; then
  __load_completion make
fi
_make_variables_make=$(complete -p make 2>/dev/null | sed -n 's/.* -F \([^ ]*\) .*/\1/p')
if [[ $_make_variables_make ]]; then
  complete -F _make_variables make gmake
fi
