# Run in non-interactive Zsh. Simulate arbitrary chunks delivered to ZLE
# without changing the generated adapter's actual frame decoder.
emulate -L zsh
setopt errexit
zmodload zsh/system
adapter="$(<"$(dirname "$0")/../shell/adapters/enhanced.zsh")"
# Register only the manual widgets, then supply input on a pipe.
source <(print -r -- "${adapter//@AUTO@/0}" | sed 's/@TRIGGER@/17/g;s/@HUB@/18/g')
zle() { : }
_bb_seq=4 _bb_dir=$PWD
_bb_pt=0 CURSOR=0
BUFFER='' _bb_last='' POSTDISPLAY='' KEYMAP=main
# Split the first CJK character across callbacks. Ignore the previous
# revision even if its contents are valid.
print -rn -- $'2\tedit\t3\tbad\n4\tlist\t1\t中\tP1 3 bold\t\xe4' | _bb_ready 0
[[ -z $BUFFER && -z $POSTDISPLAY ]]
expected='P1 3 bold'
if is-at-least 5.9; then
    expected+=' memo=blueberry'
fi
region_highlight=('0 1 underline')
print -rn -- $'\xb8\xad文\t第二行\n' | _bb_ready 0
[[ $POSTDISPLAY == $'\n中文\n第二行' && $_bb_active == 1 && $_bb_edit == 中 ]]
[[ $#_bb_marks == 1 && $_bb_marks[1] == "$expected" ]]
[[ $#region_highlight == 2 && $region_highlight[2] == "$expected" ]]
# ZLE adjusts offsets while the next edit is in flight. Other plugins
# may also append marks before the replacement frame arrives.
region_highlight[2]="${expected/P1 3/P2 4}"
region_highlight+=('1 2 standout')
_bb_seq=6
print -rn -- $'5\tedit\t1\tx\n6\tedit\t2\t你好\n' | _bb_ready 0
[[ $BUFFER == 你好 && $CURSOR == 2 && -z $_bb_pending ]]
[[ $#_bb_marks == 0 && $#region_highlight == 2 ]]
[[ $region_highlight[1] == '0 1 underline' && $region_highlight[2] == '1 2 standout' ]]
print 'PASS ZLE stale, coalesced and fragmented UTF-8 frames'
