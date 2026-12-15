# Interactive REPL basics: calling module functions and coloured results.
Source docs/screenshots/settings.tape
Set Height 520

Hide
Type "clear && target/debug/examples/demo" Enter
Sleep 1s
Show

Type "math::add(40, 2)" Enter
Sleep 300ms
Type 'text::shout("hello from rhai")' Enter
Sleep 300ms
Type "let order = #{ id: 7, qty: math::double(3), app: app::name() }" Enter
Sleep 300ms
Type "order" Enter
Sleep 500ms
Screenshot docs/screenshots/repl.png
