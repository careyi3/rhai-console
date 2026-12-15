# Application logs rendered above the prompt, and switching level live.
Source docs/screenshots/settings.tape
Set Height 530

Hide
Type "clear && target/debug/examples/demo" Enter
Sleep 1s
Show

Type "app::ping()" Enter
Sleep 500ms
Type ":log debug" Enter
Sleep 300ms
Type "app::ping()" Enter
Sleep 800ms
Screenshot docs/screenshots/logs.png
