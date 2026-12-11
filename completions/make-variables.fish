# Completes the make variables and their values from the Makefile's
# `.complete` target.

# Prints the output of `.complete` for the command line's Makefile.
function __make_variables_lines
    set -l args (commandline -opc)
    set -e args[1]
    set -l dir .
    set -l file
    while set -q args[1]
        switch $args[1]
            case -C --directory
                set dir $args[2]
                set -e args[1]
            case '-C*'
                set dir (string sub -s 3 -- $args[1])
            case '--directory=*'
                set dir (string replace -- --directory= '' $args[1])
            case -f --file --makefile
                set file $args[2]
                set -e args[1]
            case '-f*'
                set file (string sub -s 3 -- $args[1])
            case '--file=*' '--makefile=*'
                set file (string replace -r -- '^[^=]*=' '' $args[1])
        end
        set -e args[1]
    end
    if test -z "$file"
        for f in GNUmakefile makefile Makefile
            if test -f $dir/$f
                set file $f
                break
            end
        end
    end
    set -l path $file
    string match -q -- '/*' $file; or set path $dir/$file
    # A Makefile without the target could run a catch-all rule for it.
    test -f "$path"; and string match -qr '^\.complete:' <$path; or return
    make -C $dir -f $file -s --no-print-directory .complete 2>/dev/null
end

# Prints the names, or for a <name>= token, the values.
function __make_variables_complete
    if string match -q -- '*=*' (commandline -ct)
        string match -r -- '^[^=]+=.+' (__make_variables_lines)
    else
        string match -- '*=' (__make_variables_lines)
    end
end

# Succeeds for a token that can start a variable name.
function __make_variables_names
    set -l token (commandline -ct)
    set -l prev (commandline -opc)[-1]
    not string match -q -- '*=*' $token
    and not string match -q -- '-*' $token
    and not contains -- $prev -C -f -I -o -W --directory --file --makefile
end

# Succeeds for a <name>= token of a variable with values. The others, such as
# SIGNING_KEY, complete file names.
function __make_variables_values
    set -l token (commandline -ct)
    string match -q -- '*=*' $token; or return
    set -l name (string replace -r -- '=.*' '' $token)
    string match -q -- "$name=*" (string match -r -- '^[^=]+=.+' (__make_variables_lines))
end

complete -c make -n __make_variables_names -a '(__make_variables_complete)' -d Variable
complete -c make -f -n __make_variables_values -a '(__make_variables_complete)'
