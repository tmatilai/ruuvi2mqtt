# Completes the make variables and their values from the Makefile's
# `.complete` target, and the rest with _make.

# Sets reply to the output of `.complete` for the command line's Makefile.
_make_variables_lines() {
  local dir=. file i
  reply=()
  for (( i = 2; i < CURRENT; i++ )); do
    case $words[i] in
      (-C|--directory) dir=${(Q)words[++i]} ;;
      (-C*) dir=${(Q)words[i]#-C} ;;
      (--directory=*) dir=${(Q)words[i]#*=} ;;
      (-f|--file|--makefile) file=${(Q)words[++i]} ;;
      (-f*) file=${(Q)words[i]#-f} ;;
      (--file=*|--makefile=*) file=${(Q)words[i]#*=} ;;
    esac
  done
  if [[ -z $file ]]; then
    for i in GNUmakefile makefile Makefile; do
      [[ -f $dir/$i ]] && { file=$i; break }
    done
  fi
  local makefile=$file
  [[ $file == /* ]] || makefile=$dir/$file
  # A Makefile without the target could run a catch-all rule for it.
  [[ -f $makefile ]] && command grep -q '^\.complete:' $makefile || return
  reply=(${(f)"$(command make -C $dir -f $file -s --no-print-directory .complete 2>/dev/null)"})
}

_make_variables() {
  local -a reply values expl
  if [[ $PREFIX == *=* ]]; then
    local name=${PREFIX%%=*}
    _make_variables_lines
    values=(${${(M)reply:#$name=?*}#$name=})
    if (( $#values )); then
      compset -P 1 '*='
      _wanted values expl "value of $name" compadd -a values
      return
    fi
    # A variable without values, such as SIGNING_KEY, completes file names.
    _make "$@"
    return
  fi

  _make "$@"
  local ret=$?
  [[ $PREFIX == -* ]] && return ret
  [[ $words[CURRENT-1] == (-C|-f|-I|-o|-W|--directory|--file|--makefile) ]] &&
    return ret
  _make_variables_lines
  values=(${${(M)reply:#*=}%=})
  # _make's tag and description, so that a name that both list shows once.
  (( $#values )) &&
    _wanted variables expl 'make variable' compadd -S = -a values && ret=0
  return ret
}

compdef _make_variables make gmake
