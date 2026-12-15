# Running a script from disk, then a runtime error with its traceback.
Source docs/screenshots/settings.tape
Set Height 500

Hide
Type "PS1='$ '; alias demo=target/debug/examples/demo; clear" Enter
Sleep 300ms
Show

Type "demo examples/scripts/checkout.rhai 3" Enter
Sleep 500ms
Type "demo examples/scripts/checkout.rhai -2" Enter
Sleep 800ms
Screenshot docs/screenshots/traceback.png
