export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH" EDITOR=nano
case $- in *i*) ;; *) return ;; esac
HISTCONTROL=ignoreboth
HISTSIZE=5000
pyxel_onde() { [ "$PWD" = "$HOME" ] || printf ' %s' "${PWD/#$HOME/\~}"; }
PS1='\[\e[92m\]pyxel$(pyxel_onde)>\[\e[0m\] '
alias ls='ls --color=auto' limpar=clear
. /usr/share/bash-completion/bash_completion
