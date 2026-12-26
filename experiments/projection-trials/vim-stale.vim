" A single Ex-mode save. vim-stale.py owns this fresh directory.
if expand('%') !=# 'a.md' || getline(1, '$') !=# ['# Demo', 'AAA'] || !&endofline
    cquit 2
endif
let plan = json_decode(join(readfile('plan.json')))
if plan.policy !=# 'stock'
    execute 'set backupcopy=' . plan.copy
    set backupdir=. backupext=~ backupskip= writebackup
    if plan.policy ==# 'keep'
        set backup
    else
        set nobackup
    endif
endif
call setline(2, 'local pending')
let opened = {'disk': readfile('a.md'), 'buffer': getline(1, '$'),
            \ 'modified': &modified, 'backup': &backup, 'writebackup': &writebackup,
            \ 'copy': &backupcopy, 'skip': &backupskip, 'autoread': &autoread}
if writefile([json_encode(opened)], 'opening') || rename('opening', 'ready')
    cquit 3
endif
let remaining = 1000
while !filereadable('published')
    sleep 10m
    let remaining -= 1
    if !remaining
        cquit 4
    endif
endwhile

let before = {'disk': readfile('a.md'), 'buffer': getline(1, '$'), 'modified': &modified}
redir => feedback
write
redir END
let after = {'disk': readfile('a.md'), 'buffer': getline(1, '$'), 'modified': &modified}
call writefile([json_encode({'before': before, 'feedback': feedback, 'after': after})], 'result.json')
qall!
