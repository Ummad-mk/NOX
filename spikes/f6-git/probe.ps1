$ErrorActionPreference = 'Continue'
$base = 'C:\Users\Thinkbook\AppData\Local\Temp\opencode\f6'
Remove-Item -Recurse -Force $base -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $base | Out-Null

function step($label, [scriptblock]$b) {
    Write-Host "=== $label"
    & $b
    Write-Host "EXIT=$LASTEXITCODE"
}

Set-Location $base
git init -q -b main repo
Set-Location repo
git config user.email nox@localhost
git config user.name NOX
'hello' | Out-File -Encoding utf8 f.txt
git add -A
git commit -qm init

step 'worktree add wt1 -b feat1' { git worktree add ../wt1 -b feat1 }
step 'worktree list' { git worktree list }
step 'add second worktree on already-checked-out branch feat1' { git worktree add ../wt2 feat1 }

# rebase conflict setup
Set-Location ../wt1
'feat1 change' | Out-File -Encoding utf8 f.txt
git add -A; git commit -qm 'feat1 edit'
Set-Location ../repo
'main change' | Out-File -Encoding utf8 f.txt
git add -A; git commit -qm 'main edit'
Set-Location ../wt1
step 'rebase onto conflicting main' { git rebase main }
step 'rebase --abort' { git rebase --abort }
step 'status after abort' { git status --porcelain }

# merge --ff-only non-ff
Set-Location ../repo
step 'merge --ff-only feat1 (not fast-forwardable)' { git merge --ff-only feat1 }

# worktree remove --force
Set-Location ../wt1
'dirty' | Out-File -Encoding utf8 dirty.txt
Set-Location ../repo
step 'worktree remove (dirty, no force)' { git worktree remove ../wt1 }
step 'worktree remove --force' { git worktree remove ../wt1 --force }
step 'worktree list after remove' { git worktree list }

# prune
New-Item -ItemType Directory -Force ../wt-ghost | Out-Null
step 'worktree add wt-ghost -b ghost' { git worktree add ../wt-ghost -b ghost }
Remove-Item -Recurse -Force ../wt-ghost
step 'worktree prune' { git worktree prune }
step 'worktree list after prune' { git worktree list }
