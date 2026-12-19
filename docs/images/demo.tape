# Re-record from the project root: cargo build --release && vhs docs/images/demo.tape
# Runs in a throwaway git repo (docs/images/demo-setup.sh), never your real repos.
Output docs/images/demo.gif
Set Shell "bash"
Set FontSize 16
Set Width 1200
Set Height 420
Set Padding 24
Set Theme "Catppuccin Mocha"
Set TypingSpeed 45ms

Hide
Type "source docs/images/demo-setup.sh && PS1='$ ' && clear" Enter
Sleep 2s
Show

Type "wtm create feature/login" Sleep 400ms Enter
Sleep 2s
Type "wtm create fix/typo" Sleep 400ms Enter
Sleep 2s
Type "echo 'login page' > ../shop-worktrees/feature-login/login.txt" Sleep 400ms Enter
Type "wtm list" Sleep 400ms Enter
Sleep 3s
Type "wtm status feature/login" Sleep 400ms Enter
Sleep 3s
