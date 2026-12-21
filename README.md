# Simple SMS

Send and receive SMS with the SIM in a Windows 10 (2004 or later) or Windows 11 computer.

- Conversations and contacts
- USSD codes, including menus
- Colour themes, notifications and a tray icon
- x64 and ARM64 (ARM64 has not been tried on an ARM computer)

## Use

Run the program from a permanent folder. `--demo` opens it without a modem.

Closing the window hides it to the tray; messages only arrive while it is running.
**Ctrl+Enter** sends. Messages are kept in `%LOCALAPPDATA%\smsmanager.db`.

## Build

Needs Rust and Visual Studio Build Tools with the Windows SDK.

```powershell
cargo build --release
```

## Licence

MIT. See [LICENSE](LICENSE).
